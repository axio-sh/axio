//! When a failed request is sent again, shared by every provider.
//!
//! A rate limit, an overload, a server or gateway error, a request timeout
//! or a lost connection before any of the reply reached Core is transient:
//! the same request may succeed a little later. So may a reply that broke
//! off part-way: its body ended early, its connection failed or fell
//! silent while it was read, or its stream reported an overload or a
//! server error. No tool has run then, since tools run only once a reply
//! is complete, so [`Policy::restart`] plans sending it again once Core
//! has discarded what it streamed. [`Policy::plan`] decides from the failure,
//! the server's hint, the attempts made and the time already waited
//! whether to wait and send it again, and for how long. It is pure: the
//! caller supplies the jitter and the hint, read against its own clock,
//! so the same inputs always give the same plan.
//!
//! A server hint, `Retry-After`, is honoured as given up to
//! [`Policy::hint`]. A longer one is not waited for, since sending sooner
//! would only fail again. Without a hint the wait is exponential backoff
//! with full jitter: a uniform share of `first`, doubled for each
//! attempt, up to `most`. The attempts and the total wait are bounded,
//! so a request is never sent again without end.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axio_core::Stream;

use super::{Class, Failure, Outcome};
use crate::{Kind, Phase};

/// How often and how long a failed request is sent again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Policy {
    /// The most attempts at one request, the first included.
    pub attempts: u32,
    /// The backoff before the second attempt; it doubles for each attempt
    /// after that.
    pub first: Duration,
    /// The most a backoff waits.
    pub most: Duration,
    /// The longest server hint honoured. A request that asks for a longer
    /// wait is not sent again.
    pub hint: Duration,
    /// The most all the waits for one request add up to.
    pub window: Duration,
    /// The most times one request is sent again after its reply broke off
    /// part-way, within `attempts`.
    pub restarts: u32,
}

impl Policy {
    /// Four attempts, backoff from 2 s up to 30 s, hints of up to 60 s and
    /// two minutes of waiting in all, of which at most two follow a reply
    /// that broke off.
    pub const DEFAULT: Policy = Policy {
        attempts: 4,
        first: Duration::from_secs(2),
        most: Duration::from_secs(30),
        hint: Duration::from_secs(60),
        window: Duration::from_secs(120),
        restarts: 2,
    };

    /// The plan after attempt `made` failed with `failure`: wait and send
    /// the request again, or `None` to give up. `hint` is the wait the
    /// server asked for, `waited` what earlier waits for this request
    /// came to, and `jitter` a number from 0 up to 1 that picks the
    /// backoff's share.
    pub fn plan(
        &self,
        failure: Failure,
        hint: Option<Duration>,
        made: u32,
        waited: Duration,
        jitter: f64,
    ) -> Option<Retry> {
        let (reason, status, sent) = transient(failure)?;
        if made >= self.attempts {
            return None;
        }
        let delay = match hint {
            Some(hint) if hint > self.hint => return None,
            Some(hint) => hint,
            None => self.backoff(made, jitter),
        };
        if waited.saturating_add(delay) > self.window {
            return None;
        }
        Some(Retry {
            reason,
            status,
            sent,
            broken: false,
            attempt: made + 1,
            attempts: self.attempts,
            delay,
        })
    }

    /// The plan after attempt `made` failed with `failure` once its reply
    /// may have begun, when `restarted` earlier replies to the request
    /// broke off: wait with the same backoff as [`Policy::plan`], discard
    /// what the reply streamed and send the request again, or `None` to
    /// give up. The attempts and the window bound it as they bound every
    /// retry.
    pub fn restart(
        &self,
        failure: Failure,
        made: u32,
        restarted: u32,
        waited: Duration,
        jitter: f64,
    ) -> Option<Retry> {
        let reason = broken(failure)?;
        if restarted >= self.restarts || made >= self.attempts {
            return None;
        }
        let delay = self.backoff(made, jitter);
        if waited.saturating_add(delay) > self.window {
            return None;
        }
        Some(Retry {
            reason,
            status: Some(200),
            sent: true,
            broken: true,
            attempt: made + 1,
            attempts: self.attempts,
            delay,
        })
    }

    /// Exponential backoff with full jitter after attempt `made`.
    fn backoff(&self, made: u32, jitter: f64) -> Duration {
        let doubled = self
            .first
            .saturating_mul(1 << made.saturating_sub(1).min(31))
            .min(self.most);
        let share = if jitter.is_nan() {
            0.0
        } else {
            jitter.clamp(0.0, 1.0)
        };
        doubled.mul_f64(share)
    }
}

impl Default for Policy {
    fn default() -> Policy {
        Policy::DEFAULT
    }
}

/// Why a request is sent again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    /// Status 429, or a rate limit the stream reported before any output.
    RateLimit,
    /// Status 503 or 529, or an overload the stream reported.
    Overloaded,
    /// Status 500, 502 or 504, from the provider or a gateway in front of
    /// it, unless the error blames the request, or a server error the
    /// stream reported.
    Server,
    /// The connection failed or timed out before a response head or while
    /// the reply was read, or the server answered 408.
    Network,
    /// The reply's body ended before the reply was complete.
    Truncated,
    /// The provider refused the request as too long for the model before
    /// any of the reply, and the host compacted the conversation. The
    /// policy never plans this; the host sends the request once more.
    ContextLength,
}

/// A request about to be sent again, for the host to show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Retry {
    pub reason: Reason,
    /// The failed attempt's status: an error status, 200 when the stream
    /// reported the failure, or `None` when no response head came.
    pub status: Option<u16>,
    /// Whether the failed attempt's request may have reached the provider.
    /// Only a connection that failed before the request was written was
    /// certainly not sent.
    pub sent: bool,
    /// Whether the failed attempt's reply broke off once it may have
    /// begun, so Core discarded what it streamed.
    pub broken: bool,
    /// The attempt that comes next, from 2, and the most there can be.
    pub attempt: u32,
    pub attempts: u32,
    /// How long Axio waits before sending it.
    pub delay: Duration,
}

/// Whether a failure is transient, why, the status it came with and
/// whether its request may have been sent. Only failures before any of
/// the reply reached Core qualify; a failure after that may follow tool
/// calls or text the model and the user already have.
fn transient(failure: Failure) -> Option<(Reason, Option<u16>, bool)> {
    match failure {
        Failure::Status {
            status,
            class: Class::RateLimit,
        } => Some((Reason::RateLimit, Some(status), true)),
        Failure::Status {
            status,
            class: Class::Overloaded,
        } => Some((Reason::Overloaded, Some(status), true)),
        Failure::Status {
            status: status @ (500 | 502 | 504),
            class: Class::Server,
        } => Some((Reason::Server, Some(status), true)),
        Failure::Status { status: 408, .. } => Some((Reason::Network, Some(408), true)),
        Failure::Busy { class } => {
            let reason = match class {
                Class::RateLimit => Reason::RateLimit,
                _ => Reason::Overloaded,
            };
            Some((reason, Some(200), true))
        }
        Failure::Transport {
            kind: Kind::Network | Kind::Timeout,
            phase:
                Some(phase @ (Phase::Lookup | Phase::Connect | Phase::Handshake | Phase::Request)),
        } => Some((Reason::Network, None, phase == Phase::Request)),
        _ => None,
    }
}

/// Why a reply that may have begun broke off, if it did in a way that
/// sending the request again may mend: the body ended early, the
/// connection failed or fell silent while the reply was read, or the
/// stream reported an overload or a server error. Cancellation, refusals,
/// protocol breaks, limits, an overflow and every error status are not
/// among them.
fn broken(failure: Failure) -> Option<Reason> {
    match failure {
        Failure::Truncated => Some(Reason::Truncated),
        Failure::Transport {
            kind: Kind::Network | Kind::Timeout,
            phase: Some(Phase::Body),
        } => Some(Reason::Network),
        Failure::Broken {
            class: Class::Overloaded,
        } => Some(Reason::Overloaded),
        Failure::Broken {
            class: Class::Server,
        } => Some(Reason::Server),
        _ => None,
    }
}

/// The wait a `Retry-After` value asks for at `now`: delay seconds, or an
/// HTTP date, which is no wait once it has passed. `None` for anything
/// else.
pub fn retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        // A wait too long to count is longer than any cap.
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let at = UNIX_EPOCH + Duration::from_secs(http_date(value)?);
    Some(at.duration_since(now).unwrap_or(Duration::ZERO))
}

/// Seconds since the Unix epoch of an IMF-fixdate, such as
/// `Sun, 06 Nov 1994 08:49:37 GMT`, the form HTTP servers send.
fn http_date(value: &str) -> Option<u64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let (day_name, rest) = value.split_once(", ")?;
    let parts: Vec<&str> = rest.split(' ').collect();
    let [day, month, year, time, "GMT"] = parts[..] else {
        return None;
    };
    let number = |text: &str, digits: usize| -> Option<u64> {
        (text.len() == digits && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    let day = number(day, 2)?;
    let month = MONTHS.iter().position(|name| *name == month)? as u64 + 1;
    let year = number(year, 4)?;
    let clock: Vec<&str> = time.split(':').collect();
    let [hours, minutes, seconds] = clock[..] else {
        return None;
    };
    let (hours, minutes, seconds) = (number(hours, 2)?, number(minutes, 2)?, number(seconds, 2)?);
    if year < 1970 || !(1..=31).contains(&day) || hours > 23 || minutes > 59 || seconds > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    // The weekday must agree with the date; 1970-01-01 was a Thursday.
    if DAYS[((days + 3) % 7) as usize] != day_name {
        return None;
    }
    Some(days * 86_400 + hours * 3_600 + minutes * 60 + seconds)
}

/// Days from 1970-01-01 to a date in the proleptic Gregorian calendar.
fn days_from_civil(year: u64, month: u64, day: u64) -> u64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_cycle - 719_468
}

/// A number from 0 up to 1 that differs on every call, for jitter. It
/// need not be unpredictable, only spread out.
fn jitter() -> f64 {
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;
    use std::sync::atomic::{AtomicU64, Ordering};

    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let bits = RandomState::new().hash_one(call);
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

/// Runs `attempt` until it succeeds, fails for good or the policy gives
/// up, telling `notice` before each wait. A reply that broke off is
/// discarded from `stream` before the notice, so hosts drop what it showed
/// first. The wait is on the turn's stop token, so stopping the turn ends
/// it at once. `made` ends as the number of attempts.
pub(super) fn retried(
    policy: &Policy,
    made: &mut u32,
    stream: &mut Stream<'_>,
    notice: &mut dyn FnMut(&Retry),
    mut attempt: impl FnMut(&mut Stream<'_>) -> Result<(), Outcome>,
) -> Result<(), Outcome> {
    let (mut waited, mut restarted) = (Duration::ZERO, 0);
    *made = 0;
    loop {
        *made += 1;
        let (failure, hint) = match attempt(stream) {
            Err(Outcome::Failed(failure)) => (failure, None),
            Err(Outcome::Refused(failure, hint)) => (failure, hint),
            other => return other,
        };
        let retry = match policy.plan(failure, hint, *made, waited, jitter()) {
            Some(retry) => retry,
            None => {
                let Some(retry) = policy.restart(failure, *made, restarted, waited, jitter())
                else {
                    return Err(Outcome::Failed(failure));
                };
                restarted += 1;
                stream.discard().map_err(Outcome::Stopped)?;
                retry
            }
        };
        notice(&retry);
        stream
            .wait_until(Some(Instant::now() + retry.delay))
            .map_err(Outcome::Stopped)?;
        waited += retry.delay;
    }
}

#[cfg(test)]
mod tests;
