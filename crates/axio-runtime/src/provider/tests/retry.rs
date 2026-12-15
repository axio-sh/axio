//! Requests sent again after a rate limit, an overload, a server error or
//! a dropped connection, in each wire format, against the loopback server. Waits are
//! a millisecond or two, or a `Retry-After` of zero, so no test sleeps.

use std::net::TcpListener;

use super::*;
use crate::provider::anthropic::Messages;
use crate::provider::chat::Chat;
use crate::provider::retry::{Policy, Reason, Retry};

const MESSAGES_TEXT: &[u8] = include_bytes!("../../../../axio-anthropic/tests/fixtures/text.sse");
const MESSAGES_ERROR: &[u8] = include_bytes!("../../../../axio-anthropic/tests/fixtures/error.sse");
const CHAT_TEXT: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/text.sse");
const CHAT_ERROR: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/error.sse");

/// Backoff of a millisecond or two, with the default hint cap.
const QUICK: Policy = Policy {
    first: Duration::from_millis(1),
    most: Duration::from_millis(2),
    ..Policy::DEFAULT
};

#[derive(Clone, Copy, Debug)]
enum Wire {
    Responses,
    Messages,
    Chat,
}

const WIRES: [Wire; 3] = [Wire::Responses, Wire::Messages, Wire::Chat];

/// One provider of each wire format.
enum Subject {
    Responses(Responses),
    Messages(Messages),
    Chat(Chat),
}

impl Wire {
    fn provider(self, url: &str, policy: Policy) -> Subject {
        let key = || Key::new(KEY).unwrap();
        match self {
            Wire::Responses => Subject::Responses(
                Responses::new("fixture-model", key())
                    .endpoint(url)
                    .unwrap()
                    .retries(policy),
            ),
            Wire::Messages => Subject::Messages(
                Messages::new("fixture-model", key())
                    .endpoint(&url.replace("/v1/responses", "/v1/messages"))
                    .unwrap()
                    .retries(policy),
            ),
            Wire::Chat => Subject::Chat(
                Chat::local(
                    &url.replace("/v1/responses", "/v1"),
                    "fixture-model",
                    Some(key()),
                )
                .unwrap()
                .retries(policy),
            ),
        }
    }

    /// A complete reply whose text is `Hello, world.` and more.
    fn text(self) -> Reply {
        Reply::stream(match self {
            Wire::Responses => TEXT,
            Wire::Messages => MESSAGES_TEXT,
            Wire::Chat => CHAT_TEXT,
        })
    }

    /// An error response with the format's structured code or type.
    fn error(self, status: u16, code: &str) -> Reply {
        let body = match self {
            Wire::Messages => {
                format!(r#"{{"type":"error","error":{{"type":"{code}","message":"synthetic"}}}}"#)
            }
            Wire::Responses | Wire::Chat => {
                format!(r#"{{"error":{{"message":"synthetic","type":"{code}","code":"{code}"}}}}"#)
            }
        };
        Reply::status(status, "application/json", &body)
    }

    fn rate_limit(self) -> Reply {
        match self {
            Wire::Messages => self.error(429, "rate_limit_error"),
            Wire::Responses | Wire::Chat => self.error(429, "rate_limit_exceeded"),
        }
    }

    fn quota(self) -> Reply {
        match self {
            Wire::Messages => self.error(402, "billing_error"),
            Wire::Responses | Wire::Chat => self.error(429, "insufficient_quota"),
        }
    }

    /// A stream that reports an overload or a rate limit before any
    /// output, and the reason it gives.
    fn busy(self) -> (Reply, Reason) {
        match self {
            Wire::Messages => (
                Reply::stream(
                    b"event: message_start\n\
                      data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_busy\",\
                      \"type\":\"message\",\"role\":\"assistant\",\"model\":\"fixture-model\",\
                      \"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\
                      \"usage\":{\"input_tokens\":12,\"output_tokens\":1}}}\n\n\
                      event: error\n\
                      data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\
                      \"message\":\"Synthetic overload.\"}}\n\n",
                ),
                Reason::Overloaded,
            ),
            Wire::Responses => (
                Reply::stream(
                    b"event: error\n\
                      data: {\"type\":\"error\",\"code\":\"rate_limit_exceeded\",\
                      \"message\":\"Synthetic limit.\",\"param\":null,\"sequence_number\":0}\n\n",
                ),
                Reason::RateLimit,
            ),
            Wire::Chat => (
                Reply::stream(
                    b"data: {\"error\":{\"message\":\"synthetic\",\"type\":\"rate_limit_exceeded\",\
                      \"code\":\"rate_limit_exceeded\"}}\n\n",
                ),
                Reason::RateLimit,
            ),
        }
    }

    /// A stream that reports an error after its first text.
    fn error_after_output(self) -> Reply {
        Reply::stream(match self {
            Wire::Responses => ERROR,
            Wire::Messages => MESSAGES_ERROR,
            Wire::Chat => CHAT_ERROR,
        })
    }

    /// A server error in the format's own shape.
    fn server_error(self) -> Reply {
        match self {
            Wire::Messages => self.error(500, "api_error"),
            Wire::Responses | Wire::Chat => self.error(500, "server_error"),
        }
    }

    fn overload_status(self) -> u16 {
        match self {
            Wire::Messages => 529,
            Wire::Responses | Wire::Chat => 503,
        }
    }
}

impl Subject {
    fn step(
        &mut self,
        runtime: &Runtime,
        request: &axio_core::Request<'_>,
        stream: &mut axio_core::Stream<'_>,
        notice: &mut dyn FnMut(&Retry),
    ) -> Result<(), Stop> {
        match self {
            Subject::Responses(provider) => provider.step_with(runtime, request, stream, notice),
            Subject::Messages(provider) => provider.step_with(runtime, request, stream, notice),
            Subject::Chat(provider) => provider.step_with(runtime, request, stream, notice),
        }
    }

    fn failure(&self) -> Option<Failure> {
        match self {
            Subject::Responses(provider) => provider.failure(),
            Subject::Messages(provider) => provider.failure(),
            Subject::Chat(provider) => provider.failure(),
        }
    }

    fn attempts(&self) -> u32 {
        match self {
            Subject::Responses(provider) => provider.attempts(),
            Subject::Messages(provider) => provider.attempts(),
            Subject::Chat(provider) => provider.attempts(),
        }
    }
}

/// Runs a turn with no tools and returns how it ended, the retries it
/// announced and the assistant text it streamed.
fn run(runtime: &Runtime, subject: &mut Subject) -> (Ended, Vec<Retry>, String) {
    let (turn, _) = turn();
    let mut retries = Vec::new();
    let mut text = String::new();
    let ended = turn.run_steps(
        "Say hello.",
        &[],
        4,
        |request, stream| subject.step(runtime, request, stream, &mut |retry| retries.push(*retry)),
        |_| unreachable!("no tools"),
        |event| {
            if let Turned::ItemDelta { delta, .. } = event {
                text.push_str(delta);
            }
            Ok(())
        },
    );
    (ended, retries, text)
}

/// Reads `count` requests and their connections' ends, and checks that no
/// other connection came.
fn requests(server: Server, count: usize) -> Vec<String> {
    let requests = (0..count)
        .map(|_| {
            let request = server.request();
            server.closed();
            split(&request).1
        })
        .collect();
    let after = server.finish();
    assert!(
        after.iter().all(|e| !matches!(e, Event::Extra)),
        "{after:?}"
    );
    requests
}

fn retry(reason: Reason, status: Option<u16>, attempt: u32, delay: Duration) -> Retry {
    Retry {
        reason,
        status,
        sent: true,
        broken: false,
        attempt,
        attempts: 4,
        delay,
    }
}

#[test]
fn a_rate_limit_is_sent_again_after_its_hint_and_completes() {
    for wire in WIRES {
        let server = Server::start(vec![
            wire.rate_limit().header("retry-after", "0"),
            wire.text(),
        ]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), Policy::default());
        let (ended, retries, text) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        assert_eq!(ended.steps, 1, "{wire:?}");
        assert!(text.starts_with("Hello, world."), "{wire:?} {text}");
        assert_eq!(
            retries,
            [retry(Reason::RateLimit, Some(429), 2, Duration::ZERO)],
            "{wire:?}"
        );
        assert_eq!(subject.attempts(), 2, "{wire:?}");
        let [first, second] = requests(server, 2).try_into().unwrap();
        assert_eq!(first, second, "{wire:?}: the same request is sent again");
        released(runtime);
    }
}

#[test]
fn overloads_are_sent_again_after_a_backoff() {
    for wire in WIRES {
        let server = Server::start(vec![
            wire.error(503, "overloaded"),
            wire.error(529, "overloaded_error"),
            wire.text(),
        ]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, _) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        let shown: Vec<_> = retries
            .iter()
            .map(|retry| (retry.reason, retry.status, retry.attempt, retry.sent))
            .collect();
        assert_eq!(
            shown,
            [
                (Reason::Overloaded, Some(503), 2, true),
                (Reason::Overloaded, Some(529), 3, true),
            ],
            "{wire:?}"
        );
        // Full jitter: each wait is at most its share of the doubling cap.
        assert!(retries[0].delay <= Duration::from_millis(1), "{retries:?}");
        assert!(retries[1].delay <= Duration::from_millis(2), "{retries:?}");
        requests(server, 3);
        released(runtime);
    }
}

#[test]
fn server_and_gateway_errors_are_sent_again_after_a_backoff() {
    for wire in WIRES {
        let server = Server::start(vec![
            wire.server_error(),
            // A gateway in front of the provider answers in its own shape,
            // or with no body at all.
            Reply::status(502, "text/html", "<html>Bad gateway</html>"),
            Reply::status(504, "text/plain", ""),
            wire.text(),
        ]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, text) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        assert!(text.starts_with("Hello, world."), "{wire:?} {text}");
        let shown: Vec<_> = retries
            .iter()
            .map(|retry| (retry.reason, retry.status, retry.attempt, retry.sent))
            .collect();
        assert_eq!(
            shown,
            [
                (Reason::Server, Some(500), 2, true),
                (Reason::Server, Some(502), 3, true),
                (Reason::Server, Some(504), 4, true),
            ],
            "{wire:?}"
        );
        assert_eq!(subject.attempts(), 4, "{wire:?}");
        let bodies = requests(server, 4);
        assert!(bodies.iter().all(|body| *body == bodies[0]), "{wire:?}");
        released(runtime);
    }
}

#[test]
fn the_last_attempt_ends_the_turn_with_its_failure_and_the_count() {
    for wire in WIRES {
        let status = wire.overload_status();
        let replies = (0..4)
            .map(|_| wire.error(status, "overloaded_error"))
            .collect();
        let server = Server::start(replies);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, _) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Err(Stop::Provider), "{wire:?}");
        assert_eq!(
            subject.failure(),
            Some(Failure::Status {
                status,
                class: Class::Overloaded
            }),
            "{wire:?}"
        );
        assert_eq!(subject.attempts(), 4, "{wire:?}");
        let attempts: Vec<_> = retries.iter().map(|retry| retry.attempt).collect();
        assert_eq!(attempts, [2, 3, 4], "{wire:?}");
        requests(server, 4);
        released(runtime);
    }
}

#[test]
fn rejections_quotas_and_keys_are_never_sent_again() {
    for wire in WIRES {
        let cases = [
            wire.error(400, "invalid_request_error"),
            wire.error(401, "authentication_error"),
            wire.quota(),
            wire.error(400, "context_length_exceeded"),
            // A server error that blames the request, and one that is
            // neither transient nor a gateway's.
            wire.error(500, "invalid_request_error"),
            wire.error(501, "server_error"),
            // A wait longer than the cap would only fail again sooner.
            wire.rate_limit().header("retry-after", "61"),
        ];
        let count = cases.len();
        let server = Server::start(cases.into());
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        for _ in 0..count {
            let (ended, retries, _) = run(&runtime, &mut subject);
            assert_eq!(ended.outcome, Err(Stop::Provider), "{wire:?}");
            assert_eq!(retries, [], "{wire:?} {:?}", subject.failure());
            assert_eq!(subject.attempts(), 1, "{wire:?}");
        }
        requests(server, count);
        released(runtime);
    }
}

#[test]
fn a_stream_that_reports_a_limit_before_any_output_is_sent_again() {
    for wire in WIRES {
        let (busy, reason) = wire.busy();
        let server = Server::start(vec![busy, wire.text()]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, text) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        assert!(text.starts_with("Hello, world."), "{wire:?}: {text}");
        let shown: Vec<_> = retries
            .iter()
            .map(|retry| (retry.reason, retry.status, retry.sent))
            .collect();
        assert_eq!(shown, [(reason, Some(200), true)], "{wire:?}");
        requests(server, 2);
        released(runtime);
    }
}

#[test]
fn a_dropped_connection_is_sent_again_and_may_have_been_sent() {
    for wire in WIRES {
        let server = Server::start(vec![Reply::dropped(), wire.text()]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, _) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        let shown: Vec<_> = retries
            .iter()
            .map(|retry| (retry.reason, retry.status, retry.sent))
            .collect();
        assert_eq!(shown, [(Reason::Network, None, true)], "{wire:?}");
        for request in [server.request(), server.request()] {
            assert!(!split(&request).1.is_empty(), "{wire:?}");
        }
        server.closed();
        released(runtime);
    }
}

#[test]
fn a_refused_connection_is_retried_and_was_never_sent() {
    // A port that nothing listens on once the listener closes.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}/v1/responses");
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut subject = Wire::Responses.provider(&url, QUICK);
    let (ended, retries, _) = run(&runtime, &mut subject);
    assert_eq!(ended.outcome, Err(Stop::Provider));
    assert!(
        matches!(
            subject.failure(),
            Some(Failure::Transport {
                phase: Some(Phase::Connect),
                ..
            })
        ),
        "{:?}",
        subject.failure()
    );
    let shown: Vec<_> = retries
        .iter()
        .map(|retry| (retry.reason, retry.status, retry.sent, retry.attempt))
        .collect();
    assert_eq!(
        shown,
        [
            (Reason::Network, None, false, 2),
            (Reason::Network, None, false, 3),
            (Reason::Network, None, false, 4),
        ]
    );
    released(runtime);
}

#[test]
fn stopping_the_turn_during_a_wait_ends_it_at_once() {
    for wire in WIRES {
        let server = Server::start(vec![wire.rate_limit().header("retry-after", "30")]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), Policy::default());
        let (turn, cancel) = turn();
        let (waiting, waits) = mpsc::channel();
        let stopper = thread::spawn(move || {
            let retry: Retry = waits.recv().unwrap();
            // Let the wait begin.
            thread::sleep(Duration::from_millis(50));
            let stopped = Instant::now();
            cancel.request();
            (retry, stopped)
        });
        let ended = turn.run_steps(
            "Say hello.",
            &[],
            4,
            |request, stream| {
                subject.step(&runtime, request, stream, &mut |retry| {
                    waiting.send(*retry).unwrap();
                })
            },
            |_| unreachable!("no tools"),
            |_| Ok(()),
        );
        let returned = Instant::now();
        let (retry, stopped) = stopper.join().unwrap();
        assert_eq!(ended.outcome, Err(Stop::Cancelled), "{wire:?}");
        assert_eq!(retry.delay, Duration::from_secs(30), "{wire:?}");
        assert!(
            returned.duration_since(stopped) < BUDGET,
            "{wire:?}: {:?}",
            returned.duration_since(stopped)
        );
        assert_eq!(subject.failure(), None, "{wire:?}: a stop is not a failure");
        // Nothing is sent once the turn has stopped.
        requests(server, 1);
        released(runtime);
    }
}

impl Wire {
    /// A stream that reports, before any output, that the request is too
    /// long for the model, in the format's structured fields. Messages has
    /// no such field in a stream, so it has none.
    fn overflow_stream(self) -> Option<Reply> {
        match self {
            Wire::Responses => Some(Reply::stream(
                b"event: response.created\n\
                  data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_long\",\
                  \"object\":\"response\",\"status\":\"in_progress\",\"model\":\"fixture-model\",\
                  \"output\":[],\"usage\":null},\"sequence_number\":0}\n\n\
                  event: response.failed\n\
                  data: {\"type\":\"response.failed\",\"response\":{\"id\":\"resp_long\",\
                  \"object\":\"response\",\"status\":\"failed\",\"model\":\"fixture-model\",\
                  \"output\":[],\"usage\":null,\"error\":{\"code\":\"context_length_exceeded\",\
                  \"message\":\"synthetic\"}},\"sequence_number\":1}\n\n",
            )),
            Wire::Chat => Some(Reply::stream(
                b"data: {\"error\":{\"message\":\"synthetic\",\"type\":\"invalid_request_error\",\
                  \"code\":\"context_length_exceeded\"}}\n\n",
            )),
            Wire::Messages => None,
        }
    }

    /// An error response whose only sign of an overflow is its message.
    fn overflow_text(self) -> Reply {
        let body = match self {
            Wire::Messages => {
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 210000 tokens > 200000 maximum"}}"#
            }
            Wire::Responses => {
                r#"{"error":{"message":"Your input exceeds the context window of this model.","type":"invalid_request_error","code":null}}"#
            }
            // A server that puts the error at the top level.
            Wire::Chat => {
                r#"{"object":"error","message":"This model's maximum context length is 4096 tokens.","type":"BadRequestError","param":null,"code":400}"#
            }
        };
        Reply::status(400, "application/json", body)
    }

    /// An error response whose structured fields say something else, with
    /// a message that mentions the context length.
    fn misleading(self, status: u16, code: &str) -> Reply {
        let body = match self {
            Wire::Messages => format!(
                r#"{{"type":"error","error":{{"type":"{code}","message":"prompt is too long"}}}}"#
            ),
            Wire::Responses | Wire::Chat => format!(
                r#"{{"error":{{"message":"maximum context length","type":"{code}","code":"{code}"}}}}"#
            ),
        };
        Reply::status(status, "application/json", &body)
    }
}

#[test]
fn an_overflow_is_known_from_status_and_fields_before_text_in_each_wire_format() {
    for wire in WIRES {
        let too_long = |status| Failure::Status {
            status,
            class: Class::ContextLength,
        };
        let mut cases = vec![
            (wire.overflow_text(), too_long(400)),
            (
                wire.misleading(401, "authentication_error"),
                Failure::Status {
                    status: 401,
                    class: Class::Authentication,
                },
            ),
            (
                match wire {
                    Wire::Messages => wire.misleading(400, "not_found_error"),
                    _ => wire.misleading(400, "unsupported_value"),
                },
                Failure::Status {
                    status: 400,
                    class: Class::Invalid,
                },
            ),
        ];
        if !matches!(wire, Wire::Messages) {
            cases.push((wire.error(400, "context_length_exceeded"), too_long(400)));
            cases.push((wire.overflow_stream().unwrap(), Failure::ContextLength));
        }
        if matches!(wire, Wire::Chat) {
            // A local server's own type, with the status as a number.
            cases.push((
                Reply::status(
                    400,
                    "application/json",
                    r#"{"error":{"code":400,"message":"synthetic","type":"exceed_context_size_error"}}"#,
                ),
                too_long(400),
            ));
        }
        let count = cases.len();
        let (replies, expected): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
        let server = Server::start(replies);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        for failure in expected {
            let (ended, retries, text) = run(&runtime, &mut subject);
            assert_eq!(ended.outcome, Err(Stop::Provider), "{wire:?}");
            assert_eq!(subject.failure(), Some(failure), "{wire:?}");
            assert_eq!(
                subject.failure().is_some_and(Failure::is_context_length),
                matches!(
                    failure,
                    Failure::ContextLength
                        | Failure::Status {
                            class: Class::ContextLength,
                            ..
                        }
                ),
                "{wire:?}"
            );
            // An overflow is never sent again as it is.
            assert_eq!(retries, [], "{wire:?}");
            assert!(text.is_empty(), "{wire:?}");
        }
        requests(server, count);
        released(runtime);
    }
}

#[test]
fn an_overflow_reported_after_output_began_is_a_failure() {
    let streams = [
        (
            Wire::Responses,
            String::from_utf8(ERROR.to_vec())
                .unwrap()
                .replace("server_error", "context_length_exceeded"),
        ),
        (
            Wire::Chat,
            String::from_utf8(CHAT_ERROR.to_vec())
                .unwrap()
                .replace("\"code\":null", "\"code\":\"context_length_exceeded\""),
        ),
    ];
    for (wire, stream) in streams {
        assert!(stream.contains("context_length_exceeded"), "{wire:?}");
        let server = Server::start(vec![Reply::stream(stream.as_bytes())]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, text) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Err(Stop::Provider), "{wire:?}");
        assert_eq!(subject.failure(), Some(Failure::Failed), "{wire:?}");
        assert!(!text.is_empty(), "{wire:?}");
        assert_eq!(retries, [], "{wire:?}");
        requests(server, 1);
        released(runtime);
    }
}

impl Wire {
    /// The start of a reply with some text, ending before its terminal
    /// event: the error fixture without its error.
    fn partial(self) -> Vec<u8> {
        let (stream, end) = match self {
            Wire::Responses => (ERROR, "event: error"),
            Wire::Messages => (MESSAGES_ERROR, "event: error"),
            Wire::Chat => (CHAT_ERROR, "data: {\"error\""),
        };
        let stream = std::str::from_utf8(stream).unwrap();
        stream.as_bytes()[..stream.find(end).unwrap()].to_vec()
    }

    /// A reply whose body ends after some text, before it completes.
    fn cut(self) -> Reply {
        Reply::stream(&self.partial())
    }

    /// A reply that sends some text and then nothing more.
    fn stalled(self) -> Reply {
        let partial = self.partial();
        let sent = partial.len();
        Reply::stream(&partial).stall_after(sent)
    }

    /// The error fixture with an error the provider documents as not
    /// transient.
    fn failure_after_output(self) -> Reply {
        let stream = String::from_utf8(self.error_after_output_bytes().to_vec()).unwrap();
        let stream = match self {
            Wire::Messages => stream.replace("overloaded_error", "invalid_request_error"),
            Wire::Responses => stream.replace("server_error", "invalid_prompt"),
            Wire::Chat => stream.replace("server_error", "invalid_request_error"),
        };
        Reply::stream(stream.as_bytes())
    }

    fn error_after_output_bytes(self) -> &'static [u8] {
        match self {
            Wire::Responses => ERROR,
            Wire::Messages => MESSAGES_ERROR,
            Wire::Chat => CHAT_ERROR,
        }
    }
}

/// The text of each message among a turn's items.
fn messages(items: &[Item]) -> Vec<&str> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Message { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_reply_that_breaks_off_is_discarded_and_sent_again() {
    for wire in WIRES {
        let server = Server::start(vec![wire.cut(), wire.text()]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, text) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        assert!(text.contains("Hel"), "{wire:?}: the first reply began");
        // Only the good reply is in the transcript the next request sends.
        let said = messages(&ended.items);
        assert_eq!(said.len(), 1, "{wire:?} {said:?}");
        assert!(said[0].starts_with("Hello, world."), "{wire:?} {said:?}");
        assert_eq!(ended.items.len(), 1, "{wire:?} {:?}", ended.items);
        let shown: Vec<_> = retries
            .iter()
            .map(|retry| (retry.status, retry.sent, retry.attempt))
            .collect();
        assert_eq!(shown, [(Some(200), true, 2)], "{wire:?}");
        assert_eq!(subject.attempts(), 2, "{wire:?}");
        let [first, second] = requests(server, 2).try_into().unwrap();
        assert_eq!(first, second, "{wire:?}: the same request is sent again");
        released(runtime);
    }
}

#[test]
fn a_transient_error_reported_after_output_began_is_sent_again() {
    for wire in WIRES {
        let server = Server::start(vec![wire.error_after_output(), wire.text()]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, _) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        assert_eq!(messages(&ended.items).len(), 1, "{wire:?}");
        assert_eq!(retries.len(), 1, "{wire:?}");
        requests(server, 2);
        released(runtime);
    }
}

#[test]
fn a_body_that_stalls_past_the_idle_deadline_is_sent_again() {
    let short = crate::Deadlines {
        connect: Duration::from_secs(5),
        response: Duration::from_secs(5),
        idle: Duration::from_millis(200),
    };
    for wire in WIRES {
        let server = Server::start(vec![wire.stalled(), wire.text()]);
        let runtime = Runtime::start(Config::default().deadlines(short)).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, _) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Ok(()), "{wire:?} {:?}", subject.failure());
        assert_eq!(messages(&ended.items).len(), 1, "{wire:?}");
        let shown: Vec<_> = retries
            .iter()
            .map(|retry| (retry.reason, retry.status))
            .collect();
        assert_eq!(shown, [(Reason::Network, Some(200))], "{wire:?}");
        requests(server, 2);
        released(runtime);
    }
}

#[test]
fn three_breaks_in_a_row_end_the_turn_with_the_last_reply() {
    for wire in WIRES {
        let server = Server::start(vec![wire.cut(), wire.cut(), wire.cut()]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (ended, retries, _) = run(&runtime, &mut subject);
        assert_eq!(ended.outcome, Err(Stop::Provider), "{wire:?}");
        assert_eq!(subject.failure(), Some(Failure::Truncated), "{wire:?}");
        assert_eq!(subject.attempts(), 3, "{wire:?}");
        let attempts: Vec<_> = retries.iter().map(|retry| retry.attempt).collect();
        assert_eq!(attempts, [2, 3], "{wire:?}");
        // As before, the turn keeps what the last reply streamed.
        assert_eq!(messages(&ended.items).len(), 1, "{wire:?}");
        requests(server, 3);
        released(runtime);
    }
}

#[test]
fn stopping_the_turn_while_a_reply_streams_is_not_sent_again() {
    for wire in WIRES {
        let server = Server::start(vec![wire.stalled()]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        let (turn, cancel) = turn();
        let mut retries = Vec::new();
        let ended = turn.run_steps(
            "Say hello.",
            &[],
            4,
            |request, stream| {
                subject.step(&runtime, request, stream, &mut |retry| {
                    retries.push(*retry);
                })
            },
            |_| unreachable!("no tools"),
            |event| {
                if let Turned::ItemDelta { .. } = event {
                    cancel.request();
                }
                Ok(())
            },
        );
        assert_eq!(ended.outcome, Err(Stop::Cancelled), "{wire:?}");
        assert_eq!(retries, [], "{wire:?}");
        assert_eq!(subject.failure(), None, "{wire:?}");
        requests(server, 1);
        released(runtime);
    }
}

#[test]
fn a_failure_after_output_that_is_not_transient_is_never_sent_again() {
    for wire in WIRES {
        // A documented error that is not transient, and a broken frame.
        let broken = [wire.partial(), b"data: {not json\n\n".to_vec()].concat();
        let cases = [
            (wire.failure_after_output(), Failure::Failed),
            (Reply::stream(&broken), Failure::Protocol),
        ];
        let count = cases.len();
        let (replies, expected): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
        let server = Server::start(replies);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut subject = wire.provider(&server.url(), QUICK);
        for failure in expected {
            let (ended, retries, text) = run(&runtime, &mut subject);
            assert_eq!(ended.outcome, Err(Stop::Provider), "{wire:?}");
            assert_eq!(subject.failure(), Some(failure), "{wire:?}");
            assert!(!text.is_empty(), "{wire:?}: the reply had begun");
            assert_eq!(retries, [], "{wire:?}");
        }
        requests(server, count);
        released(runtime);
    }
}
