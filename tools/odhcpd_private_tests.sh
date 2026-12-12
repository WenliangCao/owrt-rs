#!/bin/sh
# Cargo runner for the two ignored odhcpd tests: gives them a private network
# namespace whose loopback has the two link-local addresses they use, and an
# ubusd to start and stop. Needs root.
# Usage: odhcpd_private_tests.sh UBUSD TEST-ELF [test arguments]
set -eu
ubusd=$1; shift
[ -x "$ubusd" ] || { echo "no ubusd at $ubusd" >&2; exit 2; }
exec env OWRT_TEST_UBUSD="$ubusd" ODHCPD_NETIO_PRIVATE_TEST=1 \
	unshare --net sh -c '
	set -eu
	ip link set lo up
	ip -6 addr add fe80::1/64 dev lo nodad
	ip -6 addr add fe80::2/64 dev lo nodad
	exec "$@"
' private "$@"
