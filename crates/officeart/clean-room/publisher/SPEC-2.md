# Publisher Escher streams, round 2: pictures, property tables, shape records, groups, sizes, leftovers

Round 2 builds on SPEC.md (round 1); nothing here replaces it unless a finding says
**Contradicted**. Each finding is tagged:

- **Confirmed**: seen in every file where it could occur.
- **Contradicted**: an assumption (00-starting-assumptions.md, B1-B9) or a [MS-ODRAW] rule is broken.
- **Inferred**: follows from the evidence, but was not tested directly.
- **Unknown**: not settled.

Citations take the form *file(s) / script / log:line*. Log paths are relative to `observe/`.
File provenance and hashes are in `files/MANIFEST.md`.

## 7. Evidence base for round 2

- **Inputs.** `files/inputs2/`: PNG, JPEG, GIF, BMP 24-bit, BMP 8-bit palette, uncompressed TIFF, EMF,
  placeable WMF, a 3000x2000 JPEG of 5.6 MB, and 30 distinct 8x8 PNGs. Made by
  `scripts/make_inputs2.py` and `make_inputs2.ps1`.
- **Publisher-saved files.**
  - 20 files saved by Publisher 2016 (`files/r2_p2016/r16_*`) and 20 by Publisher 2007
    (`files/r2_p2007/r07_*`). Both sets come from the same script, `scripts/gen_r2.vbs`, logged in
    `logs/gen_r2_p2016.log`, `logs/gen_r2_big_p2016.log` and `logs/gen_r2_p2007.log`.
  - Plus `r16_many1100` and `r07_many1100` (1100 shapes), from `scripts/gen_many.vbs`.
  - Shapes in `*_props` are identified by their COM Shape.ID, printed as `LABEL` lines in the
    gen logs. They are matched to Escher through ClientData 0x6801, as established in round 1.
- **Analysis.** `scripts/analyse_r2.py` has five modes, plus a few small inline scripts whose output
  went straight to a log (the log is the record):

  | Mode | Log |
  |---|---|
  | records | `logs/r2_records.txt` |
  | props | `logs/r2_props.txt` |
  | blips | `logs/r2_blips.txt`, condensed into `logs/r2_blips_table.txt` |
  | groups | `logs/r2_groups.txt` |
  | sizes | `logs/r2_sizes.txt` |

  Other round-2 logs:
  - `logs/r2_drawings.txt`, `r2_group_tables.txt`, `r2_bool_resave.txt`, `r2_many.txt`, `r2_props_by_label.txt`, `r2_props_shapes.txt`,
    `r2_solver.txt`, `r2_undef_by_saver.txt`, `r2_bool_overlap.txt`, `r2_pic_props.txt`,
    `r2_f00d_vs_story.txt` and `r2_contents_story.txt`.
  - The Publisher 2016 open tests: `logs/r2_open_query_bool.log` and `r2_open_strip_index.log`.
- **Byte-patched files.** `files/r2_patched/`, made by `scripts/patch_bool.py` and
  `scripts/strip_index.py`.
- **Property-table data (round 1 + round 2).** The property analysis covers every Escher-bearing file
  from both rounds: 60 round-1 files (29 p07, 31 p16) and 40 round-2 files. That is 94 files in all
  with a DggContainer; 2000/98-format saves have none.

## 8. R1: Pictures

### 8.1 Where the bytes are

| Finding | Status | Evidence |
|---|---|---|
| Every BLIP sits in `Escher/EscherDelayStm`. No FBSE has an embedded BLIP. Every FBSE is recVer 2, recLen 36, cbName 0. | Confirmed (B1): 95 BLIPs, 35 in the smaller files and 60 in the two big files | all r2 files, p16_two_pictures, p16_wordart / analyse_r2 blips / r2_blips_table.txt every `FBSE#` line |
| `FBSE.foDelay` is the byte offset of the BLIP record in EscherDelayStm. BLIPs are laid end to end in FBSE order with no padding. `FBSE.size` = BLIP header + recLen. | Confirmed | r16_props: foDelay 0x0, 0x69 (=105, the size of FBSE#1) and 0xBDB (=105+2930) / r2_blips_table.txt:69-78 |
| BStore recInstance = number of FBSEs, empty slots included. | Confirmed | r16_pic_deleted: FBSE=2, recInstance=2 / r2_blips_table.txt:17 |
| `FBSE.tag` (2 bytes) is 0xFF in every FBSE, empty slots included. | Confirmed | r2_blips_table.txt, all FBSE lines |
| FBSE.btWin32 = btMacOS = MSOBLIPTYPE of the BLIP for bitmaps. For EMF the pair is 2/4 and for WMF 3/4: the Mac type is PICT (4). | Confirmed | r16_pic_emf, r16_pic_wmf / r2_blips_table.txt:24,64 |
| The output is byte-identical between Publisher 2007 and 2016: same BLIP bytes, FBSE fields and delay-stream sizes for every picture input. | Confirmed | r2_blips_table.txt:2-80 vs 82-160 |

### 8.2 Per input format

Every BLIP has one UID (recInstance is the odd "1 UID" value, never the "2 UIDs" value). Every one meets
the [MS-ODRAW] recLen rule: data + 17 for bitmaps, data + 50 for metafiles.

| Input | BLIP record | recInstance | btWin32 | BLIP tag | Stored data | Status |
|---|---|---|---|---|---|---|
| PNG | 0xF01E BlipPNG | 0x6E0 | 6 | 0xFF | the original file, byte for byte | Confirmed (B2) |
| JPEG (small and 5.6 MB) | 0xF01D BlipJPEG | 0x46A | 5 | 0xFF | the original file, byte for byte. The 5,595,757-byte file gives a BLIP recLen of 5,595,774 | Confirmed (B2) |
| **GIF** | **0xF01E BlipPNG** | **0x6E0** | **6 (PNG)** | 0xFF | **the original GIF89a file, unchanged** (data begins `47 49 46 38 39 61`) | **Contradicted** (B2 said "GIF becomes PNG") |
| TIFF | 0xF029 BlipTIFF | 0x6E4 | 0x11 | 0xFF | the original file, byte for byte | Confirmed (B2, "stays TIFF") |
| BMP 24-bit | 0xF01F BlipDIB | 0x7A8 | 7 | 0xFF | the file minus its 14-byte BITMAPFILEHEADER (starts at BITMAPINFOHEADER) | Confirmed |
| BMP 8-bit palette | 0xF01F BlipDIB | 0x7A8 | 7 | 0xFF | the same: the file minus 14 bytes, palette kept | Confirmed (B2) |
| EMF | 0xF01A BlipEMF | 0x3D4 | 2 (Mac 4) | n/a | deflate of the whole EMF file | Confirmed |
| WMF (placeable) | 0xF01B BlipWMF | 0x216 | 3 (Mac 4) | n/a | deflate of the WMF **without** its 22-byte placeable header | Confirmed |

Sources for the table: r2_blips_table.txt lines 2-66 (2016) and 82-146 (2007). Each `data sha256 ... ->`
line names the input that the data matches.

**GIF stored as PNG.** A reader that trusts the BLIP type and hands the bytes to a PNG decoder will fail
on GIF inputs. Sniff the magic bytes. *(file r16_pic_gif.pub, r07_pic_gif.pub / analyse_r2 blips /
r2_blips_table.txt:28-32, 108-112)*

**Metafile headers ([MS-ODRAW] 2.2.31).**

| | cbSize | rcBounds | ptSize (EMU) | cbSave | compression | filter |
|---|---|---|---|---|---|---|
| EMF | 680 (the EMF file length) | (-11,-11,231,131) | (1143443, 667193) | 309 (deflated length) | 0 (deflate) | 0xFE |
| WMF | 80 (the WMF length without the placeable header) | (0,0,2000,1000), the bounding box from the placeable header in logical units | (1270000, 635000), which is 2000/1440 in by 1000/1440 in (the placeable header's units per inch was 1440) | 66 | 0 | 0xFE |

Both decompress with zlib to exactly cbSize bytes. Confirmed. *(r2_blips_table.txt:26,66)*

**rgbUid.**
- For PNG, JPEG, GIF, TIFF and DIB, rgbUid1 = MD4 of the stored BLIPFileData. For EMF it is the MD4 of
  the decompressed data. Confirmed for 93 of 95 BLIPs.
- **The WMF BLIP is the exception.** Its rgbUid1 (a6f8793b...) matches none of these MD4s:
  - the deflated data;
  - the decompressed data;
  - the original file with its placeable header;
  - header + data.

  Status: **Unknown** how it is derived. A reader should treat rgbUid as an opaque key and never
  validate it. *(r16_pic_wmf.pub, r07_pic_wmf.pub / analyse_r2 blips and an inline md4 check /
  r2_blips_table.txt:65,145)*

**BLIP tag is not always 0xFF. Built-in fills carry other tags.**
- [MS-ODRAW] says the BLIP `tag` "MUST be 0xFF for external files". User pictures are always 0xFF.
- Publisher's built-in fill resources use other values:
  - the 8x8 DIB behind a pattern fill (`Fill.Patterned 5`) has tag 228 (0xE4);
  - the JPEG behind the preset texture "Papyrus" has tag 0.
- Status: Confirmed. This is consistent with the spec's wording, which only constrains external files.
  *(r16_props, r07_props / r2_blips_table.txt:71,75,151)*

### 8.3 Cropping, recolouring, deletion, re-use

| Finding | Status | Evidence |
|---|---|---|
| **Cropped picture.** The BLIP is the full original PNG (same hash as the uncropped one). The crop exists only as shape properties 0x0101 cropFromBottom = 0x6666 and 0x0102 cropFromLeft = 0xB333, both 16.16 fractions. | Confirmed | r16/r07_pic_cropped / r2_blips_table.txt:12-16; r2_pic_props.txt:9,20 |
| How the COM CropLeft = 18 pt and CropBottom = 9 pt map onto 0.7 and 0.4. The same 0.7 appears for CropLeft 9 on a picture half the size. | Unknown | gen_r2_p2016.log; r2_props_by_label.txt pic_crop_border |
| **Greyscale picture.** Same BLIP bytes. Only 0x013F (Blip Boolean Properties) = 0x00060004 is added: fUsefPictureGray = 1, fPictureGray = 1, fUsefPictureBiLevel = 1, fPictureBiLevel = 0. Publisher does not re-encode the picture. | Confirmed | r16/r07_pic_grey / r2_pic_props.txt:10,21 |
| "Recolour": the COM call failed, so this file is a plain picture. | Unknown (no data) | gen_r2_p2016.log, `pic_recolor` |
| **Deleted picture.** The FBSE slot stays, zeroed: btWin32 = btMacOS = 0 (msoblipERROR), rgbUid all zero, size 0, cRef 0, foDelay 0, tag still 0xFF. Its BLIP is **removed** from EscherDelayStm (854 bytes = only the remaining JPEG). The surviving picture keeps pib = 2; the indexes are not renumbered. | Confirmed (B3; B3's "BLIP may remain" is Contradicted) | r16/r07_pic_deleted / r2_blips_table.txt:17-22, 97-102; r2_pic_props.txt:11,22 |
| **De-duplication.** One BLIP is shared by every reference, and cRef counts the references. r2_png.png used by a picture and a picture fill: one FBSE, cRef 2. In 2016 the "Papyrus" JPEG has cRef 3: the texture fill plus the WordArt shape's fillBlip **and** lineFillBlip (§9.4). | Confirmed | r16_props / r2_blips_table.txt:72-78 |
| A picture shape is **msosptRectangle (FSP recInstance 1), not msosptPictureFrame (75)**. It carries pib (0x0104, the FBSE index from 1), pibName (0x0105) and pibFlags (0x0106) = 1. | Confirmed (0 shapes of type 75 among 1,848 FSPs in 100 files) | r2_records.txt:93-101; r2_pic_props.txt:1 |
| pibName is the input's base name **without extension**, as NUL-terminated UTF-16LE (e.g. "r2_png"). | Confirmed | r2_props.txt:182-194 |
| A big BLIP needs no special encoding: the 5.6 MB JPEG is a single 0xF01D record in a 5,595,782-byte delay stream. | Confirmed | r2_blips_table.txt:43-47 |

## 9. R2: Property tables

### 9.1 Which tables occur

| Finding | Status | Evidence |
|---|---|---|
| Only 0xF00B (FOPT) and 0xF122 (TertiaryFOPT) occur. **0xF121 (SecondaryFOPT) never appears** in 100 files from either version. | Confirmed (B5) | r2_records.txt (no 0xF121 line) |
| Every non-group SpContainer has both an FOPT and a TertiaryFOPT, in that order, straight after the FSP. | Confirmed | r2_props_shapes.txt |
| **Group shapes in Publisher 2016 files have a TertiaryFOPT but no FOPT** (FSPGR, FSP, TertiaryFOPT, anchor, ClientData). In 2007 files the same group shapes have neither. | Confirmed (10 group SpContainers in 2016 files, 10 in 2007 files) | inline check / logs/r2_group_tables.txt:2-21 |
| The DggContainer also has one FOPT and one TertiaryFOPT, holding the document defaults. | Confirmed | r2_props.txt "Dgg" rows |

### 9.2 Every property ID seen

The complete list, with owner, table, fBid, fComplex, counts, sample values, the [MS-ODRAW] 2.3 section,
and whether [MS-ODRAW] 2.2.9/2.2.11 lists the ID for that table, is in **r2_props.txt lines 1-139**.

**Defined IDs.** Every ID below is defined in [MS-ODRAW] 2.3 with the fBid and fComplex that Publisher
uses (fBid caveat below):

- 0x0004
- 0x007F-0x0085, 0x00BF, 0x00C0, 0x00C5, 0x00FF
- 0x0101, 0x0102, 0x0104-0x0106, 0x013F
- 0x0142-0x0149, 0x017F
- 0x0180-0x0183, 0x0186, 0x0187, 0x018C-0x0190, 0x01BF
- 0x01C0, 0x01C2, 0x01C5, 0x01CB, 0x01CD, 0x01CE, 0x01D0, 0x01D1, 0x01D7, 0x01FF
- 0x0201, 0x0205, 0x0206, 0x023F, 0x027F, 0x0285, 0x02BF, 0x02CB-0x02CF, 0x02FF
- 0x0303, 0x0304, 0x033F, 0x0384-0x0387
- 0x0540-0x063F (the left, top, right and bottom line sets)

**Undefined IDs.**

| ID | Table | fBid/fComplex | Values seen | Who writes it | Status |
|---|---|---|---|---|---|
| 0x0295, 0x0296, 0x0297, 0x0298, 0x0299, 0x029A | Tertiary (Sp and Dgg) | 0/0 | always 0 | **Publisher 2016 only** (on 638 of 638 shapes in r16 files; absent from every 2007 file) | Confirmed **not defined** in [MS-ODRAW] 2.3. They sit in the 3-D Object range 0x0280-0x02BF (§2.3.15). |
| 0x0640, 0x0642 | Tertiary (Sp and Dgg) | 0/0 | 0x08000000 and 0x08000007 | both versions, on nearly every shape | Confirmed **not defined**. Inferred: a fifth per-side line set, 0x40 after the bottom set (0x0600), because the values copy lineXColor and lineXBackColor exactly. |
| 0x06FF | Tertiary (Sp) | 0/0 | 0x00020002, 0x00030002 | both versions | Confirmed **not defined**. Inferred: a boolean-property set (the high 16 bits look like fUse flags for the low 16). |

r2_props.txt:99-139 and r2_undef_by_saver.txt cover the undefined IDs. B4 is Confirmed: there are
undefined IDs, and they are in the tertiary table.

**IDs defined in [MS-ODRAW] but not in its "SHOULD be in this table" list.** These are departures from
a SHOULD, not a MUST:

- **Publisher 2016 writes 3-D properties in the FOPT on every shape:** 0x0285 c3DExtrudeBackward and
  0x02CB/0x02CC/0x02CE/0x02CF (c3DXViewpoint, c3DYViewpoint, c3DOriginX, c3DOriginY), all 0 by
  default. ~~[MS-ODRAW] 2.2.9 does not list them for the FOPT.~~ *Corrected after review (2026-12-12):
  2.2.9 does list them, with every 3DObject and 3DStyle property. `analyse_r2.py` misread those
  entries of the list, so `r2_props.txt` marks them `not-listed`; the script and log are kept as
  run. They are no departure.* 2007 writes 0x0285 only when 3-D is
  switched on. *(r2_undef_by_saver.txt; r2_props.txt:70-90)*
- 0x02BF 3D-Object Booleans appears in the FOPT, ~~again not listed for that table~~ *(corrected
  after review: 2.2.9 lists it, as above)*. *(r2_props.txt)*
- 0x008D (named "unused141" in [MS-ODRAW] 2.3.21.14) appears in the **Tertiary** table of text boxes
  with value 0x11DC0. The spec calls it unused. *(r2_props.txt:93; r2_props_by_label.txt:23)*
- 0x023F Shadow Style Booleans appears in the Tertiary table (2016 shadowed shape, 0x00040000). It is
  listed for the FOPT only. *(r2_props_by_label.txt:13)*

**fBid on complex properties.**
- Publisher sets **fBid = 1 on every complex property**: pibName, fillBlipName, gtextUNICODE,
  gtextFont, pVertices and pSegmentInfo.
- [MS-ODRAW] says fBid there is "undefined and MUST be ignored".
- So a reader that tests fBid before fComplex will treat these strings and arrays as BLIP indexes.
  Test fComplex first.
- For the true BLIP references (pib 0x0104, fillBlip 0x0186, lineFillBlip 0x01C5), fBid = 1 and
  fComplex = 0, as the spec requires.
- Note: the "fBid 0x0" that `opids.tsv` shows for fillBlip and lineFillBlip is an artefact of my
  scrape. The spec text says "0x0 if fComplex equals 0x1 or 0x1 if fComplex equals 0x0".
- Status: Confirmed. *(r2_props.txt:15-60)*

### 9.3 Complex data

| Finding | Status | Evidence |
|---|---|---|
| In every FOPT and TertiaryFOPT, the complex data ends exactly at recLen: 0 tables are long or short. | Confirmed | r2_props.txt:1750 |
| Complex data follows the fixed part in property order, and each piece is exactly `op` bytes. | Confirmed | r2_props.txt:141-254 (size = op on every row) |
| String properties (pibName 0x0105, fillBlipName 0x0187, gtextUNICODE 0x00C0, gtextFont 0x00C5) are NUL-terminated UTF-16LE. `op` counts the terminating NUL. | Confirmed | r2_props.txt:142-253 |
| pVertices (0x0145) and pSegmentInfo (0x0146) are IMsoArrays, and `op` = 6 + nElems x cbElem exactly. pVertices has cbElem 8 (two s32 per point); pSegmentInfo has cbElem 2. No cbElem 0xFFF0 was seen. | Confirmed | r2_props.txt:198-199, 249-250 |
| **nElemsAlloc can exceed nElems.** Publisher 2007 writes nElemsAlloc 8 for nElems 6 and 12 for nElems 10, but still stores only nElems elements. Publisher 2016 writes alloc = nElems. Size the data with nElems, never nElemsAlloc. | Confirmed | r2_props.txt:198-199 (2016) vs 249-250 (2007) |
| Largest table: 29 properties (FOPT of the 2016 freeform shape) with 80 bytes of complex data (54 + 26). | Confirmed | r2_sizes.txt:74 |

### 9.4 What each feature writes

The table lists differences from a plain filled rectangle, from r2_props_by_label.txt (2016 at lines
4-30, 2007 at 32-56). F = FOPT, T = Tertiary.

| Feature (COM call) | Properties written | Note |
|---|---|---|
| Solid fill RGB(200,0,0) | F0181 fillColor = 0x0000C8 (stored as 0xBBGGRR) | |
| Two-colour gradient, style 1 | F0180 fillType = 7 (msofillShadeScale), F018C fillFocus = 100 | No fillShadeColors or fillAngle are written. |
| Gradient from centre (style 7) | fillType = 6 (msofillShadeShape), F018D-F0190 fillToLeft/Top/Right/Bottom = 0x8000 (0.5) | |
| Pattern 5 | fillType = 1, F0186 fillBlip = FBSE 1 (internal DIB, BLIP tag 228), F0187 fillBlipName = " 30%" (2016) or "30%" (2007), F01BF 0x140014 | **The pattern is a BLIP**, not an index. |
| Preset texture 1 | fillType = 2, fillBlip = FBSE 2 (internal JPEG, tag 0), fillBlipName "Papyrus" | |
| Picture fill | fillType = 3, fillBlip, fillBlipName = the file's base name | |
| Transparency 0.5 | F0182 fillOpacity = 0x8000 | |
| Line weight 6 pt | F01CB lineWidth = 0x129A8 (76200 EMU) | |
| Dash style 4 | F01CE lineDashing = 6 | |
| Compound line style 3 (2016 only; COM failed in 2007) | F01CD lineStyle = 3 | |
| Arrowheads on a line (FSP type 20) | F01D0 = 1, F01D1 = 5 | The line shape has no fill properties. |
| Shadow, offset 4 pt | F0205 and F0206 = 0xC670 (50800 EMU), F023F = 0x00020002, **plus T023F = 0x00040000 (2016 only)** | Shadow booleans are split across both tables. |
| 3-D depth 20 | F0285 = 0x3E030 (254000 EMU), F02BF = 0x80008 | |
| Rotation 45 + flip H | F0004 = 0x2D0000 (16.16 degrees). The flip is FSP flag fFlipH (0xA40), not a property. | |
| Freeform (BuildFreeform) | FSP type 0. F0142/F0143 geoRight/geoBottom, F0144 shapePath = 4, pVertices, pSegmentInfo, F017F 0x10001 | |
| Round rectangle, adjust 0.3 | FSP type 2, F0147 adjustValue = 0x1950 | |
| Star (msoShape 92) | FSP type 12 (msosptStar). Setting Adjustments failed, so no adjust is written. | |
| **WordArt** | FSP type **136 (msosptTextPlainText)**, F00C0 gtextUNICODE = "Art", F00C5 gtextFont = "Arial", F00FF Geometry-Text booleans, F023F/F027F/F02BF/F02FF style booleans | In 2016 also **F0186 fillBlip = 2 and F01C5 lineFillBlip = 2** while fillType stays solid: a dangling texture reference. |
| **Table** | FSP type **201 (msosptHostControl)**, a ClientTextbox (0xF00D), F0080 lTxid, text margins 0, F017F 0x300000 **and T017F 0x3800000** | The cell grid is not in Escher (§10). |
| Picture, cropped, 3 pt border | type 1, pib, crop, F01CB lineWidth = 0x94D4 (38100 EMU), F033F | |
| **BorderArt ("Apples")** | type 1, F01CB lineWidth = 0x6651C (419100 EMU = 33 pt), F01C0 lineColor white, F01C2 = 0xFFFFFFFF, F017F 0x100000, T017F 0x2000000 (2016), T01FF 0x600060 | **No BorderArt identifier is in Escher.** The design index is Contents shape-chunk property 0x09 = 0 (§10). |
| Text box | FSP type 202, F00D, F0080 lTxid = 4 (2016) or 3 (2007), F0085 WrapText, T008D, F00BF, T017F, T057F/T05BF/T05FF/T063F | |
| Straight connector | FSP type 32, flags 0xB00 (fConnector). F0303 cxstyle = 0. Almost no other properties. | |
| Elbow connector | FSP type 33, flags 0xB40, F0004 = 90 degrees (applied by Publisher), F0147-F0149 adjust values, cxstyle = 1 | |
| No line and no fill | F01BF = 0x100000 (fUsefFilled = 1, fFilled = 0), F01FF = 0x80000 (fUsefLine = 1, fLine = 0) | |

**Colours.** The colour constants differ between versions for the same document:
- default fillColor 0x08000001 in 2016 against 0x08000007 or 0 in 2007;
- 2007 also writes F01BF 0x100000 on many shapes where 2016 omits it.

Colour values with the high byte 0x08 are scheme or index colours. Their meaning is not covered in round
2 (**Unknown**). *(r2_props_by_label.txt)*

### 9.5 The same ID in two tables, and which wins

| Finding | Status | Evidence |
|---|---|---|
| Only **boolean-set** properties are duplicated across FOPT and Tertiary: 0x017F, 0x01BF, 0x01FF and 0x023F. 1,493 duplicated pairs; no non-boolean property is ever in both tables. | Confirmed | r2_props.txt:255-1749; r2_bool_overlap.txt |
| In all 1,493 pairs, the fUse bits set in the FOPT copy and those set in the Tertiary copy **never overlap**. Publisher splits one 32-bit boolean set across the two tables, each table holding different flags. Example: line booleans 0x01FF are FOPT 0x00080008 (fUsefLine/fLine) and Tertiary 0x00400000 (another fUse flag). | Confirmed | r2_bool_overlap.txt:1-12 |
| **Byte-edit test (Publisher 2016).** See the table below. Result: **the TertiaryFOPT wins** when both tables carry a flag. | Confirmed (2 conflict variants, 1 control each way) | files/r2_patched/p16_rect_* / patch_bool.py, open_query.vbs / r2_patch_bool.log:2-4; r2_open_query_bool.log:1-12 |
| On re-save, Publisher normalises the conflict away: terLineOff re-saved has FOPT 0x01FF = 0x00080000 and Tertiary back at 0x00400000. | Confirmed | escher_dump.py / logs/r2_bool_resave.txt:3-8 |
| Reader rule: merge each boolean set **bit-pair by bit-pair**, honouring the fUse bits, applying the FOPT first and the Tertiary second. This was tested for the line flags only; that other sets behave the same is Inferred. | Inferred | |

The byte-edit test changed the line flag in p16_rect, whose rectangle has a visible line, and asked COM
`Line.Visible`:

| Variant | FOPT 0x01FF | Tertiary 0x01FF | Line.Visible |
|---|---|---|---|
| control | line on | 0x400000 (no line flag) | true |
| terLineOff | line on | fUsefLine = 1, fLine = 0 | **false** |
| foptLineOff | line off | no line flag | false |
| foptOffTerOn | line off | fUsefLine = 1, fLine = 1 | **true** |

## 10. R3: Shape records

| Finding | Status | Evidence |
|---|---|---|
| Record types seen, across both rounds and both versions: F000-F00B, F00D, F00F, F010, F011, F012, F11E, F122, plus F01A, F01B, F01D, F01E, F01F and F029 in the delay stream. **No record type outside [MS-ODRAW]** (0xF00E, 0xF00C, 0xF118, 0xF119, 0xF11A, 0xF11D, 0xF121, the 0xF14x range and others never occur). | Confirmed | r2_records.txt:1-91 |
| FSP shape types seen. All are defined MSOSPT values. | Confirmed | r2_records.txt:93-97; r2_props_shapes.txt |
| **Pictures are type 1, not 75.** | Confirmed | §8.3 |
| **Tables are type 201 (msosptHostControl), which [MS-ODRAW] says "SHOULD NOT be used".** They are present in Escher as one shape with a ClientTextbox. Rows, columns and cells are in Contents only: chunk type 0x10, whose property 0x27 equals the table's story id. | Confirmed (Escher part); cells-in-Contents Reported by pub-format ch.2 and Confirmed only for the story id | r2_props_shapes.txt:26,60,76; r2_contents_story.txt (seq 311 type 0x10 prop0x27) |
| **WordArt is fully in Escher**: geometry-text properties gtextUNICODE (the text itself) and gtextFont, on a type-136 shape. It has no ClientTextbox and no Contents story id. | Confirmed (B6) | r2_props_by_label.txt:19,47; r2_contents_story.txt (seq 310 has no prop0x27) |
| **BorderArt is not in Escher** beyond an ordinary rectangle with a very thick white line (33 pt). The design is Contents shape chunk (seq 316) property 0x09 = 0, the index into the border-art list. A reader that ignores Contents draws a 33-pt white frame. | Confirmed (B6) | r2_props_by_label.txt:22; r2_contents_story.txt seq=316 prop0x09=0 |
| **Connectors.** The page drawing's DgContainer gets an **OfficeArtSolverContainer (0xF005)** after the SpgrContainer: recVer 0xF, recInstance 2 (= the rule count), recLen 64. It holds 2 FConnectorRule (0xF012, recVer 1, recLen 24) laid out as in [MS-ODRAW] 2.2.36: ruid, spidA, spidB, spidC, cptiA, cptiB. Values: (1, 0x417, 0x418, 0x419, 0, 0) for the straight connector and (2, 0x417, 0x418, 0x41A, 2, 1) for the elbow connector, so spidA and spidB are the two connected rectangles. Identical in 2007 and 2016. | Confirmed (B6) | r16/r07_props / inline dump / r2_solver.txt:1-12 |
| Drawing 2 (the background drawing) holds an SpContainer **directly in the DgContainer**: the background shape, flags 0xC00 (fBackground + fHaveSpt), after the SpgrContainer. [MS-ODRAW] allows this. | Confirmed | r2_solver.txt:2,8 |

FSP shape types seen:

| Type | MSOSPT name | Used for |
|---|---|---|
| 0 | NotPrimitive | patriarch, groups, freeforms |
| 1 | Rectangle | rectangles, **pictures** |
| 2 | RoundRectangle | |
| 3 | Ellipse | |
| 6 | RightTriangle | |
| 12 | Star | |
| 20 | Line | |
| 32 | StraightConnector1 | |
| 33 | BentConnector2 | |
| 136 | TextPlainText | WordArt |
| 201 | HostControl | tables |
| 202 | TextBox | text boxes |

## 11. R4: Groups

The figures are from r2_groups.txt.

| Finding | Status | Evidence |
|---|---|---|
| A freshly made group's top-level FSPGR = its ClientAnchor (page-centre EMU) + 110,185,200 on both axes, at both page 1 and page 2 and on a master page, in both versions. | Confirmed (B7, first half) | r2_groups.txt:1-4, 14-16, 21-24, 34-36 |
| **The offset is not a rule.** After the group is moved and resized (COM Left 100, Top 50, Width 108, Height 324), the FSPGR is **unchanged** at (106299000, 105156000, 109042200, 107899200), a 2743200-square. The ClientAnchor becomes (-2616200, -4394200, -1244600, -279400), 1371600 x 4114800. The child anchors are unchanged too. | **Contradicted** (B7 and round-1 SPEC §3) | r16/r07_group_moved / r2_groups.txt:5-8, 25-28 |
| How to read a group, then: map each child's ChildAnchor from the group's FSPGR rectangle onto the group's own anchor rectangle by an independent linear scale and offset per axis. The "+110,185,200" is only where Publisher puts a new group's internal space. | Confirmed | as above |
| **Nested groups.** Each inner group's ChildAnchor (in its parent's space) **equals its own FSPGR**, at levels 2 and 3. The parent-to-child mapping is therefore the identity: every level of one nest shares a single coordinate space, the outermost group's. Leaf ChildAnchors at every level lie within their parent's FSPGR. | Confirmed (B7, second half) | r2_groups.txt:9-13 (2016), 29-33 (2007), 41-48 (r16_big) |
| Whether moving an *inner* group breaks the identity. | Unknown (not tested) | |
| Group shapes are in drawing 1 whether they are on page 1, page 2 or a master page, like every other user shape. | Confirmed | r2_drawings.txt (Dg id=1 csp=4 in group_master and group_page2) |

## 12. R5: Sizes

| Measure | Value | Status | Evidence |
|---|---|---|---|
| Largest EscherStm | 361,840 bytes (2016) and 282,418 bytes (2007), from 1100 shapes on one page | Confirmed | r2_many.txt:1,7; r2_sizes.txt:95-96 |
| Largest record | the user DgContainer: 360,710 bytes (1100 shapes, 2016); 175,592 bytes in the 50-page "big" file | Confirmed | r2_sizes.txt:55,95 |
| Most records in one stream | 6,637 (many1100); 3,269 in big | Confirmed | r2_sizes.txt:55,95 |
| SpContainers in one stream | 1,106 (many1100); 539 in big | Confirmed | r2_sizes.txt |
| Largest atom in EscherStm | an FOPT of 254 bytes (r16_props) | Confirmed | r2_sizes.txt:74 |
| Largest property table | 29 properties, 80 complex bytes (§9.3) | Confirmed | r2_sizes.txt:74 |
| Largest BLIP | BlipJPEG with recLen 5,595,774 | Confirmed | r2_sizes.txt:69 |
| Largest EscherDelayStm | 5,595,782 bytes | Confirmed | r2_sizes.txt:69 |
| Most FBSEs | 30 (big: 30 distinct PNGs on pages 1-30, laid end to end in a 5,800-byte delay stream, ~~187 bytes each~~ 190 to 195 bytes each *(corrected after review: r2_blips.txt:1-200 gives FBSE sizes of 190-195, which add up to 5,800)*, each FBSE cRef 1) | Confirmed | r2_blips_table.txt:1; r2_sizes.txt:55 |
| Deepest nesting | 7 levels counting DgContainer = 1 (DgContainer, then SpgrContainer and SpContainer for each group level, ending at an atom). That is 4 + the group nesting depth (3). Ungrouped files reach 4. | Confirmed (B8) | r2_sizes.txt:55,75 |
| Drawings | still exactly 3 in the 50-page and 1100-shape files. All user shapes from every page go into drawing id 1. | Confirmed (B8) | r2_drawings.txt:1,21; r2_many.txt |

**Shape-id clusters past 1024 shapes.** This is spec-conformant, but easy to get wrong.

- In the many1100 files, drawing 1's shape ids run 0x400-0x7FF and then **jump to 0x1000-0x104C**.
  The clusters at 0x800 and 0xC00 belong to drawings 2 and 3.
- OfficeArtFDGGBlock lists 4 IDCLs: (dgid 1, 1024), (2, 2), (3, 3), (1, 77), and cidcl = 5 (= count + 1).
- A reader must not assume that one drawing's spids are contiguous, or that spid / 1024 = drawing id.
- Status: Confirmed. *(r2_many.txt:2-6, 8-12)*

**Off by one against [MS-ODRAW] 2.2.46/2.2.47.**
- The spec says IDCL.cspidCur is "the largest shape identifier currently assigned in this cluster", and
  FDGG.spidMax is "the current maximum shape identifier".
- Publisher writes the largest **+ 1** in both places:
  - cluster 0xC00 holds 0xC00-0xC02 and has cspidCur 3;
  - the cluster at 0x1000 holds up to 0x104C and has cspidCur 77 (0x4D);
  - spidMax is 0x104D when the highest spid is 0x104C, and 0xC03 in big.
- A full cluster has cspidCur 1024. FDGG.cspSaved = the sum of the FDG csp values.
- Status: **Contradicted** (minor: the counts mean "next free", not "largest used"). Harmless for a
  reader that ignores these fields. *(r2_many.txt:2,8,14)*

## 13. R6: Leftovers

### 13.1 (a) Removing the drawing-index u32

`scripts/strip_index.py` rewrote EscherStm of p16_rect.pub:

- **without the first u32** (1518 bytes);
- **without all three** (1510 bytes);
- **unchanged** through the same code path (control).

Each time it changed only the stream bytes and the directory entry's 32-bit size at offset 120 of the
entry ([MS-CFB] 2.6.1). The stream stays in the same 24 mini-sectors. Each output was read back with my
CFB reader and re-parsed (r2_strip_index.log:1-5).

| Variant | Publisher 2016 result |
|---|---|
| control (rewrite) | opens, 1 shape, re-saves |
| noidx1 | "Publisher has detected a problem in the file ... will not open the file" (-2130771955) |
| noidxall | the same refusal |

Status: **Confirmed (B9)**: the u32 is mandatory for Publisher. *(files/r2_patched/p16_rect_{rewrite,noidx1,noidxall}.pub / strip_index.py, open_resave.vbs / r2_open_strip_index.log:1-11)*

### 13.2 (b) More or fewer than 3 drawings

None of the following changed the count of 3 DgContainers (ids 3, 2, 1, preceded by u32 values 2, 1, 0):

- 50 pages;
- 1100 shapes;
- shapes on a master page;
- groups on page 2;
- a web publication (round 1);
- an attempted e-mail publication (ConvertPublicationType 3 failed, so it stayed print).

No way of getting a different count was found. Status: **Unknown** whether any document type gives a
different count. *(r2_drawings.txt:1-40; gen_r2_p2016.log "email_pub")*

### 13.3 (c) ClientTextbox 0x2001 is the Contents story id

pub-format ch.2 says shape and table chunk property 0x27 is the story id (sources.md row 10).
`scripts/contents_dir.py` (extended in round 2) prints it.

| File | Contents shape (seq: 0x27) | Escher F00D 0x2001 on the same shape |
|---|---|---|
| r16_props | table 311: 3, text box 317: 4 | 3, 4 |
| r07_props | table 311: 2, text box 317: 3 | 2, 3 |
| p16_linked_text | 293: 2, 294: 2 | 2, 2 |
| p16_unlinked_text | 293: 2, 294: 3 | 2, 3 |
| p16_textbox | 293: 2 | 2 |
| p16_table | 293 (table): 3 | 3 |

- Status: **Confirmed, 9 of 9**: F00D pair 0x2001 equals the shape's Contents property 0x27 story id.
  Linked frames share a story, so the shared 0x2001 seen in round 1 is explained. Tables use the same
  mechanism.
- The same story is numbered differently in 2007 and 2016 files (2 vs 3 for the table).
- Evidence: r2_contents_story.txt (prop0x27 lines); r2_f00d_vs_story.txt.
- I did not cross-check against the Quill SYID chunk, which would need a Quill reader. Status: Unknown
  for that link only.

## 14. Round-2 assumption scorecard

| # | Assumption | Result |
|---|---|---|
| B1 | BLIPs only in the delay stream, 36-byte FBSEs | Confirmed |
| B2 | PNG/JPEG original bytes; GIF becomes PNG; TIFF; DIB; deflated metafiles | Confirmed, **except GIF**: the GIF bytes are kept unchanged inside a BlipPNG record. TIFF stays TIFF; WMF loses its placeable header. |
| B3 | A deleted picture leaves FBSE cRef 0 | Confirmed; the BLIP is removed from the delay stream and the slot is zeroed. |
| B4 | Mostly defined IDs; undefined ones in the tertiary table | Confirmed: 0x0295-0x029A (2016 only), 0x0640, 0x0642, 0x06FF |
| B5 | No 0xF121 | Confirmed |
| B6 | WordArt as text-path properties; tables and BorderArt in Contents; connectors give a SolverContainer | Confirmed. Tables do leave a type-201 shape in Escher; BorderArt leaves a thick-lined rectangle. |
| B7 | Group space = page centre + 110,185,200 at every level | **Contradicted** for moved or resized groups. Nested levels are identity-mapped. |
| B8 | 3 drawings in big documents; depth = group depth + 4 | Confirmed |
| B9 | Publisher refuses a missing u32 | Confirmed |

## 15. What would still surprise an [MS-ODRAW] reader (round-2 additions to SPEC §5)

1. **Picture type and contents.**
   - The BLIP type can lie: a BlipPNG may contain a GIF.
   - Picture shapes are rectangles (type 1) with pib, not PictureFrames.
2. **The WMF rgbUid is not an MD4 of anything visible.** Never validate UIDs.
3. **Built-in pattern and texture fills are BLIPs whose BLIP tag is not 0xFF.**
   - The pattern's "name" (fillBlipName) is a label such as " 30%".
   - 2016 WordArt references a texture through fillBlip and lineFillBlip while fillType is solid. Use
     fillBlip only when fillType is 1-3.
4. **fBid = 1 on every complex property.** Decide on fComplex first.
5. **Boolean property sets are split between FOPT and TertiaryFOPT**, with disjoint fUse bits. Merge
   both; the Tertiary wins on conflict. Group shapes in 2016 have a Tertiary table and no FOPT.
6. **Undefined IDs in the Tertiary table**: 0x0295-0x029A (2016), 0x0640, 0x0642, 0x06FF. Skip them by
   their fixed 6-byte entry. They are never complex.
7. **IMsoArray nElemsAlloc > nElems** in 2007 files.
8. **Tables are msosptHostControl (201).**
   - BorderArt is invisible in Escher: a 33-pt white line stands in for it. Read Contents property
     0x09 instead.
   - Table cells are only in Contents.
9. **The group coordinate space is frozen at creation.**
   - Always map FSPGR to the anchor proportionally. Never subtract 110,185,200.
   - Nested groups share the outer group's space.
10. **Shape ids are not contiguous past 1024 shapes per drawing.** IDCL.cspidCur and FDGG.spidMax are
    "next free" (+1 against the spec).
11. **All user shapes of all pages and masters are in drawing id 1.**
    - Page membership comes from Contents (page chunk property 0x02, by 0x6801 sequence number), not
      from Escher.
    - Group shapes also carry a 0x6801.
12. **The drawing-index u32 is mandatory** for Publisher. A writer must emit it.

## 16. Still unknown after round 2

- How rgbUid is derived for WMF BLIPs.
- How COM CropLeft and CropBottom map onto the stored cropFrom* fractions.
- What 0x0295-0x029A, 0x0640, 0x0642 and 0x06FF mean. The values are always constant.
- What the 0x08xxxxxx colour values mean, and why the defaults differ between versions.
- Whether moving or resizing an inner group breaks the identity mapping between nested groups.
- Whether any publication type gives other than 3 drawings.
- Recolour (COM failed) and e-mail publications (COM failed) were not observed.
- The story id was not checked against the Quill SYID chunk.
