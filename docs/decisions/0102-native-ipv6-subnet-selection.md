# 0102: Parse the IPv6 subnet lookup once (isolated candidate)

The two public sourced functions retain assignment, unset-on-missing, and cache refresh in the Shell caller. Rust collects the direct IPv6 subnets and the two independent delegated token streams from a single snapshot, rather than starting up to three readers that each parse it. If the first cache load fails, the second is only for delegated addresses: should that second attempt succeed, the direct entries from that snapshot must still be ignored.

Preserve the deployed left-to-right preference (other, then ULA-shaped, then link-local-shaped), including its case sensitivity and treatment of `fe90`, and the old positional delegation-mask pairing, including reusing the last mask when there are fewer masks than addresses. Do not silently substitute a binary IP range test or join malformed records differently.

Deliberate boundary: for malformed snapshot tokens containing shell metacharacters, use ordinary space/tab/LF separation and treat filename patterns literally; no caller-dependent IFS or working-directory globbing. Normal netifd IPv6 addresses and numeric masks cannot require those facilities. A malformed snapshot is parsed and diagnosed once, not once per old selector.

Two stock 25.12.6 and OWRT-RS v0.4.1 guest fixtures cover normal and sparse prefixes, missing values, and a first fetch failing but second fetch succeeding. The adapter oracle records one applet call while preserving cache fetch counts. Host tests use the production parser. No live daemon, interface or exact candidate ELF running in a guest, and no timing or memory claims.
