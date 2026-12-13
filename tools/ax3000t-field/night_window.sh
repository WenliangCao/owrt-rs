#!/bin/sh
# Compose a read-only router script on the controller, no remote files.
set -eu
[ "${1-}" = --approved ] || exit 2
case "$2" in 1800|1200|180|10) ;; *) exit 2;; esac
printf '%s\n' 'set -e' 'capture() (' 'export AX3000T_OBSERVE=approved' 'set -- --approved-local'
cat "$(dirname "$0")/capture.sh"
printf '%s\n' ')' 'capture' "sleep $2" 'capture'
