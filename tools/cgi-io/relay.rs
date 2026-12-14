// Included only inside a temporary copy of cgi::tests. The normal
// lookup, BodyReader, child lifecycle and HTTP Response are unchanged.
#[test]
fn isolated_cgi_relay() {
    use std::path::Path;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let docroot = root.join("www");
    let docroot = docroot.to_str().unwrap();
    let addr = "127.0.0.1:80".parse().unwrap();
    let ctx = CgiContext {
        interpreter: None,
        redirect_status: 200,
        remote_user: None,
        docroot,
        cgi_path: "/bin:/usr/bin",
        local: addr,
        remote: addr,
        tls: false,
        script_timeout: 15,
    };
    let relay = |entry: &str, mode: &str| {
        let mut req = get_request();
        req.method = if mode == "chunked" {
            Method::Put
        } else {
            Method::Post
        };
        req.url = format!("/cgi-bin/cgi-{entry}");
        let crate::files::Lookup::Found(pi) = crate::files::lookup(docroot, &req.url, false, &[])
        else {
            panic!("missing applet {entry}")
        };
        assert_eq!(pi.name(), req.url);
        let mut raw = fs::read(root.join(format!("{entry}.body"))).unwrap();
        let kind = if entry == "upload" {
            "multipart/form-data; boundary=----fixture"
        } else {
            "application/x-www-form-urlencoded"
        };
        req.headers.push(("content-type".into(), kind.into()));
        if mode == "chunked" {
            req.transfer_chunked = true;
            let mut chunks = Vec::new();
            for bytes in raw.chunks(2047) {
                write!(chunks, "{:X}\r\n", bytes.len()).unwrap();
                chunks.extend_from_slice(bytes);
                chunks.extend_from_slice(b"\r\n");
            }
            chunks.extend_from_slice(b"0\r\n\r\n");
            raw = chunks;
        } else {
            req.content_length = Some(raw.len());
            req.headers
                .push(("content-length".into(), raw.len().to_string()));
            if mode == "truncated" {
                raw.pop();
            }
        }
        let src = std::cell::RefCell::new(io::BufReader::new(io::Cursor::new(raw)));
        let mut out = VecSink(Vec::new());
        {
            let mut response = Response::new(&mut out, &req, 0);
            let mut body = crate::http::BodyReader::new(&src, &req);
            let context = CgiContext {
                script_timeout: if mode == "deadline" {
                    2
                } else {
                    ctx.script_timeout
                },
                ..ctx
            };
            run(&context, &req, &mut body, &mut response, &pi).unwrap();
        }
        assert!(out.0.starts_with(b"HTTP/1.0 200 OK\r\n"), "{entry}: {mode}");
        let pos = out.0.windows(4).position(|s| s == b"\r\n\r\n").unwrap();
        out.0.split_off(pos + 4)
    };
    let target = root.join("target");
    let payload = fs::read(root.join("payload")).unwrap();
    let helper = root.join("usr/libexec/cgi-io");
    let mut violations = Vec::new();
    let command = root.join("exec.body");
    let exact = fs::read(&command).unwrap();
    for variant in ["c", "rust"] {
        fs::hard_link(root.join(variant), &helper).unwrap();
        for mode in ["fixed", "chunked"] {
            fs::write(&target, b"old").unwrap();
            let reply = relay("upload", mode);
            assert_eq!(
                reply,
                fs::read(root.join("receipt")).unwrap(),
                "{variant} {mode}"
            );
            assert!(fs::read(&target).unwrap() == payload, "{variant} {mode}");
        }
        assert!(relay("download", "fixed") == payload);
        assert_eq!(relay("backup", "fixed"), b"fixture\0archive");
        assert_eq!(relay("exec", "fixed"), b"exact\0");
        // The CGI pipe before the rewrite was not the producer pipe.
        // Model both orderings. Success depends on bytes and side effects,
        // never on whether a timeout estimator happened to be precise.
        let probe = root.join("probe");
        for phase in ["cleanup", "tail"] {
            fs::write(
                &command,
                format!("sessionid=fixture&command={}+{phase}", probe.display()),
            )
            .unwrap();
            let reply = relay("exec", "fixed");
            if phase == "cleanup" {
                assert!(reply.is_empty());
                if fs::remove_file(root.join("complete")).is_err() {
                    violations.push((variant, phase));
                }
            } else if reply != b"tail" {
                violations.push((variant, phase));
            }
        }
        if variant == "rust" {
            // No upper/lower wall-time assertion. Verify an actual
            // operation reached the producer, but its final write did
            // not, and there is no still-running lock holder at return.
            fs::write(
                &command,
                format!("sessionid=fixture&command={}+deadline", probe.display()),
            )
            .unwrap();
            assert_eq!(relay("exec", "deadline"), b"ready");
            let complete = root.join("complete");
            let marker = File::open(&complete).unwrap();
            marker.try_lock().expect("CGI outlived script timeout");
            assert_eq!(marker.metadata().unwrap().len(), 0, "deadline lost");
            fs::remove_file(complete).unwrap();
            fs::write(&target, b"previous").unwrap();
            let reply = relay("upload", "truncated");
            assert!(reply.windows(9).any(|s| s == b"\"failure\""));
            assert_eq!(fs::read(&target).unwrap(), b"previous");
        }
        fs::write(&command, &exact).unwrap();
        fs::remove_file(&helper).unwrap();
    }
    assert!(
        violations.is_empty(),
        "premature CGI completion: {violations:?}"
    );
}
