#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Add test-only late_initcalls to an already staged disposable tree.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "${1:?disposable MediaTek driver directory}"
[[ -f fe_rs/fe.mk && ! -e fe_direct.h && ! -L fe_direct.h ]]
[[ $(sha256sum mtk_eth_soc.c | cut -d' ' -f1) == 4b1923577c0bb3f2c647b931a0bbb0cad4db49d8649e6dd8df5a4531ef47fbfe ]]
cp "$here/direct.h" fe_direct.h
cp "$here/oracle-tail.h" fe_oracle_tail.h
cp "$here/direct-bench.h" fe_direct_bench.h
cp "$here/direct-xdp.h" fe_direct_xdp.h
for name in direct direct-payload direct-qdma; do
    cp "$here/$name.c" "fe_${name//-/_}.c"
done
printf '\n#include "fe_oracle_tail.h"\n' >> mtk_eth_soc.c
printf '\nobj-y += fe_direct.o fe_direct_payload.o fe_direct_qdma.o\nccflags-y += -DFE_DIRECT_TEST -DFE_SOFTBENCH -DFE_DIRECT_XDP\n' >> Makefile
