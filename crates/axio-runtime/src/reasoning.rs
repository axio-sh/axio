//! Reasoning levels: one scale from off to max. A level is chosen by flag,
//! setting or command and clamped to the levels the model registry, or a
//! user's endpoint, records for the model. Each provider sends it as its
//! wire format names it. A model whose levels are unknown gets none, so a
//! request never carries a field the model might refuse.

use std::fmt;

/// A reasoning level, in increasing order of effort.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Level {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Level {
    pub const ALL: [Level; 7] = [
        Level::Off,
        Level::Minimal,
        Level::Low,
        Level::Medium,
        Level::High,
        Level::Xhigh,
        Level::Max,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Minimal => "minimal",
            Level::Low => "low",
            Level::Medium => "medium",
            Level::High => "high",
            Level::Xhigh => "xhigh",
            Level::Max => "max",
        }
    }

    pub fn parse(name: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|level| level.name() == name)
    }

    /// The level of `supported` nearest this one, the higher of two as
    /// near, or `None` when there is none.
    pub fn nearest(self, supported: &[Level]) -> Option<Level> {
        let distance = |level: &Level| (*level as i8 - self as i8).unsigned_abs();
        supported
            .iter()
            .copied()
            .min_by_key(|level| (distance(level), std::cmp::Reverse(*level)))
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a choice of level comes to for one model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Applied {
    /// The level the flag, setting or command asked for, if any.
    pub requested: Option<Level>,
    /// The level requests carry, or `None` when they carry none and the
    /// model uses its default.
    pub sent: Option<Level>,
}

/// Applies `requested` to a model with these `levels`, in increasing
/// order, or levels that are unknown. Only a known level is sent.
pub fn apply(requested: Option<Level>, levels: Option<&[Level]>) -> Applied {
    Applied {
        requested,
        sent: requested
            .zip(levels)
            .and_then(|(level, levels)| level.nearest(levels)),
    }
}

/// The levels for a list in text: `a, b and c`.
pub fn listed(levels: &[Level]) -> String {
    match levels {
        [] => String::new(),
        [only] => only.name().to_owned(),
        [rest @ .., last] => {
            let rest: Vec<&str> = rest.iter().map(|level| level.name()).collect();
            format!("{} and {last}", rest.join(", "))
        }
    }
}

#[cfg(test)]
mod tests;
