//! A dump is scoped to one (address family, table) pair. Borrow fields
//! from the response until this update is rendered, never across polls.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Header<'a> {
    Policy {
        verdict: &'a str,
        packets: u64,
        bytes: u64,
    },
    References(u64),
}

#[derive(Debug)]
pub(super) struct Chain<'a> {
    pub name: &'a str,
    pub header: Header<'a>,
    pub rules: Vec<Row<'a>>,
}

#[derive(Debug)]
pub(super) struct Row<'a> {
    pub line: usize,
    pub packets: u64,
    pub bytes: u64,
    pub target: &'a str,
    pub protocol: &'a str,
    pub input: &'a str,
    pub output: &'a str,
    pub source: &'a str,
    pub destination: &'a str,
    pub options: String,
    pub comment: &'a str,
}

fn header(line: &str) -> Option<Chain<'_>> {
    let (name, raw) = line
        .strip_prefix("Chain ")?
        .strip_suffix(')')?
        .rsplit_once(" (")?;
    let header = if let Some(count) = raw.strip_suffix(" references") {
        Header::References(count.parse().ok()?)
    } else {
        let (verdict, stats) = raw.strip_prefix("policy ")?.split_once(' ')?;
        let (packets, bytes) = stats.strip_suffix(" bytes")?.split_once(" packets, ")?;
        Header::Policy {
            verdict,
            packets: packets.parse().ok()?,
            bytes: bytes.parse().ok()?,
        }
    };
    (!name.is_empty()).then(|| Chain {
        name,
        header,
        rules: Vec::new(),
    })
}

fn address(s: &str) -> bool {
    let s = s.strip_prefix('!').unwrap_or(s);
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b':' | b'/'))
}

fn note(input: &str) -> (String, &str) {
    let rest = input.trim();
    let block = rest
        .strip_prefix("/* ")
        .map(|tail| ("", tail))
        .or_else(|| rest.split_once(" /* "));
    let (options, comment) = if let Some((before, tail)) = block
        && let Some((text, after)) = tail.rsplit_once(" */")
    {
        let comment = if text == "!fw3" {
            ""
        } else {
            text.strip_prefix("!fw3: ").unwrap_or(text).trim()
        };
        (format!("{before}{after}"), comment)
    } else {
        (rest.to_owned(), "")
    };
    (
        if options.is_empty() {
            "-".into()
        } else {
            options
        },
        if comment.is_empty() { "-" } else { comment },
    )
}

fn row(input: &str) -> Option<Row<'_>> {
    // Up to two optional columns: an empty target and IPv6's empty opt.
    // Once the two networks have been located the rest is opaque text.
    let mut words = input.split_ascii_whitespace();
    let line = words.next()?.parse().ok()?;
    let packets = words.next()?.parse().ok()?;
    let bytes = words.next()?.parse().ok()?;
    let fields = [(); 7].map(|_| words.next().unwrap_or_default());
    let (target, protocol, input_dev, output, source, destination, consumed) =
        match fields.as_slice() {
            [target, proto, _, i, o, s, d] if address(s) && address(d) => {
                (*target, *proto, *i, *o, *s, *d, 7)
            }
            [proto, "--", i, o, s, d, ..] if address(s) && address(d) => {
                ("", *proto, *i, *o, *s, *d, 6)
            }
            [target, proto, i, o, s, d, ..] if address(s) && address(d) => {
                (*target, *proto, *i, *o, *s, *d, 6)
            }
            [proto, i, o, s, d, ..] if address(s) && address(d) => ("", *proto, *i, *o, *s, *d, 5),
            _ => return None,
        };
    // Disambiguate identical source and destination addresses by
    // consuming the parsed fields, not by searching for their contents.
    let tail = input
        .split_ascii_whitespace()
        .take(3 + consumed)
        .fold(input, |s, field| &s.trim_ascii_start()[field.len()..]);
    if tail.len() < 2 {
        return None;
    }
    let (options, comment) = note(tail);
    Some(Row {
        line,
        packets,
        bytes,
        target,
        protocol,
        input: input_dev,
        output,
        source,
        destination,
        options,
        comment,
    })
}

pub(super) fn dump(text: &str) -> Vec<Chain<'_>> {
    let mut result = Vec::new();
    for line in text
        .split_inclusive('\n')
        .filter_map(|s| s.strip_suffix('\n'))
    {
        if let Some(chain) = header(line) {
            result.push(chain);
        } else if line.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && let Some(chain) = result.last_mut()
            && let Some(row) = row(line)
        {
            chain.rules.push(row);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_kinds_and_final_partial_record() {
        let data = "Chain INPUT (policy DROP 5 packets, 3000 bytes)\nnum pkts bytes ...\n1 7 8 other tcp -- * * 0.0.0.0/0 0.0.0.0/0 tcp dpt:25 /* !fw3: note */\nChain other (1 references)\nChain unfinished (0 references)";
        let tables = dump(data);
        assert_eq!(tables.len(), 2);
        assert_eq!(
            tables[0].header,
            Header::Policy {
                verdict: "DROP",
                packets: 5,
                bytes: 3000
            }
        );
        assert_eq!(tables[1].header, Header::References(1));
        let r = &tables[0].rules[0];
        assert_eq!(
            (r.line, r.target, r.options.as_str(), r.comment),
            (1, "other", "tcp dpt:25", "note")
        );
    }
    #[test]
    fn missing_target_v6_missing_opt_and_empty_annotation() {
        let r = row("1 0 8       tcp -- * * !192.0.2.0/24 0.0.0.0/0 tcp flags").unwrap();
        assert_eq!(
            (r.target, r.protocol, r.input, r.source),
            ("", "tcp", "*", "!192.0.2.0/24")
        );
        let r = row("2 500 1250 ACCEPT udp      lan0 * ::/0 2001:db8::/32  /* !fw3 */").unwrap();
        assert_eq!(
            (r.target, r.protocol, r.input, r.options.as_str(), r.comment),
            ("ACCEPT", "udp", "lan0", "-", "-")
        );
        assert!(row("1 2 3 truncated").is_none());
    }
}
