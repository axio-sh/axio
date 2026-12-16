//! Contrast decisions for foregrounds painted on the terminal background.

use crate::appearance::{luminance, readable};
use crate::{Colour, Colours, Theme};

const ACCENTS: [Theme; 6] = [
    Theme::Lagoon,
    Theme::Ember,
    Theme::Iris,
    Theme::Paper,
    Theme::Ink,
    Theme::Rose,
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Contrast {
    native: u8,
    accents: [bool; ACCENTS.len()],
}

impl Contrast {
    /// Choose the higher-contrast default, black on light or white on dark.
    pub fn light(background: [u8; 3]) -> bool {
        let l = luminance(background) + 0.05;
        l / 0.05 >= 1.05 / l
    }

    /// Missing palette entries retain the terminal's own choices.
    pub fn new(
        depth: Colours,
        background: [u8; 3],
        foreground: Option<[u8; 3]>,
        palette: [Option<[u8; 3]>; 6],
    ) -> Self {
        if foreground.is_some_and(|fg| !readable(fg, background)) {
            return Self {
                native: u8::MAX,
                accents: [true; ACCENTS.len()],
            };
        }
        let mut native = 0;
        for (i, entry) in palette.iter().enumerate() {
            if entry.is_some_and(|rgb| !readable(rgb, background)) {
                native |= 1 << (i + 1);
            }
        }
        let accents = ACCENTS.map(|theme| {
            let (rgb, index, ..) = theme.tones();
            let fg = if depth == Colours::Indexed {
                if index >= 232 {
                    [8 + 10 * (index - 232); 3]
                } else {
                    let n = index - 16;
                    [n / 36, n / 6 % 6, n % 6].map(|i| [0, 95, 135, 175, 215, 255][i as usize])
                }
            } else {
                rgb
            };
            !readable(fg, background)
        });
        Self { native, accents }
    }

    pub(crate) fn hidden(self, theme: Theme, fg: Option<Colour>) -> bool {
        if theme == Theme::Native {
            return fg.is_some_and(|c| self.native & (1 << c as u8) != 0);
        }
        ACCENTS
            .iter()
            .position(|&t| t == theme)
            .is_some_and(|i| self.accents[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Appearance, Capabilities, Style};

    #[test]
    fn contrast_tracks_each_reported_colour_and_preserves_attributes_and_surfaces() {
        for depth in [Colours::TrueColour, Colours::Indexed] {
            let mut palette = [None; 6];
            palette[0] = Some([119; 3]);
            palette[5] = Some([118; 3]);
            let caps = Capabilities {
                colours: depth,
                contrast: Contrast::new(depth, [255; 3], Some([0; 3]), palette),
                ..Default::default()
            };
            let bold = Style::PLAIN.bold();
            assert_eq!(bold.fg(Colour::Red).resolve(caps), bold);
            for c in [Colour::Green, Colour::Cyan] {
                assert_eq!(bold.fg(c).resolve(caps), bold.fg(c));
            }
            let lagoon = Appearance::new(Theme::Lagoon);
            assert_eq!(lagoon.accent().resolve(caps), Style::PLAIN);
            assert_eq!(
                lagoon.composer().resolve(caps),
                lagoon.composer().limit(depth)
            );
            assert!(!Contrast::light([0; 3]));
            assert!(Contrast::light([255; 3]));
        }
    }
}
