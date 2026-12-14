# Retained CPU Jitter RNG 3.0.0 (BSD-3-Clause option)

Only the three files required for this source, from
`urngd-2025.10.03~f17e33d9.tar.zst` (OpenWrt sources, SHA256
`7ca9e2e796b28df27b9b1ecd35987fe6e0ae2425e4ec92dff420386572dbbdc9`),
`3rdparty/jitterentropy-rngd/`. Original copyright, conditions and
disclaimers are in the files. Trailing tabs/spaces and one mixed indentation normalized for git. One marked failure-only guard rejects a
latched health failure at the end of startup, including a partial APT window.
The archive comparison is part of the offline verification gate. Do not
substitute a host library or change these files independently.

The wrapper selects the supported high-resolution-clock configuration,
enforces the existing health gates even outside FIPS mode, and rejects
failures after the extra, non-returned generation. This does **not** make
the program FIPS certified. See ADR 0047 before changing any build flags.
