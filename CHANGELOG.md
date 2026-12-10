# Changelog

All crates share the workspace version. See [the versioning policy](docs/versioning.md).

## Unreleased

### craft-proof: Norwegian grammar and orthography

- Norwegian Bokmål (`nb`) and Nynorsk (`nn`) text gets grammar checks (`craft_proof::no::grammar`), with messages in the
  text's variety: days, months and currencies in lower case mid-sentence, a period after the day of a date (`17. mai`),
  fixed expressions written together or apart (`i dag`, `imot`), standard abbreviation forms (`f.eks.`, `dvs.`, Nynorsk
  `t.d.`) and no repeated preposition after one (`pga.`), the genitive without an apostrophe (`Olas`, `Hans'`), `og`
  after a verb of position (`sitter og leser`), the object form after a preposition (both varieties), spacing, repeated words
  and sentence capitals that know Norwegian abbreviations and dialogue. Spelling still comes from the `nb` and `nn`
  packs.
- Norwegian særskriving: two words that the `nb` or `nn` dictionary lists as one compound are flagged with the joined
  word (`fot ball` → `fotball`, `barne hage` → `barnehage`). A compound the dictionary only builds from parts, a phrase
  with a function word or a common adjective (`en stor mann`), an infinitive after `å` or a modal verb and names stay
  quiet. `no::grammar::check_in_with` takes the dictionary to use.
- Norwegian `å` and `og`: `og` before an infinitive after a verb that takes one, an adjective, `for` or `uten` is flagged
  as `å` (`liker og danse`, `for og se`; after an adjective, `lett og lage`, only with a dictionary that lists the word as a verb; a short infinitive such as `gå` in `lett og gå` needs no dictionary); a finite verb after `å` gets its infinitive when the
  dictionary knows both (`begynte å leser` → `å lese`, `å tenkte` → `å tenke`); `å` between two names is `og`; and a
  missing `å` is added after a verb that takes one when the dictionary shows the next word is a verb
  (`foretrekker lese` → `foretrekker å lese`; `liker kaffe` stays quiet).
- Norwegian agreement in noun phrases: the indefinite article takes the gender of its noun, read from the dictionary's
  definite forms (`en hus` → `et hus`, `et bil` → `en bil`, `ei eple` → `et eple`; Nynorsk `ein`/`ei`/`eit`), and a
  possessive after a definite noun agrees with it when it ends the phrase (`bilen ditt` → `bilen din`, `huset min` →
  `huset mitt`, `bilene min` → `bilene mine`). A noun of both genders or neither, a present-tense verb, or a function
  word stays quiet. Off without a dictionary.
- Norwegian noun-phrase agreement, two more cases: a definite noun can't follow an indefinite article (`et huset` → `et
  hus`, `en bilen` → `en bil`, read from the same definite forms as the gender check), and the article and a closed
  list of common regular adjectives (`ny`/`nytt`, `stor`/`stort`...) agree with the noun's gender together (`et ny
  bil` → `en ny bil`, `en gammelt hus` → `et gammelt hus`). Checked against Microsoft's public description of its
  Bokmål checker's noun-phrase categories; no wording or examples taken from it.
- Norwegian noun-phrase agreement, number: a distributive quantifier agrees with its noun in gender and number
  (`hvert problemer` → `hvert problem`, `hver biler` → `hver bil`; Nynorsk `kvar`/`kvart`), and a possessive directly
  before an indefinite noun agrees with it (`sin romaner` → `sine romaner`), read the same way as the gender check but
  from the noun's own indefinite plural (`-er`, either gender) instead of a definite form. An adjective between a
  possessive and its noun isn't judged.
- Norwegian spelling suggestions tuned for the language (`no::suggest`, both varieties): `æ`/`ø`/`å` typed as the
  ASCII digraphs `ae`/`oe`/`aa` or (without the digraph) a single plain vowel, a doubled consonant left single or a
  single one doubled (`kommer`/`komer`; Norwegian doubles a consonant after a short stressed vowel), and the silent
  first letter of `hv`-/`gj`- words written as spoken (`hvem`/`vem`, `gjest`/`jest`); the doubled-consonant and silent-letter
  cases both ways, the digraphs only towards `æ`/`ø`/`å`. A missing space
  after a short word. Not yet tried against a real `nb`/`nn` pack (GPL-blocked, same as the grammar rules).
- Norwegian object form after a preposition, now in Nynorsk too (`med ho` stays, `med de.` → `med dykk.`), with
  Nynorsk's own `utan`/`frå` recognized as prepositions; `han`, `det` and `dei` are the same pronoun both ways.
- Norwegian comma before `men` (`Han kom men ble ikke lenge` → `Han kom, men ble ikke lenge`), both varieties, except
  where `men` starts the sentence or the word before it makes it the noun (a lasting injury: `et varig men`).
- Norwegian word order (part of `no::grammar::check_in`): one narrow slip, an auxiliary or modal verb typed twice around its
  subject pronoun, left behind when a sentence was reworded (`I dag har jeg har vært der` → `... har jeg vært der`).
  Full verb-second checking and indirect-question word order need a part-of-speech tagger this crate doesn't have, so
  they aren't covered; neither is a comma for clauses joined by `og`/`eller` (needs the same).
- A style tier: `IssueKind::Style` and `check_style_in`, a problem kind and entry point of their own that
  `check_text`/`check_text_with`/`check_grammar_in` never return, so a check under it is optional and off by default
  without a feature flag of its own — a caller opts in by calling `check_style_in` itself.
  Breaking for callers: `IssueKind` has a new `Style` variant and is now `#[non_exhaustive]`, so a `match` over it
  needs a wildcard arm, even if the caller never calls `check_style_in`; add a `Style` arm only to handle it separately (later kinds won't break the match).
- Norwegian style refinements (`no::style`, both varieties, through `check_style_in`): a handful of English
  loanwords with one clear, invariant Norwegian alternative (`email`/`e-mail` → `e-post`, `deadline` → `frist`,
  `feedback` → `tilbakemelding`, `password` → `passord`). Loanwords that inflect in use (`laste ned`) or that
  Norwegian has fully adopted as a one-word term (`epost`, `jobb`) are left out, as a false correction there would
  cost more than the rule is worth.
- `AffixDict::is_listed`: is a word a stem or an affixed form the dictionary lists, without compounding?
- `ProofLang::from_tag` reads `no`, `nor` and `nob` as Bokmål and `nno` as Nynorsk, keeping the region (`no-NO` →
  `nb-no`), so older documents reach the `nb` and `nn` packs instead of looking for a `no` one. Bokmål still finds a
  dictionary installed only under the older names (`no_NO`, `no`), after its own.

### craft-audio: waveform overviews saved to disk

- `peak_file` (feature `peaks`): a versioned file of a source's waveform overview at several zoom levels (min, max
  and mean square per bucket), tied to the source by its length, modification time, a fingerprint of both ends,
  sample rate, channels and frames. `PeakFile::open` checks the header, layout, length and chunk table, and refuses a stale,
  truncated, damaged or oversized file; `PeakFile::read` reads any run of buckets of a level and
  checks the bucket data of only the chunks it touches, returning `Corrupt` for a damaged one
  (storytold/soundcraft#2229).

### craft-naming: file-name templates (new crate)

- LightCraft's file-name template engine, moved here unchanged and no longer tied to its catalog: tokens
  for the original name, its trailing number, a padded sequence number, the date in any format, the folder
  name and photo metadata, expanded from a `NameInput` into a file name or into safe folder levels
  (storytold/photocraft#21758).
- Names from parts (`NamePart`): the document name in three cases, a 1- to 6-digit serial number, serial
  letters, seven date orders and typed text, with one serial counter across a list of files, the begin
  number padded to the serial's width, the next begin number after a save and the example name for a save
  dialog (storytold/photocraft#21758).

### craft-ui: shared defaults restored after the FilmCraft UI port

craft-libs#5715 changed some shared defaults for FilmCraft's look; they are back for every app, and FilmCraft's look is
an app root value (`RootEnv::values`) it sets:

- A layer (menu, pick list, popover, dialog) keeps its opener's control size again, so a pick list opened from a status
  bar's small select has small rows. New `runtime::env::LayerSize`: `Opener` (default) or `Root`, which starts every
  layer at the medium size (FilmCraft).
- A point picker's well is a plot at its least again. New `value_drag::PointPickerLeast`: `Plot` (default) or `Grab`,
  which lets the well narrow to the square that grabs the point (FilmCraft). A picker with its own `least` side (the
  surround panner) narrows to it either way.
- A row given its width counts a body unit (a column, a captioned field) in the room it has left of its line again, so
  what the unit holds measures as it then runs: a picture at the width it shows (VectorCraft's 3D light sphere) and the
  controls of a floating panel window as they stand. New `layout::RowUnitCount`: `Room` (default) or `Asked`, which
  counts the unit at the width it asks for, unbounded along x, so a narrow footer moves its trailing actions below its
  leading controls (FilmCraft).
- The Data Recovery question is listed with no key again (control channel `key: null`). New
  `StackDialog::look_key`, the key `DialogHost::key_env` reads, which is the dialog's `key` unless it names another;
  `RecoveryDialog` names `recovery` there, so `key_env("recovery")` still reaches it.

### API changes from the FilmCraft UI port (storytold/craft-libs#5715)

#5715 changed some public signatures without saying so. Where the old form can stand beside the new one, it is back,
deprecated; the rest are breaking and listed with their migration. No app other than FilmCraft used any of the broken
items at the time of writing (checked against the `main` branches of PhotoCraft, VectorCraft, PDFCraft, AniCraft,
SoundCraft, DeckCraft, LightCraft, EffectCraft, DesignCraft, GridCraft, WordCraft, CADCraft, StencilCraft,
TextureCraft and MaterialCraft); FilmCraft already uses the new forms.

Back, deprecated beside the new form:

- craft-timeline: `TimeView::zoom_about(factor, anchor, width)` zooms as before, clamped only to `MIN_ZOOM`. The form
  that also stops zooming out where content ending at `end` fills the view is `TimeView::zoom_about_within(factor,
  anchor, width, end)`.
- craft-timeline: `snap_time(targets, t, view, tolerance)` keeps its four arguments and snaps to every target, as
  before (not deprecated). `snap_time_except(targets, t, view, tolerance, except)` skips the targets the clips in
  `except` own (`SnapTargets::owned`).
- craft-automation: `synthetic::At::resolve(map, controls)` resolves as before; a node point (new in #5715) is the
  error `synthetic::NO_NODES`. `At::resolve_with_nodes(map, controls, nodes)` also places a node point.
- craft-imaging: the associated `CurveRules::can_delete(points, i)` and `CurveRules::delete(points, i)` keep the tone
  curve rules. The `&self` methods that follow the rules' `CurveDomain` are `CurveRules::can_delete_point` and
  `CurveRules::delete_point`.

Breaking (migrate as shown):

- craft-timeline: `SnapTargets::times` returns `impl Iterator<Item = Tick>` instead of `&[Tick]`, since a target can
  now have an owner. Iterate it (items are `Tick`, not `&Tick`), or `.collect::<Vec<_>>()` for a slice.
- craft-timeline: the paint closure of `ui::ClipContent::new` takes the clip's `&ClipFace` instead of the body `Rect`:
  `|cx, body, visible, clip|` becomes `|cx, face, visible, clip|`, drawing the waveform or thumbnails in
  `face.picture` (the body below the name band on a tall clip, the whole body on a compact one).
- craft-timeline: `ui::ClipLane` is a `Component`: show it with `.show(ui)` and read its `ClipLaneOutput`. Its public
  `parts`, `access`, `update` and `paint(lane, axis, look, cx)` are gone; a host that drove a lane inside its own
  component shows the lane as a child instead. `ClipLane::tool` takes `impl Into<Option<TimelineTool>>`, so
  `.tool(TimelineTool::Selection)` still compiles; `.tool(None)` shows the clips without editing.
- craft-behavior: `ScrollSpan::resize_ends` takes the visible lengths an end drag may give
  (`resize_ends(lengths: RangeInclusive<f64>)`) instead of `on: bool`, and the field is
  `Option<RangeInclusive<f64>>`. `resize_ends(true)` becomes `resize_ends(min..=max)`; drop `resize_ends(false)`;
  read the field with `resize_ends.is_some()`. `scroll::resize_end` applies the range.
- craft-imaging: the histogram paint functions take the plot's direction. `level_x`, `level_at`, `outline`,
  `tone_mesh`, `rgb_mesh`, `marker_shapes` and `outline_shapes` take a last `HistogramAxis`, and `plot_shapes` and
  `paint_bins` a last `PlotOrientation`. Pass `HistogramAxis::LevelsAcross` and `PlotOrientation::default()` for the
  plot as it was.
- craft-ui-widgets: `text::WordRun::new` binds `Option<WordRange<K>>` instead of `Option<K>`, and
  `WordRunOutput::edit` carries `Option<WordRange<K>>`: a run selects a range of words. Bind
  `Some(WordRange::one(key))` for one word and read `range.first()` (or `anchor`/`end`) back.
- craft-ui-contract: `testing::Fixture::opened` and `testing::Frames::opened` return `&[runtime::open::OpenRequest]`
  instead of `&[(String, bool)]`, since a frame can also ask to open a file or reveal one. A URL is
  `OpenRequest::Url { url, new_tab, .. }`.

### craft-layers

- No Thumbnails: a pixel layer's row shows a brush glyph where its picture was, a video layer's a play mark,
  so every layer row keeps a glyph of its kind (photocraft#20345).
- `ThumbBadge::Video`: a film-strip badge in a video layer's thumbnail corner, so a blank video layer is told
  from an empty pixel layer. The row's description names the layer a video layer (photocraft#20359).
- A frame row's shape cell shows its picture (grey until it comes) with the frame badge in the corner; an empty
  frame's content cell is a plain white placeholder, and a filled one carries `LayerInfo::thumb_badge`. A frame
  targeted as a whole is marked on its shape cell (storytold/photocraft#20356).

### craft-win32: displays and their colour profiles

- `display::displays()` lists the displays attached to the desktop, the primary one first, with their device name,
  the active target's friendly name when it is unambiguous and nonblank, or the child monitor's label. The name is
  empty when neither is available. The frame is in physical pixels. The ICC profile file is the one Windows Color
  System associates with the monitor (in the current user's scope first when the monitor uses per-user profiles,
  then system-wide), else the one GDI colour-manages the display with.
  A failed Windows Color System lookup is reported in `profile_error` instead of falling back to another profile. A
  display whose monitor Windows doesn't list gets the GDI profile without a lookup, even if the monitor has an
  association. A display that has no association and no profile from GDI has `profile: None` and no
  `profile_error`. It runs in the process, so apps no longer need a script host to read the monitor profile
  (storytold/photocraft#20947).

### craft-ui-contract: inert components

- New `Component::inert` method, `false` by default, so existing components are unchanged. A component that returns
  `true` takes no space and skips painting, accessibility and interaction, in flow and at an explicit rect: a leaf, a
  face or a measured child measures as zero, paints nothing and adds no node, hover target or key capture; a container
  runs no body, opens no focus scope, captures no keys or wheel, does not block the controls behind it as a modal layer,
  and leaves the flow where it was when shown with `show_at_taking_room`. A labelled inert leaf shows no label.
- Collection items, members included, ignore `inert`. A read-only numeric collection member keeps its read-only state
  on its accessibility sub-node.

### craft-ui-widgets: audio level meter

- New `craft_ui_widgets::meter` module (re-exported as `craft_ui::meter`). `LevelMeter` paints one bar from a level in
  dBFS on a `MeterScale`, in three theme-coloured zones with a divider at each zone boundary and optional RMS and
  held-peak marks, horizontal or vertical. A size that is not finite, positive and at most 4096 points makes it inert.
  `PeakHold` keeps a held peak per channel against the caller's clock: it follows a rising level, holds it, then falls
  at a set rate. `amplitude_to_db` and `db_to_amplitude` convert between linear amplitude and dB.
- `Role::METER` and `Access::orientation` (the axis along which a value increases) let a component report an
  accessibility meter role and orientation. Faces and collection members forward the orientation to their sub-nodes.

### craft-font-manager: bounds of the font picker's reads and queued steps

- The closed field's queue of arrow and wheel input that waits on font reads holds at most 64 passes of input; a pass
  past that is dropped. The per-family read of the Appearance filter's outline properties is bounded by the number of
  glyph outlines it draws (about 56), not by time, and a family whose read fails is cached as unreadable for the catalog
  generation (a rescan reads it again). Both are documented on `Typing::steps` and `read_shape`; the panic wrapper around
  a read now says why it stays.

### craft-prproj (new)

- `read` turns a Premiere project (`.prproj`, gzip or plain XML) into an app-free `Document`: bins and project items,
  sequences, tracks, clips with exact ticks, links, transitions, markers, captions, and Motion, intrinsic audio and
  Lumetri scalar controls as stored. Bounded against hostile input. Moved from FilmCraft (storytold/filmcraft#4504,
  building on storytold/filmcraft#2312) with its history; FilmCraft's own mapping stays in FilmCraft.
- `import` and `import_with_report_limit` read project bytes; `import_document` accepts a parsed `Document`.
  Both entry points map onto craft-timeline's shared
  `interchange::Project`, as its FCP7 XML, FCPXML and OTIO readers do: bins, media, generated media, subclips,
  adjustment layers, every sequence with nested clips, links, markers, Motion, levels in dB, Lumetri through the
  app's catalog and joined transitions. What the model has no place for is reported or kept in `ext` under `"prproj"`.

### craft-ui-panels: one unsaved-changes dialog

- `UnsavedChangesDialog` asks the same everywhere: Save, Don't Save and Cancel (never Yes or No) under "Unsaved
  changes", standing Don't Save, Cancel, Save from the start edge on Windows, macOS and Linux. Other dialogs keep the
  platform's order. Save is the default; Don't Save never has the focus first.
- Revert asks Cancel, then Revert in the danger look. Cancel has the focus first and Enter answers nothing; Escape
  answers Cancel. A programmatic OK still answers Revert (`CloseAnswer::DontSave`).
- Shown without an `opened` binding, the question opens every time it is shown, so the next question after an answer
  opens without an id of its own.
- Removed the style knobs `document_wording`, `title`, `message`, `note`, `icon` and `dont_save_label`, and the words
  `unsaved.yes` and `unsaved.no`. Apps drop those calls. `CloseAnswer` and `CloseScope` are re-exported from
  `craft_ui::dialog`.

### craft-idml

- `TransparencySetting` reads and writes Inner Shadow, Outer Glow, Inner Glow, Bevel and Emboss and Satin
  (`InnerShadowValues`, `OuterGlowValues`, `InnerGlowValues`, `BevelAndEmbossValues`, `SatinValues`), so they are no
  longer lost. A `TransparencySetting` written as a struct literal adds `inner_shadow`, `outer_glow`, `inner_glow`,
  `bevel_and_emboss` and `satin`, or ends with `..Default::default()`.

### craft-cdr

- Text of versions 7 to 15 reads as `Object::Text`, with its paragraphs, runs, fonts, sizes and colors. A match on
  `Object` that lists every variant needs a `Object::Text` arm.
- `Limits::text` caps the paragraphs, characters and character styles of all text in a read. A text in a clipped group
  is charged again for each container that names the group, together with the frames of its record. A `Limits`
  written as a struct literal adds `text`, or ends with `..Limits::default()`.
- `Drawing::left_out` (`LeftOut`) counts the objects left out by kind (text, bitmaps, linked groups, other) and the clipping containers
  that lost what they clip. A `Drawing` written as a struct literal adds `left_out: LeftOut::default()`.

### craft-dwg

- Updated the DWG bridge to `acadrust` 0.6.9 from the storytold/acadrust fork, pinned to the
  unmodified upstream 0.6.9 revision. Adapted bridge conversions to preserve DWG compatibility,
  including table styles, proxy objects and text across DXF round trips.

### Windowless root

- Repinned egui at storytold/egui#91 (`399fc6e0`) and winit at `3fd7ae64`. `AppSpec::windowless_root` and
  `InstallSpec::windowless_root` run eframe's windowless root: it is never shown, every document window is a child,
  and the app ends with its last document window. See `docs/craft-framework.md` 2.2.

### Transparent popup windows

- Repinned egui at `430deab94d2b6c1826783bfbe4556eda9a36eb0b`, which brings storytold/egui#97, #75 and #49 on top
  of #94 and #35. Each window's surface now takes its own builder's transparency. A later pin replaces this revision;
  apps that patch egui set `rev` to the revision under "egui window surfaces".
- `WindowSpec::transparent` and its builder set whether a window is transparent where its content draws nothing.
  `WindowSpec::popup` sets it, so a popup's rounded corners show the windows behind it. On X11 without a compositing
  window manager the corners stay opaque.

### egui paste with copied files

- Repinned egui at `c4550042e06a4bb43b2c453464b21e247e295dff` (storytold/egui#103), `craft::egui_fork::REV`. A
  paste shortcut whose clipboard holds neither text nor an image (only a file list, as a file copied in Windows
  Explorer, or on Wayland only a `text/uri-list`) now sends an empty `Event::Paste` instead of nothing, so an app can read the files itself
  (storytold/photocraft#21741). Text and image pastes are unchanged; `TextEdit` ignores an empty paste.
- craft-ui-contract reads that empty paste as a paste with no text, so `keys::textless_paste` is true for it.

### egui window surfaces

- Repinned egui at `6efc317490d9aaac118cd7a2bc9471b0a2eca96d`, the head of egui's `next` branch and the current
  `craft::egui_fork::REV`, which brings storytold/egui#76, #99 and #100. `ViewportCommand::Transparent` now changes
  the transparency of the window's surface, and a document window that is recreated gets a surface at its restored
  size. Closing a window after the GPU device was lost no longer panics on a device that egui creates. A direct
  `wgpu::Device::set_device_lost_callback` call, `DeviceHealth::watch` included, replaces egui's callback and turns
  this fix off; an app registers its own callback with `RenderState::set_device_lost_callback` instead. An app that
  also keeps a `DeviceHealth` for the device calls `DeviceHealth::record_device_loss` with the loss detail from that
  callback, so `DeviceHealth::device_status` still reports the loss. Apps that patch egui set `rev` to that full
  revision.

### Windows tool windows

- Tool windows without a taskbar entry ask for the Windows tool-window style, using the tool-window hints that
  storytold/egui#49 adds (in the egui pin above). `craft::egui_fork::{WINIT_GIT, WINIT_REV}` name the winit revision
  that egui-winit needs, and `check_lockfile` checks winit too.

### craft-platform file watching

- `watch::FileWatch` hears of changes from the system instead of polling: with the new
  `watch-events` feature, on by default, its worker watches each watched file's folder through
  `notify` (ReadDirectoryChangesW, inotify, FSEvents, kqueue) and looks at the files when
  something there changes, plus every 2 s for network drives and dropped events. A folder it
  can't watch is polled every 250 ms as before. An app that turns the feature off (no default
  features on `craft-platform`) polls as before.

### StencilCraft document model

- Geometry is stored once in `Document.shapes`. Organizational layers reference shape IDs
  through `Layer.members`, and the independent, ordered `Document.operations` hold production
  passes with their own `OperationSettings` and shape memberships. Guide operations are non-output.
- The native header now uses format version 2. This pre-release format supersedes the earlier
  schema: readers reject version 1 and other unsupported versions. Builds predating this change
  cannot open version 2 files.

### mesh-ops

- `Mesh::append` now returns `Result<()>`, and callers must handle or propagate it. It returns
  `GeomError::Invalid` for a mesh it previously appended without checks, such as one with a
  partial triangle or a nonempty UV array shorter than its vertex array, or a result with more than
  `MAX_TRIANGLES` (20,000,000) triangles, and `GeomError::OutOfMemory` when reserving the
  receiving mesh's buffers or a temporary copy fails. A returned error leaves the mesh's contents
  unchanged.
- New `Mesh::append_all(parts)` appends each part of any iterable of `Mesh` or `&Mesh` in order, as
  `Mesh::append` does, and checks the receiving mesh's indices and submeshes once, before the first
  part, instead of once per part. Before, merging many parts meant calling `Mesh::append` in a loop.
  Now every plain `Mesh::append` call checks every index and submesh of both meshes, so repeated
  calls rescan the receiver each time and the cost of a loop grows with the receiver's size. Callers
  that append many parts in a loop should call `Mesh::append_all` once instead. If a part fails, the
  parts before it stay appended and the failing part leaves the mesh as it was before it.
- When both meshes have vertices and only one has UVs, normals or tangents, `Mesh::append` fills
  or computes the missing attribute for the other side instead of concatenating the arrays as
  supplied. A side that has tangents but no normals gets computed normals and rebuilt tangents,
  so supply normals with custom tangents to keep them. When either side has tangents, the result
  gets zero-filled UVs even if neither input had UVs. None of this runs when either mesh has no
  vertices.
- When a mesh with submeshes has no material list and the other mesh contributes materials or
  submeshes, `Mesh::append` gives it an unnamed material entry, so each side's submeshes keep
  their own material. Material indices of the appended mesh shift by the receiving mesh's entry
  count, including that unnamed entry.
- `primitives::udim_plane`, `primitives::material_ball` and `primitives::crate_scene` now return
  `Result<Mesh>` instead of `Mesh`, and callers must handle or propagate it.
  `primitives::builtin` still returns `Option<Mesh>` and returns `None` when one of them fails;
  call the constructor directly to read the error.
- `Mesh::map_material_uvs` and `Mesh::map_material_uvs_with` now return `Result<()>` instead of
  `()`, and callers must handle or propagate it; ignoring it is an `unused_must_use` warning.
  Before, they never failed: an invalid mesh, a material that shares triangles with another material
  or a map that returned a NaN UV was remapped anyway and could leave the mesh broken. Now they run
  a relaxed check, `Mesh::validate` except that absent normals or tangents are allowed and stay
  absent, and return `GeomError::Invalid` and leave the mesh unchanged when it fails, `m` is not a
  material of the mesh, a submesh starts or ends inside a triangle, another material also lists one
  of the material's triangles, the remap could push a vertex index past `u32`, or the map returns a
  non-finite UV. A mesh without normals or tangents is remapped but still fails `Mesh::validate`
  afterwards. To migrate, add `?` (or handle the error) at each call; no crate in this repository
  outside mesh-ops calls either function.
- After a remap, the tangents of the material's vertices are computed again from the new UVs, so
  a map that turns or mirrors the UVs no longer leaves tangents along the old U axis. A map that
  leaves every UV as it was keeps the stored tangents, and other materials keep theirs. Where the
  new tangent frames differ between the corners of one vertex (a mirrored UV, for example), the
  vertex is split and the copy is appended to the mesh, so the vertex count can grow
  by more than the shared vertices the remap already duplicated. Callers that keep per-vertex
  data beside the mesh must expect appended vertices and re-indexed triangles of the material.
- `Mesh::uv_tiles` returns no tiles for a mesh without one UV per vertex, or with normals, tangents
  or colors that are present but not one per vertex. Before, it listed tiles from the UVs it could
  read. `Mesh::map_material_uvs` and `map_material_uvs_with` also return an error for such a mesh.
  A mesh without normals, tangents or colors still lists its tiles, and a remap accepts it: copies
  leave the absent arrays absent, and a mesh without tangents has none recomputed.
- `Mesh::validate` adds a submesh's start and count as `u64`, so on 32-bit targets such as
  `wasm32` a range whose sum overflows `usize` is reported as out of range instead of
  overflowing. The remaps rely on this check.

## v0.1.0 — 2026-10-12

First coordinated Git release of craft-libs. Applications can pin a named baseline instead of
following development commits. This is an initial 0.x release: compatibility is maintained
within `0.1.x`; changes requiring consumer migration use a new minor version.

### Included crates

- **craft-atomic:** same-directory staged file replacement, exclusive creation, streaming
  writes, transient rename retries and fault-injection support, extracted from PhotoCraft.
- **craft-settings:** app-owned TOML settings with platform/portable paths, atomic saves,
  backups, damaged-file recovery, schema migrations and preservation of unknown fields.
- **craft-quit:** native macOS termination, optional egui close handling and an optional
  application menu. Save decisions and prompts stay with the app.
- **craft-print:** CUPS and native Windows PDF submission, printer discovery, copies, duplex,
  colour and scaling options. Includes bounded PDF sheet handling and the pinned Windows
  completion fix. PDF generation stays with the app.
- **craft-ui:** egui icon buttons, tabs, splits, resize handles, toolbar overflow, transactional
  docking, theme helpers and print-settings controls. Commands, content, localization and
  application state stay with the consumer. Docking serialization is opt-in through `serde`.

### Requirements and adoption

- Rust **1.95+**, edition 2024. Public UI integrations use **egui 0.36**.
- Use `git = "https://github.com/storytold/craft-libs", tag = "v0.1.0"` for each required crate;
  use the same tag everywhere. The [README](README.md#use-a-released-version) has a complete
  manifest example and a commit-pin alternative. Commit application lockfiles.
- No automatic migration from an arbitrary earlier Git revision is implied. Compare the API
  you used with this release and test affected workflows before changing pins.
- For `craft-quit`, run the close hook last in `eframe::App::logic`, after the app's unsaved-work
  decision. Finish asynchronous saves before requesting close; termination does not execute
  code after `run_native`. See the crate's API documentation before adoption.
- This release is distributed through Git only. No crates.io packages are published by it.

### Platform coverage and known limits

The release gate checks the workspace on Linux, macOS and Windows with default and all features,
plus Linux minimum-compiler and UI/settings WASM checks. UI tests include offscreen visual
regressions. Windows print tests exercise a temporary paused spooler queue; those checks do
not establish physical printer fidelity or every application's native GUI behavior.

- `craft-ui` supports native and WASM use. Font coverage, bidirectional text and screen-reader
  behavior still depend on the application and upstream stack; see [#17](https://github.com/storytold/craft-libs/issues/17).
- `craft-settings` persistence is native-only. WASM exposes settings traits, document helpers
  and error types. Concurrent writers are best-effort, last-writer-wins; strict coordination
  needs an application-owned lock.
- `craft-atomic` does not preserve all filesystem metadata during replacement. Directory sync
  is best effort; tests do not prove physical power-loss durability. See its README's contract.
- `craft-quit`'s native behavior is macOS-specific; other platforms keep their normal close
  path. Earlier hardware testing of the close hook is recorded in
  [#3](https://github.com/storytold/craft-libs/issues/3); it does not qualify every consuming app.
- `craft-print` requires CUPS command-line tools on Linux/macOS or the native Windows spooler.
  Browser submission is unsupported. Windows accepts a bounded subset of print-ready PDFs;
  unsupported inputs and driver paper/scaling mismatches return errors. Printing is synchronous,
  so call it from a worker. Physical output needs hardware testing.
- Windows printing retains a pinned Git dependency on the maintained `winprint` fork. Its
  build dependencies require the license/advisory policy exceptions documented in
  [craft-print's README](crates/print/README.md). Registry publication is deferred.

Planned crates and open feature PRs are not part of this release. Existing commit pins remain
valid, and consumers do not need to update simply because `main` changes.
