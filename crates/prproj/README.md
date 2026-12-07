# craft-prproj

Premiere project files (`.prproj`): a bounded reader for the gzip or plain project XML. Bytes in,
an app-free `Document` out, with exact times. Mapping the document onto an application's project
(which effect, transition or generator becomes which, value ranges, rate fallbacks, finding media
on disk, what is reported as lost) stays in the application.

```rust
let mut report = craft_prproj::Report::default();
let document = craft_prproj::read(&bytes, Some("/path/to/project folder"), &mut report)?;
for sequence in &document.sequences {
    println!("{}: {} tracks", sequence.name, sequence.tracks.len());
}
```

No file or network access: callers pass the bytes and the project's folder, and media paths are
strings. `read_input` reads a caller's stream with the same size limits.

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
text and diagnostics are bounded; and a traversal budget charged for every visit stops repeated
references from multiplying the work. `src/read/limits_tests.rs` and the hostile sweep in
`src/read/unit_tests.rs` (craft-testkit's truncations and byte edits over every kind of fixture,
plain and gzip) cover them.

## Clean room

The reader was written from structural observations of project XML its contributors made
themselves, and from willluecke's own MIT-licensed LLM Video Editor parser
([`premiere.py`](https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/src/video_pipeline/premiere.py),
[licence](https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/LICENSE)),
which he ported; its MIT notice is in the repository's `NOTICE`. No Adobe application code, SDK, proprietary documentation or assets were
consulted or copied, and no other `.prproj` reader's code was read. FilmCraft's review accepted
these sources on storytold/filmcraft#2312. The fixtures are hand-written with placeholder names and
paths; no private project or media is in this repository.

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

FilmCraft's mapping onto its own project (its `import()`: effects, generators, bins, the dB
floor, rate fallbacks, media search and provenance) is not part of this crate. A neutral
`import()` onto `craft_timeline::interchange::Project` is planned as a separate change.
