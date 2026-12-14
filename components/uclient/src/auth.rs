//! Origin challenges use exactly one fresh retry of a bodyless request.
//! MD5 is only the existing RFC 2617 compatibility mode, never TLS trust.
use super::{Error, Method, Response};
use owrt_ubus::{base64, digest::Md5};
use ring::rand::{SecureRandom, SystemRandom};

pub(crate) fn basic(credentials: &[u8]) -> Result<Vec<u8>, Error> {
    if credentials.len() > 512 {
        return Err(Error::Authentication);
    }
    Ok(format!("Basic {}", base64::encode(credentials)).into_bytes())
}

pub(crate) fn challenge(
    response: &Response,
    method: Method,
    target: &[u8],
) -> Result<Option<Vec<u8>>, Error> {
    let Some(credentials) = response.url().credentials.as_deref() else {
        return Ok(None);
    };
    let mut offer_basic = false;
    for offer in response.values("www-authenticate") {
        let end = offer
            .iter()
            .position(u8::is_ascii_whitespace)
            .unwrap_or(offer.len());
        let (scheme, parameters) = offer.split_at(end);
        if scheme.eq_ignore_ascii_case(b"Basic") {
            offer_basic = true;
        } else if scheme.eq_ignore_ascii_case(b"Digest") {
            let digest = Challenge::parse(parameters)?;
            let mut random = [0; 16];
            SystemRandom::new()
                .fill(&mut random)
                .map_err(|_| Error::Authentication)?;
            return digest
                .answer(credentials, method, target, &hex(&random))
                .map(Some);
        }
    }
    if offer_basic {
        basic(credentials).map(Some)
    } else {
        Ok(None)
    }
}

#[derive(Default)]
struct Challenge {
    realm: Option<Vec<u8>>,
    nonce: Option<Vec<u8>>,
    opaque: Option<Vec<u8>>,
    auth: bool,
}

impl Challenge {
    fn parse(mut input: &[u8]) -> Result<Self, Error> {
        let mut offer = Self::default();
        while !input.trim_ascii().is_empty() {
            let end = input
                .iter()
                .position(|&b| b == b'=')
                .ok_or(Error::Authentication)?;
            let key = input[..end].trim_ascii();
            input = input[end + 1..].trim_ascii_start();
            let value = parameter(&mut input)?;
            input = input.trim_ascii_start();
            if !input.is_empty() {
                input = input.strip_prefix(b",").ok_or(Error::Authentication)?;
            }
            if key.eq_ignore_ascii_case(b"realm") {
                offer.realm = Some(value);
            } else if key.eq_ignore_ascii_case(b"nonce") {
                offer.nonce = Some(value);
            } else if key.eq_ignore_ascii_case(b"opaque") {
                offer.opaque = Some(value);
            } else if key.eq_ignore_ascii_case(b"qop") {
                offer.auth = value
                    .split(|&b| b == b',')
                    .any(|qop| qop.trim_ascii().eq_ignore_ascii_case(b"auth"));
            } else if key.eq_ignore_ascii_case(b"algorithm") && !value.eq_ignore_ascii_case(b"MD5")
            {
                return Err(Error::Authentication);
            }
        }
        Ok(offer)
    }

    fn answer(
        self,
        credentials: &[u8],
        method: Method,
        uri: &[u8],
        cnonce: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let realm = self.realm.ok_or(Error::Authentication)?;
        let nonce = self.nonce.ok_or(Error::Authentication)?;
        let split = credentials
            .iter()
            .position(|&b| b == b':')
            .unwrap_or(credentials.len());
        let user = &credentials[..split];
        let password = credentials.get(split + 1..).unwrap_or(&[]);
        if !self.auth || user.len() > 256 || nonce.is_empty() {
            return Err(Error::Authentication);
        }

        // Always a fresh cnonce; no cross-URL nonce state or credential cache.
        let a1 = digest(&[user, &realm, password]);
        let a2 = digest(&[method.name().as_bytes(), uri]);
        let response = digest(&[&a1, &nonce, b"00000001", cnonce, b"auth", &a2]);
        let mut out = b"Digest nc=00000001, qop=auth".to_vec();
        for (name, value) in [
            ("username", user),
            ("realm", &realm),
            ("nonce", &nonce),
            ("uri", uri),
            ("cnonce", cnonce),
            ("response", &response),
        ] {
            add(&mut out, name, value);
        }
        if let Some(opaque) = self.opaque {
            add(&mut out, "opaque", &opaque);
        }
        Ok(out)
    }
}

fn parameter(input: &mut &[u8]) -> Result<Vec<u8>, Error> {
    if let Some(rest) = input.strip_prefix(b"\"") {
        let mut value = Vec::new();
        let mut chars = rest.iter().copied();
        while let Some(c) = chars.next() {
            match c {
                b'"' => {
                    *input = &rest[rest.len() - chars.len()..];
                    return Ok(value);
                }
                b'\\' => value.push(chars.next().ok_or(Error::Authentication)?),
                _ => value.push(c),
            }
        }
        Err(Error::Authentication)
    } else {
        let end = input.iter().position(|&b| b == b',').unwrap_or(input.len());
        let value = input[..end].trim_ascii_end().to_vec();
        *input = &input[end..];
        Ok(value)
    }
}

fn add(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    out.extend_from_slice(b", ");
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b"=\"");
    for &b in value {
        if matches!(b, b'\\' | b'"') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b'"');
}

fn hex(bytes: &[u8; 16]) -> [u8; 32] {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0; 32];
    for (&byte, pair) in bytes.iter().zip(out.as_chunks_mut::<2>().0) {
        pair[0] = DIGITS[(byte >> 4) as usize];
        pair[1] = DIGITS[(byte & 15) as usize];
    }
    out
}

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut state = Md5::new();
    for (i, part) in parts.iter().enumerate() {
        if i != 0 {
            state.update(b":");
        }
        state.update(part);
    }
    hex(&state.finish())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_rfc_2617_example() {
        let offer = Challenge::parse(br#"realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#).unwrap();
        let reply = offer
            .answer(
                b"Mufasa:Circle Of Life",
                Method::Get,
                b"/dir/index.html",
                b"0a4f113b",
            )
            .unwrap();
        let reply = std::str::from_utf8(&reply).unwrap();
        assert!(reply.contains(r#"response="6629fae49393a05397450978507c4ef1""#));
        assert!(reply.contains(r#"opaque="5ccc069c403ebaf9f0171e9517f40e41""#));
    }

    #[test]
    fn quoted_values_and_unsupported_algorithms() {
        let offer =
            Challenge::parse(br#"realm="r\"m",qop=auth,nonce="n\\o",algorithm=MD5"#).unwrap();
        let reply = offer.answer(b"u:p", Method::Get, b"/", b"nonce").unwrap();
        assert!(
            std::str::from_utf8(&reply)
                .unwrap()
                .contains(r#"realm="r\"m", nonce="n\\o""#)
        );
        for input in [
            r#"realm=x,nonce="abc"#,
            "realm=x,nonce=y,qop=auth-int",
            "nonce=y,qop=auth",
            "realm=x,qop=auth",
            "realm=x,nonce=y,qop=auth,algorithm=SHA-256",
        ] {
            assert!(
                Challenge::parse(input.as_bytes())
                    .and_then(|offer| offer.answer(b"u:p", Method::Get, b"/", b"nonce"))
                    .is_err()
            );
        }
    }
}
