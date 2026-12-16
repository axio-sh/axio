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
];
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
    ("Motion", &["still", "pulse"]),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Design {
    pub layout: &'static str,
    pub theme: &'static str,
    pub frame: &'static str,
    pub activity: &'static str,
    pub status: &'static str,
    pub spacing: &'static str,
    pub shortcut: &'static str,
    pub motion: &'static str,
}

impl Design {
    fn preset(name: &str) -> Option<Self> {
        let values = match name {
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
            layout,
            theme,
            frame,
            activity,
            status,
            spacing,
            shortcut,
            motion: "still",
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
        ]: [&'static str; 8],
    ) -> Self {
        Self {
            layout,
            theme,
            frame,
            activity,
            status,
            spacing,
            shortcut,
            motion,
        }
    }

    fn values(self) -> [&'static str; 8] {
        [
            self.layout,
            self.theme,
            self.frame,
            self.activity,
            self.status,
            self.spacing,
            self.shortcut,
            self.motion,
        ]
    }

    fn decode(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        if obj.len() + usize::from(!obj.contains_key("Motion")) != FIELDS.len() {
            return None;
        }
        let mut values = [""; 8];
        for (i, (key, options)) in FIELDS.iter().enumerate() {
            if *key == "Motion" && !obj.contains_key(*key) {
                values[i] = "still";
                continue;
            }
            let input = obj.get(*key)?.as_str()?;
            values[i] = *options.iter().find(|&&s| s == input)?;
        }
        Some(Self::from_values(values))
    }

    fn encode(self) -> Value {
        Value::Object(
            FIELDS
                .iter()
                .zip(self.values())
                .map(|((k, _), v)| (k.to_string(), json!(v)))
                .collect(),
        )
    }

    pub fn appearance(self) -> Appearance {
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
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !LAYOUTS.contains(&name)
        && name != "active"
}

impl Profiles {
    pub fn load(dir: Option<&Path>) -> (Self, Design) {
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
                    damaged: false,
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

    fn save(&mut self, dir: &Path, name: &str, design: Design) -> bool {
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

pub(super) struct Preview {
    pub initial: Design,
    row: usize,
}

impl Preview {
    pub fn rows(&self, design: Design, space: usize, cols: usize) -> Vec<Vec<(String, Style)>> {
        let mut rows = Vec::new();
        if space >= 3 {
            rows.push(vec![("Appearance".into(), BOLD)]);
        }
        let room = space.saturating_sub(2).max(1);
        let first = self.row.saturating_sub(room - 1);
        for (i, (field, value)) in FIELDS
            .iter()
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
            } else {
                format!("{mark} {:<10} {value}", field.0)
            };
            rows.push(vec![(line, style)]);
        }
        if space >= 2 {
            let hint = if cols < 37 {
                "←→ · Enter apply · Esc undo"
            } else {
                "← → change · Enter apply · Esc revert"
            };
            rows.push(vec![(hint.into(), DIM)]);
        }
        rows
    }

    pub fn edit(&mut self, design: &mut Design, code: KeyCode) {
        if let Some(i) = super::palette::navigate(self.row, FIELDS.len(), code) {
            self.row = i;
            return;
        }
        let options = FIELDS[self.row].1;
        let delta = match code {
            KeyCode::Left => options.len() - 1,
            KeyCode::Right | KeyCode::Tab => 1,
            _ => return,
        };
        let mut values = design.values();
        let i = options.iter().position(|s| *s == values[self.row]).unwrap();
        values[self.row] = options[(i + delta) % options.len()];
        if self.row == 0 {
            let shortcut = design.shortcut;
            let motion = design.motion;
            *design = Design::preset(values[0]).unwrap();
            design.shortcut = shortcut;
            design.motion = motion;
        } else {
            *design = Design::from_values(values)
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
            .filter(|name| command == "/layout" && *name != "active");
        let mut hits = options
            .iter()
            .copied()
            .chain(saved)
            .filter(|value| value.starts_with(prefix));
        let first = hits.next()?;
        (first != prefix && hits.next().is_none()).then(|| first.to_owned())
    }

    pub(super) fn open_appearance(&mut self) {
        self.picker = Some(Picker::Appearance(Preview {
            initial: self.design,
            row: 0,
        }));
        self.control.open_picker();
    }

    pub(super) fn choose_design(&mut self, name: super::Name, rest: &str, text: &str) {
        use super::Name;
        let message = match name {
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
                    names.push_str(", ");
                    names.push_str(name)
                }
                format!("Layouts: {names}")
            }
            Name::Layout => {
                if let Some(preset) = Design::preset(rest) {
                    self.design = Design {
                        shortcut: self.design.shortcut,
                        motion: self.design.motion,
                        ..preset
                    };
                } else if let Some(design) = self.profiles.data.get(rest).and_then(Design::decode) {
                    self.design = design;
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
                    format!("Themes: {}", THEMES.join(", "))
                } else if let Some(&theme) = THEMES.iter().find(|&&t| t == rest) {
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
    fn preview_always_fits_the_selected_field() {
        for layout in LAYOUTS {
            let initial = Design::preset(layout).unwrap();
            for (row, value) in initial.values().iter().enumerate() {
                for room in 1..=12 {
                    let rows = Preview { initial, row }.rows(initial, room, 24);
                    assert!(rows.len() <= room);
                    let selected = rows.iter().find(|line| line[0].0.starts_with('▸')).unwrap();
                    assert!(selected[0].0.ends_with(value));
                    assert!(axio_term::width(&selected[0].0) <= 24);
                }
            }
        }
    }

    #[test]
    fn profiles_from_before_motion_default_to_still() {
        let design = Design::preset("inline").unwrap();
        let mut value = design.encode();
        value.as_object_mut().unwrap().remove("Motion");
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
