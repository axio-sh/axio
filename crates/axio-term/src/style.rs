//! Styles, the terminal capabilities that limit them, and the theme.
//!
//! Native colours follow the terminal. Optional tints degrade to the base palette.
use crate::Theme;
use std::ffi::OsString;
use std::io::Write;

/// One of the terminal's base palette colours. The terminal decides how
/// it looks.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Colour {
    Red = 1,
    Green = 2,
    Yellow = 3,
    Blue = 4,
    Magenta = 5,
    Cyan = 6,
}

const BOLD: u8 = 1;
const DIM: u8 = 2;
const UNDERLINE: u8 = 4;
const REVERSE: u8 = 8;
const ITALIC: u8 = 16;
const STRIKE: u8 = 32;

/// A terminal style with an optional theme accent and surface.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct Style {
    fg: Option<Colour>,
    attrs: u8,
    theme: Theme,
    surface: bool,
    indexed: bool,
}

impl Style {
    /// The terminal's default text.
    pub const PLAIN: Style = Style {
        fg: None,
        attrs: 0,
        theme: Theme::Native,
        surface: false,
        indexed: false,
    };

    pub const fn fg(self, colour: Colour) -> Style {
        Style {
            fg: Some(colour),
            ..self
        }
    }

    pub const fn bold(self) -> Style {
        self.with(BOLD)
    }

    pub const fn dim(self) -> Style {
        self.with(DIM)
    }

    pub const fn underline(self) -> Style {
        self.with(UNDERLINE)
    }

    pub const fn reverse(self) -> Style {
        self.with(REVERSE)
    }

    pub const fn italic(self) -> Style {
        self.with(ITALIC)
    }

    /// Crossed out.
    pub const fn strike(self) -> Style {
        self.with(STRIKE)
    }

    const fn with(self, attr: u8) -> Style {
        Style {
            attrs: self.attrs | attr,
            ..self
        }
    }

    pub(crate) fn tint(self, theme: Theme, surface: bool) -> Style {
        Self {
            theme,
            surface: matches!(theme, Theme::Custom(_)) || (surface && theme != Theme::Native),
            ..self
        }
    }

    pub(crate) fn resolve(self, caps: Capabilities) -> Style {
        let style = self.limit(caps.colours);
        if !style.surface && caps.contrast.hidden(style.theme, style.fg) {
            style.limit(Colours::None)
        } else {
            style
        }
    }

    /// The style as the terminal will show it with these colours.
    pub(crate) fn limit(self, colours: Colours) -> Style {
        match colours {
            Colours::TrueColour => self,
            Colours::Indexed => Style {
                indexed: self.theme != Theme::Native,
                ..self
            },
            Colours::Palette => self.tint(Theme::Native, false),
            Colours::None => Style {
                attrs: self.attrs,
                ..Style::PLAIN
            },
        }
    }
}

/// Writes the SGR sequence that selects `style` from any earlier state.
pub(crate) fn sgr(out: &mut Vec<u8>, style: Style) {
    out.extend_from_slice(b"\x1b[0");
    for (attr, code) in [
        (BOLD, b'1'),
        (DIM, b'2'),
        (ITALIC, b'3'),
        (UNDERLINE, b'4'),
        (REVERSE, b'7'),
        (STRIKE, b'9'),
    ] {
        if style.attrs & attr != 0 {
            out.extend_from_slice(&[b';', code]);
        }
    }
    if style.theme != Theme::Native {
        let ([r, g, b], fg, [x, y, z], bg) = style.theme.tones();
        if style.indexed {
            write!(out, ";38;5;{fg}").unwrap();
            if style.surface {
                write!(out, ";48;5;{bg}").unwrap();
            }
        } else {
            write!(out, ";38;2;{r};{g};{b}").unwrap();
            if style.surface {
                write!(out, ";48;2;{x};{y};{z}").unwrap();
            }
        }
    } else if let Some(colour) = style.fg {
        out.extend_from_slice(&[b';', b'3', b'0' + colour as u8]);
    }
    out.push(b'm');
}

/// Which colours the terminal may be sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Colours {
    /// Only attributes: bold, dim, italic, underline, reverse and
    /// crossed out.
    None,
    /// The eight base palette colours as well.
    Palette,
    Indexed,
    TrueColour,
}

/// What the renderer may send to the terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capabilities {
    pub colours: Colours,
    /// Computed once per palette report, outside the paint loop.
    pub contrast: crate::Contrast,
    /// Wrap each frame in synchronized output (DEC private mode 2026).
    /// Set it only when the terminal reports support.
    pub synchronized_output: bool,
    /// Print each change as new lines, with no repainting, cursor
    /// movement or escape sequences, for screen readers and logs.
    pub plain: bool,
}

impl Capabilities {
    /// Reads `TERM` and `NO_COLOR` through `var`. `TERM=dumb` selects
    /// plain mode, as does `plain`, the host's flag. A non-empty
    /// `NO_COLOR` leaves only attributes. Synchronized output stays off
    /// until the host learns the terminal supports it.
    pub fn from_env(var: impl Fn(&str) -> Option<OsString>, plain: bool) -> Capabilities {
        let dumb = var("TERM").is_some_and(|term| term == "dumb");
        let no_colour = var("NO_COLOR").is_some_and(|value| !value.is_empty());
        Capabilities {
            colours: if no_colour {
                Colours::None
            } else {
                Colours::Palette
            },
            synchronized_output: false,
            plain: plain || dumb,
            contrast: Default::default(),
        }
    }
}

impl Default for Capabilities {
    fn default() -> Self {
        Capabilities {
            colours: Colours::Palette,
            synchronized_output: false,
            plain: false,
            contrast: Default::default(),
        }
    }
}

/// The styles each part of the transcript uses.
pub(crate) mod theme {
    use super::{Colour, Style};

    pub const PROMPT_MARK: Style = Style::PLAIN.fg(Colour::Cyan).bold();
    pub const PROMPT: Style = Style::PLAIN.bold();
    pub const TEXT: Style = Style::PLAIN;
    pub const MARK: Style = Style::PLAIN.dim();
    /// The mark of an activity still running, which finished ones dim.
    pub const RUNNING_MARK: Style = Style::PLAIN.fg(Colour::Cyan);
    pub const RUNNING: Style = Style::PLAIN;
    pub const DONE: Style = Style::PLAIN.dim();
    pub const FAILED: Style = Style::PLAIN.fg(Colour::Red).bold();
    pub const OUTPUT: Style = Style::PLAIN;
    pub const NOTICE: Style = Style::PLAIN.dim();
    pub const FOLD: Style = Style::PLAIN.dim();
    pub const HINT: Style = Style::PLAIN.dim();
    pub const PLACEHOLDER: Style = Style::PLAIN.dim();
    /// A level-one heading in assistant text.
    pub const TITLE: Style = Style::PLAIN.bold().underline();
    pub const HEADING: Style = Style::PLAIN.bold();
    pub const CODE: Style = Style::PLAIN.fg(Colour::Cyan);
    /// A link's target, which is always shown.
    pub const LINK: Style = Style::PLAIN.underline();
    pub const TABLE_HEADER: Style = Style::PLAIN.bold();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn sgr_selects_a_style_from_any_state() {
        let mut out = Vec::new();
        sgr(&mut out, Style::PLAIN);
        sgr(&mut out, Style::PLAIN.bold().dim().underline().reverse());
        sgr(&mut out, Style::PLAIN.fg(Colour::Red).bold());
        sgr(&mut out, Style::PLAIN.strike().italic());
        assert_eq!(out, b"\x1b[0m\x1b[0;1;2;4;7m\x1b[0;1;31m\x1b[0;3;9m");
    }

    #[test]
    fn no_colour_keeps_attributes_and_drops_colour() {
        let style = Style::PLAIN.fg(Colour::Red).bold();
        assert_eq!(style.limit(Colours::None), Style::PLAIN.bold());
        assert_eq!(style.limit(Colours::Palette), style);
    }

    #[test]
    fn environment_selects_colours_and_plain_mode() {
        let caps = Capabilities::from_env(env(&[("TERM", "xterm-256color")]), false);
        assert_eq!(caps, Capabilities::default());

        let caps = Capabilities::from_env(env(&[("NO_COLOR", "1")]), false);
        assert_eq!(caps.colours, Colours::None);
        assert!(!caps.plain);

        // An empty NO_COLOR does not count.
        let caps = Capabilities::from_env(env(&[("NO_COLOR", "")]), false);
        assert_eq!(caps.colours, Colours::Palette);

        let caps = Capabilities::from_env(env(&[("TERM", "dumb")]), false);
        assert!(caps.plain);
        assert!(Capabilities::from_env(env(&[]), true).plain);
        assert!(!Capabilities::from_env(env(&[]), false).synchronized_output);
    }
}
