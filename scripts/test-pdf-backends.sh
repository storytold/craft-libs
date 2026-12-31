#!/usr/bin/env bash
# Run transferred backend tests with the complete local patch set. Test copies
# keep Cargo's standalone lock resolution from modifying the vendored source.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
# `cd` and `pwd` drop a doubled `/` (TMPDIR=/tmp/), so the path matches the manifest paths Cargo prints.
test_root=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/craft-pdf-backends.XXXXXX")" && pwd)
trap 'rm -rf "$test_root"' EXIT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
patches=()
for backend in hayro hayro-interpret hayro-syntax hayro-jbig2 hayro-cmap hayro-postscript vello_common vello_cpu kurbo; do
  cp -R "$root/vendor/$backend" "$test_root/$backend"
  patches+=(--config "patch.crates-io.$backend.path=\"$test_root/$backend\"")
done
# The patches of the backends in one backend's resolved crate graph, one `--config` value a line.
# Cargo warns about a patch the graph does not use, so each test run gets only these.
patches_for() {
  cargo metadata --format-version 1 --manifest-path "$test_root/$1/Cargo.toml" "${patches[@]}" 2>"$test_root/metadata.log" \
    | python3 -c '
import json, sys
test_root = sys.argv[1]
for package in json.load(sys.stdin)["packages"]:
    name = package["name"]
    if package["source"] is None and package["manifest_path"] == test_root + "/" + name + "/Cargo.toml":
        print("patch.crates-io." + name + ".path=\"" + test_root + "/" + name + "\"")
' "$test_root" || { cat "$test_root/metadata.log" >&2; return 1; }
}
# Run `cargo test` for backend $1 with its patches; the other arguments follow.
test_backend() {
  local backend=$1 list config used=()
  shift
  list=$(patches_for "$backend")
  while IFS= read -r config; do
    if [[ -n "$config" ]]; then used+=(--config "$config"); fi
  done <<<"$list"
  if [[ "${#used[@]}" -eq 0 ]]; then
    echo "test-pdf-backends.sh: cargo metadata lists none of the vendored backends for $backend" >&2
    return 1
  fi
  # gate-profiles: allow(a copy of a vendored crate, outside this workspace)
  cargo test --manifest-path "$test_root/$backend/Cargo.toml" "$@" "${used[@]}"
}
# Run `cargo test` for copy $1 with its own lock file; the other arguments follow.
test_locked() {
  local copy=$1
  shift
  # gate-profiles: allow(a copy of a vendored crate, outside this workspace)
  cargo test --manifest-path "$test_root/$copy/Cargo.toml" --locked "$@"
}
for backend in hayro-syntax hayro-interpret hayro hayro-jbig2 hayro-cmap hayro-postscript; do
  test_backend "$backend" --lib
done
test_backend vello_common --lib pdfcraft_tests
test_backend hayro-syntax --lib --features unsafe
test_backend hayro-syntax --doc
test_backend hayro-syntax --lib --no-default-features --features std
cp -R "$root/vendor/krilla" "$test_root/krilla"
# Only an example uses the dev-dependency parley, which needs the system's fontconfig, so the copy leaves it out.
sed '/^\[dev-dependencies\.parley\]$/,/^$/d' "$root/vendor/krilla/Cargo.toml" >"$test_root/krilla/Cargo.toml"
# The vendored backends that krilla's graph has with these features; patches_for reads the default features only.
krilla_patches=()
for backend in hayro-jbig2 hayro-syntax kurbo; do
  krilla_patches+=(--config "patch.crates-io.$backend.path=\"$test_root/$backend\"")
done
# gate-profiles: allow(a copy of a vendored crate, outside this workspace)
cargo test --manifest-path "$test_root/krilla/Cargo.toml" --features pdf,rayon --lib "${krilla_patches[@]}" chunk_container::
cp -R "$root/vendor/linesweeper" "$test_root/linesweeper"
test_locked linesweeper --lib --test regression
test_locked linesweeper --lib --test regression --features slow-asserts
test_locked linesweeper --test paperjs pixmap_distance_counts_coverage
test_locked linesweeper --test paperjs load_errors_are_reported
test_locked linesweeper --lib --features generators generators::
test_locked linesweeper --doc
test_locked kurbo --all-features
test_locked linesweeper --example visualize_op
test_locked linesweeper --example curve_metrics --features metrics
cargo check --manifest-path "$test_root/linesweeper/Cargo.toml" --locked --all-targets --all-features
# Clippy looks for clippy.toml in the folders above the manifest, so the root file's bans apply to the
# vendored folder and not to the copy in $test_root.
cargo clippy --manifest-path "$root/vendor/linesweeper/Cargo.toml" --locked --all-targets --all-features -- -D warnings
