#!/usr/bin/env bash
# rustdoc for one part of the workspace: `RUSTDOC=<this file> DOCS_PART=<1..DOCS_PARTS> DOCS_PARTS=<count> cargo doc
# --workspace` documents the crates of that part and passes over the others.
#
# Every part selects the whole workspace, so each crate has the features that it has in a single `cargo doc --workspace`,
# and its links resolve against the same crates. With a list of `-p` options, cargo would turn on only the features that
# the listed crates ask for. A checksum of the crate's name chooses its part, so a new crate needs no entry anywhere.
# scripts/test-split-jobs.py checks that docs.yml runs every part.
set -euo pipefail
name=
previous=
for argument; do
  if [[ "$previous" == --crate-name ]]; then name=$argument; fi
  previous=$argument
done
# cargo also asks rustdoc for its version, without a crate.
if [[ -n "$name" ]]; then
  number='^[1-9][0-9]?$'
  if [[ ! "${DOCS_PART-}" =~ $number || ! "${DOCS_PARTS-}" =~ $number ]] || ((DOCS_PART > DOCS_PARTS)); then
    echo "ci-docs-part.sh: there is no part \"${DOCS_PART-}\" of \"${DOCS_PARTS-}\"" >&2
    exit 2
  fi
  sum=$(printf %s "$name" | cksum)
  if ((${sum%% *} % DOCS_PARTS != DOCS_PART - 1)); then exit 0; fi
fi
exec rustdoc "$@"
