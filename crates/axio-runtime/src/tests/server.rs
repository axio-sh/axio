//! A loopback HTTP/1.1 server that can stall at each phase of an exchange
//! and reports when the client closes the connection. Every wait is
//! bounded, so a failing test still joins it.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(super) const BOUND: Duration = Duration::from_secs(5);

pub(super) const CA: &str = include_str!("../../tests/fixtures/ca.crt");
const CERTIFICATE: &str = include_str!("../../tests/fixtures/server.crt");
const KEY: &str = include_str!("../../tests/fixtures/server-key.pkcs8");

/// The fixtures start with a label line above the PEM block.
pub(super) fn pem(text: &str) -> &[u8] {
    &text.as_bytes()[text.find("-----BEGIN").unwrap()..]
}

fn acceptor() -> &'static native_tls::TlsAcceptor {
    // One identity per test process. On Windows each import stores the key
    // in a persisted container named from a per-process counter, so this
    // reuses one container across runs.
    static ACCEPTOR: OnceLock<native_tls::TlsAcceptor> = OnceLock::new();
    ACCEPTOR.get_or_init(|| {
        let identity = native_tls::Identity::from_pkcs8(pem(CERTIFICATE), pem(KEY)).unwrap();
        native_tls::TlsAcceptor::new(identity).unwrap()
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stall {
    /// Serve the whole response.
    Never,
    /// Accept TCP but never answer the client's TLS hello.
    Handshake,
    /// Read the request but never send a response head.
    Head,
    /// Send the chunks, then half of another chunk, then wait.
    Body,
    /// Send the chunks and half of another chunk, then close.
    Truncate,
    /// Send the chunks, then keep writing until writes fail.
    Flood,
}

#[derive(Debug)]
pub(super) enum Event {
    Accepted,
    Hello,
    Request(String),
    Prefix,
    Closed(Instant),
    Open,
    Failed(String),
}

pub(super) struct Server {
    pub(super) addr: SocketAddr,
    events: Mutex<Receiver<Event>>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub(super) fn start(tls: bool, stall: Stall, chunks: &[&str]) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let chunks: Vec<String> = chunks.iter().map(|chunk| chunk.to_string()).collect();
        let (sender, events) = mpsc::channel();
        let thread = thread::spawn(move || {
            let events = sender;
            if let Err(error) = serve(&listener, tls, stall, &chunks, &events) {
                let _ = events.send(Event::Failed(error.to_string()));
            }
        });
        Server {
            addr,
            events: Mutex::new(events),
            thread: Some(thread),
        }
    }

    pub(super) fn next(&self) -> Event {
        self.events
            .lock()
            .unwrap()
            .recv_timeout(BOUND)
            .expect("a server event")
    }

    /// Skip events until one matches, and return it.
    pub(super) fn until(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        loop {
            let event = self.next();
            if wanted(&event) {
                return event;
            }
            if let Event::Failed(_) | Event::Open | Event::Closed(_) = event {
                panic!("unexpected server event {event:?}");
            }
        }
    }

    /// The instant the server saw the client close the connection.
    pub(super) fn closed(&self) -> Instant {
        match self.until(|event| matches!(event, Event::Closed(_) | Event::Open)) {
            Event::Closed(at) => at,
            event => panic!("the client kept the connection open: {event:?}"),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
    listener: &TcpListener,
    tls: bool,
    stall: Stall,
    chunks: &[String],
    events: &Sender<Event>,
) -> io::Result<()> {
    let tcp = accept(listener)?;
    tcp.set_read_timeout(Some(BOUND))?;
    tcp.set_write_timeout(Some(BOUND))?;
    let _ = events.send(Event::Accepted);
    if stall == Stall::Handshake {
        return watch(tcp, events, true);
    }
    if tls {
        let stream = acceptor()
            .accept(tcp)
            .map_err(|error| io::Error::other(error.to_string()))?;
        respond(stream, stall, chunks, events)
    } else {
        respond(tcp, stall, chunks, events)
    }
}

fn accept(listener: &TcpListener) -> io::Result<TcpStream> {
    let started = Instant::now();
    loop {
        match listener.accept() {
            Ok((tcp, _)) => {
                // Accepted sockets inherit non-blocking mode on some platforms.
                tcp.set_nonblocking(false)?;
                return Ok(tcp);
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock && started.elapsed() < BOUND => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error),
        }
    }
}

fn respond<S: Read + Write>(
    mut stream: S,
    stall: Stall,
    chunks: &[String],
    events: &Sender<Event>,
) -> io::Result<()> {
    let request = read_request(&mut stream)?;
    let _ = events.send(Event::Request(request));
    if stall == Stall::Head {
        return watch(stream, events, false);
    }
    stream.write_all(
        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n",
    )?;
    for chunk in chunks {
        write!(stream, "{:x}\r\n{chunk}\r\n", chunk.len())?;
    }
    stream.flush()?;
    match stall {
        Stall::Body | Stall::Truncate => {
            // Eight bytes declared and four sent: a partial frame.
            stream.write_all(b"8\r\npart")?;
            stream.flush()?;
            let _ = events.send(Event::Prefix);
            if stall == Stall::Truncate {
                return Ok(());
            }
        }
        Stall::Flood => {
            let _ = events.send(Event::Prefix);
            let block = format!("{:x}\r\n{}\r\n", 64 * 1024, "x".repeat(64 * 1024));
            let started = Instant::now();
            loop {
                match stream.write_all(block.as_bytes()) {
                    Ok(()) if started.elapsed() < BOUND => continue,
                    Ok(()) => {
                        let _ = events.send(Event::Open);
                        return Ok(());
                    }
                    Err(error) if is_timeout(&error) => {
                        let _ = events.send(Event::Open);
                        return Ok(());
                    }
                    Err(_) => {
                        let _ = events.send(Event::Closed(Instant::now()));
                        return Ok(());
                    }
                }
            }
        }
        _ => {
            stream.write_all(b"0\r\n\r\n")?;
            stream.flush()?;
        }
    }
    watch(stream, events, false)
}

/// Read until the client closes the connection or the bound passes.
fn watch<S: Read>(mut stream: S, events: &Sender<Event>, hello: bool) -> io::Result<()> {
    let mut buffer = [0; 4096];
    let mut said_hello = false;
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {
                if hello && !said_hello {
                    said_hello = true;
                    let _ = events.send(Event::Hello);
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if is_timeout(&error) => {
                let _ = events.send(Event::Open);
                return Ok(());
            }
            // A reset or an abrupt TLS end also means the client closed.
            Err(_) => break,
        }
    }
    let _ = events.send(Event::Closed(Instant::now()));
    Ok(())
}

fn is_timeout(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

fn read_request<S: Read>(stream: &mut S) -> io::Result<String> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    let head = loop {
        if let Some(at) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        data.extend_from_slice(&buffer[..read]);
    };
    let lower = String::from_utf8_lossy(&data[..head]).to_ascii_lowercase();
    let length: usize = lower
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map_or(Ok(0), |value| value.trim().parse())
        .map_err(io::Error::other)?;
    while data.len() < head + length {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        data.extend_from_slice(&buffer[..read]);
    }
    String::from_utf8(data).map_err(io::Error::other)
}

/// A listener whose accept queue is full, so a new connection stalls in
/// connect on platforms that drop or retry the excess handshake.
pub(super) struct Backlog {
    pub(super) addr: SocketAddr,
    _listener: TcpListener,
    _held: Vec<TcpStream>,
}

impl Backlog {
    pub(super) fn new() -> Backlog {
        let listener = {
            // Tokio's socket builder is the approved way to set a backlog; it
            // needs a reactor only until the listener is handed back.
            let reactor = tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .build()
                .unwrap();
            let _entered = reactor.enter();
            let socket = tokio::net::TcpSocket::new_v4().unwrap();
            socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
            socket.listen(1).unwrap().into_std().unwrap()
        };
        let addr = listener.local_addr().unwrap();
        let mut held = Vec::new();
        for _ in 0..64 {
            match TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
                Ok(tcp) => held.push(tcp),
                Err(_) => {
                    return Backlog {
                        addr,
                        _listener: listener,
                        _held: held,
                    };
                }
            }
        }
        panic!("the accept queue never filled");
    }
}
