#!/usr/bin/env python3
"""Exercise the actual session.access client over unbound socketpairs."""
from pathlib import Path
import shutil
import subprocess as sp
import tempfile

from build import HERE, REPO, check, replace


def run(root):
    for crate in ("platform", "ubus", "httpd"):
        shutil.copytree(REPO / "components" / crate, root / crate,
                        ignore=shutil.ignore_patterns("target"))
    # Instrument *only* connection establishment in an isolated dependency.
    # No bind, no listening socket, no alternate API in the product. A
    # second connection has no supplied stream, never a default live one.
    ubus = root / "ubus/src/lib.rs"
    ubus.write_text(ubus.read_text() + '''
use std::os::unix::net::UnixStream;
static STREAM: std::sync::Mutex<Option<UnixStream>> = std::sync::Mutex::new(None);
pub fn fixture_stream(s: UnixStream) {
    assert!(STREAM.lock().unwrap().replace(s).is_none());
}
''')
    conn = root / "ubus/src/conn.rs"
    conn.write_text(replace(conn.read_text(),
        "let stream = crate::connect::stream(path.unwrap_or(UBUS_SOCKET), deadline, cancelled)?;",
        '''let stream = if path.is_none() {
            crate::STREAM.lock().unwrap().take().expect("unplanned connection")
        } else {
            crate::connect::stream(path.unwrap_or(UBUS_SOCKET), deadline, cancelled)?
        };'''))
    cgi = root / "httpd/src/cgi_io"
    shutil.copyfile(HERE / "session.rs", cgi / "session_wire.rs")
    with (cgi / "mod.rs").open("a") as mod:
        mod.write("\n#[cfg(test)]\nmod session_wire;\n")
    result = sp.run(["sh", REPO / "tools/cargo.sh", "test", "--locked", "--manifest-path",
            root / "httpd/Cargo.toml", "cgi_io::session_wire::isolated_access_wire", "--",
            "--exact"], check=True, cwd=REPO, stdout=sp.PIPE, text=True)
    print(result.stdout, end="")
    check("test result: ok. 1 passed; 0 failed;" in result.stdout, "wire test not exercised")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="cgi-wire-") as work:
        run(Path(work))
