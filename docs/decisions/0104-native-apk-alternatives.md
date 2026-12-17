# 0104: Native runtime APK alternatives (isolated candidate)

`default_postinst` and `default_prerm` invoke `update_alternatives`. The two
pinned images ship the same four manifests (dropbear, logd, ubox, and
uclient-fetch). Preserve the public sourced function, case-sensitive target
and source strings, manifest order for equal candidates, strict priority
replacement, the BusyBox fallback, and the links themselves. Never execute a
link target. This changes neither APK nor package scripts and is not the LuCI
package manager.

Retain the existing `IPKG_INSTROOT` offline Shell backend verbatim. APK's
foreign-architecture image roots are prepared by the build host and cannot
run a target ELF; the repository's existing offline kmodloader profile check
intentionally exercises that route. The target applet refuses a nonempty
offline prefix. Neither normal images nor the offline build pipeline change.

The two originals agree on 18 inert cases each. Three intentional differences
affect the candidate runtime:

* Scan competitors consistently for each target, even if a different last row
  names a missing path. The old loop tests a previously inherited or assigned
  variable; two links from the same package could treat competing providers
  differently. The explicit two-target regression protects this change.
* Publish each link by same-directory rename without a gap; a failed move
  cannot produce the old unconditional success line. Still attempt later
  links, but return failure if any link was not applied. The regression with
  one missing directory and one successful link protects this contract.
* Reject malformed inputs before any link update and do not walk symlinked
  destination parents. The four reference manifest directories are regular
  directories. This Rust runtime does not expand manifest tokens as globs.

Only temporary regular files and inert links are used by host tests. No real
APK hook, package operation, module load, target ELF, filesystem power-loss
test, or real-device evidence is asserted. No measured latency claim.
