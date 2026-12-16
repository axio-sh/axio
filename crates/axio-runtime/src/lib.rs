//! The I/O thread, the HTTP transport, the [process door](process) and the
//! [shell tool](shell).
//!
//! [`Runtime::start`] spawns one thread that runs a current-thread Tokio
//! runtime for the life of the handle. [`Runtime::fetch`] sends one
//! HTTP/1.1 request over plain TCP or TLS and blocks the caller until the
//! response head arrives. [`Response::chunk`] then blocks for each piece of
//! the body. One piece waits for the caller at a time, so a slow reader
//! holds back the connection instead of filling memory.
//!
//! A [`Cancel`] ends the request in any phase: name lookup, connect, TLS
//! handshake, waiting for the response head, reading the body or waiting for
//! the caller to read. The caller returns as soon as the cancellation is
//! recorded, and the I/O thread drops the connection on its next turn.
//! Dropping a [`Response`] ends its exchange the same way. Deadlines bound
//! connection setup, the wait for the response head and silence between
//! body frames.
//!
//! The one piece of work that can outlive a cancellation is a system name
//! lookup, which some platforms cannot interrupt. Its answer is discarded,
//! its thread ends when the resolver returns, and [`Runtime::shutdown`]
//! joins it within the grace period or hands it back in [`Lingering`].
//!
//! The I/O thread also owns every child process, from start to reaping.
//! Shutdown cuts each child's grace period short and waits for its process
//! group or job to end. A child that never exits keeps the I/O thread
//! running, and shutdown hands that thread back in [`Lingering`]. If the
//! process dies before the I/O thread can end its children, the
//! [process door](process) still ends them.

use std::fmt;
use std::io;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use http_body_util::Full;
use hyper::header::{HOST, HeaderName, HeaderValue};
use hyper::http::uri::PathAndQuery;
use hyper::{HeaderMap, Method};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

pub mod background;
mod cancel;
pub mod credentials;
pub mod environment;
mod error;
mod exchange;
pub mod files;
pub mod instructions;
mod lookup;
mod mailbox;
pub mod models;
pub mod outputs;
pub mod places;
pub mod process;
pub mod provider;
pub mod reasoning;
pub mod session;
pub mod settings;
pub mod shell;
pub mod tasks;
mod tls;
pub mod usage;

pub use cancel::Cancel;
pub use error::{Error, Kind, Phase};
pub use hyper::body::Bytes;

use cancel::Wake;
use exchange::{Job, Shared};
use mailbox::{Item, Mailbox, Producer};

/// Work for the I/O thread.
enum Work {
    Exchange(Job),
    Process(process::Job),
}

/// Upper bounds on silence in each part of an exchange.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Deadlines {
    /// Name lookup, the TCP connection and the TLS handshake together.
    pub connect: Duration,
    /// From the established connection to the complete response head.
    pub response: Duration,
    /// Between body frames. Time spent waiting for the caller to read is
    /// not counted. A model that thinks without streaming its thinking,
    /// as Anthropic's models do by default, sends nothing for as long as
    /// it thinks, so this allows a long pause.
    pub idle: Duration,
}

impl Default for Deadlines {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            response: Duration::from_secs(30),
            idle: Duration::from_secs(120),
        }
    }
}

#[derive(Clone)]
pub struct Config {
    deadlines: Deadlines,
    roots: Option<Vec<Vec<u8>>>,
    resolve: lookup::Resolve,
    observe: Option<Arc<dyn Fn(Phase) + Send + Sync>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            deadlines: Deadlines::default(),
            roots: None,
            resolve: lookup::system(),
            observe: None,
        }
    }
}

impl Config {
    pub fn deadlines(mut self, deadlines: Deadlines) -> Self {
        self.deadlines = deadlines;
        self
    }

    /// Trust this PEM root certificate instead of the platform's trust
    /// store, for example a private authority. Call again to add another.
    pub fn only_trust(mut self, pem: &[u8]) -> Result<Self, Error> {
        tls::check_root(pem).map_err(|error| Error::new(Kind::Input, None, error))?;
        self.roots.get_or_insert_default().push(pem.to_vec());
        Ok(self)
    }
}

/// One HTTP/1.1 request. Redirects are never followed.
pub struct Request {
    method: Method,
    https: bool,
    loopback: bool,
    host: String,
    port: u16,
    target: hyper::Uri,
    authority: HeaderValue,
    headers: HeaderMap,
    body: Bytes,
}

impl Request {
    /// Accepts absolute `http` and `https` URLs without user information.
    pub fn new(method: &str, url: &str) -> Result<Self, Error> {
        let input = |detail| Error::new(Kind::Input, None, detail);
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| input("invalid method"))?;
        let uri: hyper::Uri = url.parse().map_err(|_| input("invalid URL"))?;
        let https = match uri.scheme_str() {
            Some("https") => true,
            Some("http") => false,
            _ => return Err(input("the URL must use http or https")),
        };
        let authority = uri
            .authority()
            .ok_or_else(|| input("the URL has no host"))?;
        if authority.as_str().contains('@') {
            return Err(input("the URL must not contain credentials"));
        }
        let host = authority
            .host()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let port = authority.port_u16().unwrap_or(if https { 443 } else { 80 });
        let target = uri
            .path_and_query()
            .cloned()
            .unwrap_or_else(|| PathAndQuery::from_static("/"));
        Ok(Self {
            method,
            https,
            loopback: false,
            host: host.to_owned(),
            port,
            target: target.into(),
            authority: HeaderValue::from_str(authority.as_str())
                .map_err(|_| input("invalid host"))?,
            headers: HeaderMap::new(),
            body: Bytes::new(),
        })
    }

    /// Adds a header. A second value for the same name is sent as well.
    /// A `host` header replaces the one taken from the URL.
    pub fn header(mut self, name: &str, value: &str) -> Result<Self, Error> {
        let input = |detail| Error::new(Kind::Input, None, detail);
        let name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| input("invalid header name"))?;
        let value = HeaderValue::from_str(value).map_err(|_| input("invalid header value"))?;
        self.headers.append(name, value);
        Ok(self)
    }

    pub fn body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = body.into();
        self
    }

    /// Connects only to a loopback address. Every address the host
    /// resolves to must be loopback, and so must the peer of the connection
    /// that opens; otherwise the request fails with
    /// [`Kind::NotLoopback`] before anything is sent. A name that only
    /// sounds local, such as `localhost`, proves nothing by itself.
    pub fn loopback(mut self) -> Self {
        self.loopback = true;
        self
    }

    fn into_http(self) -> hyper::Request<Full<Bytes>> {
        let mut request = hyper::Request::new(Full::new(self.body));
        *request.method_mut() = self.method;
        *request.uri_mut() = self.target;
        *request.headers_mut() = self.headers;
        request.headers_mut().entry(HOST).or_insert(self.authority);
        request
    }
}

/// A response head and the means to read its body. Dropping it ends the
/// exchange and closes the connection.
pub struct Response {
    status: u16,
    headers: HeaderMap,
    reader: Reader,
}

struct Reader {
    mailbox: Arc<Mailbox>,
    cancel: Cancel,
    stop: Cancel,
    _wake: Arc<Wake>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Response {
    pub fn status(&self) -> u16 {
        self.status
    }

    /// The first value of a header, if it is visible ASCII.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// Blocks until the next piece of the body, `None` at its end, a failure
    /// or cancellation. Nothing is returned after cancellation is recorded.
    pub fn chunk(&mut self) -> Result<Option<Bytes>, Error> {
        match self.reader.mailbox.take(&self.reader.cancel)? {
            Some(Item::Data(data)) => Ok(Some(data)),
            Some(Item::Head(..)) => Err(Error::new(
                Kind::Protocol,
                Some(Phase::Body),
                "a second response head",
            )),
            None => Ok(None),
        }
    }
}

/// The I/O thread. Dropping it shuts down with a 500 ms grace period;
/// call [`Runtime::shutdown`] to learn whether anything outlived it.
pub struct Runtime {
    jobs: Option<mpsc::UnboundedSender<Work>>,
    thread: Option<JoinHandle<()>>,
    exited: Arc<(Mutex<bool>, Condvar)>,
    shared: Arc<Shared>,
}

const DROP_GRACE: Duration = Duration::from_millis(500);

impl Runtime {
    pub fn start(config: Config) -> io::Result<Runtime> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()?;
        let (jobs, queue) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared::new(config));
        let exited = Arc::new((Mutex::new(false), Condvar::new()));
        let thread = {
            let (shared, exited) = (shared.clone(), exited.clone());
            thread::Builder::new()
                .name("axio-io".into())
                .spawn(move || serve(runtime, queue, shared, Exited(exited)))?
        };
        Ok(Runtime {
            jobs: Some(jobs),
            thread: Some(thread),
            exited,
            shared,
        })
    }

    /// Sends the request and blocks until the response head, a failure or
    /// cancellation. Any status is returned as a response.
    pub fn fetch(&self, request: Request, cancel: &Cancel) -> Result<Response, Error> {
        let mailbox = Arc::new(Mailbox::default());
        let stop = Cancel::new();
        let wake: Arc<Wake> = {
            let (mailbox, stop) = (mailbox.clone(), stop.clone());
            Arc::new(move || {
                stop.cancel();
                mailbox.wake();
            })
        };
        if !cancel.register(&wake) {
            return Err(Error::new(
                Kind::Cancelled,
                None,
                "before the request started",
            ));
        }
        let reader = Reader {
            mailbox: mailbox.clone(),
            cancel: cancel.clone(),
            stop: stop.clone(),
            _wake: wake,
        };
        let job = Job {
            request,
            stop,
            producer: Producer(mailbox),
        };
        let closed = || Error::new(Kind::Closed, None, "the I/O thread has stopped");
        let jobs = self.jobs.as_ref().ok_or_else(closed)?;
        jobs.send(Work::Exchange(job)).map_err(|_| closed())?;
        match reader.mailbox.take(cancel)? {
            Some(Item::Head(status, headers)) => Ok(Response {
                status,
                headers,
                reader,
            }),
            Some(Item::Data(_)) | None => Err(Error::new(
                Kind::Protocol,
                Some(Phase::Request),
                "no response head",
            )),
        }
    }

    /// Cancels every exchange, then waits up to `grace` for the I/O thread
    /// and any lookup threads to exit. Threads still running are returned
    /// instead of being detached.
    pub fn shutdown(mut self, grace: Duration) -> Result<(), Lingering> {
        self.stop(grace)
    }

    fn stop(&mut self, grace: Duration) -> Result<(), Lingering> {
        let deadline = Instant::now() + grace;
        // Closing the queue ends the I/O loop, which aborts every exchange.
        drop(self.jobs.take());
        let mut lingering = Vec::new();
        if let Some(thread) = self.thread.take() {
            let (exited, changed) = &*self.exited;
            let wait = deadline.saturating_duration_since(Instant::now());
            let exited = changed
                .wait_timeout_while(exited.lock().unwrap(), wait, |exited| !*exited)
                .unwrap();
            if *exited.0 {
                let _ = thread.join();
            } else {
                lingering.push(thread);
            }
        }
        lingering.extend(self.shared.lookups.join(deadline));
        if lingering.is_empty() {
            Ok(())
        } else {
            Err(Lingering(lingering))
        }
    }

    #[cfg(test)]
    fn exchanges(&self) -> usize {
        self.shared
            .exchanges
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    fn lookups(&self) -> usize {
        self.shared.lookups.running()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.stop(DROP_GRACE);
    }
}

/// Signals the end of the I/O thread, including by panic.
struct Exited(Arc<(Mutex<bool>, Condvar)>);

impl Drop for Exited {
    fn drop(&mut self) {
        let (exited, changed) = &*self.0;
        *exited.lock().unwrap() = true;
        changed.notify_all();
    }
}

fn serve(
    runtime: tokio::runtime::Runtime,
    mut queue: mpsc::UnboundedReceiver<Work>,
    shared: Arc<Shared>,
    exited: Exited,
) {
    runtime.block_on(async {
        let mut exchanges = JoinSet::new();
        let mut children = JoinSet::new();
        let closing = Cancel::new();
        loop {
            let work = std::future::poll_fn(|cx| {
                // Reap finished tasks so the sets only hold live ones.
                while let std::task::Poll::Ready(Some(_)) = exchanges.poll_join_next(cx) {}
                while let std::task::Poll::Ready(Some(_)) = children.poll_join_next(cx) {}
                queue.poll_recv(cx)
            })
            .await;
            match work {
                Some(Work::Exchange(job)) => {
                    exchanges.spawn(exchange::run(shared.clone(), job));
                }
                Some(Work::Process(job)) => {
                    children.spawn(process::run(job, closing.clone()));
                }
                None => break,
            }
        }
        exchanges.shutdown().await;
        // Child processes are never abandoned: each task ends its group or
        // job and reaps the child, with its grace period cut short.
        closing.cancel();
        while children.join_next().await.is_some() {}
    });
    // Only Windows child pipes use the blocking pool, and their reads end
    // once the job is terminated, so dropping the runtime is prompt.
    drop(runtime);
    drop(exited);
}

/// Threads that outlived a shutdown's grace period, handed to the caller
/// instead of being detached.
pub struct Lingering(Vec<JoinHandle<()>>);

impl Lingering {
    pub fn threads(&self) -> usize {
        self.0.len()
    }

    /// Wait for the threads without a deadline.
    pub fn join(self) {
        for thread in self.0 {
            let _ = thread.join();
        }
    }
}

impl fmt::Debug for Lingering {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lingering")
            .field("threads", &self.0.len())
            .finish()
    }
}

impl fmt::Display for Lingering {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} I/O threads still running after shutdown",
            self.0.len()
        )
    }
}

impl std::error::Error for Lingering {}

#[cfg(test)]
mod tests;
