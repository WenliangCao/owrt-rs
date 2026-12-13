"""Offline, positive-only request-head differential. No listeners or handlers.

python3 -B tools/audit/check_http.py REF NEW_OUTPUT
REF: codeload snapshots uhttpd.tar.gz (373145f7), libubox.tar.gz (7dd12784).
Use the same Linux CI toolchain as check_uci.py. A target selects static
AArch64 C and Rust under the configured QEMU runner, not router timings.
"""
import argparse
from itertools import product
import os
from pathlib import Path
import subprocess as sp

from offline import cargo, snapshot, upstream


C_HEADER = r'''
#include <stdio.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include "uhttpd/uhttpd.h"
#include <libubox/blobmsg.h>
struct config conf = { .http_keepalive = 20 };
static int handled;
#define uh_header_error(...) abort()
#define ustream_printf(...) abort()
#define uloop_timeout_cancel(...) ((void)0)
#define rfc1918_filter_check(...) true
#define tls_redirect_check(...) true
#define sni_redirect_check(...) true
#define uh_handle_request(...) (++handled)
'''

C_MAIN = r'''
int main(void) {
    char line[4098];
    while (fgets(line, sizeof(line), stdin)) {
        struct client cl = {0};
        struct http_request *r = &cl.request;
        struct blob_attr *attr;
        int rem;
        handled = 0;
        blob_buf_init(&cl.hdr, 0);
        line[strcspn(line, "\r")] = 0;
        if (client_parse_request(&cl, line) != CLIENT_STATE_HEADER) return 1;
        do {
            if (!fgets(line, sizeof(line), stdin)) return 2;
            size_t n = strlen(line);
            if (n < 2 || strcmp(line+n-2, "\r\n")) return 3;
            line[n-2] = 0;
            client_parse_header(&cl, line, n);
        } while (cl.state == CLIENT_STATE_HEADER);
        if (handled != 1 || cl.state != CLIENT_STATE_DATA) return 4;
        printf("%s %s %zu %zu %d %d\n", http_methods[r->method],
               http_versions[r->version], (size_t)r->header_count,
               (size_t)r->header_bytes, r->content_length, r->connection_close);
        blob_for_each_attr(attr, cl.hdr.head, rem)
            printf("%s:%s\n", blobmsg_name(attr), blobmsg_get_string(attr));
        blob_buf_free(&cl.hdr);
    }
    return ferror(stdin) || ferror(stdout);
}
'''

RUST = r'''
#[expect(dead_code, reason = "in-memory request parsing does not serve responses")]
#[path="../src/http.rs"] mod http;
use std::io::{self, BufReader, Read};
use http::{HeadBuffer, ParseOutcome};

fn set_read_timeout(_: i32, _: std::time::Duration) -> io::Result<()> {
    unreachable!("no transport in this fixture")
}

fn main() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    let mut listener = HeadBuffer::default();
    let mut worker = HeadBuffer::default();
    for (i, text) in input.split_inclusive("\r\n\r\n").enumerate() {
        let wire = text.as_bytes();
        let mut stream = BufReader::with_capacity([1, 7, 64, 8192][i % 4], wire);
        let ParseOutcome::Request(a) = PEEK.unwrap() else { panic!("listener {i}") };
        let ParseOutcome::Request(b) = worker.read_request(&mut stream, true, None).unwrap()
            else { panic!("worker {i}") };
        assert!(stream.buffer().is_empty() && stream.get_ref().is_empty());
        assert_eq!((a.method, a.version, &a.url, &a.headers, a.header_bytes),
                   (b.method, b.version, &b.url, &b.headers, b.header_bytes));
        assert_eq!((a.content_length, a.transfer_chunked, a.connection_close, a.expect_continue),
                   (b.content_length, b.transfer_chunked, b.connection_close, b.expect_continue));
        assert!(!a.transfer_chunked && !a.expect_continue);
        assert_eq!(a.content_length.is_some(), a.header("content-length").is_some());
        println!("{} {} {} {} {} {}\nURL:{}", a.method.name(), a.version.name(), a.headers.len(),
                 a.header_bytes, a.content_length.unwrap_or(0), u8::from(a.connection_close), a.url);
        for (key, value) in &a.headers {
            println!("{key}:{value}");
        }
        listener.recycle(a);
        worker.recycle(b);
    }
}
'''


def fixtures():
    heads, observations = [], []
    for method, version, connection, agent, extra in product(
        ("GET", "HEAD"), ("HTTP/1.0", "HTTP/1.1"), ("keep-alive", "Close"),
        ("Fixture/1", "Mac OS X Safari/1", "Mac OS X Chrome/1 Safari/1", "Opera"),
        ([], ["X-A: one", "X-A: two"], ["x-a: updated", "X-b: third"],
         ["Content-Length: 0", "Accept: text/css"], ["X-Note: " + "x" * 3900]),
    ):
        url = f"/static.css?rev={len(heads)}"
        fields = ["Host: router.test", f"Connection: {connection}", f"User-Agent: {agent}", *extra]
        lines = "".join(f"{field}\r\n" for field in fields)
        heads.append(f"{method} {url} {version}\r\n{lines}\r\n")
        close = version == "HTTP/1.0" or connection == "Close" or agent == "Mac OS X Safari/1"
        observations.append(f"{method} {version} {len(fields)} {len(lines)} 0 {int(close)}\nURL:{url}\n")
        for field in fields:
            name, value = field.split(": ", 1)
            observations.append(f"{name.lower()}:{value}\n")
    return "".join(heads).encode(), "".join(observations).encode(), len(heads)


def reference(source, out, target):
    upstream(out / "uhttpd", source / "uhttpd.tar.gz",
             "629fa43cbd787b5d038270eda3e0732a81f9f57aacd848273dc0390559b54866")
    upstream(out / "libubox", source / "libubox.tar.gz",
             "f4d6b5511e66b56027ba818d2a0e1dfe544077909d54921ad7a27b37abbb3719")
    # Retain the upstream parser and header checks; replace only unrelated
    # dispatch/redirect hooks. No event loop or HTTP service is linked in.
    client = (out / "uhttpd/client.c").read_text()
    parts = [client[:client.index("*/") + 2], C_HEADER]
    for first, after in (
        ("const char * const http_versions[]", "void uh_http_header("),
        ("static int find_idx", "static bool client_init_cb"),
        ("static bool request_header_check", "static bool rfc1918_filter_check"),
        ("static void client_header_complete(", "static long\nparse_chunksize"),
        ("static void client_parse_header(", "void client_poll_post_data("),
    ):
        start = client.index(first)
        parts.append(client[start:client.index(after, start)])
    (out / "head.c").write_text("\n".join([*parts, C_MAIN]))
    cc = [os.environ["CC_aarch64_unknown_linux_musl"], "-static"] if target else ["cc"]
    exe = out / "head"
    sp.run([*cc, "-std=gnu11", "-O2", "-ffunction-sections", "-fdata-sections",
            "-I.", "head.c", "uhttpd/utils.c", "libubox/blob.c", "libubox/blobmsg.c",
            "libubox/utils.c", "-Wl,--gc-sections", "-o", exe], cwd=out, check=True)
    return exe


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    args = p.parse_args()
    target = os.environ.get("CARGO_BUILD_TARGET", "")
    if target not in ("", "aarch64-unknown-linux-musl"):
        raise ValueError(target)
    runner = [os.environ["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"]] if target else []
    out = args.output.resolve()
    out.mkdir()
    data, expected, count = fixtures()
    c = reference(args.reference, out, target)
    actual = sp.check_output([*runner, c], input=data, timeout=30)
    if count != 160 or actual != expected:
        raise ValueError("unexpected C parse transcript")
    for label, rev in [("old", "v0.4.1"), ("new", args.candidate)]:
        tree = out / label
        sha = snapshot(tree, rev, "components/platform", "components/ubus", "components/httpd")
        crate = tree / "components/httpd"
        peek = ("listener.read_request(&mut BufReader::new(io::Cursor::new(wire)), true, None)"
                if label == "old" else "listener.read_peeked(wire, true)")
        (crate / "examples/head.rs").write_text(RUST.replace("PEEK", peek))
        cargo(crate, "build", "--release", "--quiet", "--example", "head")
        exe = crate / "target" / target / "release/examples/head"
        if sp.check_output([*runner, exe], input=data, timeout=30) != actual:
            raise ValueError((sha, "Rust parse transcript differs"))
        print(sha, count, "heads through both parsers,", len(actual), "C transcript bytes")


if __name__ == "__main__":
    main()
