//! One HTTP/1.1 exchange on the I/O thread. Every phase races the request's
//! stop signal and the phase deadline, and every resource the exchange opens
//! is owned by its future, so dropping the future closes the connection.

use std::future::{Future, poll_fn};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, ready};

use http_body_util::Full;
use hyper::body::{Body as _, Bytes};
use hyper::rt::ReadBufCursor;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::{Instant, Sleep, sleep_until};

use crate::lookup::Lookups;
use crate::mailbox::{Item, Producer};
use crate::{Cancel, Config, Error, Kind, Phase, Request, tls};

pub(crate) struct Shared {
    pub(crate) config: Config,
    pub(crate) lookups: Arc<Lookups>,
    pub(crate) exchanges: AtomicUsize,
    tls: OnceLock<Result<tls::Connector, String>>,
}

impl Shared {
    pub(crate) fn new(config: Config) -> Self {
        Self {
            config,
            lookups: Arc::default(),
            exchanges: AtomicUsize::new(0),
            tls: OnceLock::new(),
        }
    }

    /// Built on first use, so plain requests never load a trust store. The
    /// build is synchronous and cannot be cancelled, but takes no network.
    fn connector(&self) -> Result<&tls::Connector, Error> {
        self.tls
            .get_or_init(|| tls::Connector::new(self.config.roots.as_deref()))
            .as_ref()
            .map_err(|error| Error::new(Kind::Tls, Some(Phase::Handshake), error))
    }
}

pub(crate) struct Job {
    pub(crate) request: Request,
    pub(crate) stop: Cancel,
    pub(crate) producer: Producer,
}

struct Counted<'a>(&'a AtomicUsize);

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) async fn run(shared: Arc<Shared>, job: Job) {
    shared.exchanges.fetch_add(1, Ordering::SeqCst);
    let _counted = Counted(&shared.exchanges);
    let Job {
        request,
        stop,
        producer,
    } = job;
    let end = exchange(&shared, request, &stop, &producer).await;
    producer.finish(end);
}

async fn exchange(
    shared: &Shared,
    request: Request,
    stop: &Cancel,
    producer: &Producer,
) -> Result<(), Error> {
    let deadlines = shared.config.deadlines;
    let enter = |phase| {
        producer.enter(phase);
        if let Some(observe) = &shared.config.observe {
            observe(phase);
        }
    };
    let connected_by = Instant::now() + deadlines.connect;

    enter(Phase::Lookup);
    let lookup = lookup(shared, &request.host, request.port);
    let addresses = race(stop, Phase::Lookup, Some(connected_by), lookup).await?;

    enter(Phase::Connect);
    if request.loopback && !addresses.iter().all(|address| address.ip().is_loopback()) {
        return Err(not_loopback());
    }
    let tcp = race(
        stop,
        Phase::Connect,
        Some(connected_by),
        connect(&addresses),
    )
    .await?;
    // Checked again on the open connection, which is what the bytes reach.
    if request.loopback && !tcp.peer_addr().is_ok_and(|peer| peer.ip().is_loopback()) {
        return Err(not_loopback());
    }

    let stream = if request.https {
        enter(Phase::Handshake);
        let connector = shared.connector()?;
        let handshake = async {
            connector
                .connect(&request.host, tcp)
                .await
                .map_err(|error| Error::new(Kind::Tls, Some(Phase::Handshake), error))
        };
        Stream::Tls(Box::new(
            race(stop, Phase::Handshake, Some(connected_by), handshake).await?,
        ))
    } else {
        Stream::Plain(tcp)
    };

    enter(Phase::Request);
    let headed_by = Instant::now() + deadlines.response;
    let fail = |phase| move |error| hyper_error(error, phase);
    let handshake = async {
        hyper::client::conn::http1::handshake::<_, Full<Bytes>>(Io::new(stream))
            .await
            .map_err(fail(Phase::Request))
    };
    let (mut sender, connection) = race(stop, Phase::Request, Some(headed_by), handshake).await?;
    // The exchange drives its own connection, so nothing outlives it.
    let mut connection = pin!(connection);
    let mut closed = false;
    let mut drive = |cx: &mut Context<'_>| {
        if !closed && connection.as_mut().poll(cx).is_ready() {
            // An error also reaches the response or body, which reports it.
            closed = true;
        }
    };
    let mut response = pin!(sender.send_request(request.into_http()));
    let head = poll_fn(|cx| {
        drive(cx);
        response.as_mut().poll(cx).map_err(fail(Phase::Request))
    });
    let response = race(stop, Phase::Request, Some(headed_by), head).await?;

    let (head, body) = response.into_parts();
    let mut body = pin!(body);
    let delivered = async {
        producer
            .put(Item::Head(head.status.as_u16(), head.headers))
            .await;
        Ok(())
    };
    race(stop, Phase::Request, None, delivered).await?;

    enter(Phase::Body);
    loop {
        let frame = poll_fn(|cx| {
            drive(cx);
            body.as_mut().poll_frame(cx).map(Ok)
        });
        let silent_by = Instant::now() + deadlines.idle;
        let Some(frame) = race(stop, Phase::Body, Some(silent_by), frame).await? else {
            return Ok(());
        };
        let frame = frame.map_err(fail(Phase::Body))?;
        if let Ok(data) = frame.into_data()
            && !data.is_empty()
        {
            // No deadline: waiting here means the reader is slow, not the peer.
            let delivered = async {
                producer.put(Item::Data(data)).await;
                Ok(())
            };
            race(stop, Phase::Body, None, delivered).await?;
        }
    }
}

/// Stop wins over a result that is ready at the same time.
async fn race<T>(
    stop: &Cancel,
    phase: Phase,
    deadline: Option<Instant>,
    work: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let mut stopped = pin!(stop.cancelled());
    let mut work = pin!(work);
    let mut expired: Option<Pin<Box<Sleep>>> = deadline.map(|at| Box::pin(sleep_until(at)));
    poll_fn(|cx| {
        if stopped.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(Error::new(Kind::Cancelled, Some(phase), "by request")));
        }
        if let Poll::Ready(result) = work.as_mut().poll(cx) {
            return Poll::Ready(result);
        }
        if let Some(expired) = &mut expired
            && expired.as_mut().poll(cx).is_ready()
        {
            return Poll::Ready(Err(Error::new(
                Kind::Timeout,
                Some(phase),
                "deadline passed",
            )));
        }
        Poll::Pending
    })
    .await
}

async fn lookup(shared: &Shared, host: &str, port: u16) -> Result<Vec<SocketAddr>, Error> {
    let fail =
        |detail: &dyn std::fmt::Display| Error::new(Kind::Network, Some(Phase::Lookup), detail);
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let answer = shared
        .lookups
        .start(&shared.config.resolve, host, port)
        .map_err(|error| fail(&error))?;
    let addresses = answer
        .await
        .map_err(|_| fail(&"the resolver stopped"))?
        .map_err(|error| fail(&error))?;
    if addresses.is_empty() {
        return Err(fail(&"the name has no addresses"));
    }
    Ok(addresses)
}

async fn connect(addresses: &[SocketAddr]) -> Result<TcpStream, Error> {
    let mut last = None;
    for &address in addresses {
        match TcpStream::connect(address).await {
            Ok(tcp) => {
                // Requests are written whole; waiting to coalesce only adds delay.
                let _ = tcp.set_nodelay(true);
                return Ok(tcp);
            }
            Err(error) => last = Some(error),
        }
    }
    let detail = last.map_or_else(|| "no address".to_owned(), |error| error.to_string());
    Err(Error::new(Kind::Network, Some(Phase::Connect), detail))
}

/// An IPv4-mapped IPv6 address does not count as loopback, so the check
/// never depends on how the platform maps addresses.
fn not_loopback() -> Error {
    Error::new(
        Kind::NotLoopback,
        Some(Phase::Connect),
        "the address is not a loopback address",
    )
}

fn hyper_error(error: hyper::Error, phase: Phase) -> Error {
    let kind = if error.is_parse() {
        Kind::Protocol
    } else {
        Kind::Network
    };
    Error::new(kind, Some(phase), error)
}

enum Stream {
    Plain(TcpStream),
    // Boxed because the Windows TLS stream is several times larger than TCP.
    Tls(Box<tls::Stream>),
}

/// Adapts the stream to Hyper's I/O traits. Reads go through a buffer owned
/// by the connection, which avoids unsafe access to Hyper's uninitialised
/// read buffer at the cost of one copy.
struct Io {
    stream: Stream,
    scratch: Box<[u8]>,
}

impl Io {
    fn new(stream: Stream) -> Self {
        Self {
            stream,
            // One TLS record, the most a TLS read returns at once.
            scratch: vec![0; 16 * 1024].into_boxed_slice(),
        }
    }
}

trait AsyncStream: AsyncRead + AsyncWrite + Unpin {}

impl<T: AsyncRead + AsyncWrite + Unpin> AsyncStream for T {}

impl Stream {
    fn pinned(&mut self) -> Pin<&mut dyn AsyncStream> {
        match self {
            Stream::Plain(tcp) => Pin::new(tcp),
            Stream::Tls(tls) => Pin::new(&mut **tls),
        }
    }
}

impl hyper::rt::Read for Io {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        let Io { stream, scratch } = self.get_mut();
        let len = buf.remaining().min(scratch.len());
        let mut read = ReadBuf::new(&mut scratch[..len]);
        ready!(stream.pinned().poll_read(cx, &mut read))?;
        buf.put_slice(read.filled());
        Poll::Ready(Ok(()))
    }
}

impl hyper::rt::Write for Io {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.get_mut().stream.pinned().poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().stream.pinned().poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().stream.pinned().poll_shutdown(cx)
    }
}
