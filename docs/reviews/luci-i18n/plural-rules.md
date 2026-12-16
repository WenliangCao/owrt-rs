# LuCI plural catalogue rules and missing translations

The native Rust LuCI renders plural forms in the firewall rules and network
overview. Its previous one-form exception only understood English and
Simplified Chinese; it also returned the source singular on a Chinese
translation miss for counts other than one. The installed v0.4.1 Chinese
catalogue and other optional locale catalogues use the same LMO entry-zero
format; no UI labels or layout were redesigned.

Two original OpenWrt ARM64 `luci.core` modules (stock 25.12.6 and OWRT-RS v0.4.1)
ran in user-mode emulation with synthetic local LMO catalogues only.
Each passed five locale rules (en, zh-cn, fr, uk, ar) at the same ten counts:
0, 1, 2, 3, 4, 5, 11, 21, 23, 100. In all cases a missing English source
pair returned the plural for 2, including zh-cn. The source plural
implementation is documented in [OpenWrt LuCI lmo.c](https://raw.githubusercontent.com/openwrt/luci/master/modules/luci-base/src/lib/lmo.c);
the executable outputs are the acceptance oracle.

The native evaluator recognizes a closed set of integer arithmetic,
comparison, logical and ternary operators with bounded input and depth.
Malformed, over-limit, or overflowing expressions use the English lookup
index instead of executing code or failing the page. A normal message miss
falls back by source count, independently of the locale index selected.
Archive precedence is unchanged; the first archive with metadata supplies
the only rule. Host assertions cover contexts, precedence, no-match
fallback, malformed rules, and short-circuiting. No live web page, same-build
browser/CGI or hardware evidence is claimed.
