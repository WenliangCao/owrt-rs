//! Strict CGI boundary. Credentials, cookies, tokens and POST contents have
//! no Debug implementation. No environment value can become a raw header.

use std::{
    env,
    io::{self, Read, Write},
};

const MAX_CONTENT: usize = 100 * 1024; // luci.http.HTTP_MAX_CONTENT
pub const ROOT: &str = "/cgi-bin/luci";

/// Fail fast rather than race another native edit. This lock belongs to
/// one CGI executable inode; external UCI/file writers do not participate.
pub fn edit_lock() -> Result<std::fs::File, Status> {
    let guard = std::fs::File::open("/proc/self/exe").map_err(|_| Status::Unavailable)?;
    guard.try_lock().map_err(|_| Status::Unavailable)?;
    Ok(guard)
}

pub(crate) struct Request {
    pub method: String,
    pub path: String,
    pub secure: bool,
    pub accept_language: String,
    pub origin: Option<String>,
    cookie: String,
    pub body: Vec<u8>,
    pub upload: Option<(u8, usize)>,
    form: Vec<(String, String)>,
    query_count: usize,
}

fn decode(input: &str, form: bool) -> Option<String> {
    let mut bytes = input.bytes();
    let mut decoded = Vec::with_capacity(input.len());
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    while let Some(c) = bytes.next() {
        let byte = match c {
            b'+' if form => b' ',
            b'%' => digit(bytes.next()?)? * 16 + digit(bytes.next()?)?,
            _ => c,
        };
        if byte == 0 {
            return None;
        }
        decoded.push(byte);
    }
    String::from_utf8(decoded).ok()
}

fn path(raw: &str) -> Option<String> {
    let mut segments = Vec::new();
    for token in raw.split('/').filter(|s| !s.is_empty()) {
        let part = decode(token, false)?;
        if segments.len() >= 32
            || matches!(part.as_str(), "." | "..")
            || !part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return None;
        }
        segments.push(part);
    }
    Some(segments.join("/"))
}

fn fields(data: &str) -> Option<Vec<(String, String)>> {
    data.split('&')
        .filter(|v| !v.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            Some((decode(k, true)?, decode(v, true)?))
        })
        .collect()
}

impl Request {
    pub fn read() -> Result<Self, Status> {
        Self::read_from(|name| env::var(name).ok(), io::stdin().lock())
    }

    pub(crate) fn read_from(
        metadata: impl Fn(&str) -> Option<String>,
        mut input: impl Read,
    ) -> Result<Self, Status> {
        let var = |name| metadata(name).unwrap_or_default();
        let path = path(&var("PATH_INFO")).ok_or(Status::Bad)?;
        let method = var("REQUEST_METHOD");
        let length = match var("CONTENT_LENGTH").as_str() {
            "" => 0,
            n => n.parse::<usize>().map_err(|_| Status::Bad)?,
        };
        let content = var("CONTENT_TYPE");
        // Only these exact routes accept a streaming body. uhttpd does not
        // forward arbitrary custom headers. The first byte selects one of
        // the upload kinds; the next 32 bytes contain the CSRF token.
        let streaming = matches!(
            path.as_str(),
            crate::flash::PATH
                | crate::software::PATH
                | crate::system::ipset::PATH
                | crate::system::wireless::PATH
        ) && method == "POST"
            && content.eq_ignore_ascii_case("application/octet-stream");
        if streaming && (length <= 33 || !var("QUERY_STRING").is_empty()) {
            return Err(Status::Bad);
        }
        if !streaming && length > MAX_CONTENT {
            return Err(Status::TooLarge);
        }
        let mut body = vec![0; if streaming { 33 } else { length }];
        input.read_exact(&mut body).map_err(|_| Status::Bad)?;
        let mut form = fields(&var("QUERY_STRING")).ok_or(Status::Bad)?;
        let query_count = form.len();
        let upload = if streaming {
            let token = std::str::from_utf8(&body[1..]).map_err(|_| Status::Bad)?;
            form.push(("token".to_owned(), token.to_owned()));
            Some((body[0], length - 33))
        } else {
            None
        };
        if method == "POST"
            && content.split(';').next().is_some_and(|s| {
                s.trim()
                    .eq_ignore_ascii_case("application/x-www-form-urlencoded")
            })
        {
            let text = std::str::from_utf8(&body).map_err(|_| Status::Bad)?;
            form.extend(fields(text).ok_or(Status::Bad)?);
        }
        Ok(Self {
            method,
            path,
            secure: var("HTTPS") == "on",
            accept_language: var("HTTP_ACCEPT_LANGUAGE"),
            origin: metadata("HTTP_ORIGIN").filter(|x| !x.bytes().any(|b| b.is_ascii_control())),
            cookie: var("HTTP_COOKIE"),
            body,
            form,
            query_count,
            upload,
        })
    }

    pub fn value(&self, key: &str) -> Option<&str> {
        let mut values = self.form.iter().filter(|(k, _)| k == key);
        let value = values.next()?.1.as_str();
        values.next().is_none().then_some(value)
    }

    pub fn posted(&self, key: &str) -> Option<&str> {
        if self.method != "POST" || self.form[..self.query_count].iter().any(|(k, _)| k == key) {
            return None;
        }
        self.value(key)
    }

    /// Single-field actions: one body value plus a request token. Do not
    /// accept query parameters, duplicates or alternate target selectors.
    pub fn submission(&self, token: &str, key: &str) -> Result<&str, Status> {
        self.action(token, 1)?;
        self.posted(key).ok_or(Status::Bad)
    }

    /// Strict cardinality; each required field also goes through posted(),
    /// which rejects duplicate keys. Query values cannot select operations.
    pub fn action(&self, token: &str, fields: usize) -> Result<(), Status> {
        if self.posted("token") != Some(token) {
            return Err(Status::Forbidden);
        }
        if self.query_count != 0 || self.form.len() != fields + 1 {
            return Err(Status::Bad);
        }
        Ok(())
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        let mut values = self
            .cookie
            .split(';')
            .filter_map(|s| s.trim().split_once('='))
            .filter(|(k, _)| *k == name);
        let value = values.next()?.1;
        values.next().is_none().then_some(value)
    }

    pub fn credentials(&self) -> Option<(String, String)> {
        let user = env::var("HTTP_AUTH_USER").ok();
        let pass = env::var("HTTP_AUTH_PASS").ok();
        if user.is_some() || pass.is_some() {
            return user.zip(pass);
        }
        // Never put credentials from the URL into a session.login request.
        if self.method != "POST"
            || self.form[..self.query_count]
                .iter()
                .any(|(k, _)| matches!(k.as_str(), "luci_username" | "luci_password"))
        {
            return None;
        }
        Some((
            self.value("luci_username")?.into(),
            self.value("luci_password")?.into(),
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Redirect,
    Ubus(i32),
    Bad,
    Forbidden,
    NotFound,
    Method,
    TooLarge,
    Unsupported,
    Unavailable,
}
impl Status {
    fn line(self) -> &'static str {
        match self {
            Self::Ok => "200 OK",
            Self::Redirect => "302 Found",
            Self::Ubus(code) => crate::apply::status_line(code),
            Self::Bad => "400 Bad Request",
            Self::Forbidden => "403 Forbidden",
            Self::NotFound => "404 Not Found",
            Self::Method => "405 Method Not Allowed",
            Self::TooLarge => "413 Payload Too Large",
            Self::Unsupported => "501 Not Implemented",
            Self::Unavailable => "503 Service Unavailable",
        }
    }
}

pub struct Response {
    pub status: Status,
    pub mime: &'static str,
    headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}
impl Response {
    pub fn empty(status: Status) -> Self {
        Self {
            status,
            mime: "text/html; charset=UTF-8",
            headers: vec![],
            body: vec![],
        }
    }
    pub fn body(mut self, content: impl Into<Vec<u8>>) -> Self {
        self.body = content.into();
        self
    }
    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
    pub fn redirect(path: &str) -> Self {
        Self::empty(Status::Redirect).header("location", format!("{ROOT}/{path}"))
    }
    pub fn json(data: Vec<u8>) -> Self {
        let mut response = Self::empty(Status::Ok).body(data);
        response.mime = "application/json; charset=UTF-8";
        response
    }
    pub fn send(&self, mut out: impl Write) -> io::Result<()> {
        if self
            .headers
            .iter()
            .any(|(_, v)| v.bytes().any(|b| b.is_ascii_control()))
        {
            return Self::empty(Status::Bad).send(out);
        }
        write!(out, "Status: {}\r\n", self.status.line())?;
        for (name, value) in &self.headers {
            write!(out, "{name}: {value}\r\n")?;
        }
        write!(
            out,
            "content-type: {}\r\ncache-control: no-cache\r\nexpires: 0\r\nx-frame-options: SAMEORIGIN\r\nx-xss-protection: 1; mode=block\r\nx-content-type-options: nosniff\r\n\r\n",
            self.mime
        )?;
        out.write_all(&self.body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_and_form_have_different_alphabets() {
        assert_eq!(
            path("//admin/status/%6fverview/").as_deref(),
            Some("admin/status/overview")
        );
        for bad in ["/%2e%2e", "/a%2fb", "/a%0db", "/%00", "/%xy", "/a+b"] {
            assert!(path(bad).is_none());
        }
        assert_eq!(decode("a%2Bb+c%3D", true).as_deref(), Some("a+b c="));
        assert_eq!(decode("%E4%B8%AD", true).as_deref(), Some("中"));
        assert!(decode("%ff", true).is_none());
    }
    #[test]
    fn no_partial_header_on_response_rejection() {
        let mut out = Vec::new();
        Response::redirect("a\r\nset-cookie: other")
            .send(&mut out)
            .unwrap();
        assert!(out.starts_with(b"Status: 400 "));
        assert!(!String::from_utf8(out).unwrap().contains("other"));
    }
}
