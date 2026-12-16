#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# != 1 ]]; then
    echo "usage: $0 /path/to/stock/mtk_eth_soc.c" >&2
    exit 2
fi
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cat >"$scratch/test.rs" <<RS
#![deny(unsafe_op_in_unsafe_fn)]
// Most of the real driver's callbacks are deliberately not reachable here.
#![allow(dead_code)]
type Ptr = *mut core::ffi::c_void;
#[path = "$here/../src/board.rs"]
mod board;
#[path = "$here/../src/hw.rs"]
mod hw;
#[path = "$here/hw-trace.rs"]
mod hw_trace;
mod control {
    use crate::board::Engine;
    pub unsafe fn rtnl_lock() { unreachable!() }
    pub unsafe fn rtnl_unlock() { unreachable!() }
    pub fn pause(_: &Engine<'_>) -> u8 { unreachable!() }
    pub fn reap(_: &Engine<'_>) -> bool { unreachable!() }
    pub fn resume(_: &Engine<'_>, _: u8, _: bool) { unreachable!() }
}
mod irq {
    use crate::board::Engine;
    pub const TX_DONE: u32 = 1 << 28;
    pub fn initialize(_: &Engine<'_>) { unreachable!() }
}
mod link {
    use crate::Ptr;
    pub unsafe fn with_mdio_quiet<T>(_: Ptr, _: impl FnOnce() -> T) -> T { unreachable!() }
    pub unsafe fn mtk_mdio_config(_: Ptr) { unreachable!() }
    pub unsafe fn mtk_set_mcr_max_rx(_: Ptr, _: u32) { unreachable!() }
}
RS
rustc --edition=2024 -D warnings --test "$scratch/test.rs" -o "$scratch/check"
"$scratch/check"
python3 "$here/hw-reference.py" c "$1" >"$scratch/reference.c"
python3 "$here/hw-reference.py" corpus "$1" >"$scratch/input"
"${CC:-cc}" -std=c17 -Wall -Wextra -Werror "$scratch/reference.c" -o "$scratch/reference"
"$scratch/reference" <"$scratch/input" >"$scratch/reference.out"
FE_HANG_CORPUS=$scratch/input "$scratch/check" --ignored --nocapture --test-threads=1 hardware_reference_replay |
    sed -n -e 's/^test hw_trace::hardware_reference_replay \.\.\. //p; t' -e '/^[01] [0-9a-f]/p' >"$scratch/rust.out"
diff -u "$scratch/reference.out" "$scratch/rust.out"
echo "matched $(wc -l < "$scratch/input") MT7981 watchdog snapshots (decision, state, exact register read order)"
