#!/bin/sh
# Installa minisign 2 sul runner Linux: quello di Ubuntu è vecchio e non conosce le chiavi
# SLH-DSA di `crates/update/keys`. L'hash è quello della release, verificata con la chiave
# dell'autore.
set -eu
version=2.0.1
sha256=a6e6f0eb5affcd13b730fcd04acc0537c9260ef03eee0b510af2c35255c4273d
dir=$(mktemp -d)
curl -fsSL -o "$dir/minisign.tar.gz" \
  "https://github.com/jedisct1/minisign/releases/download/$version/minisign-$version-linux.tar.gz"
echo "$sha256  $dir/minisign.tar.gz" | sha256sum -c -
tar -xzf "$dir/minisign.tar.gz" -C "$dir"
sudo install "$(find "$dir" -path "*$(uname -m)*" -name minisign -type f)" /usr/local/bin/minisign
minisign -v
