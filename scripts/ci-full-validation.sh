#!/usr/bin/env bash
# One runtime feature configuration of the workspace, with docs and ordinary example linking, without fuzz caps.
# Usage: ci-full-validation.sh default|all-features
# The workflow runs each configuration in its own job: the target directories of both do not fit on one Linux runner.
set -euo pipefail
configuration="${1:-}"
if [[ "$configuration" != default && "$configuration" != all-features ]]; then
  echo "usage: ci-full-validation.sh default|all-features" >&2
  exit 2
fi
unset PROPTEST_CASES
export CRAFT_HOSTILE_DIVISOR=1
if [[ "${RUNNER_OS:-}" = Windows ]]; then
  powershell.exe -NoProfile -Command '$ErrorActionPreference = "Stop"; Start-Service Spooler; Add-PrinterDriver -Name "Generic / Text Only"'
fi
# cargo test includes docs and ordinary example linking, as required by AGENTS.md.
if [[ "$configuration" = default ]]; then
  # Windows cannot spawn one rustfmt command with every workspace target (#2200).
  if [[ "${RUNNER_OS:-}" = Windows ]]; then
    python scripts/ci-format-workspace.py
  else
    cargo fmt --check
  fi
  cargo clippy --workspace --all-targets --locked -- -D warnings
  # gate-profiles: allow(full validation runs the plain pre-merge command, docs/full-validation.md)
  cargo test --workspace --locked
else
  cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
  # gate-profiles: allow(full validation runs the plain pre-merge command, docs/full-validation.md)
  cargo test --workspace --all-features --locked
fi
