# craft-timeline

Timelines for Craft apps, from FilmCraft (Premiere Pro), EffectCraft (After Effects) and SoundCraft (Pro Tools).

The core is egui-free:

- `time`: `TimeView` (the time-to-pixel map with zoom and scroll), and craft-time's `Tick` (254,016,000,000 per second, exact for every broadcast frame rate and common sample rate), `TimeRange` and timecode primitives, re-exported.
- `rates`: craft-time's `FrameRate` (rational), `SampleRate`, `PixelAspect` and their menu presets.
- `timecode`: `TimeFormat`, the timeline's time display: SMPTE timecode (drop and non-drop), frames, feet + frames, samples and seconds, formatted and parsed the way Premiere's fields do, as ticks (`parse_time`) or frame counts (`parse_frames`), on craft-time's conversions.
- `clock`: `PlaybackClock` (play, stop, preroll, loop, stop point, an external audio clock) and `Follow` (the view follows the playhead while playing).
- `cache` and `frames`: a byte-budgeted `FrameCache` that spares the frames a playing preview reaches next, and a `FrameServer` that renders frames on worker threads by priority with playback prefetch (on wasm, `pump` runs them on the UI thread).
- `clips`: clip edges, trims and snapping rules; `markers`: timeline markers; `model`: the `TimelineModel` trait the app implements on its sequence.

With the `ui` feature, `craft_timeline::ui` has the `Timeline` panel (track headers, rows, playhead), `TimelineRuler`, `TimelineScrollBar`, `ClipLane`, `KeyframeLane` and `KeyframeNavigator`, `PropertyRows`, `GraphEditor`, `TransitionLane`, `ValueLine`, `WaveformStrip`, `SlipMonitor`, `AngleGrid`, `TrimMonitor`, `TransportBar` and `MediaControls`, `TimecodeField` and `TimecodePanel`, `FramePreview`, `MarkerStrip` and `MarkerDialog`, `TimelineOverview`, `RenderQueueList` and `LinedScript`. Edits go out as events; the app applies them to its document and undo stack.

Stories are `#[story]` functions in `src/ui/*/stories.rs`; they register in `craft_ui::testing::stories()` and the `craft-ui-gallery` viewer lists them by the type they show.

## Interchange

Editorial timeline interchange: the parts every reader and writer of an edit shares, and the text formats
that are documents of their own. Times are the core's `Tick` and `FrameRate`.

| Module | What |
|---|---|
| `rate` | Frame-rate conventions of documents: `timebase` + `ntsc`, floating rates snapped to exact ones, the highest rate an importer accepts (`MAX_RATE`). |
| `report` | `Report`: what an import or export could not represent exactly, identical messages merged with a count. |
| `path` | Media references: `file://` URLs (`localhost`, drive letters, UNC hosts, percent-encoding) to and from paths, and relative references joined to a document's folder. Lexical only. |
| `interchange` | A neutral timeline: a `Project` of bins and items (media with what a document says about it, sequences, subclips), sequences of video and audio `Track`s holding `TrackItem`s (speed, reverse, freeze frame, links, effects with keyframes, markers) and `Transition`s. `Catalog` is the application's effects, supplied by the caller. Every object has an `ext` slot for application JSON a format can carry unread. What every reader and writer shares: `Format`, `detect_text` and `decode_text`, `ImportOptions`, `ExportOptions` and `Error`. |
| `fx` | The effect and parameter ids the formats name themselves (motion, opacity, time remap, volume, pan, the common dissolves) and `Standard`, a catalog of just those. |
| `build` | Building an `interchange::Project` while reading a document (`Builder`, media deduplicated by key, track placement bounded at 256 tracks) and the bounds every import ends with (`Imported::bound`: implausible rates and start timecodes reset and reported). |
| `ale` | Avid Log Exchange: `AleDoc` (heading, columns, rows), `parse`, `write`, the standard heading and columns. |
| `edl` | CMX 3600 edit decision lists: `parse` to the list as written (events, their lines and timecode fields, `M2`, `AUD`, clip-name, source-file, effect-name and locator comments), `write` for events the caller built, channel codes, reel names, the frame-rate guess. |
| `fcp7` (feature `xml`) | Final Cut Pro 7 XML (`xmeml` 4 and 5, the dialect Premiere Pro reads and writes) to and from `interchange`. Read with craft-xml, strictly and bounded. |
| `fcpxml` (feature `xml`) | FCPXML 1.9–1.11 to and from `interchange`: the primary storyline as V1, connected clips by lane, `ref-clip` compounds as nested sequences, rational times exact, transforms, opacity, volume and their keyframes, retiming through `timeMap`. |
| `mlt` (feature `xml`) | Kdenlive projects (`.kdenlive`) and plain MLT documents (`.mlt`) into `interchange`, read only: the project's current timeline with its tracks, clips, gaps, colour clips and locks, the bin's media (the original file while Kdenlive plays a proxy), and the profile as sequence settings. A video track that doesn't hide its sound gets an audio track for it. Transitions, effects, titles, image sequences, the choice of a sound stream, speed changes, other sequences, guides, markers and bin folders are named in the report, and a clip that can't be read leaves a gap, so the rest of its track keeps its timing. |
| `otio` (feature `otio`) | OpenTimelineIO JSON to and from `interchange`: timelines, collections, stacks as nested sequences, gaps, transitions, markers, linear time warps and freeze frames. What OTIO has no schema for goes in `metadata.<namespace>`, and the model's `ext` is merged into it, so an application's own data round-trips. |

No file I/O. EDL and ALE give the document as the format writes it. The formats that describe a
whole edit read into and write from `interchange`; mapping it onto an application's own project
stays in the application.
AAF and OMF are in `craft-aaf`.

Feature `xml`: the XML formats, on craft-xml. Feature `otio`: OpenTimelineIO, on serde_json.

## Specifications

Written from public descriptions only: SMPTE ST 12-1 (timecode); the CMX 3600 EDL format as
documented by its users (event lines, `FCM`, `M2`, and the common `* FROM CLIP NAME:`,
`* SOURCE FILE:`, `* LOC:` comment extensions); Avid's published description of ALE; RFC 8089
(`file` URIs); mltframework.org's *MLT XML*, *Framework Design* and *Profiles* (producers, playlists
with inclusive out points, tractors, the default profile) and its pages on the *avformat*, *qimage* and
*pixbuf* producers (stream choice, image sequences).

What MLT's documentation leaves to the application (how Kdenlive lays out and flags its tracks,
names clips, keeps guides and bin folders) was read off project files Kdenlive writes, never from MLT
or Kdenlive source (both copyleft). Kdenlive's clip groups are in a property MLT doesn't document,
so they are not read: a video and an audio clip that play the same media over the same time are linked.

## Origin

Moved from FilmCraft's `filmcraft-time` (whole) and `filmcraft-interchange` (`ale`, the parser and
line layout of `edl`, the path and rate helpers of `common`, `Report`, `Format`). `mlt` is guillehr2's
Kdenlive import for FilmCraft (storytold/filmcraft#1964).

## Hostile input

Parsers are line-oriented over text the caller already holds, so memory is bounded by the input.
Timecode fields beyond `i64` are refused; audio channels outside 1..=99 are refused and reported;
an `FPS` heading that is not a positive finite rate up to 100 000 is no rate. Tests cover each.
An MLT document can play one playlist on many tracks, so `mlt` reads at most 100 000 elements for its
tracks, or twice the document's own if that is more, and takes no position past 30 days. Names are
cut at 255 characters, and a `root` whose copies in the media paths would pass 64 MiB is not used.
