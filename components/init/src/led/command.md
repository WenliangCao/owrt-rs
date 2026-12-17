# Staged LED command migration

The identical `/sbin/led.sh` in OpenWrt 25.12.6 and OWRT-RS v0.4.1 ships in
base-files as a public `set|clear NAME` command, independently of LED init
and its trigger handling. No installed internal caller was found. Stage
the old path as a hardlink to the candidate applet. Keep UCI section order,
label and sysfs-id lookup, first match, ignored surplus arguments, and
the usual 0/1 exit codes. Leave trigger and restoration state untouched.
The applet reuses the native LED attribute writer and does not source
Shell scripts, spawn subprocesses, or require a Ubus service.

The original was driven by each firmware's genuine ARM BusyBox with
inert configuration callbacks and ordinary temporary brightness files:
13 cases per image for invalid/missing input, set, clear, both selectors,
extra arguments, missing devices and output-file failures. Its existing
shell fall-through attempts to clear after a failed set, and can report
success on a missing or unwritable device selected by label. The native
path fails instead of masking the error or creating a missing
brightness attribute. Existing attribute symlinks are rejected; normal
sysfs LED class directory links are still allowed. No real LED, device
tree, trigger, daemon or startup operation was exercised.

A second baseline used the real functions.sh configuration loader and ARM
UCI binaries with synthetic system files, checking five further calls per
image for duplicate labels, direct id, non-LED section, and misses.
functions.sh always enables the saved /var/state overlay.

The hosted Rust tests use ordinary files to check exact bytes, first
match, both selectors, untouched trigger/neighbour and fail-closed writes
to a missing or symbolic-link attribute. Candidate staging does not
change any default package or image. Actual target checks of the sysfs
write and physical brightness (including kernel-trigger interaction)
remain hardware acceptance.
