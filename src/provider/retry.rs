//! How a request the provider sends again is shown: one line on stderr
//! for `axio ask`, and a footer row that counts down in the interactive
//! session.

use std::time::Duration;

use axio_runtime::provider::{Reason, Retry};

/// The line for a wait, such as `Rate limited by openai (status 429) ·
/// retrying in 8 s (attempt 2 of 4)`, or `The reply from anthropic ended
/// early · discarding the partial reply · retrying in 2 s (attempt 2 of
/// 4)` for a reply that broke off. `left` is the wait still to come,
/// shown in whole seconds rounded up so it reads `now` only once it is
/// over. Omit it to hide the countdown. `status` adds the failed attempt's error status.
pub(crate) fn retrying(name: &str, retry: &Retry, left: Option<Duration>, status: bool) -> String {
    let cause = match retry.reason {
        Reason::RateLimit => format!("Rate limited by {name}"),
        Reason::Overloaded => format!("{name} is overloaded"),
        Reason::Server => format!("{name} had a server error"),
        Reason::Network if retry.broken => format!("Connection to {name} failed during the reply"),
        Reason::Network => format!("Connection to {name} failed"),
        Reason::Truncated => format!("The reply from {name} ended early"),
        Reason::ContextLength => format!("The request was too long for {name}"),
    };
    // What the reply streamed is gone; the next attempt starts afresh.
    let discarded = if retry.broken {
        " · discarding the partial reply"
    } else {
        ""
    };
    // A stream that reported the failure came with status 200, which says
    // nothing about it.
    let status = match retry.status {
        Some(code) if status && code >= 400 => format!(" (status {code})"),
        _ => String::new(),
    };
    let wait = match left.map(|d| d.as_secs() + u64::from(d.subsec_nanos() > 0)) {
        None => "waiting to retry".to_owned(),
        Some(0) => "retrying now".to_owned(),
        Some(seconds) => format!("retrying in {seconds} s"),
    };
    let (attempt, attempts) = (retry.attempt, retry.attempts);
    format!("{cause}{status}{discarded} · {wait} (attempt {attempt} of {attempts})")
}

#[cfg(test)]
mod tests {
    use axio_runtime::provider::{Class, Failure};
    use axio_runtime::{Kind, Phase};

    use super::*;
    use crate::provider::explain;

    fn retry(reason: Reason, status: Option<u16>) -> Retry {
        Retry {
            reason,
            status,
            sent: true,
            broken: false,
            attempt: 2,
            attempts: 4,
            delay: Duration::from_secs(8),
        }
    }

    #[test]
    fn a_wait_names_its_cause_and_counts_down_in_whole_seconds() {
        let limited = retry(Reason::RateLimit, Some(429));
        assert_eq!(
            retrying("openai", &limited, None, false),
            "Rate limited by openai · waiting to retry (attempt 2 of 4)"
        );
        let line = |left, status| retrying("openai", &limited, Some(left), status);
        assert_eq!(
            line(Duration::from_secs(8), true),
            "Rate limited by openai (status 429) · retrying in 8 s (attempt 2 of 4)"
        );
        assert_eq!(
            line(Duration::from_millis(7_200), false),
            "Rate limited by openai · retrying in 8 s (attempt 2 of 4)"
        );
        assert_eq!(
            line(Duration::from_millis(1), false),
            "Rate limited by openai · retrying in 1 s (attempt 2 of 4)"
        );
        assert_eq!(
            line(Duration::ZERO, true),
            "Rate limited by openai (status 429) · retrying now (attempt 2 of 4)"
        );
        // A stream that reported the overload came with status 200.
        assert_eq!(
            retrying(
                "anthropic",
                &retry(Reason::Overloaded, Some(200)),
                Some(Duration::ZERO),
                true
            ),
            "anthropic is overloaded · retrying now (attempt 2 of 4)"
        );
        assert_eq!(
            retrying(
                "openai",
                &retry(Reason::Server, Some(502)),
                Some(Duration::from_secs(4)),
                true
            ),
            "openai had a server error (status 502) · retrying in 4 s (attempt 2 of 4)"
        );
        assert_eq!(
            retrying(
                "local",
                &retry(Reason::Network, None),
                Some(Duration::from_secs(2)),
                true
            ),
            "Connection to local failed · retrying in 2 s (attempt 2 of 4)"
        );
    }

    #[test]
    fn a_reply_that_broke_off_says_its_partial_reply_is_discarded() {
        let broken = |reason| Retry {
            broken: true,
            ..retry(reason, Some(200))
        };
        let line =
            |reason, name| retrying(name, &broken(reason), Some(Duration::from_secs(2)), true);
        assert_eq!(
            line(Reason::Truncated, "opencode-go"),
            "The reply from opencode-go ended early · discarding the partial reply · \
             retrying in 2 s (attempt 2 of 4)"
        );
        assert_eq!(
            line(Reason::Network, "anthropic"),
            "Connection to anthropic failed during the reply · discarding the partial reply · \
             retrying in 2 s (attempt 2 of 4)"
        );
        assert_eq!(
            line(Reason::Overloaded, "anthropic"),
            "anthropic is overloaded · discarding the partial reply · retrying in 2 s \
             (attempt 2 of 4)"
        );
    }

    #[test]
    fn the_final_failure_says_how_many_attempts_were_made() {
        let overloaded = Failure::Status {
            status: 529,
            class: Class::Overloaded,
        };
        assert_eq!(
            explain(overloaded, None, 1),
            "The provider is overloaded (status 529). Try again later."
        );
        assert_eq!(
            explain(overloaded, None, 4),
            "The provider is overloaded (status 529) after 4 attempts. Try again later."
        );
        let refused = Failure::Status {
            status: 401,
            class: Class::Authentication,
        };
        assert_eq!(
            explain(refused, Some("OPENAI_API_KEY"), 2),
            "The provider refused the API key in OPENAI_API_KEY (status 401) after 2 attempts."
        );
        let other = Failure::Status {
            status: 418,
            class: Class::Other,
        };
        assert_eq!(
            explain(other, None, 2),
            "The provider answered with status 418 after 2 attempts."
        );
        let lost = Failure::Transport {
            kind: Kind::Network,
            phase: Some(Phase::Request),
        };
        assert!(
            explain(lost, None, 3).starts_with("The provider failed after 3 attempts: "),
            "{}",
            explain(lost, None, 3)
        );
        // A limit the stream reported has no status to name.
        let busy = |class| Failure::Busy { class };
        assert_eq!(
            explain(busy(Class::RateLimit), None, 4),
            "The provider's rate limit was reached after 4 attempts. Try again later."
        );
        assert_eq!(
            explain(busy(Class::Overloaded), None, 1),
            "The provider is overloaded. Try again later."
        );
    }
}
