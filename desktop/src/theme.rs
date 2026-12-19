//! Named colour roles for the workspace.
//!
//! Views take every colour from here, so a palette changes in one place and
//! the tests below hold each pairing that a view draws to a contrast floor:
//! 4.5:1 for text and 3:1 for the focus ring and status marks.

use gpui::Rgba;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextSize(u8);
impl Default for TextSize {
    fn default() -> Self {
        Self(100)
    }
}
impl TextSize {
    const STEPS: [u8; 8] = [85, 90, 100, 110, 120, 130, 140, 150];
    pub fn read(n: u64) -> Option<Self> {
        let n = u8::try_from(n).ok()?;
        Self::STEPS.contains(&n).then_some(Self(n))
    }
    pub fn percent(self) -> u8 {
        self.0
    }
    pub fn factor(self) -> f32 {
        f32::from(self.0) / 100.
    }
    pub fn step(self, larger: bool) -> Self {
        let i = Self::STEPS.binary_search(&self.0).unwrap();
        let next = if larger {
            (i + 1).min(Self::STEPS.len() - 1)
        } else {
            i.saturating_sub(1)
        };
        Self(Self::STEPS[next])
    }
}

pub fn type_size(points: f32) -> gpui::Rems {
    gpui::rems(points / 16.)
}

const fn solid(rgb: u32) -> Rgba {
    tint(rgb, 0xff)
}
const fn tint(rgb: u32, alpha: u8) -> Rgba {
    Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.,
        g: ((rgb >> 8) & 0xff) as f32 / 255.,
        b: (rgb & 0xff) as f32 / 255.,
        a: alpha as f32 / 255.,
    }
}

pub const SURFACE_CANVAS: Rgba = solid(0x151822);
pub const SURFACE_PANEL: Rgba = solid(0x101115);
pub const SURFACE_RAISED: Rgba = solid(0x1c202a);
pub const SURFACE_SUNKEN: Rgba = solid(0x12141a);
pub const SURFACE_INPUT: Rgba = solid(0x1b1d23);
pub const SURFACE_PROMPT: Rgba = solid(0x20293b);
pub const SURFACE_TERMINAL: Rgba = solid(0x101217);
#[cfg(any(test, not(feature = "voice-demo")))]
pub const SURFACE_DISABLED: Rgba = solid(0x292e3a);
pub const SURFACE_SIDEBAR_START: Rgba = solid(0x142347);
pub const SURFACE_SIDEBAR_END: Rgba = solid(0x131925);
// Laid over another surface.
pub const SURFACE_TINT: Rgba = tint(0xffffff, 0x12);
pub const SURFACE_HOVER: Rgba = tint(0xffffff, 0x18);
pub const SURFACE_ACTIVE: Rgba = tint(0xffffff, 0x26);
pub const SURFACE_SELECTED: Rgba = tint(0x8caeff, 0x38);
pub const SURFACE_GRIP: Rgba = tint(0x83aaff, 0x66);

pub const TEXT_PRIMARY: Rgba = solid(0xf0f2f7);
pub const TEXT_SECONDARY: Rgba = solid(0xc1c8d8);
pub const TEXT_MUTED: Rgba = solid(0xa9b2c4);
pub const TEXT_TERMINAL: Rgba = solid(0xdbe1ef);
pub const ICON: Rgba = solid(0xc5d3f0);

pub const BORDER_DEFAULT: Rgba = solid(0x2b2e37);
pub const BORDER_SUBTLE: Rgba = solid(0x262932);
pub const BORDER_STRONG: Rgba = solid(0x5d667c);
pub const BORDER_ON_TINT: Rgba = tint(0xffffff, 0x19);

pub const ACTION_PRIMARY: Rgba = solid(0x345fcc);
pub const ACTION_PRIMARY_HOVER: Rgba = solid(0x3d69d6);
pub const ACTION_PRIMARY_ACTIVE: Rgba = solid(0x284da9);
pub const ACTION_PRIMARY_TEXT: Rgba = solid(0xffffff);
pub const ACTION_SECONDARY: Rgba = solid(0x242932);
pub const ACTION_DANGER: Rgba = solid(0x763d50);

pub const STATUS_SUCCESS_FG: Rgba = solid(0x87dfbd);
pub const STATUS_SUCCESS_BG: Rgba = solid(0x203e3b);
pub const STATUS_WARNING_FG: Rgba = solid(0xeab77e);
pub const STATUS_WARNING_BG: Rgba = solid(0x2b2933);
pub const STATUS_DANGER_FG: Rgba = solid(0xffabb2);
pub const STATUS_DANGER_BG: Rgba = solid(0x3a1d27);
pub const STATUS_INFO_FG: Rgba = solid(0x9ab9ff);
pub const STATUS_INFO_BG: Rgba = solid(0x222a3e);
pub const STATUS_NEUTRAL_FG: Rgba = solid(0x8390a8);

pub const DIFF_ADDED_BG: Rgba = solid(0x142923);
pub const DIFF_REMOVED_BG: Rgba = solid(0x351e27);
pub const DIFF_HUNK_BG: Rgba = solid(0x192239);
pub const DIFF_CONTEXT_BG: Rgba = solid(0x11141b);

// Drawn as a border inside the focused control, so it must stand out from
// the control's own fill as well as from the surface around it.
pub const FOCUS_RING: Rgba = solid(0xc2d5ff);
pub const CLEAR: Rgba = tint(0, 0);

#[cfg(test)]
mod tests {
    use super::*;

    fn over(top: Rgba, base: Rgba) -> Rgba {
        let mix = |t: f32, b: f32| t * top.a + b * (1. - top.a);
        Rgba {
            r: mix(top.r, base.r),
            g: mix(top.g, base.g),
            b: mix(top.b, base.b),
            a: 1.,
        }
    }
    fn luminance(c: Rgba) -> f32 {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }
    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    // Each opaque surface, then every state tint over the surfaces that
    // hold controls.
    fn surfaces() -> Vec<(String, Rgba)> {
        let opaque = [
            ("canvas", SURFACE_CANVAS),
            ("panel", SURFACE_PANEL),
            ("raised", SURFACE_RAISED),
            ("sunken", SURFACE_SUNKEN),
            ("input", SURFACE_INPUT),
            ("terminal", SURFACE_TERMINAL),
            ("sidebar start", SURFACE_SIDEBAR_START),
            ("sidebar end", SURFACE_SIDEBAR_END),
            ("secondary action", ACTION_SECONDARY),
            ("info", STATUS_INFO_BG),
            ("error", STATUS_DANGER_BG),
        ];
        let mut all: Vec<_> = opaque.iter().map(|(n, c)| ((*n).to_owned(), *c)).collect();
        for (state, top) in [
            ("tint", SURFACE_TINT),
            ("hover", SURFACE_HOVER),
            ("active", SURFACE_ACTIVE),
            ("selected", SURFACE_SELECTED),
        ] {
            for (name, base) in &opaque[1..8] {
                all.push((format!("{state} on {name}"), over(top, *base)));
            }
        }
        all
    }

    #[test]
    fn text_meets_the_contrast_floor_on_every_surface_it_is_drawn_on() {
        let mut pairs = Vec::new();
        for (surface, bg) in surfaces() {
            for (text, fg) in [
                ("primary", TEXT_PRIMARY),
                ("secondary", TEXT_SECONDARY),
                ("muted", TEXT_MUTED),
                ("success", STATUS_SUCCESS_FG),
                ("warning", STATUS_WARNING_FG),
                ("danger", STATUS_DANGER_FG),
                ("info", STATUS_INFO_FG),
            ] {
                pairs.push((format!("{text} on {surface}"), fg, bg));
            }
        }
        for (name, fg, bg) in [
            ("primary action", ACTION_PRIMARY_TEXT, ACTION_PRIMARY),
            ("primary hover", ACTION_PRIMARY_TEXT, ACTION_PRIMARY_HOVER),
            ("primary active", ACTION_PRIMARY_TEXT, ACTION_PRIMARY_ACTIVE),
            ("danger action", TEXT_PRIMARY, ACTION_DANGER),
            ("running action", TEXT_PRIMARY, STATUS_SUCCESS_BG),
            ("prompt", TEXT_PRIMARY, SURFACE_PROMPT),
            ("disabled action", TEXT_MUTED, SURFACE_DISABLED),
            ("terminal", TEXT_TERMINAL, SURFACE_TERMINAL),
            ("added line", STATUS_SUCCESS_FG, DIFF_ADDED_BG),
            ("removed line", STATUS_DANGER_FG, DIFF_REMOVED_BG),
            ("hunk header", STATUS_INFO_FG, DIFF_HUNK_BG),
            ("context line", TEXT_SECONDARY, DIFF_CONTEXT_BG),
            (
                "error dismiss hover",
                TEXT_PRIMARY,
                over(SURFACE_HOVER, STATUS_DANGER_BG),
            ),
            (
                "error dismiss active",
                TEXT_PRIMARY,
                over(SURFACE_ACTIVE, STATUS_DANGER_BG),
            ),
        ] {
            pairs.push((name.to_owned(), fg, bg));
        }
        let failures: Vec<_> = pairs
            .iter()
            .map(|(name, fg, bg)| (name, contrast(*fg, *bg)))
            .filter(|(_, ratio)| *ratio < 4.5)
            .map(|(name, ratio)| format!("{name}: {ratio:.2}"))
            .collect();
        assert!(failures.is_empty(), "below 4.5:1: {failures:#?}");
    }

    #[test]
    fn the_focus_ring_and_status_marks_stand_out_from_what_they_sit_on() {
        let mut pairs: Vec<_> = surfaces()
            .into_iter()
            .map(|(name, bg)| (format!("ring on {name}"), FOCUS_RING, bg))
            .collect();
        for (name, fill) in [
            ("primary action", ACTION_PRIMARY),
            ("primary hover", ACTION_PRIMARY_HOVER),
            ("primary active", ACTION_PRIMARY_ACTIVE),
            ("danger action", ACTION_DANGER),
            ("running action", STATUS_SUCCESS_BG),
            ("prompt", SURFACE_PROMPT),
        ] {
            pairs.push((format!("ring on {name}"), FOCUS_RING, fill));
        }
        pairs.push(("icon on panel".into(), ICON, SURFACE_PANEL));
        pairs.push((
            "icon on sidebar".into(),
            ICON,
            over(SURFACE_SELECTED, SURFACE_SIDEBAR_START),
        ));
        pairs.push(("neutral mark".into(), STATUS_NEUTRAL_FG, SURFACE_SUNKEN));
        pairs.push(("input edge".into(), BORDER_STRONG, SURFACE_PANEL));
        pairs.push(("icon on error".into(), ICON, STATUS_DANGER_BG));
        pairs.push((
            "ring on hovered dismiss".into(),
            FOCUS_RING,
            over(SURFACE_HOVER, STATUS_DANGER_BG),
        ));
        let failures: Vec<_> = pairs
            .iter()
            .map(|(name, fg, bg)| (name, contrast(*fg, *bg)))
            .filter(|(_, ratio)| *ratio < 3.)
            .map(|(name, ratio)| format!("{name}: {ratio:.2}"))
            .collect();
        assert!(failures.is_empty(), "below 3:1: {failures:#?}");
    }
}
