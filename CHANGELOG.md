# Changelog

All crates share the workspace version. See [the versioning policy](docs/versioning.md).

## Unreleased

### craft-flow and craft-html

- A text highlight is now a highlight rather than a background colour. `craft_flow::Fmt` gains a
  `highlight` field, and `craft_flow::FlowOpts` a `highlights` flag for the formats that have a
  highlight of their own. The HTML importer reads `<mark>` as a highlight, and the HTML exporter
  writes a highlight as the `<mark>` that means one, so it survives an HTML round trip. A `<mark>`
  whose own background is a highlighter colour imports as that highlight, so colours other than
  yellow survive the round trip too. The other formats keep writing the colour as a background, as
  before.
- Breaking: `craft_flow::Fmt` and `craft_flow::FlowOpts` gain public fields, so a consumer that
  names every field of either no longer compiles. This needs a minor release (0.1.x to 0.2.0); see
  [the versioning policy](docs/versioning.md).

### craft-develop: a Highlights/Shadows detail radius that follows a wide source's pixel scale

- New `local::base_detail_radius_capped(px_per_long, short_over_long)` and `local::BASE_DETAIL_ASPECT_MAX` (1.5):
  the median radius of the Highlights/Shadows base with the long edge counted at most 1.5 short edges. A 14400 × 3600
  panorama gets 8 px at full size instead of 22, as a 4:3 frame at the same pixel scale gets 7, so sky in dips of a
  dark ridge narrower than about 45 px no longer takes the rock's base, which Highlights turned into light notches with
  straight edges. 3:2, 4:3 and square sources get `base_detail_radius` unchanged. It is opt-in: `plane_sigmas` and
  `tone_base_detail` are unchanged, so existing edits render as before until a consumer takes it under a new rendering
  process.
### craft-ui-widgets

- `Select::mixed_label` sets the word a select shows while its value is mixed; without it the select keeps the
  pickers' "Mixed". A mixed select now reads that word as its accessible value instead of an empty one.

### craft-text

- `CharacterControls::language_mixed_label` sets the word the Language select shows, and reads as its value, while
  the selected text mixes languages; the other selects keep theirs.

### craft-shx: the box AutoCAD lays a shape out by (breaking)

- `Glyph::extent` is the box AutoCAD measures an SHX shape by when it wraps and justifies MTEXT, `None` for a shape that
  draws nothing, and `Glyph::extent_points` the points it is the box of, so slanted text can be measured by those points
  slanted. Line runs count as drawn and pen-up moves do not; an arc counts as the box of its chord and the chord moved by
  the arc's sagitta, and an arc longer than a half turn is measured in equal pieces of at most a half turn
  (storytold/cadcraft#3010). Strokes and advances do not change. A glyph whose extent points would pass the per-glyph
  point budget is not drawn, as for its strokes.
- Breaking: `Glyph` has the two new fields and is `#[non_exhaustive]`, so later fields do not break callers again.
  Outside craft-shx, build one with `Glyph::default()` and set its fields, and destructure it with `..`. CADCraft only
  reads the fields; no other crate here uses craft-shx.

### craft-imaging, craft-ui-widgets: the Blend If black and white handles pass each other

- `BlendIfBar` moves its black and white handles over 0 to 255 each, whatever the level of the other one
  (storytold/photocraft#23998). Only the two halves of one handle stay ordered. `BlendIfRange::ordered` orders each
  pair on its own, so a range may have its black handle above its white one.
- A `ThumbRow` with several `Order::Free` split thumbs presses the one nearest the pointer. Where two share a place
  they draw on one side of the tip each, and a press takes the one on its side.

### craft-i18n: upper case that keeps Georgian as written

- New `to_display_upper`, `str::to_uppercase` with Georgian left as written, and `Folder::to_upper` uses it. Unicode maps
  Georgian Mkhedruli to Mtavruli, a display style that many Georgian fonts lack and draw as boxes. Section captions
  (`TypeRole::SectionCaption`), overline and band section headings (`craft-ui-panels`, `craft-ui-contract`) and the
  dock switcher's capitals use it, so a Georgian heading stays as written while other scripts become capitals.

### craft-ui-contract: a layer that resizes by its corners only

- New `Resize::corners_only` field and `Overlay::resize_corners_only`, off by default, so existing layers are
  unchanged. With it on, only the corner grips of the resize edges stand: a popover with `RIGHT` and `BOTTOM` resizes
  by its bottom right corner and not by either edge. Keyboard Size mode still moves the edges
  (storytold/photocraft#19786).

### craft-ui-widgets: semibold document tab titles can use the regular-width face

- `TabTitleWidth`, an env value an app sets at its root, picks the face of a standard-size document tab's title under
  `DocumentTabLook::Semibold`. The default, `Condensed`, keeps the tab-title family's condensed face where the font
  stack has it. `Regular` draws the title and its `*` in the label's semibold face at the label's size, and the strip
  widens the tabs to fit. An app can offer it as a preference. Large tabs and the other document tab looks are
  unaffected.

### A floating window answers a screenshot request

- Repinned egui at `2bb73d8a200c75634e547460124e6ed1b280547f`, matching
  `craft::egui_fork::REV`. With the wgpu renderer, a `ViewportCommand::Screenshot` sent to an immediate viewport is
  answered, also when its window is minimized or covered, and a request that no paint could answer stays queued for the
  next one (storytold/egui#121). Before, such a request could go unanswered, and a screenshot of a floating panel
  waited until it timed out. The glow renderer is unchanged, and `ui.screenshot` in craft-automation still reports a
  minimized window as an error. The winit pin does not change.

### craft-color, craft-media-source: one reading of the H.273 matrix and primaries codes

- `Matrix::nearest_from_code` and `Primaries::nearest_from_code` give the value to decode a picture's ITU-T H.273
  code with, and whether it only approximates the code, so that every reader decodes a file alike. Matrix code 10
  (BT.2020 constant luminance) reads as `Matrix::Bt2020Ncl` and primaries code 11 (DCI-P3) as `Primaries::P3D65`,
  both marked approximated. Every other code reads as `from_code` reads it, exactly. `Matrix::from_code` and
  `Primaries::from_code` are unchanged (storytold/craft-libs#8488).
- `compositor_frame` reads a picture's matrix and primaries codes with them. A picture tagged matrix 10 decodes with
  the BT.2020 matrix, and one tagged primaries 11 is P3 D65; both took the defaults for the picture's size.

### craft-ui-widgets, craft-color-ui: a stroke ring's color stays outside its open middle

- A ring well (a `Swatch` with `stroke()`, a `PaintChip` or a `SwatchPair` well with `ring(true)`) is drawn on whole
  physical pixels. No line of the ring's color shows inside the outline round the open middle, the band is as thick on
  each side as on the others, and the color reaches the well's rounded corners. Each outline is the whole pixels
  `stroke.thin` covers, so at scale 1.5 it is one pixel wide. Moving a well does not change the thickness of its band.
- `RingWell::new(draw, well)` gives the well, the band and the open middle a ring is drawn with, and
  `RingWell::hole_corners` the corners of the open middle. `ring_band(well)`, the band before it is rounded to whole
  pixels, is deprecated: read `RingWell::new(draw, well).band`.

### craft-color-ui, craft-ui-panels: the Color panel keeps its size in a flyout

- The Recent Colors of a `FillStroke` `ColorPanel` in a dock flyout take the panel's width. They took the width of one
  chip, so each picked color added a row and made the flyout taller.
- `ColorPanel::recent_room(chips)` keeps height for a full list of recent colors, so a panel sized by its content stays
  as tall while colors are picked. `SwatchTable::room_for` and `SwatchPalette::room_for` do the same for a table of
  swatches, and `SwatchRoom` takes the same room while the list is empty. Without them nothing is kept.
- The Spectrum ramp of the `FillStroke` layout grows with its panel up to eight sides of its end boxes (160 points
  compact), and the rows under it stay next to it. It took all the height its panel had. `Component::fill_most` sets
  such a limit for any leaf that fills its body's height.
- `PanelSpec::flyout_growth` limits how much taller than its body measures a panel's flyout may be made. A taller height
  the user gave the group, or one saved, shows at the limit. A host gives the Color panel `ColorPanel::growth`.
- A drag of a flyout's side edge no longer saves the height the flyout had. With block tabs (`PanelTabLook::Block`) a
  flyout is as tall as its group: it was up to two item gaps taller, and each drag of its top or bottom edge saved the
  extra height.

### Minimized and covered floating windows are no longer painted

- Repinned egui at `dab3e05b3ee4636814834c5d846e12ebcf133dc6`, the head of egui's `next` branch and
  `craft::egui_fork::REV`. An immediate viewport whose window is minimized or fully covered still runs its pass, but is
  not painted or presented until it is shown again (storytold/egui#118). Presenting to a minimized window is the likely
  cause of WordCraft closing on 4th generation Intel graphics under Windows (storytold/wordcraft#10587). The winit pin
  does not change.

### craft-font-manager: the font menu keeps its size while it is open

- `FontPicker`'s menu keeps its width and its height whatever the filters and the typed text leave in the list, so its
  edges and the rows of the class column stay where they are. The name column has one width, and a longer name is cut
  and shows whole in its row's tooltip. The list keeps room for as many rows as it holds with no filter on, up to what
  fits in the window, also when few families or the empty list's text show. A window too narrow for the least name and
  sample columns shows the names without their samples.
- The line of the toolbar's filter summary, and in the `Chips` layout the line of the Show Similar chip, keep their
  room while no filter is on, and the menu may be one line taller for it. A summary or a family name longer than the
  menu is cut at its end.
- The preview banner takes the menu's width instead of widening the menu to its sample.

### craft-color-ui, craft-ui-widgets: CMYK and Grayscale percents with two decimals

- `InkDecimals` sets how many decimals the C, M, Y, K and Gray channels show and take, app-wide.
  `InkDecimals::Hundredths` shows up to two, without trailing zeros ("75", "74.6", "74.61"), and keeps a typed 12.34 in
  the Color panel, the Color Picker dialog and the picker's two layouts. The default, `InkDecimals::Whole`, keeps whole
  percents. An app opts in with `root.values.set(InkDecimals::Hundredths)`. The keys, the wheel and slider drags keep
  their whole steps, and the RGB, HSB, Lab, OKLCH and opacity channels keep their own decimals.
- `ChannelRule::in_scope(ui, model, channel)` gives a channel row an app builds itself the scope's choice, and
  `ChannelRule::typed_decimals` sets the decimals of one row.
- `SliderField::commit_typed` keeps typed numbers in the field until it commits. With `typed_decimals`, the slider's
  accessible value text has the decimals the field shows ("36.1231"), where it was rounded to the step ("36"). A field
  with a `number_codec`, `field_decimals`, `lengths` or `round_trip_f32` keeps the slider text it had.
- `NumberField::whole_steps` and `SliderField::whole_steps` keep the number field's keys, step buttons and wheel on whole
  steps where its decimals are finer than the step: Alt takes the plain step instead of a tenth, and a wheel notch lands
  where the same arrow key does.

### craft-ui-patterns: pictures before a choice row's options

- `Param::option_pictures(aspect, paint)` draws a picture before the label of every option of a choice row, in the open
  list and on the closed field, through `Select::picture`. `paint` gets the option's id. The pictures take the place
  of the row's option icons. The options keep their labels as their accessible names, and the row stores the same ids.

### craft-ui-canvas, craft-ui-contract: slim ruler strips, and a left ruler that keeps its numbers

- `RulerStrip` sets how thick the canvas rulers' strips are, app-wide. `RulerStrip::Slim` makes them as thin as the
  numbers and the short ticks allow (14 points compact, 15 comfortable), for a drawing canvas that shows no text or
  page ruler along them. The default, `RulerStrip::Tall`, keeps the thickness the strips have (18 and 20 points). An app
  opts in with `root.values.set(RulerStrip::Slim)`.
- The left ruler keeps its stacked numbers where a shorter tick would run into one, as at many zooms with numbers of two
  digits or more. The tick is shortened, or left out when a short one would run into the number too; before, the number
  was left out. A number too long for its step stacks its characters closer, down to 0.8 of their size, and is left out
  only where it still does not fit. The top ruler shortens the tick that a long number reaches in the same way.
- `TickRank::length` gives the length of a tick of a rank in a strip of a given depth.

### craft-ui-contract, craft-window: a menu over a floating panel shows above it

- A menu, list, flyout or other popup of the main window or a document window that a palette-level window (a floating
  panel) would cover is also shown in an OS window above the palettes, at the same place. The palettes under it stay
  shown: they no longer hide while the popup is open. The popup's input, focus and keys stay in its own window, which
  gets the pointer events of the one above the palettes. A tooltip of such a popup shows above it too. Where the app
  cannot place a window (Wayland), or the window does not open, the palettes under a popup of the main window hide
  as before. They still hide under a modal layer of the main window. While the app does not have the focus, the popup
  shows in its own window alone. On Windows it also does while it fades.
- A dialog in a window of its own opens hidden while a palette stands above the ordinary windows, and shows once the
  palettes are lowered. Its window also comes in front of a palette that opens or is lowered after it.
- `craft_window::native::Hits::activates` says whether a press activates the window (`WM_MOUSEACTIVATE`). It answers
  `true` unless an implementation overrides it.

### craft-ui-contract: redrawn Zoom, rotate and Hand pointers

- `PaintedCursor::Zoom`, `Turn`, `Hand`, `Grabbing` and `RotateView` have new drawings: smooth outlines, a wider shaft
  on the bent arrows, fanned fingers, and a fist with knuckles. Each shape has a halo of the same width and
  opacity all round. In the `Turn`, `RotateView`, `Move`, `Resize` and `Skew` pointers the halo no longer crosses an
  arrow between its shaft and its head, and it closes the tails of the Rotate View and skew arrows. The skew pointer is
  no longer cut off at the edge of its cursor image. Under a theme with a thick `stroke.thin`, the arrows keep their heads
  and the magnifier its plus or minus. Names, fields, hotspots and colors are unchanged, so every app
  shows the new drawings with its next craft-libs update.

### craft-ui-contract, craft-ui-panels: a dialog on a short screen keeps its buttons in reach

- A ruled header with `HeaderRoom::Full`, as every dialog's title row has, keeps `HeaderRoom::Half`'s room when the
  container's room cannot hold the header, the footer, the end region and a control row of the body (`size.control.md`),
  or the body's own height when shorter, as shown, with the whole room. A body that scrolls, or a collection body that
  scrolls itself, takes the room the header gave up, up to its content and any horizontal scrollbar lane. A capped
  scroll view, including its horizontal bar, stays above the footer. On a short screen a dialog's buttons and a row of its
  body come into view 1 `space.pad.dialog` sooner, as they did before dialogs took the whole room.
- `BodyCx::header_room` gives the header hook the room the header keeps above and under its row this pass. The title
  band of `DialogHeaderLook::Band` reads it, so the band still ends at the rule when the header gives up room.

### craft-ui-panels: a panel's least width can follow its content

- `PanelSpec::least_width_from_content` keeps the panel's group at least as wide as the group measures at its least
  with the panel shown, padding included. `DockArea` measures it in each pass that runs the panel's group and applies
  it to the splits, dock columns and floating windows that hold the panel from the next pass, on top of
  `PanelSpec::limits`. A minimized group, a group the host's `group_view` shows and a `host_body` panel are not
  measured, and a stepped column (one with steps and a valid `PanelSpec::grid`) keeps the widths of its steps.

### craft-color-ui, craft-ui-panels: a swatch pair can fill its width

- `SwatchPair::fill_width(true)` grows the two wells, in proportion, to take the width of a room wider than their full
  size, such as under a two-column tool rail. The Default and Swap buttons and the widths of the outlines, the gap and
  the frame stay. It is off by default.
- Round wells drawn smaller or larger than their full size keep corners of half their drawn side.
- A `ToolRail` with `footer_scrolls` measures a footer item whose height follows its width, as this pair's does, at the
  width the rail gives it.

### X11 tool windows stay off the taskbar

- Repinned egui at `131f0f905fe8836407e92f2d7a3628133e2bcb6e`, the head of egui's `next` branch and
  `craft::egui_fork::REV`, and winit at `60d49bec0ab21a0f085dd0f89587771d42fdeda4`, the head of winit's
  `craft/0.30.13` branch and `craft::egui_fork::WINIT_REV`. On X11, egui-winit now passes
  `ViewportBuilder::with_taskbar(false)` to winit's new `WindowAttributesExtX11::with_skip_taskbar`, which sets
  `_NET_WM_STATE_SKIP_TASKBAR` (storytold/egui#117, storytold/winit#72). A window from `WindowSpec::tool()`, or one
  with `WindowSpec::taskbar(false)`, no longer shows on taskbars that read that state, such as the Xfce and MATE
  panels. The winit pin also brings storytold/winit#73 (CI only).

### craft-ui-widgets, craft-ui-patterns: refuse a typed decimal separator

- `NumberField::refuse_typed_decimal` and `Param::refuse_typed_decimal` make a number field ignore a typed ".", "," or
  Arabic decimal separator, whatever the locale writes. Pasted text keeps its separator, so with `whole_only` a pasted
  "33,6" under a German locale still rounds to 34 with the range alert. It is opt-in and not implied by `whole_only`,
  which still takes a typed fraction and rounds it on commit.
- `UnitSelect::refuse_typed_decimal` passes the option to the number field beside the unit menu, and a
  `Param::number_with_units` row, whose menu is its own, now takes `Param::refuse_typed_decimal`. Such a row still
  ignores `whole_only`, so a pasted fraction there is not rounded.

### craft-tablet: the Wayland pen shows the UI's cursor image (breaking)

- On native Wayland at display scale 1, the pen shows the cursor image the UI sets
  (`egui::Context::set_cursor_image`) in place of its cursor icon, as the window's own cursor does. At other scales
  the pen shows the icon. craft-wayland's `Cursor` gains `Image(CursorImage)`, shown on a cursor surface of the tool's
  own where the compositor offers `wl_compositor` and `wl_shm`. Where it does not, the pen shows what
  `Cursor::Shape(Shape::Crosshair)` shows. Without cursor shapes, the crosshair bitmap comes back after an image.
- `Tablet::wayland_reader_started` tells whether `Tablet::start` started the native Wayland reader, so a host can embed
  its viewports only when the reader started. It stays true after the reader stops.
- Breaking: `Cursor` (craft-tablet's `WaylandCursor`) is no longer `Copy`. `compositor_offers_tablet` returns
  `Option<bool>`: `None` when `WAYLAND_SOCKET` is set and not empty, since the app's own connection takes that socket
  and the probe cannot ask that compositor. Before, it returned `false` for such a session, and with `WAYLAND_DISPLAY`
  also set it asked that compositor, which may not be the one the window connects to.

### macOS fullscreen changes that never start are undone

- On macOS, a fullscreen change whose transition never starts is undone
  ([winit#68](https://github.com/storytold/winit/pull/68)).
- Closing a macOS window in exclusive fullscreen releases its display
  ([winit#69](https://github.com/storytold/winit/pull/69)).
- A maximize asked for while a macOS window enters fullscreen is kept when it leaves fullscreen
  ([winit#70](https://github.com/storytold/winit/pull/70)).

### craft-ipc: large replies arrive whole on macOS

- On macOS and the BSDs the server puts each accepted local socket in blocking mode, so a reply or a bulk frame larger
  than the socket's buffer (8,192 bytes on macOS) arrives whole. Before, it was cut off there and the connection closed.
  The optional loopback TCP port has the same fix, also on Windows.
- A connection that waits for input no longer keeps its thread busy on those systems.

### craft-ipc: shutdown does not wait for a peer that reads a large reply slowly

- On a local socket or the loopback TCP port, the server writes a reply, an event or a bulk frame in chunks of at most
  64 KiB and stops between chunks once `Server::shutdown` or drop has set its stop flag. Before, a peer that kept
  reading a little of a large reply (a frame can be 256 MiB) held its connection thread, and shutdown joined that
  thread, until the last byte was sent. Windows pipe writes already end within their own write limit.

### craft-pathops adds checked Boolean operations

- `try_boolean_checked` returns an error when winding checks cannot verify the result or precision cleanup removes a contour.

### Opening Windows menus releases held keys

- Opening a Windows menu sends release events for held keys ([winit#67](https://github.com/storytold/winit/pull/67)).

### canvas: modifier-qualified tool regions

- `ToolRegion::primary_modifiers` and `PartBuilder::primary_modifiers` opt a predeclared area into primary presses
  with exactly the captured button-down modifiers. Hover follows the held modifiers, and an existing drag keeps
  its original owner when modifiers change. Existing regions and parts keep their default routing.
- The non-exhaustive `craft_behavior::Shape` carries the optional qualification in its recorded hit metadata;
  its existing constructor defaults it to none. No input is rewritten or replayed to another owner.

### craft-scraft-format: recording identity on session sources (breaking)

- `Source` gains three optional fields, absent in existing sessions and not written when empty: `media_identity`
  (the new `MediaIdentity`: a managed WAV's Broadcast Wave UMID, or an MXF file package with its AAF slot, MXF track
  and material package), `original_media_identity` (provenance kept when a new file is written: bundle export keeps
  one that is already there, and otherwise copies `media_identity` to it), and `reference` (the new `SourceReference`:
  linked in place, the content digest of the last verified file, and a resolved location that is never saved). Bundle
  export clears `reference`, since the bundle's WAV is a new managed file.
- `FileFormat` gains `Mxf`, set by hosts for audio read from an MXF file. A session holding one declares format
  version 3 (`Session::FORMAT_VERSION` is now 3), so older readers refuse it by version. So does a session with a
  source linked in place (`reference.external`), which an older build would otherwise save as managed media.
- Breaking: code that builds a `Source` with a struct literal must add the three fields (SoundCraft, about eight places,
  at its next pin). No exhaustive `match` on `FileFormat` breaks there. Part of storytold/soundcraft#1946.

### craft-avid-media-composer: import a bin's clips

- New `import` and `import_with_checkpoint` map a bin's listed master clips and subclips onto craft-timeline's shared
  `interchange::Project`, ported from FilmCraft's Avid bin import (storytold/filmcraft#1056). Masters are offline media
  found by identity, never by a guessed path. Their mob and source identities, and each subclip's track routing, are
  kept under the `"avid"` key of the item's `ext`. A master only a subclip uses goes in a "Referenced Sources" sub-bin.
  Sequences, effect templates, group clips and motion effects are reported, not imported. See the crate README.

### craft-audio: waveform overviews saved to disk

- `peak_file` (feature `peaks`): a versioned file of a source's waveform overview at several zoom levels (min, max
  and mean square per bucket), tied to the source by its length, modification time, a fingerprint of both ends,
  sample rate, channels and frames. `PeakFile::open` checks the header, layout, length and chunk table, and refuses a stale,
  truncated, damaged or oversized file; `PeakFile::read` reads any run of buckets of a level and
  checks the bucket data of only the chunks it touches, returning `Corrupt` for a damaged one
  (storytold/soundcraft#2229).

### craft-timeline: one reading of In and Out

- In and Out each name a frame and both frames are in the marked span, which ends one frame after the Out mark at the
  axis's frame rate. `TimelineModel::in_out` and the `in_out` props of `TimelineRuler` and `WaveformStrip` say so,
  and every widget reads the marks this way, as the ruler's band always did: the Timeline panel's lanes wash the same
  frames the ruler's band shades, In on Out washes one frame instead of none, and `WaveformStrip` shades through the
  Out frame (storytold/craft-libs#7326).
- Snapping lands on In and on the span's end, where the band ends: with the panel's snap targets, and with the Shift
  snap of a `TimelineRuler` given no snap targets. That Shift snap used to land on the Out mark itself, so a Shift
  scrub to Out on a monitor ruler, or on the panel's ruler with snapping off, now lands one frame later, at the band's
  end.
- Hosts must pass the Out mark itself, not the span's end. A host that passes the span's end gets the lanes' wash and
  a waveform strip's shade one frame too long, as the ruler's band already was, and Out's snap one frame late.

### craft-media: the sample description an MP4 track decodes

- `isobmff::Track::decoded_entry` is the sample description `Track::codec_params` describes: the first sample's,
  or the first entry for a track without samples or when that index names no entry. A track's samples can use
  another description than its first, so a stream's size, colour or Dolby Vision configuration is described from
  this entry; `Track::video` and `Track::codec` still read the first entry. A track whose samples use more than
  one description (`Track::has_mixed_descriptions`) needs the entry per sample: `decoded_entry` describes only the
  samples that name it, and another sample's is the entry its `Sample::description_index` names in
  `Track::entries` (storytold/craft-libs#7216).

### craft-media: Matroska block addition mappings

- `matroska::MkvWriter` writes a track's block addition mappings: `TrackSpec::block_addition_mappings`, a list of
  the new `matroska::BlockAdditionMapping` (RFC 9559 `BlockAdditionMapping`: `BlockAddIDType`, and the optional
  `BlockAddIDValue`, `BlockAddIDName` and `BlockAddIDExtraData`), goes in the track's `TrackEntry` in order.
  `TrackSpec::new` sets none, and a track without mappings is written byte for byte as before. `MkvWriter::new`
  refuses a mapping value under 2, a value with type 0 (whose `BlockAddID` is 1, under the value's range) or a
  name that isn't printable ASCII, which RFC 9559 doesn't allow, and a track with more than one Dolby Vision
  mapping, which would read back as no configuration.
- `BlockAdditionMapping::dolby_vision` (with the `isobmff` feature) is the mapping for an
  `isobmff::DolbyVisionConfig`: its box type as a big-endian integer and its record. A Matroska file keeps a Dolby
  Vision source's configuration when the writer adds this mapping to the track's `block_addition_mappings`, which
  `TrackSpec::new` leaves empty, and `Track::dolby_vision` reads back its summary (storytold/craft-libs#7155).
- **Breaking:** a `matroska::TrackSpec` written as a struct literal adds `block_addition_mappings: Vec::new()`. No
  app builds one: the main branches of craft-launcher, designcraft, effectcraft, figcraft, filmcraft, lightcraft,
  pdfcraft, photocraft and vectorcraft use `TrackSpec::new`.

### craft-media: Matroska integer elements over 8 bytes

- The demuxer reads an integer element over 8 bytes, which EBML does not allow, as absent: the field keeps its default,
  or what an earlier copy of the element set. It read the element's first 8 bytes before, so a damaged header limit,
  version, timestamp, track number or other integer could take a value the file does not state.
- Breaking: `matroska::ebml::uint` returns `Option<u64>` and `matroska::ebml::int` returns `Option<i64>`, `None` for
  data over the new `matroska::ebml::MAX_INT_LEN` (8) bytes; 0 to 8 bytes read as before. No app used them at the time
  of writing. Migrate by treating `None` as an absent element, for example `uint(data).unwrap_or(default)`.

### craft-media-source: a video stream's Dolby Vision configuration

- `VideoStreamInfo::dolby_vision`, an `Option<craft_media::dolby_vision::DolbyVisionSummary>`, is the Dolby Vision
  configuration a source read from the video track it decodes. `None` says only that none was read, not that the
  track has none (the field's documentation lists why), so a caller that must know reads the track again.
  `DolbyVisionSummary::base_layer` says what its base layer shows as without the Dolby Vision metadata, and
  `base_layer_compatible` is true only for a base layer known to display without it. False means unknown only for
  a base layer whose compatibility ID is reserved or unlisted; for ID 0 (as in profile 5) or a stream with no base
  layer, it means none displays without the metadata. Saved stream information leaves the key out when it is
  `None` and reads a missing key as `None`, so information saved earlier loads unchanged, its configuration unknown.
  craft-media-source turns on craft-media's `serde` feature (storytold/craft-libs#7109).
- **Breaking:** a `VideoStreamInfo` written as a struct literal adds `dolby_vision`: the configuration the source
  reads from the track it decodes, or `None` when it reads none, as craft-libs' Y4M and offline test sources do
  (their formats can't carry one). Of the apps, only EffectCraft builds one, in `crates/media/src/craft_source.rs`
  and `crates/media/src/craft_source/raw_avi.rs`. FilmCraft and craft-libs' `timeline` crate have
  `VideoStreamInfo` types of their own.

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

### craft-video

- Decode ProRes alpha coded only for the visible lines of a partial bottom row, preserving full-buffer terminal-difference compatibility.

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

### craft-prproj: panel colour labels and the media path order (part of storytold/craft-libs#6756)

- `ProjectEntry::color_label` holds a project panel item's colour label index (0 to 15) and `import` sets the
  matching `Label` on panel items (media, generated media, adjustment layers, subclips and sequences), so each
  keeps the label Premiere shows instead of the importer's default. `Item::color_label` does the same for a
  timeline clip, which keeps the label it had when placed. When the stored label is absent or not one of the
  sixteen labels, the item or clip keeps the importer's default, so do not expect every imported item and clip
  to carry a stored label. `ProjectEntry` and `Item` gain a field: code that builds one by hand adds
  `color_label: None`. When two non-subclip panel entries resolve to one item only the first entry's label
  applies: file media match by resolved path, generated media by generated code and Media object UID, and
  adjustment layers by master clip UID. A subclip always keeps its own label.
- A media path is `FilePath`, else `ActualMediaFilePath` (it was the other way round). Premiere opens the
  `FilePath` copy when that file exists; when it is missing its choice follows its own media cache, so the
  reader keeps a static `FilePath`-first order.

### craft-prproj (new)

- `read` turns a Premiere project (`.prproj`, gzip or plain XML) into an app-free `Document`: bins and project items,
  sequences, tracks, clips with exact ticks, links, transitions, markers, captions, and Motion, intrinsic audio and
  Lumetri scalar controls as stored. Bounded against hostile input. Moved from FilmCraft (storytold/filmcraft#4504,
  building on storytold/filmcraft#2312) with its history; FilmCraft's own mapping stays in FilmCraft.
  Projects saved in old XML formats (around CS6) keep their tracks, clips, Motion and project panel media.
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
- A hatch's elliptic boundary edge angles (DXF groups 50 and 51) are circular angles in degrees
  in the DXF, and acadrust converts them to and from the ellipse parameter the DWG keeps (0.6.7
  and 0.6.8). Callers that converted these angles themselves for 0.6.6 must remove that
  conversion, or the angles are converted twice.
- DWG 2004, 2010, 2013 and 2018 output includes acadrust's AC18 section map fix
  (hakanaktt/acadrust#280, commit `9338f744`: the named sections are numbered from 1 after an
  empty descriptor), which 0.6.6 to 0.6.8 lack. It is relevant to storytold/cadcraft#3688.

### Windowless root

- Repinned egui at storytold/egui#91 (`399fc6e0`) and winit at `3fd7ae64`. `AppSpec::windowless_root` and
  `InstallSpec::windowless_root` run eframe's windowless root: it is never shown, every document window is a child,
  and the app ends with its last document window. See `docs/craft-framework.md` 2.2.

### UI API compatibility (next minor release only)

- **Breaking:** `craft_ui::tabs::UnderlineFrame` is now non-exhaustive. Obtain frames from
  `SlidingUnderline::update` instead of constructing struct literals; for destructuring, include
  `..` or read the fields directly. This change is for the next minor release, not a `0.1.x` patch.

### Transparent popup windows

- Repinned egui at `430deab94d2b6c1826783bfbe4556eda9a36eb0b`, which brings storytold/egui#97, #75 and #49 on top
  of #94 and #35. Each window's surface now takes its own builder's transparency. A later pin replaces this revision;
  apps that patch egui set `rev` to the revision under "egui window surfaces".
- `WindowSpec::transparent` and its builder set whether a window is transparent where its content draws nothing.
  `WindowSpec::popup` sets it, so a popup's rounded corners show the windows behind it. On X11 without a compositing
  window manager the corners stay opaque.

### macOS live resize of immediate viewports

- Repinned egui at `c81dc5608eb54a4c3ab3894ac1bc4401a1c1befe`, the head of egui's `next` branch and
  `craft::egui_fork::REV`, and winit at `af79913e39d1d2dba01352646c7b4780cc7e7f31`, the head of winit's
  `craft/0.30.13` branch and `craft::egui_fork::WINIT_REV`. On macOS, winit now delivers queued events while the
  user drags a window edge (storytold/winit#65), and eframe paints an immediate viewport at its new size during the
  drag (storytold/egui#111), so a floating panel no longer stays at its old size until the mouse button is released
  (storytold/vectorcraft#11571).
- eframe's wgpu renderer skips redundant paints of unchanged immediate viewports (storytold/egui#112). Viewports containing
  paint callbacks or user textures repaint on every pass, including nested shapes (storytold/egui#115).
- The egui pin also brings storytold/egui#104 (serde_json 1.0.157 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650), #105
  (a mesh whose GPU upload fails is skipped instead of panicking), #109 (opt-in native key tokens and a Windows
  clipboard publisher), and #110 (a failed Cut keeps the selected text). Apps that patch egui and winit set `rev`
  to the full revisions in `craft::egui_fork::REV` and `craft::egui_fork::WINIT_REV`, which later moved again (see
  "X11 tool windows stay off the taskbar"), and update their lockfiles to select `serde_json` `1.0.157` or later.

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

### craft-scanner: scanner acquisition (new crate)

- PdfCraft's scanner layer, moved here from its `crates/network-scan` (storytold/pdfcraft#9274) with the same
  behaviour, limits and tests: mDNS discovery of scanners and printers, an eSCL client limited to local-network
  addresses, installed Windows scanners (`Windows.Devices.Scanners`) and Linux SANE drivers (`scanimage`).
- Public types are `#[non_exhaustive]`, with `Settings::new` and `Device::new` to build them. A private CA
  certificate for an `https` scanner comes through `ScannerOptions` and `Scanner::with_options`; the crate no
  longer reads PdfCraft's `PDFCRAFT_SCANNER_CA_PEM`. Temporary scan folders are named `craft-scan-*`.
- Every route fails with `ScanError` instead of a `String`. `ScanError::kind` names a cause the app can act on:
  an empty feeder, a jam, a double feed, an open cover, a busy or resting scanner, an offline or missing driver,
  an unsupported setting, a refused address or a reached limit. Its text is `ScanError::message`.
- `Source::Auto` scans the feeder when it holds paper and the glass otherwise, on every route. It is listed in
  `Capabilities::sources` when one route has both. Each route contributes only colours and resolutions both sources take.
  `Source::AutoDuplex` is the same choice with a two-sided feeder scan, listed when the feeder scans both sides.
- On Windows, mDNS discovery runs in Rust on WinRT datagram sockets that share UDP port 5353 with the Windows
  DNS Client, one per network adapter. It no longer starts PowerShell, so a PowerShell policy no longer stops it.
- SANE feeder scans turn on the driver's own deskew option when it lists one; glass scans ask to turn it off.
  Every scan result has `deskew`
  (`Deskew::NotAsked`, `Accepted`, `Unavailable` or `StillOn`), so an app can say when a feeder's pages are as fed.
  `Settings::with_straightening(false)` (field `straighten`, on by default) requests the same for a feeder scan.
  A SANE driver that keeps it on anyway reports `Deskew::StillOn`.
- An automatic eSCL scan whose feeder is emptied after the status read scans the glass with fresh connections under the same job lease.
  This covers both a feeder job the scanner refuses and one it takes and then finds empty before a first page,
  once that job's release is confirmed. A resting or busy scanner is not asked its status first, and a scan
  cancelled before it starts asks nothing. A cancel heard once, by any check of the scan, the release monitor's
  and the background status reads' included, counts for the rest of it: after a feeder refusal or an empty feeder's
  release it both keeps the glass job from starting and is reported. A document request that fails after documents
  arrived names the scanner's answer in `warning`. A feeder job that counted scanned images but sent none, or that fails
  while still processing, is an error, not an empty feeder, so no glass job follows it; an image only the background
  status read heard counts too, and a scan that kept a PDF before a later page failed is not said to have sent no
  document. Neither is a job creation the scanner did not confirm, such as a redirect. A SANE
  scan cancelled while its pages are collected is a cancellation, not an empty feeder. An eSCL cancel that arrives
  while a finished job is being released keeps the pages, says so in `warning`, and rests the scanner, also after a
  failed transfer, whose error stays in the message. A retry window's last status read that confirms the feeder
  empty, with nothing scanned or sent, also lets an automatic scan take the glass, unless the read is ready only
  after the window ends.
- A setting a driver accepts but changes is refused: a SANE resolution that reads back different, a SANE
  scan size the driver rounds below the paper, a Windows driver that crops pages automatically and cannot stop.
- An eSCL job whose release after a complete transfer is not confirmed says so in `warning`.
- `ScannerOptions::image_count` (`ImageCount::Unknown`, `Pages` or `Documents`) says what a model's finished-job
  image count counts. With it unknown, a count that may mean every page or one document missing keeps the PDFs and
  says in `warning` that the scan could not be confirmed complete; a cancel at the end adds to that warning
  rather than replacing it. A count of documents is checked with or without a PDF inspector. Only the finished job's
  own count confirms what arrived; a count read while the job was still processing does not. A count heard while
  the job ran, by the background status reads too, that is larger than what arrived and than the finished job's own
  count says that pages may be missing, however the transfer ended, and with a failed transfer's error or a cancel
  rather than in place of it. Only a job reported complete gives that finished count. More PDFs than it counted is no
  shortfall; with the unit unknown, a count that only one reading leaves short, or that is above the documents
  received when no PDF inspector counted their pages, is a warning. A count heard is kept however it was read: with
  a feeder fault, by a final status read that confirms nothing, to explain a failed request, and when a cancel leaves
  no PDF. A page counts only once its PDF is kept, and a finished count no inspector checked cannot account for
  itself. A cancel heard while the tray is read wins over its fault, and a failed transfer's error stays with a
  cancel heard after it. A refused connection during `Scanner::capabilities()` reports `Offline`.
  Each address in a retry gets only the remaining connection budget. TLS measures elapsed time from
  the start of that address attempt. Cancellation is checked before the glass job is sent, and cleanup
  preserves PDF inspection errors.
- Automatic resolution offers use first-profile order when the shared comparison budget runs out.
  `Capabilities::resolutions_complete` says whether `resolutions` is the whole offer. An automatic source compares
  every resolution range of the glass with the feeder's, within a bounded amount of work. Past that bound the list
  may be missing values, and this returns `false` instead of the list silently coming back short. A resolution list
  that many profiles share is looked through once, so repeating a reference to it does not spend that bound. A reply
  whose profiles would pass 4,096 is refused as `Limit`, and a nested source block owns its scan bounds. Nested setting profiles are refused.
  `Source::Auto` needs its glass and its feeder on one route.
- `WindowsScanner::prepare` is refused as `Busy` while a job holds the same device. A Windows job whose stop
  Windows does not confirm keeps the device until Windows reports the job done. If Windows cannot report that, the
  job is watched on a thread that makes the Windows Runtime ready first, for as long as Windows says it runs; one
  whose status can no longer be read is let go after ten minutes. If no such thread can start, the scan still returns
  its pages, and the next scan through any route checks whether the job has stopped. A `report` that
  panics once a job is submitted stops the job and leaves the device reserved until Windows reports its end. A
  spool folder that cannot be removed when a scan or job ends is removed by a later scan. A started Windows scan
  that sends nothing for two minutes is stopped, keeping the pages it sent with that warning, even when Windows then
  lists only those pages. A scan cancelled before Windows was asked to scan, configuration included, sends nothing
  and starts no rest. A driver fault while choosing the scan format, a failed format or colour query included, keeps
  the driver's reason instead of reading as an unsupported format or colour. The last transfer report counts the
  bytes of a job that finished before its first progress sample. A job Windows loses track of on a volume without
  hard links has its completed pages read before it is stopped, and the pages finished during a stop are counted
  against the completed total, so an unfinished file is not taken for one. They are kept even when a page could not
  be read before the stop, whose reason stays in `warning`; a completed file that cannot be read no longer keeps the
  files after it from being read, and still counts when the files the stop completed are chosen. One the driver held
  through the stop is read after it, in its place. Recovery keeps no more than the document limit across its passes,
  a held file that cannot be read does not keep the ones after it from being recovered, and the spool is listed once
  for each choice, so a file removed meanwhile does not let an unfinished one in. A host callback that unwinds while
  the job runs stops it and keeps the device reserved until it ends, and a rest after a failed job holds the device
  whichever name it is asked by. A feeder offers the largest page size it takes, not only the selected one, and a
  fixed paper selects its page size before the scan area is checked. Full selects the largest available area.
  Fixed paper choices use each supported area, so Letter and A4 can both be offered without Legal.
  Cancellation recovers files completed during the stop wait when the earlier files can be identified.
  A file over the limit leaves room for later files within the scan limits. A warning that joins two messages, on Windows
  or Linux, shows one period between them.
- A SANE driver that cannot open a device another program took fails as `Busy`, when scanning or inspecting it.
  Resolution axes that share a
  grid but none of its offered values still offer resolutions both accept. A read-only deskew option is never sent,
  but is read back, so a driver that keeps straightening on reports `Deskew::StillOn`, and one that reads on when
  straightening was asked reports `Deskew::Accepted`; a deskew switch that may also be left on automatic
  (`auto|yes|no`) is used too. An option the device sets in hardware is never set and offers only its current
  value; a resolution set so is still read back, so one the device changed since it was listed is refused, and one
  the driver lists without a number too. After the scan, such a resolution is read again, from PNG density for a shared
  resolution or from the driver for independent axes. An omitted straightening switch is also checked. A change since preparation is what
  `dpi` and `deskew` report, with a warning that says so. A page
  already in place when a scan is cancelled is kept, and none past the driver's count is read after a cancel. A
  helper a failed or stopped driver started is stopped with it, also when the scan is cancelled while its pages are
  collected, or when it reached the page limit. A driver's process group is led by a small process the crate holds
  until the group's last signal, so a signal never reaches a group that reused its number, even when the host
  ignores SIGCHLD. A query whose driver the system reaped first is an error, as whether it succeeded is lost. A scan
  cancelled before its driver started leaves the device free, with no rest. A denied stop signal is reported
  without waiting on the caller thread for a running driver. The cleanup worker starts before the driver,
  keeps the scanner busy until it exits and preserves the original stop warning alongside cleanup errors.
  An unconstrained resolution retains its current DPI.
- Discovery offers a scanner only once its TXT record was read or asked for without an answer, so no scan path is
  guessed for one never asked. It accepts names of up to 255 bytes before the terminating zero (RFC 6762), keeps a
  reply's other records when one record's target cannot be read, and takes only the first occurrence of a TXT key
  even when its value is not text. A network interface that cannot join the mDNS group is still asked, by unicast.
  An IPv4 address is offered only when routing reaches it through the interface that heard it, and a unicast reply,
  from a link-local address too, only when it comes from a subnet of the interface that received it. Each address
  family has its own quota per host, and a withdrawn address heard again counts against it. A scanner service known
  only by name still keeps a printer's guessed scan path from standing in for it, but a scanner on another host with
  the same name does not. A TXT question counts as unanswered only on the links it was sent on, and each exchange's
  own subnets judge its replies, so a link that comes up during a browse is used. A name compressed through earlier
  names is read up to the same 255 bytes. Replies to the unicast queries are read in short passes that stop at a
  cancel or the browse's deadline. On a system whose sockets cannot say which interface a reply arrived on and where
  it was sent, discovery fails as `Unsupported` instead of trusting private source addresses. A network interface
  that is down has no subnet, and an address the scan client would refuse is not offered. A link that missed
  service questions is asked again only when eligible for discovery. Windows keeps eligible adapters in the
  retry set even when their sockets fail to open or setup uses the whole exchange before a query can be sent.
  Discovery reports failure if all attempts expire during setup. Each Windows question has its own response window.
  A withdrawn last address also withdraws the hostname. A TXT question sent with only part of its window does not settle the
  scan path, and a printer's scan path does not go to a scanner whose UUID names another device. On Windows, a
  socket operation still pending when the browse ends is cancelled, not waited for.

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
