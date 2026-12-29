#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
s=$(cd "$(dirname "$0")" && pwd -P); root=$(realpath "${1:?extracted root}"); out=$(realpath -m "${2:?new output}")
test ! -e "$out"; test -x "$root/sbin/netifd"
sudo env OUTER_NET="$(readlink /proc/self/ns/net)" OUTER_MNT="$(readlink /proc/self/ns/mnt)" \
  unshare --mount --propagation private --net --pid --ipc --fork --mount-proc -- \
    python3 "$s/probe.py" "$root" "$out" "${3:?product label}"
