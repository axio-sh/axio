//! WCAG 2.x contrast for the pairs the design note names.
//!
//! Relative luminance matches the check in `theme.rs`. A translucent
//! foreground is composited over the background it actually sits on.
//! A translucent background is composited over the palette's background
//! first (over black, when the background token itself is translucent).
//!
//! Body text needs 4.5:1. Large text and non-text UI need 3:1.
//! Decorative borders and disabled text are listed and do not fail.
//! Tokens the design names that `theme.rs` does not have yet are listed
//! as absent, not as failures.
//!
//! Muted on hover is under 4.5:1 in both built-in themes. That is
//! recorded here; `theme.rs` is left unchanged.

use super::color::{Palette, Rgba, Token, composite_over, flatten, hsl, with_lightness};

/// Body text, and large text (18px, or 14px bold).
pub const TEXT: f32 = 4.5;
pub const LARGE: f32 = 3.0;
/// Non-text that identifies a control or a state.
pub const UI: f32 = 3.0;

/// The bar for text at the given size. Large text is 3:1.
pub fn text_bar(large: bool) -> f32 {
    if large { LARGE } else { TEXT }
}

/// Design note, section 5.1, in that note's order.
/// `None` is exempt (decorative, or disabled and shown only for reference).
const PAIRS: &[(&str, &str, Option<f32>)] = &[
    ("text", "background", Some(TEXT)),
    ("text", "surface", Some(TEXT)),
    ("text", "raised", Some(TEXT)),
    ("text", "sunken", Some(TEXT)),
    ("text_secondary", "background", Some(TEXT)),
    ("text_secondary", "surface", Some(TEXT)),
    ("text_secondary", "raised", Some(TEXT)),
    ("text_secondary", "sunken", Some(TEXT)),
    ("muted", "background", Some(TEXT)),
    ("muted", "surface", Some(TEXT)),
    ("muted", "raised", Some(TEXT)),
    ("muted", "sunken", Some(TEXT)),
    ("muted", "hover", Some(TEXT)),
    ("muted", "active", Some(TEXT)),
    ("accent", "background", Some(TEXT)),
    ("link", "background", Some(TEXT)),
    ("warning_text", "background", Some(TEXT)),
    ("error", "background", Some(TEXT)),
    ("success_text", "background", Some(TEXT)),
    ("thinking", "background", Some(TEXT)),
    ("info_text", "background", Some(TEXT)),
    ("warning_text", "ask_tint", Some(TEXT)),
    ("text", "composer_glass", Some(TEXT)),
    ("muted", "composer_glass", Some(TEXT)),
    ("warning", "background", Some(UI)),
    ("danger", "background", Some(UI)),
    ("success", "background", Some(UI)),
    ("idle", "background", Some(UI)),
    ("focus_ring", "background", Some(UI)),
    ("border_strong", "background", Some(UI)),
    ("border", "background", None),
    ("border_subtle", "background", None),
    ("on_primary", "text", Some(TEXT)),
    ("disabled", "background", None),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Pass {
        ratio: f32,
    },
    Fail {
        ratio: f32,
    },
    /// One of the two names is not a token in `theme.rs` yet.
    Absent,
    /// Listed, and not required to pass. `ratio` is set when both tokens exist.
    Exempt {
        ratio: Option<f32>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairResult {
    pub foreground: &'static str,
    pub background: &'static str,
    pub needs: Option<f32>,
    pub outcome: Outcome,
}

/// WCAG 2.x relative luminance of an opaque colour. Channels are 0 to 1.
pub fn relative_luminance(color: Rgba) -> f32 {
    let channel = |byte: u8| -> f32 {
        let v = byte as f32 / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

fn ratio(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// Contrast of `foreground` over `background`.
/// A translucent background is flattened over black.
pub fn contrast_ratio(foreground: Rgba, background: Rgba) -> f32 {
    let background = flatten(background, Rgba::BLACK);
    let foreground = composite_over(foreground, background);
    ratio(
        relative_luminance(foreground),
        relative_luminance(background),
    )
}

/// Where a pair's background is actually drawn.
fn shown_background(palette: &Palette, name: &str, color: Rgba) -> Rgba {
    if color.a == 255 {
        return color;
    }
    let canvas = if name == "background" {
        Rgba::BLACK
    } else {
        palette.get(Token::Background)
    };
    flatten(color, canvas)
}

fn measure(palette: &Palette, foreground: Rgba, background_name: &str, background: Rgba) -> f32 {
    contrast_ratio(
        foreground,
        shown_background(palette, background_name, background),
    )
}

/// Every named pair, in the design note's order.
pub fn check(palette: &Palette) -> Vec<PairResult> {
    PAIRS
        .iter()
        .copied()
        .map(|(foreground, background, needs)| PairResult {
            foreground,
            background,
            needs,
            outcome: outcome(palette, foreground, background, needs),
        })
        .collect()
}

fn outcome(palette: &Palette, foreground: &str, background: &str, needs: Option<f32>) -> Outcome {
    let fg = Token::parse(foreground).map(|token| palette.get(token));
    let bg = Token::parse(background).map(|token| palette.get(token));
    let (Some(fg), Some(bg)) = (fg, bg) else {
        return Outcome::Absent;
    };
    let ratio = measure(palette, fg, background, bg);
    match needs {
        None => Outcome::Exempt { ratio: Some(ratio) },
        Some(needs) if ratio >= needs => Outcome::Pass { ratio },
        Some(_) => Outcome::Fail { ratio },
    }
}

/// Move lightness, keeping hue, saturation and alpha, until the pair
/// passes. The result is the smaller change of the two directions.
/// `None` when neither black nor white in that hue can pass (a
/// transparent colour cannot).
pub fn nudge(foreground: Rgba, background: Rgba, minimum: f32) -> Option<Rgba> {
    nudge_targets(foreground, &[(background, minimum)])
}

fn nudge_targets(foreground: Rgba, targets: &[(Rgba, f32)]) -> Option<Rgba> {
    if targets.is_empty() || passes(foreground, targets) {
        return Some(foreground);
    }
    let toward_white = seek(foreground, targets, 1.0);
    let toward_black = seek(foreground, targets, 0.0);
    match (toward_white, toward_black) {
        (Some(lighter), Some(darker)) => {
            let origin = hsl(foreground).2;
            let lighter_step = (hsl(lighter).2 - origin).abs();
            let darker_step = (hsl(darker).2 - origin).abs();
            if lighter_step < darker_step {
                Some(lighter)
            } else {
                Some(darker)
            }
        }
        (Some(color), None) | (None, Some(color)) => Some(color),
        (None, None) => None,
    }
}

fn passes(color: Rgba, targets: &[(Rgba, f32)]) -> bool {
    targets
        .iter()
        .all(|(background, minimum)| contrast_ratio(color, *background) >= *minimum)
}

/// Closest lightness to the original, toward `end` (0 or 1), that passes.
fn seek(foreground: Rgba, targets: &[(Rgba, f32)], end: f32) -> Option<Rgba> {
    let end_color = with_lightness(foreground, end);
    if !passes(end_color, targets) {
        return None;
    }
    let mut near = hsl(foreground).2;
    let mut far = end;
    for _ in 0..24 {
        let mid = (near + far) / 2.0;
        if passes(with_lightness(foreground, mid), targets) {
            far = mid;
        } else {
            near = mid;
        }
    }
    let color = with_lightness(foreground, far);
    if passes(color, targets) {
        Some(color)
    } else if passes(end_color, targets) {
        Some(end_color)
    } else {
        None
    }
}

/// Nudge each failing foreground. Backgrounds stay put. A token that
/// cannot be made to pass is left as it was.
pub fn fix_palette(palette: Palette) -> Palette {
    let mut groups: [Vec<(Rgba, f32)>; Token::COUNT] = std::array::from_fn(|_| Vec::new());
    for row in check(&palette) {
        let Outcome::Fail { .. } = row.outcome else {
            continue;
        };
        let (Some(foreground), Some(background), Some(needs)) = (
            Token::parse(row.foreground),
            Token::parse(row.background),
            row.needs,
        ) else {
            continue;
        };
        let shown = shown_background(&palette, row.background, palette.get(background));
        groups[foreground.index()].push((shown, needs));
    }
    let mut fixed = palette;
    for token in Token::ALL {
        let targets = &groups[token.index()];
        if targets.is_empty() {
            continue;
        }
        if let Some(color) = nudge_targets(palette.get(token), targets) {
            fixed.set(token, color);
        }
    }
    fixed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row<'a>(rows: &'a [PairResult], foreground: &str, background: &str) -> &'a PairResult {
        rows.iter()
            .find(|row| row.foreground == foreground && row.background == background)
            .unwrap_or_else(|| panic!("missing {foreground} on {background}"))
    }

    #[test]
    fn named_pairs_cover_the_design_note() {
        assert_eq!(PAIRS.len(), 34);
        for palette in [Palette::light(), Palette::dark()] {
            let rows = check(&palette);
            assert_eq!(rows.len(), 34);
            let mut pass = 0;
            let mut fail = Vec::new();
            let mut absent = 0;
            let mut exempt = 0;
            for row in &rows {
                match row.outcome {
                    Outcome::Pass { .. } => pass += 1,
                    Outcome::Fail { .. } => fail.push((row.foreground, row.background)),
                    Outcome::Absent => absent += 1,
                    Outcome::Exempt { .. } => exempt += 1,
                }
            }
            // Eight required pairs pass. Muted on hover does not, in either
            // mode. Twenty-four names are not tokens yet. Border is decorative.
            assert_eq!(pass, 8, "{fail:?}");
            assert_eq!(fail, vec![("muted", "hover")]);
            assert_eq!(absent, 24);
            assert_eq!(exempt, 1);
        }
    }

    #[test]
    fn muted_on_hover_fails_body_text_and_passes_large_text() {
        for palette in [Palette::light(), Palette::dark()] {
            let rows = check(&palette);
            let muted = row(&rows, "muted", "hover");
            let Outcome::Fail { ratio } = muted.outcome else {
                panic!("muted on hover should fail at 4.5");
            };
            assert!(ratio < text_bar(false), "{ratio}");
            assert!(ratio >= text_bar(true), "{ratio}");
            assert!(matches!(
                row(&rows, "focus_ring", "background").outcome,
                Outcome::Absent
            ));
            assert_eq!(row(&rows, "focus_ring", "background").needs, Some(UI));
            assert_eq!(row(&rows, "disabled", "background").needs, None);
            let Outcome::Exempt {
                ratio: Some(border),
            } = row(&rows, "border", "background").outcome
            else {
                panic!("border is decorative and present");
            };
            assert!(border < UI, "{border}");
        }
    }

    #[test]
    fn black_on_white_is_twenty_one() {
        let ratio = contrast_ratio(Rgba::BLACK, Rgba::rgb(0xffffff));
        assert!((ratio - 21.0).abs() < 0.01, "{ratio}");
    }

    #[test]
    fn translucent_foreground_is_composited_before_the_ratio() {
        let veil = Rgba::parse("#00000080").unwrap();
        let white = Rgba::rgb(0xffffff);
        let grey = Rgba {
            r: 127,
            g: 127,
            b: 127,
            a: 255,
        };
        let flat = contrast_ratio(grey, white);
        let layered = contrast_ratio(veil, white);
        assert!((layered - flat).abs() < 0.05, "{layered} {flat}");
        assert!(layered < contrast_ratio(Rgba::BLACK, white));
    }

    #[test]
    fn nudge_is_the_smallest_lightness_that_passes() {
        let original = Rgba::rgb(0x777777);
        let white = Rgba::rgb(0xffffff);
        assert!(contrast_ratio(original, white) < TEXT);
        let fixed = nudge(original, white, TEXT).unwrap();
        assert!(contrast_ratio(fixed, white) >= TEXT);
        assert!(fixed.r < original.r);
        assert_eq!(fixed.r, fixed.g);
        assert_eq!(fixed.g, fixed.b);
        let step = fixed.r + 1;
        let closer = Rgba {
            r: step,
            g: step,
            b: step,
            a: 255,
        };
        assert!(contrast_ratio(closer, white) < TEXT, "{closer:?}");

        let already = Rgba::BLACK;
        assert_eq!(nudge(already, white, TEXT), Some(already));
        let clear = Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        };
        assert!(contrast_ratio(clear, white) < TEXT);
        assert_eq!(nudge(clear, white, TEXT), None);
    }

    #[test]
    fn fix_nudges_builtin_muted_and_nothing_else() {
        for palette in [Palette::light(), Palette::dark()] {
            let fixed = fix_palette(palette);
            assert!(
                check(&fixed)
                    .iter()
                    .all(|row| !matches!(row.outcome, Outcome::Fail { .. }))
            );
            for token in Token::ALL {
                if token == Token::Muted {
                    assert_ne!(palette.get(token), fixed.get(token));
                } else {
                    assert_eq!(palette.get(token), fixed.get(token));
                }
            }
            let before = palette.get(Token::Muted);
            let after = fixed.get(Token::Muted);
            assert!(before.r.abs_diff(after.r) <= 4);
            assert!(before.g.abs_diff(after.g) <= 4);
            assert!(before.b.abs_diff(after.b) <= 4);
            let hover = palette.get(Token::Hover);
            assert_eq!(nudge(before, hover, TEXT), Some(after));
        }
    }
}
