#!/usr/bin/env bash
# Fetch the Opus RFC 8251 conformance vectors (opus_testvectors-rfc8251, 75 MB) into DIR
# (default target/fixtures/opus/vectors), checked against their SHA-256. craft-audio's Opus
# conformance test reads them from there; they are test data, never committed.
#
# The archive is fetched in parallel byte ranges, and a range whose connection slows to a crawl is
# dropped and fetched again: opus-codec.org throttles some connections to a few KB/s. The ranges
# that opus-codec.org does not serve come from Xiph.Org's release directory, which has the same file.
set -euo pipefail

URLS=(
    https://opus-codec.org/static/testvectors/opus_testvectors-rfc8251.tar.gz
    https://downloads.xiph.org/releases/opus/opus_testvectors-rfc8251.tar.gz
)
SIZE=74624664
SHA256=6b26a22f9ba87b2b836906a9bb7afec5f8e54d49553b1200382520ee6fedfa55
DEST=${1:-target/fixtures/opus/vectors}

if [[ -f "$DEST/testvector01.bit" && -f "$DEST/testvector12m.dec" ]]; then
    echo "Opus vectors already in $DEST"
    exit 0
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Small ranges, eight at a time: a range whose connection drops below 50 KB/s for 15 s is
# abandoned and fetched again, which costs little for a 2 MB range.
chunk=2000000
missing() { # prints "RANGE PART" for each range that is not there in full
    local start end part have i=0
    for ((start = 0; start < SIZE; start += chunk)); do
        end=$((start + chunk < SIZE ? start + chunk - 1 : SIZE - 1))
        part=$(printf '%s/part.%04d' "$tmp" "$i")
        have=0
        [[ ! -f "$part" ]] || have=$(wc -c < "$part")
        ((have == end - start + 1)) || echo "$start-$end $part"
        i=$((i + 1))
    done
}
# The waits between the tries of a range double from 1 s, about a minute in all. After a range that
# still fails, a source that has served none in this pass is asked for no other one. The next source
# gets the ranges that are missing.
fetch() { # fetch RANGE PART
    if [[ -e "$FAILED" && ! -e "$SERVED" ]]; then
        echo "$1 $2" >> "$SKIPPED"
        return 0
    fi
    curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 10 \
        --retry 6 --retry-max-time 180 --retry-all-errors --speed-limit 50000 --speed-time 15 \
        -r "$1" -o "$2" "$URL" && : > "$SERVED" || : > "$FAILED"
}
check() {
    if command -v sha256sum > /dev/null; then
        sha256sum -c -
    else
        shasum -a 256 -c -
    fi
}
export -f fetch
export URL FAILED="$tmp/failed" SERVED="$tmp/served" SKIPPED="$tmp/skipped"
# The second source comes twice in a row: when ranges of both together are not the archive, it gets
# all of them next.
for URL in "${URLS[0]}" "${URLS[1]}" "${URLS[1]}" "${URLS[0]}"; do
    rm -f "$FAILED" "$SERVED" "$SKIPPED"
    missing | xargs -P 8 -n 2 bash -c 'fetch "$0" "$1"' || true
    # A range that was still on its way at the first failure has arrived: the source works.
    if [[ -e "$SERVED" && -e "$SKIPPED" ]]; then
        xargs -P 8 -n 2 bash -c 'fetch "$0" "$1"' < "$SKIPPED" || true
    fi
    if [[ -n "$(missing)" ]]; then
        echo "Did not get the whole archive from $URL" >&2
        continue
    fi
    cat "$tmp"/part.* > "$tmp/vectors.tar.gz"
    if echo "$SHA256  $tmp/vectors.tar.gz" | check; then
        mkdir -p "$DEST"
        tar xzf "$tmp/vectors.tar.gz" -C "$DEST" --strip-components=1
        echo "Opus vectors in $DEST"
        exit 0
    fi
    echo "The archive's SHA-256 does not match after $URL" >&2
    rm -f "$tmp"/part.*
done
echo "Could not fetch the Opus vectors" >&2
exit 1
