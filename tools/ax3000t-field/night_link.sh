#!/bin/sh
set -eu
[ "${1-}" = --approved ] || exit 2
for dev in eth0 wan; do
 for key in rx_packets rx_dropped rx_errors rx_missed_errors rx_fifo_errors rx_crc_errors tx_errors tx_dropped tx_carrier_errors multicast; do
  f=/sys/class/net/$dev/statistics/$key
  if [ -r "$f" ]; then echo "$dev $key $(cat "$f")"; fi
 done
done
awk '{print "cpu"NR,"softnet",$2}' /proc/net/softnet_stat
for dev in $(iw dev | awk '/Interface/{print $2}'); do
 iw dev "$dev" info | awk '/channel /{print "radio",$2}'
 iw dev "$dev" station dump | awk '/^Station/{n++} /tx retries:/{r+=$3} /tx failed:/{f+=$3} /signal:/{if(!s||$2<s)s=$2} /connected time:/{if(!m||$3<m)m=$3} END{print "associated",n+0,r+0,f+0,s+0,m+0}'
done
ubus call network.interface.wan6 status | jsonfilter -e '@["ipv6-prefix"][*].mask'
ubus call network.interface.wan status | jsonfilter -e '@.data.leasetime'
nft list ruleset | awk '/flowtable /{t++} /flags offload/{o++} /flow add/{a++} /chain /{c++} END{print "rules",NR,t+0,o+0,a+0,c+0}'
for c in netifd odhcpd rpcd uhttpd; do for i in $(pidof "$c"); do echo "$c fd $(ls /proc/$i/fd|wc -l)"; done; done
