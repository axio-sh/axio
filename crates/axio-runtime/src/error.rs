use std::fmt;

/// Where an exchange was when it ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    /// Resolving the host name.
    Lookup,
    /// Opening the TCP connection.
    Connect,
    /// The TLS handshake, including certificate verification.
    Handshake,
    /// Sending the request and waiting for the response head.
    Request,
    /// Reading the response body.
    Body,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// The request could not be built from its URL, method or headers.
    Input,
    /// The caller cancelled the request.
    Cancelled,
    /// A deadline passed without the progress it guards.
    Timeout,
    /// Name lookup, connection or stream failure, including an early end.
    Network,
    /// TLS setup, handshake or certificate verification failed.
    Tls,
    /// The peer sent malformed HTTP.
    Protocol,
    /// The I/O thread stopped before the exchange finished.
    Closed,
    /// A request limited to loopback would have connected to another
    /// address, so nothing was sent.
    NotLoopback,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Error {
    kind: Kind,
    phase: Option<Phase>,
    detail: String,
}

impl Error {
    pub(crate) fn new(kind: Kind, phase: Option<Phase>, detail: impl fmt::Display) -> Self {
        Self {
            kind,
            phase,
            detail: detail.to_string(),
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// None when the request never reached the I/O thread.
    pub fn phase(&self) -> Option<Phase> {
        self.phase
    }

    /// Failures of the connection or a missed deadline. Certificate errors
    /// are not included, because repeating the request cannot fix them.
    pub fn is_network(&self) -> bool {
        matches!(self.kind, Kind::Network | Kind::Timeout)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            Kind::Input => "invalid request",
            Kind::Cancelled => "cancelled",
            Kind::Timeout => "timed out",
            Kind::Network => "network failure",
            Kind::Tls => "TLS failure",
            Kind::Protocol => "malformed HTTP",
            Kind::Closed => "I/O thread stopped",
            Kind::NotLoopback => "refused beyond loopback",
        };
        let phase = match self.phase {
            None => "",
            Some(Phase::Lookup) => " during name lookup",
            Some(Phase::Connect) => " while connecting",
            Some(Phase::Handshake) => " during the TLS handshake",
            Some(Phase::Request) => " waiting for the response",
            Some(Phase::Body) => " reading the response body",
        };
        write!(f, "{kind}{phase}: {}", self.detail)
    }
}

impl std::error::Error for Error {}
