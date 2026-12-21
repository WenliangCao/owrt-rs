#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Public repository only, without credentials or shared worktrees.
set -euo pipefail
s=$(realpath "${1:?candidate repository}"); w=$(realpath "${2:?work directory}")
sha=1f4266b270a38d71bd28ef2a438f5fc5514404e8
mkdir "$w/baseline"; git -C "$w/baseline" init -q
git -C "$w/baseline" fetch --no-tags --depth=1 https://github.com/WenliangCao/owrt-rs.git "$sha"
git -C "$w/baseline" -c advice.detachedHead=false checkout -q --detach FETCH_HEAD
test "$(git -C "$w/baseline" rev-parse HEAD)" = "$sha"
bash "$s/tools/release/25.12.7/build-boundary.sh" "$w/baseline" "$w/main-programs"
