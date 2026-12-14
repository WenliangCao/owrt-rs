//! Isolated fixtures, never a live ubus endpoint, router or system backup.

use super::{form, multipart, positive, upload, Entry, Grant};
use owrt_ubus::{blob, BlobBuf};
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read, Seek};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const TYPE: &str = "multipart/form-data; boundary=hello";
const FORM: &str = "application/x-www-form-urlencoded";
const SID: &[u8] = b"fixture";

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("cgi-io-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn multipart(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in parts {
        body.extend_from_slice(
            format!("--hello\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(value);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--hello--\r\n");
    body
}

#[test]
fn scoped_queries_are_byte_exact_and_only_a_boolean_can_grant() {
    for (grant, scope, object, operation) in [
        (
            Grant::Entry(Entry::Upload),
            "cgi-io",
            b"upload".as_slice(),
            "write",
        ),
        (Grant::Entry(Entry::Download), "cgi-io", b"download", "read"),
        (Grant::Entry(Entry::Backup), "cgi-io", b"backup", "read"),
        (Grant::Entry(Entry::Exec), "cgi-io", b"exec", "read"),
        (Grant::Read(b"/tmp/\xff"), "file", b"/tmp/\xff", "read"),
        (Grant::Write(b"/tmp/image"), "file", b"/tmp/image", "write"),
        (
            Grant::Exec(b"/bin/echo a b"),
            "file",
            b"/bin/echo a b",
            "exec",
        ),
    ] {
        let query = grant.query(SID);
        let fields: Vec<_> = blob::fields(query.payload())
            .map(|f| (f.name, f.as_bytes().unwrap()))
            .collect();
        assert_eq!(
            fields,
            [
                ("ubus_rpc_session", SID),
                ("scope", scope.as_bytes()),
                ("object", object),
                ("function", operation.as_bytes())
            ]
        );
    }
    let mut b = BlobBuf::new();
    assert!(!positive(b.payload()));
    b.msg_u32("access", 1);
    assert!(!positive(b.payload()));
    b.reset();
    b.msg_bool("access", true);
    assert!(positive(b.payload()));
    let mut tail = b.payload().to_vec();
    let mut missing_nul = tail.clone();
    missing_nul[12] = b'x';
    assert!(!positive(&missing_nul));
    tail.push(1);
    assert!(!positive(&tail));
    b.msg_bool("access", false);
    assert!(!positive(b.payload()));
}

fn parse_file(input: impl Read, window: usize) -> std::io::Result<Vec<u8>> {
    let mut reader = BufReader::with_capacity(window, input);
    let mut parts = multipart::Parts::start(&mut reader, TYPE)?;
    assert_eq!(parts.header()?, Some(multipart::Part::Data));
    let mut bytes = Vec::new();
    parts.body(|b| {
        bytes.extend_from_slice(b);
        Ok(())
    })?;
    assert_eq!(parts.header()?, None);
    Ok(bytes)
}

#[test]
fn every_split_and_strict_prefix_respects_a_complete_delimiter() {
    let file = b"\x00\xff\r\n--hellO\r\r\n--hel\r\n--hello!\r\n--hello--ish\r\n--hello--\rX\r\n--hello-\r\nnear\r";
    let body = multipart(&[("filedata", file)]);
    for split in 0..=body.len() {
        let input = body[..split].chain(&body[split..]);
        assert_eq!(
            parse_file(input, body.len()).unwrap(),
            file,
            "split {split}"
        );
        // A terminal delimiter at EOF is complete even without its
        // optional trailing CRLF. With a declared longer body, dispatch
        // separately requires the entire Content-Length before publishing.
        let prefix = &body[..split];
        let result = parse_file(prefix, 7);
        if let Some(head) = prefix.strip_suffix(b"\r\n--hello--") {
            let start = body.len() - file.len() - b"\r\n--hello--\r\n".len();
            assert_eq!(result.unwrap(), &head[start..], "closing prefix {split}");
        } else if split < body.len() {
            assert!(result.is_err(), "prefix {split}");
        } else {
            assert_eq!(result.unwrap(), file);
        }
    }
    for window in 1..=body.len() {
        assert_eq!(parse_file(&body[..], window).unwrap(), file);
    }
}

/// Finite delimiter model, independent of the streaming scanner. Include
/// all suffixes up to five bytes over its separator alphabet. After a
/// failed candidate, a later valid delimiter must not lose its first CR.
#[test]
fn ambiguous_delimiter_suffixes_match_a_whole_buffer_model() {
    let mut cases = 0;
    for length in 0..=5 {
        for mut pattern in 0..4usize.pow(length) {
            let mut raw = b"--x\r\n\r\np\r\n--x".to_vec();
            for _ in 0..length {
                raw.push(b"\r\n-x"[pattern & 3]);
                pattern >>= 2;
            }
            raw.extend_from_slice(b"\r\n--x--\r\n");
            let body = &raw[b"--x\r\n\r\n".len()..];
            let (cut, used) = (0..body.len())
                .find_map(|i| {
                    [b"\r\n--x\r\n".as_slice(), b"\r\n--x--\r\n"]
                        .into_iter()
                        .find(|token| body[i..].starts_with(token))
                        .map(|token| (i, token.len()))
                })
                .unwrap();
            for window in 1..=9 {
                let mut src = BufReader::with_capacity(window, raw.as_slice());
                let mut received = Vec::new();
                {
                    let mut parts =
                        multipart::Parts::start(&mut src, "multipart/form-data; boundary=x")
                            .unwrap();
                    assert_eq!(parts.header().unwrap(), Some(multipart::Part::Unknown));
                    parts
                        .body(|bytes| {
                            received.extend_from_slice(bytes);
                            Ok(())
                        })
                        .unwrap();
                }
                assert_eq!(received, &body[..cut], "{body:?} at {window}");
                let mut rest = Vec::new();
                src.read_to_end(&mut rest).unwrap();
                assert_eq!(rest, &body[cut + used..], "{body:?} at {window}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 12_285);
}

#[test]
fn generated_payloads_are_invariant_to_fragmentation() {
    let mut state = 0x9e3779b9_u32;
    for len in 0..=256 {
        let bytes: Vec<_> = (0..len)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                match state % 7 {
                    0 => b'\r',
                    1 => b'\n',
                    2 => b'-',
                    _ => (state >> 24) as u8,
                }
            })
            .collect();
        let body = multipart(&[("filedata", &bytes)]);
        for n in [1, 3, 7, 17, 127] {
            assert_eq!(parse_file(&body[..], n).unwrap(), bytes);
        }
    }
}

#[test]
fn limits_and_broken_input_do_not_open_a_file() {
    for content_type in [
        "text/plain",
        "multipart/form-data; boundary=",
        "multipart/form-data; boundary=hello; boundary=hello",
        "multipart/form-data; boundary=hello\r\n",
        &format!("multipart/form-data; boundary={}", "b".repeat(71)),
    ] {
        let mut reader = Cursor::new(b"--hello\r\n".as_slice());
        assert!(multipart::Parts::start(&mut reader, content_type).is_err());
    }
    let oversized = format!("--hello\r\nX-Long: {}\r\n\r\n", "a".repeat(16 * 1024));
    let mut src = oversized.as_bytes();
    let mut parts = multipart::Parts::start(&mut src, TYPE).unwrap();
    assert!(parts.header().is_err());
    let long = vec![b'x'; 4096];
    for parts in [
        vec![("sessionid", SID), ("filename", b"x\0y".as_slice())],
        vec![("sessionid", SID), ("filename", long.as_slice())],
        vec![("sessionid", SID), ("filemode", b"778".as_slice())],
        vec![("sessionid", SID), ("filemode", b"4755".as_slice())],
        vec![("sessionid", SID), ("sessionid", SID)],
        vec![("filedata", b"missing".as_slice())],
    ] {
        let body = multipart(&parts);
        let mut output = Vec::new();
        let result = upload::receive(&mut body.as_slice(), TYPE, &mut |_, g| {
            matches!(g, Grant::Entry(Entry::Upload))
        });
        assert!(result.is_err());
        upload::reply(&mut output, result, true);
        assert!(String::from_utf8(output).unwrap().contains("\"failure\""));
    }
}

#[test]
fn interrupted_and_denied_uploads_keep_the_prior_inode() {
    let dir = Temp::new();
    let path = dir.0.join("target");
    fs::write(&path, b"old").unwrap();
    let old = path.metadata().unwrap().ino();
    let name = path.as_os_str().as_bytes();
    let body = multipart(&[("sessionid", SID), ("filename", name), ("filedata", b"new")]);
    for (admit, drained, count) in [(0, true, 1), (1, true, 2), (2, false, 2)] {
        let mut queries = 0;
        let result = upload::receive(&mut &body[..], TYPE, &mut |sid, grant| {
            assert_eq!(sid, SID);
            assert_eq!(
                grant,
                [Grant::Entry(Entry::Upload), Grant::Write(name)][queries]
            );
            queries += 1;
            queries <= admit
        });
        let mut out = Vec::new();
        upload::reply(&mut out, result, drained);
        assert_eq!(queries, count);
        assert!(String::from_utf8(out).unwrap().contains("\"failure\""));
        assert_eq!(path.metadata().unwrap().ino(), old);
        assert_eq!(fs::read(&path).unwrap(), b"old");
    }
    assert_eq!(dir.0.read_dir().unwrap().count(), 1);
}

#[test]
fn successful_publication_replaces_one_inode_and_hashes_only_its_data() {
    let dir = Temp::new();
    let path = dir.0.join("target");
    fs::write(&path, b"old").unwrap();
    let old = File::open(&path).unwrap();
    let name = path.as_os_str().as_bytes();
    let body = multipart(&[
        ("ignored", b"field"),
        ("sessionid", SID),
        ("filename", name),
        ("filemode", b"640"),
        ("filedata", b"abc"),
        ("filename", b"late"),
    ]);
    let mut reader = BufReader::with_capacity(2, &body[..]);
    let result = upload::receive(
        &mut reader,
        "multipart/form-data; boundary=\"hello\"",
        &mut |sid, g| sid == SID && (g == Grant::Entry(Entry::Upload) || g == Grant::Write(name)),
    );
    let mut output = Vec::new();
    assert_eq!(upload::reply(&mut output, result, true), 0);
    // RFC 1321 and FIPS 180 test message "abc".
    let expected = concat!(
        "Status: 200 OK\r\nContent-Type: text/plain\r\n\r\n{\n",
        "\t\"size\": 3,\n",
        "\t\"checksum\": \"900150983cd24fb0d6963f7d28e17f72\",\n",
        "\t\"sha256sum\": \"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\"\n}\n",
    );
    assert_eq!(String::from_utf8(output).unwrap(), expected);
    assert_ne!(
        old.metadata().unwrap().ino(),
        path.metadata().unwrap().ino()
    );
    assert_eq!(fs::read(path.as_path()).unwrap(), b"abc");
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    assert_eq!(dir.0.read_dir().unwrap().count(), 1);
}

#[test]
fn failed_publication_and_empty_file_do_not_leave_named_temporaries() {
    let dir = Temp::new();
    let path = dir.0.join("existing");
    fs::create_dir(&path).unwrap();
    for file in [b"new".as_slice(), b""] {
        let body = multipart(&[
            ("sessionid", SID),
            ("filename", path.as_os_str().as_bytes()),
            ("filedata", file),
        ]);
        let result = upload::receive(&mut body.as_slice(), TYPE, &mut |_, _| true);
        let mut output = Vec::new();
        upload::reply(&mut output, result, true);
        assert!(String::from_utf8(output).unwrap().contains("\"failure\""));
        assert!(path.is_dir());
        assert_eq!(dir.0.read_dir().unwrap().count(), 1);
    }
}

fn form_reply(
    entry: Entry,
    data: &[u8],
    length: u64,
    check: &mut super::Access<'_>,
) -> (i32, Vec<u8>) {
    let dir = Temp::new();
    let mut f = File::create_new(dir.0.join("out")).unwrap();
    let status = form::run(entry, FORM, Some(length), &mut &data[..], &mut f, check);
    f.rewind().unwrap();
    let mut reply = Vec::new();
    f.read_to_end(&mut reply).unwrap();
    (status, reply)
}

#[test]
fn urlencoded_metadata_limits_and_missing_permission_fail_closed() {
    for (entry, body, limit, status) in [
        (Entry::Backup, b"sessionid=x".as_slice(), 11, 403),
        (Entry::Download, b"sessionid=%ZZ", 13, 400),
        (Entry::Download, b"sessionid=a%00", 14, 400),
        (Entry::Download, b"sessionid=x", 12, 400),
        (Entry::Download, b"sessionid=x", 131072, 400),
        (Entry::Exec, b"sessionid=x", 11, 403),
        (Entry::Exec, b"", 0, 400),
    ] {
        let (code, bytes) = form_reply(entry, body, limit, &mut |_, _| false);
        assert_eq!(code, 255);
        assert!(bytes.starts_with(format!("Status: {status} ").as_bytes()));
    }
}

#[test]
fn real_file_download_uses_the_canonical_grant_and_exact_length() {
    let dir = Temp::new();
    let path = dir.0.join("file name");
    let payload: Vec<_> = (0..=255).cycle().take(16385).collect();
    fs::write(&path, &payload).unwrap();
    let body = format!(
        "sessionid=fixture&path={}/./file+name&filename=test.bin&mimetype=text%2Fplain",
        dir.0.display()
    );
    let mut grants = 0;
    let (status, response) = form_reply(
        Entry::Download,
        body.as_bytes(),
        body.len() as u64,
        &mut |sid, grant| {
            grants += 1;
            sid == SID
                && (grant == Grant::Entry(Entry::Download)
                    || grant == Grant::Read(path.as_os_str().as_bytes()))
        },
    );
    assert_eq!(grants, 2);
    assert_eq!(status, 0);
    let header=b"Status: 200 OK\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=\"test.bin\"\r\nContent-Length: 16385\r\n\r\n";
    assert_eq!(
        response.strip_prefix(header.as_slice()),
        Some(payload.as_slice())
    );
}

#[test]
fn legal_argv_is_checked_in_original_order_before_execution() {
    let body = b"sessionid=fixture&command=%2Fbin%2F.%2Fecho+one%5C+two+++%FF";
    let mut grants = 0;
    let (code, reply) = form_reply(Entry::Exec, body, body.len() as u64, &mut |sid, grant| {
        assert_eq!(sid, SID);
        let expected = [
            Grant::Entry(Entry::Exec),
            Grant::Exec(b"/bin/echo one two \xff"),
            Grant::Exec(b"/bin/echo"),
        ];
        assert_eq!(grant, expected[grants]);
        grants += 1;
        grants == 1
    });
    assert_eq!(grants, 3);
    assert_eq!(code, 255);
    assert!(reply.starts_with(b"Status: 403 Access to command denied by ACL"));
}

#[test]
fn all_24_metadata_orders_obey_the_first_file_transaction() {
    // Independent finite specification: the first data part requires both
    // earlier identity and filename. Mode is optional and cannot act late.
    let dir = Temp::new();
    let path = dir.0.join("target");
    let name = path.as_os_str().as_bytes();
    let fields = [
        ("sessionid", SID),
        ("filename", name),
        ("filemode", b"640".as_slice()),
        ("filedata", b"payload".as_slice()),
    ];
    let (mut explored, mut published) = (0, 0);
    for code in 0..256 {
        let order = [0, 2, 4, 6].map(|shift| (code >> shift) & 3usize);
        let mut sorted = order;
        sorted.sort_unstable();
        if sorted != [0, 1, 2, 3] {
            continue;
        }
        explored += 1;
        let before = order.split(|&v| v == 3).next().unwrap();
        let should_commit = before.contains(&0) && before.contains(&1);
        let body = multipart(&order.map(|index| fields[index]));
        fs::write(&path, b"old").unwrap();
        let result = upload::receive(&mut &body[..], TYPE, &mut |sid, g| {
            sid == SID && (g == Grant::Entry(Entry::Upload) || g == Grant::Write(name))
        });
        let mut out = Vec::new();
        upload::reply(&mut out, result, true);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.contains("\"failure\""), !should_commit, "{order:?}");
        if should_commit {
            published += 1;
            let mode = if before.contains(&2) { 0o640 } else { 0o600 };
            assert_eq!(fs::read(&path).unwrap(), b"payload");
            assert_eq!(path.metadata().unwrap().mode() & 0o777, mode);
        } else {
            assert_eq!(fs::read(&path).unwrap(), b"old");
        }
        assert_eq!(dir.0.read_dir().unwrap().count(), 1);
    }
    assert_eq!((explored, published), (24, 8));
}

#[test]
fn input_fault_at_every_byte_and_a_broken_response_cannot_replay_publication() {
    use std::io::{self, Write};
    struct Disconnected;
    impl Read for Disconnected {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::ConnectionReset.into())
        }
    }
    impl Write for Disconnected {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let dir = Temp::new();
    let path = dir.0.join("target");
    fs::write(&path, b"before").unwrap();
    let old = File::open(&path).unwrap();
    let body = multipart(&[
        ("sessionid", SID),
        ("filename", path.as_os_str().as_bytes()),
        ("filedata", b"after"),
    ]);
    for split in 0..body.len() {
        let mut reader = BufReader::with_capacity(11, body[..split].chain(Disconnected));
        let result = upload::receive(&mut reader, TYPE, &mut |_, _| true);
        assert!(result.is_err(), "fault at {split}");
        upload::reply(&mut Vec::new(), result, true);
        assert_eq!(
            path.metadata().unwrap().ino(),
            old.metadata().unwrap().ino()
        );
        assert_eq!(dir.0.read_dir().unwrap().count(), 1);
    }
    let result = upload::receive(&mut &body[..], TYPE, &mut |_, _| true);
    assert_eq!(upload::reply(&mut Disconnected, result, true), 255);
    assert_eq!(fs::read(path).unwrap(), b"after");
    assert_eq!(dir.0.read_dir().unwrap().count(), 1);
}

#[test]
fn transfer_aliases_require_the_same_resolved_grants_as_rpcd() {
    use std::os::unix::fs::symlink;
    let dir = Temp::new();
    let real = dir.0.join("real");
    fs::create_dir(&real).unwrap();
    let alias = dir.0.join("alias");
    symlink(&real, &alias).unwrap();
    let file = alias.join("file");
    let resolved = real.join("file");
    let a = file.as_os_str().as_bytes();
    let b = resolved.as_os_str().as_bytes();
    let data = format!("sessionid=fixture&path={}", file.display());
    let upload = multipart(&[("sessionid", SID), ("filename", a), ("filedata", b"new")]);
    for grant in [false, true] {
        fs::write(&resolved, b"old").unwrap();
        let mut reads = 0;
        let (code, response) = form_reply(
            Entry::Download,
            data.as_bytes(),
            data.len() as u64,
            &mut |_, g| {
                assert_eq!(
                    g,
                    [
                        Grant::Entry(Entry::Download),
                        Grant::Read(a),
                        Grant::Read(b)
                    ][reads]
                );
                reads += 1;
                reads != 3 || grant
            },
        );
        assert_eq!(reads, 3);
        assert_eq!(code == 0, grant);
        assert_eq!(response.ends_with(b"\r\n\r\nold"), grant);
        let mut writes = 0;
        let result = upload::receive(&mut &upload[..], TYPE, &mut |_, g| {
            assert_eq!(
                g,
                [
                    Grant::Entry(Entry::Upload),
                    Grant::Write(a),
                    Grant::Write(b)
                ][writes]
            );
            writes += 1;
            writes != 3 || grant
        });
        assert_eq!(writes, 3);
        assert_eq!(result.is_ok(), grant);
        upload::reply(&mut Vec::new(), result, true);
        assert_eq!(
            fs::read(&resolved).unwrap(),
            if grant { b"new" } else { b"old" }
        );
    }
}

#[test]
fn download_commits_one_length_even_if_the_file_changes_after_headers() {
    use std::io::{self, Write};
    use std::os::fd::{AsFd, BorrowedFd};

    struct Output<'a> {
        fd: File,
        change: Option<(&'a std::path::Path, &'a [u8])>,
    }
    impl AsFd for Output<'_> {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.fd.as_fd()
        }
    }
    impl Write for Output<'_> {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.fd.write(data)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.fd.flush()?;
            if let Some((path, bytes)) = self.change.take() {
                fs::write(path, bytes)?;
            }
            Ok(())
        }
    }

    // O_APPEND makes Linux reject sendfile, exercising the read fallback.
    for append in [false, true] {
        for (replacement, expected, code) in [
            (b"ab".as_slice(), b"ab".as_slice(), 255),
            (b"abcdefg", b"abcde", 0),
        ] {
            let dir = Temp::new();
            let input = dir.0.join("in");
            let path = dir.0.join("out");
            fs::write(&input, b"abcde").unwrap();
            let mut out = Output {
                fd: File::options()
                    .create_new(true)
                    .write(true)
                    .append(append)
                    .open(&path)
                    .unwrap(),
                change: Some((&input, replacement)),
            };
            let query = format!("sessionid=fixture&path={}", input.display());
            let actual = form::run(
                Entry::Download,
                FORM,
                Some(query.len() as u64),
                &mut query.as_bytes(),
                &mut out,
                &mut |_, _| true,
            );
            assert_eq!(actual, code);
            let head = b"Status: 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 5\r\n\r\n";
            assert_eq!(
                fs::read(path).unwrap().strip_prefix(head.as_slice()),
                Some(expected)
            );
        }
    }
}
