# LuCI catalogue traversal and duplicate keys

The live `admin/translations/*` route and server-rendered LuCI pages both use
the same LMO data but expose different effects of duplicate keys: server lookup
selects the first loaded archive in the catalogue list, and the browser
receives the original sequence of assignments in `window.TR`. This is a
language/runtime compatibility fix, not a UI redesign.

Two fixed original ARM64 `luci.core` modules (stock 25.12.6 and OWRT-RS v0.4.1)
were executed under user-mode emulation using only local synthetic LMO files.
Each module was tested with three independently observed directory traversal
orders. In all six, original output was the reverse of traversal order and
server lookup selected the most recently enumerated archive. Rust now
loads the bounded inputs in enumeration order and reverses the archive list,
instead of sorting by name. The host test checks lookup and the exact emitted
duplicate order from the same directory.

The stock image has no installed Chinese catalogue. The v0.4.1 installation has
four files for zh-cn. The original source emits 3,260 records / 3,200 distinct
keys; the previous Rust order had the same values but a different stream.
All 56 repeated keys in this fixture have identical translations, so the final
browser map was already the same. With the new ordering, the expected
normalized record stream is identical; host Rust tests check the implementation
and the original was compared against an independent LMO-reader model. No live
HTTP, browser interaction, target CGI/Wasm or hardware claim. No deduplication
or throughput claim was made.
