#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
s=$(realpath "${1:?repository}"); t=$(realpath "${2:?qualification directory}"); new=$(realpath "${3:?candidate root}"); bin=$(realpath "${4:?corresponding candidate sysupgrade}")
out="$t/matched"; mkdir -m700 "$out"; cd "$out"
mkdir -p observer/etc/rc.d
# Consumer identical to the serial-observed guest; only the transport differs.
sed 's,>/dev/console,>/dev/kmsg,' "$s/tools/release/25.12.7/guest-rc.sh" >observer/etc/rc.d/S99zz-qualify
chmod 755 observer/etc/rc.d/S99zz-qualify
# Only report names/wait channels from the isolated RAM guest. A slow control
# must not prevent the independently matched candidate from being attempted.
cat >observer/etc/rc.d/S00zz-qual-observe <<'BOOT'
#!/bin/sh
(
    for wait in 15 35 65; do
        sleep "$wait"
        {
            echo "OWRT-QUAL sampled processes"
            for d in /proc/[0-9]*; do
                [ -r "$d/comm" ] || continue
                read -r name < "$d/comm"; read -r channel < "$d/wchan"
                echo "OWRT-QUAL proc ${d##*/} $name $channel"
            done
        } >/dev/kmsg
    done
) </dev/null >/dev/null 2>&1 &
exit 0
BOOT
chmod 755 observer/etc/rc.d/S00zz-qual-observe
failed=0
b=sysupgrade-xiaomi_mi-router-ax3000t
imgs=("$t/stock.bin" "$t/old.bin" "$bin"); roots=("$t/stock" "$t/old" "$new"); labels=(stock-25.12.7 owrt-rs-v0.6.0 candidate)
# "all" remains strictly all three: the published historical failure must
# remain visible. Release jobs separately qualify the immutable .7 reference
# and candidate, not an already-published .6 image they cannot repair. Its
# complete kernel/root result lives in its dedicated diagnostic run.
case ${MATCHED_SCOPE:-all} in
  all) ids=(0 1 2);;
  release) ids=(0 2);;
  *) echo 'expected MATCHED_SCOPE=all or release' >&2; exit 2;;
esac
printf 'product\tstatus\tscope\n' >matched-verdicts.tsv
if [[ ${MATCHED_SCOPE:-all} == release ]]; then
    printf 'owrt-rs-v0.6.0\tseparately-observed-not-a-release-pass\thistorical-control\n' >>matched-verdicts.tsv
fi
for idx in "${ids[@]}"; do
    name=${labels[$idx]}; root=${roots[$idx]}; test -x "$root/sbin/init"
    tar -xOf "${imgs[$idx]}" "$b/kernel" >"$name.fit"
    test "$(fdtget "$name.fit" /images/kernel-1 compression)" = lzma
    dumpimage -T flat_dt -p 0 -o "$name.kernel.lzma" "$name.fit" >/dev/null
    xz --format=lzma -dc "$name.kernel.lzma" >"$name.Image"
    # Both original modules and all user programs belong to THIS kernel.
    # No Filogic .ko ever enters the generic armsr VM or the runner.
    for dir in "$root" "$out/observer"; do
        (cd "$dir"; sudo find . -xdev -print0 | LC_ALL=C sort -z | sudo cpio --null --quiet -o -H newc --owner=0:0)
    done >"$name.cpio"
    sha256sum "$name.fit" "$name.Image"
    if python3 "$s/tools/release/25.12.7/product-vm.py" "$name"; then verdict=pass
    else verdict=fail; failed=1; fi
    printf '%s\t%s\tfull-kernel-and-userland-in-virt\n' "$name" "$verdict" >>matched-verdicts.tsv
    rm -- "$name.cpio"
done
cat matched-verdicts.tsv
if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then cat matched-verdicts.tsv >> "$GITHUB_STEP_SUMMARY"; fi
exit "$failed"
