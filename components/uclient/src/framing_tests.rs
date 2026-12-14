//! Parser properties at the exact byte-stream boundary. Nothing here opens
//! a network connection. Positive values and bad prefixes are independent
//! of the state machine under test.
use super::*;
use std::io::{BufReader, Cursor};

fn decode(mut input: impl BufRead, method: Method) -> io::Result<Vec<u8>> {
    let head = Head::read(&mut input)?;
    let mut body = Body::new(input, head.framing(method));
    let mut decoded = Vec::new();
    let mut dest = [0; 3];
    loop {
        assert_eq!(body.read(&mut []).unwrap(), 0);
        match body.read(&mut dest) {
            Ok(0) => {
                assert_eq!(body.read(&mut dest).unwrap(), 0);
                return Ok(decoded);
            }
            Ok(n) => decoded.extend_from_slice(&dest[..n]),
            Err(e) => {
                assert!(body.read(&mut dest).is_err());
                return Err(e);
            }
        }
    }
}

const HEAD_FIXED: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n";
const HEAD_CHUNKED: &[u8] = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n";

#[test]
fn every_split_and_proper_prefix() {
    let fixed = [HEAD_FIXED, b"h\0llo"].concat();
    let chunks = [
        HEAD_CHUNKED,
        b"1;x=2\r\nh\r\n4\r\n\0llo\r\n0\r\nTag: yes\r\n\r\n",
    ]
    .concat();
    for wire in [fixed, chunks] {
        for cut in 0..wire.len() {
            let (left, right) = wire.split_at(cut);
            assert_eq!(decode(left.chain(right), Method::Get).unwrap(), b"h\0llo");
            assert!(
                decode(left, Method::Get).is_err(),
                "accepted prefix at {cut}"
            );
        }
    }
}

#[test]
fn exhaustive_binary_bodies_and_chunk_partitions() {
    // All byte patterns over {NUL, LF} and every positive chunk partition
    // of 1..=7 bytes, with byte-at-a-time wire delivery.
    let mut cases = 0;
    for len in 1..=7 {
        for bits in 0..1 << len {
            let body: Vec<u8> = (0..len)
                .map(|i| if bits & (1 << i) == 0 { 0 } else { 10 })
                .collect();
            for cuts in 0..1 << (len - 1) {
                let mut wire = HEAD_CHUNKED.to_vec();
                let mut begin = 0;
                for i in 1..=len {
                    if i == len || cuts & (1 << (i - 1)) != 0 {
                        wire.extend_from_slice(&[b'0' + (i - begin) as u8, 13, 10]);
                        wire.extend_from_slice(&body[begin..i]);
                        wire.extend_from_slice(b"\r\n");
                        begin = i;
                    }
                }
                wire.extend_from_slice(b"0\r\n\r\n");
                let input = BufReader::with_capacity(1, Cursor::new(wire));
                assert_eq!(decode(input, Method::Get).unwrap(), body);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 10922);
}

#[test]
fn rejects_ambiguous_or_unbounded_heads() {
    for headers in [
        "Content-Length: 1\r\nContent-Length: 2",
        "Content-Length: +1",
        "Content-Length: -1",
        "Content-Length: 18446744073709551616",
        "Transfer-Encoding: unknown",
        "Transfer-Encoding: chunked\r\nContent-Length: 5",
        "Content-Length: 0\r\nTransfer-Encoding: chunked",
        "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
        "Obsolete: hi\r\n more",
        "Malformed",
        ": value",
        "Nul: abc\0",
        "Bad Key: x",
        "X: embedded\rCR",
    ] {
        let wire = format!("HTTP/1.1 200 OK\r\n{headers}\r\n\r\n");
        assert!(Head::read(&mut wire.as_bytes()).is_err(), "{headers}");
    }
    for line in [
        "HTTP/2 200 OK",
        "HTTP/1.1 +20",
        "HTTP/1.1 200foo",
        "HTTP/1.1 101 switching",
        "HTTP/1.1 600",
    ] {
        assert!(Head::read(&mut format!("{line}\r\n\r\n").as_bytes()).is_err());
    }
    for header in [
        "x: a\r\n".repeat(FIELD_LIMIT + 1),
        format!("x: {}\r\n", "z".repeat(LINE)),
        format!("x: {}\r\n", "z".repeat(LINE - 8)).repeat(9),
    ] {
        assert!(Head::read(&mut format!("HTTP/1.1 200 OK\r\n{header}\r\n").as_bytes()).is_err());
    }
}

#[test]
fn informational_and_bodyless() {
    for status in [204, 304] {
        let wire = format!("HTTP/1.0 {status} X\r\nContent-Length: 73\r\n\r\n");
        assert!(decode(wire.as_bytes(), Method::Get).unwrap().is_empty());
    }
    assert!(decode(HEAD_FIXED, Method::Head).unwrap().is_empty());
    for n in 0..=INTERIM_LIMIT + 1 {
        let input = [
            "HTTP/1.1 103 Early\r\nLink: a\r\n\r\n".repeat(n).as_bytes(),
            HEAD_FIXED,
            b"hello",
        ]
        .concat();
        let reply = decode(input.as_slice(), Method::Get);
        if n <= INTERIM_LIMIT {
            assert_eq!(reply.unwrap(), b"hello");
        } else {
            assert!(reply.is_err());
        }
    }
}

#[test]
fn invalid_chunks_are_terminal_not_eof() {
    for body in [
        "\r\n",
        "-1\r\n",
        "+1\r\n",
        "0x0\r\n\r\n",
        "1 \tX\r\n",
        "10000000000000000\r\n",
        "1\r\nx!!0\r\n\r\n",
        "0\r\nContent-Length: 1\r\n\r\n",
        "0\r\nx\r\n\r\n",
    ] {
        let wire = [HEAD_CHUNKED, body.as_bytes()].concat();
        assert!(decode(wire.as_slice(), Method::Get).is_err(), "{body:?}");
    }
    let wire = [
        HEAD_CHUNKED,
        b"0\r\n",
        b"Spam: y\r\n".repeat(FIELD_LIMIT + 1).as_slice(),
        b"\r\n",
    ]
    .concat();
    assert!(decode(wire.as_slice(), Method::Get).is_err());
}

#[test]
fn one_byte_mutations_do_not_create_output_or_hide_read_errors() {
    // A deterministic, bounded mutation corpus. Outcome must not depend
    // on receive segmentation; payload bytes cannot exceed wire bytes.
    let mut wire = [HEAD_CHUNKED, b"3\r\nxyz\r\n0\r\n\r\n"].concat();
    for i in 0..wire.len() {
        let original = wire[i];
        for byte in 0..=255 {
            wire[i] = byte;
            let whole = decode(wire.as_slice(), Method::Get).map_err(|e| e.kind());
            let segmented = decode(BufReader::with_capacity(2, wire.as_slice()), Method::Get)
                .map_err(|e| e.kind());
            assert_eq!(whole, segmented, "offset {i} byte {byte}");
            if let Ok(body) = whole {
                assert!(body.len() <= wire.len());
            }
        }
        wire[i] = original;
    }
}

#[test]
fn leased_windows_are_consume_driven_and_misuse_is_terminal() {
    for state in [State::Chunk(3), State::Fixed(3)] {
        let mut reader = Body::new(&b"abc\r\n0\r\n\r\nNEXT"[..], state);
        assert_eq!(reader.fill_buf().unwrap(), b"abc");
        reader.consume(0);
        assert_eq!(reader.fill_buf().unwrap(), b"abc");
        reader.consume(2);
        assert_eq!(reader.fill_buf().unwrap(), b"c");
        reader.consume(1);
        assert_eq!(reader.fill_buf().unwrap(), b"");
        assert!(reader.input.ends_with(b"NEXT"));
        let mut reader = Body::new(&b"abc\r\n0\r\n\r\nNEXT"[..], state);
        assert_eq!(reader.fill_buf().unwrap(), b"abc");
        reader.consume(4);
        assert!(reader.fill_buf().is_err());
        assert_eq!(reader.input, b"abc\r\n0\r\n\r\nNEXT");
    }
}
