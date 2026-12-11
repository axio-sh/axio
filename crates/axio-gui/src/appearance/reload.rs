//! What changed when a theme file is read again.
//!
//! The new file is laid over the previous palettes. Tokens it does not
//! mention stay as they were. An invalid file falls back to the built-in
//! theme, and the change list says why. This does not watch the disk.

use super::color::{Mode, Rgba, Token};
use super::file::{self, FileMode, ThemeFile};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Rejected(String),
    Name {
        from: String,
        to: String,
    },
    Modes {
        from: FileMode,
        to: FileMode,
    },
    Color {
        mode: Mode,
        token: Token,
        from: Rgba,
        to: Rgba,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reloaded {
    pub theme: ThemeFile,
    pub changes: Vec<Change>,
}

/// `bytes` against `previous`. The change list is the rejection, if any,
/// then the name, then the mode, then each colour that differs, light
/// tokens first in token order.
pub fn reload(bytes: &[u8], previous: &ThemeFile) -> Reloaded {
    let theme = file::load(bytes, previous.light, previous.dark);
    let mut changes = Vec::new();
    if let Some(error) = &theme.error {
        changes.push(Change::Rejected(error.clone()));
    }
    if theme.name != previous.name {
        changes.push(Change::Name {
            from: previous.name.clone(),
            to: theme.name.clone(),
        });
    }
    if theme.modes != previous.modes {
        changes.push(Change::Modes {
            from: previous.modes,
            to: theme.modes,
        });
    }
    for mode in [Mode::Light, Mode::Dark] {
        for token in Token::ALL {
            let from = previous.palette(mode).get(token);
            let to = theme.palette(mode).get(token);
            if from != to {
                changes.push(Change::Color {
                    mode,
                    token,
                    from,
                    to,
                });
            }
        }
    }
    Reloaded { theme, changes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::color::Rgba;

    fn spot() -> ThemeFile {
        let theme = file::import(
            br##"{"name":"Spot","modes":"both","colors":{"light":{"text":"#123456"}}}"##,
        );
        assert!(theme.error.is_none(), "{:?}", theme.error);
        theme
    }

    #[test]
    fn a_second_read_of_the_same_file_changes_nothing() {
        let previous = spot();
        let again = reload(
            br##"{"name":"Spot","modes":"both","colors":{"light":{"text":"#123456"}}}"##,
            &previous,
        );
        assert!(again.changes.is_empty());
        assert_eq!(
            again.theme.light.get(Token::Text),
            Rgba::parse("#123456").unwrap()
        );
    }

    #[test]
    fn an_overlay_keeps_tokens_the_new_file_does_not_mention() {
        let previous = spot();
        let reloaded = reload(
            br##"{"name":"Spot","modes":"light","colors":{"light":{"accent":"#000000"}}}"##,
            &previous,
        );
        assert_eq!(
            reloaded.changes,
            vec![
                Change::Modes {
                    from: FileMode::Both,
                    to: FileMode::Light,
                },
                Change::Color {
                    mode: Mode::Light,
                    token: Token::Accent,
                    from: previous.light.get(Token::Accent),
                    to: Rgba::BLACK,
                },
            ]
        );
        assert_eq!(
            reloaded.theme.light.get(Token::Text),
            Rgba::parse("#123456").unwrap()
        );
        assert_eq!(reloaded.theme.dark, previous.dark);
    }

    #[test]
    fn an_invalid_file_returns_to_the_builtin_theme() {
        let previous = spot();
        let reloaded = reload(b"[]", &previous);
        let error = reloaded.theme.error.clone().expect("rejected");
        assert!(error.contains("JSON object"), "{error}");
        assert_eq!(
            reloaded.theme.light,
            crate::appearance::color::Palette::light()
        );
        assert!(reloaded.changes.contains(&Change::Rejected(error)));
        assert!(reloaded.changes.iter().any(|change| matches!(
            change,
            Change::Color {
                mode: Mode::Light,
                token: Token::Text,
                ..
            }
        )));

        let builtin = ThemeFile::builtin();
        let again = reload(b"{", &builtin);
        assert!(matches!(again.changes.as_slice(), [Change::Rejected(_)]));
    }
}
