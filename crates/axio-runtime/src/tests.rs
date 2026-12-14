//! Loopback tests over plain HTTP and TLS with a private authority. No test
//! uses the network beyond loopback, and each one ends by checking that the
//! connection closed, no exchange remains and shutdown finds nothing running.

use std::io;
use std::net::SocketAddr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::*;

mod server;

use server::{BOUND, Backlog, Event, Server, Stall};

/// The signal budget: from cancellation to the caller's return.
const BUDGET: Duration = Duration::from_millis(100);
/// From cancellation to the peer seeing the connection close.
const TAIL: Duration = Duration::from_secs(1);
const GRACE: Duration = Duration::from_secs(1);
const SHORT: Duration = Duration::from_millis(200);
const CHUNKS: &[&str] = &["data: one\n\n", "data: two\n\n"];
/// The chunks and the half frame that `Stall::Body` sends. Body bytes reach
/// the reader as they arrive, before their frame is complete.
const PREFIX: &str = "data: one\n\ndata: two\n\npart";

/// Answers every name with the loopback server, as a scripted resolver.
fn config(addr: SocketAddr) -> Config {
    let resolve: lookup::Resolve = Arc::new(move |_, _| Ok(vec![addr]));
    Config {
        resolve,
        ..Config::default()
    }
    .only_trust(server::pem(server::CA))
    .unwrap()
}

fn observed(config: Config) -> (Config, Receiver<Phase>) {
    let (sender, phases) = mpsc::channel();
    let observe: Arc<dyn Fn(Phase) + Send + Sync> = Arc::new(move |phase| {
        let _ = sender.send(phase);
    });
    let config = Config {
        observe: Some(observe),
        ..config
    };
    (config, phases)
}

fn entered(phases: &Receiver<Phase>, phase: Phase) {
    while phases.recv_timeout(BOUND).expect("a phase") != phase {}
}

fn url(tls: bool, host: &str, addr: SocketAddr) -> String {
    let scheme = if tls { "https" } else { "http" };
    format!("{scheme}://{host}:{}/v1/stream", addr.port())
}

fn get(tls: bool, addr: SocketAddr) -> Request {
    Request::new("GET", &url(tls, "loopback.test", addr)).unwrap()
}

fn read_to_end(response: &mut Response) -> Result<String, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk()? {
        body.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8(body).unwrap())
}

fn read_exactly(response: &mut Response, len: usize) -> String {
    let mut body = Vec::new();
    while body.len() < len {
        body.extend_from_slice(&response.chunk().unwrap().expect("more body"));
    }
    String::from_utf8(body).unwrap()
}

/// Cancels when dropped, so a failed check in the canceller still releases
/// the blocked caller.
struct CancelOnDrop<'a>(&'a Cancel);

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct Stopped<T> {
    result: T,
    at: Instant,
    waited: Duration,
}

/// Runs `call` while another thread cancels as soon as `ready` returns.
fn cancel_during<T: Send>(
    cancel: &Cancel,
    ready: impl FnOnce() + Send,
    call: impl FnOnce() -> T,
) -> Stopped<T> {
    thread::scope(|scope| {
        let canceller = scope.spawn(move || {
            let cancelling = CancelOnDrop(cancel);
            ready();
            let at = Instant::now();
            drop(cancelling);
            at
        });
        let result = call();
        let returned = Instant::now();
        let at = canceller.join().unwrap();
        Stopped {
            result,
            at,
            waited: returned.saturating_duration_since(at),
        }
    })
}

fn failure<T>(result: Result<T, Error>) -> Error {
    match result {
        Ok(_) => panic!("the request succeeded"),
        Err(error) => error,
    }
}

fn assert_cancelled<T>(stopped: Stopped<Result<T, Error>>, phase: Phase) -> Instant {
    let error = failure(stopped.result);
    assert_eq!(
        (error.kind(), error.phase()),
        (Kind::Cancelled, Some(phase)),
        "{error}"
    );
    assert!(
        stopped.waited < BUDGET,
        "returned {:?} after cancellation",
        stopped.waited
    );
    stopped.at
}

fn assert_closed_within_tail(server: &Server, since: Instant) {
    let closed = server.closed().saturating_duration_since(since);
    assert!(closed < TAIL, "the connection closed {closed:?} later");
}

fn wait(done: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > TAIL {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

/// No exchange remains on the I/O thread and shutdown finds nothing running.
fn assert_released(runtime: Runtime) {
    assert!(
        wait(|| runtime.exchanges() == 0),
        "an exchange is still running"
    );
    runtime.shutdown(GRACE).expect("nothing outlives shutdown");
}

/// A resolver that waits for a release, as a slow system lookup would.
fn stalled_resolver() -> (lookup::Resolve, Receiver<()>, Sender<()>) {
    let (entered, started) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let resolve: lookup::Resolve = Arc::new(move |_, _| {
        let _ = entered.send(());
        let _ = gate.lock().unwrap().recv_timeout(BOUND);
        Err(io::Error::other("released"))
    });
    (resolve, started, release)
}

#[test]
fn streams_a_chunked_body_over_plain_http() {
    let server = Server::start(false, Stall::Never, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let request = Request::new("POST", &url(false, "loopback.test", server.addr))
        .unwrap()
        .header("content-type", "application/json")
        .unwrap()
        .header("authorization", "Bearer synthetic-test-token")
        .unwrap()
        .body(r#"{"input":"hello"}"#);
    let mut response = runtime.fetch(request, &Cancel::new()).unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    assert_eq!(read_to_end(&mut response).unwrap(), CHUNKS.concat());

    let Event::Request(sent) = server.until(|event| matches!(event, Event::Request(_))) else {
        unreachable!()
    };
    assert!(sent.starts_with("POST /v1/stream HTTP/1.1\r\n"), "{sent}");
    let lower = sent.to_ascii_lowercase();
    assert!(lower.contains(&format!(
        "\r\nhost: loopback.test:{}\r\n",
        server.addr.port()
    )));
    assert!(lower.contains("\r\ncontent-length: 17\r\n"));
    assert!(lower.contains("\r\nauthorization: bearer synthetic-test-token\r\n"));
    assert!(sent.ends_with("\r\n\r\n{\"input\":\"hello\"}"));
    server.closed();
    assert_released(runtime);
}

#[test]
fn a_host_header_replaces_the_one_from_the_url() {
    let server = Server::start(false, Stall::Never, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let request = get(false, server.addr)
        .header("Host", "gateway.test")
        .unwrap();
    let mut response = runtime.fetch(request, &Cancel::new()).unwrap();
    assert_eq!(read_to_end(&mut response).unwrap(), CHUNKS.concat());
    let Event::Request(sent) = server.until(|event| matches!(event, Event::Request(_))) else {
        unreachable!()
    };
    let hosts: Vec<_> = sent
        .lines()
        .filter(|line| line.to_ascii_lowercase().starts_with("host:"))
        .collect();
    assert_eq!(hosts.len(), 1, "{sent}");
    assert!(hosts[0].ends_with("gateway.test"), "{sent}");
    server.closed();
    assert_released(runtime);
}

#[test]
fn handles_cross_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<Runtime>();
    shared::<Response>();
    shared::<Cancel>();
    shared::<Error>();
}

#[test]
fn streams_over_tls_from_a_private_authority() {
    let server = Server::start(true, Stall::Never, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let mut response = runtime
        .fetch(get(true, server.addr), &Cancel::new())
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(read_to_end(&mut response).unwrap(), CHUNKS.concat());
    server.closed();
    assert_released(runtime);
}

#[test]
fn looks_up_localhost_with_the_system_resolver() {
    let server = Server::start(false, Stall::Never, CHUNKS);
    let runtime = Runtime::start(Config::default()).unwrap();
    let request = Request::new("GET", &url(false, "localhost", server.addr)).unwrap();
    let mut response = runtime.fetch(request, &Cancel::new()).unwrap();
    assert_eq!(read_to_end(&mut response).unwrap(), CHUNKS.concat());
    assert!(
        wait(|| runtime.lookups() == 0),
        "the lookup thread is still running"
    );
    server.closed();
    assert_released(runtime);
}

#[test]
fn refuses_a_certificate_for_another_name() {
    let server = Server::start(true, Stall::Never, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let request = Request::new("GET", &url(true, "wrong.test", server.addr)).unwrap();
    let error = failure(runtime.fetch(request, &Cancel::new()));
    assert_eq!(
        (error.kind(), error.phase()),
        (Kind::Tls, Some(Phase::Handshake)),
        "{error}"
    );
    assert!(!error.is_network());
    let Event::Failed(refused) = server.until(|event| matches!(event, Event::Failed(_))) else {
        unreachable!()
    };
    assert!(!refused.is_empty());
    assert_released(runtime);
}

#[test]
fn cancellation_before_the_request_sends_nothing() {
    let (config, phases) = observed(Config::default());
    let runtime = Runtime::start(config).unwrap();
    let cancel = Cancel::new();
    cancel.cancel();
    let error =
        failure(runtime.fetch(Request::new("GET", "http://127.0.0.1:9/").unwrap(), &cancel));
    assert_eq!((error.kind(), error.phase()), (Kind::Cancelled, None));
    assert!(phases.try_recv().is_err(), "the exchange started");
    assert_released(runtime);
}

#[test]
fn cancellation_during_lookup_leaves_only_the_resolver_call() {
    let (resolve, started, release) = stalled_resolver();
    let runtime = Runtime::start(Config {
        resolve,
        ..Config::default()
    })
    .unwrap();
    // Bound after the runtime, so a failure releases the resolver first.
    let release = release;
    let cancel = Cancel::new();
    let request = Request::new("GET", "http://stalled.test:9/").unwrap();
    let stopped = cancel_during(
        &cancel,
        move || started.recv_timeout(BOUND).unwrap(),
        || runtime.fetch(request, &cancel),
    );
    assert_cancelled(stopped, Phase::Lookup);
    assert!(
        wait(|| runtime.exchanges() == 0),
        "the exchange is still running"
    );
    assert_eq!(
        runtime.lookups(),
        1,
        "the system call is the documented exception"
    );
    release.send(()).unwrap();
    assert!(
        wait(|| runtime.lookups() == 0),
        "the lookup thread did not end"
    );
    assert_released(runtime);
}

#[test]
fn shutdown_hands_back_a_lookup_that_outlives_its_grace() {
    let (resolve, started, release) = stalled_resolver();
    let runtime = Runtime::start(Config {
        resolve,
        ..Config::default()
    })
    .unwrap();
    let release = release;
    let cancel = Cancel::new();
    let request = Request::new("GET", "http://stalled.test:9/").unwrap();
    let stopped = cancel_during(
        &cancel,
        move || started.recv_timeout(BOUND).unwrap(),
        || runtime.fetch(request, &cancel),
    );
    assert_cancelled(stopped, Phase::Lookup);
    let lingering = runtime.shutdown(Duration::from_millis(50)).unwrap_err();
    assert_eq!(lingering.threads(), 1);
    release.send(()).unwrap();
    lingering.join();
}

#[test]
fn cancellation_during_connect() {
    let backlog = Backlog::new();
    let (config, phases) = observed(Config::default());
    let runtime = Runtime::start(config).unwrap();
    let cancel = Cancel::new();
    let request = Request::new("GET", &format!("http://{}/", backlog.addr)).unwrap();
    let stopped = cancel_during(
        &cancel,
        move || {
            entered(&phases, Phase::Connect);
            thread::sleep(Duration::from_millis(50));
        },
        || runtime.fetch(request, &cancel),
    );
    assert_cancelled(stopped, Phase::Connect);
    assert_released(runtime);
}

#[test]
fn cancellation_during_the_tls_handshake() {
    let server = Server::start(true, Stall::Handshake, &[]);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let cancel = Cancel::new();
    let stopped = cancel_during(
        &cancel,
        || {
            server.until(|event| matches!(event, Event::Hello));
        },
        || runtime.fetch(get(true, server.addr), &cancel),
    );
    let at = assert_cancelled(stopped, Phase::Handshake);
    assert_closed_within_tail(&server, at);
    assert_released(runtime);
}

#[test]
fn cancellation_while_waiting_for_the_response_head() {
    for tls in [false, true] {
        let server = Server::start(tls, Stall::Head, CHUNKS);
        let runtime = Runtime::start(config(server.addr)).unwrap();
        let cancel = Cancel::new();
        let stopped = cancel_during(
            &cancel,
            || {
                server.until(|event| matches!(event, Event::Request(_)));
            },
            || runtime.fetch(get(tls, server.addr), &cancel),
        );
        let at = assert_cancelled(stopped, Phase::Request);
        assert_closed_within_tail(&server, at);
        assert_released(runtime);
    }
}

#[test]
fn cancellation_after_a_partial_frame() {
    for tls in [false, true] {
        let server = Server::start(tls, Stall::Body, CHUNKS);
        let runtime = Runtime::start(config(server.addr)).unwrap();
        let cancel = Cancel::new();
        let mut response = runtime.fetch(get(tls, server.addr), &cancel).unwrap();
        assert_eq!(read_exactly(&mut response, PREFIX.len()), PREFIX);
        let stopped = cancel_during(
            &cancel,
            || {
                server.until(|event| matches!(event, Event::Prefix));
                // Let the reader block on the missing half of the frame.
                thread::sleep(Duration::from_millis(50));
            },
            || response.chunk(),
        );
        let at = assert_cancelled(stopped, Phase::Body);
        assert_closed_within_tail(&server, at);
        assert!(matches!(response.chunk(), Err(error) if error.kind() == Kind::Cancelled));
        drop(response);
        assert_released(runtime);
    }
}

#[test]
fn cancellation_while_the_reader_stops_reading() {
    let server = Server::start(true, Stall::Flood, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let cancel = Cancel::new();
    let mut response = runtime.fetch(get(true, server.addr), &cancel).unwrap();
    assert_eq!(
        read_exactly(&mut response, CHUNKS.concat().len()),
        CHUNKS.concat()
    );
    server.until(|event| matches!(event, Event::Prefix));
    // A blocked writer stops reading while the peer keeps sending.
    thread::sleep(Duration::from_millis(100));
    let at = Instant::now();
    cancel.cancel();
    let error = failure(response.chunk());
    assert_eq!(
        (error.kind(), error.phase()),
        (Kind::Cancelled, Some(Phase::Body))
    );
    assert_closed_within_tail(&server, at);
    drop(response);
    assert_released(runtime);
}

#[test]
fn dropping_the_response_closes_the_connection() {
    let server = Server::start(true, Stall::Body, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let mut response = runtime
        .fetch(get(true, server.addr), &Cancel::new())
        .unwrap();
    assert_eq!(read_exactly(&mut response, PREFIX.len()), PREFIX);
    server.until(|event| matches!(event, Event::Prefix));
    let at = Instant::now();
    drop(response);
    assert_closed_within_tail(&server, at);
    assert_released(runtime);
}

#[test]
fn shutdown_stops_a_live_exchange() {
    let server = Server::start(true, Stall::Body, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let mut response = runtime
        .fetch(get(true, server.addr), &Cancel::new())
        .unwrap();
    assert_eq!(read_exactly(&mut response, PREFIX.len()), PREFIX);
    server.until(|event| matches!(event, Event::Prefix));
    let at = Instant::now();
    runtime.shutdown(GRACE).expect("nothing outlives shutdown");
    let error = failure(response.chunk());
    assert_eq!(
        (error.kind(), error.phase()),
        (Kind::Closed, Some(Phase::Body))
    );
    assert_closed_within_tail(&server, at);
}

#[test]
fn a_truncated_body_is_a_network_failure() {
    let server = Server::start(true, Stall::Truncate, CHUNKS);
    let runtime = Runtime::start(config(server.addr)).unwrap();
    let mut response = runtime
        .fetch(get(true, server.addr), &Cancel::new())
        .unwrap();
    assert_eq!(read_exactly(&mut response, PREFIX.len()), PREFIX);
    let error = loop {
        match response.chunk() {
            Ok(Some(_)) => {}
            Ok(None) => panic!("a truncated body ended cleanly"),
            Err(error) => break error,
        }
    };
    assert_eq!(
        (error.kind(), error.phase()),
        (Kind::Network, Some(Phase::Body)),
        "{error}"
    );
    drop(response);
    assert_released(runtime);
}

#[test]
fn each_deadline_ends_the_request_as_a_network_failure() {
    let short = Deadlines {
        connect: SHORT,
        response: SHORT,
        idle: SHORT,
    };
    let timed_out = |error: Error, phase, started: Instant| {
        assert_eq!(
            (error.kind(), error.phase()),
            (Kind::Timeout, Some(phase)),
            "{error}"
        );
        assert!(error.is_network());
        let elapsed = started.elapsed();
        assert!(elapsed >= SHORT && elapsed < SHORT + TAIL, "{elapsed:?}");
    };

    let backlog = Backlog::new();
    let runtime = Runtime::start(Config::default().deadlines(short)).unwrap();
    let started = Instant::now();
    let request = Request::new("GET", &format!("http://{}/", backlog.addr)).unwrap();
    timed_out(
        failure(runtime.fetch(request, &Cancel::new())),
        Phase::Connect,
        started,
    );
    assert_released(runtime);

    let server = Server::start(true, Stall::Head, CHUNKS);
    let runtime = Runtime::start(config(server.addr).deadlines(short)).unwrap();
    let started = Instant::now();
    timed_out(
        failure(runtime.fetch(get(true, server.addr), &Cancel::new())),
        Phase::Request,
        started,
    );
    server.closed();
    assert_released(runtime);

    let server = Server::start(true, Stall::Body, CHUNKS);
    let runtime = Runtime::start(config(server.addr).deadlines(short)).unwrap();
    let mut response = runtime
        .fetch(get(true, server.addr), &Cancel::new())
        .unwrap();
    assert_eq!(read_exactly(&mut response, PREFIX.len()), PREFIX);
    let started = Instant::now();
    timed_out(failure(response.chunk()), Phase::Body, started);
    server.closed();
    drop(response);
    assert_released(runtime);
}

#[test]
fn rejects_unusable_requests_and_roots() {
    let input = |result: Result<Request, Error>| failure(result).kind() == Kind::Input;
    assert!(input(Request::new("GET", "ftp://example.test/")));
    assert!(input(Request::new(
        "GET",
        "https://user:secret@example.test/"
    )));
    assert!(input(Request::new("GET", "/relative")));
    assert!(input(
        Request::new("GET", "http://example.test/")
            .and_then(|request| request.header("bad name", "value"))
    ));
    assert!(input(
        Request::new("GET", "http://example.test/")
            .and_then(|request| request.header("name", "line\nbreak"))
    ));
    let root = Config::default().only_trust(b"not a certificate");
    assert_eq!(root.err().map(|error| error.kind()), Some(Kind::Input));
}

/// A resolver that answers every name with `addresses`.
fn answering(addresses: Vec<SocketAddr>) -> lookup::Resolve {
    Arc::new(move |_, _| Ok(addresses.clone()))
}

#[test]
fn a_loopback_request_connects_only_to_loopback_addresses() {
    // Any name that resolves to loopback is served, over plain HTTP or TLS.
    for tls in [false, true] {
        let server = Server::start(tls, Stall::Never, CHUNKS);
        let runtime = Runtime::start(Config {
            resolve: answering(vec![server.addr]),
            ..config(server.addr)
        })
        .unwrap();
        let request = Request::new("GET", &url(tls, "loopback.test", server.addr))
            .unwrap()
            .loopback();
        let mut response = runtime.fetch(request, &Cancel::new()).unwrap();
        assert_eq!(read_to_end(&mut response).unwrap(), CHUNKS.concat());
        server.closed();
        assert_released(runtime);
    }

    // A name with any address beyond loopback is refused before any
    // connection, even to the loopback address it also has.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let local = listener.local_addr().unwrap();
    let beyond: SocketAddr = ([192, 0, 2, 1], local.port()).into();
    let mapped: SocketAddr = "[::ffff:127.0.0.1]:9".parse().unwrap();
    for addresses in [
        vec![beyond],
        vec![local, beyond],
        vec![beyond, local],
        vec![mapped],
    ] {
        let runtime = Runtime::start(Config {
            resolve: answering(addresses),
            ..Config::default()
        })
        .unwrap();
        let request = Request::new("GET", &url(false, "localhost", local))
            .unwrap()
            .loopback();
        let error = failure(runtime.fetch(request, &Cancel::new()));
        assert_eq!(
            (error.kind(), error.phase()),
            (Kind::NotLoopback, Some(Phase::Connect)),
            "{error}"
        );
        assert!(!error.is_network());
        assert_released(runtime);
    }
    // Address literals are checked the same way.
    for host in ["192.0.2.1", "[::ffff:127.0.0.1]", "[2001:db8::1]"] {
        let runtime = Runtime::start(Config::default()).unwrap();
        let request = Request::new("GET", &format!("http://{host}:{}/", local.port()))
            .unwrap()
            .loopback();
        let error = failure(runtime.fetch(request, &Cancel::new()));
        assert_eq!(error.kind(), Kind::NotLoopback, "{error}");
        assert_released(runtime);
    }
    assert_eq!(
        listener.accept().err().map(|error| error.kind()),
        Some(io::ErrorKind::WouldBlock),
        "a refused request connected"
    );
}
