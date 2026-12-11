use super::*;
use axio_protocol::{self as wire, Frame, InputKind, method};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;

const SID: &str = "1765497600000-4242";
const EPOCH: &str = "6f1c9a2e4b7d8c01";

#[derive(Default)]
struct FakeClock(u64);

struct Harness {
    clock: FakeClock,
    client: Client,
    server: fake::Script,
}

impl Harness {
    fn new() -> Self {
        Self {
            clock: FakeClock::default(),
            client: client(),
            server: fake::Script::default(),
        }
    }

    fn step(&mut self, input: Input) -> Vec<Output> {
        self.client.handle(input)
    }

    fn exchange(&mut self, outputs: Vec<Output>) -> Vec<Output> {
        let mut queue = std::collections::VecDeque::from(outputs);
        let mut done = Vec::new();
        while let Some(output) = queue.pop_front() {
            if let Output::Send(frame) = &output {
                for reply in self.server.receive(frame.clone()).unwrap() {
                    queue.extend(self.step(Input::Frame(reply)));
                }
            }
            done.push(output);
        }
        done
    }

    fn connect(&mut self) -> Vec<Output> {
        self.server.connected();
        let outputs = self.step(Input::TransportUp);
        self.exchange(outputs)
    }

    fn online(&mut self) {
        self.server.expect_fixture(method::LIST, 0);
        self.step(Input::Command(Command::Foreground));
        self.connect();
        assert_eq!(self.client.connection(), Connection::Online);
    }

    fn open(&mut self) {
        self.server.expect_fixture(method::ATTACH, 0);
        let outputs = self.step(Input::Command(Command::Open(SID.into())));
        self.exchange(outputs);
    }

    fn tick(&mut self, time: u64) -> Vec<Output> {
        self.clock.0 = time;
        self.step(Input::Tick(self.clock.0))
    }

    fn live(&mut self, seq: u64, update: Value) -> Vec<Output> {
        self.step(Input::Frame(live(seq, update)))
    }

    fn view(&self) -> &ThreadView {
        self.client.thread(SID).unwrap()
    }
}

fn client() -> Client {
    Client::new(
        wire::Info {
            name: "axio-ios".into(),
            version: "0.1.0".into(),
            title: None,
        },
        0,
    )
}

fn live(seq: u64, update: Value) -> Frame {
    Frame::notification(
        method::UPDATE,
        json!({"sessionId":SID,"seq":seq,"update":update}),
    )
    .unwrap()
}

fn chunk(kind: &str, text: &str) -> Value {
    json!({"sessionUpdate":kind, "content":{"type":"text","text":text}})
}

fn has_event(outputs: &[Output], check: impl Fn(&Event) -> bool) -> bool {
    outputs
        .iter()
        .any(|output| matches!(output, Output::Event(event) if check(event)))
}

fn last_assistant(view: &ThreadView) -> &str {
    view.items
        .iter()
        .rev()
        .find_map(|item| match item {
            Item::Assistant(text) => Some(text.as_str()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn initialize_negotiates_v1_and_reports_v2_only() {
    let mut h = Harness::new();
    h.online();
    assert_eq!(h.client.hello().unwrap().protocol_version, 1);

    let mut h = Harness::new();
    h.server.supported = [2, 2];
    h.step(Input::Command(Command::Foreground));
    let outputs = h.connect();
    assert_eq!(h.client.connection(), Connection::Incompatible);
    assert!(has_event(
        &outputs,
        |event| matches!(event, Event::RpcError { error, .. }
            if error.reason() == Some("unsupported_version") && error.data.as_ref().unwrap()["supported"] == json!([2,2]))
    ));
    assert!(!h.tick(60_000).contains(&Output::Connect));
}

#[test]
fn list_and_attach_fold_a_reset_snapshot() {
    let mut h = Harness::new();
    h.online();
    assert_eq!(h.client.rows()[SID].title, "fix the flaky login test");
    h.open();
    let view = h.view();
    assert_eq!(
        view.cursor,
        Some(wire::Cursor {
            epoch: EPOCH.into(),
            seq: 4180
        })
    );
    assert_eq!(view.older_cursor.as_deref(), Some("m:120"));
    assert!(
        matches!(&view.items[0], Item::User { text, .. } if text == "the login test fails 1 in 5 runs")
    );
    assert!(
        matches!(&view.items[1], Item::Tool(tool) if tool.status.as_deref() == Some("completed"))
    );
    assert!(view.running);
    assert_eq!(view.pending.as_ref().unwrap().question_id, "q-19");

    h.server.expect_fixture(method::HISTORY, 0);
    let outputs = h.step(Input::Command(Command::Older(SID.into())));
    h.exchange(outputs);
    assert!(
        matches!(&h.view().items[0], Item::User { text, .. } if text == "check the login tests")
    );
    assert_eq!(h.view().older_cursor, None);
}

#[test]
fn live_updates_fold_and_text_notifications_are_coalesced() {
    let mut h = Harness::new();
    h.online();
    h.open();
    let first = h.live(4181, chunk("agent_message_chunk", "It races "));
    let second = h.live(4182, chunk("agent_message_chunk", "the cookie."));
    let changed = |event: &Event| matches!(event, Event::ThreadChanged { .. });
    assert!(!has_event(&first, changed));
    assert!(!has_event(&second, changed));
    assert!(!has_event(&h.tick(33), changed));
    assert!(has_event(&h.tick(34), changed));
    assert_eq!(last_assistant(h.view()), "It races the cookie.");

    for frame in fake::session_notifications().into_iter().take(9) {
        h.step(Input::Frame(frame));
    }
    assert!(
        h.view()
            .items
            .iter()
            .any(|i| matches!(i, Item::Thinking(s) if s == "Checking the test."))
    );
    assert!(
        h.view()
            .items
            .iter()
            .any(|i| matches!(i, Item::Tool(t) if t.tool_call_id == "toolu_01"))
    );
    assert!(
        h.view().items.iter().any(
            |i| matches!(i, Item::Plan(entries) if entries[0].content == "Check the login test")
        )
    );
    assert_eq!(h.view().usage.as_ref().unwrap().used, 81234);
    assert!(!h.view().running);
    assert!(h.view().pending.is_none());
    assert_eq!(h.view().token_usage.as_ref().unwrap().total_tokens, 111);
}

#[test]
fn reconnect_resumes_missed_events_once() {
    let mut h = Harness::new();
    h.online();
    h.open();
    h.step(Input::TransportDown("offline".into()));
    assert!(h.tick(1000).contains(&Output::Connect));
    h.server.expect_fixture(method::LIST, 0);
    h.server.expect_fixture(method::ATTACH, 1);
    h.connect();
    h.live(4182, chunk("agent_message_chunk", "session cookie."));
    assert_eq!(last_assistant(h.view()), "It races the session cookie.");
    assert_eq!(h.view().cursor.as_ref().unwrap().seq, 4182);
}

#[test]
fn new_epoch_replaces_the_view() {
    let mut h = Harness::new();
    h.online();
    h.open();
    let outputs = h.step(Input::Frame(Frame::notification(method::UPDATE,
        json!({"sessionId":SID,"epoch":"new","seq":1,"update":chunk("agent_message_chunk","stale")})).unwrap()));
    let mut result = fake::fixture_result(method::ATTACH, 0);
    result["epoch"] = json!("new");
    result["seq"] = json!(2);
    result["updates"] = json!([chunk("agent_message_chunk", "replacement")]);
    h.server.expect(
        method::ATTACH,
        Some(json!({"sessionId":SID,"limit":40})),
        Ok(result),
    );
    h.exchange(outputs);
    assert_eq!(h.view().cursor.as_ref().unwrap().epoch, "new");
    assert_eq!(h.view().items, vec![Item::Assistant("replacement".into())]);
}

#[test]
fn live_gap_reattaches_without_applying_the_out_of_order_frame() {
    let mut h = Harness::new();
    h.online();
    h.open();
    h.server.expect_fixture(method::ATTACH, 1);
    let outputs = h.live(4182, chunk("agent_message_chunk", "out of order"));
    assert_eq!(h.view().cursor.as_ref().unwrap().seq, 4180);
    h.exchange(outputs);
    assert_eq!(last_assistant(h.view()), "It races the session cookie.");
}

#[test]
fn unacknowledged_prompt_retries_with_the_same_id() {
    let mut h = Harness::new();
    h.online();
    let outputs = h.step(Input::Command(Command::Send {
        session: SID.into(),
        id: "stable-id".into(),
        text: "hello".into(),
        input: InputKind::Dictation,
    }));
    let frame = outputs
        .into_iter()
        .find_map(|output| match output {
            Output::Send(frame) => Some(frame),
            _ => None,
        })
        .unwrap();
    h.server.expect(
        method::PROMPT,
        Some(json!({
            "sessionId":SID,"clientMessageId":"stable-id","prompt":[{"type":"text","text":"hello"}],
            "_meta":{"axio":{"input":"dictation"}}
        })),
        Ok(json!({"turnId":"t-8"})),
    );
    h.server.receive(frame).unwrap(); // The server accepted it but its response was lost.
    h.step(Input::TransportDown("offline".into()));
    h.tick(1000);
    h.server.expect_fixture(method::LIST, 0);
    let outputs = h.connect();
    assert!(has_event(
        &outputs,
        |event| matches!(event, Event::PromptAccepted { id, turn, .. } if id == "stable-id" && turn == "t-8")
    ));
    assert_eq!(h.server.started_turns(), 1);
    assert_eq!(h.client.outbox_len(), 0);
}

#[test]
fn permission_resolved_elsewhere_withdraws_and_late_answer_is_handled() {
    let mut h = Harness::new();
    h.online();
    h.open();
    let answer = wire::PermissionParams {
        session_id: SID.into(),
        question_id: "q-19".into(),
        option_id: "0".into(),
    };
    let outputs = h.step(Input::Command(Command::Answer(answer.clone())));
    let answer_id = outputs
        .iter()
        .find_map(|output| match output {
            Output::Send(Frame::Request { id, .. }) => Some(*id),
            _ => None,
        })
        .unwrap();
    let resolved = h.live(
        4181,
        json!({"sessionUpdate":"_axio/permission_resolved",
        "questionId":"q-19","outcome":{"outcome":"selected","optionId":"3"},
        "by":{"kind":"terminal","name":"Terminal"}}),
    );
    assert!(has_event(
        &resolved,
        |event| matches!(event,Event::QuestionResolved { resolution, .. } if resolution.by.name == "Terminal")
    ));
    assert!(h.view().pending.is_none());
    let error = wire::RpcError::new(
        wire::ErrorReason::AlreadyAnswered,
        "Answered",
        wire::Extras::new(),
    );
    let late = h.step(Input::Frame(Frame::error(Some(answer_id), error)));
    assert!(has_event(
        &late,
        |event| matches!(event, Event::RpcError { error, .. } if error.reason() == Some("already_answered"))
    ));
    assert!(
        !h.step(Input::Command(Command::Answer(answer)))
            .iter()
            .any(|out| matches!(out, Output::Send(_)))
    );
}

#[test]
fn fake_clock_drives_backoff_to_30_seconds_and_foreground_resets_it() {
    let mut h = Harness::new();
    assert!(
        h.step(Input::Command(Command::Foreground))
            .contains(&Output::Connect)
    );
    let mut time = 0;
    for delay in [1000, 2000, 4000, 8000, 16000, 30000, 30000] {
        h.step(Input::TransportDown("offline".into()));
        assert_eq!(
            h.client.connection(),
            Connection::Offline {
                retry_at: time + delay
            }
        );
        assert!(!h.tick(time + delay - 1).contains(&Output::Connect));
        time += delay;
        assert!(h.tick(time).contains(&Output::Connect));
    }
    h.step(Input::TransportDown("offline".into()));
    assert!(
        h.step(Input::Command(Command::Foreground))
            .contains(&Output::Connect)
    );
    h.step(Input::TransportDown("offline".into()));
    assert_eq!(
        h.client.connection(),
        Connection::Offline {
            retry_at: time + 1000
        }
    );
}

#[test]
fn oversized_frame_surfaces_as_a_driver_connection_error() {
    use std::io::Write;
    struct OneConnection(Mutex<Option<memory::Pipe>>);
    impl Transport for OneConnection {
        fn connect(&self, _: &Endpoint) -> Result<Box<dyn Conn>, String> {
            self.0
                .lock()
                .unwrap()
                .take()
                .map(|pipe| Box::new(pipe) as Box<dyn Conn>)
                .ok_or_else(|| "offline".into())
        }
    }
    let (local, mut server) = memory::pipe();
    let driver = Driver::spawn(
        client(),
        endpoint(),
        OneConnection(Mutex::new(Some(local))),
        None,
    );
    driver.command(Command::Foreground).unwrap();
    server.write_all(&vec![b'x'; wire::MAX_FRAME + 1]).unwrap();
    loop {
        let event = driver.recv_timeout(Duration::from_secs(2)).unwrap();
        if let Event::Disconnected(reason) = event {
            assert!(reason.contains("frame exceeds"));
            break;
        }
    }
}

fn endpoint() -> Endpoint {
    Endpoint {
        computer: "host".into(),
        address: "memory".into(),
    }
}

#[test]
fn store_round_trips_and_ignores_corrupt_cache() {
    let mut h = Harness::new();
    h.online();
    h.open();
    let dir = std::env::temp_dir().join(format!("axio-remote-store-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let _cleanup = TestDir(&dir);
    let store = Store::new(&dir);
    let computer = Computer {
        id: "host".into(),
        name: "Mac".into(),
        address: "memory".into(),
        pin: "public-pin".into(),
        device_id: "phone".into(),
    };
    store
        .write_computers(std::slice::from_ref(&computer))
        .unwrap();
    assert_eq!(store.computers(), vec![computer]);
    let mut drafts = Drafts::new();
    drafts
        .entry("host".into())
        .or_default()
        .insert(SID.into(), "in progress".into());
    store.write_drafts(&drafts).unwrap();
    assert_eq!(store.drafts(), drafts);
    store.write_thread("host", SID, h.view()).unwrap();
    store.write_thread("host", SID, h.view()).unwrap();
    assert_eq!(store.thread("host", SID).as_ref(), Some(h.view()));
    std::fs::write(dir.join("computers.json"), "{").unwrap();
    assert!(store.computers().is_empty());
    let thread = std::fs::read_dir(dir.join("threads"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    let cache = std::fs::read_dir(thread.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    std::fs::write(cache.path(), "not JSON").unwrap();
    assert!(store.thread("host", SID).is_none());
    assert_eq!(store.drafts(), drafts);
}

struct TestDir<'a>(&'a std::path::Path);

impl Drop for TestDir<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0);
    }
}

#[test]
fn heartbeat_disconnects_without_a_reply() {
    let mut h = Harness::new();
    h.online();
    assert!(
        h.tick(14_999)
            .iter()
            .all(|out| !matches!(out, Output::Send(_)))
    );
    assert!(h.tick(15_000).iter().any(|out| matches!(out, Output::Send(Frame::Request { method, .. }) if method == wire::method::PING)));
    assert!(h.tick(25_000).contains(&Output::Disconnect));
}

#[test]
fn dismissal_and_timeout_send_only_the_offered_no() {
    for cause in [wire::Unanswered::Dismissed, wire::Unanswered::TimedOut] {
        let mut h = Harness::new();
        h.online();
        h.open();
        let outputs = h.step(Input::Command(Command::EndQuestion {
            session: SID.into(),
            id: "q-19".into(),
            cause,
        }));
        assert!(outputs.iter().any(|out| matches!(out, Output::Send(Frame::Request { method, params, .. })
            if method == wire::method::PERMISSION && params == &json!({"sessionId":SID,"questionId":"q-19","optionId":"3"}))));
        let replies = h.exchange(outputs);
        assert!(!has_event(&replies, |event| matches!(
            event,
            Event::RpcError { .. }
        )));
        assert_eq!(
            h.server.resolution(SID, "q-19").unwrap().outcome,
            wire::PermissionOutcome::Selected {
                option_id: "3".into()
            },
        );
        assert!(h.view().pending.is_none());
    }
}

#[test]
fn disconnect_and_withdrawal_clear_questions_as_no() {
    let mut h = Harness::new();
    h.online();
    h.open();
    let denied = |event: &Event| {
        matches!(event, Event::QuestionResolved { resolution, .. }
        if resolution.outcome == (wire::PermissionOutcome::Selected { option_id: "3".into() }))
    };
    assert!(has_event(
        &h.step(Input::TransportDown("offline".into())),
        denied
    ));
    assert!(h.view().pending.is_none());
    let decisions = h.server.disconnected();
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].outcome,
        wire::PermissionOutcome::Selected {
            option_id: "3".into()
        }
    );

    let mut h = Harness::new();
    h.online();
    h.open();
    assert!(has_event(
        &h.step(Input::Command(Command::Close(SID.into()))),
        denied
    ));
    let server_resolution = h
        .server
        .end_question(SID, wire::Unanswered::Withdrawn)
        .unwrap();
    assert_eq!(
        server_resolution.outcome,
        wire::PermissionOutcome::Selected {
            option_id: "3".into()
        }
    );
    assert!(h.view().pending.is_none());
}

#[test]
fn a_resume_reply_to_a_reset_request_closes_the_connection() {
    let mut h = Harness::new();
    h.online();
    h.open();
    let outputs = h.step(Input::Frame(Frame::notification(method::UPDATE,
        json!({"sessionId":SID,"epoch":"new","seq":1,"update":chunk("agent_message_chunk","stale")})).unwrap()));
    h.server.expect(
        method::ATTACH,
        Some(json!({"sessionId":SID,"limit":40})),
        Ok(fake::fixture_result(method::ATTACH, 1)),
    );
    let outputs = h.exchange(outputs);
    assert!(outputs.contains(&Output::Disconnect));
    assert_eq!(h.view().cursor.as_ref().unwrap().seq, 4180);
}

#[test]
fn a_delayed_ping_reply_does_not_shift_the_heartbeat() {
    let mut h = Harness::new();
    h.online();
    let ping = h.tick(15_000);
    h.tick(20_000);
    h.exchange(ping);
    assert!(h.tick(30_000).iter().any(|out| matches!(out,
        Output::Send(Frame::Request { method, .. }) if method == wire::method::PING)));
}

#[test]
fn creating_a_task_rejects_non_text_prompt_blocks() {
    let mut h = Harness::new();
    h.online();
    let outputs = h.step(Input::Command(Command::New(wire::NewParams {
        project_id: "p_1".into(),
        prompt: Some(vec![
            serde_json::from_value(json!({"type":"image","data":"example-only"})).unwrap(),
        ]),
        client_message_id: None,
    })));
    assert!(has_event(&outputs, |event| matches!(
        event,
        Event::Error(_)
    )));
    assert!(!outputs.iter().any(|out| matches!(out, Output::Send(_))));
}
