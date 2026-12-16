#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Stage the actual upstream rule producer and direct-device dispatch in
# the *test module only*. Keep its static functions, not its exports,
# workqueue registration, indirect/off-device setup or GC machinery.
set -euo pipefail
src=$1/net/netfilter/nf_flow_table_offload.c
dst=$2
sdk=$3
here=$(cd "$(dirname "$0")" && pwd)
[[ $(sha256sum "$src" | cut -d' ' -f1) == 989f070f32cef311be7c39c5ea434175a7f7d53e93e867c733c9ea9955d781c4 ]]
[[ $(sha256sum "$sdk/include/net/netfilter/nf_flow_table.h" | cut -d' ' -f1) == ca62abb1988bdb43a037dcd34b661729b5e061f6d74cc9554be11666991d94ae ]]
awk '
/^static void flow_offload_work_stats\(/ { skip=1 }
/^static int nf_flow_table_block_setup\(/ { skip=0 }
/^static void nf_flow_table_indr_cleanup\(/ { skip=1 }
/^static int nf_flow_table_offload_cmd\(/ { skip=0 }
/^int nf_flow_table_offload_setup\(/ { exit }
/^static struct workqueue_struct |^EXPORT_SYMBOL_GPL\(/ { next }
!skip { print }' "$src" > "$dst/nf_producer.h"
cp "$here/nf.c" "$dst/"
