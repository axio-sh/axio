//! Shared presentation choices. Theme colours always travel with a fallback.
use crate::{Colour, Colours, Size, Style};
use std::ffi::OsString;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum Theme {
    #[default]
    Native,
    Lagoon,
    Ember,
    Iris,
    Paper,
    Ink,
    Rose,
    Custom(Palette),
}

/// A checked pair. Custom text always paints its own background.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Palette {
    accent: [u8; 3],
    surface: [u8; 3],
    indexed: [u8; 2],
}

pub(crate) fn luminance([r, g, b]: [u8; 3]) -> f64 {
    let linear = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

pub(crate) fn readable(a: [u8; 3], b: [u8; 3]) -> bool {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) >= 4.5 * (x.min(y) + 0.05)
}

fn cube(rgb: [u8; 3]) -> (u8, [u8; 3]) {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let [r, g, b] = rgb.map(|v| {
        (0..6u8)
            .min_by_key(|&i| LEVELS[i as usize].abs_diff(v))
            .unwrap()
    });
    (
        16 + 36 * r + 6 * g + b,
        [r, g, b].map(|i| LEVELS[i as usize]),
    )
}

impl Palette {
    pub fn new(accent: [u8; 3], surface: [u8; 3]) -> Option<Self> {
        if !readable(accent, surface) {
            return None;
        }
        let (fg, a) = cube(accent);
        let (bg, b) = cube(surface);
        // Quantisation can lose contrast. Preserve the surface and use
        // whichever end of the cube makes the text readable.
        let fg = if readable(a, b) {
            fg
        } else if readable([0; 3], b) {
            16
        } else {
            231
        };
        Some(Self {
            accent,
            surface,
            indexed: [fg, bg],
        })
    }

    pub fn colours(self) -> [[u8; 3]; 2] {
        [self.accent, self.surface]
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Appearance {
    pub theme: Theme,
}

impl Appearance {
    pub const fn new(theme: Theme) -> Self {
        Self { theme }
    }

    pub fn accent(self) -> Style {
        Style::PLAIN.fg(Colour::Cyan).tint(self.theme, false)
    }

    pub fn composer(self) -> Style {
        Style::PLAIN.fg(Colour::Cyan).tint(self.theme, true)
    }
}

impl Theme {
    pub(crate) fn tones(self) -> ([u8; 3], u8, [u8; 3], u8) {
        match self {
            Self::Native => unreachable!("native colours use the terminal palette"),
            Self::Custom(p) => (p.accent, p.indexed[0], p.surface, p.indexed[1]),
            Self::Lagoon => ([133, 226, 204], 116, [27, 41, 45], 235),
            Self::Ember => ([255, 186, 133], 216, [48, 35, 29], 235),
            Self::Iris => ([179, 171, 255], 147, [32, 33, 55], 235),
            Self::Paper => ([0, 86, 83], 23, [239, 236, 226], 255),
            Self::Ink => ([245, 245, 245], 255, [35, 35, 35], 235),
            Self::Rose => ([245, 168, 204], 218, [48, 31, 44], 235),
        }
    }
}

impl Colours {
    /// Only opt-in themes need extended SGR. A disabled palette stays disabled.
    pub fn extended(self, var: impl Fn(&str) -> Option<OsString>) -> Self {
        if self == Self::None {
            return self;
        }
        if var("COLORTERM")
            .is_some_and(|v| v.eq_ignore_ascii_case("truecolor") || v.eq_ignore_ascii_case("24bit"))
        {
            Self::TrueColour
        } else if var("TERM").is_some_and(|v| v.to_string_lossy().ends_with("-256color")) {
            Self::Indexed
        } else {
            self
        }
    }
}

/// Space remaining after menus and other focused components are laid out.
#[derive(Debug, PartialEq, Eq)]
pub struct FooterLayout {
    pub editor_rows: usize,
    pub show_status: bool,
}

impl Size {
    pub fn live_rows(self) -> usize {
        usize::from(self.rows / 2).max(1)
    }

    pub fn footer(self, occupied: usize, status: bool) -> FooterLayout {
        let available = self.live_rows().saturating_sub(occupied);
        let show_status = status && available >= 2;
        FooterLayout {
            editor_rows: (available - usize::from(show_status)).max(1),
            show_status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_colours_require_contrast_and_survive_quantisation() {
        assert!(Palette::new([119; 3], [255; 3]).is_none());
        let p = Palette::new([118; 3], [255; 3]).unwrap();
        assert_eq!(p.indexed, [16, 231]);
        let style = Appearance::new(Theme::Custom(p)).accent().bold();
        for (depth, expected) in [
            (
                Colours::TrueColour,
                "\x1b[0;1;38;2;118;118;118;48;2;255;255;255m",
            ),
            (Colours::Indexed, "\x1b[0;1;38;5;16;48;5;231m"),
            (Colours::Palette, "\x1b[0;1;36m"),
            (Colours::None, "\x1b[0;1m"),
        ] {
            let mut out = Vec::new();
            crate::style::sgr(&mut out, style.limit(depth));
            assert_eq!(out, expected.as_bytes());
        }
    }

    #[test]
    fn editor_survives_small_windows_and_overfull_menus() {
        for rows in 0..=80 {
            let size = Size { cols: 40, rows };
            for occupied in 0..=85 {
                for requested in [false, true] {
                    let layout = size.footer(occupied, requested);
                    let left = size.live_rows().saturating_sub(occupied);
                    assert_eq!(layout.show_status, requested && left > 1);
                    assert_eq!(
                        layout.editor_rows + usize::from(layout.show_status),
                        left.max(1)
                    );
                }
            }
        }
    }

    #[test]
    fn depth_selection_respects_opt_out() {
        for (term, hint, expected) in [
            ("xterm", "", Colours::Palette),
            ("xterm-256color", "", Colours::Indexed),
            ("xterm-256color", "TrueColor", Colours::TrueColour),
            ("screen", "24bit", Colours::TrueColour),
        ] {
            let env = |key: &str| Some(OsString::from(if key == "TERM" { term } else { hint }));
            assert_eq!(Colours::Palette.extended(env), expected);
            assert_eq!(Colours::None.extended(env), Colours::None);
        }
    }
}
