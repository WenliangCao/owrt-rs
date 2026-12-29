#!/bin/sh
# Test-only observer appended to rc.d in the RAM guest, never in firmware.
exec </dev/null >/dev/console 2>&1
set -eu
readlink /proc/1/exe
echo "OWRT-QUAL-PID1 $(sha256sum /proc/1/exe)"
for object in system service network; do
    /bin/ubus -t 3 list "$object" | grep -Fx "$object"
done
/bin/ubus -t 3 call system board >/tmp/qual-board.json
grep -q '"release"' /tmp/qual-board.json
/bin/ubus -t 3 call service list '{"name":"network"}' >/tmp/qual-network.json
grep -q '"network"' /tmp/qual-network.json
/sbin/uci -q get 'system.@system[0].hostname'
echo 'OWRT-QUAL-RCS-AND-IPC-PASS'
