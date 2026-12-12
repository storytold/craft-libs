# 00 - Starting assumptions (written before reading any source)

Written 2026-12-11 ~20:34 local, before opening the pub-format notes, [MS-ODRAW],
[MS-CFB] or any .pub file. Every item below is UNVERIFIED. This file is not edited
afterwards; corrections live in SPEC.md.

## Container / file

- A1 (unverified) A .pub file is a Compound File Binary (CFB / OLE2) container.
- A2 (unverified) It holds storages/streams named roughly "Contents", "Quill/QuillSub/CONTENTS",
  "Escher/EscherStm", "Escher/EscherDelayStm", plus SummaryInformation streams.
- A3 (unverified) Publisher 2016 saves a "current" format shared by 2003-2016 (maybe 2007+), and
  SaveAs offers older formats such as Publisher 98 and Publisher 2000 via a PbFileFormat enum.
- A4 (unverified) Publisher 2007 may or may not be truly installed; `Publisher.Application.12` may
  resolve to 2016.

## OfficeArt records ([MS-ODRAW] as I remember it)

- A5 (unverified) Each record has an 8-byte header: u16 (recVer low 4 bits, recInstance high 12),
  u16 recType, u32 recLen = body length excluding the header.
- A6 (unverified) recVer 0xF marks a container; containers' bodies are a sequence of records.
- A7 (unverified) 0xF000 = OfficeArtDggContainer, 0xF002 = OfficeArtDgContainer,
  0xF003 = SpgrContainer, 0xF004 = SpContainer, 0xF006 = FDGG, 0xF008 = FDG, 0xF009 = FSPGR,
  0xF00A = FSP, 0xF00B = FOPT, 0xF010 = ClientAnchor, 0xF011 = ClientData,
  0xF001 = BStoreContainer, 0xF007 = FBSE, 0xF01x = blips, 0xF11E split menu colors,
  0xF122 tertiary FOPT.
- A8 (unverified) In standard [MS-ODRAW], ClientAnchor and ClientData bodies are host-defined
  (Word/Excel/PowerPoint each define their own), so Publisher having its own layout is expected.

## The claims under test

- A9 (unverified) The 4-byte pad after 0xF000/0xF002 probably exists in at least some files
  (otherwise nobody would have written it down), but I do not know its value; I guess zero.
- A10 (unverified) The leading u32 in 0xF010/0xF011 probably equals the body length (recLen),
  since "repeating the record length" most naturally means recLen.
- A11 (unverified) Pair IDs likely encode things like anchor rectangle coordinates (EMU or
  Publisher units), a shape/object id linking to the Contents stream, page number.
- A12 (unverified) EscherDelayStm probably holds blip (image) data referenced by FBSE delay
  offsets, and may contain no DgContainer at all.

## Tooling

- A13 (unverified) Publisher COM supports Documents.Add / NewDocument, Pages(1).Shapes.AddShape,
  AddTextbox, AddPicture, Document.SaveAs(Filename, Format), Application.Quit.
- A14 (unverified) A minimal CFB reader (header, DIFAT, FAT, mini FAT, directory) is ~150 lines of
  stdlib Python.

---

# Round 2 assumptions (added 2026-12-11, before any round-2 work; text above is unedited)

All UNVERIFIED at the time of writing.

- B1 Publisher stores pictures as BLIPs only in EscherDelayStm, with 36-byte FBSEs in the BStore
  (no embedded BLIPs, cbName 0), as seen for DIB in round 1.
- B2 PNG and JPEG are kept as the original file bytes; GIF becomes PNG; TIFF may become PNG or stay TIFF;
  8-bit BMP stays DIB; EMF/WMF are stored deflate-compressed with an [MS-ODRAW] metafile header.
- B3 A deleted picture leaves an FBSE with cRef 0 (maybe with its BLIP still in the delay stream).
- B4 Publisher uses mostly [MS-ODRAW]-defined property IDs; the tertiary table holds the per-side
  border IDs 0x0540-0x0642 (named in pub-format ch.4) and the 0x0295-0x029A range, which may not be in
  [MS-ODRAW] 2.3.
- B5 The 0xF121 secondary table is never used by Publisher.
- B6 WordArt is stored as Escher text-path properties (geometry text), tables and BorderArt only in
  Contents; connectors produce a SolverContainer in the page drawing.
- B7 The group coordinate space is page-centre EMU + 110,185,200 at every nesting level; nested
  child anchors are in the immediate parent's FSPGR space.
- B8 A 500-shape document still has 3 DgContainers; nesting depth is bounded by group depth + 4.
- B9 Publisher refuses a stream with the drawing-index u32 removed.
