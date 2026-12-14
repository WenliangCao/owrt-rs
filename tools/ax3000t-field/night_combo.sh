#!/bin/sh
set -eu
[ "$$" = 2 ] && [ "${OWRT_BENCH_NAMESPACE-}" = 1 ] || exit 125
if [ "$1" = prepare ]; then
    [ "$(awk 'NR>2 {print $1}' /proc/net/dev)" = lo: ] || exit 125
    root=$PWD/lab/root
    mount -t tmpfs -o size=160m tmpfs "$root"
    cp -a "$2/." "$root/"
    cp -a --no-preserve=ownership "$3/." "$root/"
    cp "$0" "$root/combo"
    mkdir -p "$root/tmp/run/ubus" "$root/etc/config" "$root/www/trial"
    mount --bind /proc "$root/proc"
    mount -t sysfs -o ro sysfs "$root/sys"
    mount -t tmpfs -o mode=0755 tmpfs "$root/dev"
    for n in null zero random urandom; do touch "$root/dev/$n"; mount --bind /dev/$n "$root/dev/$n"; done
    mkfifo "$root/dev/mock"; exec 3<>"$root/dev/mock"; mount --bind "$root/dev/mock" "$root/proc/kmsg"
    cd "$root"; exec chroot . /bin/sh /combo inside
fi
[ "$1" = inside ] && [ -p /proc/kmsg ] && [ "$(awk 'NR>2 {print $1}' /proc/net/dev)" = lo: ] || exit 125
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
ip link set lo up
cd /tmp
printf "config sample 'one'\n option port '8080'\n" >/etc/config/trial
printf 'hello\n' >/www/trial/small
dd if=/dev/urandom of=/www/trial/big bs=1024 count=1024 2>/dev/null
ubusd & b=$!
sleep 1
mkdir -p /tmp/initd /tmp/lock /dev/pts /dev/shm
procd -I /tmp/initd >/tmp/procd.log 2>&1 & supervisor=$!
rpcd & r=$!
uhttpd -f -h /www -p 127.0.0.1:8080 -u /ubus & h=$!
sleep 1
sha256sum /proc/$supervisor/exe /proc/$b/exe /proc/$r/exe /proc/$h/exe /sbin/uci
files='/sbin/validate_data /sbin/kmodloader /usr/libexec/cgi-io /bin/uclient-fetch /sbin/ujail /usr/bin/fwtool'
sha256sum $files >before
probe() {
    echo "STEP $1"
    sha256sum $files
    [ "$(uci get trial.one.port)" = 8080 ]
    validate_data port 8080
    if validate_data port invalid; then exit 9; fi
    for name in insmod rmmod modprobe lsmod modinfo; do [ "$(readlink /sbin/$name)" = /sbin/kmodloader ]; done
    lsmod >modules
    if modinfo nonexistent_trial >info 2>&1; then exit 10; fi
    for name in cgi-upload cgi-download cgi-exec cgi-backup; do
        rc=0; REQUEST_METHOD=GET /www/cgi-bin/$name </dev/null >result 2>&1 || rc=$?
        echo "CGI $name $rc $(sha256sum result | cut -d' ' -f1)"
    done
    for name in wget uclient-fetch; do
        for f in small big; do
            "$name" -q -O result http://127.0.0.1:8080/trial/$f
            cmp result /www/trial/$f
        done
    done
    printf 'synthetic' >image; printf '{"test":true}' >meta
    fwtool -I meta image; fwtool -i result image; cmp meta result
    sha256sum image
    ubus call luci getVersion | grep -q revision
    case "$1" in initial|fwtool-on|ujail-off|fwtool-off)
        dd if=/www/trial/big of=partial bs=1024 count=300 2>/dev/null
        rc=0; wget -q -c -O partial http://127.0.0.1:8080/trial/big || rc=$?
        echo "RESUME $rc $(wc -c <partial)"; cmp partial /www/trial/big
        rm -f /tmp/procd-ready
        ubus call service set '{"name":"launch","instances":{"lab":{"command":["/bin/sh","-c","if [ $$ = 1 ]; then echo service >/out/procd-ready; fi"],"jail":{"name":"procd-lab","procfs":true,"requirejail":true,"mount":{"/tmp:/out":"1"}}}}}'
        sleep 1
        ubus call service delete '{"name":"launch"}'
        [ "$(cat /tmp/procd-ready)" = service ] || { tail -8 /tmp/procd.log; exit 14; }
        echo SUPERVISED;;
    esac
    echo OK
}
probe initial
for name in validation kmodloader cgi-io uclient ujail fwtool; do
    owrt-select-"$name" native
    probe "$name-on"
done
for name in validation cgi-io ujail kmodloader uclient fwtool; do
    owrt-select-"$name" stock
    probe "$name-off"
done
sha256sum -c before
echo RESTORED
