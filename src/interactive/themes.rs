//! Explicit imports from the user catalogue. Profiles snapshot both colours.
use super::{BOLD, CHOSEN, DIM};
use axio_term::{Appearance, KeyCode, Palette, Style, Theme};
use serde_json::{Value, json};
use std::path::Path;

const FORMAT: &str = "Use #RRGGBB for accent and surface with at least 4.5:1 contrast.";

fn rgb(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub(super) fn encode(palette: Palette) -> Value {
    let [accent, surface] = palette.colours().map(hex);
    json!({"accent":accent,"surface":surface})
}

pub(super) fn decode(value: &Value) -> Option<Palette> {
    let pair = value.as_object()?;
    if pair.len() != 2 {
        return None;
    }
    Palette::new(
        rgb(pair.get("accent")?.as_str()?)?,
        rgb(pair.get("surface")?.as_str()?)?,
    )
}

pub(super) struct Themes {
    choices: Vec<(String, Palette)>,
    picked: usize,
}

impl Themes {
    pub fn open(dir: Option<&Path>, rest: &str) -> Result<Self, &'static str> {
        let mut choices = Vec::new();
        let mut picked = 0;
        if let Some(colours) = rest.strip_prefix("custom ") {
            let mut parts = colours.split_whitespace();
            let pair = Palette::new(
                rgb(parts.next().ok_or(FORMAT)?).ok_or(FORMAT)?,
                rgb(parts.next().ok_or(FORMAT)?).ok_or(FORMAT)?,
            )
            .ok_or(FORMAT)?;
            if parts.next().is_some() {
                return Err(FORMAT);
            }
            choices.push(("custom".into(), pair));
        } else {
            let name = rest.strip_prefix("import").unwrap_or_default().trim();
            let data =
                axio_runtime::settings::themes(dir.ok_or("No user configuration directory.")?)
                    .map_err(
                        |_| "Could not import user themes.json. Check the file and JSON format.",
                    )?;
            if data.is_empty() {
                return Err(
                    "No user themes. Add named colours to themes.json or try /theme custom #ffeebb #112233.",
                );
            }
            if data.len() > 64 {
                return Err("Use at most 64 themes in themes.json.");
            }
            for (key, value) in data {
                if key.is_empty()
                    || key.len() > 32
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    return Err("Use theme names of 1–32 letters, digits, hyphens or underscores.");
                }
                choices.push((key, decode(&value).ok_or(FORMAT)?));
            }
            if !name.is_empty() {
                picked = choices
                    .iter()
                    .position(|(key, _)| key == name)
                    .ok_or("Unknown user theme. Use /theme import to browse.")?;
            }
        }
        Ok(Self { choices, picked })
    }

    pub fn selected(&self) -> (&str, Palette) {
        let (name, pair) = &self.choices[self.picked];
        (name, *pair)
    }

    pub fn navigate(&mut self, code: KeyCode) {
        if let Some(row) = super::palette::navigate(self.picked, self.choices.len(), code) {
            self.picked = row;
        }
    }

    pub fn rows(&self, space: usize) -> Vec<Vec<(String, Style)>> {
        let mut rows = Vec::new();
        if space >= 3 {
            rows.push(vec![("Theme preview".into(), BOLD)]);
        }
        let room = space.saturating_sub(2).max(1);
        let first = self.picked.saturating_sub(room - 1);
        for (i, (name, pair)) in self.choices.iter().enumerate().skip(first).take(room) {
            let (mark, style) = if i == self.picked {
                ("▸", CHOSEN)
            } else {
                (" ", Style::PLAIN)
            };
            let [accent, surface] = pair.colours().map(hex);
            rows.push(vec![
                (format!("{mark} {name} "), style),
                (
                    " Aa ".into(),
                    Appearance::new(Theme::Custom(*pair)).composer(),
                ),
                (format!(" {accent} on {surface}"), DIM),
            ]);
        }
        if space >= 2 {
            rows.push(vec![("Enter apply · Esc cancel".into(), DIM)]);
        }
        rows
    }
}
