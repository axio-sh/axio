use super::*;

fn usage(input: u64, output: u64, read: Option<u64>, write: Option<u64>) -> Usage {
    Usage {
        input,
        output,
        total: input + output,
        cache_read: read,
        cache_write: write,
        reasoning: None,
    }
}

fn spent(usage: Option<Usage>, cost: Option<u64>) -> Spent {
    Spent {
        purpose: TURN.into(),
        provider: "test".into(),
        model: "m".into(),
        usage,
        cost,
    }
}

#[test]
fn totals_sum_each_count_and_keep_unreported_ones_unknown() {
    let mut totals = Totals::default();
    assert_eq!(totals.usage, None);
    assert_eq!(totals.cost(), None);
    totals.add(&spent(Some(usage(100, 10, Some(40), None)), Some(7)));
    totals.add(&spent(Some(usage(200, 20, Some(60), None)), Some(5)));
    assert_eq!(totals.replies, 2);
    assert_eq!(totals.usage, Some(usage(300, 30, Some(100), None)));
    assert_eq!(totals.cost(), Some(12));
    // A count one reply reported is summed over the replies that did.
    let mut reasoned = usage(1, 1, None, Some(3));
    reasoned.reasoning = Some(1);
    totals.add(&spent(Some(reasoned), Some(1)));
    let sum = totals.usage.unwrap();
    assert_eq!((sum.input, sum.output, sum.total), (301, 31, 332));
    assert_eq!(
        (sum.cache_read, sum.cache_write, sum.reasoning),
        (Some(100), Some(3), Some(1))
    );
    assert_eq!(totals.cost(), Some(13));
}

#[test]
fn one_unknown_cost_makes_the_total_unknown() {
    let mut totals = Totals::default();
    totals.add(&spent(Some(usage(1, 1, None, None)), Some(5)));
    totals.add(&spent(Some(usage(1, 1, None, None)), None));
    assert_eq!(totals.cost(), None);
    // A reply that reported no usage has an unknown cost too.
    let mut silent = Totals::default();
    silent.add(&spent(None, None));
    assert_eq!(silent.replies, 1);
    assert_eq!(silent.usage, None);
    assert_eq!(silent.cost(), None);
    // Merging keeps both rules.
    let mut known = Totals::default();
    known.add(&spent(Some(usage(1, 1, None, None)), Some(5)));
    let mut merged = known;
    merged.merge(&known);
    assert_eq!(merged.cost(), Some(10));
    merged.merge(&silent);
    assert_eq!(merged.replies, 3);
    assert_eq!(merged.partial_cost(), Some((2, 10)));
    assert_eq!(silent.partial_cost(), None);
    assert_eq!(known.partial_cost(), None);
    known.add(&spent(None, Some(u64::MAX)));
    merged.merge(&known);
    assert_eq!(merged.partial_cost(), None);
    assert_eq!(merged.cost(), None);
}

#[test]
fn a_saturated_count_cannot_hide_an_unpriced_reply() {
    let mut totals = Totals::default();
    totals.add(&spent(None, Some(0)));
    for _ in 0..64 {
        let same = totals;
        totals.merge(&same);
    }
    totals.add(&spent(None, None));
    assert_eq!(totals.cost(), None);
    assert_eq!(totals.partial_cost(), None);
}

#[test]
fn codec_usage_keeps_what_each_provider_reported() {
    let openai = axio_openai::Usage {
        input: 10,
        output: 5,
        total: 15,
        cached: Some(4),
        cache_write: None,
        reasoning: Some(2),
    };
    let mut expected = usage(10, 5, Some(4), None);
    expected.reasoning = Some(2);
    assert_eq!(Usage::from(openai), expected);
    let anthropic = axio_anthropic::Usage {
        input: 10,
        output: 5,
        total: 15,
        cached: Some(4),
        cache_write: Some(3),
    };
    assert_eq!(Usage::from(anthropic), usage(10, 5, Some(4), Some(3)));
}
