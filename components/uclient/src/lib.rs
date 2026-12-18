//! Streaming HTTP/1.1 client. No ambient proxies, event loop or process state
//! are installed by the library. One response owns one connection.
//!
//!     use owrt_uclient::{Client, Method, Request, Url};
//!     # fn fetch() -> Result<(), owrt_uclient::Error> {
//!     let mut client = Client::default();
//!     let request = Request::new(Method::Get, Url::parse("https://localhost/")?);
//!     let mut response = client.execute(request)?;
//!     if response.status() == 200 {
//!         std::io::copy(&mut response, &mut std::io::sink())?;
//!     }
//!     # Ok(()) }
//!
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod auth;
pub mod cli;
mod connect;
mod request;
mod response;
mod tls;
mod url;

pub use connect::{Cancel, Family};
pub use request::{Client, Event, Method, Request};
pub use response::Response;
pub use tls::Tls;
pub use url::{Scheme, Url};

use std::io;

/// Download window. Matches the largest plaintext fragment in TLS 1.2/1.3.
const WINDOW: usize = 16 * 1024;
/// Upper bound, in bytes, for one response head or outgoing field list.
const HEAD: usize = 64 * 1024;

/// Why a server identity was refused. Never carries peer-controlled names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distrust {
    /// Past its validity, according to the local clock.
    Expired,
    /// Before its validity; usually a router clock that has not synced yet.
    NotYetValid,
    /// Listed as revoked by its issuer.
    Revoked,
    /// Self-signed, or no chain to a trusted root.
    Issuer,
    /// Issued for a different name.
    Hostname,
    /// Unusable trust store, missing or malformed certificate.
    Other,
}

impl Distrust {
    /// Wording of libustream-mbedtls, which has none for the remaining cases.
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Expired => Some("certificate has expired"),
            Self::NotYetValid => Some("certificate is not valid yet, check the system time"),
            Self::Revoked => Some("certificate has been revoked"),
            Self::Issuer => Some("certificate is self-signed or not signed by a trusted CA"),
            Self::Hostname | Self::Other => None,
        }
    }
}

/// Failures before a final response. A peer HTTP error is still a response.
/// Neither formatting path prints peer-controlled bytes or credentials.
#[derive(Debug)]
pub enum Error {
    /// Invalid URL or URL credentials.
    Url,
    /// Invalid, conflicting or oversized request fields, body or timeout.
    Request,
    /// No supported cipher or unusable TLS configuration.
    Ciphers,
    /// Absent trust anchor, invalid certificate, hostname or chain.
    Certificate(Distrust),
    /// Downgrade, untrusted redirect userinfo or invalid redirect location.
    Redirect,
    /// A CONNECT tunnel was not established.
    Proxy,
    /// Invalid challenge or unavailable secure randomness.
    Authentication,
    /// Wire, upload, DNS, timeout or cancellation failure.
    Io(io::ErrorKind),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Url => "invalid URL",
            Self::Request => "invalid request",
            Self::Ciphers => "No recognized ciphers in cipher list",
            Self::Certificate(Distrust::Hostname) => {
                "Server hostname does not match SSL certificate"
            }
            Self::Certificate(_) => "Invalid SSL certificate",
            Self::Redirect => "invalid or unsafe redirect",
            Self::Proxy => "proxy tunnel refused",
            Self::Authentication => "authentication failed",
            Self::Io(io::ErrorKind::TimedOut) => "Connection timed out",
            Self::Io(io::ErrorKind::ConnectionAborted) => "transfer aborted",
            Self::Io(_) => "Connection failed",
        })
    }
}

impl std::error::Error for Error {}

// Field values are opaque, not necessarily UTF-8. Never accept CTLs
// (including a bare CR) as data, except HTTP horizontal whitespace.
fn field_value(value: &[u8]) -> bool {
    value.iter().all(|&b| b == b'\t' || !b.is_ascii_control())
}
