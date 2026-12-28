#!/bin/sh
# Packs the hand-written files in `package` with 7-Zip (7zz):
# - solid.sbsar: one LZMA2 block that holds every file, and a packed archive header
# - separate.sbsar: an LZMA block for each file, a stored block for the compiled graphs, and a plain archive header
set -eu
cd "$(dirname "$0")/package"
rm -f ../solid.sbsar ../separate.sbsar
common="-t7z -mtm- -mtc- -mta- -mtr-"
7zz a $common -m0=LZMA2 -ms=on ../solid.sbsar assemblies resources
7zz a $common -m0=LZMA -ms=off -mhc=off '-xr!*.sbsasm' ../separate.sbsar assemblies resources
7zz a $common -mx=0 -mhc=off ../separate.sbsar assemblies/content/0000/bricks.sbsasm
