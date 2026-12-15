//! How usage and spend read on a terminal and on stderr: tokens in, with
//! the cache reads and writes among them, tokens out and the estimated
//! cost, such as `830 tokens in (420 cached) · 49 out · ~$0.0016`. A cost
//! Axio cannot estimate reads `cost unknown`, never `$0`.

use axio_runtime::usage::Totals;

use crate::compaction::Context;
use crate::context::grouped;

const PER_DOLLAR: u64 = 1_000_000_000_000;

/// A turn's usage and cost, followed by the session's cost when earlier
/// replies count too, and the context use the turn ended with. `None`
/// when no reply reported usage, so a turn that failed before any reply
/// still says why in one line.
pub(crate) fn line(turn: &Totals, session: &Totals, context: Option<&Context>) -> Option<String> {
    let mut line = format!("{} · {}", tokens(turn)?, cost(turn.cost()));
    if session.replies > turn.replies {
        line.push_str(&format!(" · session {}", cost(session.cost())));
    }
    if let Some(context) = context {
        line.push_str(&format!(" · {}", context.shown()));
    }
    Some(line)
}

/// A session's usage and cost in all, for the exit line.
pub(crate) fn total(session: &Totals) -> Option<String> {
    Some(format!(
        "This session used {} · {}",
        tokens(session)?,
        cost(session.cost())
    ))
}

fn tokens(totals: &Totals) -> Option<String> {
    let usage = totals.usage?;
    let cache: Vec<String> = [(usage.cache_read, "cached"), (usage.cache_write, "written")]
        .into_iter()
        .filter_map(|(count, name)| {
            count
                .filter(|&count| count > 0)
                .map(|count| format!("{} {name}", grouped(count)))
        })
        .collect();
    let cache = match cache.is_empty() {
        true => String::new(),
        false => format!(" ({})", cache.join(", ")),
    };
    Some(format!(
        "{} tokens in{cache} · {} out",
        grouped(usage.input),
        grouped(usage.output)
    ))
}

/// An estimate in US dollars: four decimal places under a dollar, two
/// from a dollar up, and a bound below a hundredth of a cent.
pub(crate) fn cost(picodollars: Option<u64>) -> String {
    let Some(picodollars) = picodollars else {
        return "cost unknown".into();
    };
    let tenths_of_millis = rounded(picodollars, PER_DOLLAR / 10_000);
    match picodollars {
        0 => "$0".into(),
        _ if tenths_of_millis == 0 => "<$0.0001".into(),
        _ if tenths_of_millis < 10_000 => format!("~$0.{tenths_of_millis:04}"),
        _ => {
            let cents = rounded(picodollars, PER_DOLLAR / 100);
            format!("~${}.{:02}", grouped(cents / 100), cents % 100)
        }
    }
}

/// `amount / unit`, rounded half up.
fn rounded(amount: u64, unit: u64) -> u64 {
    amount / unit + u64::from(amount % unit >= unit.div_ceil(2))
}

#[cfg(test)]
mod tests {
    use axio_runtime::usage::{Spent, TURN, Usage};

    use super::*;

    /// The totals of one reply with these counts and cost.
    fn reply(
        (input, output): (u64, u64),
        read: Option<u64>,
        write: Option<u64>,
        cost: Option<u64>,
    ) -> Totals {
        let mut totals = Totals::default();
        totals.add(&Spent {
            purpose: TURN.into(),
            provider: "test".into(),
            model: "m".into(),
            usage: Some(Usage {
                input,
                output,
                total: input + output,
                cache_read: read,
                cache_write: write,
                reasoning: None,
            }),
            cost,
        });
        totals
    }

    #[test]
    fn costs_read_as_estimates_and_unknown_is_never_zero() {
        let dollars = |amount: f64| (amount * 1e12).round() as u64;
        assert_eq!(cost(None), "cost unknown");
        assert_eq!(cost(Some(0)), "$0");
        assert_eq!(cost(Some(1)), "<$0.0001");
        assert_eq!(cost(Some(dollars(0.000049))), "<$0.0001");
        assert_eq!(cost(Some(dollars(0.00005))), "~$0.0001");
        assert_eq!(cost(Some(dollars(0.002314))), "~$0.0023");
        assert_eq!(cost(Some(dollars(0.99994))), "~$0.9999");
        assert_eq!(cost(Some(dollars(0.99995))), "~$1.00");
        assert_eq!(cost(Some(dollars(12.345))), "~$12.35");
        assert_eq!(cost(Some(dollars(1234.5))), "~$1,234.50");
    }

    #[test]
    fn a_turn_line_shows_cache_counts_that_were_reported() {
        let turn = reply((830, 49), Some(420), None, Some(1_616_000_000));
        assert_eq!(
            line(&turn, &turn, None).unwrap(),
            "830 tokens in (420 cached) · 49 out · ~$0.0016"
        );
        let written = reply((1250, 101), Some(0), Some(490), None);
        assert_eq!(
            line(&written, &written, None).unwrap(),
            "1,250 tokens in (490 written) · 101 out · cost unknown"
        );
        let mut session = reply((1, 1), None, None, Some(5));
        session.merge(&turn);
        assert_eq!(
            line(&turn, &session, None).unwrap(),
            "830 tokens in (420 cached) · 49 out · ~$0.0016 · session ~$0.0016"
        );
        assert_eq!(
            total(&session).unwrap(),
            "This session used 831 tokens in (420 cached) · 50 out · ~$0.0016"
        );
        assert_eq!(line(&Totals::default(), &session, None), None);
        assert_eq!(total(&Totals::default()), None);
    }
}
