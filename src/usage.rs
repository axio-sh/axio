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

/// A turn's line in the interactive transcript, with only what is
/// known: a cost or window that is not known is left out rather than
/// shown as unknown, and never as zero. `None` when no reply reported
/// usage. [`details`] says what is unknown.
pub(crate) fn brief(turn: &Totals, session: &Totals, context: Option<&Context>) -> Option<String> {
    let mut parts = vec![tokens(turn)?];
    if let Some(spent) = turn.cost() {
        parts.push(cost(Some(spent)));
    }
    if session.replies > turn.replies
        && let Some(spent) = session.cost()
    {
        parts.push(format!("session {}", cost(Some(spent))));
    }
    if let Some(context) = context {
        parts.push(context.brief());
    }
    Some(parts.join(" · "))
}

/// The latest turn's usage, the session's and the context use, one per
/// line, saying what is unknown. `turn` is `None` after a job that was
/// no turn, such as a compaction.
pub(crate) fn details(
    turn: Option<&Totals>,
    session: &Totals,
    context: Option<&Context>,
) -> String {
    let mut lines: Vec<String> = turn
        .map(|turn| format!("Turn: {}", summary(turn)))
        .into_iter()
        .collect();
    lines.push(format!("Session: {}", summary(session)));
    if let Some((priced, subtotal)) = session.partial_cost() {
        lines.push(format!(
            "Priced subtotal: {} ({} of {} replies)",
            cost(Some(subtotal)),
            grouped(priced),
            grouped(session.replies)
        ));
    }
    lines.push(match context {
        Some(context) => format!("Context: {}", context.amount()),
        None => "Context: not measured".into(),
    });
    if let Some(used) = context
        && let Some(window) = used.window.filter(|&n| n > 0)
    {
        let filled = (u128::from(used.tokens.min(window)) * 10 / u128::from(window)) as usize;
        let prefix = if used.estimated { "~" } else { "" };
        let label = if used.tokens > window {
            "over limit"
        } else {
            "remaining"
        };
        lines.push(format!(
            "[{}{}] {prefix}{} tokens {label}",
            "#".repeat(filled),
            "-".repeat(10 - filled),
            grouped(window.abs_diff(used.tokens))
        ));
    }
    lines.join("\n")
}

fn summary(totals: &Totals) -> String {
    let replies = match totals.replies {
        0 => return "no replies".into(),
        1 => "1 reply".to_owned(),
        count => format!("{} replies", grouped(count)),
    };
    let tokens = tokens(totals).unwrap_or_else(|| "usage not reported".into());
    format!("{tokens} · {} · {replies}", cost(totals.cost()))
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

    fn context(tokens: u64, window: Option<u64>, estimated: bool) -> Context {
        Context {
            tokens,
            window,
            estimated,
        }
    }

    #[test]
    fn a_brief_line_shows_only_what_is_known() {
        let priced = reply((830, 49), Some(420), None, Some(1_616_000_000));
        let unpriced = reply((12, 6), None, None, None);
        let used = context(529, Some(2000), false);
        assert_eq!(
            brief(&priced, &priced, Some(&used)).unwrap(),
            "830 tokens in (420 cached) · 49 out · ~$0.0016 · context 529 of 2,000 tokens (26%)"
        );
        let mut session = priced;
        session.merge(&unpriced);
        // Neither the turn's nor the session's cost is known, and the
        // window is not: none of them reads as unknown or as zero.
        let line = brief(&unpriced, &session, Some(&context(18, None, false))).unwrap();
        assert_eq!(line, "12 tokens in · 6 out · context 18 tokens");
        let estimated = context(310, Some(1000), true);
        assert_eq!(
            brief(&unpriced, &unpriced, Some(&estimated)).unwrap(),
            "12 tokens in · 6 out · context ~310 of 1,000 tokens (31%)"
        );
        assert_eq!(
            brief(&unpriced, &unpriced, Some(&context(310, None, true))).unwrap(),
            "12 tokens in · 6 out · context ~310 tokens"
        );
        let mut later = priced;
        later.merge(&priced);
        assert_eq!(
            brief(&priced, &later, None).unwrap(),
            "830 tokens in (420 cached) · 49 out · ~$0.0016 · session ~$0.0032"
        );
        assert_eq!(brief(&Totals::default(), &session, Some(&used)), None);
    }

    #[test]
    fn usage_handles_full_and_exceeded_windows() {
        let show = |tokens, window| {
            details(
                None,
                &Totals::default(),
                Some(&context(tokens, Some(window), false)),
            )
        };
        assert!(show(100, 100).ends_with("[##########] 0 tokens remaining"));
        assert!(show(150, 100).ends_with("[##########] 50 tokens over limit"));
        assert!(!show(150, 0).contains('['));
    }

    #[test]
    fn details_say_honestly_what_is_unknown() {
        let priced = reply((830, 49), Some(420), None, Some(1_616_000_000));
        let unpriced = reply((12, 6), None, None, None);
        let mut session = priced;
        session.merge(&unpriced);
        assert_eq!(
            details(Some(&unpriced), &session, Some(&context(18, None, false))),
            "Turn: 12 tokens in · 6 out · cost unknown · 1 reply\n\
             Session: 842 tokens in (420 cached) · 55 out · cost unknown · 2 replies\n\
             Priced subtotal: ~$0.0016 (1 of 2 replies)\n\
             Context: 18 tokens (window unknown)"
        );
        assert_eq!(
            details(
                Some(&priced),
                &priced,
                Some(&context(529, Some(2000), true))
            ),
            "Turn: 830 tokens in (420 cached) · 49 out · ~$0.0016 · 1 reply\n\
             Session: 830 tokens in (420 cached) · 49 out · ~$0.0016 · 1 reply\n\
             Context: ~529 of 2,000 tokens (26%, estimated)\n\
             [##--------] ~1,471 tokens remaining"
        );
        // A turn that failed before any reply, and a compaction, which is
        // no turn of its own.
        assert_eq!(
            details(Some(&Totals::default()), &priced, None),
            "Turn: no replies\n\
             Session: 830 tokens in (420 cached) · 49 out · ~$0.0016 · 1 reply\n\
             Context: not measured"
        );
        assert_eq!(
            details(None, &Totals::default(), None),
            "Session: no replies\nContext: not measured"
        );
        let silent = {
            let mut totals = Totals::default();
            totals.add(&Spent {
                purpose: TURN.into(),
                provider: "test".into(),
                model: "m".into(),
                usage: None,
                cost: None,
            });
            totals
        };
        assert_eq!(
            details(None, &silent, None),
            "Session: usage not reported · cost unknown · 1 reply\nContext: not measured"
        );
    }
}
