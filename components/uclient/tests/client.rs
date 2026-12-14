//! Public contracts through real loopback sockets. No system proxy, DNS,
//! credentials, device network or synchronization sleeps.
#![forbid(unsafe_code)]
use owrt_uclient::{Cancel, Client, Error, Event, Family, Method, Request, Url};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

fn listen() -> (TcpListener, Url) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/a", listener.local_addr().unwrap())).unwrap();
    (listener, url)
}

fn accept(listener: &TcpListener) -> TcpStream {
    use owrt_platform::unix::{PollFd, poll_fds};
    use std::os::fd::AsRawFd;
    // A missing hop must fail the test, not strand the server in accept.
    let mut pending = [PollFd {
        fd: listener.as_raw_fd(),
        events: owrt_ubus::sys::POLLIN,
        revents: 0,
    }];
    assert_eq!(poll_fds(&mut pending, 5_000).unwrap(), 1, "missing request");
    let (mut socket, _) = listener.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut line = Vec::new();
    let mut input = BufReader::new(&mut socket);
    while input.read_until(b'\n', &mut line).unwrap() > 0 {
        if line == b"\r\n" {
            break;
        }
        line.clear();
    }
    assert_eq!(line, b"\r\n");
    socket
}

#[test]
fn metadata_stream_and_drop_cancel_on_one_owner() {
    let (listener, url) = listen();
    let server = thread::spawn(move || {
        let mut peer = accept(&listener);
        peer.write_all(
            b"HTTP/1.1 200 OK\r\nX-Id: old\r\nx-id: new\r\nContent-Length: 15\r\n\r\nok",
        )
        .unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    });
    let mut client = Client::default();
    let mut reply = client
        .execute(Request::new(Method::Get, url.clone()))
        .unwrap();
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.remote_addr().port(), url.port());
    assert!(reply.local_addr().ip().is_loopback());
    assert_eq!(reply.url().target(), "/a");
    assert_eq!(reply.content_length(), Some(15));
    assert_eq!(reply.values("X-ID").collect::<Vec<_>>(), [b"old", b"new"]);
    let mut body = [0; 2];
    reply.read_exact(&mut body).unwrap();
    assert_eq!(&body, b"ok");
    drop(reply);
    server.join().unwrap();
}

#[test]
fn cancellation_before_connect_and_mid_transfer() {
    let token = Cancel::default();
    token.cancel();
    let mut client = Client {
        cancel: Some(token),
        ..Client::default()
    };
    let (listener, url) = listen();
    assert!(matches!(
        client.execute(Request::new(Method::Get, url.clone())),
        Err(Error::Io(ErrorKind::ConnectionAborted))
    ));
    let token = Cancel::default();
    client.cancel = Some(token.clone());
    let (ready, wait) = mpsc::sync_channel(0);
    let server = thread::spawn(move || {
        let mut socket = accept(&listener);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n")
            .unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        token.cancel();
        assert_eq!(socket.read(&mut [0]).unwrap(), 0);
    });
    let mut reply = client.execute(Request::new(Method::Get, url)).unwrap();
    ready.send(()).unwrap();
    assert_eq!(
        reply.read(&mut [0]).unwrap_err().kind(),
        ErrorKind::ConnectionAborted
    );
    drop(reply);
    server.join().unwrap();
}

#[test]
fn idle_body_times_out_without_an_eof_notification() {
    let (listener, url) = listen();
    let server = thread::spawn(move || {
        let mut peer = accept(&listener);
        peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\na")
            .unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    });
    let mut client = Client {
        timeout: Duration::from_secs(1),
        ..Client::default()
    };
    let mut reply = client.execute(Request::new(Method::Get, url)).unwrap();
    let mut data = Vec::new();
    assert_eq!(
        reply.read_to_end(&mut data).unwrap_err().kind(),
        ErrorKind::TimedOut
    );
    assert_eq!(data, b"a");
    drop(reply);
    server.join().unwrap();
}

#[test]
fn configurable_redirect_policy_and_event_order() {
    let (listener, url) = listen();
    let server = thread::spawn(move || {
        for status in [
            "302 Found\r\nLocation: next",
            "302 Found\r\nLocation: next",
            "200 OK",
        ] {
            let mut socket = accept(&listener);
            write!(socket, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").unwrap();
        }
    });
    let mut client = Client {
        redirects: 0,
        ..Client::default()
    };
    let reply = client
        .execute(Request::new(Method::Get, url.clone()))
        .unwrap();
    assert_eq!(reply.status(), 302);
    client.redirects = 1;
    let mut events = Vec::new();
    let reply = client
        .execute_with(Request::new(Method::Get, url), |event| match event {
            Event::Connected(_) => events.push("connect".into()),
            Event::Redirect(url) => events.push(url.target().to_owned()),
            Event::Encrypted => panic!("plain HTTP fixture"),
        })
        .unwrap();
    assert_eq!(reply.status(), 200);
    assert_eq!(events, ["connect", "/a/next", "connect"]);
    server.join().unwrap();
}

#[test]
fn validation_is_before_io_and_diagnostics_are_redacted() {
    let url = Url::parse("https://user:pass@localhost:8443/path?token=private#off").unwrap();
    let debug = format!("{url:?}");
    for sensitive in ["user", "pass", "localhost", "path", "private"] {
        assert!(!debug.contains(sensitive));
    }
    assert_eq!(url.target(), "/path?token=private");
    assert!(url.redirect("http://localhost/").is_err());
    assert!(url.redirect("https://new:info@localhost/").is_err());
    let mut req = Request::new(Method::Head, url.clone());
    for name in [
        "Host",
        "Transfer-Encoding",
        "Content-Length",
        "bad name",
        "0a",
    ] {
        assert!(req.header(name, b"val").is_err());
    }
    assert!(req.header("Name", b"x\ry").is_err());
    let mut empty = std::io::empty();
    assert!(req.upload(&mut empty).is_err());
    let mut client = Client {
        timeout: Duration::MAX,
        ..Client::default()
    };
    assert!(matches!(client.execute(req), Err(Error::Request)));
    for target in [
        "ftp://host",
        "http://host:0",
        "http://[z]",
        "http://a%11@host/",
        "http://a%ZZ@host/",
        "http://host/ a",
    ] {
        assert!(Url::parse(target).is_err());
    }
    let mut client = Client {
        family: Family::V6,
        ..Client::default()
    };
    let (_, v4) = listen();
    assert!(matches!(
        client.execute(Request::new(Method::Get, v4)),
        Err(Error::Io(ErrorKind::AddrNotAvailable))
    ));
}

#[test]
fn cli_resume_uses_the_final_hop_and_keeps_head_metadata_only() {
    // Use the ordinary library entry, a private output file and two loopback
    // origins. No process-wide chdir, proxy environment or extra dependency.
    let (a, _) = listen();
    let (b, _) = listen();
    let origin = a.local_addr().unwrap();
    let work = std::env::temp_dir().join(format!(
        "owrt-uclient-{}-{}",
        std::process::id(),
        origin.port()
    ));
    std::fs::create_dir(&work).unwrap();
    let file = work.join("a");
    for (method, hops, status, exit, expected) in [
        ("HEAD", "A", 200, 0, "stale"),
        ("GET", "A", 200, 0, "ok"),
        ("GET", "AA", 206, 0, "staleok"),
        ("GET", "AA", 416, 0, "stale"),
        ("GET", "AB", 200, 0, "ok"),
        ("GET", "AB", 206, 8, "stale"),
        ("GET", "AB", 416, 8, "stale"),
        ("GET", "ABA", 206, 8, "stale"),
        ("GET", "ABA", 416, 8, "stale"),
    ] {
        std::fs::write(&file, b"stale").unwrap();
        let args = vec![
            b"wget".to_vec(),
            b"-qc".to_vec(),
            b"--no-proxy".to_vec(),
            b"-T5".to_vec(),
            b"-P".to_vec(),
            work.as_os_str().as_encoded_bytes().to_owned(),
            format!("--method={method}").into_bytes(),
            format!("http://{origin}/a").into_bytes(),
        ];
        thread::scope(|scope| {
            let client = scope.spawn(|| owrt_uclient::cli::run(args));
            let mut socket = accept(&a);
            for next in hops.bytes().skip(1) {
                let listener = if next == b'A' { &a } else { &b };
                let addr = listener.local_addr().unwrap();
                write!(
                    socket,
                    "HTTP/1.1 302 Found\r\nLocation: http://{addr}/a\r\nContent-Length: 0\r\n\r\n"
                )
                .unwrap();
                drop(socket);
                socket = accept(listener);
            }
            let extra = match status {
                206 => "Content-Range: bytes 5-6/7\r\n",
                416 => "Content-Range: bytes */5\r\n",
                _ => "",
            };
            let len = if status == 416 { 0 } else { 2 };
            let body = if method == "HEAD" || len == 0 {
                ""
            } else {
                "ok"
            };
            write!(
                socket,
                "HTTP/1.1 {status} Reply\r\n{extra}Content-Length: {len}\r\n\r\n{body}"
            )
            .unwrap();
            drop(socket);
            assert_eq!(client.join().unwrap(), exit, "{method} {hops} {status}");
        });
        assert_eq!(
            std::fs::read(&file).unwrap(),
            expected.as_bytes(),
            "{method} {hops} {status}"
        );
    }
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(work).unwrap();
}
