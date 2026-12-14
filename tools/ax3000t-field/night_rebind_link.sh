# Private peers controlled by the parent shell before chroot.
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] && [ "$scenario" = lease ] || exit 125
nsenter -t "$other" -n ip link add srv type bridge
new_edge() {
    ip link add trial0 type veth peer name edge netns "$other"
    if [ -f "$root/tmp/mac" ]; then
        ip link set trial0 address "$(cat "$root/tmp/mac")"
    else
        cat "$root/sys/class/net/trial0/address" >"$root/tmp/mac"
    fi
    nsenter -t "$other" -n ip link set edge master srv up
}
new_edge
(
    set -e
    for stage in stock selected; do
        while [ ! -f "$root/tmp/$stage.swap" ]; do sleep 0.2; done
        ip link del trial0
        touch "$root/tmp/$stage.deleted"
        if [ "${QUICK:-0}" = 0 ]; then
            while [ ! -f "$root/tmp/$stage.recreate" ]; do sleep 0.2; done
        fi
        new_edge
        touch "$root/tmp/$stage.created"
    done
) &
