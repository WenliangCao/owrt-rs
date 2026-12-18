# 0048: native system entry points (candidate only)

Keep externally observed names and process boundaries. A multicall ELF with
no setuid, capabilities, daemon or command-name option shares read-only text
only. A filename is **not** an ACL: only install it for names which can be
authorised independently. Do not expose the generic ELF through rpcd ACLs.
No live install, APK owner change, release profile or new recovery assumption.

* The network CLI uses the native client with the existing connect budget and
  the CLI's 30 s operation timeout; it never replays a mutation. It reconnects
  for a later distinct request after an error. Continued operations on a
  healthy bus can share a connection; no extra handshakes between methods.
* Pass interface and device names as strings, not unescaped JSON fragments;
  reject non-UTF-8 argv instead of lossy coercion. No in-image callers require
  malformed JSON/encoding. Control: an invalid-encoding operand must not
  produce a partial result. Reject oversized decimal input without depending
  on ash's signed integer overflow diagnostic. Preserve diagnostics for the
  standard range and octal checks. The DHCP server environment remains bytes.
* Production requires a release identity, independent old image and recovery
  path, confirmed default boot plus DHCP lease, renew, down/up, service
  continuity and a same-board resource comparison. Until then keep the
  candidate out of the default profile and test it only in disposable guests.
