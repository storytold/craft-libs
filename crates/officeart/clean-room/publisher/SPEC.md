# Publisher Escher streams: how they depart from [MS-ODRAW] (observed)

Clean-room observation, 2026-12-11. Sources: the pub-format prose notes (ref/, logged in
sources.md), [MS-ODRAW] and [MS-CFB] on Microsoft Learn, the Publisher VBA docs, and .pub files
made for this study with Publisher on this machine. No Publisher reader or importer was consulted.
Starting assumptions are in 00-starting-assumptions.md. Where this spec contradicts them, this
spec is right.

## 0. Evidence base

| Saver | How driven | Files with Escher streams |
|---|---|---|
| Publisher 2016: COM `Version` 16.0, `Build` 20625, MSPUB.EXE 16.0.20625.20206 | `CreateObject("Publisher.Application.16")` | 28 (`files/p2016/p16_*.pub`) |
| Publisher 2007: COM `Version` 12.0, `Build` 4518, MSPUB.EXE 12.0.4518.1014 (Office12, x86) | `MSPUB.EXE /Automation`, then `GetObject(, "Publisher.Application")`, version checked each run | 26 (`files/p2007/p07_*.pub`) |

- Generators: `scripts/gen_pubs.vbs` and `scripts/gen_variants.vbs`. Run logs are
  `logs/gen_*.log`, and each one starts with an `APP Version=` line. Every file, with its SHA-256
  and how it was made, is listed in `files/MANIFEST.md`.
- Tools (stdlib Python, run with `python -I`): `scripts/cfb.py` (CFB reader written from
  [MS-CFB]); `scripts/escher_dump.py` (record dump, one `logs/dump_<file>.txt` per file);
  `scripts/summarise.py` (writes `logs/summary_publisher_saved.txt`);
  `scripts/check_pad_vs_dgid.py` (writes `logs/check_pad_vs_dgid.txt`); `scripts/crosscheck.py`
  (writes `logs/crosscheck.txt`; it checks anchors against Publisher's own COM rectangle and
  checks 0x6801 against the Contents chunk directory, using `scripts/contents_dir.py`).
- Black-box experiments on Publisher 2016: byte-patched copies of a Publisher-saved file
  (`scripts/patch_pads.py`, `scripts/reorder_drawings.py`), opened and re-saved with
  `scripts/open_resave.vbs`. Results are in `logs/open_resave_*.log`.
- Formats: SaveAs offers only `pbFilePublication` (1), `pbFilePublisher98` (2) and
  `pbFilePublisher2000` (3) as .pub formats (Microsoft Learn, PbFileFormat). There is no separate
  "2002/2003/2007" value. The current format was produced by both 2016 and 2007. The 98 and 2000
  formats were produced by both as well.
- Page: every document is Letter, 612 x 792 pt (`DOC` lines in the gen logs). COM positions are in
  points from the page's top-left corner. 1 pt = 12,700 EMU.

Notation: "recLen" is the u32 at header offset 4, i.e. the body length excluding the 8-byte
header ([MS-ODRAW] 2.2.1).

## 1. Q1: the 4 bytes after OfficeArtDggContainer / OfficeArtDgContainer

### 1.1 What the spec says
pub-format ch.4, "Records": "An OfficeArtDggContainer (0xF000) and an OfficeArtDgContainer
(0xF002) are each followed by 4 extra bytes that their length doesn't count. Skip them before
reading the next record. Their meaning is Unknown." There is no marker, so the claim is
**Reported**.

### 1.2 Observed layout (all 54 files with Escher, both versions)

`Escher/EscherStm` is laid out as:

| Order | Item | Size |
|---|---|---|
| 1 | OfficeArtDggContainer (0xF000), standard header, recLen counts only its children | 8 + recLen |
| 2 | u32 **D1** | 4 |
| 3 | OfficeArtDgContainer (0xF002) | 8 + recLen |
| 4 | u32 **D2** | 4 |
| 5 | OfficeArtDgContainer | 8 + recLen |
| ... | ... | ... |
| last | OfficeArtDgContainer, ending exactly at the end of the stream; **no u32 after it** | 8 + recLen |

Evidence:
- `logs/dump_p16_rect.txt` lines 53, 152, 171, 235. The u32 after the Dgg is 2, after the first
  Dg 1, after the second Dg 0. The third Dg ends at 1522, which is the stream length, and nothing
  follows it. `logs/dump_p07_rect.txt` lines 39, 115, 134 and 186 show the same for 2007.
- `logs/summary_publisher_saved.txt` lines 62-67: every one of the 54 files has the top level
  `F000 [2] F002 [1] F002 [0] F002`. The pictures appear only in EscherDelayStm.
- `logs/check_pad_vs_dgid.txt`: in every file the last record is a DgContainer with no trailing
  u32. No file has stray bytes after the last record.
- No gap or invalid header occurs **inside** any container (summary line 107). Every container's
  children sum exactly to its recLen. The extra bytes occur only at the top level of EscherStm.

So the spec is **confirmed in part and corrected**:
- **Confirmed:** 4 uncounted bytes follow the DggContainer, and follow every DgContainer except
  the last.
- **Contradicted:** "each DgContainer is followed by 4 bytes" is wrong for the last DgContainer.
  It has no trailing bytes in 54 out of 54 files. A reader that always skips 4 bytes after every
  0xF002 must clamp at the end of the stream.

### 1.3 The value: the drawing index of the *following* DgContainer
In every file the u32 equals **(drawing id of the next DgContainer) − 1**. The drawing id is the
recInstance of that container's OfficeArtFDG (0xF008), per [MS-ODRAW] 2.2.49. Publisher always
writes three drawings, in the order drawing id 3, 2, 1, so the values are always 2, 1, 0.
`logs/check_pad_vs_dgid.txt` last line: 171 out of 171 match, with 0 mismatches (54 Publisher
files plus the patched and re-saved ones).

Because the drawings always come in the order 3, 2, 1, two readings fit the saved files equally
well:
(a) the u32 is the drawing index of the DgContainer that follows (a prefix of that container);
(b) the u32 is a positional countdown, "how many DgContainers remain after the next one".

A controlled experiment on Publisher 2016 decides between them in favour of (a):

| Patched copy of p16_rect.pub | u32 values / following drawing ids | Publisher 2016 Open | Log |
|---|---|---|---|
| control (unchanged copy) | 2/3, 1/2, 0/1 | opens; 1 shape; re-saves | `logs/open_resave_control.log` |
| `swapTagged`: Dg 2 and Dg 3 swapped, each u32 still = its next drawing id − 1 | 1/2, 2/3, 0/1 | **opens**, shape intact; re-save writes the canonical order 3, 2, 1 again with u32s 2, 1, 0 | `logs/open_resave_reordered.log`; `logs/check_pad_vs_dgid.txt` lines 59-60 |
| `swapCount`: same swap, u32s kept positional (2, 1, 0) | 2/2, 1/3, 0/1 | **fails** (error 0x800706BE: the server call failed, apparently a crash) | `logs/open_resave_reordered.log` |
| any single u32 changed (+1, or 0x11111111), or all changed (0x11111111, 0xFFFFFFFF, reversed) | n/a | **fails**, "Publisher cannot open the file." One case (last u32 0 → 1) gave 0x80010105 (RPC server fault) | `logs/open_resave_patched.log` |

The patching method itself is shown to be byte-exact: an identity rewrite reproduces the file
(`logs/reorder_drawings.log`, last line).

Conclusions:
- The 4 bytes are **not padding**. They are a u32 that Publisher validates on load, and they
  belong to the DgContainer **after** them. A more accurate description is: "every
  OfficeArtDgContainer in EscherStm is preceded by a u32 holding its drawing index (FDG drawing id
  − 1)". This also explains why nothing follows the last DgContainer.
- Whether the index really means "drawing id − 1" or "position of this drawing in the FDGG's
  IDCL table" cannot be told apart. In every file the IDCL lists dgid 1, 2, 3 in that order
  (`logs/dump_p16_rect.txt` lines 6-8). **Unknown.**

### 1.4 Dependence on version, page count, stream
- **Version:** 2007 and 2016 behave identically (1.2 above). The 98 and 2000 formats, saved by
  either version, have no Escher drawing. Publisher 2016 omits the `Escher` storage entirely.
  Publisher 2007 writes `Escher/EscherStm` and `Escher/EscherDelayStm` as zero-length streams
  (`logs/dump_p07_rect_p2000.txt` vs `logs/dump_p16_rect_p2000.txt`). In both cases Contents
  starts `E8 AC 22 00`. A reader must treat a zero-length EscherStm as "no drawing".
- **Pages, masters, shapes:** the number of DgContainers is always 3. This held for 1, 2, 3 and 12
  pages, 1 or 2 master pages, a two-page spread, a web publication, tables, WordArt, a deleted
  shape, groups and 10 shapes. All page and master shapes live in the drawing with id 1 (for
  example `logs/dump_p16_two_pages.txt`, `logs/dump_p16_master_rect.txt`). So the u32 values were
  2, 1, 0 in every file. Values above 2 were never observed.
- **EscherStm vs EscherDelayStm:** EscherDelayStm has no extra bytes. Two BLIPs follow each other
  directly, with the second header right at the first's counted end
  (`logs/dump_p16_two_pictures.txt` lines 307 and 310; the same in p07).

### 1.5 "Always skip" vs "skip only if the next 8 bytes aren't a valid header"
- In every observed file both strategies produce the same parse. For each of the 162 inter-record
  u32s in Publisher-saved files, the 8 bytes at the counted end (u32 + the next container's
  first 4 bytes) do not form a valid header, and the 8 bytes after skipping 4 do. See
  `as_hdr_noskip=False as_hdr_skip4=True` on every `TOPEND F000/F002` line of the dumps. A valid
  header here means recType 0xF000-0xFFFF, recVer 0xF exactly for containers, and recLen within
  the stream.
- Why they agree: read as a header, the u32 places its high 16 bits in the recType field. A small
  index (0-2 here) gives recType 0x0000, which [MS-ODRAW] 2.2.1 forbids. The two strategies could
  only disagree if the index were 0xF0000000 or more, i.e. above 4 billion drawings, or if a writer
  omitted the u32.
- The evidence that decides the question is therefore not the byte pattern but 1.3: Publisher
  requires the u32 and checks its value, so it is part of the format. Every Publisher-written
  stream has it before every DgContainer. A conditional skip gains nothing on Publisher files. It
  only matters for files from other writers that omit the u32, and Publisher itself refuses to
  open those, because any change to the u32 makes it refuse the file.

## 2. Q2: layout of OfficeArtClientAnchor (0xF010) and OfficeArtClientData (0xF011)

### 2.1 What the spec says
Ch.4, "Records": "The content of an OfficeArtClientAnchor (0xF010) and of an OfficeArtClientData
(0xF011) starts with a u32 that repeats the record's length. After it comes a list of (u16 ID, u32
value) pairs, up to the end of the record." **Reported.** [MS-ODRAW] 2.2.14 leaves both records
"as specified by the host application", so this is Publisher's own layout rather than a departure
from a defined one.

### 2.2 Observed (all 54 files, 208 x 0xF010, 104 x 0xF011)

| Offset in body | Size | Field |
|---|---|---|
| 0 | 4 | u32 = **recLen** (the body length from the header, which includes these 4 bytes; not recLen + 8) |
| 4 + 6k | 2 | u16 ID |
| 6 + 6k | 4 | u32 value (signed s32 for the anchor coordinates) |

- The leading u32 equals recLen in 208 out of 208 anchors and 104 out of 104 client data records
  (`logs/summary_publisher_saved.txt` lines 69-72).
- recLen − 4 is always a multiple of 6, so there are never any trailing bytes (lines 74-77).
- The smallest record is recLen = 4: the u32 with **zero pairs**. 54 of these occur, all in drawing
  3 (lines 81, 90, 95). Example: `logs/dump_p16_rect.txt` line 108.
- Header: recVer is always 0xA. recInstance is **0x015 in every 2007 file and 0x01A in every 2016
  file**, on all three record types 0xF00D/0xF010/0xF011 (lines 86-96). Meaning **Unknown**; it
  may track the saving release. A reader should ignore both fields.
- **Confirmed** (54 files, 2 versions): the leading u32 = recLen, followed by whole 6-byte pairs
  up to recLen.

### 2.3 IDs, order, counts

| Record | Where | Pairs (in file order) | Count |
|---|---|---|---|
| 0xF010 | top-level shape or group on a page or master (drawing 1) | 0x2001, 0x2002, 0x2003, 0x2004 | 100 |
| 0xF010 | drawing 3, shape type 1 (rectangle) | none (recLen 4) | 54 |
| 0xF010 | drawing 3, shape type 20 (line) | 0x2001 only, value always 1 | 54 |
| 0xF011 | every shape that has one, including group children | 0x6801 only | 104 |
| 0xF00D (OfficeArtClientTextbox), text boxes and table | drawing 1 | 0x2001 only (see 3.4) | 12 |

Sources: `logs/summary_publisher_saved.txt` lines 79-105. The IDs always appear in ascending
order, and no other IDs occurred. Group children have 0xF011 but no 0xF010; they carry an
OfficeArtChildAnchor (0xF00F) instead (`logs/dump_p16_group.txt` lines 243-247 and 292-296).

## 3. Q3: meanings of the pair IDs

### 3.1 What the spec says (ch.4 "Shapes", "Position on the page", "Groups")
| ID | Record | Spec meaning | Spec mark |
|---|---|---|---|
| 0x2001 | 0xF010 | Left, s32 EMU | Reported |
| 0x2002 | 0xF010 | Top, s32 EMU | Reported |
| 0x2003 | 0xF010 | Right, s32 EMU | Reported |
| 0x2004 | 0xF010 | Bottom, s32 EMU | Reported |
| (all four) | 0xF010 | origin at the page centre, x right, y down; "if a start is greater than its end, swap them" | Reported |
| 0x6801 | 0xF011 | the shape's sequence number in Contents; "a shape container without it isn't drawn" | Reported |
| 0x6801 | 0xF011 | for a group: identifies the group in Contents, where it is listed on a page; children are not listed on pages | Reported |

The spec names no other IDs, and says nothing about 0xF00D.

### 3.2 Results

| Meaning | Status | Evidence |
|---|---|---|
| 0x2001-0x2004 = left, top, right, bottom, s32 EMU from the page centre, y down | **Confirmed** | `logs/crosscheck.txt` TOTALS (line 162): 63 out of 63 unrotated anchors equal Publisher's COM rectangle converted as `(left − 306 pt)·12700, (top − 396 pt)·12700, (left + w − 306)·12700, (top + h − 396)·12700`. The ch.7 experiment (1-inch square at the top-left corner) gives exactly (−3886200, −5029200, −2971800, −4114800): `logs/dump_p16_rect.txt` lines 228-231. Moving by (+72, +144) pt changes only L/R by +914400 and T/B by +1828800 (crosscheck line 24). Resizing to 144 x 36 changes only R and B (line 28). |
| The anchor carries no page or master information | **Confirmed** | The same rectangle on page 1, page 3 or master page 1 has identical anchor values (crosscheck lines 13, 15, 20). A page-2 shape has page-relative coordinates (line 66). Which page a shape is on is recorded only in Contents (see 0x6801). |
| "If a start is greater than its end, swap them" | **Untested / never triggered** | No file had L > R or T > B. A triangle flipped horizontally and vertically keeps L < R and T < B; the flips go into the FSP flags 0xC0 instead (`logs/dump_p16_flipped.txt`, `flags=0x00000AC0`; crosscheck line 4). |
| At 90° rotation the anchor holds the rectangle turned about its centre | **Confirmed** (one file) | `p16_rot90`: COM 144 x 36 at (36, 36) pt, Rotation 90 (FOPT 0x0004 = 0x005A0000). The anchor is the 36 x 144 box with the same centre (−2743200, −5257800, −2286000, −3429000). Crosscheck line 32 flags MISMATCH against the *unrotated* COM rectangle, which is expected. At 30° the anchor is the unrotated rectangle (crosscheck line for p16_rect_rot30, OK). |
| 0x6801 = sequence number of the shape's chunk in the Contents chunk directory | **Confirmed** | 104 out of 104 values index a directory entry of a shape-like type: 0x01, 0x10 table, 0x20 WordArt, 0x30 group (crosscheck TOTALS `dir_ok=104 dir_bad=0`). For top-level shapes it also equals Publisher's COM `Shape.ID` (64 out of 64). The page chunk (type 0x43) whose shape list contains it is the page or master the shape is on, e.g. two_pages: 296 on page chunk 266, 297 on page chunk 293 (crosscheck line 66). |
| Group: 0x6801 is listed on a page, children are not | **Confirmed** | `p16_group`: the group's 0x6801 = 295 (Contents type 0x30) is on page chunk 266. The children 293 and 294 (type 0x01) are on no page chunk, and their directory parent is 295 (crosscheck lines 6-12; `scripts/contents_dir.py` output). |
| "A shape container without 0x6801 isn't drawn" | **Consistent, not tested** | The only SpContainers without 0xF011 are the group-root shapes (flags 0x005, no anchor) and the two shapes in drawing 3 and the one in drawing 2, none of which COM reports as a page shape. Drawing nothing for them matches what Publisher shows (a blank page for `p16_blank`), but rendering was not compared. |

### 3.3 IDs the spec does not explain
| ID | Record | Observation | Status |
|---|---|---|---|
| 0x2001 alone, value 1 | 0xF010 of the line shape (type 20) in drawing 3 | present in all 54 files, value always 1 | **Unknown** |
| (no pairs) | 0xF010 of the rectangle in drawing 3 | all 54 files | **Unknown** |

### 3.4 In passing: OfficeArtClientTextbox (0xF00D) uses the same layout
Every 0xF00D seen (12) is: u32 = recLen (10), then one pair 0x2001 = a small integer. With two
**linked** text boxes both carry the **same** value (2 and 2 in `logs/dump_p16_linked_text.txt`
lines 246 and 311). The unlinked control carries different values (2 and 3:
`logs/dump_p16_unlinked_text.txt` lines 246 and 311). 2007 shows the same pattern (1/1 vs 1/3).
This is consistent with it being the id of the text story the box displays, but that was not
checked against the Quill stream. **Partly established:** the layout is confirmed; the "story id"
meaning is inferred.

## 4. Other departures noticed in passing (not hunted)

- **Pictures:** OfficeArtFBSE.foDelay is a byte offset into EscherDelayStm. The second picture's
  FBSE has foDelay 0x1C1 = 449, which is where its BLIP starts (`logs/dump_p16_two_pictures.txt`
  lines 11, 13, 307). So the ch.4 "Uncertain" note is correct that foDelay gives a direct link, at
  least for these files. Identical pictures are stored once, with cRef 2.
- **Group coordinate space:** for a group on the page, OfficeArtFSPGR and the children's
  OfficeArtChildAnchor use page-centre EMU plus 110,185,200 (120.5 in) on both axes. The group
  anchor is (−3886200, −5029200, …) while FSPGR is (106299000, 105156000, …):
  `logs/dump_p16_group.txt` line 185 and the group anchor just after it. The same holds in 2007.
  Only one group file per version, so this is an observation, not a rule.
- **Top group shape:** the first SpContainer in each drawing's SpgrContainer has FSPGR
  (0, 0, 0, 0) and FSP flags 0x005 (group | patriarch). The drawing with id 2 holds one shape
  (rectangle, flags 0xC00) directly in the DgContainer, outside the SpgrContainer, which
  [MS-ODRAW] 2.2.13 allows.
- **Version marker in client records:** recInstance 0x015 (2007) vs 0x01A (2016); see 2.2.
- **Zero-length Escher streams** in 98/2000-format files saved by 2007; see 1.4.

## 5. Recommended reader behaviour

1. **Top level of EscherStm:** read one OfficeArtDggContainer. Then, while at least 4 bytes
   remain: read a u32 *drawing index*, then an OfficeArtDgContainer. Stop when the stream ends.
   Do not expect a u32 after the last DgContainer. Equivalent rule: "after 0xF000 and after each
   0xF002, skip 4 bytes if any bytes remain."
2. **Skip strategy:** always skip, i.e. treat the u32 as a structural field. Optionally, for
   robustness against other writers, fall back to not skipping when the 4 bytes plus the next 4
   bytes form a valid header (recType 0xF000-0xFFFF) and the 4 bytes after them do not. On
   Publisher files this fallback never fires (1.5).
3. **Validation of the index (optional):** expect it to equal the following FDG's drawing id − 1.
   A mismatch means a file Publisher itself would refuse (1.3). A lenient reader can warn and go
   on, because nothing in the drawing depends on the value for display.
4. **Do not apply the extra-u32 rule anywhere else:** not inside containers, not in
   EscherDelayStm, not after other record types (no gap found anywhere else, summary line 107).
5. **0xF010 / 0xF011 / 0xF00D bodies:** require recLen ≥ 4 and read u32 `n`. Accept the record
   only if `n == recLen`; otherwise treat the body as opaque and keep the anchor unknown. Then read
   `(recLen − 4) / 6` pairs. If `(recLen − 4) mod 6 ≠ 0` (never observed), ignore the tail. Never
   read past recLen. Allow zero pairs. Look values up by ID, not by position: unknown IDs must be
   ignored, and records with only some of 0x2001-0x2004 occur.
6. **Anchors:** treat 0x2001-0x2004 as s32 EMU from the page centre. Normalise with min/max
   (harmless; a swapped pair was never seen). At rotations of 45°-135° and 225°-315°, un-turn the
   box about its centre.
7. **Zero-length or missing EscherStm:** no drawing. Expected for 98/2000-format files.

## 6. Still unknown

- Whether the drawing-index u32 means "drawing id − 1" or "index into the FDGG IDCL table" (they
  coincide in every file).
- Whether any Publisher version or document type writes a number of drawings other than 3. None
  of 27 document variants (25 of them also made in 2007) did, so u32 values above 2 were never observed.
- Publisher versions other than 2007 and 2016 (2002, 2003, 2010, 2013, 2019+) were not
  available.
- What drawing 3 (a rectangle with an empty anchor and a line with anchor {0x2001: 1}) and
  drawing 2 (one rectangle outside the group tree) are for. The meaning of the lone
  0x2001 = 1 is unknown.
- The meaning of recVer 0xA and recInstance 0x015/0x01A on the client records.
- Whether Publisher accepts a *missing* u32 (removing it changes the stream length; not tried).
- Whether the start > end swap rule is ever needed.
- The page-background experiment failed: COM said "Page does not have background", so
  `*_page_background.pub` is in effect a blank document.

---

Round 2 (pictures, property tables, shape records, groups, sizes, leftovers) is in **SPEC-2.md**,
sections 7-16. One round-1 statement is revised there: the group "+110,185,200" offset (§3 here)
holds only for a freshly made group. A moved or resized group keeps its old FSPGR, so readers must
map FSPGR to the anchor proportionally (SPEC-2.md §11).
