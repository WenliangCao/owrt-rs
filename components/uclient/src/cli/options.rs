//! getopt_long-compatible scanning, including options after URL arguments.
//! Keep binary form data and Unix file names as bytes.

use super::{Client, Error, Family, Method, Request, Url, request::valid_header};
use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

/*
 * uclient - ustream based protocol client library
 *
 * Copyright (C) 2014 Felix Fietkau <nbd@openwrt.org>
 *
 * Permission to use, copy, modify, and/or distribute this software for any
 * purpose with or without fee is hereby granted, provided that the above
 * copyright notice and this permission notice appear in all copies.
 *
 * THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
 * WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
 * MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
 * ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
 * WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
 * ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
 * OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
 */
// Option help text from uclient-fetch.c (daad21fa), under the notice above.
const USAGE: &str = r#"Options:
	-4				Use IPv4 only
	-6				Use IPv6 only
	-O <file>			Redirect output to file (use "-" for stdout)
	-P <dir>			Set directory for output files
	--quiet | -q			Turn off status messages
	--continue | -c			Continue a partially-downloaded file
	--header='Header: value'	Add HTTP header. Multiple allowed
	--user=<user>			HTTP authentication username
	--password=<password>		HTTP authentication password
	--user-agent | -U <str>		Set HTTP user agent
	--post-data=STRING		use the POST method; send STRING as the data
	--post-file=FILE		use the POST method; send FILE as the data
	--method=METHOD		use the HTTP method e.g. PUT
	--body-data=STRING		with --method send the STRING in body
	--body-file=FILE		with --method send the FILE content in body
	--spider | -s			Spider mode - only check file existence
	--timeout=N | -T N		Set connect/request timeout to N seconds
	--proxy=on | -Y on		Enable interpretation of proxy env vars (default)
	--proxy=off | -Y off |
	--no-proxy           		Disable interpretation of proxy env vars

HTTPS options:
	--ca-certificate=<cert>		Load CA certificates from file <cert>
	--no-check-certificate		don't validate the server's certificate
	--ciphers=<cipherlist>		Set the cipher list string

"#;

const LONG: &[(&str, bool)] = &[
    ("no-check-certificate", false),
    ("ca-certificate", true),
    ("ciphers", true),
    ("user", true),
    ("password", true),
    ("user-agent", true),
    ("post-data", true),
    ("post-file", true),
    ("method", true),
    ("body-data", true),
    ("body-file", true),
    ("spider", false),
    ("timeout", true),
    ("continue", false),
    ("proxy", true),
    ("no-proxy", false),
    ("quiet", false),
    ("verbose", false),
    ("header", true),
];

type Raw<'a> = &'a [u8];

pub(super) enum Upload<'a> {
    Bytes(Raw<'a>),
    File(&'a OsStr),
}

#[derive(Default)]
pub(super) struct Options<'a> {
    pub client: Client,
    pub urls: Vec<Raw<'a>>,
    pub output: Option<&'a OsStr>,
    pub directory: PathBuf,
    pub quiet: bool,
    pub verbose: bool,
    pub resume: bool,
    pub spider: bool,
    pub upload: Option<Upload<'a>>,
    pub post: bool,
    method: Option<Raw<'a>>,
    no_proxy: bool,
    user: Option<Raw<'a>>,
    password: Option<Raw<'a>>,
    user_agent: Option<Raw<'a>>,
    agent_header: Option<Raw<'a>>,
    content_type: Option<Raw<'a>>,
    headers: Vec<(&'a str, Raw<'a>)>,
}

impl<'a> Options<'a> {
    pub fn method(&self) -> Result<Method, Error> {
        match self.method {
            Some(m) => std::str::from_utf8(m)
                .ok()
                .and_then(Method::parse)
                .ok_or(Error::Request),
            None if self.post => Ok(Method::Post),
            None if self.spider => Ok(Method::Head),
            None => Ok(Method::Get),
        }
    }

    pub fn request<'b>(&self, url: Url, range: Option<u64>) -> Result<Request<'b>, Error> {
        let mut req = Request::new(self.method()?, url);
        if let Some(user) = self.user {
            req.credentials(user, self.password.unwrap_or(b""))?;
        }
        for &(name, value) in &self.headers {
            if range.is_some() && name.eq_ignore_ascii_case("range") {
                return Err(Error::Request);
            }
            req.header(name, value)?;
        }
        let agent = self
            .agent_header
            .or(self.user_agent)
            .unwrap_or(b"uclient-fetch");
        req.header("User-Agent", agent)?;
        if let Some(start) = range {
            req.header("Range", format!("bytes={start}-").as_bytes())?;
        }
        if self.upload.is_some() {
            req.header(
                "Content-Type",
                self.content_type
                    .unwrap_or(b"application/x-www-form-urlencoded"),
            )?;
        } else if self.content_type.is_some() {
            return Err(Error::Request);
        }
        Ok(req)
    }

    fn apply(&mut self, option: &str, value: Raw<'a>) -> Result<(), Failure> {
        let os = OsStr::from_bytes(value);
        match option {
            "4" => self.client.family = Family::V4,
            "6" => self.client.family = Family::V6,
            "O" => self.output = Some(os),
            "P" => {
                self.directory.push(os);
                if os.is_empty() || !self.directory.is_dir() {
                    return Err(Failure::Message("Change output directory"));
                }
            }
            "q" | "quiet" => self.quiet = true,
            "v" | "verbose" => self.verbose = true,
            "s" | "spider" => self.spider = true,
            "c" | "continue" => self.resume = true,
            "Y" | "proxy" => self.no_proxy |= value != b"on",
            "no-proxy" => self.no_proxy = true,
            "T" | "timeout" => {
                let seconds = super::response::decimal(value)
                    .filter(|n| *n <= i32::MAX as u64 / 1000)
                    .ok_or(Failure::Usage)?;
                self.client.timeout = Duration::from_secs(if seconds == 0 { 30 } else { seconds });
            }
            "U" | "user-agent" => self.user_agent = Some(value),
            "user" if !value.is_empty() => self.user = Some(value),
            "password" if !value.is_empty() => self.password = Some(value),
            "user" | "password" => (),
            "method" => self.method = Some(value),
            "post-data" | "post-file" | "body-data" | "body-file" => {
                if self.upload.is_some() {
                    return Err(Failure::Usage);
                }
                self.post = option.starts_with("post-");
                self.upload = Some(if option.ends_with("-file") {
                    Upload::File(os)
                } else {
                    Upload::Bytes(value)
                });
            }
            "header" => {
                let colon = value
                    .iter()
                    .position(|&b| b == b':')
                    .ok_or(Failure::Usage)?;
                let name = &value[..colon];
                let raw = &value[colon + 1..];
                let data = raw.trim_ascii_start();
                if data.is_empty() || !valid_header(name, raw) {
                    return Err(Failure::Usage);
                }
                if name.eq_ignore_ascii_case(b"content-type") {
                    self.content_type = Some(data);
                } else if name.eq_ignore_ascii_case(b"user-agent") {
                    self.agent_header = Some(data);
                } else {
                    self.headers
                        .push((std::str::from_utf8(name).map_err(|_| Failure::Usage)?, data));
                }
            }
            "no-check-certificate" => self.client.tls.no_check_certificate(),
            "ca-certificate" => self
                .client
                .tls
                .add_ca_file(self.directory.join(os))
                .map_err(|_| Failure::Usage)?,
            "ciphers" => self
                .client
                .tls
                .ciphers(std::str::from_utf8(value).map_err(|_| Failure::Usage)?)
                .map_err(|_| Failure::Message("No recognized ciphers in cipher list"))?,
            _ => return Err(Failure::Usage),
        }
        Ok(())
    }

    fn scan(&mut self, args: &'a [Vec<u8>]) -> Result<(), Failure> {
        let mut args = args.iter().map(Vec::as_slice);
        while let Some(arg) = args.next() {
            if arg == b"--" {
                self.urls.extend(args);
                break;
            }
            if let Some(option) = arg.strip_prefix(b"--") {
                let split = option
                    .iter()
                    .position(|&b| b == b'=')
                    .unwrap_or(option.len());
                let name = std::str::from_utf8(&option[..split]).map_err(|_| Failure::Usage)?;
                let inline = option.get(split + 1..);
                let mut choices = LONG
                    .iter()
                    .copied()
                    .filter(|(candidate, _)| candidate.starts_with(name));
                let Some((full, required)) = choices.next() else {
                    return Err(bad("unrecognized option", name));
                };
                if name != full && choices.next().is_some() {
                    return Err(bad("option is ambiguous", name));
                }
                let value = match (required, inline) {
                    (false, Some(_)) => return Err(bad("option does not take an argument", name)),
                    (false, None) => &[][..],
                    (true, Some(value)) => value,
                    (true, None) => args
                        .next()
                        .ok_or_else(|| bad("option requires an argument", name))?,
                };
                self.apply(full, value)?;
            } else if arg.starts_with(b"-") && arg.len() > 1 {
                for (i, &short) in arg[1..].iter().enumerate() {
                    let name =
                        std::str::from_utf8(&arg[i + 1..i + 2]).map_err(|_| Failure::Usage)?;
                    if b"OPTUY".contains(&short) {
                        let value = if i + 2 == arg.len() {
                            args.next()
                                .ok_or_else(|| bad("option requires an argument", name))?
                        } else {
                            &arg[i + 2..]
                        };
                        self.apply(name, value)?;
                        break;
                    }
                    if !b"46cqsv".contains(&short) {
                        return Err(bad("unrecognized option", name));
                    }
                    self.apply(name, &[])?;
                }
            } else {
                self.urls.push(arg);
            }
        }
        if self.urls.is_empty()
            || self.method.is_some() && (self.post || self.spider)
            || self.method.is_none() && !self.post && self.upload.is_some()
        {
            return Err(Failure::Usage);
        }
        if !self.no_proxy {
            self.client.http_proxy = proxy("http_proxy")?;
            self.client.https_proxy = proxy("https_proxy")?;
        }
        Ok(())
    }
}

fn proxy(name: &str) -> Result<Option<Url>, Failure> {
    std::env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(|value| {
            value
                .to_str()
                .and_then(|v| Url::parse(v).ok())
                .ok_or(Failure::Message("Invalid proxy URL"))
        })
        .transpose()
}

enum Failure {
    Usage,
    Option(&'static str, String),
    Message(&'static str),
}

fn bad(reason: &'static str, name: &str) -> Failure {
    if name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        Failure::Option(reason, name.into())
    } else {
        Failure::Usage
    }
}

pub(super) fn parse(args: &[Vec<u8>]) -> Option<Options<'_>> {
    let (program, args) = args.split_first()?;
    let mut options = Options::default();
    match options.scan(args) {
        Ok(()) => Some(options),
        Err(Failure::Message(msg)) => {
            if !options.quiet {
                let _ = writeln!(std::io::stderr(), "{msg}");
            }
            None
        }
        Err(error) => {
            let program = String::from_utf8_lossy(program);
            if let Failure::Option(reason, name) = error {
                let _ = writeln!(std::io::stderr(), "{program}: {reason}: {name}");
            }
            let _ = write!(
                std::io::stderr(),
                "Usage: {program} [options] <URL>\n{USAGE}"
            );
            None
        }
    }
}
