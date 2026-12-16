//! User-only replacements for decoded terminal keys. Translate once so
//! exchanges work without recursion and ordinary text stays ordinary text.
use axio_term::{Key, KeyCode, Modifiers, Notice, Transcript};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Default)]
pub(super) struct Bindings {
    replacements: HashMap<Key, Key>,
    changed: HashSet<Key>,
}

impl Bindings {
    pub(super) fn load(dir: Option<&Path>, transcript: &mut Transcript) -> Self {
        let Some(dir) = dir else {
            return Self::default();
        };
        let text = match super::settings::keybindings(dir) {
            Ok(text) => text,
            Err(_) => {
                transcript.notice(
                    Notice::Failure,
                    "Could not read keybindings.conf. Using default keys.",
                );
                return Self::default();
            }
        };
        Self::parse(&text).unwrap_or_else(|(line, reason)| {
            transcript.notice(
                Notice::Failure,
                &format!("keybindings.conf line {line}: {reason}. Using default keys."),
            );
            Self::default()
        })
    }

    fn parse(text: &str) -> Result<Self, (usize, &'static str)> {
        let mut bindings = Self::default();
        let mut assigned = Vec::new();
        for (index, row) in text.lines().enumerate() {
            let line = index + 1;
            let row = row.trim();
            if row.is_empty() || row.starts_with('#') {
                continue;
            }
            let (from, to) = row
                .split_once('=')
                .ok_or((line, "expected a default key and replacements"))?;
            let original = parse_key(from).ok_or((line, "invalid default key"))?;
            if !bound(original) {
                return Err((line, "unknown default shortcut"));
            }
            if !bindings.changed.insert(original) {
                return Err((line, "duplicate default shortcut"));
            }
            for name in to.split(',') {
                let key = parse_key(name).ok_or((line, "invalid replacement key"))?;
                if bindings.replacements.insert(key, original).is_some() {
                    return Err((line, "shortcut assigned twice"));
                }
                assigned.push((key, line));
            }
        }
        for (key, line) in assigned {
            if bound(key) && !bindings.changed.contains(&key) {
                return Err((line, "conflict with a default shortcut"));
            }
        }
        Ok(bindings)
    }

    pub(super) fn resolve(&self, key: Key) -> Option<Key> {
        self.replacements
            .get(&key)
            .copied()
            .or_else(|| (!self.changed.contains(&key)).then_some(key))
    }

    pub(super) fn label(&self, key: Key) -> String {
        if !self.changed.contains(&key) {
            return label(key);
        }
        let mut names: Vec<_> = self
            .replacements
            .iter()
            .filter_map(|(k, &v)| (v == key).then_some(k))
            .map(|k| label(*k))
            .collect();
        names.sort();
        names.join(", ")
    }

    pub(super) fn summary(&self) -> String {
        let mut rows: Vec<_> = self
            .changed
            .iter()
            .map(|&k| format!("\n{k} → {}", self.label(k)))
            .collect();
        rows.sort();
        rows.concat()
    }
}

fn label(key: Key) -> String {
    if let (KeyCode::Char(c), Modifiers::CTRL) = (key.code, key.mods)
        && c.is_ascii_alphabetic()
    {
        return format!("Ctrl+{}", c.to_ascii_uppercase());
    }
    key.to_string()
}

fn bound(key: Key) -> bool {
    use KeyCode::*;
    match (key.code, key.mods) {
        (F(2 | 3 | 4 | 6), Modifiers::NONE) => true,
        (F(_), _) => false,
        (Char(c), Modifiers::CTRL) => "abdefghjknoprstuwxyz_/-".contains(c),
        (Char(c), Modifiers::ALT) => "bdfy".contains(c),
        (Char('-'), m) => m == Modifiers::CTRL | Modifiers::SHIFT,
        (Char(_), _) => false,
        (_, Modifiers::NONE) => true,
        (Left | Right | Backspace, Modifiers::SHIFT)
        | (Enter, Modifiers::ALT | Modifiers::SHIFT)
        | (Left | Right | Backspace | Delete, Modifiers::ALT | Modifiers::CTRL)
        | (Home | End, Modifiers::CTRL) => true,
        _ => false,
    }
}

fn parse_key(raw: &str) -> Option<Key> {
    use KeyCode::*;
    let name = raw.trim().to_ascii_lowercase();
    let mut parts = name.split('+').rev();
    let code = match parts.next()? {
        "enter" => Enter,
        "escape" | "esc" => Escape,
        "tab" => Tab,
        "up" => Up,
        "down" => Down,
        "left" => Left,
        "right" => Right,
        "home" => Home,
        "end" => End,
        "pageup" => PageUp,
        "pagedown" => PageDown,
        "backspace" => Backspace,
        "delete" => Delete,
        "space" => Char(' '),
        c if c.len() == 1 && c.as_bytes()[0].is_ascii_graphic() => Char(c.chars().next()?),
        f => F(f
            .strip_prefix('f')?
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=12).contains(n))?),
    };
    let mut mods = Modifiers::NONE;
    for part in parts {
        let modifier = match part {
            "ctrl" => Modifiers::CTRL,
            "alt" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            _ => return None,
        };
        if mods.contains(modifier) {
            return None;
        }
        mods = mods | modifier;
    }
    let key = Key::new(code, mods);
    if key == Key::ctrl('c')
        || (matches!(code, Char(_)) && mods.without(Modifiers::SHIFT).is_empty())
    {
        return None;
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchanges_are_single_step_and_conflicts_fail_closed() {
        let keys = Bindings::parse("Ctrl+O = Ctrl+R\nCtrl+R = Ctrl+O, F9").unwrap();
        assert_eq!(keys.resolve(Key::ctrl('o')), Some(Key::ctrl('r')));
        assert_eq!(keys.resolve(Key::ctrl('r')), Some(Key::ctrl('o')));
        assert_eq!(keys.resolve(Key::ctrl('c')), Some(Key::ctrl('c')));
        for line in [
            "Ctrl+R=Ctrl+C",
            "Ctrl+C=F9",
            "Ctrl+R=Ctrl+O",
            "F3=a",
            "Ctrl+R=F8,F8",
            "F3=F13",
            "Ctrl+R=Ctrl+Ctrl+F8",
        ] {
            assert_eq!(
                Bindings::parse(&format!("# shortcuts\n{line}"))
                    .err()
                    .unwrap()
                    .0,
                2
            );
        }
    }
}
