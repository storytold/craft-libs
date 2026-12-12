# Clean-room record: Publisher's OfficeArt

The record behind `src/publisher.rs` (storytold/craft-libs#8100), kept as
[`docs/clean-room.md`](../../../../docs/clean-room.md) asks.

## How it was made

Publisher's `.pub` layout is documented only by the pub-format notes
(<https://alehel.github.io/pub-format/>, prose, every statement marked *Reported* or *Uncertain*),
which were themselves written from studying another importer. To keep this crate clean on both sides:

- **Observation, black box.** One session drove Microsoft Publisher 2007 (12.0.4518) and
  Publisher 2016 (16.0.20625) through COM, made test documents with controlled differences, and
  dumped their `Escher` streams with its own standard-library Python. It read only the pub-format
  notes' prose, [MS-ODRAW] and [MS-CFB] on Microsoft Learn, and Microsoft's Publisher VBA
  documentation. It read no Publisher reader or importer and no code of this repository. It wrote
  only this record.
- **Implementation.** A different session wrote `src/publisher.rs` from `SPEC.md` and `SPEC-2.md`
  alone. It never ran Publisher or read its install, and read no Publisher reader or importer.

## Files

| File | What it is |
|---|---|
| `00-starting-assumptions.md` | Written before any source was opened (round 1), then a dated round-2 block written before round 2's work. Never edited otherwise. |
| `sources.md` | Every page opened and search run, in order, with what was taken. |
| `SPEC.md` | Round 1: the drawing index (§1), the client-record layout (§2), the pair ids (§3), recommended reader behaviour (§5). |
| `SPEC-2.md` | Round 2: pictures, property tables, shape records, groups, sizes, and the index being mandatory (§13). |
| `MANIFEST.md` | Every sample file by name, how it was made, the Publisher version that saved it, and its SHA-256. |
| `scripts/` | The generators (VBScript driving Publisher) and the analysis tools (Python standard library, run with `python -I`). |
| `logs/` | The outputs the specs cite by file and line. |

## Not committed

- **The sample `.pub` files and their picture inputs** (about 29 MB): listed in `MANIFEST.md` with
  their hashes. `scripts/gen_*.vbs` and `scripts/make_inputs*.{py,ps1}` regenerate them, given
  Publisher.
- **The copies of the specification pages** the observer saved while reading (Microsoft Learn and
  the pub-format notes). They're other people's documents; `sources.md` names each one.

The paths in the scripts and logs are the observer's working folder (`observe/`), whose layout
this folder keeps, apart from `files/` and `ref/`, which `.gitignore` keeps out of a commit.

The scripts and logs are kept as they were run, so the logs match the scripts that wrote them;
they are a record, not maintained tools. Errors found in the specs later are corrected in place,
struck through and marked "corrected after review", never silently rewritten.
