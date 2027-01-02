#!/usr/bin/env bash
# Run transferred backend tests with the complete local patch set. Test copies
# keep Cargo's standalone lock resolution from modifying the vendored source.
#
#   bash scripts/test-pdf-backends.sh [part ...]
#
# Runs the named parts, or every part without an argument. pdf.yml has a job for each group of parts
# (scripts/test-split-jobs.py checks that they name every part once).
set -euo pipefail
parts=(hayro hayro-32-bit krilla svg linesweeper linesweeper-slow-asserts linesweeper-lint kurbo)
if [[ "$#" -eq 0 ]]; then set -- "${parts[@]}"; fi
for part; do
  known=
  for name in "${parts[@]}"; do
    if [[ "$name" == "$part" ]]; then known=1; fi
  done
  if [[ -z "$known" ]]; then
    echo "test-pdf-backends.sh: no part \"$part\"; the parts are ${parts[*]}" >&2
    exit 2
  fi
done
root=$(cd "$(dirname "$0")/.." && pwd)
# `cd` and `pwd` drop a doubled `/` (TMPDIR=/tmp/), so the path matches the manifest paths Cargo prints.
test_root=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/craft-pdf-backends.XXXXXX")" && pwd)
trap 'rm -rf "$test_root"' EXIT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
patches=()
for backend in hayro hayro-interpret hayro-syntax hayro-jbig2 hayro-cmap hayro-postscript vello_common vello_cpu kurbo skrifa; do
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
# Put the arguments that give backend $1 its patches into the array `used` of the caller.
find_patches() {
  local list config
  used=()
  list=$(patches_for "$1")
  while IFS= read -r config; do
    if [[ -n "$config" ]]; then used+=(--config "$config"); fi
  done <<<"$list"
  if [[ "${#used[@]}" -eq 0 ]]; then
    echo "test-pdf-backends.sh: cargo metadata lists none of the vendored backends for $1" >&2
    return 1
  fi
}
# Run `cargo test` for backend $1 with its patches; the other arguments follow.
test_backend() {
  local backend=$1 used
  shift
  find_patches "$backend"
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
# Build hayro-syntax without its `std` feature, which no crate of the workspace does, and fail on a function of the
# standard library that is newer than the `rust-version` in its manifest. Clippy sees only the code of the chosen
# features, so it runs without `std`, without `images` and with every feature. Its other warnings are not shown.
check_hayro_syntax() {
  local manifest="$test_root/hayro-syntax/Cargo.toml" used only_msrv=(-A warnings -D clippy::incompatible_msrv)
  find_patches hayro-syntax
  cargo build --manifest-path "$manifest" --no-default-features --features images "${used[@]}"
  cargo clippy --manifest-path "$manifest" --no-default-features --features images "${used[@]}" -- "${only_msrv[@]}"
  cargo clippy --manifest-path "$manifest" --no-default-features --features std "${used[@]}" -- "${only_msrv[@]}"
  cargo clippy --manifest-path "$manifest" --all-features "${used[@]}" -- "${only_msrv[@]}"
}
run_hayro() {
  local backend
  check_hayro_syntax
  for backend in hayro-syntax hayro-interpret hayro hayro-jbig2 hayro-cmap hayro-postscript; do
    test_backend "$backend" --lib
  done
  test_backend vello_common --lib pdfcraft_tests
  test_backend hayro-syntax --lib --features unsafe
  test_backend hayro-syntax --doc
  test_backend hayro-syntax --lib --no-default-features --features std
}
# Compile the unit tests of hayro-syntax for a target with 32-bit pointers, which has tests and values of its own. The
# tests are not run. Needs `rustup target add wasm32-unknown-unknown`.
run_hayro-32-bit() {
  local used
  find_patches hayro-syntax
  cargo check --manifest-path "$test_root/hayro-syntax/Cargo.toml" --target wasm32-unknown-unknown --tests "${used[@]}"
}
# Test the style sheet parser and the SVG parser that krilla-svg draws with.
run_svg() {
  # The copies are placed as in the repository: usvg names ../simplecss, and one of its tests reads a font in crates/.
  rm -rf "$test_root/vendor"
  mkdir -p "$test_root/vendor" "$test_root/crates/font-subset/tests/data/abel"
  cp -R "$root/vendor/simplecss" "$test_root/vendor/simplecss"
  cp -R "$root/vendor/usvg" "$test_root/vendor/usvg"
  cp "$root/crates/font-subset/tests/data/abel/Abel-Regular.ttf" "$test_root/crates/font-subset/tests/data/abel/"
  test_locked vendor/simplecss
  cargo check --manifest-path "$test_root/vendor/simplecss/Cargo.toml" --locked --no-default-features
  # The patches change the lock file of the copy, so the check with `--locked` comes first.
  cargo check --manifest-path "$test_root/vendor/usvg/Cargo.toml" --locked --no-default-features
  test_backend vendor/usvg
}
run_krilla() {
  local backend krilla_patches=()
  rm -rf "$test_root/krilla"
  cp -R "$root/vendor/krilla" "$test_root/krilla"
  # Only an example uses the dev-dependency parley, which needs the system's fontconfig, so the copy leaves it out.
  sed '/^\[dev-dependencies\.parley\]$/,/^$/d' "$root/vendor/krilla/Cargo.toml" >"$test_root/krilla/Cargo.toml"
  # The vendored backends that krilla's graph has with these features; patches_for reads the default features only.
  for backend in hayro-jbig2 hayro-syntax kurbo; do
    krilla_patches+=(--config "patch.crates-io.$backend.path=\"$test_root/$backend\"")
  done
  # gate-profiles: allow(a copy of a vendored crate, outside this workspace)
  cargo test --manifest-path "$test_root/krilla/Cargo.toml" --features pdf,rayon --lib "${krilla_patches[@]}" chunk_container::
}
run_linesweeper() {
  test_locked linesweeper --lib --test regression
  test_locked linesweeper --test paperjs pixmap_distance_counts_coverage
  test_locked linesweeper --test paperjs load_errors_are_reported
  test_locked linesweeper --lib --features generators generators::
  test_locked linesweeper --doc
  test_locked linesweeper --example visualize_op
  test_locked linesweeper --example curve_metrics --features metrics
}
# The feature checks every pair of segments on the sweep line after each step, which takes a quarter of an hour at
# opt-level 0. The dev profile keeps its debug assertions and overflow checks at every opt-level.
run_linesweeper-slow-asserts() {
  test_locked linesweeper --lib --test regression --features slow-asserts --config profile.dev.opt-level=3
}
run_linesweeper-lint() {
  cargo check --manifest-path "$test_root/linesweeper/Cargo.toml" --locked --all-targets --all-features
  # Clippy looks for clippy.toml in the folders above the manifest, so the root file's bans apply to the
  # vendored folder and not to the copy in $test_root.
  cargo clippy --manifest-path "$root/vendor/linesweeper/Cargo.toml" --locked --all-targets --all-features -- -D warnings
}
run_kurbo() {
  test_locked kurbo --all-features
}
cp -R "$root/vendor/linesweeper" "$test_root/linesweeper"
for part; do
  "run_$part"
done
