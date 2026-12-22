#!/bin/sh
# Firma un file con minisign 2 (vedi minisign.sh; MINISIGN_KEY: il testo della chiave; MINISIGN_PASSWORD) e controlla
# che la firma valga per una delle chiavi pubbliche della cartella, cioè per l'editor.
#
#   sh packaging/release/sign.sh dist/latest.json crates/update/keys
set -eu
file=$1
keys=$2
secret=$(mktemp)
trap 'rm -f "$secret"' EXIT
printf '%s\n' "$MINISIGN_KEY" > "$secret"
printf '%s\n' "$MINISIGN_PASSWORD" | minisign -S -s "$secret" -x "$file.minisig" -m "$file"
for key in "$keys"/*.pub; do
  if minisign -V -q -p "$key" -x "$file.minisig" -m "$file"; then
    echo "Firma valida: $key"
    exit 0
  fi
done
echo "La firma non vale per nessuna chiave di $keys" >&2
exit 1
