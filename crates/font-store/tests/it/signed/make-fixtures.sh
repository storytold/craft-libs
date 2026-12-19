#!/usr/bin/env bash
# Remakes the signed-record fixtures in this folder with OpenSSL 3.5 or later.
#
# Three fresh SLH-DSA-SHA2-128s test keys (ci-a, ci-b, root). Their private keys stay in this
# script's memory and are gone when it ends; only the public keys are written. Signing in the
# tests themselves would take many seconds per signature in a debug build, so they verify these.
set -euo pipefail
cd "$(dirname "$0")"

repo=storytold/craft-font-index
commit=96acbe21fe22804645b33ffeeb7e86f97a2d905a
sources=f7639737a11e7ee509a1f2d16b2b2c8bac3b0d886060de1efb26299583426143
base=1766150000

declare -A private
for name in ci-a ci-b root; do
  private[$name]=$(openssl genpkey -algorithm SLH-DSA-SHA2-128s)
  openssl pkey -pubout -out "$name.pub.pem" <<<"${private[$name]}"
done

key_id() { openssl pkey -pubin -in "$1.pub.pem" -outform DER | sha256sum | cut -d' ' -f1; }
raw_key() { openssl pkey -pubin -in "$1.pub.pem" -outform DER | tail -c 32 | base64 -w 0; }

# sign FILE KEY...: FILE.sig, an envelope with one signature by each KEY.
sign() {
  local file=$1 entries=() name sig
  shift
  for name in "$@"; do
    sig=$(openssl pkeyutl -sign -rawin -inkey <(printf '%s\n' "${private[$name]}") -in "$file" | base64 -w 0)
    entries+=("{\"alg\":\"slh-dsa-sha2-128s\",\"key\":\"$(key_id "$name")\",\"sig\":\"$sig\"}")
  done
  local IFS=,
  printf '{"format":1,"signatures":[%s]}\n' "${entries[*]}" > "$file.sig"
}

# record NAME ISSUED READER: NAME.json.
record() {
  printf '{"format":1,"repo":"%s","commit":"%s","sources_sha256":"%s","issued":%d,"reader":"%s"}\n' \
    "$repo" "$commit" "$sources" "$((base + $2))" "$3" > "$1.json"
}

record record-100 100 1.3 && sign record-100.json ci-a
record record-200 200 1.3 && sign record-200.json ci-a ci-b
record record-300 300 1.3 && sign record-300.json ci-b
record record-root 400 1.3 && sign record-root.json root
record record-reader 500 1.4 && sign record-reader.json ci-a

printf '{"format":1,"serial":2,"pin_floor":%d,"ci_signers":[[{"alg":"slh-dsa-sha2-128s","key":"%s"}]]}\n' \
  "$((base + 150))" "$(raw_key ci-b)" > index-keys.json
sign index-keys.json root
