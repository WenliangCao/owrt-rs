#!/bin/bash
# Test-only on a disposable native ARM runner. No real device, sockets or WAN.
set -euo pipefail
s=$(cd "$(dirname "$0")" && pwd -P)
sudo env OUTER_NET="$(readlink /proc/self/ns/net)" OUTER_MNT="$(readlink /proc/self/ns/mnt)" \
  unshare --mount --propagation private --net --pid --ipc --fork --mount-proc -- \
    python3 "$s/upgrade-preflight.py" "$@"
sudo install -m644 "$1/preflight.json" "$1.json"
