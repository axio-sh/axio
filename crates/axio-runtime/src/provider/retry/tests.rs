//! The planner with chosen jitter, hints and clocks, so every decision is
//! exact.

use super::*;

const RATE: Failure = Failure::Status {
    status: 429,
    class: Class::RateLimit,
};
const BUSY: Failure = Failure::Status {
    status: 529,
    class: Class::Overloaded,
};

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn delay(failure: Failure, hint: Option<Duration>, made: u32, jitter: f64) -> Option<Duration> {
    Policy::DEFAULT
        .plan(failure, hint, made, Duration::ZERO, jitter)
        .map(|retry| retry.delay)
}

#[test]
fn every_failure_has_one_decision() {
    let status = |status, class| Failure::Status { status, class };
    let transport = |kind, phase| Failure::Transport {
        kind,
        phase: Some(phase),
    };
    let cases = [
        (RATE, Some((Reason::RateLimit, Some(429), true))),
        (
            status(503, Class::Overloaded),
            Some((Reason::Overloaded, Some(503), true)),
        ),
        (BUSY, Some((Reason::Overloaded, Some(529), true))),
        (
            status(408, Class::Invalid),
            Some((Reason::Network, Some(408), true)),
        ),
        (
            Failure::Busy {
                class: Class::RateLimit,
            },
            Some((Reason::RateLimit, Some(200), true)),
        ),
        (
            Failure::Busy {
                class: Class::Overloaded,
            },
            Some((Reason::Overloaded, Some(200), true)),
        ),
        (
            transport(Kind::Network, Phase::Lookup),
            Some((Reason::Network, None, false)),
        ),
        (
            transport(Kind::Network, Phase::Connect),
            Some((Reason::Network, None, false)),
        ),
        (
            transport(Kind::Timeout, Phase::Handshake),
            Some((Reason::Network, None, false)),
        ),
        (
            transport(Kind::Network, Phase::Request),
            Some((Reason::Network, None, true)),
        ),
        (
            transport(Kind::Timeout, Phase::Request),
            Some((Reason::Network, None, true)),
        ),
        (transport(Kind::Network, Phase::Body), None),
        (transport(Kind::Timeout, Phase::Body), None),
        (transport(Kind::Tls, Phase::Handshake), None),
        (transport(Kind::Protocol, Phase::Request), None),
        (transport(Kind::Closed, Phase::Request), None),
        (transport(Kind::Cancelled, Phase::Request), None),
        (
            Failure::Transport {
                kind: Kind::Network,
                phase: None,
            },
            None,
        ),
        (status(401, Class::Authentication), None),
        (status(403, Class::Authentication), None),
        (status(429, Class::Quota), None),
        (status(402, Class::Quota), None),
        (status(400, Class::ContextLength), None),
        (status(400, Class::Invalid), None),
        (status(404, Class::Invalid), None),
        (
            status(500, Class::Server),
            Some((Reason::Server, Some(500), true)),
        ),
        (
            status(502, Class::Server),
            Some((Reason::Server, Some(502), true)),
        ),
        (
            status(504, Class::Server),
            Some((Reason::Server, Some(504), true)),
        ),
        (status(501, Class::Server), None),
        (status(500, Class::Invalid), None),
        (status(302, Class::Other), None),
        (Failure::Key, None),
        (Failure::Endpoint, None),
        (Failure::NotLoopback, None),
        (Failure::Request, None),
        (Failure::Redirect { status: 307 }, None),
        (Failure::NotStream, None),
        (Failure::Refusal, None),
        (Failure::Incomplete, None),
        (Failure::Failed, None),
        (Failure::Protocol, None),
        (Failure::Limit, None),
        (Failure::Truncated, None),
    ];
    for (failure, expected) in cases {
        let planned = Policy::DEFAULT
            .plan(failure, None, 1, Duration::ZERO, 0.5)
            .map(|retry| (retry.reason, retry.status, retry.sent));
        assert_eq!(planned, expected, "{failure:?}");
    }
}

#[test]
fn server_and_gateway_errors_are_transient() {
    let plan = |status, class| {
        Policy::DEFAULT
            .plan(
                Failure::Status { status, class },
                None,
                1,
                Duration::ZERO,
                0.5,
            )
            .map(|retry| (retry.status, retry.sent))
    };
    for status in [500, 502, 504] {
        assert_eq!(
            plan(status, Class::Server),
            Some((Some(status), true)),
            "{status}"
        );
    }
    // Not implemented, or any other server error, fails the same way again,
    // as does one that blames the request.
    for status in [501, 505, 599] {
        assert_eq!(plan(status, Class::Server), None, "{status}");
    }
    assert_eq!(plan(500, Class::Invalid), None);
}

#[test]
fn backoff_doubles_from_the_first_wait_up_to_the_most() {
    let waits: Vec<_> = (1..=7)
        .map(|made| {
            Policy {
                attempts: 10,
                ..Policy::DEFAULT
            }
            .plan(BUSY, None, made, Duration::ZERO, 1.0)
            .unwrap()
            .delay
        })
        .collect();
    assert_eq!(
        waits,
        [
            secs(2),
            secs(4),
            secs(8),
            secs(16),
            secs(30),
            secs(30),
            secs(30)
        ]
    );
}

#[test]
fn full_jitter_picks_a_share_of_the_backoff() {
    assert_eq!(delay(BUSY, None, 2, 0.0), Some(Duration::ZERO));
    assert_eq!(delay(BUSY, None, 2, 0.25), Some(secs(1)));
    assert_eq!(delay(BUSY, None, 2, 0.5), Some(secs(2)));
    assert_eq!(delay(BUSY, None, 2, 1.0), Some(secs(4)));
    // A share outside 0 to 1 is clamped rather than trusted.
    assert_eq!(delay(BUSY, None, 2, -1.0), Some(Duration::ZERO));
    assert_eq!(delay(BUSY, None, 2, 7.0), Some(secs(4)));
    assert_eq!(delay(BUSY, None, 2, f64::NAN), Some(Duration::ZERO));
}

#[test]
fn a_hint_is_waited_for_exactly_up_to_its_cap() {
    assert_eq!(delay(RATE, Some(secs(8)), 1, 0.0), Some(secs(8)));
    assert_eq!(
        delay(RATE, Some(Duration::ZERO), 1, 1.0),
        Some(Duration::ZERO)
    );
    assert_eq!(delay(RATE, Some(secs(60)), 1, 0.0), Some(secs(60)));
    // Sending sooner than asked would only fail again.
    assert_eq!(delay(RATE, Some(secs(61)), 1, 0.0), None);
    assert_eq!(delay(RATE, Some(Duration::MAX), 1, 0.0), None);
    // A hint never makes a lasting failure transient.
    let quota = Failure::Status {
        status: 429,
        class: Class::Quota,
    };
    assert_eq!(delay(quota, Some(secs(1)), 1, 0.0), None);
}

#[test]
fn the_attempts_are_bounded() {
    let plan = |made| Policy::DEFAULT.plan(RATE, None, made, Duration::ZERO, 0.0);
    assert_eq!(plan(1).map(|retry| retry.attempt), Some(2));
    assert_eq!(plan(3).map(|retry| retry.attempt), Some(4));
    assert_eq!(plan(3).map(|retry| retry.attempts), Some(4));
    assert_eq!(plan(4), None);
    assert_eq!(plan(9), None);
    let once = Policy {
        attempts: 1,
        ..Policy::DEFAULT
    };
    assert_eq!(once.plan(RATE, None, 1, Duration::ZERO, 0.0), None);
}

#[test]
fn the_waits_are_bounded_in_all() {
    let plan = |waited, hint| Policy::DEFAULT.plan(RATE, Some(hint), 2, waited, 0.0);
    assert!(plan(secs(60), secs(60)).is_some());
    assert_eq!(plan(secs(61), secs(60)), None);
    assert_eq!(
        plan(secs(120), Duration::ZERO).map(|r| r.delay),
        Some(Duration::ZERO)
    );
}

#[test]
fn the_same_inputs_give_the_same_plan() {
    let plan = || Policy::DEFAULT.plan(BUSY, None, 2, secs(3), 0.37);
    assert_eq!(plan(), plan());
    assert_eq!(
        plan(),
        Some(Retry {
            reason: Reason::Overloaded,
            status: Some(529),
            sent: true,
            broken: false,
            attempt: 3,
            attempts: 4,
            delay: secs(4).mul_f64(0.37),
        })
    );
}

#[test]
fn jitter_stays_within_its_range_and_varies() {
    let shares: Vec<f64> = (0..64).map(|_| jitter()).collect();
    assert!(shares.iter().all(|share| (0.0..1.0).contains(share)));
    assert!(shares.windows(2).any(|pair| pair[0] != pair[1]));
}

#[test]
fn retry_after_reads_seconds() {
    let now = UNIX_EPOCH + secs(1_000_000);
    assert_eq!(retry_after("8", now), Some(secs(8)));
    assert_eq!(retry_after(" 0 ", now), Some(Duration::ZERO));
    assert_eq!(retry_after("120", now), Some(secs(120)));
    assert_eq!(
        retry_after("99999999999999999999999", now),
        Some(Duration::from_secs(u64::MAX))
    );
}

#[test]
fn retry_after_reads_an_http_date_against_the_clock() {
    // 1994-11-06 08:49:37 UTC.
    let at = UNIX_EPOCH + secs(784_111_777);
    let value = "Sun, 06 Nov 1994 08:49:37 GMT";
    assert_eq!(retry_after(value, at - secs(8)), Some(secs(8)));
    assert_eq!(retry_after(value, at), Some(Duration::ZERO));
    assert_eq!(retry_after(value, at + secs(30)), Some(Duration::ZERO));
    // A leap day and a date after 2100.
    assert_eq!(
        http_date("Thu, 29 Feb 2024 00:00:00 GMT"),
        Some(1_709_164_800)
    );
    assert_eq!(
        http_date("Mon, 01 Mar 2100 12:00:00 GMT"),
        Some(4_107_585_600)
    );
}

#[test]
fn retry_after_ignores_anything_else() {
    let now = UNIX_EPOCH;
    for value in [
        "",
        "soon",
        "-1",
        "1.5",
        "+8",
        "8 seconds",
        // The weekday disagrees with the date.
        "Mon, 06 Nov 1994 08:49:37 GMT",
        // Not GMT, or not the fixed form.
        "Sun, 06 Nov 1994 08:49:37 UTC",
        "Sunday, 06-Nov-94 08:49:37 GMT",
        "Sun Nov  6 08:49:37 1994",
        "Sun, 6 Nov 1994 08:49:37 GMT",
        "Sun, 06 Nov 1994 24:00:00 GMT",
        "Sun, 06 Foo 1994 08:49:37 GMT",
        "Thu, 01 Jan 1969 00:00:00 GMT",
    ] {
        assert_eq!(retry_after(value, now), None, "{value:?}");
    }
}
