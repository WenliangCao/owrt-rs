#!/bin/sh
# Counts only known lease log categories, no log content exported.
set -eu
[ "${1-}" = --approved ] || exit 2
logread | awk '
/udhcpc: lease of .* obtained/ {n++; if ($0 ~ /lease time 60/) short++; stamp=$1" "$2" "$3" "$4" "$5; print "lease",stamp}
/udhcpc: sending renew/ {renew++}
/odhcp6c.*bound/ {bound++}
/packet_steering/ {steer++}
/Netlink.*overflow|netlink.*overflow/ {over++}
END{print "counts",NR,n+0,short+0,renew+0,bound+0,steer+0,over+0}'
