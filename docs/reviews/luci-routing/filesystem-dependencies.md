# Per-request menu filesystem observations

The menu evaluator used to probe the same file separately for multiple
views, including Dropbear/SSH-Keys and the mutually exclusive route and
firewall views. Reuse follow-symlink metadata across file, executable and
absence predicates during one menu build. A directory dependency still
checks for an actual entry rather than relying on its metadata. UCI
predicates, ACL evaluation, alternative order and first-match
short-circuiting are unchanged. Nothing is cached across requests; a file
created or removed after its first observation is seen on the next build.

Baseline: the original check_fs_depends functions from OpenWrt 25.12.6
and OWRT-RS v0.4.1 were run in their respective ARM Ucode binaries with
inactive filesystem callbacks reflecting their extracted static roots.
For each root, 14 existing route declarations yielded the same ordered
presence decisions, with 17 observed probes over 12 distinct paths after
short-circuiting. The synthetic runtime directory fixture was empty (no
sysfs or switch/LED device). This predicts five fewer probes in this
fixture; it is not device or HTTP timing.

Rust host coverage exercises duplicate predicates, executable permissions,
symlink following and an absent target, directories distinct from stat,
and observations refreshed by a new menu build. No live service or
device operations.
