//! Streams one response body to standard output. The size ledger measures
//! this program as the linked cost of the transport.
//!
//! Usage: `stream URL [ROOT_CERTIFICATE]`. A root certificate in PEM
//! replaces the platform's trust store.

use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;

use axio_runtime::{Cancel, Config, Request, Runtime};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(url) = args.next() else {
        eprintln!("usage: stream URL [ROOT_CERTIFICATE]");
        return ExitCode::from(2);
    };
    match run(&url, args.next()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("stream: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(url: &str, root: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut config = Config::default();
    if let Some(path) = root {
        config = config.only_trust(&std::fs::read(path)?)?;
    }
    let runtime = Runtime::start(config)?;
    let mut response = runtime.fetch(Request::new("GET", url)?, &Cancel::new())?;
    let mut out = std::io::stdout().lock();
    while let Some(chunk) = response.chunk()? {
        out.write_all(&chunk)?;
    }
    out.flush()?;
    drop(response);
    runtime.shutdown(Duration::from_millis(500))?;
    Ok(())
}
