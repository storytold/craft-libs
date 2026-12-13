# craft-prproj

Premiere project files (`.prproj`): a bounded reader for the gzip or plain project XML. Bytes in,
an app-free `Document` out, with exact times; and `import`, which maps that document onto
craft-timeline's shared `interchange::Project`, the model its FCP7 XML, FCPXML and OTIO readers
fill. Value ranges, finding media on disk, and which sequence to open stay in the application.

`expand`, `set_field` / `apply_patches`, and `encode` rewrite text of fields that already exist
under an `ObjectID` or `ObjectUID`, then write gzip or plain bytes in the same form as opened.
Unmodeled siblings stay in the XML. This is not a greenfield exporter: it does not build a new
Premiere project from an interchange `Project`.

```rust
let mut report = craft_prproj::Report::default();
let document = craft_prproj::read(&bytes, Some("/path/to/project folder"), &mut report)?;
for sequence in &document.sequences {
    println!("{}: {} tracks", sequence.name, sequence.tracks.len());
}
```

No file or network access: callers pass the bytes and the project's folder, and media paths are
strings. `read_input` reads a caller's stream with the same size limits.

```rust
let mut source = craft_prproj::expand(&bytes)?;
craft_prproj::set_field(&mut source, craft_prproj::ObjectKey::Id, "one", "Start", "100")?;
let out = craft_prproj::encode(&source, bytes.starts_with(&[0x1f, 0x8b]))?;
```

## Import onto the shared interchange project

```rust
use craft_timeline::interchange::ImportOptions;
let opts = ImportOptions { base_dir: Some("/path/to/project folder"), name: None, catalog: &my_catalog, namespace: "" };
let mut report = craft_prproj::Report::default();
let imported = craft_prproj::import(&bytes, &opts, &mut report)?;
// imported.project: bins, media, subclips and every sequence; imported.sequences: the top-level ones.
```

`import_document` maps a `Document` already read, for an app that also wants what the shared
model has no place for (caption tracks, the media path fallbacks). The mapping:

- **Project panel**: bins, media (one item per path, named as the panel names it), generated media
  (black video, colour matte, transparent video, counting leader, bars and tone; others through
  the catalog's `generator_by_name`), subclips and adjustment layers, filed in the bin that lists
  them first.
- **Sequences**: every sequence is an item; nested clips point at their sequence's item, and
  `Imported::sequences` lists those no other sequence nests.
- **Clips**: exact ticks, speed, Clip > Enable, links, master clip markers on their media; Motion
  position (in frame pixels), scale and rotation; volume and channel levels in dB; Lumetri scalar
  controls through the catalog's Lumetri effect, matched by control id; transitions joined across
  the cut through `build::transition_effect`.
- **Reported, not carried**: caption tracks, graphics (placeholder items whose layers are not
  imported), a colour matte's colour, Lumetri when the catalog has none, and components the reader
  does not read.
- **Kept in `ext`** under `"prproj"`: a marker's exact colour (its label stays Green; the nearest
  label is the app's choice), a graphic's text, a hard subclip's boundary flag, and the work area's
  out point.

`docs/prproj-format.md` lists the mapping field by field.

## What it reads

- **Project panel**: the bin tree and its items (media, nested sequences, subclips with their
  boundaries, adjustment layers and generated media), in panel order.
- **Sequences**: frame size (the video track group's `FrameRect`), frame rate (ticks per frame,
  snapped exactly to craft-time's common rates), sample rate, work area and markers.
- **Tracks**: kind, index, name, lock and mute (including the audio fader's mute).
- **Timeline items**: exact timeline and source ticks, speed, Clip > Enable, link groups, the
  source (a media path with its project-relative fallback, generated media by its four-character
  code, a nested sequence or an adjustment layer), the master clip's markers, head and tail
  transitions, captions and text layers' Source Text, and the clip controls it understands:
  Motion position, scale and rotation with keyframes, intrinsic audio volume and channel levels
  (normalised; `level_db` converts), and Lumetri scalar controls as stored.
- Components it does not read are named on the item and counted in the report.

The field-by-field reference, with the reference chains it follows and its limits, is
[`docs/prproj-format.md`](docs/prproj-format.md).

## Hostile input

A damaged or crafted file gives an `Error` or a `Report` entry, never a panic, a hang or an
allocation sized by a count in the file. Compressed input is capped at 64 MiB and expanded XML at
512 MiB and 16 million nodes; sequences, tracks, items, bins, markers, keyframes, nesting, kept
text and reader diagnostics are bounded; and a traversal budget charged for every visit stops
repeated references from multiplying the reader's work. The reader caps distinct diagnostics at
1,024; the mapping done by `import` or `import_document` has no such default cap. Use
`import_with_report_limit` to bound new mapper diagnostics against the total entries already in the report.
Reader and caller diagnostics already in the report count toward that budget; the mapper limit does not trim them. `src/read/limits_tests.rs` and the hostile sweep in
`src/read/unit_tests.rs` (craft-testkit's truncations and byte edits over every kind of fixture,
plain and gzip) cover them; `tests/it/hostile.rs` runs the same mutations through `import`, over
project XML and over documents.

## Sources

The reader is derived from willluecke's own MIT-licensed LLM Video Editor parser
([`premiere.py`](https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/src/video_pipeline/premiere.py),
[licence](https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/LICENSE)),
which he ported; its MIT notice is in the repository's `NOTICE`. Its contributors added structural
observations of project XML they made themselves. No Adobe application code, SDK, proprietary
documentation or assets were consulted or copied, and no other `.prproj` reader's code was read.
FilmCraft's review accepted these sources on storytold/filmcraft#2312. The fixtures are hand-written
with placeholder names and paths; no private project or media is in this repository.

## Origin

Moved from FilmCraft's proposed `filmcraft-interchange` Premiere importer
(`crates/interchange/src/premiere*.rs` and `docs/premiere-import.md`) at
[storytold/filmcraft#4504](https://github.com/storytold/filmcraft/pull/4504) revision
`cee7eba878b6ede8c4571e3f38a384d82972f5f1`, with its commit history and authorship:

- [@willluecke](https://github.com/willluecke): the reader, ported from his parser, in
  [storytold/filmcraft#2312](https://github.com/storytold/filmcraft/pull/2312).
- [@cshapiro](https://github.com/cshapiro): edit links and intrinsic audio controls
  ([fork PR #1](https://github.com/willluecke/filmcraft/pull/1),
  [fork PR #2](https://github.com/willluecke/filmcraft/pull/2)).
- [@treeleaves30760](https://github.com/treeleaves30760): bins and project items, subclips,
  adjustment layers, generated media, markers, track names and locks, disabled clips, relative
  paths, UTF-16 Source Text and the limits, in storytold/filmcraft#4504.
- The earlier importers [storytold/filmcraft#495](https://github.com/storytold/filmcraft/pull/495)
  (@cirocueto2013-wq) and [#1694](https://github.com/storytold/filmcraft/pull/1694)
  (@peepgamer7788), which the picture work reviewed; #1694's separation of clip and transition
  items informed it.

Thanks to the people who tested, reviewed or reported on the importer in those pull requests and
in [storytold/filmcraft#978](https://github.com/storytold/filmcraft/issues/978): @danielbanariba,
@Rich-McGrath, @Exposure-Marketing, @RaincloudTheDragon, @vangel76, @eliets2 and @cshapiro.

`import` ports the neutral part of FilmCraft's mapping in storytold/filmcraft#4504 (by
@treeleaves30760, building on @willluecke's #2312): bins and panel items, generated media,
adjustment layers, links, transitions joined across a cut, Motion in pixels and levels in dB.
FilmCraft's own policy (its effect ranges, rate fallbacks, media search, provenance and which
sequence to open) stays in FilmCraft.
