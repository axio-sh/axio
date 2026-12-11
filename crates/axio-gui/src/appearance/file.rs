//! A theme file: a name, light, dark or both, and token colours.
//!
//! The file is JSON, at most 64 KiB, and the size is checked before any
//! parse. A missing token keeps the base palette (the built-in theme on
//! import, the previous theme on reload). A key this crate does not know
//! is kept and reported; it does not reject the file. A malformed file
//! becomes the built-in theme and carries the error, and does not panic.
//!
//! Contrast failures are warnings on a theme that loaded. They are not
//! a reason to fall back.

use super::color::{Mode, Palette, Rgba, Token};
use super::contrast::{self, Outcome};
use serde_json::Value;

/// 64 KiB. Longer files are rejected before parsing.
pub const MAX_THEME_BYTES: usize = 64 * 1024;

/// Which sides of the file carry colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMode {
    Light,
    Dark,
    Both,
}

/// A key the file used that is not part of the theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unknown {
    pub path: String,
    /// The value as JSON, so a later writer can put it back.
    pub json: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    Unknown {
        path: String,
    },
    Contrast {
        mode: Mode,
        foreground: &'static str,
        background: &'static str,
        ratio: f32,
        needs: f32,
    },
}

/// A theme resolved to two palettes. `error` is set only when the file
/// was rejected and these palettes are the built-in ones.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeFile {
    pub name: String,
    pub modes: FileMode,
    pub light: Palette,
    pub dark: Palette,
    pub notices: Vec<Notice>,
    pub error: Option<String>,
    pub unknown: Vec<Unknown>,
}

impl ThemeFile {
    pub fn builtin() -> ThemeFile {
        ThemeFile {
            name: "Built-in".into(),
            modes: FileMode::Both,
            light: Palette::light(),
            dark: Palette::dark(),
            notices: Vec::new(),
            error: None,
            unknown: Vec::new(),
        }
    }

    pub fn palette(&self, mode: Mode) -> Palette {
        match mode {
            Mode::Light => self.light,
            Mode::Dark => self.dark,
        }
    }
}

/// Read a theme file onto the built-in palettes.
pub fn import(bytes: &[u8]) -> ThemeFile {
    load(bytes, Palette::light(), Palette::dark())
}

/// Read a theme file onto `light` and `dark`.
/// An invalid file ignores those bases and returns the built-in theme.
pub fn load(bytes: &[u8], light: Palette, dark: Palette) -> ThemeFile {
    if bytes.len() > MAX_THEME_BYTES {
        let len = bytes.len();
        return reject(format!("theme file is {len} bytes, over the 64 KiB limit"));
    }
    let value = match serde_json::from_slice::<Value>(bytes) {
        Ok(value) => value,
        Err(error) => return reject(format!("theme file is not valid JSON: {error}")),
    };
    let Some(object) = value.as_object() else {
        return reject("theme file must be a JSON object".into());
    };

    let mut name = None;
    let mut modes = None;
    let mut colors = None;
    let mut unknown = Vec::new();
    for (key, value) in object {
        match key.as_str() {
            "name" => name = Some(value),
            "modes" => modes = Some(value),
            "colors" => colors = Some(value),
            _ => unknown.push(kept(key, value)),
        }
    }

    let name = match name {
        None => return reject("theme file needs a name".into()),
        Some(value) => match value.as_str() {
            Some(text) if !text.trim().is_empty() => text.trim().to_string(),
            Some(_) => return reject("theme file needs a name".into()),
            None => return reject("theme file name must be a string".into()),
        },
    };
    let modes = match modes {
        Some(value) => match value.as_str() {
            Some("light") => FileMode::Light,
            Some("dark") => FileMode::Dark,
            Some("both") => FileMode::Both,
            _ => return reject("theme file modes must be light, dark or both".into()),
        },
        None => return reject("theme file needs light, dark or both".into()),
    };

    let mut light = light;
    let mut dark = dark;
    if let Some(colors) = colors {
        let Some(colors) = colors.as_object() else {
            return reject("theme file colors must be an object".into());
        };
        if let Err(message) = apply_colors(colors, modes, &mut light, &mut dark, &mut unknown) {
            return reject(message);
        }
    }

    unknown.sort_by(|left, right| left.path.cmp(&right.path));
    let mut theme = ThemeFile {
        name,
        modes,
        light,
        dark,
        notices: unknown
            .iter()
            .map(|item| Notice::Unknown {
                path: item.path.clone(),
            })
            .collect(),
        error: None,
        unknown,
    };
    theme
        .notices
        .extend(contrast_notices(Mode::Light, &theme.light));
    theme
        .notices
        .extend(contrast_notices(Mode::Dark, &theme.dark));
    theme
}

fn reject(message: String) -> ThemeFile {
    let mut theme = ThemeFile::builtin();
    theme.error = Some(message);
    theme
}

fn kept(path: &str, value: &Value) -> Unknown {
    Unknown {
        path: path.to_string(),
        json: serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()),
    }
}

fn apply_colors(
    colors: &serde_json::Map<String, Value>,
    modes: FileMode,
    light: &mut Palette,
    dark: &mut Palette,
    unknown: &mut Vec<Unknown>,
) -> Result<(), String> {
    for (key, value) in colors {
        match key.as_str() {
            "light" => apply_side(
                value,
                "colors.light",
                modes != FileMode::Dark,
                light,
                unknown,
            )?,
            "dark" => apply_side(
                value,
                "colors.dark",
                modes != FileMode::Light,
                dark,
                unknown,
            )?,
            _ => unknown.push(kept(&format!("colors.{key}"), value)),
        }
    }
    Ok(())
}

fn apply_side(
    value: &Value,
    path: &str,
    apply: bool,
    palette: &mut Palette,
    unknown: &mut Vec<Unknown>,
) -> Result<(), String> {
    let Some(map) = value.as_object() else {
        return Err(format!("theme file {path} must be an object"));
    };
    for (key, value) in map {
        let full = format!("{path}.{key}");
        if !apply {
            unknown.push(kept(&full, value));
            continue;
        }
        match Token::parse(key) {
            Some(token) => palette.set(token, color_at(&full, value)?),
            None => unknown.push(kept(&full, value)),
        }
    }
    Ok(())
}

fn color_at(path: &str, value: &Value) -> Result<Rgba, String> {
    let Some(text) = value.as_str() else {
        return Err(format!(
            "theme file {path} must be a #rgb, #rrggbb or #rrggbbaa colour"
        ));
    };
    Rgba::parse(text)
        .ok_or_else(|| format!("theme file {path} is {text:?}; use #rgb, #rrggbb or #rrggbbaa"))
}

pub fn contrast_notices(mode: Mode, palette: &Palette) -> Vec<Notice> {
    contrast::check(palette)
        .into_iter()
        .filter_map(|row| match row.outcome {
            Outcome::Fail { ratio } => Some(Notice::Contrast {
                mode,
                foreground: row.foreground,
                background: row.background,
                ratio,
                needs: row.needs.unwrap_or(contrast::TEXT),
            }),
            _ => None,
        })
        .collect()
}

/// Nudge failing colours, then rebuild the contrast warnings.
/// A parse error is left in place: fixing colours does not make a bad
/// file valid.
pub fn fix(theme: &ThemeFile) -> ThemeFile {
    let mut fixed = theme.clone();
    fixed.light = contrast::fix_palette(fixed.light);
    fixed.dark = contrast::fix_palette(fixed.dark);
    fixed
        .notices
        .retain(|notice| !matches!(notice, Notice::Contrast { .. }));
    fixed
        .notices
        .extend(contrast_notices(Mode::Light, &fixed.light));
    fixed
        .notices
        .extend(contrast_notices(Mode::Dark, &fixed.dark));
    fixed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn must(bytes: &str) -> ThemeFile {
        let theme = import(bytes.as_bytes());
        assert!(theme.error.is_none(), "{:?}", theme.error);
        theme
    }

    fn contrast_pairs(theme: &ThemeFile) -> Vec<(Mode, &str, &str)> {
        theme
            .notices
            .iter()
            .filter_map(|notice| match notice {
                Notice::Contrast {
                    mode,
                    foreground,
                    background,
                    ..
                } => Some((*mode, *foreground, *background)),
                Notice::Unknown { .. } => None,
            })
            .collect()
    }

    #[test]
    fn partial_file_fills_from_the_builtin_theme() {
        let theme =
            must(r##"{"name":" Spot ","modes":"light","colors":{"light":{"text":"#123456"}}}"##);
        assert_eq!(theme.name, "Spot");
        assert_eq!(theme.modes, FileMode::Light);
        assert_eq!(
            theme.light.get(Token::Text),
            Rgba::parse("#123456").unwrap()
        );
        assert_eq!(
            theme.light.get(Token::Background),
            Palette::light().get(Token::Background)
        );
        assert_eq!(theme.dark, Palette::dark());
    }

    #[test]
    fn unknown_keys_are_kept_and_a_bad_colour_rejects_the_whole_file() {
        let theme = must(
            r##"{"name":"Spot","modes":"both","vendor":true,"colors":{"light":{"sunken":"#123456"}}}"##,
        );
        assert_eq!(
            theme
                .unknown
                .iter()
                .map(|item| item.path.as_str())
                .collect::<Vec<_>>(),
            vec!["colors.light.sunken", "vendor"]
        );
        assert_eq!(theme.unknown[0].json, "\"#123456\"");
        assert_eq!(theme.unknown[1].json, "true");
        assert_eq!(
            theme.light.get(Token::Text),
            Palette::light().get(Token::Text)
        );
        assert!(theme.notices.iter().any(|notice| matches!(
            notice,
            Notice::Unknown { path } if path == "vendor"
        )));

        let theme = import(
            br##"{"name":"Bad","modes":"both","vendor":1,"colors":{"light":{"text":"#123456","accent":"blue"}}}"##,
        );
        let error = theme.error.expect("bad colour");
        assert!(error.contains("colors.light.accent"), "{error}");
        assert!(error.contains("#rgb"), "{error}");
        assert_eq!(theme.light, Palette::light());
        assert!(theme.unknown.is_empty());
        assert_eq!(theme.name, "Built-in");
    }

    #[test]
    fn contrast_failure_warns_and_still_loads() {
        let theme =
            must(r##"{"name":"Wash","modes":"light","colors":{"light":{"text":"#ffffff"}}}"##);
        assert!(theme.error.is_none());
        let pairs = contrast_pairs(&theme);
        assert!(pairs.contains(&(Mode::Light, "text", "background")));
        assert!(pairs.contains(&(Mode::Light, "muted", "hover")));
        assert!(pairs.contains(&(Mode::Dark, "muted", "hover")));

        let fixed = fix(&theme);
        assert!(fixed.error.is_none());
        assert!(contrast_pairs(&fixed).is_empty());
        assert_ne!(fixed.light.get(Token::Text), Rgba::rgb(0xffffff));
        assert_eq!(
            fixed.light.get(Token::Background),
            theme.light.get(Token::Background)
        );
        assert_ne!(fixed.dark.get(Token::Muted), theme.dark.get(Token::Muted));
    }

    #[test]
    fn builtin_import_of_an_empty_overlay_warns_only_about_muted_on_hover() {
        let theme = must(r#"{"name":"Plain","modes":"both"}"#);
        assert_eq!(theme.light, Palette::light());
        assert_eq!(
            contrast_pairs(&theme),
            vec![
                (Mode::Light, "muted", "hover"),
                (Mode::Dark, "muted", "hover"),
            ]
        );
    }

    #[test]
    fn size_is_checked_before_parsing() {
        let mut bytes = br#"{"name":"Pad","modes":"both"}"#.to_vec();
        bytes.resize(MAX_THEME_BYTES, b' ');
        let theme = import(&bytes);
        assert!(theme.error.is_none(), "{:?}", theme.error);
        assert_eq!(theme.name, "Pad");

        bytes.push(b' ');
        let error = import(&bytes).error.expect("over the cap");
        assert!(error.contains("65537"), "{error}");
        assert!(error.contains("64 KiB"), "{error}");
        assert!(!error.to_lowercase().contains("json"), "{error}");

        let garbage = vec![b'{'; MAX_THEME_BYTES + 1];
        let error = import(&garbage).error.expect("over the cap");
        assert!(error.contains("64 KiB"), "{error}");
        assert!(!error.to_lowercase().contains("json"), "{error}");
    }

    #[test]
    fn malformed_files_fall_back_and_do_not_panic() {
        let cases: &[(&[u8], &str)] = &[
            (b"", "not valid JSON"),
            (b"{", "not valid JSON"),
            (b"[]", "JSON object"),
            (b"null", "JSON object"),
            (&[0xff, 0xfe], "not valid JSON"),
            (br#"{"modes":"both"}"#, "needs a name"),
            (br#"{"name":"","modes":"both"}"#, "needs a name"),
            (br#"{"name":1,"modes":"both"}"#, "must be a string"),
            (br#"{"name":"N"}"#, "light, dark or both"),
            (br#"{"name":"N","modes":"blue"}"#, "light, dark or both"),
            (
                br#"{"name":"N","modes":"both","colors":[]}"#,
                "colors must be an object",
            ),
            (
                br#"{"name":"N","modes":"both","colors":{"light":"nope"}}"#,
                "colors.light must be an object",
            ),
            (
                br#"{"name":"N","modes":"both","colors":{"light":{"text":1}}}"#,
                "must be a #rgb",
            ),
        ];
        for (bytes, needle) in cases {
            let theme = import(bytes);
            let error = theme.error.expect(needle);
            assert!(error.contains(needle), "{error} missing {needle}");
            assert_eq!(theme.light, Palette::light());
            assert_eq!(theme.dark, Palette::dark());
            assert!(theme.notices.is_empty());
        }
    }

    #[test]
    fn unused_side_is_kept_and_a_custom_base_survives_untouched_tokens() {
        let theme = must(
            r##"{"name":"Day","modes":"light","colors":{"dark":{"text":"#123456"},"light":{"accent":"#000000"}}}"##,
        );
        assert_eq!(theme.dark, Palette::dark());
        assert_eq!(theme.light.get(Token::Accent), Rgba::BLACK);
        assert!(
            theme
                .unknown
                .iter()
                .any(|item| item.path == "colors.dark.text")
        );

        let mut base = Palette::light();
        base.set(Token::Accent, Rgba::parse("#123456").unwrap());
        let theme = load(
            br##"{"name":"N","modes":"light","colors":{"light":{"text":"#000000"}}}"##,
            base,
            Palette::dark(),
        );
        assert!(theme.error.is_none(), "{:?}", theme.error);
        assert_eq!(
            theme.light.get(Token::Accent),
            Rgba::parse("#123456").unwrap()
        );
        assert_eq!(theme.light.get(Token::Text), Rgba::BLACK);
        let rejected = load(b"nope", base, base);
        assert!(rejected.error.is_some());
        assert_eq!(rejected.light, Palette::light());
    }
}
