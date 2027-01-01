#!/usr/bin/env bash
# The Workspace gate's test steps (.github/workflows/workspace.yml), one per argument:
#
#   run      one leg builds and runs every test: the Linux leg when the selection reaches no
#            replay-audit crate
#   archive  the Linux build job (gate.yml `archive-command`) builds once and writes one nextest
#            archive per shard: shards 1 to $plain_legs the same archive of every selected test
#            outside the replay audit's crates, then one of the audit crates, one of the
#            default-feature crates and one of craft-image-codecs without TIFF
#   shard    a Linux shard leg runs its archive ($GATE_SHARD): shards 1 to $plain_legs each run one
#            nextest hash partition of it, and the audit crates' shard runs it plainly, then again
#            with the audit on
#   shards   prints how many Linux shard legs the selection needs (gate.yml `test-shards`): 0 when
#            it reaches no replay-audit crate, as the Linux leg then runs `run`
#   doctest  the doctests, in the Linux build job after the archives (`after-archive-command`)
#   platform-archive  the macOS and Windows build jobs build once and write one nextest archive of
#            every selected test, which all of that system's shard legs run
#   platform-rest     the same build job after its archive: the doctests, then the default-feature
#            crates and craft-image-codecs without TIFF, whose builds are short
#   platform-shard    a macOS or Windows shard leg runs its hash partition ($GATE_SHARD of
#            $GATE_SHARDS) of the archive
#   audit    prints whether the selection reaches a replay-audit crate (`true` or `false`)
#   codecs   prints whether the selection reaches craft-image-codecs (`true` or `false`)
#   full     the nightly run: every test, at the full sweep and proptest counts nightly.yml leaves set
#   profile  prints the hash of the profile overrides, which names the cache entry of the Linux legs
#
# CRAFT_TESTS (all, some, none) and CRAFT_TEST_FILTER are the platforms job's selection;
# CRAFT_TEST_SKIP is its list of members whose tests do not run.
# CRAFT_CACHE_UNITS, set only in a job that saves the dependency cache, is the file in which every
# build records the units it used (see `recorded`).
set -euo pipefail

# Every build passes the same profile overrides, so the steps of one leg share their build and
# match local `tools/cl` builds (.config/cargo-dev.toml); .config/cargo-ci.toml adds the gate's own.
config=(--config .config/cargo-dev.toml --config .config/cargo-ci.toml)
# Every test once, with every feature. Examples are not built, except the two whose tests run;
# clippy in the lint leg covers the rest. Every build is the whole workspace's: the filter narrows
# only what runs.
all_features=(--workspace --all-features --locked --profile ci "${config[@]}")
targets=(--lib --bins --tests)
examples=(-p craft-aep -p craft-video --example stubicc --example h264_h264enc_bench)
# The crates whose tests check behavior with a feature off, which an all-features build cannot reach.
# craft-raster3d's default build is serial, and craft-zip's leaves Zstandard out. craft-text is not
# here: its tests all need features, and its craft-ui dev-dependency would build the whole UI stack a
# second time with default features.
default_features=(-p craft-image-codecs -p craft-raster3d -p craft-zip --locked --profile ci "${config[@]}")
# craft-image-codecs with every default codec except TIFF, for the tests of a build that leaves TIFF
# out. scripts/test-workspace-tests.py checks this list against the crate's `default` feature.
no_tiff=(-p craft-image-codecs --no-default-features --features dds,dicom,dpx,exr,fits,iff,jp2,jpegls,jxl-encode,pnm,tga,webp,xpm
  --locked --profile ci "${config[@]}")
# The replay audit (craft-libs#2336): these crates' tests again, with every memoized view that would
# replay also run for real and compared with its replay.
audit_packages=(craft-ui-contract craft-ui-contract-tests craft-ui-widgets craft-ui-panels craft-ui-patterns craft-ui-shell craft-ui-gallery
  craft-menu)
audit_crates=$(printf ' | package(%s)' "${audit_packages[@]}")
audit_crates=${audit_crates:3}
filter=${CRAFT_TEST_FILTER:-all()}
# Every selected test outside the audit crates runs in one of the first `plain_legs` shards, split by
# nextest's hash partition, which puts each test in exactly one of them. The audit crates' shard
# runs their tests plainly and then with the audit on; the last two run the default-feature crates
# and craft-image-codecs without TIFF.
plain_legs=2
audit_shard=$((plain_legs + 1))
default_shard=$((plain_legs + 2))
no_tiff_shard=$((plain_legs + 3))
plain_filter="($filter) & !($audit_crates)"
audit_filter="($filter) & ($audit_crates)"
# Every step runs its tests through this script, which lists those that passed but said that they skip
# something, and fails when one of them misses what the job provides.
run_tests=(python scripts/early-tests.py cargo nextest run)

reaches_audit() {
  case "${CRAFT_TESTS:-all}" in
    none) echo false ;;
    all) echo true ;;
    *)
      local reached=false package
      for package in "${audit_packages[@]}"; do
        if [[ " ${CRAFT_TEST_SKIP:-} " != *" $package "* ]]; then reached=true; fi
      done
      echo "$reached"
      ;;
  esac
}

reaches_codecs() {
  case "${CRAFT_TESTS:-all}" in
    none) echo false ;;
    all) echo true ;;
    *)
      if [[ " ${CRAFT_TEST_SKIP:-} " == *" craft-image-codecs "* ]]; then
        echo false
      else
        echo true
      fi
      ;;
  esac
}

# Runs a cargo command that builds. In a job that saves the dependency cache, Cargo's JSON messages,
# one for each unit the build compiled or found fresh, are added to the file $CRAFT_CACHE_UNITS; the
# gate's cache-trim then removes every other unit before the save. Without the record the builds of
# older Cargo.lock files stay in the entry, which grew from 4 to 12 GB in a day. Diagnostics still go
# to stderr, and every other line of the output passes through.
recorded() {
  if [[ -z "${CRAFT_CACHE_UNITS:-}" ]]; then
    "$@"
    return
  fi
  local format=--message-format
  if [[ " $* " = *" nextest "* ]]; then format=--cargo-message-format; fi
  "$@" "$format" json-render-diagnostics |
    LC_ALL=C awk '/^[{]"reason":/ { print >> ENVIRON["CRAFT_CACHE_UNITS"]; next } { print; fflush() }'
}

doctests() {
  # Whole-workspace: `cargo test -p <selected>` would resolve features over the selected crates
  # only and rebuild the dependencies whose features differ.
  recorded cargo test --workspace --doc --all-features --locked "${config[@]}"
}

# What needs the build directory after the all-features tests: the doctests, and the crates whose
# tests check behavior with a feature off.
rest() {
  doctests
  recorded "${run_tests[@]}" "${default_features[@]}" -E "$filter" --no-tests=warn "${targets[@]}"
  if [[ "${CRAFT_IMAGE_CODECS:-}" != false ]]; then
    recorded "${run_tests[@]}" "${no_tiff[@]}" -E "$filter" --no-tests=warn "${targets[@]}"
  fi
}

case "${1:-}" in
  run)
    if [[ "${CRAFT_TESTS:-all}" = none ]]; then
      echo "No crate changed: no tests to run."
      exit 0
    fi
    recorded "${run_tests[@]}" "${all_features[@]}" -E "$filter" --no-tests=warn "${targets[@]}"
    recorded "${run_tests[@]}" "${examples[@]}" --all-features --locked --profile ci "${config[@]}" -E "$filter" --no-tests=warn
    rest
    ;;
  platform-archive)
    # The examples' two packages join the one build here, so their tests are in the archive.
    recorded cargo nextest archive "${all_features[@]}" "${targets[@]}" --example stubicc --example h264_h264enc_bench \
      -E "$filter" --archive-file "$NEXTEST_ARCHIVE_FILE"
    ;;
  platform-rest)
    rest
    ;;
  platform-shard)
    if ! [[ "${GATE_SHARD:-}" =~ ^[1-9][0-9]*$ && "${GATE_SHARDS:-}" =~ ^[1-9][0-9]*$ ]] || ((GATE_SHARD > GATE_SHARDS)); then
      echo "unknown shard: '${GATE_SHARD:-}' of '${GATE_SHARDS:-}'" >&2
      exit 2
    fi
    if [[ "${RUNNER_OS:-}" = Windows ]]; then
      # The printer tests can be in any partition.
      # shellcheck disable=SC2016 # $ErrorActionPreference is PowerShell's
      powershell.exe -NoProfile -Command '$ErrorActionPreference = "Stop"; Start-Service Spooler; Add-PrinterDriver -Name "Generic / Text Only"'
    fi
    "${run_tests[@]}" --archive-file "$NEXTEST_ARCHIVE_FILE" --workspace-remap . --profile ci --no-tests=warn \
      --partition "hash:$GATE_SHARD/$GATE_SHARDS"
    ;;
  archive)
    for shard in $(seq 1 "$default_shard"); do mkdir -p "$NEXTEST_ARCHIVE_DIR/$shard"; done
    # The examples' two packages join the one build here, so their tests are in the plain archive.
    recorded cargo nextest archive "${all_features[@]}" "${targets[@]}" --example stubicc --example h264_h264enc_bench \
      -E "$plain_filter" --archive-file "$NEXTEST_ARCHIVE_DIR/1/$NEXTEST_ARCHIVE_NAME"
    # Every plain shard gets the same archive and runs its own partition of it.
    for shard in $(seq 2 "$plain_legs"); do
      ln "$NEXTEST_ARCHIVE_DIR/1/$NEXTEST_ARCHIVE_NAME" "$NEXTEST_ARCHIVE_DIR/$shard/$NEXTEST_ARCHIVE_NAME"
    done
    # The same build, so nothing compiles again; only the audit crates' binaries.
    recorded cargo nextest archive "${all_features[@]}" "${targets[@]}" --example stubicc --example h264_h264enc_bench \
      -E "$audit_filter" --archive-file "$NEXTEST_ARCHIVE_DIR/$audit_shard/$NEXTEST_ARCHIVE_NAME"
    recorded cargo nextest archive "${default_features[@]}" "${targets[@]}" \
      -E "$filter" --archive-file "$NEXTEST_ARCHIVE_DIR/$default_shard/$NEXTEST_ARCHIVE_NAME"
    if [[ "${CRAFT_IMAGE_CODECS:-}" != false ]]; then
      mkdir -p "$NEXTEST_ARCHIVE_DIR/$no_tiff_shard"
      recorded cargo nextest archive "${no_tiff[@]}" "${targets[@]}" \
        -E "$filter" --archive-file "$NEXTEST_ARCHIVE_DIR/$no_tiff_shard/$NEXTEST_ARCHIVE_NAME"
    fi
    ;;
  shard)
    run=("${run_tests[@]}" --archive-file "$NEXTEST_ARCHIVE_FILE" --workspace-remap . --profile ci --no-tests=warn)
    shard=${GATE_SHARD:-}
    if [[ "$shard" =~ ^[1-9][0-9]*$ ]] && [[ "$shard" -le "$plain_legs" ]]; then
      "${run[@]}" --partition "hash:$shard/$plain_legs"
    elif [[ "$shard" = "$audit_shard" ]]; then
      "${run[@]}"
      CRAFT_UI_AUDIT_REPLAY=1 "${run[@]}" -E "$audit_crates"
    elif [[ "$shard" = "$default_shard" ]] || [[ "$shard" = "$no_tiff_shard" ]]; then
      "${run[@]}"
    else
      echo "unknown shard: '$shard'" >&2
      exit 2
    fi
    ;;
  shards)
    if [[ "$(reaches_audit)" != true ]]; then
      echo 0
    elif [[ "$(reaches_codecs)" = true ]]; then
      echo "$no_tiff_shard"
    else
      echo "$default_shard"
    fi
    ;;
  doctest)
    doctests
    ;;
  audit)
    reaches_audit
    ;;
  codecs)
    reaches_codecs
    ;;
  full)
    # One build, the same as that of `archive`, whose cache entry the nightly run restores.
    recorded "${run_tests[@]}" "${all_features[@]}" --no-tests=warn "${targets[@]}" --example stubicc --example h264_h264enc_bench
    ;;
  profile)
    cat .config/cargo-dev.toml .config/cargo-ci.toml | sha256sum | cut -c1-12
    ;;
  *)
    echo "usage: $0 run|archive|shard|shards|doctest|platform-archive|platform-rest|platform-shard|audit|codecs|full|profile" >&2
    exit 2
    ;;
esac
