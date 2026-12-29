#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# A build-local authenticated transaction. Never publish/retain the staging
# signer or authorize it for future updates to the product. No network access.
set -euo pipefail
apk=$(realpath "${1:?actual OpenWrt apk}"); root=$(realpath "${2:?unpacked firmware}")
payload=$(realpath "${3:?staged native payload}"); artifact=$(realpath -m "${4:?new package path}"); shift 4
[[ ${SOURCE_DATE_EPOCH:-} =~ ^[0-9]+$ && ! -e $artifact && -f $root/lib/apk/db/installed ]]
[[ $root != / && -d $root/etc/apk/keys && -d $payload ]]
sign=$(mktemp -d "$(dirname "$artifact")/.native-sign.XXXXXXXX")
trap 'rm -rf -- "$sign"' EXIT
mkdir -m 755 "$sign/keys"
(umask 077; openssl genpkey -quiet -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out "$sign/build.pem")
openssl pkey -in "$sign/build.pem" -pubout -out "$sign/keys/build.pub.pem"
# This package is a transient between local build steps, not an update feed
# artifact. No envelope compression: apk's persisted S field represents the
# actual external file size independently of signer bytes. The shipped
# SquashFS uses the same normal release XZ compression as before.
sudo env "SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH" "$apk" mkpkg --compression none \
     --files "$payload" --output "$artifact" --sign "$sign/build.pem" "$@"
# Just as in upstream include/rootfs.mk, keep builder logs outside the image.
sudo unshare --net -- env "SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH" "$apk" add --no-logfile \
     --no-network --no-scripts --no-cache --root "$root" --keys-dir "$sign/keys" \
     --repositories-file /dev/null --arch aarch64_cortex-a53 "$artifact"
