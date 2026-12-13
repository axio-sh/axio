//! The TLS backend. Only this module names it, so the Linux backend can be
//! replaced after measurement (decision 13) without changing the exchange.
//! Every platform uses its system TLS through native-tls for now.

use tokio::net::TcpStream;

pub(crate) type Stream = tokio_native_tls::TlsStream<TcpStream>;

pub(crate) struct Connector(tokio_native_tls::TlsConnector);

impl Connector {
    /// `roots`, when given, replace the platform's trust store.
    pub(crate) fn new(roots: Option<&[Vec<u8>]>) -> Result<Self, String> {
        let mut builder = native_tls::TlsConnector::builder();
        builder.min_protocol_version(Some(native_tls::Protocol::Tlsv12));
        if let Some(roots) = roots {
            builder.disable_built_in_roots(true);
            for pem in roots {
                let root =
                    native_tls::Certificate::from_pem(pem).map_err(|error| error.to_string())?;
                builder.add_root_certificate(root);
            }
        }
        let connector = builder.build().map_err(|error| error.to_string())?;
        Ok(Self(connector.into()))
    }

    /// Verifies the certificate chain and that it names `host`.
    pub(crate) async fn connect(&self, host: &str, tcp: TcpStream) -> Result<Stream, String> {
        self.0
            .connect(host, tcp)
            .await
            .map_err(|error| error.to_string())
    }
}

pub(crate) fn check_root(pem: &[u8]) -> Result<(), String> {
    native_tls::Certificate::from_pem(pem)
        .map(drop)
        .map_err(|error| error.to_string())
}
