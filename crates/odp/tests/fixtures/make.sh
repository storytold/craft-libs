#!/usr/bin/env bash
# Remakes harbour.odp and harbour.fodp: source.fodp, written by hand for these tests, opened and
# saved by LibreOffice Impress. SOFFICE names its program when it is not on the PATH.
set -euo pipefail
cd "$(dirname "$0")"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp source.fodp "$work/harbour-source.fodp"
# A fresh profile, so that no name or setting of yours gets into the files.
convert() {
  "${SOFFICE:-soffice}" "-env:UserInstallation=file://$work/profile" --headless \
    --convert-to "$1" --outdir "$work/$2" "$work/harbour-source.fodp"
}
convert odp:impress8 odp
convert "fodp:OpenDocument Presentation Flat XML" fodp
cp "$work/odp/harbour-source.odp" harbour.odp
cp "$work/fodp/harbour-source.fodp" harbour.fodp
