# Source log

Every URL opened and search run, in order. Times are local (UTC-5), 2026-12-11.

| # | Time | Source / query | Looking for | Took |
|---|------|----------------|-------------|------|
| 1 | 20:34 | curl https://alehel.github.io/pub-format/ (saved ref/index.html, text ref/index.txt) | Overview, confidence levels, chapter list | Confidence scale (Reported/Uncertain/Confirmed/Unknown; unmarked = Reported); version table (2000 format has no Escher). Prose only, no code. |
| 2 | 20:34 | curl .../spec/01-container.html, 02-contents.html, 04-drawing.html, 06-older-versions.html, 07-open-questions.html (saved under ref/, .txt conversions alongside) | Ch.4 Escher claims, ch.7 experiments, ch.2 sequence numbers, ch.1 version detection | Ch.4 "Records" claims (pad after F000/F002, Reported, meaning Unknown; F010/F011 leading u32 + (u16,u32) pairs, Reported); ch.4 IDs 0x2001-0x2004 (anchor L/T/R/B EMU from page centre), 0x6801 (client data = Contents sequence number); ch.7 coordinate and sequence-number experiments; ch.2 page chunk shape list / master page ref. Prose only, no implementation code seen. |
| 3 | 20:35 | MS Learn fetch: learn.microsoft.com/en-us/office/vba/api/publisher.pbfileformat | SaveAs format enum | pbFilePublication=1, pbFilePublisher98=2, pbFilePublisher2000=3 (others are HTML/RTF/text). No 2002/2003/2007 format value exists in the enum. |
| 4 | 20:35 | MS Learn fetch: .../office/vba/api/publisher.document.saveas | SaveAs signature | SaveAs(FileName, Format, AddToRecentFiles); overwrites without prompting. |
| 5 | 20:35 | MS Learn search "MS-ODRAW OfficeArtClientAnchor OfficeArtClientData OfficeArtDgContainer record header" and "[MS-ODRAW] OfficeArtClientAnchor record recType 0xF010 host application" | ODRAW page URLs | Nothing useful (OpenXML SDK / unrelated pages). Took nothing. |
| 6 | 20:36 | curl learn.microsoft.com/en-us/openspecs/office_file_formats/ms-odraw/toc.json (ref/odraw_toc.json); a guessed GUID URL returned 404 (deleted) | ODRAW section GUIDs | Section URLs for 2.2.1, 2.2.12, 2.2.13, 2.2.14 etc. |
| 7 | 20:36 | curl + MS Learn fetch: [MS-ODRAW] 2.2.14 OfficeArtSpContainer, 2.2.12 OfficeArtDggContainer, 2.2.13 OfficeArtDgContainer, 2.2.1 OfficeArtRecordHeader (raw HTML in ref/odraw_*.html) | Record header rules, container contents, client anchor/data definition | recVer 0xF for containers; recType MUST be 0xF000-0xFFFF; recLen of container = sum of children incl. their headers; Dgg/Dg recInstance MUST be 0. clientAnchor/clientData are "as specified by the host application" (only MS-PPT/MS-DOC layouts given) - so ODRAW defines no Publisher layout. Nothing about a trailing pad. |
| 8 | 20:37 | curl .../ms-cfb/toc.json (ref/cfb_toc.json); MS Learn fetch [MS-CFB] 2.2 Compound File Header, 2.6.1 Directory Entry | Fields for my own CFB extractor | Header layout, DIFAT, sector shift, mini cutoff 4096, directory entry layout (128 bytes, name, type, siblings, child, start sector, size). FAT/mini-FAT chain semantics (ENDOFCHAIN 0xFFFFFFFE, FREESECT 0xFFFFFFFF, mini sector 64) from [MS-CFB] 2.1/2.3/2.4 as I already know them. |
| 9 | 20:36-21:05 | (no further external sources) | - | All remaining facts come from .pub files made on this machine with Publisher 2016 and 2007 and from my own scripts (see files/MANIFEST.md, scripts/, logs/). |

## Notes

- Nothing under C:\src was read except this observe/ folder. In particular the sibling files
  `_Tasks/officeart-pub-quirks/README.md` and `CLAIM.md` were seen in a directory listing but not opened.
- Clean-room incidents: none. No page showed implementation code of a Publisher reader. The pub-format
  pages fetched contain prose and tables only. The MS Learn search results (row 5) were OpenXML SDK /
  unrelated pages, not Publisher readers.
- Publisher 2016's MSPUB.EXE reported file version 16.0.20625.20206 (the brief said .20174).

## Round 2 (2026-12-11, from 20:54)

| # | Time | Source / query | Looking for | Took |
|---|------|----------------|-------------|------|
| 10 | 20:55 | (re-read local copy) ref/02-contents.txt | Where a shape's story id lives (R6c) | Shape chunk property 0x27 = story ID of the text the shape shows (Reported); table chunk 0x27 likewise. |
| 11 | 20:55 | curl https://alehel.github.io/pub-format/spec/03-text.html (ref/03-text.html, .txt) | Story ids in Quill (R6c) | SYID chunk lists story IDs; stories referenced by Contents shape property 0x27. Prose only, no code. |
| 12 | 20:57 | curl MS-ODRAW 2.3 property-set overview pages (27, ref/odraw23/*.html) | Property ID lists | Overview pages hold no tables; took only the section list. |
| 13 | 20:58 | curl all 552 MS-ODRAW 2.3.x.y property pages (ref/odraw23/p/, index ref/odraw23/props.txt); extracted to ref/odraw23/opids.tsv | Every defined property ID with fBid/fComplex | 479 property pages give "opid.opid MUST be 0x....", fBid and fComplex; 73 are *_complex data pages / reserved421 without an opid. |
| 14 | 21:05 | curl MS-ODRAW 2.1.4, 2.2.7-2.2.11, 2.2.15, 2.2.16, 2.2.18, 2.2.20, 2.2.23-2.2.32, 2.2.51 (ref/odraw22/*.html, .txt) | BLIP, FBSE, metafile header, FOPT, IMsoArray, SolverContainer layouts | BLIP recInstance values (EMF 0x3D4/5, WMF 0x216/7, JPEG 0x46A/B, 0x6E2/3, PNG 0x6E0/1, DIB 0x7A8/9, TIFF 0x6E4/5), recLen = data + 17/33 (bitmap) or + 50/66 (metafile); tag MUST be 0xFF; metafile header fields; FBSE 36 bytes + name (+ embedded BLIP); cRef 0 = empty slot; IMsoArray nElems/nElemsAlloc/cbElem (0xFFF0 = 4). |
| 15 | 21:09 | curl MS-ODRAW 2.2.36 OfficeArtFConnectorRule, 2.2.46 OfficeArtIDCL, 2.2.47 OfficeArtFDGG, 2.2.48 OfficeArtFDGGBlock, 2.4.1 MSOBLIPTYPE, 2.4.11 MSOFILLTYPE, 2.4.24 MSOSPT (ref/odraw2x/*.html, .txt) | Connector rule fields, ID-cluster rules, BLIP/fill/shape enums | FConnectorRule = ruid, spidA, spidB, spidC, cptiA, cptiB (recVer 1, recLen 0x18); IDCL.cspidCur "if less than 0x400, the largest shape identifier currently assigned in this cluster"; FDGG.cidcl = IDCL count + 1; MSOBLIPTYPE 0x02 EMF ... 0x07 DIB, 0x11 TIFF, 0x12 CMYK JPEG; MSOFILLTYPE 0-9; MSOSPT names (0 NotPrimitive, 1 Rectangle, 2 RoundRectangle, 12 Star, 32 StraightConnector1, 33 BentConnector2, 75 PictureFrame, 136 TextPlainText, 201 HostControl "SHOULD NOT be used", 202 TextBox). |

Round-2 notes: no clean-room incidents. Every page fetched in round 2 was an [MS-ODRAW] page on
learn.microsoft.com or a pub-format prose page. pub-format ch.2 mentions libmspub's behaviour by name in
prose (e.g. "libmspub skips a page that has no shapes"); that is prose in an allowed source, not code, and
I did not follow it anywhere. Nothing under C:\src outside observe/ was read.
