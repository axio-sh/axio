//! Token usage and spend: what one reply reported, what it cost, and
//! totals over a turn or a session. A count a provider did not report is
//! `None`, never zero, and so is a cost Axio cannot estimate.
//!
//! Costs are whole picodollars (10⁻¹² US dollars), so a price of up to
//! six decimal places of a dollar per million tokens is exact and sums
//! never round.

use serde::{Deserialize, Serialize};

/// The purpose of a reply that answers the user's prompt.
pub const TURN: &str = "turn";
/// The purpose of a reply that writes a compaction summary.
pub const COMPACTION: &str = "compaction";

/// Token counts of one reply, as the provider reported them. Cache reads
/// and writes are part of the input, and reasoning is part of the output.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Usage {
    #[serde(rename = "input_tokens")]
    pub input: u64,
    #[serde(rename = "output_tokens")]
    pub output: u64,
    #[serde(rename = "total_tokens")]
    pub total: u64,
    /// Input tokens read from the provider's cache.
    #[serde(rename = "cached_tokens")]
    pub cache_read: Option<u64>,
    /// Input tokens written to the provider's cache.
    #[serde(rename = "cache_write_tokens", default)]
    pub cache_write: Option<u64>,
    #[serde(rename = "reasoning_tokens")]
    pub reasoning: Option<u64>,
}

impl From<axio_openai::Usage> for Usage {
    fn from(usage: axio_openai::Usage) -> Self {
        Usage {
            input: usage.input,
            output: usage.output,
            total: usage.total,
            cache_read: usage.cached,
            cache_write: usage.cache_write,
            reasoning: usage.reasoning,
        }
    }
}

impl From<axio_anthropic::Usage> for Usage {
    fn from(usage: axio_anthropic::Usage) -> Self {
        Usage {
            input: usage.input,
            output: usage.output,
            total: usage.total,
            cache_read: usage.cached,
            cache_write: usage.cache_write,
            reasoning: None,
        }
    }
}

impl Usage {
    /// The sum, where a count either side lacks takes the other's.
    fn plus(self, other: Usage) -> Usage {
        let add = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            (a, b) => a.or(b),
        };
        Usage {
            input: self.input.saturating_add(other.input),
            output: self.output.saturating_add(other.output),
            total: self.total.saturating_add(other.total),
            cache_read: add(self.cache_read, other.cache_read),
            cache_write: add(self.cache_write, other.cache_write),
            reasoning: add(self.reasoning, other.reasoning),
        }
    }
}

/// One reply of a model: why it was requested, from which model, the
/// usage it reported and its estimated cost in picodollars.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Spent {
    /// [`TURN`], [`COMPACTION`], or a purpose a newer Axio recorded.
    pub purpose: String,
    pub provider: String,
    pub model: String,
    pub usage: Option<Usage>,
    /// Estimated from the model's prices. `None` when the reply reported
    /// no usage or a price it needs is unknown.
    pub cost: Option<u64>,
}

/// Usage and cost summed over replies.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Totals {
    pub replies: u64,
    /// Summed over the replies that reported usage. A count no reply
    /// reported stays `None`; the whole is `None` when none reported any.
    pub usage: Option<Usage>,
    picodollars: u64,
    priced: u64,
    overflow: bool,
}

impl Totals {
    pub fn add(&mut self, spent: &Spent) {
        self.merge(&Totals {
            replies: 1,
            usage: spent.usage,
            picodollars: spent.cost.unwrap_or(0),
            priced: u64::from(spent.cost.is_some()),
            overflow: false,
        });
    }

    pub fn merge(&mut self, other: &Totals) {
        self.overflow |= self.replies.checked_add(other.replies).is_none();
        self.replies = self.replies.saturating_add(other.replies);
        self.usage = match (self.usage, other.usage) {
            (Some(a), Some(b)) => Some(a.plus(b)),
            (a, b) => a.or(b),
        };
        match self.picodollars.checked_add(other.picodollars) {
            Some(sum) => self.picodollars = sum,
            None => self.overflow = true,
        }
        self.overflow |= other.overflow;
        self.priced = self.priced.saturating_add(other.priced);
    }

    /// The estimated cost in picodollars: `None` without replies, or when
    /// any reply's cost is unknown.
    pub fn cost(&self) -> Option<u64> {
        (self.replies > 0 && self.priced == self.replies && !self.overflow)
            .then_some(self.picodollars)
    }

    /// Priced reply count and subtotal in picodollars for a mix of priced
    /// and unpriced replies. Never expose an overflowed sum.
    pub fn partial_cost(&self) -> Option<(u64, u64)> {
        (self.priced > 0 && self.priced < self.replies && !self.overflow)
            .then_some((self.priced, self.picodollars))
    }
}

#[cfg(test)]
mod tests;
