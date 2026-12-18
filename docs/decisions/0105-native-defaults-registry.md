# 0105: One registration for staged Rust defaults

Five existing migrations were staged by independently naming a source pin
in `verify`, a generated script and its arguments in `stage`, and an applet
branch in `owrt-init`. This is especially error-prone when combining first-boot
patches. The isolated candidate now uses a single typed registry for those
installed names, exact command tokens, optionality and dispatch.

No hook body, source fingerprint, staged wrapper bytes, ordering by the
installed filenames, UCI transaction boundary, mainline policy or release
artifacts change. The stock root still stages only the four unconditional
hooks. The release logging hook is staged only when its original regular
file exists and still matches the pinned source. A missing required hook or
a symlink standing in for any source is rejected. Tests pin all names and
tokens, uniqueness, wrapper bytes, pin completeness, and a stock/release
presence matrix with inert files. No hook or real UCI transaction is executed
as part of the registration check.
