//! A loopback HTTP/1.1 server that answers one scripted reply per
//! connection, records each request and reports when the client closes.
//! Every wait is bounded, so a failing test still joins it.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(super) const BOUND: Duration = Duration::from_secs(5);
/// How long the server waits for a connection it does not expect.
const EXTRA: Duration = Duration::from_millis(300);

pub(super) struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// Body bytes per chunk, each written and flushed on its own.
    chunk: usize,
    /// Send only this many body bytes, then wait for the client to close.
    stall: Option<usize>,
    /// Read the request, then close the connection without answering.
    drop: bool,
}

impl Reply {
    pub(super) fn stream(body: &[u8]) -> Reply {
        Reply {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            body: body.to_vec(),
            chunk: 7,
            stall: None,
            drop: false,
        }
    }

    pub(super) fn stream_head(mut self, status: u16, content_type: Option<&str>) -> Reply {
        self.status = status;
        self.headers.clear();
        self.chunk = 2;
        if let Some(value) = content_type {
            self = self.header("content-type", value);
        }
        self
    }

    pub(super) fn status(status: u16, content_type: &str, body: &str) -> Reply {
        Reply {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            body: body.as_bytes().to_vec(),
            chunk: usize::MAX,
            stall: None,
            drop: false,
        }
    }

    pub(super) fn header(mut self, name: &str, value: &str) -> Reply {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Never send the response head.
    pub(super) fn silent() -> Reply {
        Reply {
            stall: Some(0),
            status: 0,
            ..Reply::stream(b"")
        }
    }

    /// Read the request, then close the connection without a response,
    /// as a server that went away mid-request would.
    pub(super) fn dropped() -> Reply {
        Reply {
            drop: true,
            ..Reply::stream(b"")
        }
    }

    /// Send the head and `sent` body bytes, then wait.
    pub(super) fn stall_after(mut self, sent: usize) -> Reply {
        self.stall = Some(sent);
        self
    }
}

#[derive(Debug)]
pub(super) enum Event {
    Request(String),
    Prefix,
    Closed(Instant),
    /// A connection arrived after every reply was served.
    Extra,
    Open,
    Failed(String),
}

pub(super) struct Server {
    pub(super) addr: SocketAddr,
    events: Mutex<Receiver<Event>>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub(super) fn start(replies: Vec<Reply>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let (sender, events) = mpsc::channel();
        let thread = thread::spawn(move || {
            for reply in &replies {
                if let Err(error) = serve(&listener, reply, &sender) {
                    let _ = sender.send(Event::Failed(error.to_string()));
                    return;
                }
            }
            if accept(&listener, EXTRA).is_ok() {
                let _ = sender.send(Event::Extra);
            }
        });
        Server {
            addr,
            events: Mutex::new(events),
            thread: Some(thread),
        }
    }

    pub(super) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1/responses", self.addr.port())
    }

    /// The base address of a Chat Completions-compatible server.
    pub(super) fn base(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.addr.port())
    }

    pub(super) fn next(&self) -> Event {
        let event = self
            .events
            .lock()
            .unwrap()
            .recv_timeout(BOUND)
            .expect("a server event");
        if let Event::Failed(error) = &event {
            panic!("the server failed: {error}");
        }
        event
    }

    /// The request the server read next. Panics on any other event.
    pub(super) fn request(&self) -> String {
        match self.next() {
            Event::Request(request) => request,
            event => panic!("expected a request, got {event:?}"),
        }
    }

    /// When the server saw the client close the connection.
    pub(super) fn closed(&self) -> Instant {
        loop {
            match self.next() {
                Event::Closed(at) => return at,
                Event::Request(_) | Event::Prefix => {}
                event => panic!("the client kept the connection open: {event:?}"),
            }
        }
    }

    /// Joins the server and returns what it reported after the last event
    /// read: no event at all means no connection came after the replies.
    pub(super) fn finish(mut self) -> Vec<Event> {
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
        self.events.lock().unwrap().try_iter().collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn accept(listener: &TcpListener, bound: Duration) -> io::Result<TcpStream> {
    let started = Instant::now();
    loop {
        match listener.accept() {
            Ok((tcp, _)) => {
                // Accepted sockets inherit non-blocking mode on some platforms.
                tcp.set_nonblocking(false)?;
                return Ok(tcp);
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock && started.elapsed() < bound => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error),
        }
    }
}

fn serve(listener: &TcpListener, reply: &Reply, events: &Sender<Event>) -> io::Result<()> {
    let mut tcp = accept(listener, BOUND)?;
    tcp.set_read_timeout(Some(BOUND))?;
    tcp.set_write_timeout(Some(BOUND))?;
    let request = read_request(&mut tcp)?;
    let _ = events.send(Event::Request(request));
    if reply.drop {
        return Ok(());
    }
    if reply.status == 0 {
        return watch(tcp, events);
    }
    match respond(&mut tcp, reply, events) {
        Ok(()) => watch(tcp, events),
        // The client may close as soon as it has what it needs, while the
        // rest of the reply is still being written.
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            ) =>
        {
            let _ = events.send(Event::Closed(Instant::now()));
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn respond(tcp: &mut TcpStream, reply: &Reply, events: &Sender<Event>) -> io::Result<()> {
    let reason = match reply.status {
        200 => "OK",
        307 => "Temporary Redirect",
        _ => "Status",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", reply.status);
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("transfer-encoding: chunked\r\n\r\n");
    tcp.write_all(head.as_bytes())?;
    tcp.flush()?;
    let sent = reply
        .stall
        .unwrap_or(reply.body.len())
        .min(reply.body.len());
    for chunk in reply.body[..sent].chunks(reply.chunk.max(1)) {
        write!(tcp, "{:x}\r\n", chunk.len())?;
        tcp.write_all(chunk)?;
        tcp.write_all(b"\r\n")?;
        tcp.flush()?;
    }
    if reply.stall.is_some() {
        let _ = events.send(Event::Prefix);
    } else {
        tcp.write_all(b"0\r\n\r\n")?;
        tcp.flush()?;
    }
    Ok(())
}

/// Read until the client closes the connection or the bound passes.
fn watch(mut tcp: TcpStream, events: &Sender<Event>) -> io::Result<()> {
    let mut buffer = [0; 4096];
    loop {
        match tcp.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                let _ = events.send(Event::Open);
                return Ok(());
            }
            // A reset also means the client closed.
            Err(_) => break,
        }
    }
    let _ = events.send(Event::Closed(Instant::now()));
    Ok(())
}

fn read_request(tcp: &mut TcpStream) -> io::Result<String> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    let head = loop {
        if let Some(at) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        let read = tcp.read(&mut buffer)?;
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
        let read = tcp.read(&mut buffer)?;
        if read == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        data.extend_from_slice(&buffer[..read]);
    }
    String::from_utf8(data).map_err(io::Error::other)
}
