# What the packager puts in `\1Ole10Native`

[MS-OLEDS] §2.3.6 gives this stream as a size and "native data", and leaves the data to the program
that wrote it. No Microsoft specification found describes the Windows packager's data. This record
says how the layout in `src/lib.rs` came about and what supports it.

## What this record is not

[The format procedure](../../../docs/clean-room.md) asks for starting assumptions committed before
any source is read, a plan the maintainer approves, and a freeze before verification. None of that
happened here. The reader was written first, for storytold/wordcraft#11902, and this record was made
afterwards. A maintainer decides whether it is enough or the layout is to be derived again.

- The code and this record were written by an AI agent. The layout came from its general knowledge of
  the format on 2026-12-26, before any lookup. It can't name the documents that knowledge came from.
- No implementation's source was opened or searched in this work. One search summary quoted a few
  facts from one (17:53 in the log). They were already in the code and were not used to change it.

## The layout

All numbers are little-endian. "ANSI" is a Windows code page that the stream does not name.

| Field | Form | Support |
|---|---|---|
| Size of the rest | 32 bits | [MS-OLEDS] §2.3.6; sample |
| First marker, 2 | 16 bits | API documentation ("usually 0x0002"); sample |
| Label | ANSI, ends in a NUL | API documentation (the field); sample (the form) |
| Source path | ANSI, ends in a NUL | the same |
| Reserved, 0 | 16 bits | API documentation ("mostly 0x0000"); sample |
| Second marker, 3 | 16 bits | API documentation ("unknown"); sample |
| Temporary path | 32-bit count, then ANSI with its NUL counted | API documentation (the field); sample (the form) |
| File | 32-bit count, then the bytes | the same |
| Temporary path, label, source path | each a 32-bit count of UTF-16 units, then the text, no NUL | API documentation (that some packages have them); sample (order and form) |

One sample can't tell the last two 16-bit numbers from one 32-bit number of 0x00030000. The reader
gives the same result either way for every stream it accepts, unless the reserved part is not 0.

Reader policy, not format facts: a stream with other markers is refused, because no sample shows what
follows them; the UTF-16 texts are optional, and are all ignored when one is cut off, or one by one
when empty; the ANSI texts are read as Windows-1252; the size is not checked against the stream; the
file's count is trusted when that many bytes are there.

## The sample

One private file, never committed: a `.docx` saved by Microsoft Word 16 on Windows, holding a text
file made in Notepad and embedded with Word. A contributor made it. It is not published because the
paths in it hold a user name. The object in it is `word/embeddings/oleObject1.bin`, 11,264 bytes,
SHA-256 `f2ade02d83c3ee55729b8266abac13fed4200fdf3368fb88b5c7a2dad4e13422`.

[`walk.py`](walk.py) reads one such object with the layout above and prints lengths and yes/no
answers, no text. [Its output for the sample](logs/word16-notepad-file.txt) shows that:

- the size is exactly the rest of the stream;
- every field ends where the next one starts, and the last one ends the stream;
- each UTF-16 text is the same as the ANSI one of the same name.

The sample was read after the code was written. The code was not changed to fit it. The crate's tests
use streams built in the test code from made-up names and data, not this file.

## What is not known

- Objects made by other versions of Word, by other programs, or on a Mac.
- The markers of a linked file, and so whether the reader refuses one.
- Any other value of the two markers.
- Which writers leave the UTF-16 texts out.

## Source log

UTC, in order. The pages for the Office stream names, Excel 5.0 and Microsoft Graph
are listed for completeness.

| Time | Lookup | Taken |
|---|---|---|
| 2026-12-26 19:39 | none: the layout was written into a script that builds test documents | |
| 2026-12-26 20:26 | none: the first reader, in WordCraft | |
| 2026-12-27 17:50 | the sample, printed field by field | the layout above holds |
| 17:53 | search: `Ole10Native stream structure "Packager" label original path temp path data size format documentation MS-OLEDS OLENativeStream` | the two pages opened at 17:54. The summary also quoted a mirror of Apache POI's `Ole10Native.java` (Apache-2.0): a total size, a 2-byte flags field that is usually 0x0002, a label that ends in a zero. The mirror was not opened |
| 17:53 | search: `Microsoft documentation OLE Package object "\1Ole10Native" embedded file display name source path unicode strings byte layout specification forensics` | nothing new |
| 17:54 | [Apache POI API documentation, `Ole10Native`](https://poi.apache.org/apidocs/dev/org/apache/poi/poifs/filesystem/Ole10Native.html) | the names and descriptions of the fields |
| 17:54 | [[MS-OLEDS] §2.3.6](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-oleds/cc825ec3-f0ed-4023-97f6-13c323ac1172) | the stream's name, the size and the native data |
| 17:56 | search: `Excel 5.0/95 BIFF5 workbook stream named "Book" compound file, Excel 97 BIFF8 stream named "Workbook" file format documentation` | the page opened at 17:59 |
| 17:59 | [PRONOM fmt/59](https://www.nationalarchives.gov.uk/PRONOM/fmt/59) | an Excel 5.0/95 workbook is a `Book` stream |
| 17:59 | search: `MS-DOC 2.1.1 "WordDocument Stream" MS-XLS 2.1.2 "Workbook Stream" MS-PPT 2.1.2 "PowerPoint Document Stream" openspecs section numbers` | the sections of the three streams |
| 18:02 | [[MS-XLS] Workbook Stream](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/f682f4b0-8c6b-444e-83f8-52d156f1e8ba), [[MS-PPT] PowerPoint Document Stream](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ppt/1fc22d56-28f9-4818-bd45-67c2bf721ccf) | the two names |
| 2026-12-28 01:25 | review of the pull request: [[MS-OGRAPH] §2.1.7.3](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ograph/c749013d-8f72-4a93-b2b2-92742fa2f2ea), [§2.3.2](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ograph/353a8f1b-6b7b-4926-af5e-9b114a1bf85d), [§2.4.13](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ograph/34aca0bb-b2e7-49a1-99fb-083c54d70d04), [[MS-XLS] §2.4.21](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/4d6a3d1e-d7c5-405f-bbae-d01e9cb79366) | a Graph chart's stream name, the number of its first record, and the versions of the two programs |
