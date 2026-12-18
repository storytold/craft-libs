# Premiere project files (`.prproj`): what the reader reads and how it imports

A `.prproj` is gzip-compressed XML (plain XML is read too) with root `PremiereData`. Every object
is a direct child of the root and carries an `ObjectID` or an `ObjectUID`; objects point to each
other with `ObjectRef` (to an `ObjectID`) or `ObjectURef` (to an `ObjectUID`). The reader indexes
both maps once and follows only the reference chains below; display names never resolve a
reference, except for the warned title fallback described under Sources. A value is an element's
text before its first child element, trimmed; comments inside it are skipped, so
`shoot<!-- x -->.mov` reads as `shoot.mov`.

Everything here comes from structural observations of user-owned project XML and the MIT-licensed
LLM Video Editor parser (see Origin). No Adobe application code, proprietary documentation or
assets were consulted or copied. Times are ticks: 254,016,000,000 per second, the same as
craft-time's, so they carry over exactly.

## Sequences

`Sequence` (keyed by `ObjectUID`; one without a name or ObjectUID is an error) lists
`TrackGroups/TrackGroup/Second@ObjectRef` → `VideoTrackGroup`, `AudioTrackGroup` or a caption track
group.

- **Frame rate**: `VideoTrackGroup/TrackGroup/FrameRate` is ticks per frame. The nearest rate in
  craft-time's `FrameRate::COMMON` is chosen by exact rational comparison, so 24000/1001,
  30000/1001 and 60000/1001 come out exact and slightly rounded phone rates snap to the intended
  rate. Audio and media rates never set it. No group stating a rate: `frame_rate` is none.
  Nonpositive or non-integer values are errors; groups of one sequence that disagree are an error.
- **Sample rate**: `AudioTrackGroup/TrackGroup/FrameRate` is ticks per sample (it must divide the
  tick rate; 8 kHz to 384 kHz). None when absent.
- **Frame size**: the video track group's `FrameRect` (`left,top,right,bottom`, a sibling of the
  inner `TrackGroup`), else `MZ.Sequence.PreviewFrameSizeWidth/Height` (read only without a
  `FrameRect`), else 1920 × 1080. The
  preview size can differ from the frame (a 2560 × 1440 sequence previewing at 1920 × 1080). At
  most 32,768 per side and 268,435,456 pixels.
- **Work area**: `MZ.WorkOutPoint`.

## Tracks

`Track@ObjectURef` in a track group → `VideoClipTrack`, `AudioClipTrack` or `CaptionTrack`. Old
projects (`Project` format versions 23 to 26 of those seen; 30 and later do not) key video and
audio tracks by `ObjectID` instead, and the pointer is `Track@ObjectRef`. The
track's own fields are in `ClipTrack/Track`; elements nested deeper (an inlined clip track item's
`IsMuted` or `Index`) are not the track's.

- `Index` (else its place in the group); duplicate indexes are an error.
- `IsMuted`, or for an audio track its fader's Mute: `AudioTrack/ComponentOwner/Components` →
  component chain → `AudioFader`, parameter `Param@Index` 1 (Volume is 0). Parameters are matched
  by index because `Name` is localised. With mute automation the value at the sequence start
  (`StartKeyframe`, else `CurrentValue`) is used and reported; without it, `CurrentValue`, else
  `StartKeyframe`.
- `IsLocked`; `Node/Properties/MZ.TrackName` (blank: no name).

## Timeline items

`ClipItems/TrackItems/TrackItem@ObjectRef` → `VideoClipTrackItem`, `AudioClipTrackItem` or
`CaptionTrackItem`. Transition track items (`…TransitionTrackItem`) are not clips; they are read
with the clips they join.

- `TrackItem/Start`, `End`: integer timeline ticks, non-negative.
- `SubClip@ObjectRef` → `SubClip` (`Name` is the item's label) → `Clip@ObjectRef` → clip, whose
  `Clip` holds `InPoint`, `OutPoint` and `PlaybackSpeed` (1 when absent). A missing out point is
  the in point plus the timeline length.
- `ClipTrackItem/IsMuted` is Clip > Enable off (`disabled`).
- `ESP.Tag` is kept as `audio_category`.
- Link groups: each `Link` lists `TrackItem@ObjectRef` entries; an item in two groups is an error.
  Clips are never linked because their timing or names match.

Skipped with a warning naming the clip (the rest of the track keeps its positions): nonpositive
timeline length, speed not finite or outside 0.001–1000, an out point before the in point, or a
source range that the stored ticks imply past the tick bounds (its end computed as the importer
computes it: the in point plus the speed-scaled length rounded to a tick). A stored tick that is itself
outside the bounds, or not an integer, is an error for the whole read, not a skipped clip. A clip slipped before its source's first frame (a negative in
point) starts at the source start, with a warning; a range stored wholly before the source start
(both points negative, from an older project) keeps its length. The whole graph, skipped clips'
chains included, is read and validated before skipped clips are dropped, so skipping cannot hide
corruption elsewhere.

## Sources

`Clip/Source@ObjectRef` (or `ObjectURef`) → `VideoMediaSource`/`AudioMediaSource` →
`MediaSource/Media` → `Media`, or `VideoSequenceSource`/`AudioSequenceSource` →
`SequenceSource/Sequence` → `Sequence` (a nested sequence, by ObjectUID). Nesting deeper than 64
sequences, or cyclic, is an error.

- **Media path**: `FilePath` (an empty one counts as absent), else `ActualMediaFilePath`, resolved
  against the project folder. Premiere opens the `FilePath` copy when that file exists; when it is
  missing, Premiere's choice follows its own media cache, not the stored order, so the reader keeps
  a static `FilePath`-first order. A path saved on the other system family (POSIX against a Windows
  drive or share, `\\server\share` or `//server/share`, or the reverse) is replaced by `RelativePath`
  resolved against the folder; a `RelativePath` that names a drive (`..\..\C:\...`) is never used.
  `Document::relative_media` keeps each path's relative fallback (none when media saved the same path
  with different relative paths) and `Document::saved_media` the path as saved, for an app's media
  search. Finding files on disk
  is the app's. Every path is untrusted text from the file: it may be absolute, climb out of the
  project folder with `..`, or name a `\\server` share, and an app must check it before opening it.
- **Generated media**: a decimal "path" that is a four-character code (`BLAK` black video, `COLR`
  colour matte, `BARS` bars and tone, `TRNV` transparent video, `LEAD` counting leader, ...). It is
  `synthetic`, never a path. `GRFV` is a graphic's canvas (`graphic`); `SCPF` is the source of
  caption clips.
- **Adjustment layers**: a video clip whose `SubClip/MasterClip` has `IsAdjustmentLayer`, over
  generated black video.
- **Title fallback**: when the chain cannot be resolved, a unique media title or sequence name
  equal to the clip's label is used, with a warning; an ambiguous title (media naming different
  paths, or a path and media without one) is refused and reported. A
  chain that resolves to `Media` without a stored path stays without one: another media item with
  the same title is a different file.

## Project panel

`Project/RootProjectItem@ObjectURef` → `ProjectItemContainer/Items/Item@ObjectURef`:

- `BinProjectItem`: a bin, read recursively (each container once, at most 64 levels deep; deeper
  bins are reported). `SmartBinProjectItem` and `SearchBinProjectItem` are reported, not read.
- `ClipProjectItem` → `MasterClip`, named by its `Name` (a rename in the panel), else the panel
  item's. Its clips' sources give a nested sequence, media, generated media or an adjustment layer.
  A media source whose `Content` holds `StartBoundary`/`EndBoundary` (media ticks) and
  `BoundariesAreHard` makes it a subclip; unreadable or inverted boundaries, or only one of the
  two, skip it with a warning. Old projects (versions 23 to 30 of those seen) store
  -101606400000000000 (-400,000 seconds) in both for media that is not a subclip, whatever
  `BoundariesAreHard` says: that value is no boundary.
  Graphic canvases and caption sources are not panel items.
  Its colour label is `ProjectItem/Node/Properties/Column.PropertyText.Label`, stored as
  `BE.Prefs.LabelColors.<index>` and read as `ProjectEntry::color_label`, the index 0 to 15 of
  Premiere's sixteen labels (0 Violet, 1 Iris, 2 Caribbean, 3 Lavender, 4 Cerulean, 5 Forest ...). Premiere stores the
  label an item got by default too, so an item without the property has none. A clip placed on a
  timeline keeps its own label, `Clip/Node/Properties/asl.clip.label.name` of its `VideoClip` or
  `AudioClip` (same form), read as `Item::color_label`; relabelling the media later does not change it.

A project with bins or panel items but no sequence is still a document; one with neither is
`Error::Empty`.

## Markers

`MarkerOwner/Markers@ObjectRef` → markers object, whose `Markers` entries point
(`Second@ObjectRef`) to `Marker` objects holding one `DVAMarker` JSON record: `mStartTime.ticks`,
`mDuration.ticks` (numbers or strings; absent is zero, and a stored time that is not an integer
makes the record unreadable), `mName`, `mComment`, `mType` (`Comment`, `Chapter`,
`Segmentation`, `WebLink`, `FlashCuePoint`), `mLocation` (the URL) and `mCuePointList`, whose
`mValue` JSON may hold `color` as `0xAABBGGRR`.

Sequence markers are on the `Sequence`. A master clip's markers are on the `Clip` of the first clip
its `Clips` lists; they are read once per master clip and go with the first timeline item that is
kept and uses it, else with its project panel media. Unreadable records are skipped with a warning;
past 10,000 on one owner the rest are skipped with a warning. A URL over 8,192 bytes or with
control characters is dropped with a warning; a kept URL is text, and an app must check it before
opening it.

## Components

`ComponentOwner/Components@ObjectRef` → component chain → `Component@ObjectRef` entries. A
component is identified by `MatchName` (else `FilterMatchName`); display names are diagnostic text.
Every component's display name is kept in `effects`; components not read below are counted and
reported once per effect with their match name (a plugin can call itself "Gaussian Blur" while
identifying as `AE.Impact_Blur_FX`).

- **Motion** (`AE.ADBE Motion`, `ADBE Motion`): `ParameterID` 1 Position (`x:y`, normalised to the
  sequence frame), 2 Scale, 5 Rotation. Static values from `CurrentValue`, else the
  `StartKeyframe` record; old projects (versions 24 to 26 of those seen, `VideoComponentParam`
  version 8) store a `CurrentValue` that is not the value, so theirs is the `StartKeyframe`'s, and
  a point's `CurrentValue` of `0,0` is never read. With `IsTimeVarying`, `Keyframes`
  (`time,value;…`, source ticks) with linear interpolation, or hold with
  `DiscontinuousInterpolate`; temporal and spatial easing is not read, and the report says so. A
  keyframe can precede the source's first frame (a negative time), here and in the controls below.
  At most 10,000 keyframes; duplicate times and non-finite or out-of-range values are errors.
- **Standard effects**, on video clips, matched without regard to case, with or without `AE.`:
  `ADBE Gaussian Blur 2` (1 Blurriness, 2 Blur Dimensions, 3 Repeat Edge Pixels), `ADBE Motion Blur` or
  `ADBE Directional Blur` (1 Direction, 2 Blur Length), `ADBE AECrop` (1 Left, 2 Top, 3 Right, 4 Bottom,
  5 Zoom), `ADBE Tint` (1 Map Black To, 2 Map White To, 3 Amount), `ADBE Drop Shadow` (1 colour,
  2 opacity, 3 Direction, 4 Distance, 5 Softness, 6 Shadow Only), `ADBE Mosaic` (1 Horizontal Blocks,
  2 Vertical Blocks, 3 Sharp Colors) and `ADBE Black & White` or `ADBE Black and White` (no controls).
  `ADBE SubspaceStabilizer` (Warp Stabilizer: 19 Result, 20 Smoothness, 28 Method, 44 Preserve Scale,
  22 Framing, 4 Maximum Scale, 3 Action-Safe Margin, 16 Additional Scale, 36 Detailed Analysis, 23 Crop
  Less Smooth More) has its settings read, not Premiere's analysis: it renders unchanged until
  FilmCraft's own analysis has run. Its ids are those a project stores beside each parameter's display
  name, read from a project a contributor owns.
  The names, ids and units are those of FilmCraft's effect preset reader. A colour is a 64-bit integer
  of 16-bit alpha, red, green and blue, 0xff00 full; its alpha is not read. Drop Shadow's opacity is
  stored 0 to 255. A popup is its option's place, from 0. Keyframes as Motion's, easing not read. An
  unusable value is reported and the effect's default stands. An effect whose component refers to
  another component (a mask, for example) is reported and not read, because without that part it
  would cover the whole picture.
- **Intrinsic audio** (`Internal Volume …`, `Internal Channel Volume …`), matched by `Param@Index`
  because `Name` is localised (`Nivel`, `Izquierda`, `Derecha`): Volume is Mute 0, Level 1; Channel
  Volume is Bypass 0, Left 1, Right 2. Levels are normalised 0..1: 0.17782794 is 0 dB and zero is
  silence (`level_db`). An active mute or bypass (`CurrentValue`, else the `StartKeyframe` value)
  and mute or bypass automation are reported, not read.
- **Lumetri** (`AE.ADBE Lumetri`, `ADBE Lumetri`), on video clips: scalar controls by stable
  `ParameterID` (works when `ParameterControlType` is omitted and labels repeat): 3 `basic_on`,
  7 `temperature`, 8 `tint`, 11 `exposure`, 12 `contrast`, 13 `highlights`, 14 `shadows`,
  15 `whites`, 16 `blacks`, 20 `saturation`, 23 `creative_on`, 26 `look_intensity`, 28
  `faded_film`, 29 `sharpen`, 30 `vibrance`, 31 `creative_sat`, 37 `curves_on`, 46 `wheels_on`,
  50 `vignette_on`, 51 `vignette_amount`, 52 `vignette_midpoint`, 53 `vignette_roundness`, 54
  `vignette_feather`. `_on` controls are switches; the rest are numbers, as stored. `Bypass` is
  the component's enable. Curves, wheels, LUTs and HSL data are reported, not read. A Lumetri
  component that no kept timeline clip reaches is counted in a warning.
- **Text** (`AE.ADBE Text`, `ADBE Text`): Source Text is `ParameterID` 1's static base64
  `StartKeyframeValue`, either a little-endian u64 byte count followed by UTF-16LE JSON whose
  `mTextParam.mStyleSheet.mText` is the text, or the bounded length-prefixed UTF-8 envelope also
  used for captions. An item's text layers are joined on separate lines; an empty layer adds
  nothing. `InstanceName` is a layer label, never the visible text. Animated or unreadable Source
  Text is reported.
- **Shape** (`AE.ADBE Shape`, `ADBE Shape`): marks the item a graphic; paths and appearance are
  opaque and reported.

Premiere writes a binary payload once and leaves other elements with the same `BinaryHash`
attribute empty; an empty Source Text or caption element is read from the element that holds its
hash's payload.

## Captions and transitions

A caption item's `BlockVectorItem@ObjectRef` → `FormattedTextData`, base64, decoded as above.
Undecodable text is reported.

`HeadTransition`/`TailTransition@ObjectRef` → a transition: `DisplayName`, `Start`, `End`. A
transition track item has absolute timeline times, and the clips on both sides of a cut name the
same one (its ObjectID). Older projects store a clip-edge fade with no timeline range of its own.
A transition that ends before it starts is skipped with a warning.

## Import mapping

`import` and `import_document` map a `Document` onto craft-timeline's `interchange::Project`
through its `build::Builder`, as the FCP7 XML and FCPXML readers do. The shared model's units are
used throughout: ticks, frame pixels from the top left, percent, degrees, dB.

| Document | Project | Notes |
| --- | --- | --- |
| `bins` | `Bin`s under the root | A parent that is not an earlier bin is the root |
| `items`: media | `ItemKind::Media`, `MediaRef::File` | One item per resolved path, named as the panel names it (a second panel item with the same path is reported); kind from the extension, audio when the panel says the master clip has no video |
| `items`: generated media | `MediaRef::Generator` | `BLAK` black video, `COLR` colour matte (colour not read, reported; imported black), `TRNV` transparent video, `LEAD` counting leader, `BARS` bars and tone; other codes through the catalog's `generator_by_name`, else black video with a warning |
| `items`: subclip | `ItemKind::Subclip` | Range in media ticks; `hard` in `ext` |
| `ProjectEntry.color_label` | `ProjectItem.label` | The `Label` at that index, on panel items (media, generated media, adjustment layers, subclips and sequences; from the first panel listing, so when two non-subclip entries resolve to one item only the first gives its label: file media match by resolved path, generated media by generated code and Media object UID, adjustment layers by master clip UID; a subclip keeps its own); absent or not one of the sixteen labels keeps the importer's default |
| `Item.color_label` | `TrackItem.label` | The clip's own label; none keeps the importer's default for the clip's source, not its item's panel label |
| `items`, clip: adjustment layer | `ItemKind::Uncarried { what: "Adjustment Layer" }` | One per master clip, long enough for every use |
| clip: graphic or text | `ItemKind::Uncarried { what: "Graphic" }` | One per clip; reported as a placeholder; text in the clip's `ext` |
| `sequences` | `ItemKind::Sequence` | Every sequence is an item, in the bin its panel item lists; `Imported::sequences` lists those no other sequence nests (all of them when each is nested) |
| `Sequence.frame_rate` absent | the default rate | Reported |
| `Sequence.sample_rate` absent | the default sample rate | Reported |
| `Sequence.work_out` | the sequence item's `ext` | When set |
| `Track` video, audio | `Track` | Name when stored, `locked`, `enabled = !muted`; every sequence keeps a video and an audio track |
| `Track` caption | not carried | Reported; `import_document` callers read it from the document |
| `Item` | `TrackItem` | Exact ticks, `speed`, `enabled = !disabled`, one link id per link group; an overlapping clip moves, with a warning, to a spill track above every declared track of its kind; a spill track holds only clips from tracks with the same mute and lock state and takes that state, so a moved clip stays muted or audible as its own track was; when the track limit leaves no room for a spill track, the clip is skipped with a warning, so an imported timeline can hold fewer clips than the project |
| `Item.media_markers`, `ProjectEntry.markers` | `MediaClip.markers` | When the media has none yet |
| `Marker` | `Marker` | Kind as is; colour `Label::Green` with the exact colour in `ext` |
| `motion` / `motion_keys` | `fx::MOTION` `position`, `scale`, `rotation` | Position × frame size; set when animated or away from centre, 100 %, 0°; reported once when the catalog has no Motion (likewise Volume and Channel Volume) |
| `audio` | `fx::VOLUME` `level`, `fx::CHANNEL_VOLUME` `left`, `right` | `level_db`, silence at the model's floor (`build::gain_to_db(0.0)`) |
| `color` | the catalog's `Lumetri Color` (else id `lumetri`) | One instance per component; controls matched by parameter id, values as stored; without one in the catalog, reported once |
| `video_effects` | the catalog's effect of the same id | In chain order among the Lumetri components; controls matched by parameter id; one the catalog lacks is reported |
| `transitions` | `Track::transitions` | Joined by ObjectID across the cut (two fades, reported, when overlap placement put the clips on different tracks); one-sided ones fade from or to nothing; legacy fades at the clip edge, no longer than the clip; clamped to start at 0; effect from `build::transition_effect` |

Keyframes keep their source ticks; a hold keyframe is `Interpolation::Hold`.

### `ext` keys

Each is a JSON object under the key `"prproj"`.

| Field | Key | Value |
| --- | --- | --- |
| Sequence item | `work_out` | Ticks |
| Subclip item | `hard_subclip` | `true` (Restrict Trims To Subclip Boundaries) |
| Graphic clip | `text` | The clip's text |
| Marker | `color` | `#rrggbb` |

## Limits

Input is untrusted: a damaged or crafted file gives an error or a report entry, never a panic, a
hang or an allocation sized by a count in the file.

| Limit | Value |
| --- | --- |
| Compressed (gzip) input | 64 MiB |
| Plain or expanded XML | 512 MiB |
| XML nodes | 16,000,000 |
| Sequences | 256 |
| Tracks | 256 per kind |
| Timeline items | 100,000 |
| Project panel items, bins | 100,000 each, 64 levels |
| Nested sequences | 64 levels, no cycles |
| Markers | 10,000 per owner, 64 KiB per record, 8,192-byte URLs |
| Keyframes | 10,000 per control |
| Caption and Source Text kept | 64 MiB, counting each reference's copy |
| Names, titles, paths, link ids | 4,096 bytes (paths 16,384) |
| Diagnostics | 1,024 entries and one truncation notice |

The traversal budget is the greater of 5,000,000 units and 64 per parsed node. Every visit of a
subtree spends its node count plus one unit per 64 bytes, repeated references and caption payloads
included, so a small document cannot request unbounded repeated work. DTDs and entities, duplicate
object ids and non-integer ticks are errors.

## Origin

The reader is willluecke's port of his MIT-licensed LLM Video Editor parser
([`premiere.py`](https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/src/video_pipeline/premiere.py),
[licence](https://github.com/willluecke/llm-video-editor/blob/1539ae2be12c0a783df86182dffb08dabef25ba1/LICENSE))
in [storytold/filmcraft#2312](https://github.com/storytold/filmcraft/pull/2312), with the
follow-ups of [storytold/filmcraft#4504](https://github.com/storytold/filmcraft/pull/4504) by
treeleaves30760 (bins, project items, subclips, adjustment layers, generated media, markers, track
names and locks, disabled clips, relative paths, UTF-16 Source Text, limits).

- Edit links and intrinsic audio controls are by [@cshapiro](https://github.com/cshapiro),
  contributed in [fork PR #1](https://github.com/willluecke/filmcraft/pull/1) and
  [fork PR #2](https://github.com/willluecke/filmcraft/pull/2), with contributor-authored project
  observations and hand-written fixtures.
- The picture follow-up reviewed [storytold/filmcraft#1694](https://github.com/storytold/filmcraft/pull/1694),
  [#495](https://github.com/storytold/filmcraft/pull/495) and
  [#1652](https://github.com/storytold/filmcraft/pull/1652). #1694's separation of ClipItems and
  TransitionItems and its named native transitions informed it; the bounded scalar reader here is
  original work from user-owned XML, using stable `ParameterID` values.
- The name and reference fixes address the defects discussed in
  [storytold/filmcraft#978](https://github.com/storytold/filmcraft/issues/978#issuecomment-6254913542).

Fixtures are hand-written with placeholder names and paths; no private project or media is
included. Commit authorship is preserved in the history this crate was moved with.
