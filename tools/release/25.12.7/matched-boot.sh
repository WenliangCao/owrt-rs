#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
s=$(realpath "${1:?repository}"); t=$(realpath "${2:?qualification directory}")
mode=${MATCHED_SCOPE:-all}
case "$mode" in
    all|release) [[ $# == 4 ]]; new=$(realpath "${3:?candidate root}"); bin=$(realpath "${4:?corresponding candidate sysupgrade}") ;;
    previous-only) [[ $# == 2 && -n ${FULL_PREVIOUS_IMAGE:-} ]] ;;
    stock-only) [[ $# == 2 && -z ${FULL_PREVIOUS_IMAGE:-} ]] ;;
    *) exit 2 ;;
esac
out="$t/matched"; mkdir -m700 "$out"; cd "$out"
mkdir -p observer/etc/rc.d
# Consumer identical to the serial-observed guest; only the transport differs.
# pstore records console output, not the complete printk ring. The native
# product deliberately changes console_loglevel to 4 at S10system. Keep
# the product's setting and make only our two test receipts visible at it.
sed -e 's,>/dev/console,>/dev/kmsg,' \
    -e 's/OWRT-QUAL-PID1/<3>OWRT-QUAL-PID1/' \
    -e 's/OWRT-QUAL-RCS-AND-IPC-PASS/<3>OWRT-QUAL-RCS-AND-IPC-PASS/' \
    "$s/tools/release/25.12.7/guest-rc.sh" >observer/etc/rc.d/S99zz-qualify
if [[ ${MATCHED_CONFIG_RELOAD:-0} == 1 ]]; then
    install -m755 "$s/tools/release/arm-acceptance/config-reload-guest.sh" observer/qa-config-reload
    touch observer/qa-disposable-config-guest
    # Do not keep rcS blocked while measuring a normal post-boot trigger.
    # The independent guest observer waits for both the S99 and result markers.
    sed -i '/RCS-AND-IPC-PASS/i (sleep 3; /bin/sh /qa-config-reload) </dev/null >/dev/null 2>\&1 \&' observer/etc/rc.d/S99zz-qualify
fi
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
imgs=(); roots=(); labels=()
# Normal and four-way acceptance always include all their existing products.
# A separate historical-only preflight accepts NO candidate arguments.
if [[ $mode == stock-only ]]; then
    imgs=("$t/stock.bin"); roots=("$t/stock"); labels=(stock-25.12.7)
elif [[ $mode != previous-only ]]; then
    imgs=("$t/stock.bin" "$t/old.bin" "$bin"); roots=("$t/stock" "$t/old" "$new"); labels=(stock-25.12.7 owrt-rs-v0.6.0 candidate)
fi
# In the four-product comparison, pre-migration main must boot its OWN
# completely built kernel + matching modules + userspace, not the older
# published v0.6.0 kernel. product-check.sh already unpacked this root.
if [[ -n ${FULL_PREVIOUS_IMAGE:-} ]]; then
    [[ ${FULL_PREVIOUS_SHA:-} =~ ^[0-9a-f]{64}$ && -x $t/pre-migration-main/sbin/init ]]
    printf '%s  %s\n' "$FULL_PREVIOUS_SHA" "$FULL_PREVIOUS_IMAGE" | sha256sum --strict -c -
    imgs+=("$(realpath "$FULL_PREVIOUS_IMAGE")"); roots+=("$t/pre-migration-main"); labels+=(pre-migration-main)
fi
printf 'product\tstatus\tscope\n' >matched-verdicts.tsv
for idx in "${!imgs[@]}"; do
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
if [[ ${MATCHED_CONFIG_RELOAD:-0} == 1 ]]; then
    python3 "$s/tools/release/arm-acceptance/config-reload-result.py" "${labels[@]}" || failed=1
fi
cat matched-verdicts.tsv
if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then cat matched-verdicts.tsv >> "$GITHUB_STEP_SUMMARY"; fi
exit "$failed"
