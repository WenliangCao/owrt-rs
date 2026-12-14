//! Keep credentials out of the request target, Host and diagnostics.
use super::{Error, HEAD};
use std::net::Ipv6Addr;

/// HTTP transport selection. HTTPS is never implicitly downgraded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scheme {
    /// Unencrypted HTTP.
    Http,
    /// HTTP over authenticated TLS by default.
    Https,
}

impl Scheme {
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Http => "http://",
            Self::Https => "https://",
        }
    }
}

/// One absolute HTTP(S) URL. The query and userinfo are private data.
#[derive(Clone)]
pub struct Url {
    scheme: Scheme,
    host: String,
    port: Option<u16>,
    target: String,
    pub(crate) credentials: Option<Vec<u8>>,
}

impl std::fmt::Debug for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Url")
            .field("scheme", &self.scheme)
            .finish_non_exhaustive()
    }
}

impl Url {
    /// Parse an absolute URL. The request target retains original escaping;
    /// only userinfo is percent-decoded. Fragments are not sent to servers.
    pub fn parse(url: &str) -> Result<Self, Error> {
        if url.len() > HEAD || !valid_octets(url) {
            return Err(Error::Url);
        }
        let scheme = [Scheme::Http, Scheme::Https]
            .into_iter()
            .find(|s| url.starts_with(s.prefix()))
            .ok_or(Error::Url)?;
        let rest = url[scheme.prefix().len()..].split('#').next().unwrap_or("");
        let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let target = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        let (credentials, authority) = match authority.split_once('@') {
            None => (None, authority),
            Some((userinfo, server)) => (Some(decode(userinfo)?), server),
        };
        let (host, port) = if let Some(literal) = authority.strip_prefix('[') {
            let (literal, suffix) = literal.split_once(']').ok_or(Error::Url)?;
            literal.parse::<Ipv6Addr>().map_err(|_| Error::Url)?;
            let port = if suffix.is_empty() {
                None
            } else {
                Some(suffix.strip_prefix(':').ok_or(Error::Url)?)
            };
            (literal, port)
        } else {
            let (host, port) = authority
                .split_once(':')
                .map_or((authority, None), |(h, p)| (h, Some(p)));
            if host.is_empty()
                || host.len() > 254
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
            {
                return Err(Error::Url);
            }
            (host, port)
        };
        let port = port
            .map(|p| {
                if !p.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(Error::Url);
                }
                p.parse::<u16>().ok().filter(|n| *n != 0).ok_or(Error::Url)
            })
            .transpose()?;
        Ok(Self {
            scheme,
            host: host.into(),
            port,
            target,
            credentials,
        })
    }

    /// The transport used to reach this origin.
    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// Server name without brackets, userinfo or port.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Effective port (including default ports).
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(match self.scheme {
            Scheme::Http => 80,
            Scheme::Https => 443,
        })
    }

    /// Origin-form path and query. May contain secrets.
    pub fn target(&self) -> &str {
        &self.target
    }

    pub(crate) fn authority(&self, always_port: bool) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if always_port || self.port.is_some() {
            format!("{host}:{}", self.port())
        } else {
            host
        }
    }

    pub(crate) fn same_origin(&self, other: &Self) -> bool {
        self.scheme == other.scheme
            && self.port() == other.port()
            && self.host.eq_ignore_ascii_case(&other.host)
    }

    /// Resolve a Location according to libuclient's path-appending convention.
    /// Drop userinfo across origins; refuse downgrade and new peer-supplied
    /// credentials. This does not initiate a connection.
    pub fn redirect(&self, location: &str) -> Result<Self, Error> {
        if location.is_empty() || !valid_octets(location) || location.len() > HEAD {
            return Err(Error::Redirect);
        }
        if location.contains("://") && !location.starts_with('/') {
            let mut next = Self::parse(location).map_err(|_| Error::Redirect)?;
            if next.credentials.is_some()
                || self.scheme == Scheme::Https && next.scheme == Scheme::Http
            {
                return Err(Error::Redirect);
            }
            if self.same_origin(&next) {
                next.credentials.clone_from(&self.credentials);
            }
            return Ok(next);
        }
        let location = location.split('#').next().unwrap_or("");
        let mut next = self.clone();
        if location.starts_with('/') {
            next.target = location.into();
        } else {
            if let Some(index) = next.target.find('?') {
                next.target.truncate(index);
            }
            if !next.target.ends_with('/') {
                next.target.push('/');
            }
            next.target.push_str(location);
        }
        if next.target.len() > HEAD {
            return Err(Error::Redirect);
        }
        Ok(next)
    }

    /// Default output basename, including the query up to ';' or '&' as
    /// on OpenWrt. Never return an empty name or a directory reference.
    pub fn filename(&self) -> &str {
        match self
            .target
            .split([';', '&'])
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .rsplit('/')
            .next()
        {
            None | Some("" | "." | "..") => "index.html",
            Some(name) => name,
        }
    }
}

fn valid_octets(input: &str) -> bool {
    !input
        .bytes()
        .any(|b| b.is_ascii_control() || matches!(b, b' ' | b'\\'))
}

fn decode(input: &str) -> Result<Vec<u8>, Error> {
    let mut bytes = input.bytes();
    let mut out = Vec::with_capacity(input.len());
    while let Some(mut byte) = bytes.next() {
        if byte == b'%' {
            let mut digit = || {
                bytes
                    .next()
                    .and_then(|b| char::from(b).to_digit(16))
                    .ok_or(Error::Url)
            };
            byte = (digit()? * 16 + digit()?) as u8;
        }
        if byte.is_ascii_control() {
            return Err(Error::Url);
        }
        out.push(byte);
    }
    Ok(out)
}
