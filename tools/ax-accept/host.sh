#!/bin/sh
set -eu
[ "$1" = --oracle ] && [ "$(uname -sm)" = 'Linux aarch64' ] || exit 2
image=$2; dest=$3
mkdir "$dest" "$dest/root" "$dest/bin"
cp inside.sh manage.sh "$dest/"
gcc -Os -s -static request.c -o "$dest/bin/request"
cp ubusd-rs rpcd-rs httpd-rs "$dest/bin/"
cp suite/httpd-rs "$dest/bin/suite"
for pair in O-idle O-static O-direct O-version V-version H-version B-version R-version D-version N-version S-version O-version O-features V-features N-features O-features; do
 echo WINDOW "$pair"
 sudo -n env AX_READONLY_FIXTURE="${AX_READONLY_FIXTURE:-0}" ./lab/limit 12 ./lab/ns /bin/sh "$dest/manage.sh" "$image" "$PWD/$dest" "${pair#*-}" "${pair%-*}"
done
