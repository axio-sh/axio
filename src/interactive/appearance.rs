//! User-only presets. Editing a live preview never writes to disk.
use super::{BOLD, CHOSEN, DIM, Picker, Session};
use axio_runtime::settings;
use axio_term::{Appearance, Composer, KeyCode, Notice, Style, Theme};
use serde_json::{Map, Value, json};
use std::path::Path;

const LAYOUTS: &[&str] = &[
    "classic",
    "inline",
    "conversation",
    "minimal",
    "focus",
    "zen",
    "custom",
    "workspace",
    "inspector",
    "review",
    "command-centre",
    "compact",
    "comfortable",
    "detailed",
];

fn density(layout: &str) -> bool {
    matches!(layout, "compact" | "comfortable" | "detailed")
}
const THEMES: &[&str] = &["native", "lagoon", "ember", "iris", "paper", "ink", "rose"];
const FRAMES: &[&str] = &["bare", "rules", "band", "box"];
const FIELDS: &[(&str, &[&str])] = &[
    ("Layout", LAYOUTS),
    ("Theme", THEMES),
    ("Composer", FRAMES),
    ("Activity", &["each", "grouped"]),
    ("Status", &["full", "model", "off"]),
    ("Spacing", &["normal", "compact", "airy"]),
    ("Shortcut", &["off", "f2", "f4"]),
    ("Motion", &["still", "pulse", "reduced"]),
    ("Reasoning", &["summary", "hidden"]),
    ("Notifications", &["bell", "off"]),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Design {
    pub layout: &'static str,
    pub theme: &'static str,
    pub custom: Option<axio_term::Palette>,
    pub frame: &'static str,
    pub activity: &'static str,
    pub status: &'static str,
    pub fields: Option<super::status::Fields>,
    pub spacing: &'static str,
    pub shortcut: &'static str,
    pub motion: &'static str,
    pub reasoning: &'static str,
    pub notifications: &'static str,
}

impl Design {
    fn preset(name: &str) -> Option<Self> {
        let values = match name {
            "compact" => [
                "compact", "native", "bare", "grouped", "full", "compact", "off",
            ],
            "comfortable" => [
                "comfortable",
                "native",
                "rules",
                "grouped",
                "full",
                "airy",
                "off",
            ],
            "detailed" => ["detailed", "native", "box", "each", "full", "normal", "off"],
            "classic" => ["classic", "native", "bare", "each", "full", "normal", "off"],
            "inline" => [
                "inline", "lagoon", "rules", "grouped", "full", "normal", "off",
            ],
            "conversation" => [
                "conversation",
                "ember",
                "band",
                "grouped",
                "full",
                "airy",
                "off",
            ],
            "minimal" => ["minimal", "native", "bare", "each", "off", "compact", "off"],
            "focus" => ["focus", "iris", "box", "grouped", "model", "normal", "off"],
            "zen" => ["zen", "native", "bare", "grouped", "off", "airy", "off"],
            "workspace" => [
                "workspace",
                "iris",
                "band",
                "grouped",
                "full",
                "normal",
                "off",
            ],
            "inspector" => [
                "inspector",
                "lagoon",
                "rules",
                "each",
                "full",
                "compact",
                "off",
            ],
            "review" => [
                "review", "paper", "rules", "grouped", "full", "normal", "off",
            ],
            "command-centre" => [
                "command-centre",
                "rose",
                "box",
                "each",
                "full",
                "normal",
                "off",
            ],
            "custom" => ["custom", "rose", "box", "each", "model", "normal", "off"],
            _ => return None,
        };
        let [layout, theme, frame, activity, status, spacing, shortcut] = values;
        Some(Self {
            custom: None,
            fields: None,
            layout,
            theme,
            frame,
            activity,
            status,
            spacing,
            shortcut,
            motion: "still",
            reasoning: "summary",
            notifications: "bell",
        })
    }

    fn from_values(
        [
            layout,
            theme,
            frame,
            activity,
            status,
            spacing,
            shortcut,
            motion,
            reasoning,
            notifications,
        ]: [&'static str; 10],
    ) -> Self {
        Self {
            custom: None,
            fields: None,
            layout,
            theme,
            frame,
            activity,
            status,
            spacing,
            shortcut,
            motion,
            reasoning,
            notifications,
        }
    }

    fn values(self) -> [&'static str; 10] {
        [
            self.layout,
            self.theme,
            self.frame,
            self.activity,
            self.status,
            self.spacing,
            self.shortcut,
            self.motion,
            self.reasoning,
            self.notifications,
        ]
    }

    fn decode(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        if obj
            .keys()
            .any(|k| !FIELDS.iter().any(|(field, _)| k == field))
        {
            return None;
        }
        let mut custom = None;
        let mut fields = None;
        let mut values = [""; 10];
        for (i, (key, options)) in FIELDS.iter().enumerate() {
            if matches!(*key, "Motion" | "Reasoning" | "Notifications") && !obj.contains_key(*key) {
                values[i] = options[0];
                continue;
            }
            if *key == "Theme" && obj.get(*key)?.is_object() {
                custom = Some(super::themes::decode(obj.get(*key)?)?);
                values[i] = "custom";
                continue;
            }
            if *key == "Status" && obj.get(*key)?.is_array() {
                fields = Some(super::status::Fields::decode(obj.get(*key)?)?);
                values[i] = "custom";
                continue;
            }
            let input = obj.get(*key)?.as_str()?;
            values[i] = *options.iter().find(|&&s| s == input)?;
        }
        Some(Self {
            custom,
            fields,
            ..Self::from_values(values)
        })
    }

    fn encode(self) -> Value {
        let mut snapshot = Value::Object(
            FIELDS
                .iter()
                .zip(self.values())
                .map(|((k, _), v)| (k.to_string(), json!(v)))
                .collect(),
        );
        if let Some(pair) = self.custom {
            snapshot["Theme"] = super::themes::encode(pair);
        }
        if let Some(fields) = self.fields {
            snapshot["Status"] = fields.encode();
        }
        snapshot
    }

    fn apply_layout(&mut self, preset: Self) {
        if density(preset.layout) {
            self.layout = preset.layout;
            self.frame = preset.frame;
            self.activity = preset.activity;
            self.spacing = preset.spacing;
            return;
        }
        *self = Self {
            shortcut: self.shortcut,
            motion: self.motion,
            reasoning: self.reasoning,
            notifications: self.notifications,
            ..preset
        };
    }

    pub fn live_timers(self) -> bool {
        self.motion != "reduced"
    }

    pub fn running(self, title: &str, start: std::time::Instant) -> String {
        if self.live_timers() {
            super::wording::running_for(title, start.elapsed())
        } else {
            title.to_owned()
        }
    }

    pub fn appearance(self) -> Appearance {
        if let Some(pair) = self.custom {
            return Appearance::new(Theme::Custom(pair));
        }
        Appearance::new(match self.theme {
            "lagoon" => Theme::Lagoon,
            "ember" => Theme::Ember,
            "iris" => Theme::Iris,
            "paper" => Theme::Paper,
            "ink" => Theme::Ink,
            "rose" => Theme::Rose,
            _ => Theme::Native,
        })
    }

    pub fn composer(self) -> Composer {
        match self.frame {
            "rules" => Composer::Rules,
            "band" => Composer::Band,
            "box" => Composer::Box,
            _ => Composer::Bare,
        }
    }

    pub fn shortcut(self, code: KeyCode) -> bool {
        matches!(
            (self.shortcut, code),
            ("f2", KeyCode::F(2)) | ("f4", KeyCode::F(4))
        )
    }
}

#[derive(Default)]
pub(super) struct Profiles {
    data: Map<String, Value>,
    damaged: bool,
    folders: Map<String, Value>,
    workspace: String,
    pub(super) folders_damaged: bool,
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        // These names were valid profile keys before the density presets.
        && (!LAYOUTS.contains(&name) || density(name))
        && name != "active"
}

impl Profiles {
    pub fn load(dir: Option<&Path>, workspace: &Path) -> (Self, Design) {
        let (mut profiles, global) = Self::global(dir);
        let Some(dir) = dir else {
            return (profiles, global);
        };
        profiles.workspace = settings::workspace_key(workspace);
        match settings::workspace_appearance(dir) {
            Ok(folders)
                if folders.iter().all(|(key, value)| {
                    key.len() == 64
                        && key.bytes().all(|b| b.is_ascii_hexdigit())
                        && Design::decode(value).is_some()
                }) =>
            {
                profiles.folders = folders
            }
            _ => profiles.folders_damaged = true,
        }
        let design = profiles
            .folders
            .get(&profiles.workspace)
            .and_then(Design::decode)
            .unwrap_or(global);
        (profiles, design)
    }

    pub(super) fn save_workspace(&mut self, dir: &Path, design: Option<Design>) -> bool {
        if self.folders_damaged {
            return false;
        }
        let mut next = self.folders.clone();
        if let Some(design) = design {
            next.insert(self.workspace.clone(), design.encode());
        } else {
            next.remove(&self.workspace);
        }
        if settings::save_workspace_appearance(dir, &self.folders, &next).is_err() {
            return false;
        }
        self.folders = next;
        true
    }

    fn global(dir: Option<&Path>) -> (Self, Design) {
        let fallback = Design::preset("classic").unwrap();
        let Some(dir) = dir else {
            return (Self::default(), fallback);
        };
        let Ok(data) = settings::appearance(dir) else {
            return (
                Self {
                    damaged: true,
                    ..Self::default()
                },
                fallback,
            );
        };
        if data.is_empty() {
            return (Self::default(), fallback);
        }
        let active = data
            .get("active")
            .and_then(Value::as_str)
            .and_then(|k| data.get(k))
            .and_then(Design::decode);
        if let Some(design) = active
            && data
                .iter()
                .all(|(k, v)| k == "active" || (valid(k) && Design::decode(v).is_some()))
        {
            (
                Self {
                    data,
                    ..Self::default()
                },
                design,
            )
        } else {
            (
                Self {
                    damaged: true,
                    ..Self::default()
                },
                fallback,
            )
        }
    }

    pub fn damaged(&self) -> bool {
        self.damaged
    }

    pub(super) fn save(&mut self, dir: &Path, name: &str, design: Design) -> bool {
        if self.damaged || !valid(name) {
            return false;
        }
        let mut next = self.data.clone();
        next.insert("active".into(), json!(name));
        next.insert(name.into(), design.encode());
        if settings::save_appearance(dir, &self.data, &next).is_err() {
            return false;
        }
        self.data = next;
        true
    }
}

pub(super) enum Target {
    Profile(String),
    Workspace,
}

impl Target {
    pub(super) fn label(&self) -> &str {
        match self {
            Self::Profile(name) => name,
            Self::Workspace => "this workspace",
        }
    }
}

pub(super) struct Preview {
    pub initial: Design,
    // Keep colour and status edits while cycling past themed presets.
    density_base: Design,
    pub target: Option<Target>,
    row: usize,
}

impl Preview {
    fn new(initial: Design, target: Option<Target>) -> Self {
        Self {
            initial,
            density_base: initial,
            target,
            row: 0,
        }
    }

    fn fields(&self) -> usize {
        if self.target.is_some() {
            FIELDS.len()
        } else {
            8
        }
    }

    pub fn rows(&self, design: Design, space: usize, cols: usize) -> Vec<Vec<(String, Style)>> {
        let mut rows = Vec::new();
        if space >= 3 {
            let title = match &self.target {
                Some(profile) => {
                    format!(
                        "Settings · {}   {}/{}",
                        profile.label(),
                        self.row + 1,
                        self.fields()
                    )
                }
                None => "Appearance".into(),
            };
            rows.push(vec![(title, BOLD)]);
        }
        let room = space.saturating_sub(2).max(1);
        let first = self.row.saturating_sub(room - 1);
        for (i, (field, value)) in FIELDS
            .iter()
            .take(self.fields())
            .zip(design.values())
            .enumerate()
            .skip(first)
            .take(room)
        {
            let (mark, style) = if i == self.row {
                ("▸", CHOSEN)
            } else {
                (" ", Style::PLAIN)
            };
            let line = if cols < 27 {
                format!("{mark} {} {value}", field.0)
            } else if self.target.is_some() {
                format!("{mark} {:<14} {value}", field.0)
            } else {
                format!("{mark} {:<10} {value}", field.0)
            };
            let mut spans = vec![(line, style)];
            let old = self.initial.values()[i];
            if self.target.is_some() && old != value {
                let change = format!(" ← {old}");
                if axio_term::width(&spans[0].0) + axio_term::width(&change) <= cols {
                    spans.push((change, DIM));
                }
            }
            rows.push(spans);
        }
        if space >= 2 {
            let hint = if self.target.is_some() {
                if cols < 46 {
                    "Enter save · Esc undo"
                } else {
                    "↑↓ select · ←→ change · Enter save · Esc undo"
                }
            } else if cols < 37 {
                "←→ · Enter apply · Esc undo"
            } else {
                "← → change · Enter apply · Esc revert"
            };
            rows.push(vec![(hint.into(), DIM)]);
        }
        rows
    }

    pub fn edit(&mut self, design: &mut Design, code: KeyCode) {
        if let Some(i) = super::palette::navigate(self.row, self.fields(), code) {
            self.row = i;
            return;
        }
        let options = FIELDS[self.row].1;
        let custom = (self.row == 1 && self.initial.custom.is_some())
            || (self.row == 4 && self.initial.fields.is_some());
        let count = options.len() + usize::from(custom);
        let delta = match code {
            KeyCode::Left => count - 1,
            KeyCode::Right | KeyCode::Tab => 1,
            _ => return,
        };
        let mut values = design.values();
        let i = options
            .iter()
            .position(|s| *s == values[self.row])
            .unwrap_or(options.len());
        values[self.row] = options
            .get((i + delta) % count)
            .copied()
            .unwrap_or("custom");
        if self.row == 0 {
            if density(values[0]) {
                *design = self.density_base;
            }
            design.apply_layout(Design::preset(values[0]).unwrap());
        } else {
            *design = Design::from_values(values);
            if design.status == "custom" {
                design.fields = self.initial.fields;
            }
            if design.theme == "custom" {
                design.custom = self.initial.custom;
            }
            self.density_base = *design;
        }
    }
}

impl Session {
    pub(super) fn completion(&self) -> Option<String> {
        let editor = self.control.editor();
        let draft = editor.text();
        if self.picker.is_some() || self.approval.is_some() || editor.cursor() != draft.len() {
            return None;
        }
        let (command, prefix) = draft.split_once(' ')?;
        let options = match command {
            "/layout" => LAYOUTS,
            "/theme" => THEMES,
            "/composer" => FRAMES,
            "/activity" => FIELDS[3].1,
            "/keybindings" => FIELDS[6].1,
            _ => return None,
        };
        let saved = self
            .profiles
            .data
            .keys()
            .map(String::as_str)
            .filter(|name| command == "/layout" && *name != "active" && !LAYOUTS.contains(name));
        let mut hits = options
            .iter()
            .copied()
            .chain(saved)
            .filter(|value| value.starts_with(prefix));
        let first = hits.next()?;
        (first != prefix && hits.next().is_none()).then(|| first.to_owned())
    }

    pub(super) fn open_appearance(&mut self) {
        self.picker = Some(Picker::Appearance(Preview::new(self.design, None)));
        self.control.open_picker();
    }

    pub(super) fn choose_design(&mut self, name: super::Name, rest: &str, text: &str) {
        use super::Name;
        let message = match name {
            Name::Settings if rest == "reset-workspace" => {
                if self.profiles.folders_damaged || self.profiles.damaged {
                    self.transcript.notice(
                        Notice::Failure,
                        "Could not reset workspace settings. Check the user appearance files.",
                    );
                    return;
                }
                if !self.profiles.folders.contains_key(&self.profiles.workspace) {
                    self.transcript
                        .notice(Notice::Info, "No saved settings for this workspace.");
                    return;
                }
                let dir = self.start.places.config.as_deref();
                let (global, design) = Profiles::global(dir);
                if global.damaged || !dir.is_some_and(|d| self.profiles.save_workspace(d, None)) {
                    self.transcript.notice(Notice::Failure,"Could not reset workspace settings. Check the user files or restart if another session changed them.");
                    return;
                }
                self.profiles.data = global.data;
                self.design = design;
                "Using global settings for this workspace.".to_owned()
            }
            Name::Settings if rest.is_empty() || rest == "workspace" => {
                if self.profiles.folders_damaged {
                    self.transcript.notice(
                        Notice::Failure,
                        "Could not open settings. Check workspace-appearance.json.",
                    );
                    return;
                }
                let target = if rest == "workspace"
                    || self.profiles.folders.contains_key(&self.profiles.workspace)
                {
                    Target::Workspace
                } else {
                    let name = self
                        .profiles
                        .data
                        .get("active")
                        .and_then(Value::as_str)
                        .unwrap_or("default");
                    Target::Profile(name.to_owned())
                };
                self.picker = Some(Picker::Appearance(Preview::new(self.design, Some(target))));
                self.control.open_picker();
                return;
            }
            Name::Settings => {
                self.refuse(
                    text,
                    Notice::Failure,
                    "Use /settings, /settings workspace or /settings reset-workspace.",
                );
                return;
            }
            Name::Appearance if rest.is_empty() => {
                self.open_appearance();
                return;
            }
            Name::Appearance => {
                let Some(profile) = rest
                    .strip_prefix("save ")
                    .map(str::trim)
                    .filter(|name| valid(name))
                else {
                    self.refuse(
                        text,
                        Notice::Failure,
                        "Use /appearance or /appearance save NAME with a non-preset name.",
                    );
                    return;
                };
                if !self
                    .start
                    .places
                    .config
                    .as_deref()
                    .is_some_and(|dir| self.profiles.save(dir, profile, self.design))
                {
                    self.transcript.notice(Notice::Failure,"Could not save appearance. Check the user file and whether another session changed it.");
                    return;
                }
                format!("Saved appearance {profile}.")
            }
            Name::Layout if rest.is_empty() => {
                let mut names = LAYOUTS.join(", ");
                for name in self.profiles.data.keys().filter(|k| *k != "active") {
                    if !density(name) {
                        names.push_str(", ");
                        names.push_str(name);
                    }
                }
                if self.profiles.data.keys().any(|key| density(key)) {
                    names.push_str(
                        ". Saved names take priority. Use /layout preset NAME for a built-in",
                    );
                }
                format!("Layouts: {names}")
            }
            Name::Layout => {
                if let Some(design) = self.profiles.data.get(rest).and_then(Design::decode) {
                    self.design = design;
                } else if let Some(preset) =
                    Design::preset(rest.strip_prefix("preset ").unwrap_or(rest))
                {
                    self.design.apply_layout(preset);
                } else {
                    self.refuse(
                        text,
                        Notice::Failure,
                        "Unknown layout. Use /layout to list layouts.",
                    );
                    return;
                }
                format!("Layout set to {rest}.")
            }
            Name::Theme => {
                if rest.is_empty() {
                    format!(
                        "Themes: {}. Use /theme import or /theme custom #ffeebb #112233.",
                        THEMES.join(", ")
                    )
                } else if rest == "import"
                    || rest.starts_with("import ")
                    || rest.starts_with("custom ")
                {
                    match super::themes::Themes::open(self.start.places.config.as_deref(), rest) {
                        Ok(themes) => {
                            self.picker = Some(Picker::Themes(themes));
                            self.control.open_picker();
                        }
                        Err(why) => self.refuse(text, Notice::Failure, why),
                    }
                    return;
                } else if let Some(&theme) = THEMES.iter().find(|&&t| t == rest) {
                    self.design.custom = None;
                    self.design.theme = theme;
                    format!("Theme set to {rest}.")
                } else {
                    self.refuse(
                        text,
                        Notice::Failure,
                        "Unknown theme. Use /theme to list themes.",
                    );
                    return;
                }
            }
            Name::Keybindings => {
                if let Some(&key) = FIELDS[6].1.iter().find(|&&k| k == rest) {
                    self.design.shortcut = key;
                } else if !rest.is_empty() {
                    self.refuse(text, Notice::Failure, "Use /keybindings f2, f4 or off.");
                    return;
                }
                format!(
                    "Appearance shortcut: {}. Choose f2, f4 or off. {} details · {} history · {} providers · {} activity.{}",
                    self.design.shortcut,
                    self.bindings.label(axio_term::Key::ctrl('o')),
                    self.bindings.label(axio_term::Key::ctrl('r')),
                    self.bindings.label(axio_term::Key::ctrl('g')),
                    self.bindings.label(axio_term::Key::ctrl('t')),
                    self.bindings.summary()
                )
            }
            _ => unreachable!(),
        };
        self.transcript.notice(Notice::Info, &message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imported_colours_survive_other_edits_and_cycle_back() {
        let mut initial = Design::preset("inline").unwrap();
        initial.theme = "custom";
        initial.custom = axio_term::Palette::new([255; 3], [0; 3]);
        assert_eq!(Design::decode(&initial.encode()), Some(initial));
        let mut preview = Preview::new(initial, None);
        preview.row = 1;
        let mut design = initial;
        preview.edit(&mut design, KeyCode::Right);
        assert_eq!(design.theme, "native");
        assert_eq!(design.custom, None);
        preview.edit(&mut design, KeyCode::Left);
        assert_eq!(design, initial);
        preview.edit(&mut design, KeyCode::Down);
        preview.edit(&mut design, KeyCode::Right);
        assert_eq!(design.custom, initial.custom);
        assert_ne!(design.frame, initial.frame);
        let mut profile = design.encode();
        profile["Theme"]["surface"] = json!("#ffffff");
        assert!(Design::decode(&profile).is_none());
    }

    #[test]
    fn cycling_to_density_keeps_edits_made_in_the_same_preview() {
        let initial = Design::preset("classic").unwrap();
        let mut design = initial;
        let mut preview = Preview::new(initial, Some(Target::Profile("studio".into())));
        preview.row = 1;
        preview.edit(&mut design, KeyCode::Right);
        preview.edit(&mut design, KeyCode::End);
        preview.edit(&mut design, KeyCode::Right);
        preview.edit(&mut design, KeyCode::Home);
        for _ in 0..LAYOUTS.len() {
            preview.edit(&mut design, KeyCode::Right);
            if density(design.layout) {
                assert_eq!(design.theme, "lagoon");
                assert_eq!(design.notifications, "off");
            }
        }
    }

    #[test]
    fn settings_show_changed_values_and_position() {
        let initial = Design::preset("classic").unwrap();
        let mut design = initial;
        let mut preview = Preview::new(initial, Some(Target::Profile("studio".into())));
        preview.edit(&mut design, KeyCode::End);
        preview.edit(&mut design, KeyCode::Right);
        let rows = preview.rows(design, 5, 64);
        assert!(rows[0][0].0.contains("10/10"));
        assert!(
            rows[3]
                .iter()
                .map(|s| s.0.as_str())
                .collect::<String>()
                .contains("off ← bell")
        );
        preview.edit(&mut design, KeyCode::Left);
        assert_eq!(preview.rows(design, 5, 64)[3].len(), 1);
    }

    #[test]
    fn preview_always_fits_the_selected_field() {
        for layout in LAYOUTS {
            let initial = Design::preset(layout).unwrap();
            for target in [
                None,
                Some(Target::Profile("default".into())),
                Some(Target::Workspace),
            ] {
                let mut preview = Preview::new(initial, target);
                for (row, value) in initial.values().iter().take(preview.fields()).enumerate() {
                    preview.row = row;
                    for room in 1..=12 {
                        let rows = preview.rows(initial, room, 24);
                        assert!(rows.len() <= room);
                        let selected = rows.iter().find(|line| line[0].0.starts_with('▸')).unwrap();
                        assert!(selected[0].0.ends_with(value));
                        assert!(axio_term::width(&selected[0].0) <= 24);
                    }
                }
            }
        }
    }

    #[test]
    fn profiles_from_before_motion_default_to_still() {
        let design = Design::preset("inline").unwrap();
        let mut value = design.encode();
        for key in ["Motion", "Reasoning", "Notifications"] {
            value.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(Design::decode(&value), Some(design));
        value["Unknown"] = json!("bad");
        assert!(Design::decode(&value).is_none());
    }

    #[test]
    fn every_profile_round_trips_and_rejects_unknown_actions() {
        for name in LAYOUTS {
            let preset = Design::preset(name).unwrap();
            assert_eq!(Design::decode(&preset.encode()), Some(preset));
            let mut value = preset.encode();
            value["Shortcut"] = json!("approve");
            assert_eq!(Design::decode(&value), None);
        }
    }
}
