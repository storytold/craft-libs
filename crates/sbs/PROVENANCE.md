# Sources of the compiled package reader

Every fact about the format in `src/sbsar.rs` and `src/sevenz.rs` can be checked in the public documents and public files
listed here. The compiled graphs (`.sbsasm`) are not decoded.

## Archive

| Fact | Source |
|---|---|
| Signature, start header, packed and plain headers, folders, file list, number encoding | `DOC/7zFormat.txt` of the [LZMA SDK](https://www.7-zip.org/sdk.html), public domain |
| LZMA and LZMA2 decoding | [lzma-rust2 0.23.0](https://crates.io/crates/lzma-rust2/0.23.0), used unmodified |

`tests/data/generate.sh` packs the test archives with 7-Zip 26.06, which runs as a separate program. The files that it
packs were written for the tests.

## Description

| Fact | Source |
|---|---|
| Members of the package, graph, input, output and preset | [`sbsarchive`](https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsarchive.html) and [`sbsargraph`](https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsargraph.html) class reference |
| Members of the user interface elements, and which widget uses which | [`sbsargui`](https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsargui.html) and [`sbsarguiwidgets`](https://adobedocs.github.io/substance-automation-toolkit/pysbs/sbsarchive/sbsarguiwidgets.html) class reference |
| File layout, element and attribute spelling, type numbers | the public packages below |

The class reference names the graph's description, user data, physical size and library visibility, the input's state and
the angle's unit, but none of the packages below has them. The reader looks for them under the reference's names,
without regard to letter case.

## Packages

The spelling and the type numbers were read from 77 compiled packages of
[ambientCG](https://ambientcg.com/list?type=substance), which are under
[CC0 1.0](https://docs.ambientcg.com/license/). They were downloaded on 2026-12-27 and are not in this repository. These
three show every type number and control that the reader names:

| File | Bytes | SHA-256 | Shows |
|---|---|---|---|
| [`RoadLinesSubstance002_COMPILED.sbsar`](https://ambientcg.com/get?file=RoadLinesSubstance002_COMPILED.sbsar) | 696073 | `61c3e4d0198f46c50fbcd6c3cdccc0036dba03c29aaaf012f02a7a29fdfc4092` | types 0, 1, 3, 4, 5, 6 and 8; slider, color, toggle button, combo box and image controls; presets |
| [`NightSkyHDRISubstance001_COMPILED.sbsar`](https://ambientcg.com/get?file=NightSkyHDRISubstance001_COMPILED.sbsar) | 500747 | `7f74989d60d7af56c4dc96997bd87c85834b57f03adc0dc60106a7672147fc6a` | type 2; angle and position controls |
| [`LeakingSubstance004_COMPILED.sbsar`](https://ambientcg.com/get?file=LeakingSubstance004_COMPILED.sbsar) | 330644 | `40feed9929d818f44a5564a98bd17b9204a925c2f15869ab6e88da4fbc51b2b5` | global inputs |

The number of values in the `default` and `value` attributes gives the component count of each type:

| Type | Components | Evidence |
|---|---|---|
| 0 | 1 number | sliders with fractions |
| 1 | 2 numbers | sliders with two labels |
| 2 | 3 numbers | color controls without opacity |
| 3 | 4 numbers | color controls with opacity |
| 4 | 1 whole number | toggle buttons, combo boxes and `$randomseed` |
| 5 | image | image controls, and texture outputs |
| 6 | text | inputs named `custom_text` with the default `TEXT` |
| 8 | 2 whole numbers | `$outputsize`, always written as two whole numbers |

No other type number occurs in the 77 packages. The reader keeps a value of another type as text.
