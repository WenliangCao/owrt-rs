#!/bin/bash
set -euo pipefail
s=$(cd "$(dirname "$0")" && pwd -P)
sudo env RUNNER_TEMP="${RUNNER_TEMP:?dedicated native ARM CI}" OUTER_NET="$(readlink /proc/self/ns/net)" OUTER_MNT="$(readlink /proc/self/ns/mnt)" \
  unshare --mount --propagation private --net --pid --ipc --fork --mount-proc -- \
    python3 "$s/config-backup.py" "$@"
sudo install -m644 "$1/config-backup.json" "$1.json"
