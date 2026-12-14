# CGI I/O: frozen comparison plan

Reference: commit 6254af6a83417186080ee5703ff1077645548ad6 (after #31),
OpenWrt 25.12.6 cgi-io 31cb3c89, and v0.4.1 AX3000T root. Compare
like-for-like release profiles. No router, public listener, real session,
configuration dump or upgrade. Only synthetic bodies and disposable files.

Model per successful N-byte upload, tmpfs fast path (main.c:checksum,
response, filecopy, data_cb): one temporary N-byte write, two BusyBox
children, two N-byte filename reads, both digests, two session queries
and multipart framing. Prediction: remove 2 launches and 2N read bytes,
retain two ACL decisions and both hashes; expect small, warm host uploads
to be dominated by process cost, large ones by digest and file work.
Compare a separate single-pass reread against inline digestion. For a
download expect the same sendfile bulk cost; for backup and exec test
eliminating one fork, pipe and splice relay using a process image change.
Measure the cost of the larger ELF even if CPU improves.

* Correctness first: compare binary outputs and final file bytes, modes and
  independent hashes. Exercise actual scoped session.access wire shape in
  an isolated test. Compare the pinned C helper with a deterministic ACL
  witness at the same seam; restrict child commands to fixed local fixtures.
* Host: release Rust, -Os C and optimized host BusyBox. Warm up each,
  then seven ABBA blocks, fixed fixtures (4 KiB and 4 MiB patterned
  multipart, same sizes for downloads; trivial exec/backup fixtures);
  report median paired user+system CPU including children and wall time.
  Treat changes below max(5%, median absolute A/A and B/B spread) as
  unresolved. Measure peak RSS and allocation activity separately from
  timings. Do not equate x86 costs, emulation or process counts with
  Filogic cycles, PSS or whole-system improvements.
* Size: fixed-epoch, 256 KiB XZ SquashFS, identical v0.4.1 file tree except
  the two helper/server payloads and selection/recovery files. Compare
  pinned HTTP server plus C, integrated Rust plus C recovery, experimental
  Rust only. Check ELF dependencies, entry points and restoration. Do not
  remove a package or shared library on the strength of a bypass.
