# Scheduled Tasks save and reload boundary

Both pinned original LuCI JavaScript pages (OpenWrt 25.12.6 and OWRT-RS
v0.4.1) were run with inert DOM and RPC adapters. Each completed five cases:
normalization of CRLF and outer whitespace, a failed write with no reload,
a failed reload after a successful write, a blank draft, and nonbreaking
whitespace. A successful write replaces the original textarea with the
normalized text before attempting exactly one `/etc/init.d/cron reload`.
The original reports a reload rejection as a generic save error even
though the file is already written; the candidate labels these outcomes
separately and does not retry the write.

The same hosted Rust CGI build now checks the rendered revision and token,
decoding the URL-encoded POST with the production request reader, checking
read-only and query/body separation, writing and reading back the bytes,
then recording the fixed cron reload. The test checks a reload timeout
with a new authoritative revision, a refresh reading the normalized text,
rejection of the stale page without any write or reload, and a fresh
successful submission. Its recorder accepts only the crontab path and the
single fixed reload command with the current synthetic session.

No real crontab is opened, scheduled jobs are not run, and this is not a
browser, target Wasm, or native cron registration acceptance result.
