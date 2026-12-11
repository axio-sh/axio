//! Versioned layout files. A save writes a temporary file in the same
//! directory, flushes it, then renames it over the destination so a reader
//! never sees a half-written layout. A file that is not a layout is copied
//! aside and the caller gets one default window.

use super::{
    Axis, DraftId, Layout, Node, Pane, PaneId, Tab, TabBody, TabId, VERSION, Window, WindowId,
    contains_pane, ratio_bp,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A layout file larger than this is kept aside and not parsed.
pub const MAX_LAYOUT_BYTES: u64 = 1024 * 1024;

/// A layout read from disk. `aside` is set when the file was not a layout
/// and those bytes were copied next to it. `emptied` lists thread ids that
/// were dropped because they were not in the caller's set; that is not
/// `error`.
#[derive(Debug)]
pub struct Loaded {
    pub layout: Layout,
    pub emptied: Vec<String>,
    pub aside: Option<PathBuf>,
    pub error: Option<String>,
}

/// Write `layout` to `path`, replacing any file already there.
pub fn save(path: &Path, layout: &Layout) -> io::Result<()> {
    let json = to_json(layout);
    if json.len() as u64 > MAX_LAYOUT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layout is too large",
        ));
    }

    let (temporary, mut file) = create_sibling(path, ".tmp")?;
    let written = file
        .write_all(json.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let replaced = written.and_then(|()| fs::rename(&temporary, path));
    if replaced.is_err() {
        let _ = fs::remove_file(temporary);
    } else {
        sync_parent(path);
    }
    replaced
}

/// Restore a layout and clear references to threads that have disappeared.
/// Invalid files are preserved beside the original before returning a fresh layout.
pub fn load(path: &Path, thread_exists: impl Fn(&str) -> bool) -> io::Result<Loaded> {
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_LAYOUT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    let loaded = if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        Err("This layout file is too large.")
    } else {
        from_json_bytes(&bytes)
    };

    match loaded {
        Ok(mut layout) => {
            let emptied = layout.blank_missing(thread_exists);
            Ok(Loaded {
                layout,
                emptied,
                aside: None,
                error: None,
            })
        }
        Err(message) => {
            let remainder = bytes.as_slice().chain(file);
            let aside = preserve(path, remainder)?;
            Ok(Loaded {
                layout: Layout::fresh(),
                emptied: Vec::new(),
                aside: Some(aside),
                error: Some(message.into()),
            })
        }
    }
}

pub(crate) fn to_json(layout: &Layout) -> String {
    let windows: Vec<_> = layout.windows.iter().map(window_value).collect();
    let value = json!({
        "version": VERSION,
        "focused_window": layout.focused.get(),
        "next_id": layout.next_id,
        "windows": windows,
    });
    format!("{value}\n")
}

pub(crate) fn from_json(text: &str) -> Result<Layout, &'static str> {
    from_json_bytes(text.as_bytes())
}

fn from_json_bytes(bytes: &[u8]) -> Result<Layout, &'static str> {
    if bytes.len() as u64 > MAX_LAYOUT_BYTES {
        return Err("This layout file is too large.");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "not utf-8")?;
    let value: Value = serde_json::from_str(text).map_err(|_| "not json")?;
    let root = object(&value)?;
    let version = required_u64(root, "version")?;
    if version != u64::from(VERSION) {
        return Err("unsupported version");
    }
    let focused = WindowId::new(nonzero(required_u64(root, "focused_window")?)?);
    let next_id = required_u64(root, "next_id")?;
    let windows_value = root
        .get("windows")
        .and_then(Value::as_array)
        .ok_or("windows")?;
    if windows_value.is_empty() {
        return Err("windows");
    }
    let mut seen = BTreeSet::new();
    let mut windows = Vec::with_capacity(windows_value.len());
    for value in windows_value {
        windows.push(parse_window(value, &mut seen)?);
    }
    let mut layout = Layout {
        windows,
        focused,
        next_id,
    };
    let max_id = seen.last().copied().ok_or("id")?;
    layout.next_id = layout
        .next_id
        .max(max_id.checked_add(1).ok_or("id overflow")?);
    if !layout.windows.iter().any(|window| window.id == focused) {
        return Err("focused window");
    }
    for window in &layout.windows {
        if !contains_pane(&window.root, window.focused_pane) {
            return Err("focused pane");
        }
    }
    layout.enforce_bounds();
    Ok(layout)
}

fn parse_window(value: &Value, seen: &mut BTreeSet<u64>) -> Result<Window, &'static str> {
    let obj = object(value)?;
    let id = WindowId::new(fresh_id(required_u64(obj, "id")?, seen)?);
    let focused_pane = PaneId::new(nonzero(required_u64(obj, "focused_pane")?)?);
    let draft_id = DraftId::new(fresh_id(required_u64(obj, "draft_id")?, seen)?);
    let root = parse_node(obj.get("root").ok_or("root")?, seen, 0)?;
    Ok(Window {
        id,
        root,
        focused_pane,
        draft_id,
    })
}

fn parse_node(value: &Value, seen: &mut BTreeSet<u64>, depth: usize) -> Result<Node, &'static str> {
    if depth > 128 {
        return Err("too deep");
    }
    let obj = object(value)?;
    match obj.get("type").and_then(Value::as_str).ok_or("type")? {
        "pane" => {
            let id = PaneId::new(fresh_id(required_u64(obj, "id")?, seen)?);
            let tabs_value = obj.get("tabs").and_then(Value::as_array).ok_or("tabs")?;
            if tabs_value.is_empty() {
                return Err("tabs");
            }
            let mut tabs = Vec::with_capacity(tabs_value.len());
            for tab in tabs_value {
                tabs.push(parse_tab(tab, seen)?);
            }
            let active = required_u64(obj, "active")?;
            let active = usize::try_from(active).map_err(|_| "active")?;
            if active >= tabs.len() {
                return Err("active");
            }
            Ok(Node::Pane(Pane { id, tabs, active }))
        }
        "split" => {
            let axis = match obj.get("axis").and_then(Value::as_str).ok_or("axis")? {
                "horizontal" => Axis::Horizontal,
                "vertical" => Axis::Vertical,
                _ => return Err("axis"),
            };
            let ratio = obj.get("ratio").ok_or("ratio")?;
            let ratio_bp = ratio_bp(ratio.as_f64().ok_or("ratio")?);
            let first = parse_node(obj.get("first").ok_or("first")?, seen, depth + 1)?;
            let second = parse_node(obj.get("second").ok_or("second")?, seen, depth + 1)?;
            Ok(Node::Split {
                axis,
                ratio_bp,
                first: Box::new(first),
                second: Box::new(second),
            })
        }
        _ => Err("type"),
    }
}

fn parse_tab(value: &Value, seen: &mut BTreeSet<u64>) -> Result<Tab, &'static str> {
    let obj = object(value)?;
    let id = TabId::new(fresh_id(required_u64(obj, "id")?, seen)?);
    let thread = obj.get("thread").ok_or("thread")?;
    let body = match thread {
        Value::Null => TabBody::Empty,
        Value::String(text) if !text.is_empty() => TabBody::Thread(text.clone()),
        _ => return Err("thread"),
    };
    Ok(Tab { id, body })
}

fn window_value(window: &Window) -> Value {
    json!({
        "id": window.id.get(),
        "focused_pane": window.focused_pane.get(),
        "draft_id": window.draft_id.get(),
        "root": node_value(&window.root),
    })
}

fn node_value(node: &Node) -> Value {
    match node {
        Node::Pane(pane) => {
            let tabs: Vec<_> = pane
                .tabs
                .iter()
                .map(|tab| {
                    let thread = match &tab.body {
                        TabBody::Empty => None,
                        TabBody::Thread(id) => Some(id.as_str()),
                    };
                    json!({ "id": tab.id.get(), "thread": thread })
                })
                .collect();
            json!({
                "type": "pane",
                "id": pane.id.get(),
                "active": pane.active,
                "tabs": tabs,
            })
        }
        Node::Split {
            axis,
            ratio_bp,
            first,
            second,
        } => json!({
            "type": "split",
            "axis": match axis {
                Axis::Horizontal => "horizontal",
                Axis::Vertical => "vertical",
            },
            "ratio": f64::from(*ratio_bp) / 10_000.0,
            "first": node_value(first),
            "second": node_value(second),
        }),
    }
}

fn object(value: &Value) -> Result<&Map<String, Value>, &'static str> {
    value.as_object().ok_or("not an object")
}

fn required_u64(obj: &Map<String, Value>, key: &str) -> Result<u64, &'static str> {
    obj.get(key).and_then(Value::as_u64).ok_or("field")
}

fn nonzero(id: u64) -> Result<u64, &'static str> {
    if id == 0 { Err("id") } else { Ok(id) }
}

fn fresh_id(id: u64, seen: &mut BTreeSet<u64>) -> Result<u64, &'static str> {
    let id = nonzero(id)?;
    if seen.insert(id) {
        Ok(id)
    } else {
        Err("duplicate id")
    }
}

fn preserve(path: &Path, mut contents: impl Read) -> io::Result<PathBuf> {
    let (aside, mut file) = create_sibling(path, ".aside")?;
    let written = io::copy(&mut contents, &mut file).and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&aside);
        return Err(error);
    }
    sync_parent(path);
    Ok(aside)
}

fn create_sibling(path: &Path, suffix: &str) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut candidate = sibling(path, suffix);
    loop {
        match File::create_new(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
                let pid = std::process::id();
                candidate = sibling(path, &format!("{suffix}.{pid}.{sequence}"));
            }
            Err(error) => return Err(error),
        }
    }
}

fn sync_parent(_path: &Path) {
    #[cfg(unix)]
    {
        let dir = _path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if let Ok(file) = File::open(dir) {
            let _ = file.sync_all();
        }
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("layout"))
        .to_os_string();
    name.push(suffix);
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => PathBuf::from(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Axis, Layout, TabBody};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Tmp(PathBuf);

    impl Tmp {
        fn new() -> Tmp {
            static N: AtomicU64 = AtomicU64::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("axio-layout-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Tmp(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_thread_becomes_an_empty_pane() {
        let tmp = Tmp::new();
        let path = tmp.file("layout.json");
        let mut layout = Layout::fresh();
        let window = layout.focused_window();
        let kept = layout.focused_pane(window).unwrap();
        layout.open_thread(window, kept, "kept").unwrap();
        let gone = layout.split(window, kept, Axis::Horizontal, 0.5).unwrap();
        layout.open_thread(window, gone, "gone").unwrap();
        save(&path, &layout).unwrap();

        let loaded = load(&path, |id| id == "kept").unwrap();
        assert!(loaded.error.is_none());
        assert!(loaded.aside.is_none());
        assert_eq!(loaded.emptied, vec!["gone".to_string()]);
        assert_eq!(loaded.layout.thread_ids(), vec!["kept".to_string()]);
        let tabs = loaded.layout.tabs(window, gone).unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].body, TabBody::Empty);
        assert!(loaded.layout.pane_order(window).unwrap().contains(&gone));
    }

    #[test]
    fn a_corrupt_file_is_kept_aside_and_the_layout_is_fresh() {
        let tmp = Tmp::new();
        let path = tmp.file("layout.json");
        let bytes = b"{not json";
        fs::write(&path, bytes).unwrap();
        let loaded = load(&path, |_| true).unwrap();
        assert_eq!(loaded.layout, Layout::fresh());
        assert_eq!(loaded.error.as_deref(), Some("not json"));
        let aside = loaded.aside.expect("aside path");
        assert_eq!(fs::read(&aside).unwrap(), bytes);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!path.with_extension("tmp").exists());
        assert!(!sibling(&path, ".tmp").exists());
    }

    #[test]
    fn an_unknown_version_is_corrupt() {
        let tmp = Tmp::new();
        let path = tmp.file("layout.json");
        fs::write(&path, b"{\"version\":99}\n").unwrap();
        let loaded = load(&path, |_| true).unwrap();
        assert_eq!(loaded.layout, Layout::fresh());
        assert_eq!(
            fs::read(sibling(&path, ".aside")).unwrap(),
            b"{\"version\":99}\n"
        );
    }

    #[test]
    fn save_replaces_a_file_and_leaves_no_temporary() {
        let tmp = Tmp::new();
        let path = tmp.file("layout.json");
        let first = Layout::fresh();
        save(&path, &first).unwrap();
        let mut second = Layout::fresh();
        second.new_window().unwrap();
        save(&path, &second).unwrap();
        assert!(!sibling(&path, ".tmp").exists());
        assert!(!sibling(&path, ".bak").exists());
        let loaded = load(&path, |_| true).unwrap();
        assert_eq!(loaded.layout, second);
        assert!(loaded.error.is_none());
    }

    #[test]
    fn restore_drops_windows_and_panes_past_the_bounds() {
        let mut windows = Vec::new();
        for id in 1..=17 {
            windows.push(serde_json::json!({
                "id": id,
                "focused_pane": 100 + id,
                "draft_id": 200 + id,
                "root": {
                    "type": "pane",
                    "id": 100 + id,
                    "active": 0,
                    "tabs": [{"id": 300 + id, "thread": null}]
                }
            }));
        }
        let value = serde_json::json!({
            "version": 1,
            "focused_window": 17,
            "next_id": 1000,
            "windows": windows,
        });
        let layout = Layout::from_json(&value.to_string()).unwrap();
        assert_eq!(layout.window_count(), 16);
        assert_eq!(layout.focused_window().get(), 1);
        assert!(!layout.windows().iter().any(|id| id.get() == 17));

        let mut node = pane_json(1);
        for id in 2..=65 {
            node = serde_json::json!({
                "type": "split",
                "axis": "horizontal",
                "ratio": 0.5,
                "first": node,
                "second": pane_json(id),
            });
        }
        let wide = serde_json::json!({
            "version": 1,
            "focused_window": 2_000,
            "next_id": 5_000,
            "windows": [{
                "id": 2_000,
                "focused_pane": 1,
                "draft_id": 2_001,
                "root": node,
            }],
        });
        let layout = Layout::from_json(&wide.to_string()).unwrap();
        assert_eq!(layout.window_count(), 1);
        assert_eq!(layout.pane_count(layout.focused_window()).unwrap(), 1);
        assert_eq!(
            layout.draft_id(layout.focused_window()).unwrap().get(),
            2_001
        );
        assert!(layout.thread_ids().is_empty());
    }

    #[test]
    fn a_ratio_outside_the_clamp_is_brought_inside() {
        let value = serde_json::json!({
            "version": 1,
            "focused_window": 1,
            "next_id": 10,
            "windows": [{
                "id": 1,
                "focused_pane": 2,
                "draft_id": 4,
                "root": {
                    "type": "split",
                    "axis": "horizontal",
                    "ratio": 2,
                    "first": {
                        "type": "pane",
                        "id": 2,
                        "active": 0,
                        "tabs": [{"id": 3, "thread": "kept"}]
                    },
                    "second": {
                        "type": "pane",
                        "id": 5,
                        "active": 0,
                        "tabs": [{"id": 6, "thread": null}]
                    }
                }
            }]
        });
        let layout = Layout::from_json(&value.to_string()).unwrap();
        assert_eq!(
            layout.splits(layout.focused_window()).unwrap()[0].ratio_bp,
            8_500
        );
    }

    #[test]
    fn save_leaves_an_existing_sibling_untouched() {
        let tmp = Tmp::new();
        let path = tmp.file("layout.json");
        let occupied = tmp.file("layout.json.tmp");
        fs::write(&occupied, b"another writer").unwrap();

        save(&path, &Layout::fresh()).unwrap();

        assert_eq!(fs::read(&occupied).unwrap(), b"another writer");
        assert_eq!(load(&path, |_| true).unwrap().layout, Layout::fresh());
    }

    #[test]
    fn recovery_preserves_older_backups() {
        let tmp = Tmp::new();
        let path = tmp.file("layout.json");
        fs::write(&path, b"first corrupt file").unwrap();
        let first = load(&path, |_| true).unwrap().aside.unwrap();
        fs::write(&path, b"second corrupt file").unwrap();
        let second = load(&path, |_| true).unwrap().aside.unwrap();

        assert_ne!(first, second);
        assert_eq!(fs::read(first).unwrap(), b"first corrupt file");
        assert_eq!(fs::read(second).unwrap(), b"second corrupt file");
    }

    #[test]
    fn large_numeric_ratios_still_clamp() {
        let mut layout = Layout::fresh();
        let window = layout.focused_window();
        let pane = layout.focused_pane(window).unwrap();
        layout.split(window, pane, Axis::Horizontal, 0.5).unwrap();
        let json = layout.to_json().replace("0.5", "1000000000000");
        let layout = Layout::from_json(&json).unwrap();
        assert_eq!(layout.splits(window).unwrap()[0].ratio_bp, 8_500);
    }

    #[test]
    fn duplicate_ids_are_corrupt() {
        let layout = Layout::fresh();
        let mut value: Value = serde_json::from_str(&layout.to_json()).unwrap();
        let windows = value.get_mut("windows").unwrap().as_array_mut().unwrap();
        windows.push(windows[0].clone());
        let err = Layout::from_json(&value.to_string()).unwrap_err();
        assert_eq!(err, "duplicate id");
    }

    fn pane_json(id: u64) -> Value {
        serde_json::json!({
            "type": "pane",
            "id": id,
            "active": 0,
            "tabs": [{"id": 1_000 + id, "thread": null}]
        })
    }

    #[test]
    fn a_missing_file_is_an_io_error() {
        let tmp = Tmp::new();
        let err = load(&tmp.file("missing.json"), |_| true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!sibling(&tmp.file("missing.json"), ".aside").exists());
    }
}
