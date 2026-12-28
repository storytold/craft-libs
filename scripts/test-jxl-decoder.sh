#!/usr/bin/env bash
# Run the unit tests of the vendored JPEG XL decoder crates against each other. Test copies keep
# Cargo's standalone lock resolution from modifying the vendored source.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
test_root=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/craft-jxl-decoder.XXXXXX")" && pwd)
trap 'rm -rf "$test_root"' EXIT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
crates=(jxl-color jxl-frame jxl-render jxl-oxide)
for crate in "${crates[@]}"; do
  cp -R "$root/vendor/$crate" "$test_root/$crate"
done
# Run the unit tests of crate $1; the other arguments are the vendored crates it depends on.
test_crate() {
  local crate=$1 dependency patches=()
  shift
  for dependency in "$@"; do
    patches+=(--config "patch.crates-io.$dependency.path=\"$test_root/$dependency\"")
  done
  # gate-profiles: allow(a copy of a vendored crate, outside this workspace)
  cargo test --manifest-path "$test_root/$crate/Cargo.toml" --lib ${patches[@]+"${patches[@]}"}
}
test_crate jxl-color
test_crate jxl-frame
test_crate jxl-render jxl-color jxl-frame
test_crate jxl-oxide jxl-color jxl-frame jxl-render
