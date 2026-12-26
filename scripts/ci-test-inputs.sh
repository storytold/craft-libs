#!/usr/bin/env bash
# The test inputs the Workspace gate and the nightly full run fetch before their tests: the
# PhotoCraft test corpora (PSD, PSD tools, ATN, EXR, HEIF, PngSuite) at a pinned PhotoCraft commit,
# and the licensed PDF test fonts. Exports CRAFT_PSD_CORPUS and CRAFT_PDF_TEST_FONT_DIR through
# $GITHUB_ENV. Run from the repository root.
#
# A corpus already in .test-inputs/photocraft/corpus (restored from the CI cache, which is keyed on
# this file and crates/pdf/tests/fonts.json) is used as it is, without the PhotoCraft checkout and
# its xtask build. The same cache holds the fonts, in .test-inputs/pdf-test-fonts. The fetch script
# checks each one against its pinned hash and downloads only a file that is missing or different.
set -euo pipefail

# The PhotoCraft commit whose `cargo xtask corpus` pins the corpora. Changing it changes this file,
# which starts a new corpus cache entry.
photocraft=74330157cb601573ae4523a95bb9132822fc3918
fetcher=.test-inputs/photocraft
fonts=.test-inputs/pdf-test-fonts

if [[ -z "$(ls -A "$fetcher/corpus" 2>/dev/null)" ]]; then
  rm -rf "$fetcher"
  mkdir -p "$fetcher"
  git -C "$fetcher" init --quiet
  git -C "$fetcher" remote add origin https://github.com/storytold/PhotoCraft.git
  # The xtask checks each corpus against its manifest and keeps the ones it already has, so another
  # attempt downloads only what is missing. Its own downloads wait 7 s in all before they fail.
  checked_out=
  fetch_corpora() {
    if [[ -z "$checked_out" ]]; then
      git -C "$fetcher" fetch --quiet --depth=1 origin "$photocraft" || return 1
      git -C "$fetcher" checkout --quiet --detach FETCH_HEAD || return 1
      checked_out=1
    fi
    (cd "$fetcher" && cargo xtask corpus --psd --psd-tools --atn --exr --heif --pngsuite)
  }
  for wait in 15 30 60 0; do
    if fetch_corpora; then break; fi
    if ((wait == 0)); then
      echo "Could not fetch the PhotoCraft corpora" >&2
      exit 1
    fi
    echo "Fetching the PhotoCraft corpora failed; trying again in $wait s"
    sleep "$wait"
  done
fi
mkdir -p corpus
cp -a "$fetcher/corpus/." corpus/

python scripts/test-fetch-pdf-test-fonts.py
mkdir -p "$fonts" "$RUNNER_TEMP/craft-pdf-test-fonts"
cp -a "$fonts/." "$RUNNER_TEMP/craft-pdf-test-fonts/"
python scripts/fetch-pdf-test-fonts.py "$RUNNER_TEMP/craft-pdf-test-fonts"
cp -a "$RUNNER_TEMP/craft-pdf-test-fonts/." "$fonts/"

printf 'CRAFT_PSD_CORPUS=%s\n' "$GITHUB_WORKSPACE/$fetcher/corpus" >> "$GITHUB_ENV"
printf 'CRAFT_PDF_TEST_FONT_DIR=%s\n' "$RUNNER_TEMP/craft-pdf-test-fonts" >> "$GITHUB_ENV"
