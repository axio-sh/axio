//! Edit an unsent draft in a foreground program chosen by the user.
use super::{Notice, Session};
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: u64 = 8 * 1024 * 1024;

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> io::Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("axio-draft-{}-{stamp}", std::process::id()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Accept quoted paths and arguments without evaluating shell syntax.
fn editor(value: &str) -> Option<Command> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    for c in value.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if matches!(c, '\'' | '"') => quote = Some(c),
            None if c.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if quote.is_some() {
        return None;
    }
    if !word.is_empty() {
        words.push(word);
    }
    let (program, args) = words.split_first()?;
    let mut cmd = Command::new(program);
    cmd.args(args);
    Some(cmd)
}

fn saved(path: &std::path::Path) -> io::Result<String> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text.replace("\r\n", "\n"))
}

impl Session {
    pub(super) fn external_editor(&mut self) -> io::Result<()> {
        let command = ["VISUAL", "EDITOR"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|v| !v.trim().is_empty());
        let Some(mut command) = command.as_deref().and_then(editor) else {
            self.transcript
                .notice(Notice::Info, "Set VISUAL or EDITOR to edit a draft.");
            return Ok(());
        };
        let original = self.control.editor().expanded();
        let Ok(scratch) = Scratch::create() else {
            self.transcript
                .notice(Notice::Failure, "Could not create a private draft folder.");
            return Ok(());
        };
        let path = scratch.0.join("draft.md");
        if original.len() as u64 > LIMIT || fs::write(&path, &original).is_err() {
            self.transcript.notice(
                Notice::Failure,
                "Could not prepare draft for editing (8 MiB limit).",
            );
            return Ok(());
        }
        self.prepare_view()?;
        let result = self
            .terminal
            .with_restored(|| command.arg(&path).status())?;
        self.colours.reenter();
        let (kind, message) = match result {
            Err(_) => (
                Notice::Failure,
                "Could not start editor. Check VISUAL or EDITOR.",
            ),
            Ok(status) if !status.success() => (Notice::Failure, "Editor failed. Draft unchanged."),
            Ok(_) => match saved(&path) {
                Err(_) => (
                    Notice::Failure,
                    "Could not read the saved draft. Use UTF-8 up to 8 MiB.",
                ),
                Ok(text) if text == original => (Notice::Info, "Draft unchanged."),
                Ok(text) => {
                    self.control.editor_mut().set_text(&text);
                    (Notice::Info, "Draft updated. Enter sends · Ctrl+_ undoes")
                }
            },
        };
        self.transcript.notice(kind, message);
        Ok(())
    }
}
