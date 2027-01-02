# Changelog

All crates share the workspace version. See [the versioning policy](docs/versioning.md).

## Unreleased

### craft-ui-patterns: the preset manager drops events about rows it no longer shows

- `HostedPresetManager::names` and `rows` with other names, and a change of the kind, drop the events not yet taken that
  name a preset or a group, such as a Delete, a Rename or a command of the row menu. Before, their index could name
  another preset when the app took them. A press of the footer's Delete or of a button in `selection_actions` that is
  not yet taken is dropped too, as those of Rename…, Delete and the item actions were already.
- `rows` with the same names drops those presses too when it makes a group of every selected preset.
- From a kind change until the app sets the names of the new kind, `take` reports no event about a row, and the commands
  of the row menu are disabled.
- An app that refreshes the names of the kind shown calls `take` first to lose no event. A pick of another kind drops the
  events about the rows of the kind before, whenever the app calls `take`.

### craft-automation: a sign-in and a long request can be canceled, and requests name their connection

- `ControlClient::connect_until` and `connect_challenged_until` sign in like `connect` and `connect_challenged`, with a
  deadline for the whole sign-in and a `cancelled` function that ends it.
- `ControlClient::call_until` also asks `cancelled` before and while it sends the request and while a reply arrives in
  parts.
- A reply has one deadline, `CALL_TIMEOUT` after the request has been sent, however many parts it arrives in. A call
  that passes it fails with "timed out waiting for the reply".
- When a server refuses a request before all of it was sent, the call returns the refusal and `is_broken` stays false,
  if the refusal can still be read. Windows drops it when the server resets the connection; the call then returns the
  error of the failed write, as it always did before.
- `ControlRequest::connection` is the `ConnectionId` of the connection a request came on. `ServeOptions::disconnected`
  and `AgentLink::disconnected` take a sender that gets this id when the connection has ended. Apps that use neither
  see no change.

### craft-svg, usvg: what is in a symbol is measured by its `viewBox`, and named font sizes follow CSS

- A percentage in a `<symbol>` with a `viewBox` is of that `viewBox`. Before, it was of the size of the `<use>` element,
  so the shape came out too large or too small.
- A percentage in the size of a `<use>` element that shows a symbol is taken once. The symbol's own `width` and `height`
  count where the `<use>` has none, also in `craft_svg::paths`, which goes on with the `viewBox` where neither has one.
  It does the same for a size of the symbol that it cannot read, such as `50%`, with a line in `Imported::warnings`.
- The size of a `<use>` element that shows an `<svg>` no longer goes to every `<svg>` inside it. A nested `<svg>` with
  only one of `width` and `height` is clipped, with the other as 100%.
- A symbol or a nested `<svg>` with a `width` or `height` of 0 is not drawn. A negative one is read as `auto`.
- The font sizes `xx-small` to `xxx-large` are the parts of the default size that CSS Fonts 4 gives, in place of powers
  of 1.2 of the parent's size. `doc_style::parse_font_size` reads `xxx-large` too.
- The limit on attribute work (`guard::too_wide`, `Limits::attribute_work`) also counts namespaces, so a file with very
  many of them can be refused.

### craft-ui-panels: the toolbar drawer's menu and close buttons stand at the end of its header

- In `ToolbarDrawer` the menu button and the close button stood right after the title. They now stand together at the
  end of the header. Their order, names and the drawer's width are as before.

### craft-layers: the eye's menu leaves out label colors on a layer that takes none

- New `LayerTree::label_colors_in_eye_menu`, `true` by default. Where a tree answers `false`, the menu on the eye of that
  layer lists only Hide/Show this layer and Show/Hide all other layers, and a color picked for several selected layers
  goes only to those that take one.
- `FakeLayers` has the new field `uncolored` for it.

### craft-automation: the menu of an action or set closes when its row is gone

- The row menu of `ActionsPanel` closes when the list changes so that another action stands at its place, or its set is
  deleted or renamed. Before, its items could play, delete or change another action.

### craft-color-ui: a paint chip's arrow can point up while its popover is open

- New `PaintChip::expanded`. A host that opens its own popover from the chip passes whether it is open: the arrow of
  `PopupMark::Menu` points up while it is, and the chip reports the state to assistive technology. A theme's own
  dropdown icon is drawn the same in both states, and a display-only chip reports none. Without it nothing changes.

### craft-ui: a table's `Fill` column keeps the least width it declares

- A column made with `ColumnWidth::fill_at_least` is no longer narrower than that least in a table. The other `Fill`
  columns share what is left, and the table scrolls sideways when the columns do not fit. A width the user dragged stays
  as it is.

### craft-ps, craft-font-instructions: more characters of an EPS page are drawn with their font's instructions

- The TrueType instructions of an EPS file's fonts are now limited by the work they do. The limit used to assume that
  every program runs a million instructions, so a page with many different characters of an older Chinese or Japanese
  font showed the later ones with their strokes scattered. Files whose programs do run that long stop sooner.
- A character whose program is stopped by this limit is drawn from its stored points, with the same warning as before.
- CFF and Type 1 glyphs that end in an error, both glyphs of an accented Type 1 character, and the lists of parts of
  TrueType glyphs now count toward `Limits::steps`. A failed glyph is not run again for the next character. A TrueType
  glyph that leads to more than 16,384 references to parts is left out, with a warning.
- Breaking: `FaceOutlines::draw_within` takes a `WorkLimit` in place of a `Cell` of program points. Make one with
  `WorkLimit::new` and a number of instructions. `FaceOutlines::start_within` and `FaceOutlines::new_within` take the
  work of the font's own programs from it, and `FaceOutlines::parts_within` counts the references to parts that a glyph
  leads to.

### craft-font-os-windows: GDI is asked only for the fonts that DirectWrite's font set lacks

- `gdi_font_files` takes the files of installed fonts from DirectWrite's font set. It asks GDI for a font's file only
  when the set has fewer fonts of that name than GDI lists, has one from outside the folders of installed fonts, or has
  no font for a full name that GDI lists.
  Fonts that are loaded at run time are still listed by their own files. Before, GDI was asked for every font at each
  launch.
- When several installed files have the same font name, `gdi_font_files` lists all of them, also when GDI is asked for
  that name. If DirectWrite gives no font set, GDI is asked for every font as before and can give one file for such fonts.

### craft-font-catalog, craft-font-os-windows: a scan on Windows lists DirectWrite's fonts without opening them

- A catalog's scan and `listed_font_files` take the files of the installed fonts from DirectWrite's font set. Before,
  DirectWrite opened every installed font for it at each launch, also with a saved font list. If DirectWrite gives no
  such list, the files are looked up as before.
- On Windows a scan no longer builds the collection of `system::collection()`, unless DirectWrite gives no such list.
  The first call of `collection()` builds it, and `system::generation()` is 0 until then. An app that wants it ready
  calls `collection()` on a background thread.
- `listed_font_files` on Windows gives the files of the font store that have a font file's extension without opening
  them. As before, the store is walked to a limited depth.
- On every system, a font that the font service or a lister names inside the font store has `Source::Store`, also in a
  folder deeper than the scan walks, and when a system or app folder holds it too. Before, such a font had
  `Source::System` or `Source::App`. `Catalog::store_changed` compares the folders of such fonts too.
- New: `craft_font_os_windows::directwrite_font_files(check)`.

### craft-font-catalog, craft-font-os-windows: an app can end the font scan before it quits

- New: `app::stop()` ends the scans, the rescan of an activation and the watches of the global catalog, and waits at most
  `app::STOP_LIMIT` (2 seconds) for them. Call it after the last window has closed and before `main` returns. Without it,
  the process can end while a thread is inside the system's font service, and on Windows such a process can end with an
  access violation (0xc0000005). A test program that starts the scan calls it at its end.
- New: `Catalog::stop(limit)` does the same for any catalog. A scan stops between two fonts and keeps nothing it read,
  and the saved font list stays as it was. The catalog starts no scan and no watch afterwards.
- New: `craft_font_os_windows::gdi_font_files_while(refresh, go_on)` and `directwrite_font_files_while(check, go_on)`,
  which stop before the next font.

### craft-dialogs, craft-host: file dialogs open for an XWayland window on compositors other than GNOME's

- In a Wayland session an app whose window runs through XWayland no longer names that window as the parent of Open,
  Folder and Save dialogs, except on GNOME. On niri before 26.12 the named parent made GNOME's file chooser crash, and
  no dialog showed. X11 sessions and GNOME keep the dialog attached to the window.
- On Linux and the BSDs the log has a line when a file dialog ends without a file. A Save that the user ends with Cancel
  in the portal's dialog, or that the app cancels, writes none.
- The default log filter of craft-platform (`LogNames::default_filter`) now keeps the `info` lines of craft-dialogs.
- New `DesktopKind::from_vars` in craft-host reads the kind of desktop from environment variables. craft-window and
  craft-platform use it in place of their own copies of the rules. An empty `KDE_FULL_SESSION` or
  `GNOME_DESKTOP_SESSION_ID` now counts as unset.

### craft-plotter: an HP-GL plot that is cut off can be ended with the pen up

- New `hpgl::ending::PlotFollower` reads an HP-GL or HP-GL/2 file in pieces while it is sent. Its `ending` says at any
  byte how many more bytes of the file finish the open coordinate pair, curve or instruction, and which bytes end the
  plot after them.
- It ends an open label with the terminator in force, leaves polygon mode without drawing, lifts the pen and puts it
  away. A file that switches the printer language also gets the Universal Exit Language.
- `Ending::complete` is `false` when an instruction was still open after 1,024 bytes or the given bytes show that the file
  ends inside one. When `Ending::more` is larger than the rest of the file, the file ends inside printer data. The plot
  is then not complete either, whatever `complete` says: the plotter can take the closing bytes as data and leave the pen
  down.
- Nothing calls it yet.
- The HP-GL reader no longer counts leading zeros among the 18 digits of a number that it reads, so a padded number such
  as `0000000000000000005` is 5.

### craft-font-manager, craft-ui-contract: a menu over the font list keeps the preview off the fonts under it

- In a floating panel the font list shows in a window of its own, and so does a menu opened from it, such as Script.
  The fonts under that menu are not previewed while the pointer is on it, and a preview ends when the menu opens over
  it. Before, they were previewed where the window system also reports the pointer's moves to the list's window. The same
  holds for every window under a popup window opened from it. The window keeps its hover while a button is held and in
  the pass of its release. A popup that passes the pointer changes nothing, nor does one on a platform that reports no
  window places.
- New `CollectionProps::settled_lead`, also a builder of `List` and the other collections, says what a collection reports
  when the row of its lead leaves and no key had placed the lead there. `SettledLead::Reported`, the default, is a move
  by the keys, as before. `SettledLead::Silent` reports nothing, and the font list, `ComboBox` and a `Select` without
  `preview` use it. A family that leaves the font list under the pointer, such as one whose star is taken off while the
  list shows favorites only, hands its preview to the family that takes its place under the pointer. Before, that family
  stayed previewed after the pointer had left the list. The same holds for a recent family whose recent row leaves while
  the list still shows the family among all families. `FontPickerOutput::rested` reports the family that took its place
  after the tooltip delay, also while the pointer stays still. An entry that an app takes out of the open list of a
  `ComboBox`, or of a `Select` without `preview`, no longer changes the text or the value when the pointer was on it
  last.
- `ComboBoxOutput::preview` ends when text typed over an option that the arrow keys reached leaves that option out of the
  list. Before, the option stayed previewed.
- A secondary click on a font of the library list picks its row as a click does, also while a name is typed. Before, it
  counted as the typed name then, and `FontPickerOutput::picked_style` was `None`.

### craft-font-manager, craft-text: steps through the families add one recent font

- Steps of the closed font field that follow one another, with the arrow keys or the wheel, add one family to
  `FontPickerSettings::recent`: the last one they picked. Before, each arrow key and each wheel gesture added one. Steps
  that end on a host row add no family. When something else changes the recent families between two steps, the family of
  the earlier step stays.
- New `FontPickerOutput::picked_by` says how a family or a host row was picked: `FontPick::Row` in the open list,
  `FontPick::Typed` by name, or `FontPick::Step` in the closed field. `CharacterControlsOutput`, `TypeBarOutput`,
  `FormatTextOutput` and `TextStyleOptionsOutput` have it as `family_picked_by` with the feature `font-picker`.
- `CharacterControlsOutput`, `TypeBarOutput` and `TextStyleOptionsOutput` report the key of a picked host row as
  `host_picked`. Before, they dropped it, so an app could not run a row that it had added to their font list.

### craft-ui-contract: page keys and edge scrolling work in a sheet whose first row is hidden

- Page Up and Page Down in a collection move by a view of rows when its first row is hidden. Before, they moved by one
  row.
- A drag or a marquee held at the top or bottom edge scrolls such a collection. Before, it did not scroll.
- In `craft-behavior`, a page of any size in a grid stops at the first and last rows. Before, a very large one overflowed.

### craft-figcraft-format, craft-deckcraft-format, craft-document-bundle, craft-update: an empty deflated ZIP entry without data is read

- `SeekArchive::read`, `Package::read` and `read_preview_from` return an empty member that is marked as deflated and has no
  compressed data at all. They refused it as damaged before. A portable Windows package with such a file is now unpacked.
- New `craft_zip::entry::zip_file_has_no_data` tells a caller that opens entries of a `zip::ZipArchive` itself whether an
  entry is of this kind. `craft_zip::deflated_entry_without_data_sample` (feature `test-support`) makes an archive of one.

### craft-design-lint: `test-lint` reports a vendored package without a `SOURCE.json`

- `vendor/stale-hash` now also reports a folder directly in `vendor` that has a `Cargo.toml` and no `SOURCE.json`. It passed
  before, and so did every local change in it. A repository with such a copy adds the record, or keeps the finding in its
  baseline. The names count as they are stored, so a `source.json` is not the record on any system. A record that cannot be
  looked up is now an error of the run.

### craft-pdf: `optional-content` reads and edits layers

- The new `optional-content` feature adds `craft_pdf::optional_content`: `layers` lists a file's layers and `properties`
  reads one's name, default state, lock and print and export states; `set_properties`, `set_properties_all` and
  `add_layer` change them in the object layer. A batch opens each list once, so thousands of layers change in one
  call. What a call loads, keeps and copies is limited by size, so a small file made of huge objects is refused, and a
  failed edit leaves the document as it was. An object that cannot be read counts toward the same limit and reads as
  null. Before, an app that edited layers wrote this itself.
- Changing a layer's visibility writes its view state only when a View usage application of the default configuration
  reads it, so a view state that only printing uses stays as it is. An export state that would change when a layer
  prints (always, never, or only while visible) is refused with `LayerError::PrintFollowsExport`; set the print state in
  the same edit.
- The module docs list what it reads the same way the renderer does (the default configuration's lists and the View
  usage state) and what differs; a test draws each case and compares. The two are separate code, not one
  implementation.

### craft-ui-patterns: Save for Web can turn Done into Remember while Alt is held

- A host opts in with `SaveForWebDialog::remember_button` or `HostedSaveForWeb::remember_button`. Then, while Alt is
  held, the Done button reads "Remember" (new word `saveForWeb.remember`). Picking it reports the current settings and
  keeps the dialog open; it writes no file. Hosts that do not opt in see no change: Done keeps its label and Alt + Done
  closes the dialog as before.
- `HostedSaveForWeb::take_remembered` hands the reported settings to the host once, and `SaveForWebOutput::remembered`
  carries them for a host that shows `SaveForWebDialog` itself. Both are a `SaveForWebResult` with no path, so the host
  stores them as it does Done's result.
- After Remember, Reset returns to the remembered settings instead of the opening ones, and is enabled only while the
  settings differ from them.
- New `FormDialog::edited_with` lets the body's owner decide whether the values count as edited, in place of the
  comparison with the opening values. Without it nothing changes.
- The automation field `remember` (`true`) does what the button does; a dialog without `remember_button` refuses it as an
  unknown field.

### craft-theme, craft-ui-widgets, craft-ui-panels: a large warning icon beside an alert's message

- `Alert::icon` shows a catalog icon beside the message. `Alert::icon_size(IconExtent::Message)`, and the same on
  `Prompt`, draws it large. `Icon::extent` takes the same value.
- The side is the new token `size.dialog.message_icon`: 36 points in the comfortable size set and 32 in compact. A size
  set file without it loads with 36.
- `DialogSizes` has the new public field `message_icon`, so code that builds or destructures it field by field must
  name it. No consumer that could be searched uses `DialogSizes`.

### craft-font-catalog: text is shaped with harfrust 0.16, and no function takes or returns its types

- `ShapingFace` is a font face at one setting of its axes. `ShapingFace::new` makes it from a `FaceData`, and its
  `shape_run` shapes a run. It shares the font's bytes and keeps the face's latest shaping plans, so an app needs no
  plan cache of its own.
- VectorCraft is the only Craft app that was found to use the changed items: it calls `shape_run` with a `RunInput` in
  `crates/text/src/shape.rs`. No app was found to use `ShapePlanCache`, `FaceData::harfrust` or `ShapeRunError`.
- An app that shapes runs changes these calls:
  - `shape_run(&shaper, &input, map, plan)` is now `face.shape_run(&input, map)`.
  - `FaceData::harfrust` and `ShapePlanCache` are removed. `ShapingFace` replaces both, and
    `ShapingFace::kept_plans` gives the number of plans.
  - `RunInput` takes a `RunDirection`, a `RunLanguage` and `RunFeature`s. The end of a feature's range is left out, and
    a feature applies to every grapheme cluster whose first character starts in its range, or to single characters in
    a run with `character_clusters`. Of two settings of one feature the later wins, also when it covers the whole run.
    A language tag that is empty or has other characters than ASCII letters, digits, `-` and `_` is an error when it
    is parsed.
  - `ShapeRunError` is an enum. `SourceOffset` is the error it had before. `Limit` is new: a run that needs more steps
    than the shaper allows is an error, where the incomplete glyphs were returned before.
  - `ShapingFace::new` gives `None` for an axis setting that is not a finite number.
- `is_hidden` is true for U+180F, the fourth Mongolian variation selector, which the shaper now hides as it does the
  other three. Text with it stays in a font that has no glyph for it.
- `ShaperRules::in_face` composes Hebrew letters and points into presentation forms in more fonts, as the shaper now
  does: where no GPOS table names the Hebrew script, and where a kerx table takes the place of GPOS.
- Some complex text is shaped differently, for example Indic conjuncts, Khmer, Arabic stretched letters and vertical
  kerning. The harfrust release notes for 0.14 to 0.16.2 list the corrections.

### craft-ui-canvas: the task bar's More menu refuses a wrapped dock row in a debug build

- `TaskBar::more_rows` panics in a debug build on a dock row (`PanelRow::Item`) under `PanelRow::Keyed`,
  `PanelRow::Tinted` or `PanelRow::Hidden` too. Before, only a bare one or one in a submenu was found, and picking a
  wrapped one did nothing. Give the menu a command row instead.

### craft-ui-patterns: the preset manager deselects a preset that becomes a group

- `HostedPresetManager::rows` deselects a preset whose row is now a group of the same name, and takes it out of the
  presses of Rename…, Delete and the item actions that the app has not taken yet. An event not yet taken that names the
  preset, such as a Delete of its row menu, is dropped. Before, Delete could report the index of the group. The other
  selected presets stay selected, and a Shift range starts at one of them.

### craft-zip: `verify` refuses an entry with bytes after the end of its DEFLATE stream

- `SeekableArchive::verify` and `verify_into` refuse an archive when the DEFLATE stream of an entry ends before the
  compressed size that the entry declares. The bytes between the two passed without notice before. Reading the entry
  still ignores them.
- craft-zip needs flate2 1.1.10 or later. With it, `verify` and every read refuse a DEFLATE stream that is cut off before
  its last block, also when all the declared bytes are there.
- `Archive`, `SeekableArchive` and `lenient::read_entry` read an empty entry that is marked as deflated and has no
  compressed data at all. They refused it as a damaged stream before, and `verify` accepted it.

### craft-font-info: a name in a language without a region gets the Windows ID of the main region

- `authored_names::write_name_table` and `write_name_records` store a name tagged `ja`, `de` or `zh-Hans` under the
  numeric ID of `ja-JP`, `de-DE` or `zh-CN`. A tag that leaves out or adds a script, such as `sr-RS` or `zh-Hant-TW`,
  takes the ID of the published tag. Before, these names had a language tag alone, and a program on Windows that looks a
  name up by the ID of a language in a region showed the English name.
- A name tagged `zh-Hant` has the ID of `zh-TW`, and a name tagged `sr` that of `sr-Cyrl-RS`. Before, they had the IDs
  0x7c04 and 0x7c1a, which Windows takes for Hong Kong and for Serbian in Latin script. A program that asks for the name
  for Hong Kong no longer finds one tagged `zh-Hant`, so tag a name `zh-HK` for it.
- `no`, `ckb`, `qu` and `tl` take the IDs that are published for `nb`, for `ku` in Arabic script, for `quz` and for
  `fil`. `authored_names::published_language` gives that other language subtag.
- A name keeps its language tag, or the ID of its own tag, when another name of the same field has the ID of the main
  region, as `fr` does beside `fr-FR`. `en` keeps its tag, because the default names are in US English. `ku` keeps its
  tag, because it is in Latin script without a region and the one ID of Kurdish is for Arabic script.
- `authored_names::record_language_ids` gives the numeric ID under which each name of a list is stored.
  `windows_language_id` still gives the ID of a tag itself. It is `None` for `ja`, whose ID 0x0011 names no region.
- `authored_names::record_language` gives the published tag of the ID that a name with a given tag is stored under:
  `es-ES` for `es`, and `zh-TW` for `zh-Hant`.
- `az-Cyrl-AZ`, `uz-Cyrl-UZ` and `mn-Mong-CN` have the numeric IDs 0x082c, 0x0843 and 0x0850, in both directions.

### craft-font-catalog: localized family names include more Windows languages

- A name under a Windows ID that skrifa has no tag for, such as 0x0455 for `my-MM`, has its language in
  `FaceInfo::localized_families`, so the font picker can show it.
- `no` and `nb` are one language there, so a legacy name tagged `no` is left out beside a typographic one tagged `nb-NO`.
  The same goes for `ckb` and `ku` in Arabic script, `qu` and `quz`, and `tl` and `fil`.

### craft-font-manager: the font picker finds family names under another code of the interface language

- The font picker takes `no` and `nb` as one language when it looks for the name of a family, and likewise `ckb` and
  `ku`, `qu` and `quz`, and `tl` and `fil`. An interface in `ckb` shows the name under the Windows ID of Central Kurdish.
- Of several names in one script, none of them under the interface's own tag, the picker shows the one of the interface's
  region, also when only one of the two tags names the script, such as `zh-SG` for an interface in `zh-Hans-SG`. An
  interface without a region shows the name of the language's main region, such as `es-ES` before `es-MX` for `es`.

### craft-design-lint: `test-lint` compares the files of vendored copies with their recorded hashes

- New rule `vendor/stale-hash`: a file of a copy in `vendor` whose SHA-256 is not the `sha256` that the copy's
  `SOURCE.json` records. A repository with such a copy records the hash of its file when it changes the file.
- The rule also reports a `.rs` file of such a copy that has no entry in `SOURCE.json`. A repository that adds a source
  to a copy adds its entry, with `null` as the hash of the package.
- Git keeps the line endings of the files in `vendor` as committed on every system.

### craft-ui: one Escape closes the layer over a list that selects several rows

- Escape in a list, a table or a tile grid that selects several items closes the popover, flyout, menu or modal dialog
  around it, and the selection stays. A modeless dialog that holds its edits until OK (`Dialog::holds_edits`, as a
  hosted form does) closes the same way. Before, that Escape only emptied the selection and left the layer open. In other
  modeless dialogs, in a layer with `CancelRule::ClearThenClose`, and where no layer is open, Escape still empties the
  selection.

### craft-ui: Escape in a rename field gives the list the focus back

- Where Escape leaves a text field (`RootEnv::escape_leaves_fields`), Escape in the rename field of a list, a table or a
  tile grid now gives the focus back to the collection. Before, nothing had the focus after it, so F2 and the arrow keys
  did not reach the collection until the next click.

### craft-ui: a middle click on a tab's close button closes the tab

- A middle click on the close button of a tab reports `CollectionEvent::MiddleClick`, as one on the rest of the tab does.
  Before, it did nothing.

### craft-ui: a task bar goes back to its side once that side has room

- A `TaskBar` takes its side by the anchor of each pass. A bar that hung above an anchor with no room below it, such as an
  artboard that reaches the bottom of the canvas, hangs under the next selection when there is room. Before, it stayed
  above every later selection that had room above it, until the bar closed. `Place::following_anchor` sets the same for
  other layers.

### craft-ui: Enter and Escape reach a dialog while nothing has the focus

- While a modal dialog covers a canvas and nothing in the window has the focus, Enter and Escape go to the dialog: Enter
  presses its default button where `Dialog::close_on_enter` is set, and Escape closes it. The canvas's tool, its session
  control and the inline containers that close on Escape (`CancelRule::Close`) get neither key. Before, they took the
  key first: an eyedropper on a canvas took the Escape, and the dialog over it stayed open. A canvas inside the dialog
  still gets both keys.

### craft-color-ui: a Color Picker that opens again at once starts anew

- A Color Picker whose dialog or popover opens again right after it closed has the focus in its hex field, and its
  compare swatch holds the color of this opening. The same happens when a Color Picker dialog replaces one of the same
  key. Before, the picker kept the state of the last opening, which could leave the hex field without focus and make
  "Restore current color" give back the earlier color.

### craft-ui: a dialog that replaces an open one opens anew

- A dialog that replaces an open one of its type in a `DialogHost` counts as opened anew, also in a window of its own. Its
  lists start on the row they open on, its body starts at the top, and it takes its first focus. Before, it kept the state
  of the dialog that was replaced.
- When the new dialog closes, the focus goes back to the control that opened the first one. Before, nothing had the focus.

### craft-ui: a dialog in a window of its own opens anew each time

- A dialog in a window of its own that closed itself, as one does when its OK is pressed, shows again when a `DialogHost`
  opens it again. Before, the host listed it as open and no window showed.
- Its body starts at the top each time it opens. Before, it opened where it was scrolled to when it closed.

### craft-ui: a layer that fades out keeps its scroll position

- The body of a popover or a dialog stays where it is scrolled to while the layer fades out. Before, it went to the top
  during the fade.

### craft-cms: light tints stay light with the Perceptual and Saturation intents in the built-in ink spaces

- This is about the models of `press_generic` and `measured`: the SWOP-like one, FOGRA51 and FOGRA52. With the Perceptual
  and Saturation intents, a light tint or a light gray prints about as light as its source, and a ramp to white has no step
  back in lightness. Before, such colors could print as a middle gray. A light color with more chroma than the press has
  at that lightness still prints darker.
- A strong blue or violet that the press cannot print keeps looking blue or violet with every intent. Before, it turned
  purple. The correction fades out for light tints and for dark colors, and ends at 30% black ink. Printable
  colors, grays and other hues keep their inks with the two colorimetric intents, and `gamut_error` still measures the
  nearest CIELAB match.
- The ICC profiles in `builtin` come from another model and do not change. An app that stored inks or tables computed
  with `GenericCmyk::from_lab`, `from_srgb` or `separate` has to compute them again to get the new inks.

### craft-behavior, craft-table, craft-ui-contract: keys scroll a sheet sideways to the active cell

- A key that moves the active cell of a `CellGrid`, or of another collection that selects cells, scrolls the sheet
  sideways as well as up and down until the cell shows beside the frozen columns. Before, the sheet stayed where it was
  sideways, and the active cell left the view at the last visible column. A screen reader is on the cell then.
- A click on a cell that the view cuts off scrolls the sheet until the cell shows whole. In a merged cell that is larger
  than the view, the clicked part shows whole. What is around the sheet stays where it is.
- Columns beside a docked scroll bar (`CollectionProps::docked_bar`) scroll sideways until the last one is clear of the
  bar's gutter. Before, the end of the last column stayed under the gutter.
- Shift+Cmd/Ctrl+arrow in a `CellGrid`, and End followed by Shift+arrow, scroll to the end of the range that moves.
  Before, they did not scroll. `CellSelection::head_lines` is new and names the row and the column of that end.
- `Collection::reveal_column` is new and asks once for a column to scroll into view. `Collection::reveal` leaves the lead
  on the active cell of a collection that selects cells. Before, it moved the lead to the row it names.
- `ItemLayout::column_extent` and `ItemLayout::frozen_columns` are new, and `SheetLayout` and `SpanLayout` have them. An
  app that gives a collection its own layout with columns has to implement them for the collection to scroll sideways.
- An arrow in a collection that selects cells goes past the cells of a disabled item and of a section header. Before, it
  selected them. `CellSpace::is_selectable` is new and says whether a click or a move may land on a cell.
- `CellSelection::toggle` makes the range that holds the cell the current one. Before, another range could be current: the
  stored selection was refused when it was loaded, and the next Shift+arrow or Tab dropped the other ranges. A merged
  cell goes as a whole at a click on any part of it. `toggle` changes nothing at a cell that `select` refuses.
- A cell that Cmd/Ctrl+click took out stays out until a range is drawn over it, and Tab and Enter go past it. Before, it
  was selected again as soon as another range was added or the current one changed.
- `CellSelection::extend_current` takes the active cell and the anchor into the new range. Before, they could stay outside
  it, and the stored selection was refused when it was loaded.
- `CellSelection::select` and `CellSelection::advance` return true when anything in the selection changed. Before, `select`
  returned false when it ended a run of Tabs alone, and `advance` when only the current range changed.
- `CellSpace::landing`, the cell that a click makes active, `CellSpace::is_whole_rows`, `CellSpace::is_whole_columns`,
  `CellRange::top_left` and `PlacedSelection::removed_cell` are new.
- A press on any part of a merged cell leaves the lead of a collection that selects cells at the first cell of it, or at
  the first part that shows when that cell is hidden. An arrow leaves such a merged cell. Before, it went nowhere along a
  hidden row or column. `CellSpace::shown_part` is new and gives that part.
- A range of a `CellGrid` that is dragged by its border stays in the sheet as a whole, and `GridEdit::MoveCells` names a
  place where all of it fits. Before, the place could be past the last row or column.
- A press or a drag on the headers of a `CellGrid` without cells starts no selection.

### craft-image-codecs, craft-pdf: a JPEG 2000 image opens when its components have different numbers of levels

- A JPEG 2000 image whose components have different numbers of decomposition levels is decoded, such as one whose opacity
  has fewer levels than its colors. Before, `decode` returned an error for some of these files, and a PDF page was drawn
  without the image.
- `decode` converts a raw codestream with brightness and smaller color difference components to RGB. Before, it gave the
  three components as red, green and blue.
- When the system refuses to reserve the memory for a JPEG 2000 image, `decode` returns `CodecError::LimitExceeded`, and a
  PDF page is drawn without the image. Before, the decoder ended the process. This is checked before the decoder runs, so
  the decoder can still fail when the memory is taken in between, or when the system grants more than it has.
- An app has to do nothing for these changes.

### craft-draw: artboard Size preset groups and the stored preset

- `ArtboardPreset::separated` marks the first preset of a group: the Size list of `ArtboardBar` and
  `ArtboardProperties` draws a separator line before it.
- `ArtboardBar::preset` and `ArtboardProperties::preset` take the target's stored preset name. When two presets share
  a size, Size shows the stored one; it showed the first preset of that size.
- `ArtboardBarOutput::preset` reports the index of the preset picked from Size, as `ArtboardPropertiesOutput::preset`
  does, so the app can store its name on the board. Both report a committed pick only (a click, Enter, Tab, or
  the end of a wheel run over the closed field):
  `ArtboardPropertiesOutput::preset` also reported a preset the keys or the wheel previewed, which Escape may still
  cancel. The previewed size still arrives in `size` and `rect`.
- While a Size pick runs, Size shows the previewed entry (a preset, or Custom) as long as the shown size is the one the
  pick began at or the previewed preset's. An app that resizes on the preview no longer ends a Tab or wheel pick of the
  second preset of a size before it is reported, and an app that resizes only on a commit no longer has a pick of a
  preset of another size (or Custom) cancelled under it. A preview made before the app changed the target's stored
  preset is dropped, so a pick begun on one board does not name another.
- Escape on a previewed preset now reaches `ArtboardBarOutput::size` and `ArtboardPropertiesOutput::rect` as a
  `Cancel`, and the `before` of every event of the pick is the size (the rect) the pick began at, so an app that
  applied the preview gets its old size back. A commit of Custom, which has no size, ends the pick with a `Cancel`
  (`Unchanged`); it reported no event before.

### craft-ui-widgets: a panel menu row can have its own label and its own shortcut text

- New `PanelRow::LabelledShortcut(label, command, keys)`: a command row under the caller's label that shows the caller's
  shortcut text in place of the command's chord. Before, a row could have one of the two. Existing rows are unchanged.

### craft-image-codecs, craft-pdf: a JPEG 2000 image that makes the decoder panic is refused

- `decode` returns `CodecError::Malformed` for a JPEG 2000 file on which the decoder panics. Before, the panic reached
  the caller.
- A PDF page is drawn without such an image or mask, as it is without one that cannot be decoded. Before, rendering the
  page returned an error.
- Where a panic aborts, as on wasm32, it still ends the program.

### craft-pdf, craft-raw, craft-image-codecs: a JPEG that makes the decoder panic is refused

- A PDF page is drawn without a JPEG image on which the decoder panics, such as some whose first color component has
  fewer samples than another one. Before, rendering the page returned an error.
- Reading a DNG or TIFF file with such a JPEG returns an error. Before, the panic reached the caller.
- Where a panic aborts, as on wasm32, it still ends the program.

### craft-testkit: a small JPEG whose sampling factors and scans the test chooses

- New `craft_testkit::jpeg::gray` gives a baseline JPEG of 8 x 8 gray pixels with three components, for tests of readers
  with frames that encoders seldom write.

### craft-design-lint: `test-lint` checks that the panics of two image decoders are caught

- New rule `image/uncaught-panic`: a call of `hayro_jpeg2000` or `zune_jpeg` that reads an image outside a closure given
  to `catch_unwind` or to a helper named `guarded`. Both decoders panic on some files.
- The rule reads code outside tests, and the copies in `vendor` too. A marker
  `// image/uncaught-panic: allow(<reason>)` exempts a line.

### craft-pdf: an embedded CMap uses the one that its stream dictionary gives

- A CMap embedded in a PDF can name or hold another CMap in the `/UseCMap` entry of its stream dictionary. Text whose
  codes only that CMap has is drawn and extracted. Before, such codes drew no character or a wrong one. An app that reads
  PDFs through craft-pdf has to do nothing for it.
- Two character codes that share a glyph of a substitute font are each drawn with their own width. Before, the second
  one had the width of the first.

### craft-testkit: suites for every command, writer and scene of an app

- New feature `contract` with the module `craft_testkit::contract`. An app lists its commands, its ways to write a file
  and its scenes once (`App`, `WritesFiles`, `Paints`), and three suites take their rows from those lists, so a feature
  that is added later is checked without a new test.
- `commands::check` covers undo steps, undo, redo, failed commands, and parameters of the wrong type, out of their range or
  with a fraction for a whole number. `writers::check` covers all files of a write and those around its destination, also
  when the write is canceled, and with each failure that the app can cause. It prints a `SKIPPED:` line for each destination
  in a locked folder that it cannot check, because the user of the tests can write there all the same. `painting::check`
  compares the paint of each scene with its reported bounds, and a picture drawn in parts with the whole one.
- `Known` lists the faults that an app has today. A suite fails on a new fault, and on a listed one that no longer fails.
- `Report::unchecked` names what a suite could not check: a command that takes no call, a destination in a folder that
  cannot be locked, a write that cannot be stopped, and a writer or a scene whose check ended early. A listed fault in
  such a row is not reported as one that no longer fails.

### craft-behavior, craft-table, craft-ui-contract: the active cell stays in a table that loses rows or columns

- `CellSpace::place` gives `None` for a column past the last one, as it does for a row that left the order. The rules of
  `CellSelection` that take a cell (`select`, `extend_to`, `add`, `toggle`) refuse such a cell, and those that take a
  range (`select_range`, `add_range`, `extend_current`) cut it at the last column. Before, they selected cells outside
  the table, and a table that reads `row[column]` had nothing there.
- The rules run a stored selection of a table that lost columns from the last column: the active cell and the anchor go
  to it, or to the first cell of a merged cell there, and the ranges end at it. A merged cell that reaches past the table
  ends at the last row and column.
- `CellSelection::fit`, `CellSelection::active_at`, `CellSelection::fitted_active` and `CellSpace::nearest` are new.
  `fit` moves a selection by position into a table that lost rows or columns. `active_at` is the active cell by position,
  in the last column when its own is past it. `fitted_active` is the cell that is selected in place of an active cell
  whose column left, which `toggle` takes out. `nearest` is the cell in the last row or column for a position past it, or
  the first cell of a merged cell there.
- `CellSelection::add`, `add_range` and `toggle` keep the other ranges and the cell selected in place of a lost one.
  Before, Cmd/Ctrl+click on a second cell or a header dropped the other ranges when the row or the column of the active
  cell was gone.
- `CellGrid` fits the selection of its `GridState` to the model in each pass. An open cell that leaves the sheet closes,
  and its text is not reported. An arrow moves the reference of a formula on from the last row or column when its own
  left, and the text of the formula stays as it is until then. A fill, a move or a resize by dragging is canceled with
  `CancelReason::HostChanged` when the sheet loses its cells or its line. A sheet without rows or columns keeps its
  selection in the state, shows none and reports no edit of a cell. Cmd/Ctrl+Home goes to the first row or column where
  all of them are frozen. A merged cell that reaches past the sheet is painted up to the last row and column.
- In a collection that selects cells, the lead goes with an active cell that the host or the sheet's own keys move. Page
  Down after Tab stays in the column of the active cell, and a screen reader reads that cell. Before, both used the
  column of the last arrow key or press. A screen reader is on the row of that cell while its column is scrolled out of
  the view, and on the collection while its row is hidden.
- Such a collection shows a selected cell of a column that left in the last column, where the next key starts. The
  host's selection stays as it is until then.
- An arrow in such a collection selects again, from the lead's cell, after the row of the active cell left. Before, it
  moved the lead and selected nothing.

### craft-ui-contract: a fast double click counts when another button goes down after it

- A double click on a window's title bar, a dock group's header or a tab strip counts when its second press comes in one
  frame with the release before it and the secondary or middle button goes down elsewhere in the next frame. Before, the
  second press did nothing.

### craft-audio-dsp: a raised voice no longer folds back, and the voice pitch effect holds its level around 0

- `voice_pitch` takes out the partials that a higher pitch moves past the Nyquist frequency. Before, they folded back
  into the band: at 48 kHz and +24 semitones, a partial at 11.5 kHz came out at 2 kHz with nearly its full level.
- A sustained tone keeps its level when a shift starts and when it goes back to 0. Before, two copies of the tone could
  cancel for some milliseconds.
- The period of a tone with a strong upper partial is read right. Before, such a tone could come out up to 37 cents off.
- With Keep Formants on, the formants follow the pitch while a shift comes in. Before, they moved by the whole shift at
  once, up to 10 ms ahead of the pitch.

### craft-draw: a new anchor is a corner when Alt is held with Space at the release

- With the Pen, Alt during the drag that pulls the handles out of a new anchor makes the anchor a corner. Space during
  that drag moves the anchor with its handles. Before, a button let go with both keys held left the anchor smooth. It is
  now a corner, with its handles where Space moved them. Alt let go before the button leaves the anchor smooth.
- A drag of Add Anchor Point (`BezierTool::AddAnchor`) does the same.

### craft-ui-contract: pinches, rotations and pastes follow the rules of the wheel and of text

- A window that a dialog in another window blocks takes no pinch, no rotation, no pasted image and no paste by a middle
  click. Before, it dropped presses, keys, the wheel and pasted text alone.
- A canvas that a dialog keeps open (`Sampler::keep_view_open`, `Sampler::pass_canvas_gesture`) is open in its own window
  alone. Before, a press or a wheel turn in another window that the dialog blocks got through at the place the canvas has
  in its own, and an eyedropper's pick there got no press.
- Alt let go after a pinch or a rotation is no press of Alt alone any more, as it is none after a wheel turn.
- A pinch right after a switch back to a window goes to what is under the pointer, as a wheel turn does. Before, it found
  no pointer until the mouse moved. The same goes for a wheel turn and a pinch over a canvas that a dialog in another
  window keeps open.
- An image pasted while the window of a popover or a dialog above a palette has the focus reaches the window that opened
  it, as pasted text does.

### craft-pathops: the outlines of many strokes that lie over each other are united in less time

- `stroke_region` unites the contours of an outline a few at a time also when the outline has slivers that are wound the
  other way than the rest, as it has where a line turns tightly. Before, one such sliver made it sweep every contour at
  once. Slivers no wider than 0.02 point can now count as covered where they lie over another part of the outline. Before,
  each left a gap of its own width there.
- Small contours that lie next to each other share a sweep. Before, each had a sweep of its own first.
- A sweep finds the place of a height on a curve in fewer steps, and looks for each such place once. Coordinates of
  results can change by rounding.
- The outline of a hatch of 393 lines (2,093 contours with 25,491 segments) is united in 0.29 s instead of 0.81 s, and
  that of a denser hatch of 776 lines (1,895 contours with 19,590 segments) in 0.25 s instead of 1.12 s.

### craft-ui-contract: fonts with an empty glyph record or a backward weight axis are drawn

- A font can give its space, or another glyph without an outline, a record that holds more bytes than its header and its
  instructions, such as padding. Text in such a font is laid out and drawn. Before, drawing that glyph panicked, and the
  pass that showed the text stopped there. The change is in `vendor/skrifa`, which an app takes with its own `skrifa`
  entry in `[patch.crates-io]`.
- The automatic hinter of `vendor/skrifa` takes a font whose `maxp` table counts no glyphs. Before, it panicked when the
  font had substitutions.
- `fonts::set_weight`, and with it the fonts that the system provides, leaves a face at its default weight when its weight
  axis has a minimum above its maximum. Before, it panicked.

### craft-ui: an app can underline its links only under the pointer

- `LinkLook::Hovered` underlines a `Link` that stands alone only while the pointer is over it or it shows the focus
  ring. A link in a sentence or on the inverse surface keeps its line, and so does every enabled link at high contrast.
- `LinkLabelLook::Hovered` does the same for the links that label a control and open its options: a `Link` with the new
  `as_label`, and a field's label shown as a link (`SideLabel::link`), which takes no keyboard focus.
- A hidden line keeps its room, so nothing moves when it appears. Apps that set neither value look as before.

### craft-platform: a single document opened from Finder reaches the app

- On macOS the `apple-events` listener now accepts a single file sent directly as well as a list of files.
  The listener is built on `craft-appkit`'s handlers, not on `fmv-macos-events`; its public API is unchanged.
- The listener no longer registers for GetURL, so it no longer discards links. An app with its own URL schemes
  registers its own GetURL handler; before, the listener took those links from it.
- A bookmark in an open request opens only at the path Foundation resolves it to, and only when that is an existing
  file. A bookmark Foundation cannot resolve is refused, and the path it recorded is no longer used in its place.
  The bookmark's recorded spelling of a file name is not kept; Foundation's path is used.
- A bookmark also opens only when the file Foundation resolved it to matches the identity recorded in the bookmark.
  Bookmarks that explicitly record `NSURLFileResourceIdentifierKey` are verified against that identifier; standard
  Finder, Dock, and LaunchServices bookmarks omit that key and are verified by matching volume UUID, creation date,
  and refusing stale path fallbacks. A bookmark recording no verifiable identity is refused.
- An open request naming more than 4096 items is refused whole, with an error (`-50`) in its Apple event reply. Other
  refusals are silent and send no reply error.
- A second listener in one process hears nothing and reports no error; the first keeps its events.
- Dropping the listener removes the process's open-documents and quit handlers even if another handler has since set
  them. macOS offers no way to check which handler is set, so hold the listener until the event loop returns.

### craft-behavior: new panels go behind the tab that a saved layout selects

- `Workspace::reconcile` adds the panels that only the default layout has, such as the new panels of an app update. They
  came to the front of their tab group, and the tab that the user had selected went behind them. That tab now stays
  selected. A new panel that cannot close still shows, and a tab group that is new as a whole shows the default's tab.

### craft-ui: floating dock windows and flyouts keep the least height of their panels

- The least height of a floating window in a `DockArea` holds the tab strip and the least height (`PanelSpec::limits`) of
  each open group, and the strip of each minimized one. It used to be the first panel's least height alone, so a window
  made as low as it goes cut off the foot of its panel or scrolled its groups. A window saved lower than that opens at
  its least height, moved up where its foot would be off the screen. The least height is never more than the float
  area, or the work area of an OS window's monitor, unless that is lower than the title row.
- The most height of such a window counts the strips and every open group too. It used to be the first panel's alone, so
  a panel with a most height did not show all of it.
- A flyout of a collapsed column is never shorter than its tab strip over the least height of the panel it shows, as far
  as the room it opens in allows. It could be made as low as the dock's least group height.
- A floating window whose title row names its one panel (`DockConfig::titled_headers`) counts no tab strip in its
  height, as it shows none. One that fits low content has no empty band at its foot, and one whose group is minimized is
  its title row alone.
- Dragging the top or bottom edge of a floating window whose groups are all minimized no longer changes the steps of its
  column. It set a toolbar with more steps to one.
- At an interface zoom, a floating OS window reopens inside the work area of its monitor. Its saved size and place were
  compared with the monitors without the zoom, so it could open past the end of the work area or be moved without need.
- `column_height_limits` and `placement::place_with_monitor` are new. The second one is `place` with the monitor the
  window lands on.

### craft-ui: groups of a dock column stay within the most height of their panels

- A group of a dock column or a floating window grows no taller than the most height of its panels (`PanelSpec::limits`)
  while another open group can take the room. Groups that were never resized used to get even shares, so two groups with
  most heights of 100 and 400 got 250 each in a window 500 high. When every open group is at its most height, the last
  one still fills the column.
- The divider between two groups stops where a group is at its most height. A height saved over the most height counts as
  that height. Columns whose panels set no most height are laid out as before.
- `GroupSize::most` is new: the most height of a group in `group_heights`, or `None` for no limit.
- `DockColumn::view_height` is new: the height of the view a column with `saved_height_floors` scrolls in. A divider then
  stops where it stays at the release.
- `DockColumnOutput::dividing` also lists the groups that are taller than the height saved for them, and those that are
  shorter than it while their most height allows more. A host that shows a `DockColumn` itself handles a key's move in
  the pass that reports it and a drag when it ends, as `DockArea` does. It saves nothing for a canceled drag, or for a
  drag that moved nothing in a column with room for its groups. Otherwise, where the groups fit without a scroll, it saves
  only the heights that keep the shown layout: those of groups that would change, and that of a shorter group whose saved
  height would make the column scroll.
- In a window resized during a drag, a `DockArea` keeps the heights the groups show at then when the divider moves on and
  at the release.

### craft-ui: windows stay within the monitor they are on, also at an interface zoom

- A floating OS window of a `DockArea` that its content sizes (`PanelSpec::float_fits_content`, or a toolbar with steps)
  is never taller than the work area of its monitor. It was as tall as its content, so its foot could be off the screen.
- A minimized group that the host draws (`DockPanels::group_view`) is as tall as the tab strip of any other minimized
  group. A tool rail shows its grip alone there, and a double click on the grip, or Enter or Space on it, opens it.
  Before, a floating toolbar kept its height while it was minimized, and a docked one showed the top of its view.
  `GroupGripOutput::key_pressed` is new.
- At an interface zoom other than 100 percent, `DocumentWindow::wrap_in` sizes a document window to the work area of its
  own monitor, `DocumentWindow::cascaded` steps on the monitor of the window it follows, and the recorded placement of a
  window names the monitor that shows most of it. They scaled the window's points without the zoom. On macOS the
  monitors are compared in points, so displays of different scales are told apart. `placement::monitor_of_points` is new
  for that.
- `DocumentWindow::wrap_in` also moves the window the least that puts all of it in the work area. It kept the center, so
  a window near an edge could grow past that edge.
- `WindowFacts::zoom` is new: the interface zoom that the rects are points at. The `scale` that
  `DocumentWindow::cascade_in` takes is now named `pixels_per_point`. An app that calls it at an interface zoom has to
  pass the window's scale times that zoom.

### craft-design-lint: `contract/monitor-zoom` finds a monitor lookup that leaves out the interface zoom

- A function that calls `craft_behavior::placement::monitor_of` or `monitor_of_points` has to name the interface zoom or
  `pixels_per_point`.

### craft-text: signs such as ≥ have a mirror image in right-to-left text

- `bidi::mirror` gives `≤` for `≥`, as it gives `≥` for `≤`. Before, it returned `None` for the second character of
  21 pairs, such as `≥`, `∽` and `⊣`.
- craft-libs' own `clippy.toml` disallows `unicode_bidi_mirroring::get_mirrored`, which does not find these 21
  characters. An app can add the same entry.

### craft-ui: typing stays in the field that opened a list in its own window

- A dropdown list that opens in its own window (a font picker, combo box or select in a floating panel) no longer takes
  the system's focus from the panel. Before, some letters typed in the field ran the main window's shortcuts, closed the
  list and were missing from the text.
- The list keys, type-ahead on a select, and Escape work from the panel while the list is open. After a press in the
  list's window, the panel gets the focus back, unless a text field or another control in that window needs the keys.
- The search field of a searchable list takes the focus as the list opens, in the list's window.
- A letter pressed while a list's window has the focus runs no command.
- Tab on a button whose list is open moves to the panel's next control and closes the list, as in a docked panel.
- One Enter in a `ComboBox` closes the list after the arrow keys put an option in the field. Before, it took two.

### craft-ui: a text field inside a dropdown's list keeps its keys

- Home and End move the caret and Enter commits the text in a field in a row, in the field that renames a row, a tile or
  the title of a group of tiles, in a field in the body below the rows, and in a field of a popover opened from inside
  the dropdown. Before, Home and End moved the list to its first or last row, and Enter in a field that renames nothing
  picked the row that the list led to.
- Up, Down, Page Up and Page Down in a field in a row take the focus out of the field, which commits a typed name, and
  move the list, as in a list outside a dropdown. Before, the list moved and the field stayed open.

### craft-ui: an Enter that a text field takes presses no default button

- In a dialog, Enter on a name that a list or grid refused pressed the dialog's default button too, and so did Shift+Enter
  in a rename. `text::rename_field`, with which lists, tables, grids, the free-form bin and the pages of a canvas rename,
  now takes every Enter.
- The field that renames a card of the free-form bin selects the name when it opens, so typing replaces it.
- Enter held down in a field of several lines, or in one that submits, pressed the default button when a slow frame got
  two repeats of the key. The field now takes both.

### craft-ui: an arrow key after typing in one frame loses no text

- Up, Down, Page Up and Page Down take the focus out of a text field in a row of a list, table, grid or menu. Up and Down
  also take it out of a text field that stands on its own in a menu. When one slow frame got typed text and then such a
  key, the field lost the text. It now takes the text before the focus moves.
- The keys that follow such a key in the same frame go to the list or the menu, and text that an input method composes
  after it stays out of the field. Before, the field got both.

### craft-table: Escape in a sheet closes the dialog around it

- `CellGrid` took each Escape while it had the focus, so Escape did not close a dialog around a sheet. It now takes
  the key only while a cell is edited, an edge or a range is dragged, a copied range is marked or End mode is on.
- `Cx::pass_on_cancel` lets a component with an editor part pass on an Escape that its editor has no use for.

### craft-ui-contract: the rows of a narrow form are as high as what they show

- Rows that share columns (the fields of a form, the cells of a grid) are measured until they agree on the widths of the
  columns, up to four times. Before, they were measured at most twice. In some rooms a number field then got the height
  of a row with its caption beside it and showed the caption above it, and the caption of the next row covered most of
  the field.
- A dialog or form as wide as its content comes to rest when a field in it holds a row of controls, such as two check
  boxes on a line. Before, it ran a second pass in every third frame, also with nothing changed.

### craft-ui: a toolbar docked above or below the canvas is as tall as its buttons

- A tool rail (`DockGrid::rail`) that the host shows alone in a group above or below its neighbor lies flat when its
  tools take more columns than rows: its row is as tall as its buttons, with the grip at the start of the row. Before,
  the row took the height of its split and showed an empty strip over the buttons. A rail with at least as many rows as
  columns keeps its grip on top and its split's height, from one row to the height of its content. A rail that the dock
  shows keeps the layout of a group with tabs. The host's `group_view` is asked for `GroupAt::Measure` at the row's
  width.
- A docked host view, or one in a flyout, is measured in the scope it shows in, also where its panel is the app's own
  egui code (`PanelSpec::host_body`), so state it keeps under its ids counts in the measured height.
- `RailRow`, `PanelSpec::rail_row`, `rail_heights` and `rail_grid`, `FrameRules::rail_heights`, `stacked_leaves`,
  `DockGrid::lies_flat` and `Draw::grip_ticks_along` are new.
- A popup opened in a palette window is measured in the monitor's work area, where it is placed. Before, a
  `PopupRegion` of the main window cut a long submenu to a few rows.

### craft-ui-contract, craft-ui-widgets: a panel scroll no longer changes a number field it brings under the pointer

- In `WheelScope::Free`, and for the controls that `WheelScope::Bar` frees, a value control that a scroll or another
  layout change brings under a still pointer takes the wheel only after the pointer moves or presses. Until then the
  wheel goes on scrolling the panel. Before, the first turn after a pause of 0.3 seconds changed the control's value. A
  focused control takes the wheel as before.
- A wheel gesture that changes a number field without the keyboard focus announces the field's name and final value to
  assistive technology once, when the gesture ends. Before, nothing was announced.
- A wheel turn that starts in the same pass as a binding refuses the turn before it stays an edit of its own. Before, it
  was dropped without a commit or a cancel, and its value stayed even when the binding refused it.

### craft-metafile: a WMF keeps the picture that only its embedded EMF has

- A WMF that carries the EMF it was converted from is drawn from that EMF when the conversion left out a picture with
  alpha. Word processors save such a WMF for a file embedded as an icon. Before, only the caption was drawn. The WMF's
  own drawing stays when the EMF is cut short, reaches a limit or has records or images that cannot be read.
- An EMF drawn in place of a WMF without a placeable header fills the WMF's window. Before, a WMF that draws nothing
  itself gave the size in points where its `UnitFacts` say logical units. An EMF that states no size in points fills a
  placeable WMF in the same way.

### craft-design-lint: `test-lint` checks sockets, PNG palettes, areas of polygons and vendored copies

- New rule `socket/unbounded-connect`: a connection to a Unix socket that waits with no limit while the server's queue is
  full.
- New rule `image/unchecked-palette`: a PNG or ICO file decoded in a function that has not called
  `craft_png::check_palette`. The decoders panic on a palette that ends inside a color.
- New rule `geometry/area-from-origin`: a polygon's area summed from points that are measured from the origin.
- New rule `vendor/unlisted-patch`: a patched file of a copy in `vendor` that its `README.craft.md` does not name.
- The first three rules read code outside tests. A marker such as `// image/unchecked-palette: allow(<reason>)` exempts a
  line.

### craft-unix-connect, craft-ipp, craft-print, craft-wayland: a connection to a Unix socket ends at a time limit

- New crate `craft-unix-connect`: `connect_unix(path, limit)` gives up with a `TimedOut` error when the server's queue of
  connections stays full. On Linux, `UnixStream::connect` waits there with no limit.
- `craft-ipp` waits at most 3 seconds and `craft-print` at most 1 second for the print server, the limits that both have
  for TCP. `compositor_offers_tablet` of `craft-wayland` waits at most 5 seconds and then returns `Some(false)`.
- `craft-ipc` connects with the new crate and keeps its limits. Only its tests need `socket2` directly.

### craft-behavior, craft-pages, craft-ui-contract: a heading without a name is reported

- `role_violations` asks for a name on `Role::Heading`, as it does for a button.
- New `SubNode::read_by_text` is for a node whose words are the text runs below it, such as a heading of a document. That
  node needs no name. The page view uses it.

### craft-behavior, craft-draw, craft-mesh-ops, craft-raster3d, craft-review, craft-trace, craft-ui-contract: small shapes far from the origin keep their winding

- `geometry::quad::outset`, `fill_polygon`, the transform box, the shape presets, focus rings, cloud borders, 3D
  triangles, traced outlines and torus checks measure a polygon's area from one of its corners. Before, rounding could
  give the area of a small shape far from the origin the wrong sign, and `outset` then moved its sides inward.

### craft-platform, craft-ui-contract: the palette of a clipboard picture and of an app icon is checked before it is decoded

- The decoder of clipboard bitmaps and PNG files checks the palette itself, and so does the decoder of a PNG app icon. A
  palette that ends inside a color still gives no picture, now without a panic inside the icon's decoder.

### craft-ui-contract, craft-ui-widgets, craft-automation: narrow forms and list rows keep their columns

- A form in which a label wraps in the shared label column comes to rest. Before, the form measured itself a second time
  in every third frame, also with nothing changed.
- Captioned `LinkedFields` in a `FieldGroup` now line up with the other fields in narrow forms. The shared label column
  leaves room for the link toggle, and in the `Columns` layout it fits one of the two columns of fields. Before, the
  fields started at another place in the widths where the column fit the form and not the cell. In those widths the
  labels of the other fields now wrap in a narrower column. Linked fields whose own cell cannot hold a caption beside its
  number box no longer narrow the column.
- The link of `LinkedFields` keeps its width where a style or a rect makes the fields higher than their content, and it
  stays centered. Before, it grew with the lines, and a form around the fields could measure itself again in every frame.
- New `ColumnLead::cells(count, past)` says that a composite shows its labels in cells narrower than itself.
  `MeasureCx::label_column_with_control_min` takes a `ColumnLead` or a number of points as its lead.
- A `ListRow` with columns measures its wrapped lines and its label field beside the trailing items that fit its label
  column. Before, a row could come out too high where an optional trailing item fit the whole row only.
- New `ListRow::level_indent()` keeps the same indent for rows whose names are cut, as long as the trailing items fit
  beside it. The Actions panel sets it so the name of the action that records starts where the other names do.

### craft-print: a printer driver's options are complete and have readable names

- `parse_ppd` reads the options that a PPD opens with `*JCLOpenUI`, which drivers use for options sent as printer
  commands. Before, such a tray showed as `BypassTray` instead of "Manual Feeder", and a driver that uses both forms
  lost these options.
- `parse_ppd` reads a choice that a tab separates from its keyword. Before, the option was missing or had fewer choices.
- `parse_ppd` and `parse_ppd_media` read the letters that a name has as hexadecimal codes, in the file's
  `*LanguageEncoding` (ISO Latin-1, Windows ANSI or UTF-8). An option shows as "Papierquelle auswählen" instead of
  `Papierquelle ausw<E4>hlen`. In other encodings a coded part is read only when all of its codes are ASCII characters.
- `ppd_text` reads a file that states Windows ANSI and is not valid UTF-8 as Windows ANSI, so curly quotes and dashes
  in its names are kept.

### craft-menu: closing the Keyboard Shortcuts dialog keeps a saved set, and hidden forms no longer take Escape

- `HostedShortcuts` answers `Ok` with the set that the user saved also when Cancel and the closing of the dialog's parent
  come in the same pass. Before, the answer was `Cancel` and the app dropped the saved set.
- Escape on an app tab closes the dialog when New Set, Rename, a chord in the New Shortcut field, or a conflict bar is
  open on the hidden shortcuts page. Before, the first Escape cleared the hidden control and left the dialog open.
- Reset All… on an app tab, and `ShortcutsDialog::review_import` while an app tab is shown, move the dialog to the
  shortcuts page. Before, the question or the review stayed hidden, and the tabs and most buttons were disabled until
  Escape. An import review now also announces its heading to assistive technology when it opens, and Escape closes it
  before a New Set or Rename form under it.
- In the command-list layout, the import review opens in place of the lists.
- A Rename form or Delete question whose set is gone refuses the action even if another set takes the name. A Rename
  form also keeps refusing on a second try or after an import gives another set that name.
- A switch or copy that waits on Save Changes, and New Set with a set picked in Based on, are refused when that set is
  gone, also when a new built-in or an imported set has its name.
- The Import button is disabled in a read-only review.
- The conflict bar stays hidden while a question or import review is open, and Escape closes the question or the review
  before a chord that waits for Accept.
- An import that is refused because there are too many sets reports `Outcome::Changed` when a set had to make way for a new
  built-in one of the same name.

### craft-problem-report: the text of a problem report

- The new crate `craft-problem-report` makes one text of a summary, sections, histories, crash entries and logs, for each
  app's Help menu. `FinishedReport::copy_text` has at most 60,000 characters and `file_text` at most 4 MiB. The text says
  what was left out.
- `Masks` replaces the home folder, folder and file names, the names of the user and the computer, names that the app
  gives, web, e-mail and network addresses, keys, text in quotes and the names of devices. Earlier logs keep source
  locations in backtraces and built-in known words in quotes. `ReportText::masked` tells where a mask was written.
- `Log::read` and `Log::read_earlier` keep up to the first 64 KiB of a long log and the last 1 MiB or 256 KiB, respectively.
  `Log::from_text` takes the whole text.
- `FinishedReport::issue` fills in a new GitHub issue for signed-in and signed-out readers. It puts the description first,
  followed by the kind, answers and up to 900 characters of whole summary fact lines. To fit the address, it drops summary
  lines from the end before cutting the description.
- `write_new` writes the report file and never replaces a file.
- In `craft` the features are `problem-report` and `problem-report-diagnostics`. An app that passes a snapshot to
  `Section::computer` also enables `platform-diagnostics`, which has the snapshot.

### craft-ui-canvas, craft-ui-contract: an option closes the hand while it pans the view

- `NavigationOptions::grabbing_hand` closes the painted hand from the press of the Hand tool, selected or held, to its
  release or cancel, and during a middle-button pan, which shows the system's closed hand otherwise. An app's own
  `HandPointers` apply to both. It is off by default. Set it on the options of the canvas, the Hand tool and the
  momentary tools.
- A middle-button pan that began over the canvas's content keeps the closed hand while the pointer rests. It showed the
  pointer under it in such a pass. `CanvasOutput::auto_scrolling` is now true during such a pan too.
- A window that a menu or another popup is lifted into shows the system's closed hand for `PaintedCursor::Grabbing`
  instead of the arrow.

### craft-pathops: an end that stands nearest a point has no length to go

- `extend_length_to` gives exactly 0 when the end is less than 0.0001 pt away from the place nearest the point. Before, it
  gave a rest of up to a few millionths of a point, so an app that extended a path to the same point again moved the end
  and, in a straight line or along an arc, could add an anchor.
- With `ExtendMode::Arc`, the length is measured on the circle that the end follows. Before, the end stopped a fraction of a
  point beside the nearest place, or well short of it when the point was near the center of the circle.
- `extend_open` cuts a curve more exactly when it shortens a path. Before, a straight line that went on from the cut could
  end up to about 0.1 pt beside the place nearest a point that was 10,000 pt away.

### craft-pathops: dashes divided again by the same lengths stay whole

- `divide_dashes` without `fit` gives a rest shorter than 0.0001 pt at the end of a run to the piece before it. Before, a
  dash cut from a curve could measure a few millionths of a point more than the dash length, and dividing it again cut a
  piece of that length off its end.
- A dash or a gap shorter than 0.0002 pt is still a piece of its own, also at the end of a run: only a rest shorter than
  half a dash and half a gap joins the piece before it.
- `divide_dashes` divides a path when `room` is exactly the number of pieces. Before, it refused a path that ends with a
  dash when `room` was too small for the gap after that dash.
- `divide_dashes` counts a stretch of segments that are not divided toward `room` and returns `None` when there is no room
  for it. Before, it could return more than `room` pieces. Dashes and gaps of a billionth of a point or less, which are
  never cut, do not count.

### craft-pathops: segments that a cut leaves whole keep their points and handles

- `cut_out` and `run_around`, which cut pieces out of paths for a Shape Builder, take every segment that they do not cut
  from the path as it is, and an anchor between two such segments keeps its kind. Before, the handles were calculated
  again and could differ in their last digits, or overflow when they were extremely far away, and a corner anchor whose
  handles are in line became smooth. An end of the result still moves onto the cut point or stop beside it.
- The Pathfinder's Outline, `divide_dashes`, slicing a parametric shape, and the step that cuts the two edges for a
  shared-edge merge all keep the original handles on uncut segments.

### craft-ui, craft-ipc, craft-platform, craft-control: the `ui-snapshot` feature builds alone, and process names on Linux need not be UTF-8

- `ui-snapshot` of `craft`, and `snapshot` of `craft-ui`, compile without `suite` of `craft-ui`. Before, the build failed.
- On Linux, a program whose name has bytes that are not UTF-8 finds its runtime folder in `craft-ipc`, continues its log
  after a restart in `craft-platform`, and has its start time in the token file of `craft-control`. Before, `craft-ipc`
  returned an error, the restarted program began a new log, and a token file whose process number was used again did not
  count as stale.
- `craft-design-lint`: `test-lint` has the new rule `file/process-text`. It reports `read_to_string` on the files `status`,
  `stat`, `comm`, `cmdline` and `environ` of a process in `/proc`. A `// file/process-text: allow(<reason>)` marker exempts
  a call.

### craft-ui-contract: a scroll bar's thumb stays with the pointer past the end of its track

- A thumb, or an end of a zoom bar's thumb, that is dragged past a limit waits there until the pointer is back at the
  place where it held the thumb. Before, it moved back as soon as the pointer turned around. A view that the app moves
  during the drag is kept, and the drag goes on from it.

### craft-image-codecs: JPEG XL export writes readable files for grain beside blank areas

- A picture with film grain, a photo or a hatch beside a large blank area could be exported to a JPEG XL file that did
  not open, and the export reported success. New exports open with the pixels that were exported. A damaged file from an
  earlier version stays damaged: export the picture again.
- The crate pins `zune-jpegxl` 0.5.3, which needs `zune-core` 0.5.4. An app that takes this version updates both in its
  `Cargo.lock`. No public item changes.

### craft-draw, craft-ui-widgets: a number without a unit can be in another unit in the transform fields

- `TransformFields::bare_lengths` sets the unit of a number typed without one into X, Y and a length W or H, for each
  field's own unit. With a rule that returns points for picas, `12` typed into a field in picas is 12 points and
  `12 pica` is 12 picas. Without it a bare number is in the unit the field shows, as before.
- A number field that draws the unit apart from its text and reads a bare number in another unit keeps its value when the
  number it shows is typed again, also as `4.0` for `4`. Before, a space after the number changed the value.

### craft-ui-patterns: the preferences search offers settings found by their keywords

- In the classic `PreferencesWindow`, the suggestion list under the search field and the results panel also list the
  labeled settings that match only in their keywords, key, help line, description or hover text, which the page filter
  already matched. The list said "No results found" for such a search. Matching labels come first, then keywords, then
  the other texts.
- `patterns::preferences::suggestions` and `results` return these settings too.

### craft-automation, craft-ui-widgets: the names in the Actions panel line up at each level

- In the Actions panel, a row without an include or dialog cell now keeps the cell's room, so all sets, all actions of a
  set and all steps of an action start their names at the same place. With `StepCells::IncludeAndGroupDialog`, actions
  without a dialog started further out than the others. With the default cells, the same happened to steps without a
  dialog, steps still being recorded, and actions and sets without steps.
- New `ListRow::keep_column(column)` keeps a toggle column empty in a row that has no toggle in it.
- A row with `in_label_column` and empty toggle columns before its label now measures its wrapped lines at the width they
  paint in. It could be too short for them.

### craft-ui-contract, craft-ui-widgets: a narrow form with a shared label column comes to rest

- A field whose label takes the shared column of its `FieldGroup` reports the least width of its control in every run.
  Before, a field above a wider control that did not fit beside its label reported it only in some runs. The group then
  measured again and again, and the window drew without a pause while the form was open.
- The captions of `LinkedFields` report the least widths of their fields to the group in the measure as in the paint. A
  composite of your own does the same with `MeasureCx::label_column_with_control_min` and
  `ColumnLead::report_control_min`.
- The column of a group whose rows have different gaps (`LabelGap`) is no longer narrowed by the gap of one row and the
  control of another.

### craft-ui-patterns: form dialogs can show a Reset button

- `FormDialog::reset_button`, `ParamDialog::reset_button` and `ResetFooter::reset_button`, off by default, put a Reset
  button in the footer, after the extra buttons of its role (`Other`). It does what holding Alt and pressing Cancel does: it sets the values of
  `reset_to` or `reset_with`, or the values from when the dialog opened, and keeps the dialog open.
- `FormOutput::value` and `ParamDialogOutput::values` report the restored values in the pass that picks Reset, so a
  dialog whose bind does not write through can apply them. They are the values the bind's check accepts; a reset the
  check refuses reports none.
- With `close_unchanged`, the Reset button stays beside Close while nothing changed.

### craft-ui-patterns: automation can run Save PDF's Reset, and the saved summary has its headings

- `HostedPdfExport` has the Reset of its dialog: `DialogHost::reset_by_id` puts the chosen preset's settings back, as
  holding Alt and pressing Cancel does. Before, a hosted Save PDF dialog had none. There is no Reset while the chosen
  preset is not listed. The button then leaves the password check boxes and the bleed link as they are, which it cleared
  before.
- Alt shows Reset enabled when the dialog opened with settings that are not the chosen preset's, and when only a password
  check box, the bleed link or custom flattener options differ.
- In every dialog whose Reset sets values of its own (`FormDialog::reset_with`, `ParamDialog::reset_to`), Alt shows Reset
  enabled while it would change a value. Before, it compared with the values from when the dialog opened: it stayed
  enabled after Reset, and was disabled in a dialog that opened with other values than Reset sets. The form calls the
  closure of `reset_with` for this while Alt is held, so the closure must not change the dialog's memory; `on_reset` does
  that.
- A Reset whose value the bind's check refuses changes nothing: `FormDialog::on_reset` does not run, and Alt shows Reset
  disabled. Before, `on_reset` ran while the value stayed. Save PDF does the same when the check keeps the settings of the
  dialog in place of the preset's.
- Reset, a preset and a flattener preset take the place of custom flattener options, also when it is the one the dialog
  has. An app that turned the options on drops them when `HostedPdfExport::custom_flattener` is `false` again, or when
  `PdfExportOutput::custom_flattener_replaced` is set.
- A preset or a standard that the bind's check refuses leaves the chosen preset, the password check boxes and the bleed
  link of Save PDF as they are. Before, the dialog named the refused preset, and the check boxes were cleared.
- `FormOutput::value` is the value that the bind's check accepts, its `Fix` in place of the edited one, and `None` for an
  edit that the check refuses; `PdfExportOutput::settings` with it. Before, an app that keeps the value itself
  (`Bind::given`) was handed the refused one.
- `HostedPdfExport::summary_text` and the text of Save Summary… have the Summary's headings, Options, Differences from the
  preset and Warnings, with their lines under them and an empty line between two groups. Before, the text listed only the
  differences and the warnings, and was empty without any.
- The Summary lists Write long pages in points and custom flattener options among the differences. While the chosen
  preset is not listed, it compares with the app's default preset, and "Every option matches" names that one.
- The Summary lists the flattener preset under Advanced, in the words of its list. Two names of one built-in flattener
  preset (`""`, `"high"` and `"High Resolution"`) are no difference, there and in the preset list's "(modified)".
- Automation can turn the link between the bleed sides off (`bleedLinked`). A write to `bleed`, a preset and Reset turn it
  on when the sides are equal and off when they differ. New `PdfExportDialog::bleed_linked` binds it.
- The preset and the artboards that automation sets before the dialog is first drawn stay.
- Automation sets `preset` by a name in any letter case, and the app's default preset by `default`. A preset of exactly
  that name comes first, also when the name is given with spaces around it. Before, only the exact name of the list was
  taken.
- New… and Rename… of the Preset row refuse `default` in any letter case, which names the app's default preset, and a
  listed name that differs only in the case of an accented letter. Before, the dialog filed the event and had the name as
  its chosen preset.
- `DialogHost::reset_by_id` answers `true` for every `HostedParamDialog` that has a Reset, also when its values are the
  ones Reset sets; before, it answered `false` there. A read-only dialog, and one with `alt_resets(false)` and no Reset
  button, have no Reset: it answers `false` and keeps their values, which it reset before.
- `HostedPropertiesDialog::reset_tab` answers `true` for every tab whose Reset Panel is enabled, also when the values are
  the tab's defaults; before, it answered `false` there. In a read-only dialog, which has no Reset Panel, `can_reset_tab`
  and `reset_tab` answer `false`, and the values stay.
- **Breaking:** `patterns::form_dialogs::summary_text` has been removed. No app uses it: VectorCraft calls the method
  `HostedPdfExport::summary_text`, which stays. Call that one, or take `PdfExportOutput::save_summary`.

### craft-color-ui, craft-layers: a press in a corner of the color wheel's square, and stacking keys in a filtered list

- `ColorWheel` with `WheelInner::Square`: the square takes a press on its knob in a corner, where the hue ring took it
  before and turned the hue. `ColorWheelOutput::part` names the part that a press, a key or an assistive action edits.
- Layers panel: while a filter lists rows without their groups, a stacking key moves a row past the next listed row of
  its own group. The key did nothing, or moved the row into the next group, when a row of another group came after that
  place. A row that stays in its group goes past listed rows of the groups in between, and Cmd/Ctrl+Shift takes it to
  the top or the bottom of the listed rows of its own group. A row that may lie at the top level still goes into the
  next group from the last listed row of its own group.

### craft-print: a custom paper chosen in a driver's dialog is reported as custom

- `DriverSheet::custom` tells whether the size from `driver_settings_dialog_sheet` is a custom paper's: the settings give
  a side or both under no paper number, the custom number, or a number that the driver lists without a size. An app can
  then keep a custom 210.1 x 297 mm sheet apart from A4, whose sides a driver can round to the same numbers.

### craft-proof: which of two Language packs is read first

- `packs::spelling_order` gives the order in which the spelling of a language reads Language packs, whether or not they
  are installed. `SpellingOrder::reads_before` tells whether one pack is read before another, and
  `SpellingOrder::looks_for` tells a pack that is looked for by name from another region's pack.
- `packs::pack_region` is public. It gives the locale a pack stands for: `es-es` for `es` and `de-de` for `de`.
- With both `es` and `es-es` installed (or `de` and `de-de`), hyphenation uses the patterns of the second when those of
  the first do not load. Before, another region's pack could come first.

### craft-theme, craft-ui-panels: strong field edges in High contrast, and a name for the title bar of a floating window

- In High contrast, `line.control_edge` has a 3:1 minimum on the panel, raised and sunken surfaces, on the chrome and on each bar
  that a theme sets. This strengthens the edges of fields and selects, as well as slider grooves. The new minimum does not apply in
  Standard contrast.
- A user's accent now preserves a theme's pinned `line.border` and `line.divider` when one of its bars uses the accent.
- The title bar of a floating window that paints no title now has the window's name for assistive technology, and its menu
  button starts with that name. `TitleRow::spoken` sets the accessible name of a row that paints no title.

### craft-behavior, craft-ui-contract, craft-ui-panels, craft-ui-patterns: hidden tab strips, and a lock that holds the sizes

- A tab group can hide its tab strip and give the room to the shown panel (`Action::SetTabsHidden`, saved with the
  layout). A mark in the group's corner shows the strip again, by a click or from the keyboard. The new command
  `DockCommands::HideTabs` is a toggle, so a shortcut or the command palette does both.
  `DockConfig::hide_tabs_item` puts Hide Tabs in the panel menu and the tab menu and is off by default. Minimized
  groups show their strips until restored, and headless groups have no Show Tabs mark.
- `DockConfig::lock_holds_sizes`, off by default, makes a locked workspace hold its sizes: the dividers and the edges of
  columns, flyouts and floating windows inside the main window no longer move by the pointer, the keyboard or assistive
  technology. The panels keep working. Locking with this option commits an active resize of a floating window inside
  the main window at the size reached.
  Without it a locked workspace still resizes, as before.
- A floating window of a locked workspace that is resized in an OS window of its own keeps that size when it shows inside
  the main window. Before, it went back to its earlier size there. The size of a maximized or full screen one is no
  longer taken.
- The Size command is disabled in menus and the command palette for a layer without a free resize edge. A layer that
  loses its last free edge during Size mode keeps the size it has, and the mode ends. A drag of a layer's edge also ends
  at the size it has reached when the layer stops resizing by that edge; before, it went on until the release.
- `PlacementChange::resizes` tells a resize of a layer from a move, also for a change by keys.
- For a host that shows the parts of a dock itself: `DockGroup::tabs_hidden`, `Divider::held`, `Flyout::hold_size`, and
  `hold_sizes` of `SplitArea`, `DockColumn`, `IconicColumn` and `StackSections`.

### craft-font-manager: a search field in the Glyphs panel

- `GlyphsPanel::search` takes the text of a search field over the grid. As the text is typed the grid lists the glyphs
  of the shown category that match: a character, its code point (`U+0041` or `0041`), a glyph ID (`36` or `gid 36`) or a
  part of a glyph name. A space alone leaves the grid unfiltered. `U+0020` finds the space. The best match is selected.
  Up, Down, Page Up, Page Down and Enter go from the field to the grid. Enter inserts the selected match, and Escape
  empties the field. Without a search binding the panel has no search field.
- `GlyphSource::names` gives the panel a function that fills a `GlyphNames` with the glyph IDs and names of a face. The
  panel runs it as a host job and keeps the names of the four most recently searched faces. A source without it is
  searched by character and code point, and by the ID of a glyph that no character maps to.

### craft-platform, craft-win32, craft-appkit: more facts about the system for a problem report

- `diagnostics::FactReader::system` reads the macOS build number, whether the build runs translated, the package kind,
  Flatpak permissions, missing printing programs, the computer model, the virtual machine or container, the displays with
  their usable areas, the Linux desktop with its version, and the versions of the desktop portals.
- `diagnostics::FactReader::folder` tells the kind of place that a file is in, its file system and free space, and whether
  it is read-only or not downloaded. The answer holds no path. A link whose target is missing gives no answer.
- Each fact has a time limit of 2 seconds. One without an answer says so, and a question that never ends keeps one thread:
  the next question of its kind is not asked until it does.
- The `diagnostics` feature now also uses `zbus` and `x11rb` on Linux, and AppKit and Core Graphics on macOS.
- New in craft-win32: `display::screens`, `system::is_arm64`, `volume::of_path` and `volume::NoPrompts`. New in
  craft-appkit: `sysctl`.

### craft-guard, craft-model-store: work with a memory limit, and the AI models that a program has installed

- `craft-guard` is a new crate. It works out how much memory a job may use before anything is loaded, and runs work in a
  process of its own, which it ends when the process uses too much memory, gives nothing for too long or takes too much
  time. It runs on Linux, macOS and Windows. `work` reports a success only after the function that writes the input has
  returned, and gives its error.
- `craft-model-store` is a new crate. It keeps a private folder for each AI model of a program, and downloads models in a
  worker process, with the size and SHA-256 of each file checked before the model takes its place. A download that was cut
  off goes on from where it stopped. A new download of a model waits while an install or a removal of it is under way.
- `craft` has them as the features `guard` and `model-store`.
- `craft-memory` gives the installed memory with `installed` and the memory of another process with `held_by`. On Linux it
  also reads the memory of a program whose name is not UTF-8.
- `craft-owner-only` has `create_private_dir_where_kept`, `create_private_dir_all_where_kept` and
  `restrict_to_owner_where_kept` on Linux and other Unix systems too. They only set the mode there, so an NFSv4 entry
  for a named user can stay, as on ZFS on FreeBSD with `aclmode=passthrough`.
- `craft-win32` has `job::MemoryJob`, which limits the memory of a child process, and `disk::free_space`. `craft-appkit` has
  `process::memory_footprint`. `craft-naming` makes `is_device_name` public.

### craft-settings: an empty or cut-off settings file is restored from its backup

- A store that finds `config.toml` blank or not valid TOML takes the values from `config.toml.bak` and writes them back.
  Before, it used the defaults, and later saves replaced the good backup.
- `LoadReport::restored_from` names the backup that was used, and `has_problems()` is then true, so an app can show it.
  Code that builds a `LoadReport` by hand has to set the new field.
- When the backup cannot be read, is from a newer build or cannot be migrated, the store is read-only and leaves both
  files as they are. `LoadReport::read_only` also gives the reason when another program puts a file in place during the
  restore that this build must not overwrite.
- A `config.toml` that is not UTF-8, as one cut off inside a character, is handled as a damaged file. Before, the store
  was read-only.
- A store does not move aside a good file that another process has just written in place of a damaged one.
- `SettingsFiles::replace_damaged` keeps the damaged file in place until the new one is written, so a save that fails or is
  interrupted leaves a file that the next start restores. The default moves the file aside and then writes, as before.
- craft-theme-editor keeps the theme drafts of a window when the settings file is found blank while the app runs. The last
  draft that is discarded then does not come back from the backup at the next start.
- craft-font-marks reads the backup of a font library file that is blank or damaged.

### craft-font-manager: glyphs with their own colors in the Glyphs panel

- `GlyphSource::own_colors` says that the picture of a cell has its own colors, as a color emoji or a glyph of color
  layers has. The Glyphs panel and `glyph_painter` then paint the picture as it is. The default is `false`: the picture
  takes the text color, as before.

### craft-model-list: a new crate with the list of models that a runner can offer, and checks of every entry

- Each entry names one exact revision, and the address, size, SHA-256 and format of every file. It also has the license
  with the SHA-256 of the text that was read. `ModelList::read` leaves out an entry that breaks a rule, with the reason.
- `model-list-check` (feature `check`) asks the hosts about each address, size, SHA-256 and license text, and can
  download every file to its end without storing it. A workflow runs it every day.
- The list has two entries. Both are candidates, so `Entry::is_offered` is `false` for them.
- The crate does not turn on `serde_json`'s feature `raw_value`, with which other crates of the same build read some
  objects of a file as another value.

### craft-geom, craft-pathops: large, thin and finely cut paths keep their shape

- `signed_area`, `polygon_area`, `SubPath::signed_area` and `SubPath::area` add up exactly and round once, so the area of
  a path is the nearest number to the true one, also for a curve with a point far away, a shape as thin as the least
  number and a very large curve. `SubPath::area` still takes a segment for a line when both of its handles lie on their
  anchors but for a tiny distance.
- A union with a path that fills nothing keeps the points of the others.
- A union with a finer precision than the default keeps a curve apart from a line close beside it.
- A piece that a cut takes from a path keeps the exact points of the path's anchors.
- Shape Builder no longer cuts a subpath that strays from the piece at an anchor.

### craft-ui-contract, craft-ui-widgets: focus, text fields and accessibility in passes that are discarded

- An accessibility tree with a fault is reported only when its pass is shown. A pass that is discarded, also by an output
  hook of a later plugin, reports nothing.
- A text field that leaves in a discarded pass of a frame keeps its caret when it returns in the next pass. The fields of
  a window that was closed and opened again do not join those of the window before, and a copied place takes no field that
  leaves in the copy.
- The window cycle announces a pane that it goes on to only when the pane keeps the focus.
- A list row with a document label keeps its whole label before its further shortcuts, by the size of the text that it
  paints.

### craft-agent, craft-runner, craft-pages, craft-font-manager: smaller corrections

- `craft-agent` keeps a conversation that is saved while an older one gets its name back.
- `craft-runner` tells the runner of an installation that the app canceled while the connection was lost, once the same
  runner answers again, also when the app has dropped its `Runner` by then. Before, the installation went on. A job that
  is canceled no longer ends with the error of its worker.
- Renaming several pages in `craft-pages` leaves out a picked row that the app has removed.
- The font preview of `craft-font-manager` downloads the rules for a text with the Mongolian vowel separator (U+180E),
  which picks the form of the letters beside it. Before, it drew the text with the glyphs of the sample alone.

### craft-svg, usvg: a fallback font gives the mark that a font lacks after an accented letter

- When two fonts draw a letter and its first accent as one glyph and each lacks another mark after it, the fallback font
  gives the mark that it has. Before, that mark stayed an empty box.

### craft-design-lint: `test-lint` finds tests that end early and print nothing, and reads the tests in `proptest!`

- `test/silent-skip` reports a test that returns for what the computer has or lacks, such as a program, a file, a variable
  or the rights of root, and prints no line about it. The run then says only that the test passed. Print a line with the
  word "skipped" first, as `craft_testkit::skip::skip(..)` does. A repository that moves to this version gets these
  findings for its own tests: add the line to each, or count them with
  `craft-design-lint test-lint --write-baseline design/test-lint.toml`.
- `test/lost-error` and `test/either-outcome` also read the functions and the closures in `proptest!`.
- A marker above a function in `proptest!` covers that function for every rule for tests. Before, it did so only in a file
  that draws random values.

### craft-testkit, craft-media-testkit: `hostile::full_run` names a test that waits for the nightly run

- `hostile::full_run("a table of 1,000,000 cells")` is true when `CRAFT_HOSTILE_DIVISOR` is 1 or not set. Otherwise it
  prints a `SKIPPED:` line with that text and returns `false`. It is for a test, or a part of one, whose input cannot be
  smaller.

### craft-design-lint: `test-lint` finds paths of the build computer, and assertions that hide an error or accept every outcome

- `test/lost-error` reports `assert!(result.is_ok())` when the message does not print the result, so a failure on CI does
  not say what the error was. `design/test-lint.toml` lists the files that had such assertions, with a count for each.
- `test/either-outcome` reports an assertion that holds for any success and also for an error, such as
  `matches!(result, Ok(_) | Err(Error::Limit))` or `result.is_ok() || result.is_err()`.
- `test/built-path` reports `env!("CARGO_BIN_EXE_name")` and `option_env!` of it in test code. The path is that of the
  computer that built the test, and CI runs the tests from an archive on other computers. Use
  `craft_testkit::bin_path!("name")`. The built path is accepted as an argument of `resolve_binary` and next to a lookup of
  the variable at run time.

### craft-design-lint: fewer wrong findings and fewer missed ones

- `contract/dialog-id` follows a `Ui` that a branch gives to a local, a comparison of a constant with a value from
  runtime, and loops with a struct pattern or quoted tokens in a macro.
- `test/short-limit` and `test/replay-count` take `mem::drop` for that of the standard library only with its import,
  which can be `use std::*`.
  `test/short-limit` keeps the limit of one branch when the other has an error, and `test/replay-count` keeps a count
  that a pattern hides for one branch.
- `test/socket-wait` follows a copy of the reference to a scope. `test/committed-text` tells a module in braces from one
  in another file.
- `ci/freebsd-lint` reads quotes in commands and in path lists.
- `file/private-mode` takes `::std` for the standard library in imports, and checks a `>` or `<=` comparison of a mode
  that the bits of others decide.

### craft-color-ui: a color wheel can follow the height of its panel

- `ColorWheel::room_height` takes the height that the app's layout leaves for the wheel. The wheel is then as large as
  both its width and that height allow, without the usual largest size. A height below the wheel's least size counts as
  that size. A wheel that is given no height keeps its size: it follows its width up to the largest size.

### craft-ui-contract, craft-behavior: a trackpad scroll keeps the modifiers it began with through its momentum

- Pressing Cmd, Ctrl or Alt while a trackpad or Magic Mouse scroll still coasts no longer turns the rest of it into a
  zoom, and Shift no longer turns it sideways. A finger scroll and its momentum count with the modifiers held as the
  fingers began to move, or moved on after a rest; a zoom that began with the key coasts on as one. A mouse wheel's
  notch counts with the keys held at it, as before.
- `craft_behavior::WheelMods` holds the rule. The runtime applies it to the raw wheel events before egui reads them, so
  `zoom_delta()` and the events' own modifiers follow it. App code that reads egui's scroll delta beside the live
  modifier keys still zooms when a key goes down during the coast: read the wheel events' modifiers there instead.

### craft-ipc, craft-win32: a closed connection is noticed on Windows

- On Windows, a server did not notice that a client had closed its connection. It kept the client's connection place,
  pictures and frame tickets until the connection had been idle for an hour, and for a client with an event subscription
  until an event was sent. The server now ends such a connection at its next read. A client reads through the same code,
  so it no longer waits for its time limit when the server has closed the connection.
- `craft_win32::pipe::is_open` tells an empty pipe from one whose other end has closed.

### craft-color-ui: a swatch pair can have a second small button

- `SwatchPair::preset_button(label, colors)` adds a button after the Default one, for a fixed pair of colors beside the
  document's own defaults, such as a white fill and a black stroke. Its glyph shows the colors, and
  `SwatchPairOutput::preset` reports a press. A pair has no such button by default. In a pair with a Default or Swap
  button the wells keep their place when it is added.
- `ColorPanel::preset_button` shows the same button in the `FillStroke` layout.
- Where the row over the wells is too narrow for its buttons, they share its width. Before, a Default and a Swap button
  that an app had enlarged past half the pair's width overlapped.

### craft-menu: Rename keeps to the shortcut set its form was opened for

- In the Keyboard Shortcuts dialog, Rename renamed the set that was active when the user pressed the button. When the app
  made another set active while the form was open, that set got the new name. The form now renames the set it was opened
  for, and says "The set was not found" when that set is gone. Delete also refuses a set that is gone.
- Rename with the name left as it was reports `Outcome::Changed` only when another set had to make way for a new built-in
  set of the same name. A refused rename also reports `Outcome::Changed` when any set, including the one the form was
  opened for, had to make way for a new built-in of the same name. A refused delete reports that change too.
- The New Set and Rename forms close when the app takes the sets away, switches to command lists, or makes the dialog
  read-only, and then no longer take Escape.

### craft-ui-contract, craft-ui-patterns: inert controls, dialog heights, canceled drags and tool rails

- An inert control that a side label names (`BodyCx::labelled`, `BodyCx::labelled_with`, `PaintUi::labelled` and its
  variants) shows no label and takes no room. Before, its label stayed.
- A dialog, or another layer in the same window, that turns inert while it is open closes the popups that were opened from
  inside it. Before, they were open again when the layer came back.
- A resizable dialog never opens taller in a shorter window. Before, it grew by about 40 points where the window became
  too short for a gap above and below it.
- A drag of a control that turns read-only while it runs puts the value back that the control had before the drag.
  Before, the binding kept the preview, for example when `PaintChip` changed to `display_only`.
- A floating tool rail keeps its measured height while other dock columns run. Before, the dock measured every rail again
  after a run of any column.

### craft-raster3d: a fit that shows the points from their edge is an error

- `Camera::fit` and the fit of a scene return `BadCamera` where rounding turns the view edge-on to points far from the
  origin. Before, an orthographic fit returned a camera that shows them as a line.

### craft-mesh-ops: tiles, preview tangents and memory errors

- The UV tile of a triangle is the same for every order of its corners, also where large UVs cancel.
- The tangents of `preview_orb` at its poles and at the centers of its base follow U, as those of the vertices beside
  them do.
- The UV G-buffer reports memory that it cannot reserve as `GeomError::OutOfMemory`. Before, it was `Invalid`.

### craft-media: an empty picture beyond the duration of an MXF track takes no frame

- When a file with a damaged package link holds one picture with data for each frame of the track, extra elements
  without data are skipped. Before, each one moved the later pictures by a frame.

### craft-platform: crash and log files are bounded and hold no paths from panics

- The crash log of a day is at most two files of 512 KiB, `crash-<day>.log` and `crash-<day>.1.log` with the entries
  before it. Cleanup runs in `logs::crash::install` and with the first entry in a day's file. It removes files more
  than a week away and cuts longer files down to their latest entries. The files of the nearest other day with an
  entry stay at any age. An entry that another process writes to a file while it is cut down stays too.
- `logs::AppLogger::hand_over` keeps `<app>.log` when the lock that marks it as still written cannot be taken, and the new
  instance then writes a log of its own. A start that cannot move that lock with the log leaves the log in place and
  gives an error. Before, `log_paths` could list the log of a run that went on as an earlier one.
- Panics that take turns are reported once a minute each, for up to 32 different panics. A panic is reported again on a
  new day.
- The paths in a panic's message are replaced by `<path>` in the crash log, the log, `take_last` and `Panicked::message`.
  `logs::crash::record` replaces them too. Relative paths stay.
- `logs::format_line` writes line breaks and other control characters as escapes (`\n`, `\u{1b}`), so each record is one
  line. A test that expects a line break in a record has to change. A crash log entry has its head and message on one
  line each.
- On native targets, `logs::AppLogger::log_paths` and `logs::crash::log_paths` give the log files of this run and of
  earlier ones. A handed-over `<app>.log` is in neither list while its run goes on.
- `logs::AppLogger::take_back` returns `false` also when the instance that took the lock has ended, since `<app>.log` is
  then its log. Before, it returned `true` while the records went to `<app>.1.log`. It and `hand_over` wait while another
  instance starts or lists the logs.

### craft-platform: long file lists, x32 libraries and opened files

- On Linux and the BSDs, a clipboard file limit above the default also reads a list that long, and a list may name
  `localhost` in each of its URIs. Before, such a list could be refused as too large.
- The library search of an x86-64 build with 32-bit pointers looks in the x32 folders. Before, it looked in those of
  64-bit libraries.
- `open_file` waits for the opener on its own thread outside Windows, so no ended process stays until the app exits.

### craft-design-lint: `time-bound` reads typed clock locals and patterns with fields

- `let start: Instant = helper();` is read as a parameter of that type is, so `start.elapsed()` under a limit is found.
- A `let` pattern with fields, such as `let Report { took, .. } = report();`, hides an earlier clock reading of the same
  name. Before, a comparison of the new local was reported.

### craft-font-store: fonts stay while a removal or an install can still be undone

- A removal deletes its files only once the manifest that no longer lists them is flushed to the disk. When that fails,
  they stay in `.removing/`, and the next call that locks the store tries again. Before, a power loss could bring back a
  manifest that lists fonts which were deleted.
- An install that fails takes its new fonts out again. When another program had just replaced one of them and the process
  ended at that moment, the other program's file was deleted an hour later. Now the next call puts it back, or keeps it
  in the temporary folder when something else has its place.
- The files that a failed removal kept for the user stay, also when the removal's record can be neither deleted nor
  emptied. Before, the next call finished the removal and deleted them.

### craft-flow: the header of a new sublist is in it after an item further out

- A paragraph without a number that is the header of a deeper list stays in that list when an item further out ended an
  earlier list of the same level. Before, it was compared with the earlier list and could become body text, also in the
  HTML, Markdown and OpenDocument files that are written.

### craft-aaf: a later channel that is the only one used of a file comes back

- `aaf::read` and `omf::read` give a source one channel when it is the only sound slot of its file mob and the slot's
  physical track is the second channel of the file or a later one. Before, the source had all channels, so an edit that
  used only channel 2 of a file, or any OMF file with separate channels that `omf::write` made, came back with the whole
  file. The first channel alone still reads as the whole file, since other programs number the whole file 1 too.

### craft-geom, craft-pathops: small shapes on paths that go far away keep their area

- New `polygon_area` in `craft-geom` gives the signed area of a polygon. It, `signed_area`, `SubPath::signed_area` and
  `SubPath::area` keep a small area on a path that also goes far away, where rounding could lose it before. The stencil
  functions of `craft-pathops` use it.
- `thinner_than` measures an open path that has a handle without a finite place past one of its ends. The fill does not
  draw that handle, but the result was `None`.
- Shape Builder cuts a piece from the subpath that it lies on when another subpath passes close to it.
- Cutting a path at its crossings compares each visit of a point only with those of a similar direction, so a path that
  passes many times through one point no longer takes time that grows with the square of the passes. A path that starts
  again at a shallow crossing starts on its first pass there.

### craft-mesh-ops: vertices that no triangle uses do not change the tangents

- `compute_tangents` and `compute_tangents_split` use MikkTSpace when only vertices that no triangle uses have a position
  or UV that it cannot take. Before, the whole mesh got the simpler tangents.

### craft-svg, usvg: references that are not read do not count as a loop, and written lights keep their input

- A reference is no longer removed as part of a loop when the drawing never follows it: through a mask, pattern, filter
  or marker whose size is zero or negative, from a shape without a size or a line, or from a part of a text that has no
  characters of its own or is not displayed.
- `usvg` writes the input of `feDiffuseLighting` and `feSpecularLighting`.
- The memory check before drawing counts a mask with a filter at each place that it is drawn at. Before, it used the
  result of the first place for all of them.

### craft-pdf, craft-prepress: the `None` colorant and glyphs with text overprint as they should

- A paint in the `None` colorant has no shape, so it leaves what is below it in a knockout group also when a tiling
  pattern has it in its cell.
- Text in the cell of an uncolored tiling pattern is drawn in the color that the pattern is used with. Before, it was
  black.
- After a damaged file is repaired, the members of an object stream come from the copy that the repair found. Before,
  they could come from an older copy that was read first.
- When a page is flattened, a stroke in a pattern whose cell shows a Type 3 glyph overprints its fill as one whose cell
  has the same outline does.

### craft-platform: the clipboard and recovery copies skip what cannot be read

- `RecoveryStore::leftovers` leaves out folders, FIFOs and other things with the name of a recovery copy that are no
  files. A copy in an older recovery folder no longer waits for one with another extension.
- On X11, text and HTML that are read after the end of a read of the clipboard come from the usual reader. The types of
  an app are looked up in the list that the read began with.

### craft-image-codecs, craft-affinity, craft-metafile: checks of damaged and unusual files

- `PngSeekRows` reports PNG data whose compressed stream has no end, also when all rows are there. It does not look for
  the end of data that goes on for more than 32 KiB after the rows. The places that it keeps to continue from are at
  least 2 MiB of decompressed data apart, and fewer when they would take more than the memory that the caller allows.
- `craft-affinity` asks its source for the memory of the table offsets and of the copy that orders a 16-bit tile.
- A skewed bitmap in a metafile whose corners round to a line is no longer drawn outside of its clip.

### craft-font-catalog, craft-font-store, craft-draw: smaller corrections

- `craft-font-catalog` reorders the marks around a meteg only after a Hebrew letter, as the shaper does. On other letters
  they keep their order.
- `craft-font-store` treats two spellings of one IPv6 address as the same source.
- The offset tool drops a request to set the value of a handle that has no outline any more.

### craft-menu: Cancel keeps a shortcut set that the user saved

- In the Keyboard Shortcuts dialog, Cancel, Escape and the window's close button undid Save too: the shortcut stopped
  working and was gone from the set. They now go back to the last Save. Edits made after it are undone as before, and
  without a Save everything goes back to how it was when the dialog opened.
- The dialog reports `Outcome::Ok` when it closes this way, also from `HostedShortcuts`, so an app that writes its sets
  on `Ok` writes the saved set. When edits were undone, `Changed` follows, as after `Cancel`. The hold setting still goes
  back to how it was when the dialog opened.
- When the app makes another set active while the dialog asks "Save changes to …?", Save no longer writes the edits into
  that other set, and Don't Save no longer switches back: the dialog asks about the active set, if that
  one has unsaved edits.
- `StackDialog::answer_on_cancel` (craft-ui-panels) is the answer a dialog gives when the host closes it from outside.
  By default there is none and the result is `Cancel`, as before. `HostedShortcuts` answers with the saved set.

### craft-pathops: a cut along a straight edge stays exactly on that edge

- Where a straight edge cuts a path, the new anchors lie exactly on that edge. Before, they could be up to 0.0003 pt
  beside it, so the cut leaned a little, and shapes placed edge to edge along such cuts did not unite. This applies to
  the Pathfinder operations, booleans, outlined strokes, offsets, and the regions of Divide, Live Paint and Shape
  Builder. Upright and level edges keep their x or y to the bit.
- `SubPath::segment_point` (new in craft-geom) gives the point at a parameter of a segment, exactly on an upright or
  level line. `SubPath::insert_anchor`, Add Anchor Points, Simplify's start point, and `insert_at`, `slice` and
  `extend_open` of `pathtools` place their anchors on lines with it.
- `unite_all` and `unite_all_with` leave the anchors of an input that they skip out of the result's refit.

### craft-theme: a theme can colour each bar of a window

- New colour roles `surface.menu_bar`, `surface.options_bar`, `surface.tool_bar` and `surface.status_bar`
  (`ColorToken::SurfaceMenuBar` and so on, and the fields of `SurfaceColors`). Each follows `surface.chrome` until a theme
  sets it, so existing themes look the same. An app shows them once it paints its bars with them.
- `schema_version` stays 1. A build without these names refuses a theme file that sets one, so apps take this version
  before a theme editor writes them.

### The focus of closed documents and windows leaves memory

- Repinned egui at `1934b1694837761c72bc078cf4ea737ff24d76aa`, matching `craft::egui_fork::REV`. The winit pin does not
  change. The new pin brings these changes:
  - storytold/egui#160: egui drops the focusable widgets that are no longer shown, so an app that shows widgets under
    new ids for each document does not grow with every document. A closed viewport drops its focus state, so a viewport
    that opens again under the same id starts without focus. Replayed parts keep taking arrow keys and accessibility
    focus requests.
  - storytold/egui#161: zbus 5.19.2 and zvariant 5.15.2 in egui's own lock file.

### craft-ui-contract: a fault in the accessibility tree no longer ends the app

- While a program reads the controls of an app, a pass that hands over a node no other node lists, a child without a
  node, or a child listed twice makes the platform adapter panic, and on Windows that ends the process. The runtime now
  repairs such an update before the adapter gets it: a node that nothing lists goes under the window, and the extra
  children are taken out. A release build logs one report for the first faulty pass that egui keeps. The report
  describes up to five faults and counts the rest.
- Debug builds and builds with the `testing` feature panic on such an update, unless egui discards its
  pass, and describe its first faults, so an app's interface tests can fail after this update where a component makes
  one. `craft_ui::testing::access::join_tree` runs the same check on an update a test holds.

### craft-ui-contract, craft-window: no black corners around dialogs and menus above the palettes on Windows

- On Windows, a dialog, menu or tooltip that shows in a window of its own had black corners outside its rounded frame.
  An opaque fill of the frame now reaches the window's corners, and Windows 11 is asked to round the window. Where the
  system does not take that request, as on Windows 10, the window and its outline are square, and a rounded bevel stays
  rounded. Apps change nothing.
- The corners stay black for a frame that is translucent or whose bevel is wider than its corner radius.
- New `craft_window::native::NativeWindow::round_corners` and `Corners`: `round_corners` asks Windows 11 to cut the
  corners. Other systems do nothing. New `NativeWindow::untitled_at` finds a window without a title by its place on Windows.

### craft-layers: an app changes the rows of the Layers panel itself

- `LayersPanel::row` hands the app each row as the panel built it, a plain `ListRow`, with the layer it stands for
  (`ui::experimental::LayerRowAt`), and shows the row the app returns. It is experimental: it may change in any release.
- `ListRow::change_toggle` changes the toggle cell a row already has. With `LayerColumn::key` an app gives the
  eye or the lock of a layer another look or tooltip in its `row`.
- `ListRow::no_icon` takes the icon off a row, such as the glyph of the layer's kind.

### craft-layers: more of the Layers panel is the app's choice

Each is off, or as before, unless the app sets it.

- `drag_scope`: a drag carries the selection, the grabbed row, or with the new `DragScope::Siblings` the selected rows of
  the grabbed row's group, which the stacking keys then move too. `List::drag_scope` takes the value as well; a list that
  shows rows without their groups says which rows share one with `List::siblings`.
- `drag_copies(false)`: Alt copies nothing, neither rows nor a mask by its thumbnail nor the effects by the `fx` badge.
- `RenameOn::SlowClick`: a slow second click on the selected layer's name, or the free space after it, renames it, and a
  double click activates it.
- `LayerInfo::rename_draft` is what the rename field opens with where that is not the shown name, and
  `LayerInfo::name_optional` lets an emptied field take the name off. A typed name is reported as it is, outer spaces included.
- `primary_picks(true)`: a right-click opens the menu for its row and leaves the selection as it is, also for the keys
  pressed afterwards. `List::menu_moves_lead(false)` does the latter for any list.
- `cell_menu(CellMenu::Row)`: a right-click on an eye or a lock opens the row's menu.
- `type_ahead(true)` and `select_all(true)`: with the rows focused, typed letters move to a layer and Cmd/Ctrl+A selects
  every shown one.
- `LayersOutput::list` and `list_rect`: the rows' list, for a focus request, and where it shows.
- `thumbnail_size`: the size of the rows' thumbnails, or none, for an app without Panel Options.
- `tree_leaves(TreeLeaves::Aligned)`: an empty top-level layer's name lines up with the others', as `LayerRowLook::ColorBar` has it
  without the option.
- `LayerTree::top_level_only`: layers that never nest drop into the nearest gap between two top-level layers wherever they
  are held, and a stacking key takes them past whole layers. `List::top_level_only` asks the same of any tree.
- `LayerTree::drags_with`: which of the selected layers move along with the grabbed one, by a drag or a stacking key. An
  app that highlights a closed group for something selected inside it leaves the group where it is. `List::drags_with` asks
  the same of any list.

### craft-ui-contract: a slow click renames nothing once the user went on elsewhere

- In every list and grid that renames on a slow second click, `TileGrid` included, a press or key focus that goes
  elsewhere in the same window in the double-click interval ends the wait, and so does hiding the list. The rename used to
  open and take the focus back, or to open when the list was shown again.

### craft-layers, craft-ui-contract: four fixes for apps with rules of their own in the Layers panel

- The stacking keys (Cmd/Ctrl+[ and ], with Shift all the way) keep a row that may not lie at the top level
  (`LayerTree::top_level_takes`) in the layer or group that holds it. One place is past the next row there, all the way is
  the top or bottom of that layer or group, and at its edge the key does nothing. The keys used to take an object into the
  layer above or below. This changes VectorCraft's list, the one app with such rows so far; in its isolation
  mode the rule covers sublayers too. Rows selected in several layers or groups do not move, and with a filter that hides
  the layers a row moves only where it stays in its own. Illustrator's Arrange
  commands work within an object's group or layer too, and InDesign's within its layer. A drag still moves a row to another
  layer, and an app whose rows may all lie at the top level sees no change. `runtime::drag::judges_key` tells a
  collection's `accepts_move` that a key, not a drop, asks.
- A stacking key (Cmd/Ctrl+[ or ]) pressed while a drop is delivered is judged with the key's own modifiers.
  `runtime::drag::drop_modifiers` used to give the drop's, so `LayerTree::accepts_drop` could refuse or take the move by
  the wrong ones. `reorder::ItemMove::mods` has the key's.
- A Shift range keeps its start when the app answers a pick at once with only part of it, such as its top-level
  layers. The next Shift click used to start from the active layer, and still does once the app selects something itself
  or the layer the range started at is hidden.
- The description of an active layer no longer says "pixels targeted" where its row marks no picture and the layer has no
  mask and no Smart Filters: a row without a thumbnail, and every row with `LayerRowLook::ColorBar`. A frame still does,
  for its shape and its content.

### craft-runner: an app can give jobs to an optional runner program

- New crate, in `craft` as `craft::runner` with the feature `runner`. A runner is a program on the same computer.
  `Runner` finds a running one or starts the installed one, sends it a picture, and returns a `Job` that the app looks at
  when it draws. A computer without a runner is the ordinary state `Availability::NotInstalled`.
- The first job type is `segment`: clicks or a short description select an object, and the result is an 8-bit mask with
  the size of the picture. The result says which model or service did the work and whether anything left the computer.
- `craft_runner::protocol` has the message types and builds for `wasm32`. `crates/runner/PROTOCOL.md` describes them.
- The feature `runner-testing` adds `craft::runner::testing::StandInRunner`, a runner inside the test process.

### craft-ipc: a client can send a picture to a server

- `Client::picture_open` and `PictureClient` send a picture over a second connection and read the pictures that the
  server made from it. A server takes pictures when it is started with `Server::start_with_pictures`, and it then lists
  `pictures` in `caps`. Other servers and the frame transfer work as before.
- `Client::call_reply` returns an error that the server sent as an `ErrorObject` with its code and data.
- `Client::connect_within` sets how long the client waits for the connection, authentication and replies from methods such
  as `Client::call` and `Client::hello`. On Linux a connection to a server whose queue is full now ends with
  `LinkError::Timeout`. Before, it waited with no limit.
- On Windows `launch::resolve` finds `<app>.exe` in a folder of `PATH`. Before, it looked only for `<app>`, and only when
  the variable was spelled `PATH`.
- `launch::resolve` no longer panics when an environment variable is not Unicode. `cache::private_cache_dir` no longer
  panics either: it reads `CRAFT_LINK_CACHE_DIR`, `XDG_CACHE_HOME` and `HOME` in this order until one gives the folder,
  and returns an error when one that it reads is not Unicode.
- `launch::launch_at_within` is `launch_at` with a time limit for the answers of the started program.
- `Client::reconnect` waits as long as `Client::connect_within` allows. `BulkClient::request_reply` returns
  `LinkError::Invalid` for an error reply whose `error` is not a string. Before, it returned the text `frame error`.

### craft-design-lint: `test/short-limit` finds a short time limit that a test has to finish within

- `test-lint` reports a test over a socket, a thread or a program that gives the code under test a real time limit under
  5 seconds and then expects success. Such a test fails on a busy runner although it compares no time itself. Give it a
  clock that the test controls, or a limit that no runner reaches.

### craft-design-lint: `test-lint` finds more tests that pass on one system or never run

- `test/system-helper` reports a helper that only the tests of some systems use, which is dead code in the test build of
  the others.
- `test/feature-off` reports a test that needs a feature off when the crate's dev-dependency on itself always turns it on.
- `test/replay-count` reports a test that expects no more runs of a memoized view and so fails with
  `CRAFT_UI_AUDIT_REPLAY=1`.
- `test/socket-wait` reports a test that ends the read of a socket on another thread with `shutdown` alone, which Windows
  does not do, or that accepts one of the two endings of a canceled read there.
- `test/committed-text` also reports a fixture, or a script or package file for Linux, that a program or a test includes
  while `.gitattributes` does not fix its line endings.

### craft-ui-canvas: `RotateViewTool` and `Momentary` can draw an angle guide while rotating

- New `RotateViewOverlay` enum (`Compass` default, `AngleGuide`) configures what `RotateViewTool` paints during a
  Rotate View drag. `AngleGuide` paints a straight-up reference line, rotated-up line, swept arc, pivot dot, and a
  themed degree label (gated by `ShowReadouts`) instead of the compass rose and pointer-tracking readout.
- Added `RotateViewTool::overlay`, `RotateViewTool::set_overlay`, `Momentary::rotate_overlay`, and
  `Momentary::set_rotate_overlay`. The overlay latches at press so changing it mid-drag takes effect on the next drag.

### craft-ui, craft-keymap: a tooltip lists every shortcut of its command

- The tooltip of a control bound to a command, of a bar item and of a tool button names all shortcuts of the command,
  as in `Search commands (Ctrl+Shift+/, F1)`. Before, it named the first one. Menu rows, buttons and the command search
  field still show the first one.
- `CommandPalette` results and `ToolbarDrawer` rows show all shortcuts too. The first always shows, and the others drop
  out before the command's name is cut. `ListRow::trailing_chords` and `ListRow::trailing_keycaps` add shortcuts to a
  row this way, and a screen reader hears them.
- New: `Keymap::shown_chords`, `Chord::display_list`, `Chord::list_shown`, `commands::chords`,
  `ResolvedCommand::chords` and `tooltip::with_chords`. `Keymap::shown_chord` and `commands::chord` still give the first
  shortcut.

### craft-ui-contract: each paragraph of a right-to-left interface's text has its own reading order

- In a right-to-left interface, a text with an untranslated English paragraph and a Hebrew, Arabic or neutral one laid
  out both from right to left, so `Show:` appeared as `:Show`. Each paragraph that a line break separates now has its own
  direction, and its lines still start at the right edge. Apps change nothing.
- `Wrap::ElideStart` shows the last paragraph of a text with several paragraphs, and `Wrap::ElideMiddle` the first and
  the last, with the ellipsis between them. Before, they showed one earlier paragraph with an ellipsis at its end.

### craft-color-ui, craft-draw: a midpoint diamond stays where the gradient mixes half and half

- In `GradientEditor` and `GradientOverlay`, a stop whose stored midpoint is below 0.01 or above 0.99 shows its diamond
  at 1% or 99% of the way to the next stop, where `sample` mixes the two colors evenly. Before, the diamond was drawn at
  the stored value, which could be on a stop or outside the bar. The stored midpoint does not change.
- New `stops::half_mix` gives that share of the way for a stored midpoint. `gradient_line::midpoint_location` uses it.
- `GradientRamp::colors` also samples that place, so the bar draws the turn in the ramp.
- `sample` centers a midpoint that is not a number. Before, it gave a color that was not a number.

### craft-image-codecs: the resolution of a TIFF with only an XResolution, and of the page that opens

- `decode`, `decode_tiff_page` and `tiff_directory_resolution` use a TIFF directory's XResolution for both axes when its
  YResolution is absent or cannot be read. They gave no resolution.
- `file_resolution` reads the TIFF page that `decode` opens, so a thumbnail stored before it no longer gives its own
  resolution. It reads BigTIFF files too. Like `decode`, it assumes inches when the page's ResolutionUnit cannot be
  read. Previously, `file_resolution` gave no resolution in that case.
- `file_resolution` swaps the horizontal and vertical values of a JPEG, PNG, WebP or TIFF whose orientation turns it a
  quarter, as `decode` and `probe_size` do. It gave them as stored.
- New `file_resolution_with(bytes, limits)` for an app that decodes with its own `Limits`. The WebP decoder leaves out
  an `EXIF` chunk larger than `max_alloc` and does not turn the image, so the values then stay as stored.
- `probe_size` turns a PNG whose orientation is in an `eXIf` chunk after the image data, as `decode` does. It gave the
  stored size.

### craft-host, craft-ui-contract: an app can remove the thumbnails of a closed document

- New `Thumbnails::remove(ctx, salt)`, called as `Thumbnails::<Key>::remove(ctx, salt)`. It frees everything that
  `Thumbnails::in_context` stored under `salt`: the pictures, the jobs, the options and the record itself. Before,
  `Thumbnails::retain` could drop the pictures and the jobs, but the options and an empty record stayed in the context
  for each closed document.
- `JobQueue` frees the jobs it drops, and the results it discards, after it has released its lock, and
  `Thumbnails::retain` does the same with finished pictures. Before, a value in a job whose destructor called the queue
  again, such as a `ThumbSource::revision_guard` that asks for a thumbnail, could lock up the thread.

### craft-ui-patterns: a double click on a snapshot's name in `HistoryPanel` renames it

- A double click on the name of a snapshot opens it for editing, as F2 and Rename in the row's menu do. Before, it only
  selected the snapshot. A double click on a state, or on the blank part of a snapshot's row, still only selects the row.
- The rename field starts with the snapshot's name, selected. Before, it was empty.

### Memory no longer grows while a window is covered

- Repinned egui at `45d00d3c4099ede1ba4ea4c9e4f97f3106422df7`, matching `craft::egui_fork::REV`. The winit pin does not
  change. The new pin brings these changes:
  - storytold/egui#153: freed textures leave GPU memory also while a window is covered, hidden or minimized. A texture
    that is freed while an immediate viewport is shown stays until the outermost pass is painted, so its parent can
    still draw it. `TexturesDelta::append` keeps the images of freed textures. Code that appends changes and replaces
    the older shapes calls the new `TexturesDelta::discard_freed` first.
  - storytold/egui#156: `FrameCache` keeps a value while any open window gets it. `FramePublisher` keeps a value while
    any open window sets it. egui's texture loader and the SVG loader in `egui_extras` keep an image size while any
    open window uses it. Two windows that show one SVG at two sizes no longer make it again on every pass.
    `BytesLoader`, `ImageLoader`, `TextureLoader` and `CacheTrait` have a new method, `end_viewport_pass`, whose
    default calls the old method. Custom loaders and custom `CacheTrait` types keep their old behavior until they
    implement `end_viewport_pass`. `Loaders::end_pass` is deprecated.
  - storytold/egui#154: on X11, a paste from a program that answers a text request with a picture is logged at debug
    level and not as an error.
  - storytold/egui#143: a text run ends where the Unicode script changes, so an Indic label that begins with Latin
    letters gets its conjuncts and vowel signs. There is no kerning across a script boundary. Hiragana and Katakana
    count as one script.
- `testing::Frames::record_paint` and `testing::Fixture::record_paint` keep the images of textures the last frame can
  draw, including a texture freed in that frame. They drop the images of textures freed before that frame.
  `TexturesDelta::append` in the new pin no longer drops those images.
- `testing::snapshot::Renderer::finish` frees the textures of the finished context before it returns. With the new pin,
  egui's test renderer keeps a freed texture until its next step.

### craft-ui-contract: a `Grid` row of tiles ends at the tiles it shows

- In a `Grid` sized from its content or in an unbounded room, a collection such as `TileGrid` that fills a `Content`
  or `Even` column sets its row height from the items that fit across that column. This also applies to collections in
  memoized views and to grids with `GridFit::Fixed`.
- In a grid sized from its content, the collection keeps to its column beside a `Fill` column.
- In a `Fill` column of a grid sized from its content, the collection lays its items out across the column. Before, it
  used the width it asks for.
- A container that fills its width and holds such a collection, for example a `Stack` with a tile grid, lays its
  content out across the column that the grid's cells give it, and the row is as high as that content. Before, its tiles
  stayed at the width the container asks for, or the row kept the height of a wider layout. A stack with a width of its
  own (`Stack::width`), or with content wider than the column, keeps its width. This also applies to a container with
  the collection in its header, footer or end region.
- An `Even` column that reaches past the grid's room gives a child that fills its width only the part in the room.
  Before, the child was as wide as the column, so its end was outside the grid. A child whose content is wider than that
  part keeps its width. `GridCursor::fill_room`, `cell` and `next_cell` give these widths.
- A footer below or beside a container's body gives a collection in it, such as a `TileGrid`, the height the collection
  measures, also outside a grid, and so does the end region of a container sized from its content. Before, the
  collection got no height there and showed no items.
- `GridCursor::in_fill_column` tells whether the next child goes in a `Fill` column, and `GridCursor::widths` gives the
  width of each column.

### craft-png and the crates that decode PNG: a palette that ends inside a color is an error

- An indexed PNG whose palette ends inside a color made the decoder panic. It is now an image that can't be read in
  `craft-affinity`, `craft-doc-binary`, `craft-fcproj-format`, `craft-metafile`, `craft-platform` (clipboard),
  `craft-review`, `craft-rtf`, `craft-svg` (`tree::draw::validate_raster`), `craft-testkit`, `vendor/krilla` and
  `vendor/vello_common`. `craft-image-codecs` returns an error for an icon that holds such a PNG, and
  `craft_svg::tree::draw::render`, `render_node` and `check` (feature `draw`) refuse a drawing that shows one.
- New: `craft_png::check_palette` returns an error for such a PNG and for an icon that holds one, without decoding it.
  An app calls it before it gives an untrusted file to the `image` crate or to `png`. `check_icon_palettes` does the
  same for a file that the app reads as an icon whatever its first bytes are.
- On X11, the clipboard library decodes a copied PNG itself. A panic there made every later image, text and HTML read of
  the same `SystemClipboard` time out. It is now an error of that one read.
- An app that takes `vendor/krilla` or `vendor/vello_common` through its own `[patch.crates-io]` entry moves that entry
  to get the change.

### craft-host, craft-ui-contract: `JobQueue` drops discarded jobs and results outside its lock

- A job that `submit` replaces, that `reprioritize`, `shutdown` or the queue's own drop removes, and the result of a
  canceled job are dropped after the queue's lock is released. A destructor that called the same queue deadlocked, and a
  slow one blocked every other call.
- A canceled job counts as running until its result has been dropped, and `shutdown` waits for it within its timeout.
- When the function given to `reprioritize` panics, the waiting jobs it had not rejected stay in the queue. They were
  dropped.
- `TextureLoader::retain` and `Thumbnails::retain` drop the leases of retired results after they release the loader's
  lock, so a lease may call the loader when it is dropped. When they drop the last waiting job, the loader no longer
  keeps a context alive that the app has dropped.

### craft-pathops: a stroke region that lacks an outline can be told from a complete one

- New `try_stroke_region` returns a `PathOpsError` when an outline is too complex to sweep, on its own or together with
  the others, or has a coordinate that is not finite. `stroke_region` still leaves out an outline that it cannot sweep,
  and gives an empty path when it cannot sweep the outlines together.
- `stroke_region` closes an open subpath that starts after a `ClosePath` without a `MoveTo`. Before, it could
  leave the whole outline out. An outline that starts with a `ClosePath` no longer makes it panic.

### craft-pathops: a trap that cannot be made can be told from a trap that is not needed

- New `try_trap_band` returns a `PathOpsError` when the shapes are too complex to combine, or when a size or a needed
  coordinate is not finite. `trap_band` still gives an empty path then, which looks the same as two shapes that need no
  trap.

### vendor/usvg: a compound emoji in a span with another font no longer ends the app

- An SVG text whose `tspan` has another font is read when the two fonts draw a character with different numbers of glyphs,
  such as an emoji of several code points or a letter with a combining accent. Before, reading it could panic, or leave
  out or repeat the glyphs next to that character. In right-to-left text, a letter could lose its dots.
- A fallback font gives the characters it has also when it draws the text with another number of glyphs. Before, those
  characters stayed empty boxes. When a font lacks an accent and a fallback font has both the letter and the accent, the
  letter comes from the fallback font too.
- The search for fallback fonts goes on after a character that no font has, up to 16 of them. Before, it ended at the first
  one.
- An app gets this with the `usvg` entry in its `[patch.crates-io]`. craft-pdf's `write-svg` parses with usvg 0.47, which
  the entry does not change.

### vendor/usvg, craft-svg: a drawing whose references form a loop no longer hangs or ends the app

- A gradient, pattern or filter whose `href` leads into a loop further on is read. Before, reading it never ended.
- A loop of clip paths, masks, patterns, filters and markers is cut at the reference that closes it, however long it is
  and also when it goes through different kinds. Before, a loop of three or more, and a pattern whose shape inherits the
  pattern as its paint, overflowed the stack.
- Drawings with such a loop that did open can look different: a mask, pattern or marker outside the loop is drawn where it
  was left out.
- An app gets this with the `usvg` entry in its `[patch.crates-io]`, at the same revision as craft-svg.
- `tree::draw::render` and `render_node` return a `Refusal` when resvg panics while it draws, for example at a light on a
  filter region that is smaller than the layer of the shape. Before, the panic reached the caller. After such an error the
  target of `render_node` may hold a part of the node.

### craft-pathops: a straight cubic over a line keeps the faces beside it

- `live_paint`, `shape_builder`, `adjacency` and the other functions that map paths could lose the faces beside a line
  when a straight cubic lay over it, such as one with a handle at only one end. The cubic and the line are now one edge.

### craft-metafile: QuickTime mattes, Cinepak and Planar RGB images in QuickDraw pictures are read

- A matte of a `CompressedQuickTime` or `UncompressedQuickTime` image becomes the alpha of its pixels. Before, the image
  was drawn without it and `ignored_clips` counted it. A matte that cannot be read, does not fit its image or has pixels
  that are not opaque themselves is still counted there, with the clip regions that are not applied.
- Images in the Cinepak (`cvid`) and Planar RGB (`8BPS`) formats are drawn. Before, `dropped_images` counted them. It
  still counts a Cinepak image whose strips do not code every block of 4 by 4 pixels once.
- `craft-metafile` depends on `craft-video` with its `cinepak-decode` feature.

### craft-pathops: small shapes far from the origin are kept

- Boolean and Pathfinder operations, `regions`, `live_paint` and the Shape Builder no longer drop a small shape as debris
  when it is far from the origin. A 5 by 5 square at (1e9, 1e9) measured as empty.
- `area`, `adjacency`, `encloses_area`, `circle_of`, `bridge_many`, `interior_point` and `inspect` measure such shapes to
  their own scale as well, and so does `stencil_bridges` within its coordinate limit of 1e7.

### craft-geom, craft-prepress, craft-stencilcraft-document: small shapes far from the origin keep their area

- New `craft_geom::signed_area` gives the signed area of a `BezPath` and measures each subpath from its own start.
  `kurbo::Shape::area` measures from the origin, so a 5 by 5 square at (1e9, 1e9) has an area of 0.
- `SubPath::signed_area` and `SubPath::area` measure from the first anchor. `SubPath::area` now closes an open subpath with
  a line to its start, as `signed_area` does; before, its value depended on where the subpath was.
- The transparency flattener of craft-prepress keeps small regions far from the origin and gives them their area, and
  all faces of one look turn the same way there.
- `signed_area` of craft-stencilcraft-document measures from the first point.
- craft-libs' own `clippy.toml` disallows `kurbo::Shape::area`. An app can add the same entry.

### craft-draw, craft-behavior, craft-imaging, craft-mesh, craft-svg, craft-material-graph: small outlines far from the origin keep their area and direction

- craft-draw: `OffsetHandles` places a handle with a positive offset outside a small outline far from the origin,
  whichever way the outline runs. `is_valid` accepts a small perspective crop quad there, so it can be applied.
- craft-behavior: `outside_pieces` gives all pieces of a small canvas far from the origin. Before, some or all
  of them were missing.
- craft-imaging: `cell_order` finds the turned-over cells of a warp far from the origin, and never takes a cell with a
  corner at infinity for one. `PreviewMesh::clipped_to_quad` keeps the part of the picture in a small quad there.
- craft-mesh: `Part::triangles_in` cuts a small concave face far from the origin along its outline. Before, the
  triangles could cover its notch.
- craft-svg: the primitive check recognizes a small rectangle or ellipse from segments far from the origin. A path with a
  point that is not finite is no primitive. Before, one with a NaN on an edge could be a rectangle.
- craft-material-graph: `stroke` builds segment quads with the same winding as the joint discs, so overlapping pieces
  of thin strokes in large images no longer cancel each other out.

### craft-pathops: Pathfinder operations keep faces that a failed contour pass left out

- On rare near-degenerate outlines, Divide, Trim, Merge, Crop, Hard Mix, Soft Mix and `regions` could lose faces of
  several shapes at once because the outlines of one of them could not be found. The other faces are now found on their
  own. `try_pathfinder_woven` and `try_regions_woven` return `PathOpsError::Degenerate` when a face is still missing.
  Before, they returned the faces that were left.
- `try_normalize_in_parts` returns the sweep's own error, such as `Degenerate`, when the sweep of a part fails. Before,
  it returned `TooComplex`.
- `vendor/linesweeper`: `Topology::try_contours_by_side` is public. It returns an error where `contours_by_side` returns
  no contours.

### craft-mesh-ops: a UV remap and smooth normals can return an out-of-memory error

- `Mesh::map_material_uvs`, `Mesh::map_material_uvs_with` and `Mesh::map_material_uvs_with_options` return
  `GeomError::OutOfMemory` and leave the mesh's contents unchanged when memory for the vertex copies or the new tangents
  cannot be reserved. The capacity of an array reserved before a later reservation failed can be larger. Before, the
  process ended. A failed allocation inside MikkTSpace still ends the process. When a material has 16,384 triangles or
  more, an allocation failure in Rayon's global thread pool can end the process or cause a panic.
- New `Mesh::try_smooth_normals` and `Mesh::try_compute_smooth_normals` return the same error. `smooth_normals` and
  `compute_smooth_normals` still end the process.

### craft-behavior, craft-ui-contract: a tool's pointer can have the outline of its brush round it

- `PaintedCursor::ringed(rings)` puts rings round a tool's own pointer, such as an icon beside a crosshair. A
  window that takes cursor images gets both as one, so the brush does not trail the pointer as an outline drawn on the
  canvas does. Where it takes none, as in the browser, both are painted in the same frame. Each `CursorRing` is a closed
  ring in screen points, solid or dashed, for example the brush size and its strength inside it.
- The rings keep their size and the pointer takes the tool cursor size. `PaintedCursor::toned` sets the colors of the
  rings. Rings too large for a cursor image, or cut off by the canvas's edge, are painted as those of a brush tip are.

### craft-pathops: an open path whose lobes cancel encloses an area

- `encloses_area` is true for an open path that crosses itself so that the signed areas of its lobes add up to zero,
  such as a bow tie or an S curve. Before, it was false. A path too complex to measure and a path that only
  retraces itself still enclose nothing.
- `cut_out` with `fill_closes` cuts a piece that runs over the edge that closes such a path.

### craft-geom, craft-pathops: an open path fills up to the straight line between its ends

- Path operations close a filled open path with a straight line, as a fill draws it: `try_boolean`, `unite_all`,
  `area`, `pathfinder` (but for Divide, which cuts along open paths), `regions`, `thinner_than`, `stencil_bridges`, `encloses_area` and `cut_out` with `fill_closes`.
  Before, the outgoing handle of the last anchor and the incoming handle of the first one bent that line. A path drawn
  with a pen tool can have such handles. The operations that build the fill do not read those two handles, so one that
  is not a finite number no longer gives `PathOpsError::NonFinite`.
- `SubPath::closed_for_fill` gives a subpath closed that way. A caller that closes a filled open subpath itself uses it
  instead of setting `closed`, which makes those two handles part of the outline.

### craft-ui-contract: closed documents leave less in the interface's memory

- An app that shows a panel under a new id for each document kept the panel's memoized views, `Lazy` children and
  collection rows after the document had closed, for as long as it ran. Now the 32 scroll areas that left the
  screen last keep them. The areas that leave in one frame count as one. A tab that is shown again after that runs its
  views again and takes the extents of its rows from their estimates until they show.
- A container that never changed its window mode, and one that does not collapse and was never closed, no longer leaves a
  memory slot when it goes. When such a container was hidden for a while and shows again with
  `Collapse::initially_open(false)`, it starts closed.
- The records of components that have gone and of their popups are dropped.
- The caret, selection, undo history and scroll offset kept for a text field, or for a text with selectable characters,
  go some time after it left the screen. They stay for the last 32 places whose fields left, and for at least the last
  256 fields. The fields that leave in one frame count as one place. A field that is shown again after that starts
  without a caret and at the top of its text. As before, a field that was hidden starts without undo steps.
- A list, tree, table or grid whose lead, selection, columns, drags and renames are at their defaults leaves no memory
  slot for them when it goes. Its scroll position stays.
- Dropping a memoized view's returned value or a derived value whose destructor uses the interface's memory (such as
  `reset_scroll`) no longer panics.

### craft-platform: a picture copied by a program that offers only the picture pastes on X11

- Some X11 programs, such as `xclip`, answer a request for a format they don't have with the content they do have. A
  read of text or HTML from such a picture failed with `ClipboardError::Other`, and so did a read of a bitmap from such
  a text. The read now gives `None`, so a paste goes on to the next format. A read of text or HTML from an owner that
  doesn't answer still fails with `ClipboardError::TimedOut`.
- Text that a program lists only as `text/plain`, `text/plain;charset=utf-8` or `STRING` is read from those programs
  too, and HTML that any X11 program lists only as `text/html;charset=utf-8` is read.

### craft-design-lint: `contract/dialog-id` finds a dialog whose automatic id depends on another dialog

- The lint reports a `Dialog` with an automatic id that is shown after another one in the same scope, when the first one
  is not shown in every pass, such as behind an `if`. The second dialog's id changes when the first one opens or closes,
  and it loses its place, size and kept state.
- It reads the parts of `a || b` and `a && b` one by one and follows each round of a `for` over an array written in the
  loop. A dialog behind `a || b` and one behind `!a && !b` count as one on every way, and so do the rounds of
  `for n in [1, 2] { if n == 2 { .. } }`.
- To fix a finding, give the reported dialog an `.id_salt(..)` or an `.id(..)`, or show the first one in every pass with
  `.opened(..)`.

### craft-pdf, craft-prepress: the see-through stroke of text replaces the fill below it

- Text that is filled and stroked by one operator (text rendering modes 2 and 6) is drawn as a knockout group, as a path
  is, when it has an opacity, a soft mask, a blend mode or a pattern. Before, the fill showed through the stroke. Page
  renders and the plates of `craft-prepress` change for such text.
- With text knockout off (`/TK false`), such glyphs of one operator that overlap composite one after the other, each with
  its own fill and stroke.
- Where the alpha is shape (`/AIS true`), `craft-prepress` keeps the part of the fill that a see-through stroke of the
  same operator leaves, for text and for paths. Before, the stroke of a path removed all of the fill below it.
- Outside the knockout groups of the file, a see-through stroke in the `None` colorant no longer removes the fill of the
  same operator below it, for text and for paths. On a plate it has no ink for, neither does an overprinting stroke with
  the opacity of the fill, in renders with `InterpreterSettings::plate` and in `craft-prepress`.
- A color of an `Indexed` space over the `None` colorant paints nothing. Before, it was drawn in the alternate color.
- `craft-prepress` paints a tiling pattern at the opacity of the graphics state (`/ca`, `/CA`), which it left out before,
  and a glyph of a Type 3 font in any pattern. It no longer applies the nonzero overprint mode (`/OPM 1`) to gradients.
- New in `hayro-interpret`: `Device::groups_text_fill_and_stroke`. A device that returns `true` gets the group. The
  default is `false`, and such a device gets the same calls as before.

### craft-metafile: TIFF images with fax or JPEG compression are read

- EMF+ and QuickDraw pictures show TIFF images with fax compression (modified Huffman, Group 3 and Group 4) and JPEG
  compression (7), in strips or tiles. Before, these images were left out.
- The cost of such an image is known before a pixel is decoded, and counts in the decode budget of the file. A JPEG strip
  is charged for the size in its own header. The limits are in the README of the crate.
- The crate now depends on `craft-tiff`, `craft-stream-codecs` and `craft-jpeg`. The API does not change.

### craft-svg: the depth check follows inherited paint and loops of references

- `tree::height`, and with it `tree::parse` and `tree::preflight`, counts a pattern or marker that a shape in a pattern,
  marker or mask inherits from an element around the definition. Before, a chain of thousands of such patterns
  passed the check, and the conversion went as deep as the chain.
- An element of a loop of references counts with everything the loop leads to. Before, the depth depended on where the
  check entered the loop, and could be less than what is converted.
- `clip-path`, `mask` and `filter` with the value `inherit` count with what the parent names. The paint of a shape counts
  in its markers when the drawing uses `context-fill` or `context-stroke`, and the paint and markers of a `<use>` count
  in what it copies, in its mask and in its filters.
- The check reads styles as the conversion does: the first of two `!important` values holds, and an `inherit` holds
  against a later value when the parent's value is `!important`. A rule whose selector the conversion does not read, such
  as `:last-child`, takes the place of nothing. Before, the check could follow a value that the conversion does not use.
- A property that names an id several elements have counts with the deepest of them, because the conversion follows the
  last one. An attribute in another namespace, such as `x:fill`, no longer hides the one that is converted, and one in
  the SVG namespace under a prefix, such as `s:fill`, counts as the attribute without a prefix does.
- An id in `url()` or `href` is read as the conversion reads it, also with a space after the quote or a `)` in the quotes.
- The style sheets are read and matched by the parser that the conversion uses. A drawing now opens when its style
  sheets name elements and have a selector that is not supported, an `@media` block, another medium, more than 10,000
  rules or a rule that the end of the sheet cuts short. Before, these were refused with `Error::Stylesheet`.
- The steps that a selector makes back to a farther ancestor take nothing from the 5,000,000 selector tests of a drawing,
  and neither does a selector that the conversion does not read.
- A drawing whose references form a long loop can now be refused with `Error::TooDeep`: its depth is an upper limit.
  In a loop, what a marker or context paint can bring back counts each time.

### craft-svg: a selector with several steps finds every element it matches

- In the style sheets that `paths::import` reads, a descendant step or a `~` step tries the farther elements when the
  nearest one does not lead to a match. Before, `.a > .b .c` missed a `.c` whose nearest `.b` has another parent, so a
  shape could lose its style.
- An attribute selector keeps a quote inside its value, as in `[id="a'"]`.

### craft-menu: the rows and the keyboard of the Keyboard Shortcuts dialog tell commands of the same name apart

- The accessible description of a table row has the submenus that the row shows before its label. The row's name
  still leaves the menus out. A row with a description now also keeps the hint about recording a shortcut.
  Previously, a row that shares a shortcut lost the hint.
- With `Options::keyboard`, the accessible name of a key and the links beside the keys name commands of the same label
  with their menus. Before, a key named two commands of one label as one.
- In `Layout::CommandLists`, rows of the Commands list that have the same label show their menus under it.
- The line under the New Shortcut field in `Layout::CommandLists` also names the commands that keep the shortcut after
  Assign, such as one that has it in another scope. Before, it said "Not used by any command" when there were only such
  commands. The line also names the selected command when it alone holds the recorded shortcut.
- The detail pane names the selected command under "Currently assigned to" when it alone has the recorded shortcut.
  Before, it said "Not assigned".
- In both places, "both work" stands only after a command that has the shortcut in another scope. Before,
  the detail pane also wrote it after a command that has the shortcut in the same scope.

### craft-metafile: turned EMF+ images at a clip edge and more hatch styles are drawn

- A turned or skewed EMF+ image that crosses a convex clip keeps its pixels and gets the clip as a path in `clips`.
  Before, it was left out and not counted. A picture without a frame takes its size from the part of a clipped image
  that shows, also when the image is in a nested picture.
- EMF+ hatch styles 18 to 29 (light, dark, wide and narrow lines) and 48 to 51 (the small grid, both checkerboards and
  the outlined diamond) are pattern tiles. Before, they filled with a blend of their two colors.
- Up to 1,024 nested EMF+ `Save` and container records are kept, as for `SAVEDC`, and one more stops the parse and sets
  `Picture::truncated`. Before, a save past the 64th was ignored without a count, and the drawing after its `Restore`
  kept the wrong transform and clip.

### craft-ui-patterns: Save for Web tells the app which preset was picked

- Picking a preset in Save for Web files a `ColorTableEdit::Preset(name)` event after any `Restore` from the pick's
  settings. An app that keeps color table edits with its presets replaces its table with the preset's table, or
  restores the generated table when the preset has none. Other apps can ignore the event.
- A preset pick requests fresh encodes with a new revision even when the settings stay the same.
- `SaveForWebResult::table_events` contains the table events still pending when a hosted dialog confirms the settings.
  Apply them before using the result's options.

### craft-font-catalog, craft-ui-contract: a Linux or FreeBSD system without installed fonts causes no panic

- When fontconfig has no font, `system::collection()` holds the font store's fonts, and the catalog lists the store's
  files with it. Before, fontique panicked and the collection was empty. A panic hook reported that as an internal
  error at startup.
- When fontique can't read the system's fonts for another reason, the collection still holds the font store's fonts, on
  every platform.
- With the `system_fonts` feature, the index of the installed fonts in `craft-ui-contract` is empty on such a system.
  Before, building it panicked.
- New `has_fonts` in `craft-font-os-fontconfig` tells whether fontconfig has any font.

### craft-imaging: Photo Filter's preset select in a dialog

- In a dialog (`AdjustContext::dialog`), `PhotoFilterEditor`'s preset select stays enabled while Color is selected, and
  picking a preset selects Filter and sets the preset's colour. The Properties panel keeps the select disabled under
  Color (storytold/photocraft#25856).
- The arrow keys in the select's open list preview a preset as a running edit of the value, so Escape puts the colour
  back; before, the previewed colour stayed. A preview does not select Filter, only a pick does. This holds in the
  Properties panel too: under Filter, hosts get `Begin`, `Update` and `Commit` or `Cancel` where each previewed preset
  was a `Set`.
- The "Custom" entry stays in the open list while a preview runs from a custom colour, so Enter picks the preset that
  was previewed; before, the entries moved up one and Enter picked the next preset.
- The adjustment editors' `edit.shown` is the restored value in the pass that cancels a gesture, not the proposal the
  cancel withdrew.

### craft-image-codecs: the rows of a PNG can be read from a saved place

- New: `PngDecodeRows::seek_rows` gives a `PngSeekRows`, which reads rows one at a time from the last saved place at or
  above a row. It saves places in a `PngRestarts` as it reads, spread evenly over the image and within the bytes the
  caller sets, so a later read of rows far down a large image does not decompress the file from the top. The rows have
  the samples that `PngDecodeRows::step_stream` gives. Interlaced and animated files are refused.
- A palette PNG whose palette is cut inside a color or has more than 256 colors is an error. It made the decoder panic.

### craft-ui-contract, craft-ui-canvas, craft-timeline, craft-draw, craft-pages, craft-imaging, craft-audio: `SetValue` reaches every control that offers it

- An AccessKit `SetValue` request now edits these controls, which offered it and ignored it. The value is kept inside
  the control's range, and a request during a drag of the control does nothing.
  - `CanvasScrollbars`, the bar of a `TimelineView`, the take bar of a `LinedScript`, and `TimelineOverview` scroll.
  - `Guides` moves a guide.
  - `TimelineRuler` moves the playhead, the work area, the In/Out range and their ends, each to a frame or to
    a limit of its range, which can be off the frame grid.
  - `MarkerStrip` sets where a marker ends, and `WaveformStrip` sets a grip.
  - A clip's gain and fade handles, the level of a flat value line and the bends of a value line report one `Set`.
  - `SymmetryHandles` turns the axes, `OffsetHandles` sets a handle's value, `VerticalRuler` moves a row border, and
    `BlurPinsOverlay` sets a pin's amount and selects the pin.
- `Numeric::settable(false)` marks a number that is only shown: its node offers no `SetValue`. `Progress`, a `Text` with a
  number, the audio `LevelMeter`, `LoadHistory`, the hue control of `ColorHud`, the pins of the warp overlays and
  `StepLane` bars without `bar_controls` use it. Those step lane bars and the hue ring of `ColorHud` also offer no
  Increment or Decrement. A read-only control's numeric parts offer none of `SetValue`, Increment or Decrement.
  Code that builds a `Numeric` with a struct literal has to give the new field `settable`.
- In a browser, the accessibility mirror shows an enabled slider that offers no `SetValue` as an element with the
  role `slider` in place of a range input, which the browser moved without the app. A disabled slider stays a disabled
  range input.
- `VerticalRuler`: the lowest value of a row border's node is the border before it.
- `TimelineRuler`: a drag of one end of a work area or an In/Out range that is off the frame grid leaves a frame at
  least. Before, the end could snap closer to the other end.
- `Guides`: a guide outside its movement range stays where it is when it takes the keyboard focus. Before, the focus
  moved it to the nearest end of the range.
- `Cx::take_scroll_value` reads the request on a scroll bar that a component declares with `PartsCx::scroll` and
  publishes as a numeric accessibility node offering `SetValue` for the same part.
- `ValueLine::read_only` marks a line whose host takes no edits: its nodes offer no numeric action.

### craft-affinity, craft-media: an app can end a read when memory runs out

- New `craft_media::ByteSource::check_memory`. `craft_affinity::read_from`, `preview_from` and `Archive::open_from` ask
  it before they allocate memory for a range of the file, the tables of the archive, an unpacked entry, the objects of a
  stream, or the pixels of a layer or an embedded image. An error from it ends the read with `Error::Io` and the kind
  of that error. By default every allocation may go ahead, so other implementations of `ByteSource` compile unchanged.
- When one of these allocations fails, the read ends with `Error::Io(ErrorKind::OutOfMemory)`. Before, most of them ended
  the process, and a list of values gave `Error::Limit("not enough memory for the document stream")`.
- `craft-affinity` has a text of its own for each pixel limit. `Error::Limit("embedded image pixels")` is now "embedded
  images beyond the pixels one document may hold" when `max_pixel_bytes` runs out, and "an embedded image of more than 64
  megapixels" for one image. A layer that is too large even at the lowest resolution has the warning "pixel layers too
  large to read at any resolution (left out)". The warning "pixel layers too large to read (left out)" stays for a layer
  whose stored tiles don't fit in what is left of `max_total`.

### craft-svg, `vendor/usvg`: a filter primitive covers its inputs by default, and one without an area stays alone

- In an SVG filter, a primitive that reads only the results of other primitives takes the `x`, `y`, `width` and `height`
  it lacks from the union of their subregions. Before, it took them from the filter region. A blur of a small `feFlood`
  is now cut at the edges of the flood, and a drawing with such a filter can look different. A primitive that reads
  `SourceGraphic` or another standard input still covers the filter region, and so do `feFlood`, `feImage`,
  `feTurbulence` and `feTile`.
- A primitive with a zero or negative width or height gives a transparent result, and the primitives after it are drawn.
  Before, the filter ended there. An `feTile` of a result outside the filter region is transparent too, and before it
  cleared the whole filter. The parsed tree has such a primitive as a transparent `feFlood`.
- An `feConvolveMatrix` with an `order` such as 65536 gives a transparent result. Before, reading it panicked in a debug
  build, and a release build kept a matrix without values.
- Drawing refuses a filter whose region, or the subregion of a primitive in it, reaches more than 2^29 pixels from the
  origin. Before, a subregion that did not fit in 32 bits panicked in `resvg`.
- `usvg::Tree::to_string` writes `x`, `y`, `width` and `height` for every primitive.
- An app that takes `vendor/usvg` through its own `[patch.crates-io]` entry moves that entry to get the change.

### craft-svg: the checks and the path reader use a plain `href` before `xlink:href`

- Of two references on one element the plain `href` counts, in either order, as in usvg 0.48. The depth check of
  `craft_svg::tree` followed both, so it could refuse a drawing with `Error::TooDeep` over a reference that isn't used.
  `ImageResolver::check_document` counted a damaged image in the reference that isn't used and missed one in the
  reference that is.
- `craft_svg::paths` took the first of the two on a `<use>`, so it could read another shape than the one that is drawn. An
  `href` in a namespace other than that of XLink is no longer read as a reference.
- An app that checks a drawing with `craft_svg::tree` and converts it with a usvg of its own needs usvg 0.48 or later:
  0.47 takes `xlink:href` first, and the depth check no longer follows that one.

### craft-ui-contract, craft-ui-widgets, craft-ui-panels, craft-ui-canvas: `SetValue` for ratings and dividers

- An AccessKit `SetValue` request with NaN or infinity does not reach a component and does not move the focus, so
  `Intents::take_set_value` and `take_set_value_at` return only finite numbers. A component of your own needs no check
  for them. Before, NaN and negative infinity picked the first entry of a `Select`, and positive infinity picked
  its last. A plain egui widget, such as `egui::DragValue`, still gets the request.
- `Rating`, and the stars of a tile in a `TileGrid`: an AccessKit `SetValue` request sets the rating. Before, only
  Increment and Decrement worked. The browser's accessibility mirror offers no field that sends this request for them.
- An AccessKit `SetValue` request moves a divider in `DockColumn`, `IconicColumn`, `SplitArea`, `StackSections`, and
  `SplitViews`. Before, only Increment and Decrement worked.
- Clicking the stars of a read-only tile in a `TileGrid` leaves its rating unchanged.

### craft-pdf: an app sets how much of a PDF's structure opening it reads

- `syntax::DecodeLimits`, which `OpenOptions` holds, has three more limits: `with_max_xref_entries` (the objects the
  cross-reference data locates), `with_max_xref_sections` (its sections) and `with_max_page_tree_entries`. The defaults
  are the numbers that were fixed before: 8,388,607, 256 and 100,000. An app that opens larger files raises them after
  it has checked the size of the file and the free memory.
- New `syntax::Pdf::objects_left_out_at_limit`: the file was read from its object headers and has more objects than the
  limit, so some of them read as missing. An app can warn, or open the file again with a higher limit.
- In such a file, an object stream past the limit no longer changes which object stream other objects are read from, and
  a later copy of an object in an object stream still replaces the earlier one. An encrypted file whose encryption
  dictionary is past the limit does not open; it is not read as an unencrypted one.
- When a file read from its object headers has two copies of an object stream, an object that is only in the earlier copy
  reads as missing. Before, it could read as another object of the later copy.
- An encrypted file that is read from its object headers gives `LoadPdfError::Decryption` for a wrong password or an
  unsupported encryption. Before, it gave `Invalid`, so an app could not ask for the password.
- A file whose last update is cut off does not open when the page tree of that update is past the limit. Before, the
  pages from before the update were shown.
- A file with many cross-reference sections takes no more of the stack than one with a single section, and only one
  section is held in memory beside the table it is added to.

### craft-font-store: only the user removes a source, and one address is one source

- `FontStore::remove_user_source` returns `Error::NotAllowed` for an agent, as `add_user_source` and
  `replace_user_source` do.
- `fetch_indexes`, `update_indexes` and `refresh_indexes` leave out a source that another app removed while a later
  source was downloading.
- After checking the caller and any new address, `add_user_source`, `replace_user_source` and `remove_user_source`
  return `Error::Io` if `settings.json` can't be read and leave the file as it is. Adding a source used to write a new
  file without the sources it had, and changing one returned `Error::SourceNotListed`.
- An address that sends the same request as a listed one, such as one with another `#fragment`, is already listed.
- New `is_source_address` tells whether an address can be added, and `same_source_address` whether two are one source.
  `craft-font-manager`'s `FakeStore` uses both, so it refuses a bad port or percent escape too.

### craft-menu: the shortcut summary names a command's submenus

- `summary::text`, `summary::text_for` and `summary::html` write the submenus of a command before its label, as the
  Keyboard Shortcuts table shows them: `Scripts › Print › Run` under File. Before, they wrote the label alone, so two
  scripts of the same name in two folders had the same name in the summary.
- The message about a shortcut in use dropped a holder whose shown name matched another's. The message and the detail
  pane now name holders of the same label with their menus when they have any.
- In `Layout::CommandLists` the line under the New Shortcut field names every command that the shortcut conflicts
  with. Before, it named the first one.
- Empty parts of a menu path are left out of the names in the table and the summary.
- Where the summary writes the scope of a shortcut that has another scope than its command, it names a panel by the
  label from `Scopes::with_labelled_panel`. Before, it used the panel's id.
- The table and the message about a shortcut in use name the application scope with the dialog's own word for it
  (`keyboardShortcuts.application`). Before, they looked for a row `Application` in the app's catalog.

### craft-pdf: SVG in a PDF is read with the usvg of craft-svg

- `craft_pdf::write::svg` parses with usvg 0.48.1, the version craft-svg uses, where it had usvg 0.47.0 from crates.io.
  The fixes in `vendor/usvg` now reach drawings in a PDF too, with the same `usvg` and `simplecss` entries in your
  `[patch.crates-io]` as for craft-svg. `write::svg::usvg` is `craft_svg::tree::usvg`, so the options and the font
  database are the types that craft-svg takes.
- `vendor/krilla-svg` is a copy of krilla-svg 0.8.1 that draws from this usvg. It needs no entry in your
  `[patch.crates-io]`. `write::svg::SvgSettings` is the type of this copy. An app that names usvg 0.47, fontdb 0.23 or
  krilla-svg for this module takes the types from `write::svg` and `write::svg::usvg` instead. Fonts the database names
  by file (`Source::File`) are read into memory and share a 512 MiB read limit per drawing. `Document::draw` returns
  `Error::Draw` if a file that `Document::parse` could read can't be read within the limit any more or contains invalid
  font data by then. Already mapped fonts (`Source::SharedFile`) and in-memory fonts (`Source::Binary`) are used as is.
- With usvg 0.48, a drawing with a `viewBox` and only a width or only a height keeps the proportions of the `viewBox`,
  and a plain `href` goes before `xlink:href`. Text of weight 400 in a variable font is drawn at 400, also when the
  font's own default is another weight, and the underline and the baseline follow the axes that the drawing sets.
- `max_style_parts` of the options also counts for the SVGs embedded in the drawing, and one past it is left out and
  counted in `Document::omitted_svgs`. The new `craft_svg::tree::EmbeddedAllowance::check_text_for` takes the limit and
  the style sheet from the options of the conversion.

### craft-geom: the compiler warns when the answer of a smoothing call is dropped

- `SubPath::smooth_anchor` and `Anchor::smooth_between` are `#[must_use]`. They return `false` and change nothing when
  the neighbors give no direction. Code that ignores the result now gets the `unused_must_use` warning, which is an
  error in a build that denies warnings. Handle `false`, or write `let _ =` where the result does not matter. An anchor
  that is already smooth with both handles still gives `true`.
- When computing new handles, both return `false` if a neighbor is non-finite or a new handle would be.
- For a subpath with anchors, `usize::MAX` no longer panics with overflow checks. `smooth_anchor` returns `false`,
  and `segment` and `segment_is_line` wrap the index around the anchor count.

### craft-keymap, craft-menu: an open Keyboard Shortcuts dialog follows a replaced keymap

- When an app replaces the keymap while the dialog is open, the table shows the new names, menu paths and icons of
  commands that keep their ids and places, and the keyboard pane shows new default shortcuts. Before, both kept the old
  content until the view or the user's shortcuts changed.
- New `Keymap::basis` and `Keymap::has_basis` tell a cache built from a keymap whether the catalog, the scopes, the
  platform, the reserved chords or the shared tool keys are still the same.
- A second `Keymap::with_reserved` brings back the default shortcuts that only the first call's chords dropped. Before,
  they stayed dropped.

### craft-pathops: Pathfinder operations can report shapes they cannot combine

- New `try_pathfinder_woven` and `try_regions_woven` return a `PathOpsError` when the edges of the shapes cross too often
  or the shapes are not valid. `pathfinder_woven` and `regions_woven` still give no shapes then, which looks the same as
  an operation that leaves nothing. For Unite, `try_pathfinder_woven` also fails when only one of the shapes is refused,
  which `pathfinder_woven` leaves out of the union.
- Divide with an open path is an exception. When the open paths cross too often, both functions give the pieces of the
  filled areas without them. When a coordinate of an open path is not finite, only `pathfinder_woven` does, and
  `try_pathfinder_woven` returns `PathOpsError::NonFinite`.

### craft-ui-widgets, craft-ui-contract, craft-behavior: a slider bound to NaN or infinity has no value

- `Slider`, `SliderField`'s slider, `RangeSlider`, `AngleDial` and `PointPicker` treat a bound NaN or infinity as a mixed
  value: they show no thumb, fill or needle where a mixed value shows none, and the first step counts from the same place.
  Before, an arrow key on a slider bound to NaN went to the start of its range. `ThumbRow` already did this.
- A `Fader` bound to infinity shows no cap, and its value does not read `floor_text`; the marks on its scale stay. Bind a
  silent fader to the start of its range.
- Assistive technology gets no number for a `Numeric` whose value is NaN or infinite.
- A drag that starts at NaN can commit even when the app keeps NaN until release.
- A drag of one end of a `RangeSlider` goes on when the other end is NaN, and when the app stores the ends in `f32`.
  Dragging the body requires two finite ends.
- `same_in_f32` and `same_in_f32_at` treat two NaNs as the same value and match infinity only to itself.

### craft-dwg: the unpacked size of a DWG section follows the DWG limit

- With `StreamLimits::max_dwg_bytes` or `Limits::max_dwg_bytes` over 512 MiB, one section of the drawing may unpack to
  twice that limit. Before, a drawing whose objects unpack to more than 1 GiB was refused whatever limits the caller
  set. With the default limits a section still unpacks to at most 1 GiB.

### craft-svg, `vendor/usvg`: a filter primitive in box units covers the filter region by default

- In an SVG filter with `primitiveUnits="objectBoundingBox"`, an `feFlood` or `feImage` without `x`, `y`, `width` and
  `height` covers the filter region. Before, it covered only the object's box, which cut a drop shadow made with
  `feFlood` at the edges of the object.
- An attribute that is present is a part of the object's box for every primitive. Before, primitives other than
  `feFlood` and `feImage` took parts of the filter region, so a drawing that sets these attributes can look different.
  `resvg` still draws `feOffset` without a cut at its own attributes.
- The SVG writer of `craft-pdf` reads drawings with usvg 0.47 and does not have this change.
- An app that takes `vendor/usvg` through its own `[patch.crates-io]` entry moves that entry to get the change.

### craft-ui-contract: Left and Right move the caret in a single-line field that keeps Tab

- A single-line field with `tab_reports` ignored Left and Right, with and without Shift: the caret did not move and
  nothing was selected. A zoom field did the same while a zoom was being typed. Both now move the caret as any other
  single-line field does (#3163).

### craft-font-catalog, craft-font-manager: hidden characters and combining marks do not decide the font

- `cluster_face` keeps a font that lacks a character the shaper hides, such as a zero-width space, a word joiner, a
  direction mark, a combining grapheme joiner or a Mongolian variation selector. Before, such a character moved its whole
  cluster to a fallback font. A cluster of hidden characters alone needs glyphs for those characters or a font with a
  space. A cluster made only of controls, joiners, or the variation selectors skipped by `drawable_characters` needs
  no glyph.
- New: `cluster_face_with_rules` is `cluster_face` with the `ShaperRules` of each face, which decide the few Bengali,
  Devanagari, Hebrew and Tamil letters that compose only in some fonts. `ShaperRules::in_face` reads them from the
  face's file data. `cluster_face` uses the default rules. In both functions, Hebrew, Arabic, Telugu, Thai and Tibetan
  marks are now ordered as the shaper orders them.
- New: `is_hidden`, `cluster_characters`, which gives the characters a font draws a cluster with, and
  `composition_characters`, which gives the letters and parts a font cut to a text needs and can include characters
  already in the text.
- The font picker shows a sample typed with combining marks, such as `e` followed by U+0301, in a family that has the
  letter and the composed letter and no glyph for the mark. Hidden characters in the sample no longer replace it with the
  family's name. A sample cut from a large font file has the composed letters too.
- On-demand font preview requests include composed letters when they fit within the request limit. A loaded preview also
  shows selected document text whose marks it draws with composed letters.

### craft-dialogs, craft-host: a file that appears after a Save panel closes is asked about

- `FilePanels` looks whether a file is at the answered name as the Save panel closes. When none was there and another
  program creates one before the answer is settled, the Replace question asks about that file. Before, it counted as one
  the panel had asked about, and a save replaced it. `ReplaceGuard::Never` still never asks. There, when
  `Files::save` finds no file as it settles the answer and another program creates one before the write, the save fails
  instead of replacing it.
- The Replace question also asks about a symbolic link that leads to no file, whether the link was there as the panel
  closed or appeared after that. `Files::save` followed such a link without a question.
- `Files::take_answer_unasked` takes an answer and tells whether nobody was asked about the path of a `Picked::Saved`
  one. An app that writes the file itself creates it without replacing one, and asks when that fails with
  `AlreadyExists`. The default answers `false`, so other implementations of `Files` compile unchanged.
- `SaveFlow::write_unasked` tells the same about the write that a `SaveFlow` asked for.
- `ScriptedFiles::saving_unasked` makes the scripted Save answers count as such.

### craft-ui-widgets: a text that wraps takes more lines before the button beside it is cut

- In a row too short for its children that does not wrap, a text that wraps narrows to its widest word before a button
  beside it loses a part of its label. Before, both narrowed by the same share. In a bar nothing changes.
- A link that wraps, document text (`Text::spans`), `SelectableText` with `multiline` and `DetailText` with `wraps`
  report their widest word as their least width, and document text that elides its readable least. Before, they
  reported their whole line, so a short row cut the button beside them.
- A `StatusCard` reports the widest word of its text and of the texts it reserves room for as its least width, so in a
  short row it takes more lines before the button beside it is cut. In a bar nothing changes.
- A text that wraps and fills the height of a column (`Sizing::Fill`) uses the column's width for its least height,
  including `WordRun` and a button's wrapped detail. Before, wrapping at the least width could push later items out
  of the column, and a wrapping text with a sample kept only one line. `MeasureCx::least_band` gives the wrapping width.
- An elided text in a `RowAlign::SpaceBetween` row narrows before a button inside a `Row` or a `Stack` in that row. Before,
  the button could be cut in a row a few points too narrow.
- A container inside a short row is measured again when the row gives it more room and a text or a label in it was cut.
- The least width of Chinese and Japanese text that wraps is that of about four characters. Before, a sentence without a
  space counted as one word.
- A component that takes clicks or the focus and wraps its content tells the row so with `Component::wraps_whole`.
  `MeasureCx::widest_word`, `least_wrapped` and `least_doc` give the least of a text that wraps.

### craft-font-store: a removed or replaced font stays away when its old file can't be deleted

- After an install that was cut short, the old file of a font could go back into the family's folder although the font
  had been removed or replaced since. That happened when the file could not be deleted or moved, and when the folder of
  removals was renamed during the removal. The install's record now says that the file doesn't go back, and later calls
  try again to delete it. A file that is kept for the user stays in its temporary folder, also when the record of an
  earlier removal still names it, and so does an old file whose install record is damaged. When the install's record
  can't say that a file is kept, the file gets another name there, and until that works no later call deletes it. When
  it has both names after a stop at that point, it doesn't go back either.
- A replaced file that an install which failed could neither put back nor move to `.removing/` stays under `.staging/`
  until the user takes it. Before, a later install deleted it after an hour.
- When the record of a removal is damaged and removed fonts are still beside it, an old file that `manifest.json` does
  not list waits. Before, it went back.
- `FontStore::remove_user_source` and `replace_user_source` return an error when the source's cached index can't be
  removed, and the list stays as it was. Before, the old index could show up again under the same address.

### craft-ui-contract: a button keeps its label in a short `SpaceBetween` row

- In a `RowAlign::SpaceBetween` row that does not wrap and is too short for its children, a text that elides or wraps,
  or a link that elides, narrows before a button beside it, and a field gives its blank length first. Before, the first
  child kept its width and the button after it showed a cut label while the text still had room.

### craft-mesh-ops: normals and tangents can return an out-of-memory error

- New `Mesh::try_compute_normals`, `Mesh::try_compute_tangents` and `Mesh::try_compute_tangents_split` return
  `GeomError::OutOfMemory` and leave the mesh unchanged when memory cannot be reserved. `compute_normals`,
  `compute_tangents` and `compute_tangents_split` still end the process. MikkTSpace allocates its own working buffers,
  and a failed allocation there ends the process in both forms.
- `unwrap::auto_unwrap`, `Mesh::try_flat_normals`, `Mesh::append`, `Mesh::append_all`, `Mesh::from_parts` and their
  `_with_limit(s)` forms return the same error when memory for the normals or tangents they compute cannot be reserved.

### craft-color-ui: a swatch picked in the color picker keeps its CMYK or Lab values

- `ColorPickerDialog::swatch_values` takes the model values of each swatch in the Color Swatches view. After a pick, the
  CMYK or Lab fields show those values, an edit of one field leaves the others as they are, and `ColorPickerResult::picked`
  has them. Without it, a swatch is picked as its sRGB color alone, as before. With Only Web Colors on, an edit that
  snaps the color to a web color drops the values.
- The values given with `kept` and `set_color` stay in the fields also when the dialog's own converter gives them another
  sRGB color, as it does when the app converted them through another profile. Before, the fields showed values converted
  from the sRGB color, and an edit of one field changed the others.

### craft-ui-widgets, craft-behavior: a `SwatchTable` with a row cap counts only the cells it shows

- Each cell of a `SwatchTable` with `max_rows` tells assistive technology its place among the cells the table shows.
  Before, the size of the set was the number of all entries, also of those that the row cap cuts off.
- Page Down in such a table goes to the last shown row. Before, it could stay where it was.
- `ItemLayout::item_count` is how many of the source's entries a layout keeps as items. By default it is all of them.

### craft-pathops: a Shape Builder map of many areas that share edges takes less time

- A Shape Builder map of 510 strips in two crossing stacks, 20,325 areas in all, takes about 8 s instead of about 18 s.
  The areas and edges are the same. Other path operations on shapes whose edges run along each other take less time too.
- `shape_builder_with_sweep` and `try_shape_builder_with_sweep` give the arrangement that `shape_builder_with_mixed_lines`
  gives, and a `FilledSweep`. `FaceMerger::with_sweep` takes it and does not sweep the shapes again when the sweep
  is of the same shapes. It is empty for some inputs, such as open paths and closed gaps. For the same strips the merger
  takes about 0.06 s to make instead of about 2 s.
- `start_nearest` and the refits that keep a closed path's start (such as Simplify) start a path that crosses itself at
  the start point on the way through the crossing that comes first along the old path. Before, a figure eight could
  start on the later one. That includes a segment that crosses itself at a small angle beside the start point, a long
  one that crosses itself close to its ends, and a mirrored loop.

### craft-design-lint, craft-platform: `file/private-mode` follows more calls, and a FIFO does not stop a recovery move

- `file/private-mode` counts a check as called at once in `Result::is_ok_and(found, check)` and the other calls by path
  of `Iterator`, `Option` and `Result`, as in the method call. A check or a called function can have `&` or parentheses
  around it. Before, such a check was reported although its caller removes the access control list.
- A comparison by order with more bits than those of the group and others, such as `meta.mode() & 0o7777 >= 0o4000`, is
  no longer reported. It asks for a special bit.
- `adopt_legacy_recovery` no longer opens a FIFO that has the name of a recovery copy set aside. Before, the start of the
  app waited until something wrote to it.

### craft-pdf: an image past the pixel limit is refused before its data is read

- An image with JPEG 2000 data and `/SMaskInData` 1 or 2 whose dictionary gives more pixels than the limit is refused
  before its data is read. Before, under a soft mask or in a knockout group, the filters ahead of the JPEG 2000 data ran
  first, and a device could be told that the image replaces what is under it, though it is not drawn.

### craft-proof: a capital I with a combining dot above finds its breaks

- `hyphen::installed_run_breaks` reads `I` with a combining dot above as it reads `İ`, in a word that ends in a capital
  sigma and in the patterns of a Language pack that do not know the dot. Before, it missed the exception word `iος` and
  the Turkish patterns.
- In a word that ends in a capital sigma, an I with a mark below finds the same exception word with and without a dot
  above. An exception word that keeps the dot comes first, for `İ` too.

### craft-keymap, craft-menu: menu names of the user's own are not translated in the Keyboard Shortcuts dialog

- `CommandDef::with_named_path` adds a menu path and says which of its parts are names of the user's own, such as a
  folder of scripts. `CommandDef::own_names` holds them and `CommandDef::is_own_name` asks for one.
- The Keyboard Shortcuts dialog and its summary show those parts as written. Before, a folder named File was shown as
  Fichier in French. The same holds for the command's own name when its main menu path, the first one, ends in it and
  marks it. A path added with `with_path` is translated as before.
- In an area listed as a tree, a folder the user named like an app's submenu beside it is a menu of its own.
- `CommandDef` has a new public field, so code that builds one with a struct literal adds `own_names: Vec::new()`. Code
  that uses `CommandDef::new` does not change.

### craft-ui-contract: a list shows its row in the scroll body around it, and below its frozen rows

- A list or table that scrolls its own rows inside a scroll body also scrolls the body to the row that a key move, type
  to select, a rename or `Collection::reveal` brings into view. Before, only its own rows scrolled, and the row could
  stay outside the body's view.
- Focus that arrives on a list by Tab or a request scrolls the body around it to its lead row, or to its first row when
  it has no lead. Focus on a header cell scrolls the body to the cell. A collection in the body of a view, such as a node
  canvas, does not pan the view for this.
- A row brought into view shows below the frozen rows of a sheet, not behind them. The same goes for a row whose control
  takes the focus.
- A scroll body that gets shorter keeps a focused part of a zoomed collection in view also when the body showed only a
  piece of the collection.

### craft-mesh-ops: apps can set the size limits of an unwrap

- New `unwrap::auto_unwrap_with_limits` takes `unwrap::UnwrapLimits`: the most vertices, before and after the unwrap, and
  the most triangles. `UnwrapLimits::UNLIMITED` allows at most `u32::MAX` vertices and `MAX_NUMBERED_TRIANGLES`
  triangles in the mesh. `auto_unwrap` keeps its limits of 20 million vertices and 4 million triangles.
- `unwrap::auto_unwrap` returns `GeomError::OutOfMemory` and leaves the mesh unchanged when the memory for the layout
  cannot be reserved. It already returned this error when it could not reserve memory for welding or additional UV
  layouts. Before this change, the process ended if it could not allocate the rest of the layout's memory.

### craft-pathops: merges of a drawing with many areas take less time

- `FaceMerger` finds the faces of its shapes, the size of each region and the edges that faces share once for all of its
  merges. What is left of one of 510 crossing strips takes about 0.06 s to find instead of about 1 s. The outlines are
  the same.
- A region whose source index is past the shapes no longer matches a face by its position. It is united as it is given.
- A region that matches no face of the shapes stays in a merge. Before, a merge of shapes whose outlines cross without
  touching left it out.
- When one of the `merged` regions of `FaceMerger::merge_rest` matches no face, the rest takes the thin overlaps between
  the regions, because the merge of `merged` leaves them out. Before, a gap as wide as the overlap could be left.
- A merge takes in the thin overlap between two of its faces also when another of its faces lies under the same shapes as
  the overlap. Before, that left a gap as wide as the overlap, less than 0.01 pt. An overlap that shares no edge with a
  merged face stays out.

### Image readers: DDS, DPX, Cineon, FITS and SGI decode without a second full-size buffer

- `craft-image-codecs`: the decoders of DDS with more than 8 bits a channel, DPX, Cineon, 16-bit and float FITS, and SGI
  write the image's bytes directly. Before, they filled a full-size buffer of samples and copied it, which
  `Limits::max_alloc` did not count. `craft-raster-codecs` gets the same change for the formats it shares, and for each
  level in `dds::decode_levels`. DPX, Cineon and SGI still use a one-row buffer, and an image still needs a second
  buffer while it is turned upright according to its orientation.
- `craft-dds`: `Texture::decode16_ne_bytes_with_limit` returns 16-bit samples as bytes in native order. A 16-bit decode
  of BC1 to BC3 no longer holds an 8-bit decode beside its result.
- A FITS image of 8- or 16-bit integers opens as F32 when a value other than a blank pixel is negative or above 65535
  after `BZERO` is added. When the F32 samples exceed `Limits::max_alloc`, the image is now refused before they are
  allocated. Before, it was refused afterward.

### Image readers: JPEG-LS, AVIF, HEIF, OpenEXR and Radiance HDR decode without a second full-size buffer

- `craft-image-codecs`: the JPEG-LS, AVIF, HEIF, OpenEXR, deep OpenEXR and Radiance HDR decoders no longer copy the
  finished 16-bit or float picture into the image. JPEG-LS writes each decoded line into the image instead of keeping
  whole planes, so an 8-bit JPEG-LS image is limited by its own size: `Limits::max_alloc` no longer has to allow two
  bytes a pixel. A flat OpenEXR file writes each decompressed block into the image, at its place in the display window
  when the image opens on one. It no longer holds whole channels, or an image of the data window's size, beside it. The
  same goes for `decode_exr_part` and `decode_exr_channels`. `cicp::linearize`, which turns PQ and HLG pictures into
  linear light, writes the new image directly.
- These buffers still exist beside the image: the blocks of an OpenEXR file that are being decompressed, the samples of
  a deep OpenEXR file, the coded pictures of AVIF and HEIF, and the 16-bit picture that an 8-bit or linear-light AVIF or
  HEIF image is made from.
- `craft-heif`: `decode_ne_bytes` returns the picture as bytes, two for each 16-bit sample, in native order. The decoder
  returns `Error::Limit` when there is no memory for the RGB picture or for a crop, rotation or mirror of it. Before, the
  process ended.
- `craft-dpx`: `decode` returns `Error::LimitExceeded` when there is no memory for the picture. Before, the process ended.

### craft-font-store: no font is deleted without proof after an install or a removal that was cut short

- The fonts of a removal that was cut short are deleted only when the removal was saved. Before, a `manifest.json` that
  was lost and started again counted as proof, because it did not list the family, and the fonts were deleted. They go
  back now. A new list in `manifest.json`, `dropped`, says which of them another call removed since, and those still go.
- When a process ended after a removal was saved and before the family's copies left the OS user font folder, the copies
  stayed there. The user's next call that locks the store withdraws them. Copies of a font that is installed again stay.
- When a process ended while an install replaced a font, the family could miss that font, and the old file was deleted
  after an hour. The next call that locks the store puts it back when the new file is not in its place. A file that
  can't go back yet waits, and goes when the font is removed or installed again.
- When the user withdraws copies and one can't be deleted, the font catalog is scanned again if another one is gone.
- The font catalog is no longer scanned while the store is locked after a removal was undone, and the first scan comes
  before the lock when copies are made for other programs. Before, a `Catalog::notify_when_ready` callback that used the
  store could wait forever.

### craft-font-manager: the address of a font source is edited in place

- In `FontSources`, a click on the address of a source the user added, or Enter or Space on it, opens the address in a
  field. Enter or leaving the field saves it, and Escape puts the old address back. An address the store refuses stays
  in the field with the reason under it. Injected input can't change an address.
- The Remove buttons keep their whole label at every width and end at one edge. A long name or address is shortened
  beside them, and the address's tooltip has all of it. A source without a name shows its address once.
- `FontsPanel::poll_sources` is public: a host that shows neither the panel nor the sources calls it while `is_busy` is
  true, so the font list follows an update that ends after both were closed.
- Adding, changing or removing a source and Try Again read the indexes in a job of the host. Some hosts run the job at
  once on the calling thread. `is_busy` counts that job. A new address is downloaded at once when downloads are allowed.
- A source removed or changed during an update no longer comes back with the update's result. `reload_index` and
  `set_index` drop the result of a running read or update and start a running update again.
- `FontSources` says when the built-in list could not be updated or read, with Try Again for a list that can't be read.
- New `Installer::replace_user_source`, with a default that refuses.

### craft-font-store: a refused source address is an error, `replace_user_source`

- `FontStore::add_user_source` returns the new `Error::SourceListed` for an address that is already in the list, and
  the new `Error::TooManySources` when the list is full (64 sources). It used to return `Ok` and add nothing.
- New `FontStore::replace_user_source`, which gives a source another address in its place in the list. It returns the
  new `Error::SourceNotListed` when the old address is not in the list.
- A `match` that lists every variant of `Error` needs arms for the three new ones.
- An invalid HTTPS address is refused before it can replace a source or clear its cached index.
- A download that ends after its address left the list is left out of the result and the cache.

### craft-ui: `Link::spoken`

- `Link::spoken` gives a link an accessible name other than its text, for a link whose text is the value it edits.
  A link inside a sentence keeps its text as its name.

### craft-ui-panels: every hosted dialog takes a whole number written `4.0`

- `set_serde_field` takes a whole number with a zero fraction for an integer, also inside a nested value. So do the
  counts and indices of the print, adjustment, RAW Develop, Wide Angle, Vanishing Point, Filter Gallery and color picker
  dialogs. Before, they refused `4.0`.
- `craft_ui::dialog::whole_number` reads such a number, and `read_json` reads a whole value whose integers can be
  written that way. An app's own `set_json_field` can use both.
- A Vanishing Point `select` that names no plane is refused. Before, it cleared the selection and reported success.
- A Filter Gallery `effects` value with a grid cell that is not a whole number is refused.
- craft-design-lint has the new rule `contract/json-integers`. It reports `as_u64` and `as_i64` in a file that names
  `FieldRefusal`.

### craft-ui-contract: a document canvas leaves Alt presses to the Alt variant of a command

- A document canvas leaves Alt with Home, End, Page Up, Page Down, a Ctrl or Cmd arrow or a Ctrl or Cmd Enter to the
  command bound to the key without Alt when that command has an Alt variant (`CommandDef::has_alt_variant`). Before, the
  canvas could take the press, and the variant did not run.
- An enabled command of another panel that is bound to the Alt chord itself goes before the variant, so with nothing
  focused a canvas that nudges on that chord keeps it, as it keeps any other arrow chord of another panel.
- The other checks for a bound Alt chord count the variant too: its press types no text, and it comes before a menu
  title's access key. In a text field, Alt chords that the typing rule leaves to the text still type.

### craft-ui-panels: dialog buttons stay whole beside footer controls that wrap

- In a dialog too narrow for its footer's leading controls and buttons beside each other, the buttons move below
  controls that wrap by themselves, such as a check box and a link in a wrapping `Row`. Before, the last button was cut
  off at the dialog's edge. The What's New dialog cut off its Close button this way in a window about 420 points wide.
- Dialog buttons that go below the leading controls and fit one line stand at the footer's end edge. Before, in a dialog
  sized from its content they stood at the start edge.

### craft-ui-patterns: a preferences window can open with the focus on a setting

- `PreferencesState::focus_result` reveals and highlights a setting, as `pick_result` does, and gives the keyboard focus
  to the first control of its row that Tab reaches. `pick_result` still leaves the focus where it is.
- `PreferencesLayout::Cards` and `PreferencesLayout::Tabs` only show the setting's page: they highlight no row and move
  no focus.

### craft-ui-patterns: whole-number fields take `4.0`, and a refusal names the range

- `set_param_field` and the hosted dialogs take a whole number written with a zero fraction for `Int`, `Channel` and
  `Grid` rows, and so do the `number` of a Guide Layout group, `noise` of Image Size, `frame` of Save for Web and the tab
  index of a properties dialog. Before, they refused `4.0`.
- When `set_param_field` refuses a value for a row that holds one number, the message ends with the numbers the row
  takes, such as `it takes a whole number from 0 to 50`.

### craft-metafile: bitmaps and lines on a very long diagonal clip edge are kept

- A turned or skewed bitmap with a corner on a very long diagonal edge of the clip is kept, and one with a corner just
  past the edge is dropped. Before, rounding could decide either way.
- A line along such an edge is kept too.
- The side of a clip edge is exact for every finite coordinate. Before, a skewed bitmap with a corner past the edge was
  kept when the clip had an ordinary width and almost no height.

### craft-proof: capitals with a special lowercase letter find their hyphenation exceptions

- A Language pack's exception word applies to a word that begins with `İ` or `I`, or is written in capitals, when the
  pack lists it with the Turkish `i` or `ı`: `İstanbul` finds `istanbul`, and `Irmak` finds `ırmak`. A Greek word in
  capitals finds an entry that ends in `ς`. An entry written with the capital still comes first.
- A capital I that forms one letter with a mark, such as `Ị` or `Į`, finds the same entry as the I and the mark written
  apart, with or without a dot above.

### craft-platform, craft-wayland: every clipboard transfer on Wayland and the BSDs ends in time

- On the BSDs a read of the data-control clipboard ends at the read's deadline, or once the owner has sent nothing for
  2 s, and counts as nothing on offer, as on Linux. Before, an owner that never closed its pipe blocked a Paste for good.
- On Linux and the BSDs, once the display server is asked to take a Copy or a clear, it has 2 s, and after that the
  write fails with `ClipboardError::Other`. Before, a compositor that stopped after it had answered the question about
  data control blocked the calling thread. That question, and the opening of the clipboard for a clear, come first and
  wait up to 2 s each. A clear whose clipboard does not open fails with `ClipboardError::Unavailable`, as before. The
  copy can still reach the clipboard later, so further writes fail at once until it has ended, on X11 too, and
  `holds_write` no longer answers for the copy before it.
- A Copy through data control ends once the compositor has it, within the same 2 s. Before, a clear or another Copy right
  after it could reach the compositor first, and the older copy then replaced it. A paste whose reader stops holds
  neither the other pastes of the copy nor its connection to the compositor.
  `craft_wayland::data_control_copy::publish` is new, on Linux and the BSDs.
- A deferred bitmap read of a data-control owner ends after 30 s, the limit of the other deferred reads, with
  `ClipboardError::TimedOut`, and closes the owner's pipe. It had no time limit. It takes at most 128 MiB of PNG, as a read
  through an attached Wayland display does. When the compositor has no seat, the bitmap still comes from X11.
- A deferred bitmap read from X11 ends after 30 s too, with `ClipboardError::TimedOut`. Before, an owner that kept sending
  small pieces could hold it for good. Until such an owner stops, further deferred reads of text, HTML and X11 bitmaps
  fail at once. The questions to the compositor before a deferred bitmap or file list read falls back to X11 count
  toward the 30 s.
- The questions to the compositor in a read of a type's data from the data-control clipboard count toward the read's
  deadline. Each one could add up to 2 s before. Text, HTML and bitmaps outside a deferred read keep their own limits.
  The question to an attached display for its formats, which could add 3 s, counts too. A deferred bitmap read that is
  over then gives `ClipboardError::TimedOut`. `craft_wayland::clipboard::WaylandClipboard::formats_until` is new.
- `craft_wayland::pipe` holds `read_pipe`, `ReadError` and `READ_STALL_TIMEOUT`, and builds on the BSDs too.
  `craft_wayland::clipboard` still exports them.
- A read through an attached Wayland display whose owner does not send everything in time fails with
  `ClipboardError::TimedOut` instead of `ClipboardError::Other`, for a bitmap, text, HTML and every other type. So does
  a deferred read that is over before the display lists its formats, which counted as nothing on offer, also when the
  compositor has not answered whether it has data control.
  `craft_wayland::pipe::ReadError` has a new variant for it, `TimedOut`, so a `match` on it needs one more arm.

### craft-ui-contract, craft-ui-widgets, craft-ui-patterns: content stays whole and in reach in a narrow window

- A `Stack` or `Row` that fills its width passes on what the containers in it ask for past their room, so a `Grid`
  around it stacks its cells for a container nested at any depth. Before, only the container directly in the cell
  counted. A horizontally scrolling body still asks for no more than its view.
- A `Content` column of a `Grid` whose cells all fill it is as wide as the widest content of theirs. Before, it had no
  width and the next column covered it. A column with another cell keeps that cell's width.
  `craft_behavior::grid::GridCursor::fills_next` reports the content width of such a cell.
- A control that fills its width, such as a `Select` with `Sizing::FillWidth`, counts at its least width when a `Grid`
  asks what its cells need. Before, a select with a long text stacked the grid where the select could narrow.
- When a scroll body changes its size, it scrolls the control with the keyboard focus back into view if the control was
  in view before. A control the user scrolled away from stays where it is. In a list this follows the lead row, and in a
  table's header the focused cell, also when only a part of the list or table was in view.
- `Field::trailing` under a label above the control is centered on the control. Before, it was centered on the label and
  the control together.
- `SwatchTable::per_row` wraps the cells in a room too narrow for that many, unless they `span` it. In Save for Web the
  last colors of the Color Table were cut off in a narrow window. The keys reach only the cells that
  `SwatchTable::max_rows` shows.
- `List::lead_to` moves the keyboard lead to a row without scrolling. A `SectionList` in a scrolling body uses it, so the
  arrow keys start from the section the app shows.
- The print dialog with sections and the preferences window show their list as a select above the page where the list
  would leave the page less than a dock column. A dialog as wide as its content is at least as wide as the list and a dock
  column beside each other, where the window has that room.
- The `Content`, `Even` and `Fill` columns of a table count at the width of their cells when a grid or a row asks what
  the table needs.
- The radio buttons of New Guide, Color Range, Selective Color, Color Balance, the layer styles and Page Setup wrap
  instead of squeezing the last label.

### craft-ui-contract, craft-ui-patterns: a column ends at its tiles, and a form's line takes one indent

- A `TileGrid`, or another collection that fills its width, in a `Stack` as wide as its content is as high as its rows
  are at the width it shows at. Before, it kept the height of the rows in the narrower width it asks for, and the space
  stayed empty under it.
- In a form with a caption column, only the first row of a line leaves that column free. Before, each check box and each
  row with a hidden caption that followed another row on its line left it free again.
- A pair of rows (`Param::beside_next`) that starts with a check box starts in the control column. Before, it started
  at the left edge of the form. A line of check boxes alone wraps in the control column, also while the rows nested
  under one of them (`Param::under_row`) are hidden.
- The wheel over a view keeps its scroll position when a scrolling body in a row of a capped list in that view gets
  shorter in the same pass. Before, the view scrolled back to the focused control in the body.

### craft-design-lint: the contract rules leave a test file out, and `layout/radio-row` counts match guards

- A file with `#![cfg(test)]` is test code to the contract rules (`behavior/*`, `props/*`, `style/*`, `contract/*`,
  `api/non-exhaustive`), as a `#[cfg(test)]` module is. `contract/unsafe-allow` still reads both. Calls in a
  test-only trait, trait function, constant or static count as test code too.
- `layout/radio-row` counts the radio buttons that the guard of a `match` arm shows. It no longer counts those of a
  function declared in the row's body, which shows them where it is called.

### craft-design-lint: `layout/radio-row` finds a row of radio buttons that does not wrap

- A `Row` shown where it is built, with two or more `Radio::new` in its body, needs `.wrap(..)`. The last call decides.
  The lint reports `.wrap(false)` and accepts `.wrap(true)` or an argument such as `.wrap(narrow)`.

### Windows: closes, presses, raises and places follow what the windows did last

- A windowless root is no longer asked to close when an egui plugin registered after the runtime discards the pass that
  left out the last document window. The close now goes by the output of the pass.
- A press that a menu of one window absorbs also closes the menus that are open in the app's other windows.
- A window that a deferred window raises in the pass in which it takes the focus stays in front while the main window's
  input still lists the deferred window without the focus.
- `DocumentWindow::cascaded` takes the scale of the window whose corner is the previous rect's. Before, it took the scale
  of a palette on top of that window.
- An app move of a native dock window that the OS holds minimized, maximized or in full screen lands on the pixel the app
  gave (the point on macOS) when the window comes back on a display of another scale.
- The strip of a collapsed native dock window that keeps to the end edge no longer moves sideways for a pass when the OS
  resizes it as the app edits its place.
- A press in a window that a modal in another window blocks closes the menu or drop-down that is open inside the modal,
  as a press beside it in the modal's own window does. A popup that stays open under a modal (`Dismiss::modal` off) now
  also stays open when the modal shows in another window and the user presses there.
- A window that only a discarded pass leaves out keeps its focus, its raise and its place among the windows also when an
  egui plugin registered after the runtime asks for the discard.
- When a deferred window takes the focus back from another one before the main window's input lists the change, the other
  one's next focus counts as a new one, so it ends an earlier raise.

### craft-ui-patterns: a floating window's keys add up when the binding takes only commits

- With `EditPolicy::OnCommit`, each arrow key of a floating window's move or resize in a `DockArea` starts from where the
  one before left the window, and Enter commits them all. Before, each one started from the window's first place, and
  Enter gave the window that place back. The window also shows at the size it is given while the keys or the pointer
  resize it, as with `EditPolicy::WriteThrough`. An edit that the host makes meanwhile keeps that size, unless it sizes
  or moves the window itself.
- The Move command during a resize by keys commits the resize, and the Size command during a move commits the move.
  Before, `DockAreaOutput::edit` told no end of the first one, so an undo history missed it.
- A dock action during such a resize or move no longer takes back the place that the host gave the window since the last
  key.
- A tab or a group dropped on the dock while a floating window is resized by keys follows the commit of that resize, as
  every other dock action does. Before, the drop's `Set` came first.
- A host that renames the only panel of a floating window during its move or resize keeps the place and the size that the
  keys or the pointer reached. The commit's `before` and Escape go back to the column's size at the start, too.

### craft-agent: a chat that can't be saved is named when the document changes

- `AgentPanelState::set_folder` shows and announces a line under the next chat when the one left behind could not be
  saved. Before, only the log said so. An empty chat, and one that its file already holds, count as saved.
- When the program's conversation can't be saved after a turn or when the document changes, the panel says that the agent
  may not remember all of that chat when it is opened again. `Worker` reports it with the new `ChatEvent::Unsaved`.
- A saved conversation that has not changed is no longer deleted when writing it again fails.
- A New chat that can't clear the saved chat keeps the program's conversation and the token counts too, and a
  running turn goes on. Before, only the transcript stayed.
- What the agent had already reported when the person leaves the chat or closes the window is saved with it.
- A tool that runs when the person leaves the chat or closes the window is saved as failed. Before, it was still shown as
  running when the chat was opened again. One that an earlier version saved as running is shown as failed too.
- New words: `agent.lastSaveFailed`, `agent.memorySaveFailed` and `agent.earlierMemorySaveFailed`.

### craft-agent: a saved chat that can't be read back is named and kept

- When the saved chat is damaged, written by another version or refused by the system, the panel says why under the
  conversation. Before, the chat was shown as empty and the empty chat was saved over the file.
- The file stays as it is until a new request is saved or New chat is pressed. It is then renamed to a free name
  beside it, such as `transcript.unread-1.json`, together with the program's conversation (`session.unread-1.json`).
  When New chat can't rename one of the two, both stay and the panel says so.
- `transcript.json` and `session.json` carry the same new `chat` id. A conversation that could not be renamed at the end
  of a turn has another one, so it is kept and not resumed when the chat is opened again. Files without an id are read
  as before.
- `Agent::save_history` keeps a file that `Agent::load_history` could not read in the same way. `Worker` reports such a
  conversation with the new `ChatEvent::Unread`, and the panel says that the agent does not remember the chat.
- A saved chat over 64 MiB is not read, and a chat that would be larger is not saved; the panel says so.
- New words: `agent.readFailed` and `agent.memoryReadFailed`.

### craft-aaf: OMF files are written in the layout of the Bento specification, and clips in nested scopes are read

- `omf::write` writes Bento version 2: the label, the table of contents, a reference list for each value with
  references, and the header on object 1, as in OMF 2.0 files of other programs. Embedded audio has the property
  `OMFI:WAVE:AudioData`. Before, the files had a layout of their own that no other program knows. `omf::read` still
  reads those files, but earlier versions of `omf::read` may not read the new ones.
- `omf::write` gives an error when the file would have more than 4 GiB, or when a list (the items of a track, the gain
  points of a clip, the media) would have more than 65,535 entries. It wrote a damaged file before.
- `omf::read` follows nested scopes and the scope references in them. Clips there were imported as gaps, so files of some
  audio programs had no audio at all. This includes the scopes in master mobs. A reference that starts later than the
  slot it names is still a gap.
- `omf::read` reports a warning, not a note, when it imports a component as a gap because it does not know its class. An
  effect without an input, a changing gain around several clips, a gain without a readable level and components that are
  nested too deeply now give a warning too.
- `omf::read` makes the content of an effect as long as the effect, and multiplies gains inside each other. The inner
  gain was lost before. When both gains change over time, only the inner one is kept, with a warning. An effect in a
  master mob is left out with a warning, and its source clip is used.
- `omf::read` takes the part of a sequence in a master mob that a clip starts in, and makes several items of a clip that
  goes through more than one part. It always took the first source clip of the sequence before. A sequence inside another
  component is as long as it says, and a part of a master mob that ends early has a gap after it. A transition in a
  master mob is a cut, with a warning when a clip plays there.
- `aaf::read` and `omf::read` keep a constant gain around several clips on each of them.
- `omf::bento::Writer::finish` panics when the container would have more than 4 GiB, and the new `try_finish` returns
  `None`. `finish` returned damaged bytes before.
- `aaf::read` and `omf::read` leave no transition at the start or the end of content that they cut, and the clip after a
  transition that `aaf::read` cuts off starts at the right time. A gain on a clip with a gap after it is kept.
- `omf::bento::Writer::set_with_references` sets a value together with the objects that the value refers to.
  `Writer::set_references` is deprecated, because other programs do not read the list it writes.

### craft-ui: a value control keeps the app's change, and one with no value says so

- When the app changes a value during a drag, or undoes something, and the button is released in the same frame, the
  release no longer writes the dragged value over the app's. A new press changes the value at once, also in the next
  frame.
- When the app changes a value while the wheel steps a control, the rest of that wheel gesture changes nothing. The next
  one starts from the app's value. This also holds after an undo, and for a control that was hidden for a frame. A
  bound value that the app limits or rounds to a number that the control does not take for its own counts as such a
  change.
- A drag that scrubs a number field from NaN or infinity counts from 0, as in a blank field. Before, NaN stayed NaN and
  infinity went to an end of the range. A binding that still holds NaN no longer cancels the drag.
- In a browser, a slider with no value reads as the control's text for it or as a dash, and not as the middle of its
  range. The arrow keys step it as they do in the app.
- When a child of a composite control sends a one-shot change during its gesture and then proposes on, the composite
  opens a new gesture for it. The proposals had the id of the gesture that the change ended.

### craft-ui: value controls end steps, drags and wheel gestures where they should

- A wheel gesture that begins in the frame in which another one ends is an edit of its own, also when it begins with
  only part of a notch. An Escape in that frame or the next drops the notches of the first gesture only.
  `Cx::in_press_gesture` says whether a press's gesture runs or ended in the pass, for which keys and the wheel wait.
- A drag of the arrow that opens a number field's popup slider ends on the slider's track, where rounding could take the
  value past it. `NumberOutput::arrow_dragged` says that the edit came from that drag, and `Scrub::part_write` gives one
  part's drag its own write.
- Keys and the wheel move a `ThumbRow` thumb from between two stops to the next stop in their direction. Before, they
  could go past it. A row that wraps goes from its last stop to its start, also when its period is no multiple of the
  step.
- A refused field of a dialog with stacked sliders shows its reason under the slider.
- A tooltip whose body needs more height than there is under the pointer gets the whole room at its control. Before, it
  covered the pointer and still had only the smaller room.

### craft-pdf: knockout groups keep shape and opacity apart

- An element of a transparency group with `/K true` that covers a pixel in part replaces that part of what is under it.
  Nested groups, faded shadings and the smoothed edges of a faded color key used to take away too much.
- The alpha source parameter (`AIS`) counts for paths, shadings, groups, stencils and images with an `/SMask`. When it is
  false, the default, a soft mask or an opacity no longer holds back the replacement. When it is true, they bound it, and
  the opacity of a nested group counts also when its content sets another one.
- In a group that is not isolated, elements of several blend modes blend with what is under the group alone, also where
  they cover a pixel in part. This holds for a group drawn at full opacity, without a soft mask and in Normal mode that
  is not an element of a knockout group itself. Any other group still starts transparent, so its elements don't blend
  with what is under it.
- The gaps in the cell of a tiling pattern no longer replace what is under them.
- An image with JPEG 2000 data, `/SMaskInData` and a color key `/Mask` keeps what is under the part its key leaves out
  when the data has no opacity.
- A render that ends at `Options::max_coverage` no longer shows a hole where an element was to be drawn.
- A path, a pending clip (`W`) and marked content that a form leaves open end with the form. The path and the clip no
  longer change what the page draws next, and hidden content no longer hides the rest of the page. An `EMC` in a form no
  longer ends marked content of the page.
- For an app with its own `hayro_interpret::Device`: `end_marked_content` is also called for a sequence that its content
  stream leaves open, and no longer for an `EMC` without a sequence in the same stream.
- For an app with its own `hayro_interpret::Device`: `set_alpha_is_shape`, `push_knockout_over_backdrop` and
  `RasterImage::with_rgba_and_shape` are new. The methods for the clears and passes are gone: `knockout_shape`,
  `begin_knockout_erase`, `end_knockout_erase`, `begin_knockout_pass`, `end_knockout_pass`, `begin_nested_content` and
  `end_nested_content`. `knockout_erase_wanted` is still asked before each transparency group, and `true` now only gives
  the group a layer of its own.

### craft-pdf: images and Type 3 glyphs keep the soft mask that applies to them

- An image with JPEG 2000 data and `/SMaskInData` 1 or 2 is drawn through the soft mask of the graphics state when its
  data has no opacity, unless it has an `/SMask` or a stencil `/Mask`. Before, it was drawn without that soft mask.
- The soft mask of text in a Type 3 font applies to the stencils and transparency groups in an uncolored glyph (`d1`).
  Before, they were drawn without it. The same holds for a path that the glyph fills and strokes at once with `AIS` true
  or in a knockout group.
- In a knockout group, a stencil in an uncolored glyph replaces what is under it also when the text is faded, unless
  `AIS` is true. Debug builds no longer panic there.
- The opacity of the text applies once to a transparency group in an uncolored glyph, also where its parts overlap.
- For an app with its own `hayro_interpret::Device`: a stencil or a transparency group in an uncolored glyph comes in a
  transparency group with the opacity, soft mask and blend mode of the text when one of them has an effect or the device
  is in a knockout group. A device whose `collects_type3_glyph_shapes` is `true` gets it as before.
- `hayro_syntax::object::Stream::image_has_opacity` is new. It tells from the headers of JPEG 2000 data whether the
  decoded image has an opacity.

### craft-owner-only, craft-win32, craft-ipc: private files on Windows are handled through the handle that is held

- `create_private_file`, `create_private_file_unsynced` and `create_private_file_for_current_user` name, check and, after
  a failure, remove the new file through the handle that created it. Before, the file was closed first and then found
  again by its name. Until the call has checked the file under its final name, other programs are refused when they open
  it.
- `open_new_private_file` and `open_new_private_file_where_kept` keep a new file that fails its check when another
  program already holds its lock, and the error says so. Before, a lock file could be deleted while a program held it.
- `restrict_to_owner_where_kept` changes only the file or folder that it opened and checked. When the name leads to
  another one as the call looks at it a last time, it fails and leaves the other one as it is, also when the first one
  was private already or its volume keeps no access lists.
- `craft_ipc::discovery::Discovery::scan` goes on past lock, record and temporary files that are deleted while another
  program still has them open. Before, one such name made the whole scan fail with "Access is denied", so no running app
  was found. `Discovery::remove` accepts such names too.
- New in `craft_win32::security`: `rename_open_file`, `delete_open_file`, `set_access_list_and_owner_of` and
  `check_name_of`. A file from `create_file` has DELETE access.

### craft-automation, craft-control, craft-ipc, craft-agent: a closed connection ends while a child process runs

- On Windows, a child process that an app started while a local connection was open got a copy of its socket and kept
  the connection open until the child exited. The servers and clients now use one socket handle for each connection,
  and the servers shut it down when the connection is over.
- `craft_control_protocol::connections::Connections::admit_tcp` takes `&Arc<TcpStream>` in place of `&TcpStream`. Wrap
  the accepted stream in an `Arc`, and read and write through it.
- `craft_control_protocol::serve_tcp` and `craft_control::server::Hub::serve` shut the socket down once they have
  served the connection, also when the caller holds another handle to it. A read or a write that waits on that handle
  ends too.
- `craft_automation::security::AuthDeadlineStream` accepts a `TcpStream` or an `Arc` of one, and the new `get_ref`
  returns the socket for the replies.
- Clippy reports `TcpStream::try_clone` in this workspace.

### craft-platform: a recovery copy that may not survive a power loss is reported

- `RecoveryStore::write` logs a warning when a copy and its sidecar are written, but the folder that holds them could not
  be flushed. Before, nothing told of it. The copy still counts as written.
- New `RecoveryStore::write_reported`, which returns that error to the caller and logs nothing.

### craft-metafile: a CGM file that uses bundled attributes is noted

- The new `CgmNotes::bundled_attributes` is set when the first picture or the metafile's defaults have ASPECT SOURCE
  FLAGS, a bundle index or a bundle's representation. WebCGM prohibits them and `parse_cgm` does not apply them. The
  picture is drawn in the individual attributes, as before.

### craft-native-crash: new crate that writes crashes without a panic to the crash log

- `craft_native_crash::install(app, version, dir)` (in the facade, `craft::native_crash` with the feature
  `native-crash`) adds an entry to `crash-<day>.log` when a fatal signal (Linux, FreeBSD, macOS) or an unhandled
  exception (Windows) ends the process, for example a fault in a graphics driver. The first line has the form of the
  panic entries of `craft_platform::logs::crash`, so code that reads those finds it.
- The entry names the signal or exception and the thread. It gives the address and the program or library the crashed
  code is in when the system provides them. The crash then goes to the earlier handler or to the system and its crash report.
- An abort that a panic causes adds no entry. On Windows, `abort` and a corrupted heap leave none.
- On Windows, a library that the entry names stays loaded when no thread can start to let go of it. Before, its unload
  code ran on the thread that writes the entries and could keep it from the next crash.

### Image readers: decode memory, damaged XMP, lone real masks and unsupported depths

- `craft-raster-codecs`: the format modules' `decode` functions no longer copy the decoded samples, so one copy is held, as
  `Limits::max_alloc` counts.
- `craft-metadata`, `craft-jxl` and `craft-heif` prefer valid UTF-8 XMP. When no valid block fits, `craft-metadata` and
  `craft-heif::items::read` use replacement characters, `craft-jxl` returns the first damaged box's bytes, and the HEIF
  decoder leaves XMP absent. Before, the first block was taken even when a later one was valid.
- `craft-metadata`: JPEG XL `brob` boxes share a 128 MiB decompression budget. Each read error counts an additional 16 MiB.
  `craft-heif::items::read` has separate 64 MiB budgets for EXIF and XMP items, and the HEIF decoder stops looking for XMP
  after 64 MiB. `craft-jxl` skips the remaining `brob` boxes after eight that could not be inflated.
- `craft-psd`: `layer_f32` applies the real user mask (channel -3) when channel -2 is absent or has no data. If the real mask
  fields are absent, it uses the mask record's rectangle, default color and flags. Truncated mask data returns an error.
  A solid color fill layer without pixels is limited to the mask rectangle only when the mask is enabled and hides the outside.
  `Layer::user_mask` uses channel -2 when channel -3 has no data.
- `craft-psd`: `PlaneLayout::total_bytes`, plane, channel and filter-effect encoders and decoders, `predict`, `unpredict` and
  `layer_f32` reject sample depths other than 1, 8, 16 and 32, even for empty planes.

### craft-metafile: CGM figures outline only their visible edges

- `parse_cgm` no longer outlines the edges that a polygon set in a figure flags as hidden. Its visible edges take the
  edge attributes in effect at the polygon set.
- The straight line over a gap between two lines of a figure, and the one that closes a region, only bound the fill.
  They are outlined after CONNECTING EDGE, which used to be counted in `skipped_records`.
- A figure whose boundary is not outlined all round in one style is now several items: its fill, then its edges.
- The lines of a disjoint polyline in a figure bound one region together. Each used to be a region of its own.

### craft-mesh-ops: narrow UV overlaps count, overlapping charts split into fewer pieces, `try_weld_ids`

- `UvGBuffer::overlaps` counts a texel whose center lies on the edges or corners of two triangles that overlap there by
  any width. An overlap narrower than 1e-7 radians was taken for a touch, and so was one between two corners whose edges
  round to neighboring angles. `shared_surfaces` was true for these texels when the triangles do not share the edge or
  corner, and is now true for all of them.
- `unwrap::auto_unwrap` cuts a chart whose layers overlap into fewer charts when the faces of the layers are listed in
  turn. It cut both layers into single faces.
- When a chart's overlap search runs out of work, the parts that it already checked stay whole. Each of their faces became
  a chart of its own.
- `unwrap::try_weld_ids` returns `GeomError::OutOfMemory` when the memory cannot be reserved, and `auto_unwrap` uses it.
  `unwrap::weld_ids` is deprecated and keeps its result.

### craft-platform: a Wayland compositor that never answers no longer blocks a Copy or Paste

- On Linux and the BSDs, `SystemClipboard` waits up to 2 s for the compositor's answer about the data-control
  clipboard. Before, a compositor that accepted the connection and never answered blocked the calling thread for good.
- Questions from several threads are asked one after the other, and the 2 s count from the call. After a question got no
  answer in time, further ones fail at once until it ends, so repeated pastes add no threads or connections. A read of
  text, HTML, a bitmap or copied files then gives `ClipboardError::Unavailable`, and `ClipboardProbe` waits before it
  asks again, as after a failed connection.

### craft-artcraft-account, craft-artcraft-ui: a sign-in through the website or with Craft ID

- `AccountConfig::sign_in` chooses between `SignInWay::Website`, which stays the default, and `SignInWay::CraftId`. The
  second needs the app's registration in `AccountConfig::craft_id` (`CraftIdClient`), and the crate has none built in.
  Without it, `start_sign_in` gives an error and sends nothing.
- `Session::way`, `SavedSignIn::way`, `PendingSignIn::way` and `ArtCraftAccount::sign_in_way` say which way a sign-in
  goes or came from. A saved sign-in goes on working after a switch. When an earlier version leaves a website sign-in
  beside a Craft ID one, the website sign-in counts.
- `PendingSignIn::code` is empty for a Craft ID sign-in. The dialog takes `Approval::without_code` for it, and
  `Approval::code` is now an `Option`.

### craft-publish: the loopback listener works for other sign-ins

- `Loopback::bind_at` listens for a redirect address with a path, and `Loopback::receive` hands each request there to
  the caller. `Pkce::verifier`, `random_text`, `form` and `parse_query` are public.
- After receiving a code, `Loopback::wait` tells the person to return to the app to finish signing in.

### craft-gpu-wgpu: one rule for pending reads on a lost device

- `WgpuContext::poll_reads` fails every pending read with `GpuFault::DeviceLost` when the device was already lost or
  destroyed before the call. Before, a read whose map had succeeded could return its bytes while the device-lost
  callback was still deferred.
- When the device is lost during a `poll_reads` or `read_buffer` call, a read that another thread's poll maps before the
  call fails it returns its bytes instead of the loss.
- `read_buffer` takes the mapped reads of a lost device before it polls again. Before, that poll could free their
  buffers, and the reads failed with the loss.

### craft-cdr: limits and losses of vector patterns are reported where they happen

- When a limit stops the reader while it looks for a page after stray bytes, the drawing now has the limit warning
  (`Warning::TooDeep`), in `.cmx` files and in the vector patterns of `.cdr` files. A pattern whose first page is lost
  this way is left out for the limit. Before, it was read as an empty page and reported as damage.
- `Drawing::left_out` counts the objects that a vector pattern lost only when a shape shows the pattern. Before, it
  counted them also when the place of the shape's linked group left the shape without the pattern's tiles.

### craft-platform: the paste check no longer opens a Wayland connection four times a second when none works

- On Linux and the BSDs, when the compositor `WAYLAND_DISPLAY` names can't be reached or drops the connection,
  `ClipboardProbe` asks it again after 1 s, then after a wait that doubles up to a minute, as for X11. Before, each
  check opened one or two connections. A Copy or Paste still asks at once.

### craft-design-lint: `server/waiting-places` and `test/wheel-focus` follow more code

- `server/waiting-places` reports a loop that serves a connection after its place is gone in more cases: a `break` out
  of a labeled block ended the code with the place, or that code gives the connection away only on one branch, on one arm,
  in the body of a `while` or a `for`, or behind a further condition.
- A `break` in the expression that an inner `for` loops over now leaves the accepting loop, so such a loop with a place is
  no longer reported.
- `test/wheel-focus` takes the control that a place function of the file finds, not the label that it gets. A wheel over
  the focused field is no longer reported there, and a wheel over a field that the function names itself now is.
- A label given to another function as `label.trim()`, `&label[..1]` or `format!("{}", label)` in the offset of a click
  counts as a read, and `find` on the text of a control looks for no control. A function that gives its fixture to a local
  of the same name still leaves its field focused.

### craft-ui: screen readers get the right level and the size of a set

- Headings, tree rows and list rows are no longer one level too deep in UI Automation. AccessKit counts levels from zero
  and its Windows adapter adds one, while the rows and section rows of a collection, `ListRow::caption_head`, a centered
  `Notice`, the group headers of `TileGrid`, `TitleRow`, `Section`, `GroupBox` and the dialog titles wrote them from one.
- The size of a set is on the node that holds the set, where AccessKit's Windows and AT-SPI adapters read it, so
  a screen reader can say "2 of 5". It was on each item, where neither adapter looks.
- The web build's accessibility elements say `aria-level` on headings, list items and tree items, and `aria-setsize`
  follows the set when it grows while the item stays the same.
- **Breaking:** `Access::level`, `SubNode::level`, `SetPosition::level` and `TitleRow::level` take an `OutlineLevel`.
  Replace `level(2)` for a level 2 heading with `level(OutlineLevel::from_one(2))`, and give a depth that counts from
  zero to `OutlineLevel::from_zero`. A test that compares `AccessTree::level_of` with a number counts from zero.
- `AccessTree::set_size_of` reads the size of the set a node holds, and `position` and `position_of` take it from there.
- A list that an app gave a size with AccessKit itself keeps it. Items in it that state another size keep theirs, and
  `position`, `position_of` and `aria-setsize` say it.

### craft-testkit: `bin_path!` does not return another binary's file, and `wait_until` counts its limit from the call

- When a package has both `cli-tool` and `cli_tool` and only `NEXTEST_BIN_EXE_cli_tool` is set, `bin_path!("cli-tool")`
  uses the `cli-tool` file beside the one the variable names, or reads the next variable. It returned `cli_tool` before.
- The limit of `wait_until` includes the time taken to read its variable.

### craft-svg, vendor/usvg, vendor/simplecss: an element is matched only with the style rules it can match

- The copy of usvg, the check of how deep a drawing nests, the count of the caller's own selectors and the geometry
  reader in `paths` look rules up by class, id, attribute value or element name. They tried every rule on every element
  before. Rules that ask for the same thing are still tried together, and a rule that asks for none of these is tried on
  every element. What matches, what is drawn and what is refused stays the same.
- The copy of usvg matches an element once, however many copies `use` elements make of it. Of the rules with one
  selector it applies only the declarations that the others do not override.
- The copy of simplecss has `StyleSheet::index` and `RuleIndex::candidates` for this, and its selectors are `Eq` and
  `Hash`. An app that patches usvg and simplecss sets both entries to the same revision.
- The `usvg` command line fails when `--stylesheet` or `--resources-dir` has no value. It went on without it before.

### craft-svg: the style limit of the options holds for the checks, and the caller's own selectors count

- `tree::parse`, `parse_text`, `Preflight::parse` and both image resolvers check a drawing's style sheets against
  `usvg::Options::max_style_parts`. Before, they always checked against 4,000,000: with a lower option a tree came back
  with styles missing instead of `Error::Stylesheet`, and a higher option had no effect. An app that builds with the
  crates.io usvg has no such option and keeps the 4,000,000.
- The selectors of the caller's own `Options::style_sheet` count against the 5,000,000 selector tests of a drawing, and
  for each SVG embedded in it.
- The check of how deep a drawing nests tries fewer style rules on each element: only those with a combinator, and those
  that set a property which names an element somewhere in the drawing. What it finds and refuses stays the same.
- A `<style>` element with a `type` other than `text/css` takes no selector tests. The geometry reader in `paths` no
  longer applies such a sheet. It still reads an empty `type` and `text/css` in capitals.
- An embedded SVG whose style sheet is cut at the limit uses up what the others may have, also when its rules are too
  many to put in order.

### craft-memory, craft-dwg, craft-platform: mapped files count once in the memory a process can have on Linux

- New `craft_memory::held_beyond_available()`: the part of the memory a process holds to add to `available()`. On Linux
  it leaves out the pages of mapped files, the program itself among them, because `MemAvailable` counts them already.
- On Linux, `craft_dwg::LimitOptions::for_saving` and the `available` figure of `craft_platform::usage::sample` use it.
  Before, both were too high by the size of those pages. Where the limit of a cgroup gives less, `for_saving` still adds
  all the memory the process holds, because the usage of a cgroup counts those pages too.

### craft-ui-contract: opt-in timing for control feedback, and drop marks a drag source paints itself

- `RootEnv::control_motion` takes an optional `ControlMotion`: curves for gaining, losing and expanding a state
  (`Transition`, a duration and the control points of a cubic Bézier) and a hover and press dwell. With it set and
  motion at full, control feedback, switch thumbs, lamps, split-button halves, grouped buttons, popup fades and
  disclosures follow those curves. Hover and press wait for their dwell only when starting from zero.
  Reversing a fade starts immediately. Hover, press and focus change at once. Only the paint waits.
  Pointer focus clears the keyboard ring immediately. Menu items and list box options stay immediate.
  List items, tree items and table rows animate only when their scope sets `ListItemMotion::Control`.
  Reduced or no motion skips the dwell and all profile transitions, including fades.
  Without a profile nothing changes.
- `ControlMotion::feedback` runs a part the app paints itself on the same clock.
- With `CustomDropMark::for_payload::<P>()` in the env of the scope a drag starts in, the ghost layer leaves out its
  outline and insertion lines for a primary payload of type `P` in the source window. Other windows keep the
  standard outline. Region fills, tab tints and the payload preview remain visible.
  `drag::mark`, hit testing, accessibility and the drop are unchanged.

### craft-mesh-ops: tiny UV triangles are covered, and tiny charts and far views are refused cleanly

- `UvGBuffer` skipped a triangle of less than 5e-13 texels in area even where it held a texel center. It now skips only
  triangles whose UVs lie exactly on one line, so such a triangle covers its texel and counts in `overlaps`.
- `auto_unwrap` returns an error, with the mesh unchanged, when a chart is so small next to the others that its stored
  UVs round to a short line. Before, only a chart that rounded to a point was refused.
- `OrbitCamera::frame`, `frame_with_aspect`, `zoom` and the other camera moves no longer panic in an app that turns on
  glam's assertions when the new view has no direction. They leave the camera unchanged, as they do without assertions.
- A `Bvh` that keeps none of the triangles it was given releases the memory it reserved for them.

### craft-raster3d: a render without supersampling keeps its buffers

- `try_render_cpu` and `try_render_cpu_with_aux` return the renderer's own buffers when `Scene::ssaa` is 0 or 1. Before,
  they allocated a second color and depth buffer, 320 MiB at `MAX_RENDER_PIXELS`, and a second set of auxiliary planes.
  The returned values, the limits and the checks of a scene are the same as before. A render that ran out of memory only
  for the second set of buffers now succeeds.

### craft-pbr: `uv_of` stays below 1 at the seam of an environment

- For a direction a tiny angle before the seam, such as `[1.0, 0.0, -1e-8]`, `uv_of` returned `u` = 1, which is outside
  its documented range. It returns 0 now, the same column.
- The documentation of `Limits::max_bytes` says that an image or slice passed by reference is not added to the bytes of
  the call. The checks and the default limits are unchanged.

### craft-prepress, craft-pdf: repeated images take the memory of one, and deep JPEG 2000 indices keep their colors

- The transparency flattener holds the samples of an image once, however many times a page draws it. The soft mask,
  the JPEG data and stencil masks read as images are shared in the same way.
- A JPEG 2000 image in an Indexed color space whose indices have more than 8 bits takes the palette colors its indices
  name. Before, they were rounded to 8 bits first. The image's `/BitsPerComponent` no longer changes the indices, and
  such an image is always decoded at full size because the average of two indices is another color.

### craft-aaf: sources share embedded audio and markers (breaking)

- `aaf::read` and `omf::read` keep the audio that several sources take from the same embedded data once. Each source
  used to have a copy. `omf::read` also reads audio that several media objects name at the same place in the file once,
  and no longer copies the audio of media that no composition uses.
- `aaf::read` keeps the markers of a master mob once for all its sources.
- When embedded audio has fewer channels than its descriptor says, `Source::channel` is one that the audio has.
- **Changed types:** `model::Source::embedded` is an `Option<Arc<[u8]>>` (it was an `Option<Vec<u8>>`), and
  `model::Source::markers` is an `Arc<[CMarker]>` (it was a `Vec<CMarker>`). Code that reads them through a slice or
  `iter()` stays the same. Code that sets them needs `.into()` on a `Vec`, and `Arc::default()` for no markers.
  `Arc::make_mut` gives a marker list to change, and `to_vec()` a copy of the audio.
- Two new limits apply only to unusual files, which still open. `omf::read` reads up to the length of the file plus
  16 MiB of embedded audio, so this limit leaves out only audio that overlaps in part, with a warning. A single piece of
  embedded audio over 16 MiB is still left out, with a warning, also when it overlaps nothing. When the event slots of an
  AAF master mob have no edit rate, the markers are read again for each edit rate of its other slots. These further lists
  may take 16 MiB, and sources past that have no markers, with a warning.

### craft-aaf: OMF sound imports with its own channels, and files with many sources are written with less work

- `omf::read` no longer takes a stereo file as mono because its file mob also has a timecode slot. Only sound slots count.
- `omf::read` takes the channel of a source from the physical track of its slot, and from the track ID only when the slot
  has none. Before, two channels on track IDs 10 and 20 both became the last channel. `aaf::read` already did both.
- `aaf::write` and `omf::write` no longer search all media items for each source, and `aaf::write` no longer searches all
  files of the media item and all slots of the file. The written files stay the same.

### craft-aaf: long edits of files with many slots or shared markers take less work

- `aaf::read`, `aaf::preview` and `aaf::turnover` look up the slots of a mob once. They used to go through its slot
  list again for every clip or source, so a file with many clips and many slots took very long. The other properties of
  a mob that `aaf::read` needs are also read once.
- `aaf::write` goes through a marker list that several sources share once, and no longer copies it.
- `aaf::write` writes a marker that several sources of a media item have only once, also when another marker with the same
  place and name comes between. Such markers used to be written once for each source.

### craft-aaf: lengths stay exact with very long items, and repeated names take limited memory

- `aaf::read` gives a nested composition its true length when very long items and transitions cancel out. The sum used to
  stop at the largest 64-bit number. The length is at most the time limit of other items, with a warning when it is cut.
- An effect, a selector or a scope whose input is longer than itself is cut to its own length also when the cut goes past
  a transition. It used to stay too long by the length of that transition. A gap that fills up a short input is never
  longer than the time limit, and `aaf::read` reports a warning when it cuts the gap.
- `aaf::read` and `omf::read` keep names and file paths up to the length of what the file stores plus 16 MiB. When many
  clips or sources take one long name and there is no more room, the remaining names are left out with a warning.
- `omf::read` reads up to 4,000,000 references to find the mobs that compositions use and the locators of media. When
  there are more, it reports a warning, and a nested composition can be imported as one of its own, or audio without its
  file path. When the file says which compositions are the primary ones, the others are not searched, and a reference in
  them that leads nowhere is no longer reported.
- `omf::read` reads a text only up to its first NUL, so a name is kept when the bytes after it are damaged. A name of more
  than 16 MiB is still left out, now with a warning.
- When two tracks of one master mob get to one source through different other mobs, the source keeps the name of the
  mob nearest to the clip, and `omf::read` no longer reads that name again for every clip.
- `omf::bento::Container` finds a property of an object by its id. It used to go through the object's properties one by
  one for every lookup.

### craft-ui-contract: a grid stacks containers that do not fit its columns

- A container asking for more than its column's room now makes the `Grid` measure the least width of each column. By
  default, the cells stack when those widths do not fit. Before, the grid counted the width the container was cut to, so
  two fill columns stayed beside each other and squeezed their containers. What a container scrolls horizontally does
  not count, nor does a container in a fixed column or one that fills both axes of a grid given its height.
- `craft_behavior::grid::GridCursor::asks` reports the full width a cell's content asked for. A memoized view keeps
  that request with its measured extent and reports it when it takes the cell.
- A container with a band behind its header (`Panel::band`) no longer adds its side padding to the width of the band,
  which spans the padding already. A content-sized container whose header is its widest region is narrower by that
  padding.
- `GridCursor::region` keeps the start edge of a cell in unbounded room finite in right-to-left layouts too, so a
  memoized view in such a cell reports its least width and the grid stacks where it has to. A control with its label
  after it, `Pages`, `measure_slot`, `arrange` and a container measured at a given size take the same widths there as
  left to right.
- A control with its label after it, in a memoized view in unbounded room, measures as wide as the control and its label
  in both directions. Before, it took the whole unbounded room.

### vendor/simplecss, vendor/usvg: an app sets how many rules and declarations a drawing's styles may have

- The new `simplecss::StyleSheet::with_limit` makes a style sheet that keeps up to the given number of rules and
  declarations. `StyleSheet::new` and `StyleSheet::parse` keep 4,000,000, as before.
- The copy of usvg has a new option, `usvg::Options::max_style_parts`: the most rules and declarations the style sheets
  of a drawing keep together. The default is 4,000,000, the number that was fixed before. The new
  `usvg::Tree::styles_truncated` tells whether rules past that number are missing.
- The copy of usvg takes simplecss from `vendor/simplecss`. An app that patches usvg and simplecss sets both entries to
  the same `rev`.

### craft-dxf: a damaged file is read within the caller's group-code limit

- New `parse_recovering_with_limit` is `parse_recovering` with a group-code limit from the caller, as `parse_with_limit`
  is for `parse`. A file converted from a large DWG can have more groups than the default limit of 100 million.

### craft-pdf: an app sets the limits for the cross-reference data of a PDF

- `cos::Document::open_with_limits` opens a file with the caller's `cos::OpenLimits`: the rows and the sections of its
  cross-reference data, the rows that are looked up in place, the references followed in a rebuilt file, and the bytes
  one object stream decodes to. The defaults are the numbers that were fixed before. An app that opens larger files
  raises them after it has checked the size of the file and the free memory.
- `open_with_same_credentials` uses the limits the document was opened with. `reopen_after_save` raises them to allow
  for the rows and sections a save adds, and the returned document keeps the raised limits.
- A file with more cross-reference sections than the limit (10,000 by default) is read from its object headers. Before,
  the older sections were left out, and objects that only they located read as null. The next save of such a file writes
  it whole instead of appending to it, so the signatures in a signed file do not hold after the save.
- New `cos::Document::rebuilt_at_limit`: the file was read from its object headers because its cross-reference data goes
  past the limit of sections or rows. An app can then open it again with higher limits. If the rest of that data is not
  damaged, saves append to the file again. `reconstructed` tells of every file that is read from its object headers,
  also one that was opened again: check it before you save a signed file, and warn when it is true.
- A hybrid file whose cross-reference stream takes it past the row limit is read from its object headers as well,
  instead of without the objects of that stream.
- An encrypted file that is read from its object headers keeps the objects in its object streams. Before, they were
  looked for without the key, and read as null.

### craft-ipc, craft-control, craft-automation, craft-http-server, craft-agent, craft-suite-account: private files on macOS

- On macOS, the files that these crates make with mode `0600` and the folders that they make with mode `0700` do not
  keep the entries that the access control list of the folder above gives new files and folders: instance records,
  lock files, sockets and cached files, control and server token files, saved conversations and the files of an agent's
  run, and the account list. When a file or folder without a list can't be made, the call fails.
- On macOS, the runtime and cache folders of `craft-ipc` and the folder of the control token file lose an access control
  list that allows an account something or can't be read, also when the folder exists. That includes a folder that
  `CONTROL_DIR` or `CRAFT_LINK_CACHE_DIR` names. A list whose entries only refuse stays. When the list can't be removed,
  `craft-ipc` refuses the folder and `write_token_file` and `write_current_port` fail. Other folders that exist keep their list.
- On macOS and Linux, `write_token_file` and `write_current_port` make the folder private before they remove the existing
  file, so the file stays when that fails.
- New `craft_owner_only::remove_access_list_that_allows` on macOS removes the list of a file or folder when an entry
  allows an account something or the list can't be read. On a volume that keeps no lists, the file or folder stays as it is.
- On macOS, a token or cache file that exists loses its access control list when it is read: by the token functions of
  `craft-automation`, `load_or_create_token` of `craft-http-server`, `craft_control::agents::find_window` and
  `craft_ipc::cache::read_private`. When the list can't be removed, the call fails and the error gives the reason.
  The token stays the same, and an account that the list let read the file can still have it. After the file is deleted,
  `server_token` or `load_or_create_token` creates a new token on the next call for that file. Functions that only read
  a token file never generate one.
- `craft_ipc::cache::read_private` refuses the same names as `write_private` on all platforms.
- On macOS, these files also lose their access control list when they are read, if their mode lets only their owner use
  them: the control token file that `craft_control::auth::App::client_token` reads, the record of a live instance that
  `craft_ipc::Discovery::scan` lists, the saved conversations of `craft-agent`, and the account list, the list of keychain
  entries and an earlier session file of `craft-suite-account`. When the list can't be removed, `client_token` gives no
  token. The others are still read.
- New `craft_control::auth::App::try_client_token` is `client_token` with the reason when the token file is refused.
  `craft_control::client::Connection` puts that reason in the error of a call that the app refuses.
- On macOS and Windows, the recovery check for an agent connection detects changes to the token file's access list
  before republishing a missing or unreadable connection record, even if only the access list changed.
- New `craft_owner_only::remove_access_list_if_private` on macOS removes the list of a file whose mode lets only its
  owner use it.
- New `craft_http_server::TokenError::AccessList` for a token file whose access control list can't be removed.
- New `craft_owner_only::remove_access_list_opened_at` on macOS removes the list of a file by the path or link it was
  opened at.
- On macOS and Linux, `server_token` and `load_or_create_token` put the finished token file at its path in one step
  on volumes with hard links. Before, another process that started at the same time could read an empty file and fail.
  Without hard links, an empty file can be at the path before the token is complete.
  If the volume also refuses the rename, the file can hold part of the token while it is copied.
- `server_token` of `craft-automation` returns the error of a failed create, also when a file is at the path afterward. It
  reads the file there only when another process created it first.
- An app's agent link does not remove a token file that another process made while its own create failed, also when that
  file is still empty or can't be read yet. The link then tries again a minute later. A change of the settings ends that
  wait, also one made while a start is under way: if that start fails, the next one follows at once. So does a file that
  is gone and can't be made, also when it goes while the link reads it.
- New `craft_atomic::WriteOptions::write_new_no_follow` is `write_new` for a name where a symbolic link counts as an
  existing file.
- New `craft_owner_only::remove_access_list_of` on macOS removes the list of an open file or folder.
- New `craft_testkit::temp::share_new_entries` on macOS gives a test folder entries that new files in it get.

### craft-atomic, craft-platform, craft-owner-only: private files on macOS, and recovery copies on exFAT and FAT32

- On macOS, a file written with `NewFilePermissions::Private` or `private_replacement` does not keep the entries that
  the access control list of its folder gives new files. New private files and `private_replacement` use mode `0600`
  by default. A replacement with only `Private` keeps the existing Unix mode. Ordinary saves keep the folder entries.
  When a file without a list can't be made, the write fails. A `Private` save with `copy_when_refused` that would
  have to copy into the existing file fails when that file has a list. The file stays as it was.
- The new folders of the autosave recovery files, the saved font list, the ArtCraft generation records and
  `temp::TempDir` get no such entries on macOS either. A folder that exists keeps its list.
- `adopt_legacy_recovery` removes the access control list of the copies, sidecars and folder that it moves on macOS.
- `adopt_legacy_recovery` moves recovery copies into an existing folder on a volume without hard links (exFAT, FAT32,
  some network shares). Before, they stayed in the earlier folder and were not offered.
- New `craft_atomic::rename_new` and `rename_new_custom` rename a file and fail when the new name exists, also on a
  volume without hard links. exFAT and FAT32 on macOS have no single call for that: an empty file is created at the new
  name and checked right before the rename over it. What another program puts there between the check and the rename is
  lost.
- `adopt_legacy_recovery` keeps the recovery copy it chose when another program makes a file or folder of the same name
  during the move. That file or folder stays, within the limits of `craft_atomic::rename_new`. No files move through a
  symbolic link that was set aside.
- `adopt_legacy_recovery` leaves a recovery copy that an unfinished move set aside in the earlier folder when it can't
  be put back yet, and moves the other copies one by one. Before, the whole folder could move with that copy in it, and
  it was not offered again.
- `adopt_legacy_recovery` removes an empty file at the name of such a copy, whichever program made it, so that the copy
  can move. A file that changed less than a minute ago stays, because another program can be about to write to it. The
  copy then waits for a later launch. A copy that another program gives the name during the removal stays too.
- When another program writes a newer copy at the old name while `adopt_legacy_recovery` moves a recovery copy, and the
  move fails, the copy that was moving gets a free key, such as `<key>-1`, and both are offered. Before, it was offered
  only after the newer one was saved or discarded.
- The parts of a recovery copy that is still set aside stay in the earlier folder together, also when a copy with another
  extension has the same key, and when an earlier launch was cut short while it removed an empty file.
- `adopt_legacy_recovery` leaves a recovery copy in the earlier folder while the new folder has a copy of the same key
  with another extension, which would hide it. It moves no copies while it can't list one of the two folders.
- A recovery copy that a cut-short move left aside in the new folder is put back by a later launch, also when the
  earlier folder is gone by then. It gets a free key when a copy with another extension has its key.
- A recovery copy that has moved, but whose name in the move could not be removed, is not offered a second time. Neither
  is one that was copied to another volume by a move that was cut short, and its sidecar follows it. The name stays when
  the store would not offer the copy under its new one.
- When such a copy is in the new folder beside one with another extension, its sidecar moves there before the name goes.
  When the new folder has another sidecar of that key, the copy and its sidecar stay in the earlier folder. Before, the
  copy there was removed, and discarding the other one in the new folder deleted the last one. A copy set aside in the
  new folder stays when only the earlier folder has the same contents, and a sidecar set aside stays when only another
  key has the same one.
- The next launch after a cut-short move no longer reads the new folder again for each copy in it that has another key.
- The sidecar of a copy that was set aside gets its name back before the copy does, so the copy keeps its key beside one
  with another extension. A sidecar without its copy waits in the earlier folder while the new one has only another copy
  or an empty file of the same key.
- When the earlier folder was set aside with such a copy in it and another program made the folder again, the next launch
  offers the copy. It waits while a file in the new folder has its key.
- `RecoveryStore::leftovers` does not list an empty file without a readable sidecar.
- New in `craft_owner_only` on macOS: `has_access_list`, `remove_access_list`, `restrict_to_owner_where_kept`,
  `open_new_file_without_list`, `replace_if_listed`, `create_private_dir_where_kept` and
  `create_private_dir_all_where_kept`. The crate depends on `exacl` there.
- New `craft_atomic::AtomicFs::rename_exclusive`, with a default that reports `Unsupported`.

### craft-platform, craft-atomic, craft-owner-only: recovery copies from an earlier folder become private

- `adopt_legacy_recovery` takes the access of other users away from the copies and sidecars it moves, and from the
  folder when it moves as a whole. Before, a move on the same volume kept the access they had. When the access can't be
  changed, they are moved as private copies. On a Windows volume that keeps no access lists they stay ordinary files.
- `RecoveryStore::write` makes the copy and the sidecar private on Unix when they replace files that others could read.
- New `craft_atomic::WriteOptions::private_replacement` and `with_private_replacement`: a file that replaces an existing
  one does not get its mode, group or access ACL. Off by default.
- New `craft_owner_only::restrict_to_owner_where_kept` for an existing file or folder on Windows. It leaves one on a
  volume that keeps no access lists as it is.

### craft-atomic, craft-platform, craft-font-catalog, craft-artcraft-account: private files are private on Windows too

- `NewFilePermissions::Private` creates a file with an access list of the user and SYSTEM only on Windows. A replacement
  gets that list too, so settings, window placements and theme files that were readable through their folder's list are
  private after the next save. Files written without `Private` have the list of their folder, as before.
- The folders of the autosave recovery files, of the saved font list and of the ArtCraft generation records, and the
  missing folders above them, get such a list when they are created. A folder that exists keeps its list.
- Autosave recovery copies and their JSON sidecars are created with private permissions on Windows and Unix, even in
  an existing folder that other users can read. So are the copies made when an earlier recovery folder is moved to
  another volume.
- On a volume that keeps no access lists (FAT32, exFAT) these files and folders are ordinary ones, as before. On any
  other volume, a file or folder that does not get its list is removed and the call fails. An empty file that another
  program opened meanwhile without sharing deletion can't be removed; it stays, and the error says so.
- `craft_platform::owner_only` is now the crate `craft-owner-only`; its path in `craft-platform` is unchanged. New
  `open_new_private_file_where_kept`, `create_private_dir_where_kept` and `create_private_dir_all_where_kept` also work
  on a volume that keeps no access lists. Write a credential with the other functions, which fail there.
- On Windows, `WriteOptions::copy_when_refused` does not copy `Private` content into a file that exists: when its folder
  refuses the staging file or the rename, the save fails and the file stays as it was.
- New `craft_win32::security::create_shared_file_with_attributes` and `volume_keeps_access_lists`.

### craft-platform, craft-ipc, craft-win32: temporary, record, lock and cache files are private on Windows

- `temp::TempDir` and `TempFiles`, and the runtime folder, instance records, lock files and cache files of `craft-ipc`,
  are created with an access list of the user and SYSTEM only. A folder that exists is used as it is. On a volume that
  keeps no access lists (FAT32, exFAT), creating them fails.
- `craft_ipc::cache::read_private` refuses a file that other accounts can use on Windows, as it does on Unix.
- New `craft_platform::owner_only::open_new_private_file` and `sddl_of_file`, and
  `craft_win32::security::create_shared_file` and `delete_shared_file`.

### craft-design-lint: `file/private-mode` also checks macOS

- `test-lint` reports owner-only modes on macOS when neither the function nor any function it calls in the same
  file uses the right `craft_owner_only` helper. `open_new_file_without_list` and `replace_if_listed` cover new files.
  `create_private_dir*_where_kept` covers new folders. `remove_access_list*` and
  `restrict_to_owner_where_kept` cover new folders and existing files or folders.
- A comparison such as `meta.mode() & 0o077 == 0` also needs an existing-file helper on macOS. `has_access_list`
  counts too. All callers in the file can supply the check for a function with no `pub`, other than a method, one
  that an import gives another name, or one that the code keeps, returns or passes on. So does a comparison with more
  bits and an owner-only mode, such as `meta.mode() & 0o777 == 0o600`.
  The marker `// file/private-mode: allow(<reason>)` covers these findings.

### craft-design-lint: `file/private-mode` reports files that are private on Unix only

- `test-lint` reports `.mode(..)` with a mode for the owner alone, outside test code, when the function has no code for
  Windows that uses `owner_only`. `// file/private-mode: allow(<reason>)` accepts one finding, or every finding of a
  function when it stands above it.
- It also reads the values of associated constants. A module `owner_only` counts only as the one of `craft_platform`, or
  as one named from `crate`, `self` or `super`. An app that exports it from a module of its own imports it from
  `craft_platform` in the files that use it, or marks the finding.
- When a call can also mean a method that is there for some arguments of its type only, that method has to give an
  access list too.

### craft-pdf: a damaged encrypted PDF opens when its catalog is in an object stream

- A file that is read from its object headers and whose catalog is in an encrypted object stream now opens with its
  password, and asks for one when none is given. Before, it failed with "no document catalog found".
- A damaged encrypted file whose trailer names a missing catalog keeps its encryption: it asks for the password, and a
  save stays encrypted. Before, it opened without a password and its text was unreadable.
- When a catalog in an encrypted object stream belongs to a trailer whose `/Encrypt` is missing, is no dictionary or
  is another one, the document keeps the `/Encrypt` and `/ID` of the key that decoded the catalog.

### craft-font-manager: the Glyphs panel's font and style lists fill the panel

- The two lists share the panel's width on one line where both have room. In a narrower panel each takes a line of its
  own, as wide as the panel. They were at most as wide as a standard list before, with empty room beside them.

### craft-platform, craft-appkit, craft-cloud-local: a stale press starts no drag, and saved documents stay visible

- On macOS, `SystemDragSource` starts no drag when the button was released while the drag was made ready, also when it
  is down again by then. `craft_appkit::drag_out` has a new `PrimaryPress` for this and `begin_for_press`, which takes
  it. `begin` is deprecated.
- On Linux, when the settings portal connects again and gives a new caret time before the caret switch, an app that
  becomes active no longer publishes that time with the switch of the earlier connection.
- `craft-cloud-local`: a save on a network share that marks files hidden when their names start with a dot no longer
  hides the document.

### craft-ui-patterns: Save for Web puts its settings below the previews in a small window

- In a narrow window the settings column left the preview panes a strip too small to use, and the panes began below the
  dialog's buttons. When the dialog's body is narrower than 3.75 medium fields (by default 720 points, 900 in the
  comfortable density), the settings now go below the panes and the body scrolls as one. In a wider dialog they stay
  beside the panes.

### craft-font-store: a removal that was cut short is finished or undone

- When a process ended during a font removal, the family could stay listed without its files, or the files could stay in
  `.removing/` for good. The next call that locks the store now puts the files back while `manifest.json` still lists
  them, and deletes them once it doesn't. It replaces no file, and leaves what a failed removal kept for recovery.
- Removed files that can't be deleted yet stay in `.removing/`, not in `.staging/`, and the next call that locks the store
  tries again. Until then `manifest.json` names their folder in a new list, `removed`, so they don't go back into a family
  that was installed again.
- `FontStore::withdraw` gives `Error::Io` when it can't keep an agent's removal that was cut short from listing the
  family's references to system files again. The family's copies are gone then, and another call tries again. The error
  names the copies that stayed because they changed.

### craft-ui-contract: a web screen reader hears places in a set, orientation and sort order

- In the web build, an item of a list, a menu, a tab list or a radio group says its place in its set, and how many
  items the set has when that is known. A slider, a separator, a toolbar and the containers of such items say their
  orientation, and the header of the sorted column says how it is sorted. The levels of headings and tree rows are not
  written yet.
- A read-only component no longer offers a Click on its own node when it would refuse it, as it already did with Expand
  and Collapse. A row of a collection, a component with text and one with parts that take the focus keep it. Focus is
  offered as before.

### craft-theme-editor: a restore says when it cannot read the drafts

- `Drafts::restore` leaves a note for `Drafts::take_note` when the browser's storage cannot be listed, or when the
  record of a draft cannot be read. Before, those drafts were left out without a word. They stay for a later restore.
  A record that another window removed in the meantime is no failure and leaves no note.

### craft-ui-contract: page keys pass through a scrolling body whose content fits

- Page Up, Page Down, Home and End that a control does not use now reach the scrolling body around an inner one whose
  content fits its room. An inner body with content to scroll keeps the keys, also at its ends, and a layer's body never
  passes them on. A body that scrolls vertically counts its height, and one that scrolls only horizontally its width.

### craft-ui-contract, craft-ui-patterns: the newest of a scroll reset and a reveal places the body

- `reset_scroll` drops every request to scroll the body that was made before it: also one on its way through a scrolling
  body inside, a component's own `reveal`, and focus asked for in an earlier pass, which still moves the focus. A request
  made after the reset scrolls the body.
- In a Preferences window with `descriptions`, Tab goes from a row to its description when the line cuts it. Page Up,
  Page Down, Home and End scroll it, and the line keeps the text while it has the focus.

### craft-ui-contract: a rename that goes on after Shift+Enter reports its begin

- After a Shift+Enter commit the rename field stays open. The next change of the name now reports
  `CollectionEvent::Rename` with an `EditEvent::Begin`, once, with the gesture of the commit or cancel that follows. A
  name that `ListManager` refused at Shift+Enter keeps its message only until that change.

### craft-ui-contract: a long list in a dock's flyout fills the dock on an 8K screen

- Where nothing bounds its height, a list or grid that scrolls its own rows takes at most 4,096 points. In a taller
  window it now takes up to the window's height, at most 4,369 points. The flyout of a dock 4,320 points tall stopped
  short of the dock's height before.

### craft-design-lint: `test/wheel-focus` follows a click through another function or a closure

- A function of the file that only finds a control or a place, such as `fn spot(h: &Rig, label: &str) -> Pos2`, no longer
  counts as a reader of the field. A closure uses a label that its function takes as the function itself does, so one
  that only clicks the field is no reader either. Two wheels over the wrong field passed before.
- An offset from the place of a click counts as a read when another function computes it from the label.

### craft-psd: an app sets the decoded-byte, pixel and pattern limits

- The functions that decode a channel, the merged image, a layer, a mask or a filter-effects plane have a variant that
  ends in `_within` and takes the most decoded bytes, in place of `MAX_DECODED_BYTES`. The limit can be higher than the
  default, for example in proportion to the size of the file.
- `PsdFile::composite_f32_with_limits` and `layer_f32_with_limits` take a new `FloatLimits`: the pixels, the memory and
  the decoded bytes.
- `PatternBudget::with_limits` sets the decoded bytes of all patterns together, and how many of them may be in planes
  that are padded with zeros. New
  `parse_pat_file_with` and `asl::parse_with` take a budget. `MAX_PADDED_PATTERN_BYTES` is public.
- A plane over its limit is refused before its bytes are read from the source, and an uncompressed merged image left in
  the source reads only the bytes of its planes.
- `PsdFile::layer_f32_within` also counts a transparency channel without color channels and one row of the mask as
  floats, and no longer counts channels that it does not decode. `FilterEffectsItem::decoded_mask` returns `None` for a
  depth other than 1, 8, 16 and 32.
- The defaults and the functions that existed before keep their limits. The texts of these `PsdError::LimitExceeded`
  errors no longer name a constant.

### craft-memory, craft-dwg, craft-platform: the free memory is read on macOS and Windows

- New crate `craft-memory` (`craft` feature `memory`): `available()` is the physical memory that a program can still
  take, and `held()` is the memory that this process holds, on Linux, macOS and Windows.
- `craft_dwg::free_memory`, `LimitOptions::for_machine` and `LimitOptions::for_saving` read the free memory on macOS and
  Windows too. There, the DXF of a DWG was held to 1 GiB unless `CADCRAFT_MEMORY_GB` was set. Now it follows the memory,
  as on Linux: up to 8 GiB for opening, and without that cap for saving.
- `craft_platform::usage::sample` reads through `craft-memory`. On macOS, its `available` figure no longer counts the
  memory that other programs are using, so it is lower than before. On Windows, the free memory in it is no more than
  the memory that the process can still commit.

### craft-testkit: a test can measure the peak memory of a call

- New `craft_testkit::peak_memory` (Linux only). `isolated` runs one test again in a process of its own, and `growth`
  returns how many bytes a call raises the peak of the memory that process has allocated. The test binary installs
  `peak_memory::PeakAlloc`, which counts the bytes.

### craft-jxl: a compressed metadata box takes at most 25 MiB to read

- `decode` and `decode_with_color` reserve the output of a compressed Exif or XMP box once. A box that inflates past
  the 8 MiB budget used to take 40 MiB while its output grew, also when `max_tracked_bytes` was lower. It now takes
  the 16 MiB of the largest Brotli window and the 8 MiB budget.

### craft-affinity: an app sets every limit of a document

- `craft_affinity::Limits` has eleven new fields for limits that were fixed: the records and names of an archive's
  tables (`max_records`, `max_record_name_bytes`), the objects and values of a stream (`max_objects`, `max_values`), and
  the layers, curve nodes, characters, table cells, pressure points, work and layer names of a document (`max_layers`,
  `max_outline_nodes`, `max_chars`, `max_cells`, `max_pressure_points`, `max_work`, `max_layer_name_chars`). The defaults
  are the numbers that were fixed before. An app that opens larger documents raises them with the size of the file and
  the free memory.
- New `craft_affinity::stream::parse_within` parses an object stream within the limits it is given.
- The warning about a curve with too many nodes no longer names a number. A document whose layer names are cut by
  `max_layer_name_chars` now has a warning, and so does one with an embedded document that a limit kept from being read
  as editable content. Text that a character limit cuts no longer has a second warning about invalid attribute ranges.
- **Breaking:** code that names every field of `Limits` adds `..Limits::default()`.

### craft-font-store: a WOFF2 font just under 128 MiB opens when its glyph offsets are short

- `decode_woff2` opens a font whose rebuilt form is at most 128 MiB also when its glyph data has short offsets and is
  larger than 128 KiB with each glyph at a four-byte boundary. Such a font is rebuilt with long offsets first, and was
  refused when those took it past 128 MiB. The limit itself stays the same.

### craft-font-store, craft-metadata: Brotli's large-window extension is refused

- `decode_woff2` and `decode_woff2_bounded` refuse a font whose table data uses Brotli's large-window extension, and
  `craft-metadata` leaves out a compressed metadata box of a JPEG XL file that uses it. This applies to every window
  size the extension declares. Standard Brotli windows, which go up to 16 MiB, are read as before.

### vendor/usvg: the copies of a definition count toward the element limit

- `usvg::Options::max_elements` is also the most elements that are converted. The content of a pattern, clip path, mask,
  filter or marker counts each time it is converted or copied for a shape or a viewport. A drawing with more gives
  `Error::ElementsLimitReached`. Before, only the elements of the drawing counted, and a small file could ask for any
  amount of memory. A drawing with more than 1,000,000 elements in its copies was read before. To read one, set a higher
  `max_elements`.

### vendor/usvg: an app sets how many elements a drawing may have

- The copy of usvg has a new option, `usvg::Options::max_elements`: the most elements a drawing may have, those that
  `use` elements copy included. The default is 1,000,000, the number that was fixed before. An app that opens larger
  drawings sets a higher number after it has checked the size of the drawing and the free memory.
- Code that names every field of `usvg::Options` adds `..Default::default()`.

### craft-pathops: `try_normalize_in_parts` resolves a path past the limit on overlapping segments

- `try_normalize_in_parts` takes what `try_normalize` takes. A non-zero path that `try_normalize` refuses with
  `TooComplex`, such as 1,000 copies of one shape, is united a few contours at a time, when those sweeps together stay
  within the limit, and so do the pairs of a curve of the result and a curve of the path whose bounds overlap.
  `try_normalize` still refuses such a path.

### craft-ui: an app sets the look of the rules in a bar and a tool rail

- `Bar::rules` sets the look of the dividers between a bar's groups, and `ToolRail::rules` the look of the rule above a
  rail's footer. Both take a `contract::PanelRules`. The lines stand out from the bar's own surface and do not glow:
  `AccentGlow` gives them the line of `Accent`. Without the setting, bars and rails keep the theme's divider. Menus and
  popovers opened from a bar, a bar over a picture and the high contrast setting keep it too.
- `style::bar_rule_look` gives the same line for a component of an app.

### craft-pathops: a path of many copies of one shape is normalized in parts

- `normalize`, `try_normalize` and the unions unite neighboring contours of a non-zero path first, and then those
  unions with each other, when many segments overlap, no contour cancels another, and that saves at least half of the
  overlapping pairs. Before, one sweep found every crossing of all the contours, and the time grew with the square of
  the number of copies. The limit on overlapping segments (`TooComplex`) is the same.

### craft-pages: a double-click on a name in `PageList` renames every picked row

- A double-click on a name in the list opens the name field; before, only F2 and the app's Rename opened it. A
  double-click beside the name still reports `PageListEvent::Activate`.
- With several rows picked, the first click of a double-click picks the clicked row alone. When the second click opens
  the name field, the list picks the earlier rows again and reports it as `PageListEvent::Selection`, so the field
  opens empty and the name goes to all of them. A single click still picks the row alone.
- `PageListEvent::Rename` has a new field, `rows`: the rows that were picked when the name field opened. An app names
  these rows, also when a click elsewhere ended the rename and changed the pick. `PageListEvent::rename_several` builds
  the event for several rows.

### craft-design-lint: `root/unchecked` reports commands that run as root without a reason

- Outside test code, `test-lint` reports each place that starts a command as root: `run_as_root`, a call of `pkexec()`
  and the names `pkexec`, `sudo`, `doas` and `run0`. A `// root/unchecked: allow(<reason>)` marker says why no file that
  the command takes can change after its checksum was checked.

### craft-control-protocol, craft-control, craft-win32: closing a connection on Windows ends its waiting reads and writes

- On Windows, a connection that a server closed for a newer one, or because it stopped, kept its thread until its read
  or write reached its time limit. While enough of them waited, new connections were refused. They now end at once, as
  on macOS and Linux.
- New `craft_control_protocol::connections::close_tcp` closes a TCP connection that other threads read or write.
  `Connections::admit_tcp` and the control server use it. New `craft_win32::socket::cancel_io` cancels the reads and
  writes that wait on a socket.

### craft-design-lint: `http/logged-credential` reports credentials sent without a question about the log

- `craft-design-lint test-lint` reports a header, form field or query parameter that holds a credential in a request of
  `ureq`, when the function that adds it does not call `craft_http_log::records_bytes()`. A credential in a query needs
  `records_addresses()` too. A call in a helper in the same file counts if the helper adds no credentials. Calls in
  every caller of a private function in the same file also count.

### craft-cloud-ui: every signature request has its own random number

- The idempotency key of a request that the e-sign dialog sends holds a number from the system or, on the web, from
  Web Crypto. Before, a web app started from the same number on every page load, so a request could repeat the key of
  an earlier one, and a provider that follows the contract then returns the earlier envelope. A retry of an unchanged
  request keeps its key.
- When there is no random number, the dialog sends nothing and shows a message. An app with translated labels sets its
  own text with the new `EsignDialog::no_random_number_label`.

### craft-suite-account, craft-web-host: ids and link tokens come from the system's random numbers

- The id of a portable folder's keychain entries and the token of a second window's link are random numbers alone. When
  there are none, the sign-in returns `Error::Io` and `PopupOpener::open` returns `LinkError::Failed`. Folders that
  have an id keep it.

### craft-design-lint: `random/source` reports random values that another run can have too

- Outside test code, `test-lint` reports the time or the process id in a value named as a key, a salt, a token, a seed
  or an id, `RandomState::new()` and `RandomState::default()`, and random numbers from `getrandom` whose error is
  dropped. A `// random/source: allow(<reason>)` marker exempts a line or a whole function.

### craft-testkit, craft-design-lint: servers keep places for connections that have not signed in

- New `craft_testkit::waiting::fill_waiting_places` tests a local server whose clients sign in with a token. It fills
  the places for new connections with silent ones and checks that a client with the token is still served.
- `test-lint` has the new rule `server/waiting-places`. Outside test code it reports a `for` loop over
  `listener.incoming()` that gives its connections no place of `craft_control_protocol::connections::Connections`.
  A `// server/waiting-places: allow(<reason>)` marker exempts a loop. A place without a name, as in
  `Ok(_) => log(&stream)`, does not count when the connection is served after that code.

### craft-ui-contract: keys sent to a dimmed or read-only field no longer hide its tooltip

- A key pressed in a focused field that takes no text opened a typing run, although the text stayed as it was. The run
  hid the field's tooltip, which can say why the field is dimmed. Such a field now opens no typing run. Typing into a
  field that takes text still hides its tooltip.

### craft-pathops: large curves keep every piece of their outline in the planar map

- When Live Paint, Shape Builder and the gap search test whether a point lies on a curve, the accuracy of the nearest point
  now follows the curve's size and the distance tested. On curves of about 16,000 pt and longer the distance could be off by
  more than the map allows. A closed curve could then lose a piece of its outline, and the areas it divides came out as one.

### craft-pathops: the faces of a deep stack are found in less time

- `regions`, `regions_within`, `regions_woven`, `merge_regions` and the Pathfinder operations that split a stack into faces
  list the shapes over each face once for each side of an edge. Before, every pass over the edges listed them again, and a
  stack of many overlapping shapes takes many passes. The faces do not change.
- The copy of linesweeper has two new functions, `Topology::map_sides` and `Topology::contours_by_side`.

### craft-jxl, craft-raw, craft-image-codecs: more JPEG XL buffers count toward the memory limit

- `vendor/jxl-color`, `vendor/jxl-frame`, `vendor/jxl-render` and `vendor/jxl-oxide` are copies of the crates of
  jxl-oxide 0.12.6. They count the ICC profile, the splines, the patches and the noise lists of a file toward the
  allocation limit the caller sets. A file whose buffers do not fit returns an error.
- In `craft-jxl`, a buffer that does not fit in `DecodeLimits::max_tracked_bytes` returns `Error::LimitExceeded`. It
  returned `Error::Malformed`. This includes a buffer of a reference frame that several frames read.
- Each spline control point coordinate must be less than 2^23 in magnitude. A curve allows at most
  `floor(2 × length) + 16` samples.
- An ICC tag count or tag range that does not fit in 32 bits marks the profile as malformed. It could previously
  cause a panic. The renderer substitutes sRGB or gray sRGB for a malformed embedded profile.
- To get these changes, a workspace that takes craft-libs from git adds the four `[patch.crates-io]` entries in
  `vendor/README.craft-jxl.md`.

### craft-cdr: the setting for the fills of open curves is read

- New `Drawing::open_curves_filled` says whether a `.cdr` drawing shows the fills of its open curves. It is `None` for a
  file without the setting. An open curve keeps its fill in `Shape::fill`, so an app that draws every fill checks the
  setting to show such a curve as its file does.
- `write` writes the setting for a drawing that has it. A `.cmx` file does not hold it, so `write_cmx` sets
  `Written::left_out` for a filled open curve of a drawing that does not show such fills.
- Code that builds a `Drawing` field by field adds `open_curves_filled`, with `None` to write the same file as before.

### craft-ai, craft-publish, craft-update, craft-platform: access tokens stay out of a trace log

- The HTTP client writes whole requests to the log at trace level. While the app's log records them,
  `OpenAiCompat` sends no request with a token or with a user name or password in the endpoint and returns
  `AiError::Http`, `Http::get_api` sends no request with the GitHub token and returns an error, and `UreqTransport`
  sends nothing. An upload, a token exchange or a token refresh then ends at once with the new
  `PublishError::LogRecordsRequests`.
- `craft_platform::logs::Filter` holds the targets `ureq_proto::util` and `ureq::util` at `debug` or lower. This also
  covers a filter that names them, such as `RUST_LOG=ureq=trace`. An app that installs `craft_platform::logs` needs no
  change.
- An app with a logger of its own caps the level of each target with `level_for` of the new crate `craft-http-log`
  (feature `http-log` of `craft`), because a level raised during a request is not seen before the next one.

### craft-control: an app started by its CLI gets the environment variables the app names

- New `agents::launcher_with_env` is `agents::launcher` with a list of variable names. The started app gets the CLI's
  value of each one that is set. An app whose settings folder can be moved by a variable passes that variable's name.
  When the CLI runs with such a variable, it must pass the value to an app started through the host of a Flatpak or by
  Explorer. If the CLI does not pass the value, the app uses the settings folder it would use without the variable
  (the default or a portable folder). The CLI waits for a connection file in the folder the variable names until it
  times out.
- The value of a folder variable has to be an absolute path, and in a Flatpak a folder that the sandboxes of the CLI and
  the app both see there.
- In a Flatpak the values are command-line arguments, which other programs of the user can read, so do not name a
  variable that holds a secret.
- On Windows the CLI starts the app directly when a named variable is set, because Explorer does not pass it on. A client
  that ends the CLI's process tree then ends the app too. Under a Microsoft Store client the app runs in the client's
  container, where Windows keeps new files under `%APPDATA%` in the client's package.
- `agents::launcher` itself is unchanged.

### craft-cfb, craft-aaf: long embedded audio is copied in small parts without repeated work

- `CompoundFile::copy_stream_range` followed the stream's sector chain from the start for every range, and
  `aaf::preview::Preview::copy_pcm` uses it. A long recording copied in small parts took time that grew with the square
  of its length. The followed part of each chain is now remembered.

### craft-ui-contract: a disabled command leaves its key to an enabled command around it

- A focused control that leaves a key to the commands around it, such as an arrow or Tab, asked only about the nearest
  command. When that one was disabled, the control took the key, and an enabled command of a panel further out did not
  run. `commands::binds_scoped` now passes over disabled commands, as the shortcuts themselves do.
- In the first frame after the focus went into or out of a modeless dialog, a control leaves a key only to a command that
  runs from there. Before, it went by the place the focus had before, and the press could do nothing.

### craft-aaf: OMF 2.0 files that other programs wrote open

- `omf::read` and `omf::bento::Container::open` read version 2 Bento containers, big-endian and little-endian. They used
  to read only the layout that this crate writes, so an OMF 2.0 file from another program ended in an error.
- A reference is looked up in the list that its value names with a ReferenceListID entry. The new
  `Container::resolver` does this for one property of an object. `Container::resolve` still looks only in the list that
  an object has for all its values, where `Writer` puts it. `omf::read` leaves out a reference that is not in the list
  its value names, or whose object is not in the file, and reports a warning. In a sequence, the rest from that component on is a gap.
- `omf::read` reports a warning when it skips embedded audio that is over 16 MiB or outside the file.
- `omf::read` takes embedded audio from `OMFI:WAVE:AudioData` and `OMFI:AIFC:AudioData`, the names that other programs
  use, as well as from the names that this crate writes. A name in the file ends at its first NUL.
- `omf::read` reads up to 4,000,000 effect slots and gain points of a document and reports a warning when there are more.
  A small file that names one long effect from many places could take very much time and memory.
- The gap that stands for the rest of a sequence is never longer than the time limit of other items. `omf::read` reports a
  warning when it cuts the gap to that limit.
- The error for an unsupported container version, such as a little-endian OMF 1.0 file, shows the label's version bytes.
- Files that this crate wrote read as before, and what it writes is unchanged.

### craft-aaf: an OMF file's reference lists are each read once

- `omf::bento::Container::open` reads the reference list of every object, and `resolve` looks keys up in it. `resolve`
  used to copy the object's whole list for every key, so the time to import an object grew with the square of its
  references.
- `Container::open` and `omf::read` refuse a file whose reference lists add up to more than the length of the file plus
  16 MiB. A list outside the file is skipped and does not count. Only lists that repeat file bytes, within one list or
  across lists, can exceed that limit.
- A single reference list of more than 16 MiB is read when it fits that limit. Its keys used to be taken as object ids.

### craft-aaf: importing many clips of one source takes less time

- `aaf::read` reads the markers of a master mob once for each source. It used to read them again for every clip of that
  source, so the time to import a file grew with the number of clips times the number of markers.
- `omf::read` keeps the slots of the mobs that clips refer to, up to 1,048,576 slots. It used to read a mob's slot list
  again for every clip. It looks up the timecode of a tape once for all sources on that tape.
- `omf::read` reads up to 4,000,000 slots for the clips of a document. When it would need more, it reports a warning, and
  a clip can become a gap or lose its source timecode.

### craft-draw: the stroke editor's dash and gap fields have tooltips

- Each dash and gap field of `StrokeEditor` has a tooltip that says which dash or gap of the pattern it sets. While the
  pattern has an odd number of lengths, a second line says how it repeats and which gap is blank. The tooltip is also the
  field's accessible description. Four new `StrokeWords` hold the English text.
- A pattern of 9, 15, 21 or 27 lengths shows the blank gap after its last dash in a further row.

### craft-plugin-ui: the panels of plug-ins, and the question before one is installed

- New crate. `PanelState` takes the list of items a plug-in answers with as JSON, checks its sliders and keeps the values
  of its fields. With the `ui` feature, `PluginPanel` draws the items with the framework's components and reports clicks,
  changes and the file item that was clicked.
- `InstallPrompt` (`ui` feature) asks before a plug-in is installed. Its OK waits half a second, and an automation client
  cannot press it. The texts of the plug-in's manifest show their hidden characters.
- The `craft` facade has it as `craft::plugin_ui` with the feature `plugin-ui`.

### craft-color-ui: the Color panel's default button shows the default fill over the default stroke

- In the `FillStroke` layout of `ColorPanel`, the glyph of the default button is a white square over a black one. It was
  black over white.
- `ColorPanel::default_colors` sets the two colors, the fill first. `None` draws a No Color mark.

### craft-ui: a `Select` can say what its pick is for

- `Select::edit_target` takes a key for the object the pick is for, as `ComboBox::edit_target` does. When the key
  changes, the open list closes and the entry the keys or the wheel previewed is not committed to the new object. The
  field keeps its focus. Without a key nothing changes.
- `Cx::drop_edit` does this for a component of an app's own: it cancels the running edit, blocks the rest of the wheel
  gesture and reads the binding again.

### craft-ui: a mixed slider shows no thumb

- A mixed `Slider`, `SliderField`, or `ThumbnailSlider` shows the track without a thumb. The track follows its
  configured press policy.
- A keyed mixed `Slider` has no `<key>.thumb` node. A script uses `<key>.track` until the `<key>.thumb` node appears.
- `Slider` does not declare its `Slider::THUMB` part while the value is mixed. Read it with `Pointer::part_if_declared`.
- The popup slider of a `NumberField` shows a bare track for a mixed value, a blank, a name, or a non-finite number.
  The first arrow step, wheel step or fine drag counts from the middle of the range given to `popup_slider`,
  clamped to the field's range.
- With `popup_slider_escape_undoes_step`, Escape after the first step from a mixed value keeps that step. It wrote the
  middle of the range before. Escape during a drag still puts the mixed value back. Escape after a step from a blank,
  a name, or a non-finite number restores that value.

### craft-cutout: transparent pixels, and the traced shapes at another size

- `trace_covered` extends shapes into transparent pixels, which count for no shape's color, area, or shared borders.
- `Traced::scaled` gives the shapes traced on a small copy of a picture at the full picture's size, with sharp edges. An
  app that traces at a fixed resolution draws the same shapes at every resolution.

### craft-image-codecs: listing a TIFF with many directories takes memory in proportion to the file

- `tiff_info` copies at most as many ExtraSamples values as the file has bytes, plus 4,194,304. A page whose values do
  not fit in what is left of that limit is still listed, with an empty `extra_samples`, and `complete` is `false`.
  Thousands of directories can point at one array of 65,535 values, so listing a file of a few hundred kilobytes used to
  take gigabytes.
- `decode`, `decode_tiff_page`, `TiffBands`, `probe_size`, `inspect_raster` and `has_unretained_source_data` no longer
  copy the ExtraSamples of every page. `probe_size`, `inspect_raster` and `tiff_orientation` list no page after the one
  they need.
- `tiff_default_page` gives the index and directory offset of a file's default page without listing the pages after it.
  `tiff_directory_resolution` reads the resolution of the directory at an offset, in pixels per inch.

### craft-ui-contract, craft-window: focus and window order of windows that run their own passes

- On Windows a palette that is shown again no longer gives the focus back to the window that had it when another window
  has taken the focus since the palette's last pass. The new `WindowSystem::window_focused` asks the system, and
  `FakeSystem::set_window_focused` sets the answer in a test. Other platforms do not tell.
- A deferred window that takes the focus and in the same pass sends itself to the bottom and back, or raises another
  window, is listed behind that window. The main window's next pass listed it in front.
- A size limit counts at the scale it was sent at, as the backend keeps it in pixels. After a change of the interface
  zoom, a window that the app sized past the limit no longer counts as resized by the user. Nor does one that comes to a
  size or a corner the app sent right after the change.
- A deferred window under a modal that loses and regains the focus between two of its passes hands it to the modal's
  window again. A window system of an app's own needs no change.

### craft-design-lint: `test/wheel-focus` knows which fixture a test reads, and `test/system-unwrap` is new

- `test/wheel-focus` no longer takes a read of another fixture for a check of the wheel when the read goes through a local
  for a control, when a function takes both fixtures, or when the test or the function builds the other fixture and only
  reads it.
- `test-lint` reports an `unwrap`, `expect` or `panic!` under a `cfg` such as `#[cfg(all(test, unix))]`, which clippy
  refuses on that system alone. Write `#[cfg(test)]` and `#[cfg(unix)]` as two attributes.

### craft-automation, craft-control, craft-agent, craft-ipc: a client with the token connects while others that never sign in stay open

- The control servers, the agent's tool endpoint and the app link count signed-in clients and connections that have not
  signed in yet apart. When every place for the latter is taken, a new connection closes the one that has waited
  longest. It is refused only while as many closed connections have not ended yet. Before, connections that never sent
  the token could take every place, and a client with the token was refused until they ran into the sign-in deadline.
  The agent's endpoint had no such deadline and kept a silent connection for 15 minutes; a connection to it now has 10
  seconds to start the request that shows the token.
- `MAX_CONNECTIONS` in each crate now limits signed-in clients. Beside them, 16 connections may wait to sign in, or 4 in
  craft-ipc (`Limits::max_unauthenticated`), where they were part of the 16 before.
- craft-ipc's client returns `LinkError::Busy` when the server has no free slot for it. It returned `LinkError::Auth`, as
  for a wrong token.
- craft-automation releases held input when the last authenticated client leaves, also while a connection that never
  authenticated is still open.
- craft-control-protocol has the new module `connections` with `Connections`, `Seat`, `Refused` and `discard_received`,
  for a server that accepts connections itself.

### craft-control: an app's CLI starts the closed app from inside a Flatpak

- `agents::launcher` starts the app through `flatpak-spawn --host flatpak run` when the app file is beside the CLI in a
  Flatpak's `/app`, using the CLI's architecture and branch. It names the user's or the system's installation when the
  CLI runs from its usual folder. For another installation, Flatpak looks for the app. If it finds a different copy
  than the CLI's in any of these cases, the call returns an error asking the caller to open the app by hand. An agent's
  call used to fail with "this install can't start it from here".
- The package needs `--talk-name=org.freedesktop.Flatpak`, which the shared updater needs too. Without it, without
  `flatpak-spawn`, or when the host doesn't have the app, the call's error gives the reason.
  The CLI and app run in separate sandboxes, so the package also needs `--share=network` for the CLI to reach the app's
  loopback port.
- A CLI on the host that inherited `FLATPAK_ID` from the program that started it now starts the app beside it.
  It used to start nothing.

### craft-cdr: drawings are read from disk in ranges

- `read_from`, `read_with_blends_from`, `read_with_effects_from` and `read_cmx_from` read a file through the new trait
  `ReadAt`, which hands over the ranges it is asked for. They give the same drawing as `read`, `read_with_blends`,
  `read_with_effects` and `read_cmx` give for the whole file in memory. The preview and other large parts that the drawing
  does not need are left out, except the bytes of them within 16 KiB of a part that is needed or in the last 64 KiB of a
  zipped drawing. A package member that the drawing needs is read whole. A `.cmx` page is read whole, including its images.
  Version 1 and 2 files are read whole. Damaged RIFF or `.cmx` files with overlapping chunks may also be read whole.
- `is_cdr_from` recognizes a drawing the same way. The directory of a zipped drawing is at the end of the file, so the first
  bytes of one are not enough for `is_cdr`.
- `ReadError` tells an error of the source from a file that is not a drawing the crate reads.

### craft-dwg: the worker takes drawings of more than 8 GiB, and its time follows the size

- A request to the worker is sent in parts of at most 8 GiB, as many as the input takes. Before, an input of more than
  8 GiB was refused, whatever limits the caller set.
- On 64-bit builds, `LimitOptions::for_saving` follows the memory budget past the old 8 GiB cap. On 32-bit builds,
  it keeps the 1 GiB default. Opening keeps the 8 GiB cap.
- The worker may run for 30 minutes for each 512 MiB of DWG it reads, or for each 8 GiB of DXF it writes as DWG. The
  30 minutes were for a whole file before.
- A written DWG still takes at most 2 GiB. The error of a larger one names that limit.
- The error identifies an allocation failure when the worker reports one. If the system stops the worker with SIGKILL,
  the error says memory may have run out.
- The worker's messages have a new version. An app that starts another program as its worker needs both built from the
  same craft-dwg.

### craft-dxf and craft-dwg: large drawings are read in parts

- New `craft_dxf::parts::PartReader` reads a DXF file, ASCII or binary, from any source that can seek. It returns the
  header, classes, tables and objects first, then the blocks and then the entities in batches, so the whole tag list is
  never in memory. `PartOptions` sets the size of a batch and the most one part may take. The file as a whole has no
  limit. A closure is told the progress and can cancel the read.
- New `craft_dwg::decode_to` reads a DWG from a `Read + Seek + Send` source and writes its DXF to a writer as
  the worker makes it. Neither process holds the DXF, so `StreamLimits` allows 8 GiB of it, where `decode` stops at 1 GiB
  by default. It reports progress, and canceling it stops the worker. `decode` and its limits do not change.
- The worker's messages have a new version. An app that starts another program as its worker needs both built from the
  same craft-dwg.

### craft-affinity and craft-doc: files are read by ranges

- `craft_affinity::read_from`, `preview_from` and `container::Archive::open_from` read an Affinity file from a
  `craft_media::ByteSource`: the header, the tables and the entries the document uses, not the whole file.
  `preview_from` returns the new `OwnedPreview`.
- `craft_doc::PcraftBundle` opens a `.pcraft` bundle from a `ByteSource` once and reads its document, previews, layers
  and color profile from it. Entries that are not asked for are not read, except bytes of them in about the last 64 KiB
  of a file that ends with a ZIP comment, and near the entries' headers when the ZIP central directory is missing or
  damaged.
- A source that can't be read gives the new `craft_affinity::Error::Io` or `craft_doc::Error::Read`. **Breaking:**
  `craft_affinity::Error` is not `#[non_exhaustive]`, so a `match` that lists its variants needs an arm for `Io`.
- The functions that take bytes read as before. Compressed entries are decoded as they are read.

### craft-ui-panels: dialog buttons keep their size when the footer shows a message

- The buttons of a dialog keep their size when a message appears in the footer. After a refused Apply in the
  preferences window, OK, Cancel and Apply were not painted and took no clicks.

### craft-ui-contract: the window under a point after a user move that follows a raise or a sent size

- A focused window shown inside a deferred window's pass is listed in front of a window raised over it as soon as the
  user moves or resizes it. A move right after the raise left it listed behind.
- A size that the app sent a window still counts as the app's when it arrives up to half a second after the user began to
  move the window without resizing it. So does a corner after the user began to resize the window from an edge that
  leaves its corner in place. A window raised in between stays in front.
- A size limit sent while an earlier size is on its way also counts as the app's when it resizes the window from the size
  it has. The earlier size then has half a second more to arrive, also when the limit resizes the window by less than
  half a unit.
- An app that sends a window the same place in every frame no longer keeps a size it sent before on its way, so a
  resize by the user to that size puts the window in front.
- A corner and a size sent together can arrive one after the other when one of them is a unit from the window's own. The
  second no longer counts as the user's.
- Small steps by which the user moves a window add up also while a size the app sent arrives or is given up. Apps change
  nothing.

### craft-ipc: looking for running and installed apps never waits for a named pipe

- On Unix, a named pipe in place of an instance record made `Discovery::scan` and `Discovery::publish` wait until another
  program opened it. They remove it now without reading it, once they hold the instance's lock.
- A named pipe in place of the launcher's `installed.json` is skipped when an app looks for another one to start.
- An instance record or an `installed.json` of more than 4 MiB is not read. `Discovery::publish` returns
  `LinkError::Invalid` for such a record.

### craft-update: a named pipe in place of one of its files is not waited for

- `Manifest::load`, `Pins::load` and `GitHubSource::new` read only a regular file, on Unix without waiting for a named
  pipe, and up to a size: 64 MiB for the manifest and the saved release answers, 1 MiB for the version choices. Anything
  else reads as a missing file does, with a warning in the log. `Manifest::save` and `Pins::save` return an error for
  more than that and keep the file that is there.
- The record of the last self-update (4 KiB) and the menu entries on Linux and FreeBSD (1 MiB) are read the same way.
- `sha256_file` returns an error for anything but a regular file.

### craft-mesh-ops: additional UV layouts, welded normals, quad tangents and free camera rotation

- `Mesh::extra_uvs` holds the UV layouts after the first one. `append`, `subdivided`, `try_flat_normals`,
  `compute_tangents_split` and `unwrap::auto_unwrap` carry them along. `uv_set_count` counts the layouts, and
  `remapped_extra_uvs` copies them for vertices a caller duplicates.
- `Mesh`, `OrbitCamera` and `UvGBuffer` have new public fields. A `Mesh` or `OrbitCamera` written as a literal needs them
  or `..Default::default()`; a `UvGBuffer` literal needs `shared_surfaces`.
- `Mesh::smooth_normals` and `compute_smooth_normals` smooth over UV and material seams and keep the two sides of a card
  apart.
- `Mesh::compute_tangents` and `compute_tangents_split` give MikkTSpace a quad marked in `diagonals` as one face with four
  corners. The tangents of a mesh with marked quads, the built-in ones included, change slightly.
- `Mesh::missing_seam_edges`, `uv_density`, `bounds_of_material` and `same_paint_geometry` are new.
- `Mesh::validate`, `from_parts`, `map_material_uvs` and `try_flat_normals` return an error for a UV beyond `MAX_UV` (1e6).
  `unwrap::auto_unwrap` returns one for a UV beyond it in an additional layout, and replaces the first layout whatever it
  holds. `from_parts` returns an error for a normal that is not finite, also when it replaces the array.
- `OrbitCamera` ignores angles, turns and zoom amounts that are not finite, and `project` returns no coordinate that is
  not finite.
- `OrbitCamera` has free rotation: `set_free`, `set_angles`, `up` and the fields `free` and `orient`, which a stored camera
  can lack. `OrbitCamera::project_with_view_projection` projects points with a matrix the caller keeps.
- `UvGBuffer::shared_surfaces` tells whether a texel belongs to more than one surface. `UvGBuffer::new` takes less time per
  texel inside a triangle and skips the texels of a row outside it.

### craft-mesh-ops: the check before MikkTSpace takes less exact arithmetic

- `Mesh::compute_tangents` and `compute_tangents_split` check each triangle before MikkTSpace gets it. That check computes
  the exact UV gradients only where rounding could change a direction. An ordinary triangle takes no exact sum there. The
  tangents are the same.

### craft-mesh-ops: best-effort extrusion, and shapes without tangents

- `outline::extrude_best_effort` and `outline::extrude_surfaces_best_effort` build a mesh from outlines that
  `outline::extrude` rejects: contours that cross, touch or repeat points, and bevels too wide for the outline, such as
  those of small text. `triangulate::triangulate_best_effort` does the same for one polygon. Where the strict functions
  succeed, the result is the same. The limits on points, contours and output size and the checks for finite values still
  apply. Past the work limit, caps become fans of triangles instead of an error.
- `outline::group_contours_best_effort` groups overlapping contours by the first point of each, and groups many
  overlapping contours that take `outline::group_largest_contours` past the work limit.
- `primitives::try_shape_with` takes `primitives::ShapeOptions`: `without_tangents` skips the tangents, which take most of
  the time of a shape, and `allow_degenerate` accepts sizes of 0 and a torus tube as wide as its radius or wider.

### craft-atomic: opening a lock file never waits

- On Unix, a named pipe in place of a lock file no longer holds up the app. craft-artcraft-account waited for one when it
  looked whether a picture is being worked on. craft-ipc and craft-platform checked the type before the open, so a pipe
  put there in between made them wait.
- New `craft_atomic::open_existing_lock_file` opens a lock file that is there, without creating it, and refuses anything
  but a file. The three crates look at a lock with it.
- `open_lock_file` and `open_lock_file_with` open without waiting on every Unix system. On those other than Apple's,
  Linux, Android and FreeBSD they checked the name first and could wait.
- New `craft_atomic::is_named_by` says whether a name still leads to an open lock file.
- craft-ipc: `Discovery::scan` deletes the files of an instance only while it holds that instance's lock. It could delete
  the record and the socket of an instance that started at that moment. `Server` takes the lock before it binds its
  socket, and `Discovery::publish` tries a held lock again for a moment before it returns `Busy`.
- craft-platform: `RecoveryStore::open` takes another lock file when a second run removed its new one. The second run
  later offered the copies of the running one as leftovers.
- craft-platform: the log of a side-by-side instance stays when its lock file cannot be opened for lack of permission.

### craft-draw: a flat transform box keeps its mirrored side when the app turns it, and opens after an undo

- `TransformFields` keeps a negative W or H on its own side when the app turns a box left at a W or H of 0 past a quarter
  turn. A box mirrored in W could read as mirrored in H, with the angle half a turn off.
- An app that keeps only `state` and `skew_v` can move, turn or scale a flat box, show another box, and then undo back to
  the flat one: a new W or H opens it there. The fields used to forget where the app had moved it. An app that keeps the
  whole `TransformRow` had this already.
- `TransformSession::parts` reads a box left at a W or H of 0 as the fields show it. After a turn past a quarter turn, it
  could give the other side as mirrored, with the angle half a turn off.

### craft-metafile: CGM text is drawn for orientation vectors of any length in any extent

- `parse_cgm` draws text whose CHARACTER ORIENTATION vectors have a length in points that is too large or too small for
  a number. The text was dropped and counted as damaged, though its width was in range.
- Text whose characters have a width that rounds to 0 is dropped and counted in `damaged_elements`, as text wider than
  the largest number is. It was kept with a transform that drew nothing.

### craft-material-nodes: function graphs of procedural materials

- New crate that compiles and evaluates the function graphs of a `craft-material-document` material on the CPU, and
  samples and resizes the images they read. Moved from MaterialCraft with its tests.

### craft-pathops: filled areas past the edge limit are given up sooner

- Shape Builder and Divide check the edge limit of the filled areas right after the sweep. They gathered the points of
  all the pieces first, only to drop them. Results are the same.

### craft-cdr: a warning for columns in text of version 16 and later

- Paragraph text of version 16 and later whose frame has several columns or a vertical alignment gives
  `Warning::UnsupportedObjects`. It opened as one column from the top without a warning, and still opens that way.
- New `synth::txsm16_framed` writes a test drawing's text with the members of the frame's own style.

### craft-material-document: a shared model for procedural materials

- New crate with the packages, graphs, nodes, connections, exposed inputs and typed parameters of a procedural material,
  moved from MaterialCraft with its tests. It reads no files and evaluates no graphs.
- Graphs keep their per-axis pixel size and its inheritance mode. Older documents inherit the parent scale unchanged.
  Code constructing or matching `GraphData` exhaustively needs the new `pixel_size` and `pixel_size_mode` fields.
  `Graph::new` supplies both defaults. Graph and node scales share the limit `BaseParameters::MAX_PIXEL_SIZE`.
  Saving a graph whose scale is beyond that limit or not finite fails, because reading it back would be refused.

### craft-sbs: read compiled packages

- `sbsar::Package::read` opens a compiled SBS package (`.sbsar`) and gives its graphs with their labels, categories,
  keywords, icons, inputs, outputs and presets. It also gives the bytes of every file in the archive, the compiled graphs
  included. It does not evaluate them.
- `sbsar::Limits` bounds the file size, the number of files, the unpacked size, the expansion and the size of the XML
  description. An encrypted or oversized archive gives an error, and so does damage that breaks a checksum or the
  structure of the archive. Changed bytes in a stored block without a checksum are not detected.

### craft-cdr: fonts by script in text of versions 7 to 15

- In text of versions 7 to 15, Hebrew and Arabic letters take the font, size, weight and italic that the paragraph's style
  names for right-to-left text, and Chinese, Japanese and Korean ones those it names for East Asian text. They took the
  Latin ones, without a warning. What is set on the characters themselves applies as before. A letter stored as one byte
  keeps the Latin font when the other font is of another character set.
- New `synth::stlt_scripts` writes a test drawing's style table with a font for each script.

### craft-ui-contract: Tab still enters a text-field flyout after a press that moved no focus

- When a press and a request to focus the flyout's icon come in the same pass, the focus stays on the icon, and the next
  Tab goes into the flyout. It went to the next panel's icon.

### craft-cdr: text in several columns of versions 7 to 15

- Paragraph text of versions 7 to 15 in several columns opens as one column from the top of its frame, with
  `Warning::UnsupportedObjects`. It was left out with `Warning::Damaged`.
- New `synth::txsm_columns` writes a test drawing's text with the columns of its frame.

### craft-image-codecs: a PNG is written when no worker thread can start

- `encode` and `encode_to` to PNG, `encode_rgba8` and `PngRows` compress a large image on the calling thread, and on the
  workers that did start, when the system can't start another thread. They panicked.
- A finished band is no longer shrunk with `shrink_to_fit`, which ends the process when there is no memory for the
  smaller buffer. The band keeps its larger buffer. The list of finished bands grows with `try_reserve`.

### craft-cdr: fonts by script, gradient midpoints and bitmap crops

- In text of version 16 and later, Hebrew and Arabic letters take the font and size that the style names for
  right-to-left text, and Chinese, Japanese and Korean ones the font it names for East Asian text. They took the Latin
  font and size, without a warning. In a Chinese, Japanese or Korean language Latin letters take the East Asian size too.
- A fountain fill gives `Warning::UnsupportedFills` when a stop holds a midpoint other than `FountainFill::midpoint`, 50
  and 0, or when its stops hold different ones. They were left out without a warning.
- `FountainFill::angle` of a radial fill is that of its placement record when the two differ by more than 0.001 degrees,
  half turns aside.
- A linked group that holds a bitmap with a curved crop is placed by where the curve crosses the bitmap's sides and turns
  back. Narrow parts of the crop between 16 even samples were missed.
- The outline around a whole bitmap, which crops nothing, no longer takes points from `Limits::coordinates`.

### craft-raster3d: a ray-traced render of a prepared scene

- With the new `ray-trace` feature (`raster3d-ray-trace` in `craft`), `try_ray_trace` renders a `Scene` with rays into
  the `Target` that `try_render` gives. Shadows of every light come from rays, so `try_shadow_maps` is not needed.
  `RayTraceOptions` sets the samples per pixel, the size of the lights for soft shadows, how far casters darken ambient
  light, and the seed. A callback reports progress and can cancel the render.
- `RenderError` has the new variants `BadRayTraceOption` and `Canceled`, and `Limits` the new field `max_ray_work`.
- The rasterizer's output is unchanged.

### craft-mesh-ops: a tree can be stored and read back

- `Bvh::write_to` writes a tree to a stream, and `Bvh::read_for` reads it back for the same mesh, so an app can keep it
  with its files.
- `Bvh::write_to` can write a tree with no triangles or only part of a mesh. `Bvh::read_for` refuses those trees and
  requires every triangle that `Bvh::new` keeps for the given mesh to appear exactly once, inside the tree's boxes.
  `Bvh::stored_len` gives the number of bytes.
- `Bvh::depth` gives the number of levels of a tree, or `None` for a tree without triangles.
- Ray casts are faster and find the same hits. A triangle that `f32` arithmetic shows to be missed skips the `f64` test.
  A box whose interval ends behind the origin skips the subnormal retry in `f64`.
- `Bvh::nearest` is faster. Certified `f32` bounds leave out most triangles before the `f64`
  test. Boxes are now ordered by a distance computed in `f32`, or in `f64` when that overflows. When several triangles
  are exactly as near, the index and weights can come from another one of them than before. The same holds for a query
  that finds more than `MAX_NEAREST_CONTENDERS` triangles too close to tell apart in `f64`, where the distance can change
  within that rounding.

### craft-mesh-ops: a tree over loose triangles

- `Bvh::try_from_triangles` builds a tree without a `Mesh` and returns `GeomError::OutOfMemory` when memory for it cannot
  be reserved. `Bvh::closest_where` and `Bvh::occluded_where` pass a `WideHit` with a double-precision ray parameter
  and barycentric weights to the caller for acceptance, and let the caller count or stop the search.
- `signed_volume` tells on which side of a triangle's plane a point lies, with an exact sign. `plane_order` tells which
  of two triangles' planes a line meets first, exactly.

### craft-cdr: opt-in reading of drop shadows

- `read_with_effects` returns the drawing, its blend chains and its live drop shadows from version 13: the object that
  casts each one, its offset, opacity, feather, color and blend mode, and how it falls away from the object. It also gives
  the grayscale picture that grades the transparency of a shape, in the new field `Shape::opacity_picture`. A drop shadow
  turned into art is a shape with such a picture.
- `read` and `read_with_blends` still leave the shadows out and return such a shape opaque, both with a warning. A caller
  that writes out every field of a `Shape` adds `opacity_picture: None`.
- A color bitmap fill whose record holds its tile directly is read as tiles. It was reported as damage, and the shape had
  no fill. A bitmap of 8-bit grays stored as a mask is read too.

### craft-xfl: a fill outline with a gap is traced from beside the gap

- `fill_region_loops` starts chains at a vertex more segments leave than arrive at before other starts, so a loop
  with one small gap in its outline runs round the whole outline and closing it bridges only the gap. Before, a chain
  begun elsewhere stopped at the gap and closing it could cut across the shape, leaving part of the fill missing, and
  the leftover piece counted as a second gap; the gap count for such an outline is now one, and open outlines chain
  before closed ones, so loop order changes where an outline is open. A chain that reaches a vertex where an open
  outline ends stops there, so a closed loop sharing that vertex stays a separate loop. Closed outlines are unchanged.

### craft-jxl, craft-raw: JPEG XL container boxes and extra channels no longer take memory outside the decoder's limit

- `craft_jxl::decode` and `decode_with_color` give the decoder only the container signature and codestream boxes.
  The file type, level, JPEG reconstruction data, and other boxes are left out to avoid untracked allocations.
- `Metadata` holds the first Exif and XMP boxes that fit, wherever they are in the file. Plain and inflated payloads
  share a separate per-file budget equal to the tracked decoder allocation limit. A box that exceeds either applicable
  budget is skipped. Inflated bytes from skipped boxes count toward the shared 8 MiB Brotli budget, and a later
  compressed box is read only if some of that budget remains.
- The rendered frame is read a row at a time and holds the color channels and the first alpha channel. A copy of every
  extra channel used to be made next to the result.
- craft-raw passes only the JPEG XL signature and codestream boxes to the decoder in `decode` and the header probes.
  Only `decode` reads rendered rows.
- `craft_jxl::pixel_boxes` streams the container signature and codestream boxes to a decoder that accepts
  a container without `ftyp`, such as jxl-oxide. Do not save this stream as a JPEG XL file. The new
  `container` feature provides this API without building a decoder.

### craft-image-codecs: a small JPEG 2000 file can no longer take memory past `max_alloc`

- The memory for the tiles, precincts, code blocks, layers and step sizes that a JPEG 2000 header asks for counts
  against `Limits::max_alloc`, and `decode` returns `CodecError::LimitExceeded` when it does not fit. A file of about a
  hundred bytes could make the decoder allocate gigabytes.
- A file with more than 255 components returns `CodecError::Unsupported`. One with a palette used to panic.
- A file with a tile or precinct that ends past the 32-bit reference grid returns `CodecError::Malformed`.
- `decode_as_with(Format::Jp2, ..)` checks for several codestreams or header boxes in a file with a damaged signature
  box too.

### craft-font-catalog: `app::start` hears font store changes from the system

- `app::start` waits for notices of changes in the font store's folders, as `Catalog::watch` does. Where the system
  sends notices, it no longer compares the folders' times every second. A family that the launcher installs or removes
  shows about as fast as before.
- `AppFonts::store_poll` is how often it compares the times when no notices come: while a folder can't be watched, on
  systems with kqueue and without the `system` feature. Otherwise it compares them without a notice every 30 seconds, or
  every `store_poll` when that is longer. On macOS it checks every `store_poll` for a font store that was missing.
- A font installed in the store while an activation's rescan runs is read when that rescan ends.
- `Catalog::watch` and `app::start` also notice a folder that is made on the way to a missing font folder while its
  watch is being set up. Before, a font installed there could take 30 seconds or longer to show.

### craft-cdr: opt-in reading of blend chains

- `read` is unchanged. It returns the end objects in their usual lists and counts each blend
  in `left_out.linked_groups` with the unsupported-objects warning.
- Call `read_with_blends` to get the drawing and its blend chains. Each chain locates consecutive
  objects in the drawing and gives the step count, rotation, accelerations, color settings and
  path when available. Blends that are read are excluded from the linked group count.

### craft-cdr: a bitmap whose crop outlines cancel shows nothing

- `Image::clip` is a path without subpaths when the crop's outlines cancel each other by the even-odd rule. The whole
  bitmap was shown, with the damaged warning.
- A crop that is not kept, such as one around the whole bitmap, takes no points from the curves of the drawing.
- Text along a path in linked groups keeps the path when the groups bring it to a size that can be used. The path was
  checked where its own object places it.
- Text whose path lost its transform to damage or a limit is straight, with the unsupported-objects warning. The path
  was used without its transform.
- A list too short for its form type is lost alone, with the damaged warning. In files other than packages of versions
  16 and later, the objects after it in the same list were lost too.

### craft-design-lint: `test/random-seed` reports test input that differs on every run

- `test-lint` reports a generator of `rand` that the system seeds in test code, and a `TestRunner` whose seed
  `PROPTEST_RNG_SEED` does not replace. `// test/random-seed: allow(<reason>)` exempts a test that needs one.

### craft-mesh-ops: a triangle with a far corner keeps its normal in every corner order

- `auto_unwrap` and `Mesh::compute_normals` took a triangle's normal from the edges at its first corner. When that corner
  was very far from the other two, both edges rounded to one direction, so the unwrap projected the triangle along +Z and
  its smooth normal was +Y. They now use the triangle's own normal. Triangles whose smallest angle is
  above about 1e-9 radians give the same bits as before.

### craft-font-catalog: fonts a font manager turns on or off are noticed while an app runs

- `Catalog::watch` hears from the system when fonts change, so a font that a font manager turns on or off without
  installing it shows or goes at once. On macOS it listens for the notice that the fonts registered for the login
  session changed, which macOS gives to an app whose main thread runs its run loop. On Windows it listens for
  `WM_FONTCHANGE` and for changes of the registry's font lists. On every system it listens for changes in the font
  folders, on Linux and FreeBSD also in the folders of the files that fontconfig names. A burst of notices is one rescan.
- `Catalog::watch` no longer looks at every font folder and file each `interval`. It looks without a notice every 30
  seconds, or every `interval` when that is longer. A change on a network drive that sends no notice shows by then. It
  keeps to `interval` while a font folder can't be watched, on systems with kqueue and without the `system` feature.
  Every `interval` it checks for newly made font folders on macOS and for font folders on drives that were missing on
  Windows.
- `Catalog::font_services_changed` tells whether a lister, or the font service of macOS or Windows, names other files
  than at the last scan. `app::on_activated` rescans when it does.
- A file in a font folder that is not a font, such as a README, no longer makes each rescan count as a change.
  `Catalog::generation` stays, and loaded families stay loaded.
- A file in a font folder that was read only because a lister named it leaves the catalog at the first scan after the
  lister leaves it out. It stayed until the file changed.
- The `system` feature depends on `notify`, and on macOS on `craft-appkit`, whose new `fonts` module has
  `available_font_files` and `observe_font_changes`. `craft-font-os-windows` has `watch_font_changes`.

### craft-imaging, craft-ui-widgets: Photo Filter in the Properties panel writes "Filter:", "Color:" and "Density:"

- In the Properties context `PhotoFilterEditor` names its radios, its preset select and its Density field "Filter:",
  "Color:" and "Density:", the preset select reaches the row's end, "%" stands after the Density field and not inside
  it, and the swatch is named "Photo Filter Color", which titles its colour picker. In a dialog the editor is unchanged.
- A preset pick's edit is still labelled "Filter" and a Density edit "Density" in both contexts.
- New words `adjust.photoFilterFilter`, `adjust.photoFilterColor`, `adjust.photoFilterDensity`,
  `adjust.photoFilterSwatch` and `adjust.percentSign`. The shared `adjust.filter`, `adjust.color` and `adjust.density`
  are unchanged.
- New option `SliderField::unit_beside` (and `AdjustField::unit_beside`): the stacked layout writes the unit after the
  number field, at the end of the caption line, and the field draws none but still reports the unit with its value to
  assistive technology. Beside a blank or mixed field the unit is not written. A unit the caption line has no room for
  stays on one line, cut with an ellipsis and shown whole in a tooltip. The inline layout ignores it.

### craft-font-info: the numeric Windows IDs of languages convert to tags and back

- `authored_names::windows_language` gives the language tag of a numeric Windows ID in a naming table, and
  `authored_names::windows_language_id` gives the ID of a tag. Both use the list that `write_name_table` and
  `write_name_records` write with, so a name read by its ID goes back under the same ID.

### craft-ui: a panel's dividers can be gray, in the accent, or glow

- `contract::PanelRules` sets the look of the rules above section headers and of `Divider`s in the scope it is set for,
  such as a panel's body: `Theme` (the default, `line.divider` as before), `Neutral` (a gray line that stands out from
  the panel), `Accent` (a line toned with the accent) and `AccentGlow` (a line in the accent with a soft glow above and
  below it). The colors come from the theme's panel, text and accent colors. A `Divider` that an app places with
  `show_at` has the glowing line without the glow around it.
- No look changes a panel's layout. Bars, menus and layers opened from the panel keep the theme's divider, and so does
  every rule with high contrast.
- `style::panel_rule_look`, `primitives::Rule::panel` and `Draw::panel_rule` give and paint the same look in a
  component of an app.

### craft-dwg: a conversion reports an error when the worker's pipe threads can't start

- `decode`, `encode_as` and the other calls that use the worker stop it and return the "could not start" error when the
  system can't start a thread to write its request or read its reply. They panicked, and a worker that was already being
  sent a large file could hold the call up until it ended.

### craft-metafile: files are read in parts

- New `PartReader` reads EMF, WMF, QuickDraw PICT and binary CGM files from any source that can seek. It takes one record
  at a time, so the file is not held in memory whole. Its methods give what `parse`, `parse_pict`, `parse_pict_blended`,
  `parse_cgm`, `unit_facts`, `ends_early` and `sniff` give for the same bytes. An error of the source ends the read and is
  returned, so a caller can cancel a read. The functions that take a slice do not change.

### craft-ui: an item's `at` is its position in the app's source under a filter, groups or another order

- `ItemCx::at` is the item's position in the source passed to `show_items`. In a `TileGrid` with groups it also counted
  the group headers above the tile, in a filtered `List` it was the position among the rows the filter kept, and in a
  `PadGrid` under `PadOrder::BottomUp` it was the place on screen. An app that looked up its data by `at` showed another
  item's data there.
- `ItemCx::row_index` still gives the position among the collection's rows in display order. It counts the headers and
  the items of closed groups, which are not shown.
- Views returned by `Collection::filtered` can supply caller positions with `ItemSource::given_at`. When it returns
  `None` (the default), the collection looks up the item's key in the caller's source. A key absent from the source
  keeps its position in the view.

### craft-platform, craft-control, craft-automation, craft-agent, craft-cloud-local: no panic when no thread can start

- These crates started some threads with a call that panics when the system has no thread to give. Each now reports the
  failure.
- `open_with` and `open_url_with` return the error and start nothing, where they run a launcher (macOS, and a browser
  opened from a Flatpak).
- `Hub::listen` and `Hub::listen_stoppable` return the error and close the port. A connection to that server, or to one
  started with `craft_automation::server::serve_with`, that gets no thread is refused with
  `no thread can start for this connection`, and the server goes on accepting.
- Both servers read up to 64 KiB of what a refused client has already sent before they close, so a client that sent its
  first request gets the reason and not a reset connection. This also covers a client refused because too many are
  connected.
- `cli::run` puts the error in `Outcome::error` and does not start the program.
- `LocalBackend` answers a listing, read or save with a `Fault`. The jobs with a fixed answer, such as `Job::Account`,
  need no thread and are answered at once.

### craft-ui-panels, craft-ui-patterns: the menu of a dock column's bar holds the host's tab rows

- With `DockConfig::tab_context_menu`, a right click on the bar of a docked column opens a menu that ends with the host's
  `DockPanels::tab_rows`, asked for the column's first panel, and whose first row reads Collapse to Icons or Expand
  Panels, as in the tab and icon menus. The double arrow keeps its name. A column that does not collapse, as a
  toolbar's, keeps its menu, and so does every column with the option off.
- `DockColumn::column_menu_after` and `IconicColumn::column_menu_after` give the rows to a column shown without a
  `DockArea`. A dock row picked among them comes back in the new `after_picked` of `DockColumnOutput` and
  `IconicColumnOutput`, apart from the bar's own rows in `picked`, and a dock command (`DockCommands`) in their new
  `after_commands`. The new `column_menu_command_states` of both columns enables, checks and titles those command rows.
  `DockArea` gives them the first panel's states and runs both kinds on that panel, under the host's hold on it,
  whichever group has the focus.
- New `PanelMenu::follows_rows`: a separator at the start of a menu's rows shows where the caller's own rows stand
  above them, as between the bar's rows and the host's.

### craft-design-lint: `thread/spawn` reports threads whose start can panic

- Outside test code, `test-lint` reports calls to `std::thread::spawn` and `Scope::spawn` and uses of either as a value.
  Both panic when the system can start no more threads. `std::thread::Builder` returns the error instead.
  A `// thread/spawn: allow(<reason>)` marker exempts a call or a whole function.

### craft-ui-panels: a right click on an icon group's grip opens the column menu

- In a docked column collapsed to icons, a right click on the grip above a group opens the menu of the column's bar. A
  row picked there acts on the whole column and comes back in `IconicColumnOutput` as from the bar.

### craft-behavior, craft-draw: a Crop ratio field takes a number with a length unit

- A ratio field of the Crop bar takes text such as `400 px` or `10 cm` and keeps the number as typed. Before, the entry
  was refused. Relative input with a unit (`+5 px`) applies to the value the edit started from.
- `NumberCodec::or_parse_from` is `or_parse` for a second reader that also gets that value.

### craft-exr: a file is written when no worker thread can start

- The scan-line and tile writers compress large blocks on the workers that did start, or on the calling thread when none
  did, when the system can't start another thread. The write failed with a "block writer panicked" error, and a program
  built with `panic = "abort"` ended.

### craft-plotter: a nearly level line at a band edge is cut where it lies

- `clip_band` took a line for level when half its height rounded to zero, which happens for a height next to the smallest
  number above zero. It then left out a line that rises from a band's lower edge, or kept one that only touches a band
  without height. A line is now level only when both its ends have the same y, and the points where such a line crosses
  a band edge are measured without that rounding. Other lines are cut as before.

### craft-plotter: a long HP-GL path is written as several short instructions

- `hpgl::encode`, `hpgl::encode_with` and `hpgl::write::write_hpgl` write a path as `PD` instructions of at most 255
  bytes. A path was one instruction of any length. Plotter software that reads an instruction into a buffer of fixed size
  dropped the rest of a long one, so the drawing lost part of the path and got a stray line to a coordinate cut short. The
  output of a path that fits one instruction is unchanged.

### craft-pdf: a PDF with many parts takes less memory to write

- `write::Writer::finish` frees each part of the document, such as an image or a page, once it has been copied to the
  output. Before, all parts stayed in memory until the file was finished, and a placed PDF stayed there twice. The order
  and the numbering of the parts in the file stay the same.

### craft-font-catalog: a font whose read failed is read again by the next scan

- A font file that opens but that the system then fails to read, as a network drive can for a moment, is read again by
  each rescan until a read is whole. It stayed out of the catalog, or without some of its faces, until the file itself
  changed. The faces read so far stay listed, and a rescan that reads no more leaves `Catalog::generation` as it is.
- The same goes for a Mac suitcase font whose resource fork can't be looked at, or ends before the size it had when it
  was opened. Loading a face of such a fork is a `FontFileError::Io`. It gave the fonts of the part that was read.
- `Catalog::changes_since` lists a family as changed when a later read of the same file gives what an unread table left
  out, such as the embedding permissions or the code pages.
- `Catalog::add_file` returns `FontFileError::Io` for a file that can't be opened or not read whole. It returned
  `FontFileError::NotAFont`, or added the faces of the part it could read. An app that tells the two apart can offer to
  try again.
- A file added with `add_file` and saved again since keeps its faces while the system fails to read a part of it. It lost
  the faces of that part, and no later scan read them.
- A family that `Catalog::load_family` loaded without a face whose file couldn't be read loads again after the next
  rescan. It stayed without that face until a rescan found a change.

### craft-draw: a transform box left at a width of 0 opens again after an undo and in other fields

- A `TransformRow` that a W or H of 0 left in `TransformFields` carries the open box, and so does each undo step of a
  `TransformSession`. A new value typed into the field of the flat side opens it from the size, angle and skew the box
  had. This now works after an undo or redo to that row, after the fields were hidden or showed another edit target, and
  in the bar when the panel form left the side at 0. The box stayed flat in those cases, or opened with the angle of a
  later flat box.
- A new value of 0, or one too small to scale back up from, does not open the side. A value in the other field does not
  open it either, unless one edit flattened both sides and the two still scale together. Where the box had no length
  along a side before the transform, that side's field opens nothing unless it shows percent.
- An app has to keep the whole `TransformRow` for this. For one that keeps only `state` and `skew_v`, the fields open the
  flat boxes they remember as before.
- `TransformEdit::Fields` holds a `Box<EditEvent<TransformRow>>`. An app that builds one wraps the event in `Box::new`,
  and one that passes the bar's edits to `TransformSession::apply` changes nothing.

### craft-color-ui: None, Black and White swatches in the Color Guide

- `HarmonyPanel::plain_colors` adds None, Black and White swatches at the end of the rule's row or under it in a narrow
  panel. A click reports `HarmonyPanelOutput::plain`, a `PlainColor`, and leaves the base, the rule and the picked cells
  as they are. An app that does not call it shows the panel as before.
- `HarmonyPanelState::plain_colors`, on by default, shows or hides the swatches. `HarmonyMenu::rows_with_plain_colors`
  adds Show None, Black and White (`HarmonyCommand::PlainColors`) to the panel menu. `states_with_plain_colors`
  enables the command and checks it when the swatches are visible. `states` disables the command.
- `HarmonyPanel::plain_drawn` sets the color Black and White draw, and `plain_payload` sets what each swatch drags.

### craft-ui-contract: page keys scroll a dialog from its buttons

- Page Up, Page Down, Home and End scroll the body of a dialog or another layer while a control of its header, end
  region or footer has the focus. A dialog opens with the focus on its default button, so the keys did nothing in a
  long list until the user pressed Tab into it. A control that uses the keys itself keeps them. Apps change nothing.
- Home and End in a text field, and Page Up and Page Down in one of several lines, move its caret only. They no longer
  scroll the body around the field.

### craft-ui-patterns: a preferences window that takes its size late scrolls to the setting it opens at

- `PreferencesState::pick_result` scrolls to the setting's row also when a new window is larger in its first passes than
  the size it then takes. The whole page fitted at first, and it stayed at its top. Apps change nothing.
- `craft_ui::contract::scrolled_down_around` gives how far down the innermost scrolling body around a `Ui` is scrolled.

### craft-ui-patterns: a slow preferences window still scrolls to the setting it opens at

- `PreferencesState::pick_result` scrolls to the setting's row also when the first passes of the window take longer than
  the two seconds the row stays highlighted. The highlight ended before the scroll began, and the page stayed at its
  top. Apps change nothing.

### craft-ui-contract: Tab enters a flyout that holds only text fields

- A flyout whose panel holds only text fields opens with the focus on its icon, and the next Tab now goes to the first
  field, or to a control the panel has put before it since. It went to the next panel's icon and passed the open flyout
  by. The same holds for each layer that opens with `Initial::Control`, and for a floating window opened from a control
  that has the keyboard. A flyout in an OS window of its own is not covered, and with `RootEnv::tab_toggles_chrome` Tab
  after a click on the icon still hides the panels. Apps change nothing.

### craft-ui-canvas, craft-imaging: a tool switch ends a momentary Zoom or Hand drag in a full-window workspace

- In Adaptive Wide Angle, Content-Aware Fill, Liquify, RAW Develop, Select and Mask and Vanishing Point, a tool switch or
  the Undo or Redo command during a drag with Space, Cmd+Space or Alt+Space ends the drag, and the view goes back to where
  the press found it. The zoom marquee stayed up while the key was held, for example after `ui.dialog.set` set the tool.
  In Adaptive Wide Angle, Content-Aware Fill, Liquify and Select and Mask, the `undo` and `redo` fields of
  `ui.dialog.set` leave such a drag running, as before.
- In RAW Develop and Select and Mask, the same ends a drag of the Hand tool, which went on.
- In Vanishing Point, the `tool` field of `ui.dialog.set` cancels the drag in progress when it selects a different tool, as
  a pick in the strip does. The field with the current tool leaves the drag running.
- `FullWindowCanvas::cancel` ends the gesture on a full-window canvas, with the momentary tools the canvas keeps. An app
  that calls `ToolHost::cancel` with the id of a `FullWindowCanvas` should call it instead.

### craft-texture: offsets that lay artwork on a photographed surface

- `relief::SurfaceOffsets::from_height` reads a depth picture and `from_shading` the light and dark of a photo. The
  result says how far each point of flat artwork moves to follow the surface. `place` gives a matching point where
  the artwork lands, possibly outside the photo, or `None` if no point matches or an input is not finite. This is
  PhotoCraft's mockup surface mapping, for any app that maps artwork onto a photo.

### craft-ui-contract: every line of a wrapped right-to-left text shows whole on a zoomed canvas

- On a zoomed canvas, a line of a wrapped right-to-left text could still lose the edge of its first letter, because the
  lines kept the places they have without the zoom. Each line is now placed by the letters drawn at the zoom. Text that
  starts at the right edge is also laid out at the zoom once a paint instead of twice.
- The mark under flagged text on a zoomed canvas lies under its letters as they are drawn at the zoom. Apps change
  nothing.
- A `Link` in a sentence on a zoomed canvas takes the press, and tells a screen reader its place, where its words are
  drawn. `PartsCx::painted_lines` gives the rows of a text as a layer paints them, for a component with parts on words.

### craft-ui-contract: right-to-left text keeps its first letter at the right edge

- In a right-to-left interface, text as wide as its column could lose its first letter at the right edge: the longest
  form label lost its alef, and wrapped captions lost the edge of a letter. Such a line now starts a pixel or two further
  left, inside the edge, and shows both ends wherever the pixels of its column hold them. A line without right-to-left
  letters moves only as far as its own first letter allows. The measured size stays the same. Apps change nothing.

### craft-suite-account, craft-atomic: a lock file is not opened through a link

- A symbolic link in place of a lock file is refused, so the file it names is neither opened nor created. The account
  store sets its lock file's length on every change, and through a link that cut the linked file to 64 bytes or fewer.
  A lock file that is a hard link still locks, and its length stays as it is.
- `craft_atomic::open_lock_file` and `open_lock_file_with` open a lock file this way, and `is_only_name` tells whether
  an open file is the one at a path and has no second name. craft-ai, craft-artcraft-account, craft-asr, craft-flags,
  craft-font-store, craft-ipc, craft-media-catalog, craft-pcraft-bundle, craft-platform, craft-settings,
  craft-theme-store and craft-xtask open their lock files with them.
- On Unix, craft-ipc sets the mode of its lock file through the open file, and refuses one that is a hard link.
- `adopt_legacy_recovery` returns the new folder when a link is in place of `recovery-migration.lock`, since an earlier
  version can hold its lock through that link and still move the old folder.

### craft-ui-contract: a web page's screen reader hears which popup a control opens

- The web build's accessibility elements carry `aria-haspopup` with the kind of popup (menu, listbox, tree, grid or
  dialog). They also carry the required, busy, invalid and current states, which the native accessibility tree already
  had.
- A read-only component offers Expand and Collapse only where they do something. Its own node, its focus stops and its
  clicked parts offered them and ignored them. Collection rows, submenu rows and parts that open a popup keep them.
- `SubNode::expands_by_click` makes Expand and Collapse on a part with no Tab stop a click on that part. A
  component whose app opens and closes the part says in `Component::part_expanded` whether it is open, so a late request
  doesn't undo the app's change. Apps change nothing.

### craft-ui-widgets: a link that wraps reports its popup's open state on every row

- Every row of a `Link` in a sentence says whether its popup is open, and Expand and Collapse work on each. Only the
  first row did. A read-only link offers neither.

### craft-behavior, craft-draw: a negative W or H mirrors a turned transform box in place

- A negative W or H set on a box turned by more than a quarter turn mirrors it where it stands. `BoxState::with_parts`
  turned it by a half as well. `TransformFields` keeps showing the sign and the angle as typed while the app keeps the
  `TransformRow`; one made anew with `TransformRow::new` reads the same box as the other side mirrored, half a turn on.
- A box that `TransformFields` left at a W or H of 0 also opens again after the app turned or scaled it, or moved its
  reference point along it. It used to stay flat.
- After an undo or a redo to any of the last 32 boxes left flat, the box opens with its own size and angle. The fields
  remembered the last one only.

### craft-markdown: a quoted sublist stays in its item

- Markdown export: a quoted sublist of an item outside the quote had its quote at the margin and its indent inside it,
  so it was read back as indented code after the list. The quote is now at the item's text, and the sublist starts at the
  quote's edge.
- An item whose parent item is missing, or is in a quote that has ended, was indented for its level and read back as code
  too. It is now a list item at the edge of what it is in.
- An empty sublist item right under its parent's text was read back as part of that text, and a bullet made the text a
  heading. An empty line now keeps them apart.

### craft-markdown, craft-flow, craft-html, craft-odf: a quoted list item keeps its further paragraphs

- Markdown import: a further paragraph of a list item in a block quote, and a quote in a list item, were joined to the
  last item before them with a line break, so one after a sublist became text of the sublist. Each is now an unnumbered
  paragraph of its own item in the Quote style.
- `craft_flow::continues_list` also gives the level of a `Kind::Quote` paragraph whose `item` is set, so the list goes on
  after it. Markdown, HTML and OpenDocument export write it as a quote inside its item. No call changes.

### craft-png, craft-gif, craft-zip: an output that failed gets no more writes

- `craft_png::write_8bit` and `write_16bit`, `craft_gif::write::AnimationWriter` and `craft_zip::Writer::to_writer` make no
  more calls to the caller's output once one has failed. They wrote the end of the file to it after the error, when the
  encoder inside was dropped.
- After such a failure `AnimationWriter` and `craft_zip::Writer` return an error from every later call. An entry of
  `craft_zip::Writer::add_with` whose closure fails by itself can still be added again.
- `craft_zip::Writer` makes a write the destination interrupted (`ErrorKind::Interrupted`) again. At the end of a deflated
  entry it failed the archive.
- No signature changes.

### craft-ui-contract: a tooltip as tall as its room stands clear of the pointer

- A rich tooltip body that takes all the room it is offered and lies under the mouse pointer is laid out again in the room
  past the pointer, also in a palette's own tooltip window. It stayed at the control, partly covered. A body that would
  get less than half of its room there stays at the control, as before, and so does one whose own height is more than the
  room past the pointer. No call changes.

### craft-pathops: small pieces far apart have an interior point

- `interior_point` finds a point in a path whose pieces are so small and so far apart that none of the nine lines it looks
  along across the whole path meets one. It returned `None`, as for a path that encloses nothing. It now looks across the
  pieces themselves then, the largest first, at up to 16 of different heights. A path that had a point keeps the same one.

### craft-pathops: gap bridges do not count toward a merge's segment limit

- `FaceMerger::with_gap` and `with_gap_report` count only the art's own segments toward `SHAPE_BUILDER_MAX_SEGMENTS`, as
  the Shape Builder does. The temporary bridges counted too, so art just under the limit had its faces found in the
  planar map and then united from their outlines, which can leave a hairline gap or a spur where they met.

### craft-ui-contract: a window kept above its owner is listed before it in every case

- `WindowHost::viewport_at`, `viewports_at` and `viewports_under` list a window that the window system keeps above its
  owner before that owner also while neither has had the focus. The smaller of the two came first, so a drag for the
  front window could drop in a main window behind a larger document window.
- On X11, raising a window over a focused document window that belongs to the main window leaves the main window where it
  is in that order. It could be listed before a document window that lies over it.
- For tests, `craft_ui::testing::windows::own_windows_on_x11` marks the app's floating document windows as belonging to
  the main window with no X server.

### craft-svg, craft-pdf: embedded SVGs share the style sheet limits

- The style sheets of the SVG documents embedded in a drawing's `<image>` data URLs may together come to what those of
  one document may: 4,000,000 rules and declarations, each declaration counted once for every selector of its rule,
  100,000,000 rules put in order again, and 5,000,000 selector tests along parents and siblings. Each document had as
  much for itself. The drawing around them keeps its own, and apps change nothing. This holds for `ImageResolver`,
  `image_resolver`, `ValidatedImageResolver` and `tree::EmbeddedAllowance`, and so for craft-pdf's `write::svg`.
- An embedded SVG that needs more than the ones before it left is left out. `ImageUsage` counts it in
  `svg_limit_images` and `svg_resource_limit_images`. One with more rules and declarations than are left uses up the
  rest, so the styled ones after it are left out too, before their style sheets are read. The selector tests stop at
  those that are left, so an SVG that takes more also counts there when it takes too many on its own.
- The caller's own style sheet, `usvg::Options::style_sheet`, counts for each embedded SVG. The selector tests count at
  each read: `ValidatedImageResolver` reads a document again when it repairs an image URL in it.

### craft-suite-account: a token refresh does not undo `Store::forget`

- `Store::forget` moves the account's row to its next generation when it clears the token. A token refresh that was under
  way stored its token, and the account was signed in again. It now gets `Error::StaleGeneration`, unless `forget`
  returned an error. The row stays on the list, and an app that kept the account from before the call reads it again
  before its next `update_token`.
- When the list can be read and not written, or has no room for the change, the token is cleared and `forget` returns
  `Error::Io`. A refresh from before the call can still store its token then, so an app calls `forget` again.
- When the keychain refuses, `forget` puts the list back, and the account and its refreshes go on as before. If the list
  cannot be put back, the token stays and the account's refreshes get `Error::StaleGeneration`.
- When only the last write of the list fails, `forget` returns `Ok`, and `update_token` returns `Error::StaleGeneration`
  also for an account that was read again. In both cases another `forget`, a `discard` or a sign-in ends that.
- `forget` takes the accounts lock in every folder. When another app holds it for too long, that is `Error::Io` and the
  token stays. Before, only a folder with a sign-in from an earlier build waited for the lock.
- `migrate::adopt` returns `Error::StaleGeneration`, and leaves the session file for the next call, when another app calls
  `forget` for a listed account before `adopt` has looked at the list for the last time. It stored the token of the file
  in the same call, or deleted the file when the keychain had just answered that the token was there. A `forget` after
  that last look is as one after `adopt`: the answer is `Adopted::Taken` and the file is gone.

### craft-ui-contract, craft-behavior: a content-sized `Grid` with a fill column keeps to its room

- A `Grid` without `fill_width` that has a `Content` column and a fill column measured wider than its room by its
  `Content` columns, and a control that fills its width after the grid ended that far past the room. The grid now
  measures as wide as it lays its columns out, and content that runs past its cell or takes no cell still counts
  whole. Apps change nothing.
- `GridCursor::settling` makes a cursor for a sweep that sizes the grid. `GridCursor::settled_end` tells where its
  cells end in the next pass, `GridCursor::taken` what a cell takes of the flow meanwhile, and `GridCursor::overhang`
  records content that runs past the cell last placed.

### craft-cdr: text of versions 16 and later is read

- `craft-cdr` reads artistic and paragraph text of version 16 and later files, where the paragraph and character styles
  are JSON texts: fonts, sizes, weights, italic, fill and outline colors per run, alignment, line breaks, wide
  characters and the frames of paragraph text. Before, that text was left out. What is not read (spacing between
  characters and words, indents, bullets, drop caps, underlines, shifted characters, palette and tint colors) is
  reported with the existing warnings.
- Text set along a path, from version 7, names its path: `Text` gains `on_path: Option<TextPath>`, with the path, the
  matrix that places it, how far along the path and from it the text lies, and whether that place is the text's start
  or its middle. Such text was straight text with the unsupported-objects warning, which it now gives only when the
  path is not found, is placed as one point or its place is not certain. An application that does not use `on_path` draws the text straight,
  so it warns on its own when `on_path` is `Some`. VectorCraft does that when it takes this version. Breaking for code
  that builds a `Text` with a struct literal, which adds `on_path: None`, as VectorCraft's import tests do.
- A paragraph text whose frame was resized keeps the size of its letters: `Text::frame` holds the resized width and
  height, and `Text::matrix` no longer scales, except by a scale that flattens a side. An application that multiplied the frame by the matrix's scale drops
  that step or multiplies by 1.
- `Paragraph` gains `line_spacing: Option<f64>`, the file's line spacing as a fraction of the font's own line height;
  the crate has no font metrics, so the application applies it. Breaking only for code that builds a `Paragraph` with
  a struct literal, which adds `line_spacing: None`, or that takes one apart with a pattern naming every field, which
  adds `line_spacing` or `..`.

### craft-ps: a large CIDFont no longer runs an EPS into the step limit

- The reader remembers unchanged data from a TrueType CIDFont so it can reuse the data for new characters and sizes
  without comparing it each time. With a 15 MB font, the conversion used to stop with "the program runs too long" after
  about 13,000 new characters and sizes, or 5,000 on wasm32. No call changes.

### craft-metafile: CGM circles, wide characters, clear cells and font names are read as the file gives them

- `parse_cgm` draws a CIRCULAR ARC 3 POINT that ends where it starts as the whole circle through its middle point. It
  drew a line of no length. The outline of a whole circle closed as a pie has its radius once.
- Text is as many times wider as its CHARACTER ORIENTATION base vector is longer than its up vector.
- Cells of the TRANSPARENT CELL COLOUR are clear. They were drawn in that color.
- Font names are read as UTF-8 or UTF-16 when BEGIN METAFILE's string designates one, so a name with letters outside
  ASCII finds its font.

### craft-svg, craft-ui-contract: an icon's style rules match its own stroke widths

- An icon of an app set or a pack with a stroke width of its own keeps the parts that its style sheet picks by
  `stroke-width`, as in `path[stroke-width='2']`. The rules were matched against the widths scaled to the drawn size,
  so they missed parts or took others. No call changes.
- Such an icon draws up to the 1 MiB an icon may have. One just below it was refused when its scaled widths were
  longer than the ones in the file. Scaled widths are no longer rounded to three decimals.
- `Preflight::parse_with_scaled_strokes` in `craft_svg::tree` gives the tree of a drawing with its `stroke-width`
  attributes multiplied by a factor.

### craft-pathops: smoothing simple closed paths takes less time at low levels

- `smooth_level`, `smooth_level_with_origin` and `smooth_part` smooth a closed path on a grid of up to 65,536 cells. When
  its samples need fewer cells than the grid has, at most two for each sample, only those are smoothed, as for open
  paths. The results are the same within rounding.

### craft-ui-widgets, craft-ui-patterns: a stacked slider row shows its reset dot

- `SliderField::reset_dot(true)` shows the reset dot after the caption of a stacked field while its value differs from
  the binding's reset value. A click on the dot resets the value. It is off by default, and an inline field keeps taking
  its dot from the `Field` around it. A read-only field, one left blank while disabled and one without a reset value show
  no dot.
- The least width of a stacked `SliderField` holds its caption, the dot and the number cell, so the caption is not cut at
  that width when the number field is sized to its content.
- A `Param::resettable` range row shows the dot in `ParamLayout::Stacked` dialogs and with
  `ParamRows::sliders(SliderFieldLayout::Stacked)`. It showed one only with inline sliders. Apps change nothing.

### craft-pathops: a merged face has one anchor where a curve is cut at its top

- `FaceMerger::merge` and `merge_rest` leave one anchor where an edge cuts a curve at its highest or lowest point.
  The circle left after its half under a rectangle was erased had two anchors 0.007 pt apart there.

### craft-behavior: a number field over a range of large numbers holds their fractions

- `NumberCodec::range_numbers`, and `range_samples` and `widest` with it, give a number with a fraction beside a range end
  that is too large to hold one place of the last decimal. A content-sized field over 100000 to 200000 at twelve decimals
  was sized for whole numbers only and cut 123456.125. Codecs with `round_trip_f32` had the same fault from 32768 at three
  decimals. No call changes.

### craft-ui-widgets, craft-ui-patterns: a stacked range row shows its icon, access key and help button

- In a `ParamLayout::Stacked` dialog, and with `ParamRows::sliders(SliderFieldLayout::Stacked)`, a range row shows its
  `Param::caption_icon` and its help button, and underlines its `Param::access_key` while Alt is held. It showed them
  only with inline sliders. Apps change nothing.
- `SliderField::caption_icon` and `SliderField::caption_access_key` do the same for a stacked field of your own. The
  caption of an inline field still belongs to the `Field` around it.

### craft-pathops: art with many anchors on one upright line takes less time

- The Pathfinder, Live Paint, Shape Builder and `adjacency` results land on the anchors of the paths they come from. Each
  result anchor was compared with the input anchors at its x one after another, over a billion comparisons for 65,000 of
  them on one upright line. It is now compared with the few near it. The results do not change.

### craft-theme-editor: two browser tabs keep each other's theme drafts

- `Drafts::open_browser` keeps each document's draft in a storage item of its own under `craft-theme-drafts/records/`.
  All drafts were in one item that every tab rewrote, so a tab that had not yet seen another tab's write could remove
  that tab's draft. Two tabs that edit the same document still share its item, which holds the latest write.
- `Drafts::in_items(prefix, items, limit)` does the same over any `craft_settings::Items`. `Drafts::in_settings` is as
  before.
- The browser build does not read drafts from the earlier item, `craft-theme-drafts/config.toml`.

### craft-ui-widgets: a tile grid's scroll bar covers no tile

- The columns of a `TileGrid` with `ColumnRule::Exactly` or `ColumnRule::FillRow` share the width the scroll bar leaves
  while the grid scrolls. The bar covered the end of the last column, as in the picture library's panel. A grid whose
  tiles fit takes the whole width, as before, and apps change nothing. Tiles that fit only at the narrower width keep it,
  with the bar's room empty.
- `Collection::layout_beside_bar` gives the items step the narrower layout of a collection of your own, and
  `layout_settled` tells the collection that its rows are placed by it. A collection that does not implement them is laid
  out as before.
- Rows that run past a collection's view by half a point or less, as rounding can make them, show no scroll bar.

### craft-font-manager, craft-ui-widgets: a small wheel turn over a font picker or a combo box no longer skips entries

- The wheel over a closed `FontPicker` or `ComboBox` steps one entry a whole notch, as over a `Select`. Each event of a
  trackpad or a fine wheel used to step one, so a short swipe ran through many fonts. Parts of a notch now add up during
  a gesture. No call changes.
- A wheel turn of several lines steps a `ComboBox` by as many options. It stepped one.
- A `FontPicker` that waits for font information keeps the end of a wheel gesture longer than the 64 frames of input it
  holds. The gesture was not committed, and the next one joined it.
- When the host replaces the family while a wheel gesture over a `FontPicker` has stepped nothing yet, the rest of that
  gesture no longer steps from the replacement, also when an arrow key stepped during the gesture.

### craft-platform: a captured clipboard offer says when the copying app didn't answer

These change `SystemClipboard`'s `capture_offer`, `read_paste_from` and `read_files_from`:

- On X11 a read fails with `ClipboardError::TimedOut` when the app that copied doesn't list its formats, or doesn't send
  a format it lists. The paste came back empty or without that format.
- On Wayland without data control, an offer whose window lost the keyboard focus fails the read with
  `ClipboardError::Other` in place of `Changed`, and can be read again when the focus returns with the same offer.
- On Wayland, `STRING` text that isn't UTF-8 is read as Latin-1, and text that decodes under none of its names is read
  with replacement characters. Both gave no text.
- An empty SVG counts as absent, so the files are read. On Windows and macOS it failed the paste.
- On Linux no X11 offer is captured or read once reads go to a Wayland display the app attached, nor while the compositor
  accepts no connection. `craft_wayland`'s `WaylandClipboard::start_data_control` gives an error in the second case, in
  place of `Ok(None)`.
- On the BSDs in a Wayland session, `track_offers` has a worker ask the compositor for data control, and
  `capture_offer` gives the X11 offer once the compositor has answered that it has none. An app that made no other
  clipboard read captured nothing.

### craft-dxf: application-defined groups are left out of what a record says

- The typed readers of `craft_dxf::model` and `acis::text_data` leave out application-defined groups (`102 {` to
  `102 }`). A code in one could be read as an entity's layer, color or handle, a vertex, a text, a block's name or a
  dictionary entry. `text::map_text_groups` leaves the text in them as it is.
- The methods of `Groups` leave them out too. An app that reads its own group through `Groups` has to pass the tags inside
  the group; an XRECORD, whose 102 groups are its data, has to be read from the tags.
- After a `102 {` that nothing closes, `outside_app` leaves out only the handles right after it (330 and 360). It left out
  the rest of the record.
- `Layout::block_record` and `DimAssoc::dimension` are no longer the record's owner. A record without a subclass marker
  gave its first group 330, and a LAYOUT with a marker but no 330 after it gave its dictionary; that one now gives `None`.

### craft-control-protocol: a reply that fails to send is not written again

- After a failed write, `send` returns the error without another write. It wrote the buffered rest of the reply a second
  time, so a client that had stopped reading held a socket with a write timeout for a second timeout. If that write went
  through, the client got a reply with a part missing. No call changes.

### craft-mesh: a PLY point cloud keeps the name of its texture

- `ply::write_binary` writes the `TextureFile` comment for a scene without faces too. The name was left out and the call
  returned no error.
- A `texture_file` for a point cloud without a UV for every point is an error, as it is for faces. An app that writes
  such a cloud passes `None`.

### craft-ui-panels: the empty tab row has the tab menu

- With `DockConfig::tab_context_menu`, a right click on the empty room of a docked group's tab row, right of the last tab,
  opens the shown tab's menu. It opened nothing.

### craft-dxf: a table style keeps its true colors

- `TableStyle::read` takes the true colors of a TABLESTYLE for the text (group 420), the fill (421) and the borders
  (422 to 427), and `Drawing` writes them after the nearest index. Both had the index alone.
- `Color::of` and `TableStyle::read` skip a color group whose value is not a number. With a bad true color
  the index holds; `Color::of` gave black.
- `Table::read` and `TableStyle::read` leave out application-defined groups (`102 {` to `102 }`), whose codes belong to
  the application. A group in one could be read as a color, a text or the start of a cell.
- The documentation of `CellTypeStyle::borders` and `TableStyle::cell_types` gives the order the file has: top, inside
  horizontal, bottom, left, inside vertical and right, and data, title and header. The values stay where they were. An app
  that followed the old text should check which border and which cell type it takes.

### craft-ui-canvas: a rotation gesture turns the view after 5° and about the pointer

- With `NavigationOptions::trackpad_rotate`, a trackpad rotation or a twist of touch fingers turns a `Canvas` view only
  once the gesture has turned 5°, so a pinch that twists a little only zooms. The view then turns by the whole rotation
  and follows the rest of the gesture. A trackpad gesture ends `GESTURE_GAP` after its last rotation, and a touch
  gesture ends when the fingers lift or the canvas is not shown for a frame.
- The view turns about the pointer for a trackpad, also while fingers rest on a touch screen, and about the middle of
  the fingers for a touch. Before, it turned about the middle of the view. Off the document it turns about the
  document's nearest point, as a pinch zooms, unless `zoom_at_pointer_off_document` is on. The view's `center` now
  changes with its `rotation`, so an app that keeps the view a canvas reports has to keep both.
- `Wheel::touch_center` is the middle of a touch's fingers.
- `PageView` ignores `trackpad_rotate`: its pages do not turn.

### craft-color-ui: a hue picked with no color set is that color, not black

- `ColorWheel`, `ColorArea` and `ColorStrip` with a mixed value start from pure red. A click on the ring or the hue strip
  gives the hue at full saturation and brightness, where it gave black. The fields and strips of the HSB, Lab and OKLCH
  modes, some of which were drawn black, show the colors a pick gives. The RGB modes start from black, as before.

### craft-theme: text contrast counts the alpha of a translucent color

- `ensure_contrast` measures a translucent color as it shows over its background. One that is too faint there
  moves from the opaque color it shows as, just far enough; it was returned translucent and too faint. A color that reads
  as it shows, and one that is fully transparent, are returned unchanged. A moved color no longer keeps its alpha.
- In a theme with translucent text colors, colored ranges in text fields, data-colored labels, tinted menus and dimmed
  graph nodes now reach the text minimum. A faint caption and the muted text after a check box fall back to the stronger
  text color where the quieter one does not read. The built-in themes look the same.

### craft-ui-contract: a modal, a palette or a menu brings no app window over a native dialog

- While a native dialog (`FrameInput::external_modal`) is open, the runtime sends no focus or raise for the window of an
  app modal, a dialog window opened from another window of the app, or a menu's window above a palette. Once it closes
  and the app is active, a modal still open takes the keyboard from a blocked window that has it, a dialog still open
  comes in front of its opener, and a menu gives the focus back to its owner. Apps that report their native dialogs
  change nothing.
- A dialog window opened from another window of the app while the app is inactive, or none of its windows has the focus,
  is raised in front of its opener once the app is back, not as it opens. Where a dialog was opened from another one, the
  opener is raised a frame before it.
- A palette shown again after its app is restored gives no focus back while a native dialog is open or, on Windows, to a
  window that a minimized owner hides. When that owner is restored within half a second and the palette still has the
  focus, the window gets it back.
- While the system reports the app inactive, neither a popup window that closes nor a palette shown again gives the focus
  back to a window of the app, which would take it from another app. A palette that the user presses as it is shown again
  keeps the focus.

### craft-ui-contract: a menu over a floating palette stays open when the wheel closes its submenu

- Scrolling a menu until the row of its open submenu is out of view closes only the submenu. When the submenu had just
  opened, or the system passed the focus through another window as it closed, every menu closed with it. Apps change
  nothing.
- A submenu or another popup window that closes while a native dialog (`FrameInput::external_modal`) is open leaves the
  focus where it is. It also gives no focus to a minimized window or, on Windows, to one that a minimized owner hides.
- On Windows, a window that an app opens with egui itself and gives an owner (`ViewportBuilder::with_owner`) counts as
  hidden while that owner is minimized: a closing popup does not give it the focus, and the palettes it owns hide.

### craft-ui-contract: the window under a point is the one in front after a change of level

- `WindowHost::viewports_under`, `viewport_at` and `viewports_at` follow a window whose level changes, by a command, its
  builder or `WindowAction::SetLevel`. On Windows a window that goes from the topmost level to the ordinary one comes in
  front of the focused one, and a focused window sent to the bottom and back stays behind the others until it is pressed
  or takes the focus again. On macOS a window comes in front at each level it takes. They listed the focused window
  first.
- `runtime::windows::logic` takes note of the window commands the app sent before it while every window is hidden, so a
  window shown, put on top or made to pass the pointer that way is listed as it stands.
- On Windows a window opened with egui whose owner is replaced is listed at the level, and with the pointer passthrough,
  its builder names. It kept those a command gave the window before it.
- The focused window stays behind a window raised over it when the app moves or resizes it, also to a size outside its
  limits. A user move or resize, including a slow drag, puts it back in front. Apps change nothing.

### craft-ui-contract: a right click on a panel's icon no longer toggles its flyout

- A right click on an icon of a panel column collapsed to icons opens the icon's menu. It also opened or closed the
  panel's flyout, as a click does. Only the primary button now toggles the popup of a part that declares
  `PartBuilder::toggles` or `toggles_at`, so a middle press on the arrow of a `NumberField` opens no popup either. Apps
  change nothing.

### craft-ui-contract: the app stays active while a window it opened with egui itself has the focus

- While a window that an app opens with egui's `show_viewport_immediate` has the focus, the app's floating palettes keep
  their place above its windows and its menus stay open. They dropped and closed as if the user had gone to another app.
- The system's appearance settings are read again when the focus comes back from another app to such a window.
- Windows opened with `show_viewport_deferred`, and the ones opened from inside them, are followed as before. Apps change
  nothing.

### craft-ui-contract: a window left out of a pass that runs again stays open

- When egui discards a pass of the main window and runs it again, a window that only the discarded pass left out still
  counts as open. If it had the focus, menus closed, palettes dropped and the system's appearance settings were read
  again, as if the user had gone to another app. If it was the last document window of an app with a windowless root, the
  app was asked to close.
- A window that closes in a discarded pass counts as closed at the end of the pass that takes its place. Apps change
  nothing.

### craft-behavior, craft-ui-contract: an app can draw its own pointers

- `PaintedCursor::drawn` shows an app icon as the whole pointer: its dark parts in the mark color, its white parts in the
  halo's color and nothing added round it, in a box of the size the app names, from 8 to 256 points wide.
  `PaintedCursor::drawn_beside` draws the library's own crosshair or arrow on top of an icon's marks.
- `PointerGlyph::HollowArrow` is the hollow arrow for those marks and for `PaintedCursor::pointer_tool`.
- `HandPointers` in `RootEnv::values` replaces the library's open and closed hand with two app icons, in the view tools
  too. Apps that set none keep the library's hand.

### craft-ui-contract: a held key toggles something in a list once

- The key of a toggle column (`ToggleColumn::key`, and so `LayersPanel::lock_key` and `visibility_key`) flips its column
  at the press and ignores the auto-repeats while it is held. It flipped the column again at each repeat, so holding the
  key left the rows locked or unlocked by chance.
- Three more keys act once while held: a Space that toggles the lead's cell, toggles its pick in a list of several picks,
  or previews it; the Ctrl or Cmd+Space that toggles the pick; and Enter on a sortable header, which flips the sort
  order.
- `keys::key_repeat_at` returns `Some(true)` for the repeats a desktop window sends as presses with no repeat mark. It
  returned `Some(false)` for them.
- In a browser on a Mac, a key held with Cmd still acts at each repeat: the browser reports no release of a key while Cmd
  is held, so a repeat looks like a second press.

### craft-pathops: the gap search holds one list of the crossings near a loose end

- The gap searches (`find_gaps`, `try_find_gaps`, `find_gaps_with_report`, Live Paint and Shape Builder) no longer list
  the crossings of two paths before measuring them, which took 32 more bytes for each crossing. They measure a place
  where an open path meets the end of a gap once, however many other places it is compared with. The results do not
  change.

### craft-ui-contract: a held Enter or Space flips a toggle, a disclosure or a popup once

- Enter or Space held on something that flips acts at the press and leaves out the auto-repeats, which flipped it back
  and forth: check boxes, switches, toggle buttons, the current star of a `Rating`, `AltTextField`'s decorative check,
  the link between two row thumbnails, a row thumbnail that shows and hides what it opens, a marked menu row that keeps
  its menu open, a section's disclosure and gate switch, the dock's fold and collapse arrows and rail icons, a track
  group's disclosure, a step of a `StepLane`, the outline's group buttons, `GraphEditor`'s bar toggles and a transport's
  Play and toggles. The same holds for the face that opens a picker's popup, a control bound to a toggle command or to
  one that reports a checked state, a part with `PartBuilder::toggles`, `PopupHandle::trigger` with `Trigger::Click`,
  and a layer `Overlay::opened_by` opens without an open binding.
- A held letter that runs a marked menu row by its mnemonic flips the row once while its menu stays open, and the Enter
  or Tab a text field hands to its open list tells the list whether it is an auto-repeat.
- The chord that toggles a `NodeGraph`'s focused wire and the X that swaps a `CropOverlay`'s sides act once while held.
- Other activations still repeat, such as a button that steps one frame.
- `Component::flips_on_activation` tells which activations of a component flip something. By default, those of a
  component that shows a `bool` do, with the focus on the component itself; a component that keeps its own on and off
  state, or flips it from a part, overrides it. `Activation::repeat`, `Intents::take_press` and
  `Cx::take_claimed_press` are public, for a component that reads the keys itself.

### craft-pathops: outlines that touch at a point close the area between them

- `shape_builder`, `live_paint` and `adjacency` give outlines that touch without crossing, to within 1.6e-5, one anchor
  at the contact. Three circles that touch each other now enclose a fourth region with the gap off and at every gap
  length. The area between them is a region of its own inside another shape too, and `FaceMerger` merges it alone.
- Gap detection finds bridges and merges on overlapping art where it reported `TooManyPieces`, such as a ring of 12
  circles with two more about its center at 3, 6 and 12 pt. It no longer measures pairs of curves that can't hold a
  bridge. The work limit is unchanged.
- `FaceMerger` merges the faces beside a thin overlap into one outline when other outlines of the art touch.
- The gap searches (`find_gaps`, `try_find_gaps`, `find_gaps_with_report`) list a gap from the end of an open path that
  is longer than 0.000001 and 1/10,000 of the gap length searched for, as they did before outlines that touch got a
  shared anchor. They left out every such gap up to 0.000014 long.

### craft-ui-panels, craft-ui-patterns: a docked flyout can show a button that collapses it to its icon

- `DockConfig::flyout_collapse_button` (off by default) puts a double arrow before the panel menu button of a collapsed
  dock column's flyout. It points to the column; a press closes the flyout and focuses the icon of the panel it showed.

### craft-docx: the dates of a chart are worked out with jiff instead of chrono

- `read` turns the serial days of a chart's categories and axes into dates with jiff, because chrono is unmaintained
  (RUSTSEC-2026-0543). The charts show the same text as before, and the public API is the same.

### craft-pathops: the gap search finishes on more art with long lines drawn over each other

- The gap searches (`find_gaps`, `try_find_gaps`, `find_gaps_with_report`, Live Paint and Shape Builder) count little of
  their work limit for segments near a gap that are out of its range. In art with thousands of long lines drawn over
  each other, those used up the limit, so `try_find_gaps` gave `TooManyPieces` and `find_gaps` left gaps out. The work
  limits are unchanged.

### craft-doc-binary: a cropped inline picture keeps its size

- `read` shows a cropped inline picture at the size its file gives. The `mx` and `my` of [MS-DOC] `PICMID` are the ratio
  of the final size to the uncropped one, so they count the crop already. The crop was taken off a second time, and a
  picture with half its width cropped came out at half the width it should have.
- `read` takes an `mx` or `my` under 1 % as it stands, for every inline picture. It was raised to 1 %. The least size
  `read` and `write` give an inline picture is the 15 twips of the format in place of one point.
- `write` stores that ratio for a cropped picture. It stored 100 %, which tells other apps to stretch what is left after
  the crop over the uncropped size. A crop whose uncropped picture is larger than 22 inches no longer shrinks the
  picture.
- A crop that leaves less than 1 % of a side counts as it stands in `read` and `write`.
- A cropped picture in a `.doc` file that an earlier `write` saved now opens at its uncropped size, which is the size
  that file gives.

### craft-font-manager: a Glyphs panel source can offer its own category list in groups

- `GlyphSource::category_groups` returns the category list in groups; the panel draws a separator between them. Without
  it the list stays as it was: `CATEGORIES`, then the source's `categories`.
- A category the face lacks shows the entire font and is kept for a face that offers it. The settings change only when a
  category is picked, not while the keys or the wheel preview one.

### craft-ai-core: the days and times of the history are worked out with jiff instead of chrono

- `Day::to_days`, `Day::from_days` and the functions of `history::report` that give a day or a time find the day with
  jiff, because chrono is unmaintained (RUSTSEC-2026-0543). They return the same values and text as before, the CSV
  export included, and the public API is the same.

### craft-doc-binary: the dates of a `.doc` are worked out with jiff instead of chrono

- `read` and `write` convert the creation and save times of a document and the times of its tracked changes with jiff,
  because chrono is unmaintained (RUSTSEC-2026-0543). They accept the same dates, return the same text and write the same
  bytes as before, and the public API is the same.

### craft-font-manager: the date of a font list comes from craft-i18n instead of chrono

- The fonts panel and the font sources work out the day a font list was issued with `craft_i18n::DateTime`, which uses
  jiff, because chrono is unmaintained (RUSTSEC-2026-0543). They show the same UTC day as before, and the public API is
  the same.

### craft-metadata: capture dates are checked with jiff instead of chrono

- `DateTime` checks a day and counts its `unix_seconds` with jiff, because chrono is unmaintained (RUSTSEC-2026-0543).
  It accepts the same dates and returns the same values as before, years after 9999 included, and the public API is the
  same.

### craft-drawingml: the days of date formats are worked out with jiff instead of chrono

- `numfmt::format` and `numfmt::format_dated` find the day of a serial date with jiff, because chrono is unmaintained
  (RUSTSEC-2026-0543). They return the same text as before for every value, and the public API is the same.

### craft-vcard: a contact's birthday is a jiff date instead of a chrono one (breaking)

- Breaking: `Contact::birthday` is an `Option<jiff::civil::Date>` in place of an `Option<chrono::NaiveDate>`, because
  chrono is unmaintained (RUSTSEC-2026-0543). Code that sets the birthday calls `Date::new(year, month, day)`, and code
  that reads it calls `year()`, `month()` and `day()`, which are `i16` and `i8`. The workspace is on jiff 1.1.
- `parse`, `parse_bytes` and `write` read the same birthdays and write the same text as before. A jiff date
  ends at 9999-12-31, which is also the last birthday `write` gives a card.

### craft-mime: message dates are checked with jiff instead of chrono

- `parse_date`, `format_date` and `write_mbox_message` check a day and find its weekday with jiff, because chrono is
  unmaintained (RUSTSEC-2026-0543). They read and write the same dates as before, and the public API is the same.

### craft-pcap: packet times are written with jiff instead of chrono

- `iso8601` writes a time with jiff, because chrono is unmaintained (RUSTSEC-2026-0543). It returns the same text as
  before for every value, and the public API is the same.

### craft-pkcs7: signature and certificate times are worked out with jiff instead of chrono

- `Time::unix`, `Time::from_unix` and `Time::add_seconds` find the day with jiff, because chrono is unmaintained
  (RUSTSEC-2026-0543). They return the same values as before for every input, and the public API is the same.

### craft-update: release times are read with jiff instead of chrono

- `parse_rfc3339` reads a time with jiff, because chrono is unmaintained (RUSTSEC-2026-0543). It accepts the same texts
  and returns the same seconds as before, and the public API is the same.

### craft-media: the dates of an MXF file are worked out with jiff instead of chrono

- `mxf::Timestamp::from_unix` uses jiff, because chrono is unmaintained (RUSTSEC-2026-0543). It returns the same values
  as before for every number of seconds, and the public API is the same.

### craft-raw: the capture time of a CRW is checked with jiff instead of chrono

- The check that leaves out a CRW capture time before 1970 or after 2200 uses jiff, because chrono is unmaintained
  (RUSTSEC-2026-0543). `Camera::capture_unix` has the same values as before, and the public API is the same.

### craft-ical: calendar times are jiff values instead of chrono ones (breaking)

- Breaking: the public types are `jiff::civil::Date`, `DateTime` and `Weekday` in place of chrono's `NaiveDate`,
  `NaiveDateTime` and `Weekday`, because chrono is unmaintained (RUSTSEC-2026-0543). They are in `When`, `Recurrence`,
  `VTimezone`, `rrule` and `values`. The workspace is on jiff 1.1.
- Code that formats a time calls `strftime` in place of `format`. A year is an `i16`, and a month, a day, an hour, a
  minute and a second are `i8`. The weekdays are `Weekday::Monday` to `Weekday::Sunday`.
- Every text is read as before and written the same. A jiff date ends at 9999-12-31, the last day iCalendar can write.

### craft-pdf: an image cut at a decode limit is reported

- An image or mask that lacks samples because a filter stopped at one of the `DecodeLimits` is reported as
  `InterpreterWarning::ContentTruncated` each time it is drawn, so `Diagnostics::content_truncated` is set. It gave no
  warning. What was decoded is still drawn.
- An image that cannot be decoded because a limit cut its data is reported as `ContentTruncated` instead of
  `ImageDecodeFailure`.

### craft-pdf: the text of a PDF date is worked out with jiff instead of chrono

- `cos::pdf_date` and `cos::civil_from_days` find the day with jiff, because chrono is unmaintained (RUSTSEC-2026-0543).
  They return the same values as before for every input, and the public API is the same.

### craft-cms: black point compensation fits the shadows of version 2 perceptual and saturation tables

- With compensation on, a perceptual or saturation conversion into a version 2 gray, RGB or CMYK profile that has a
  table for the intent now maps the source's black to the lightness where the table's shadows start. It used the
  darkest color the device reaches, or device zero for gray and RGB, so shadows came out too light or lost detail.
  Dark colors convert to slightly different values. Version 4 profiles, matrix profiles, the colorimetric intents and
  conversions without compensation give the same values as before.
- `black_point` returns that luminance for such a profile when `input` is false. `BlackPreserving` prints black alone as
  light as the compensated conversion does, or with all of the black ink when that ink alone can't print as dark. It
  returns `Unsupported` when the conversion prints a darker black more than 1 L\* lighter than a lighter one, and evens
  out a smaller reversal. Two profiles with the same tables are never compensated to each other.

### craft-xfl: fill regions and stroke groups built in one pass over the edges

- `edges::Edge` holds an `<Edge>`'s fill styles, stroke style and segments. `collect_fill_segments` gathers every fill
  style's segments in one pass, `fill_region_loops` chains a style's segments into loops and counts the loops that do
  not return to their start (it adds no closing segment), `group_strokes` groups the stroked edges by style, and
  `stroke_runs` splits their segments into continuous runs. An app that scanned every edge once per style no longer
  has to.
- The loops and runs come out in the same order as that per-style scan, so an app that builds its paths from them
  draws the same outlines, apart from the curve case below.
- Deliberate difference from the app-local copies this replaces: a curve whose ends round equal to 1/100 px but whose
  control point is away from them is kept, since it has extent. Only segments whose every point rounds equal are
  skipped.

### craft-font-catalog: the faces of a Mac suitcase font load from one read of its resource fork

- `Catalog::load_faces_within` loads several faces with the byte limit of `load_within` for each file. It opens and reads
  a suitcase font's resource fork once for all its faces, and checks a fork in a confined folder at that opening. A fork
  that can't be read, is over the limit or is outside the folder gives each of those faces the error.
- `Catalog::load_family` reads such a fork once too. It read the whole fork, up to 256 MiB, again for each face.
- `load`, `load_within` and `load_single` still open the fork at each call. An app that loads several faces at once calls
  `load_faces_within`.

### craft-font-catalog: a face of a Mac suitcase font loads without the rest of its resource fork

- `Catalog::load`, `load_within`, `load_single` and `load_faces_within` read a suitcase font's list of fonts and only the
  fonts asked for. Before this, a single face read the whole resource fork, up to 256 MiB, and the previews of a family
  in the fonts panel read it again for each face.
- A fork over the limit is refused before it is read, and the `size` of `FontFileError::TooLarge` is the fork's size. It
  was one byte over the limit.
- These calls return `FontFileError::Io` when the fork changes while they read it, as they do for other font files. An
  app can load the face again.

### craft-gpu, craft-flags, craft-window, craft-stencilcraft-document, craft-pcraft-bundle and craft-xtask: a file in place counts as saved when only its folder could not be flushed

- `flags::set`, `restore::write_pending`, `save_to` and `RecentFiles::save` no longer return an error for a file that is
  already in place. The log says that it may not survive a power loss. The graphics start-up ladder removes the attempt
  file of such a start, so it no longer counts as a failed start.
- `DirectoryBundleWriter::save_directory` succeeds when only the folder of the manifest or of a preview could not be
  flushed. The new `DirectoryBundleWriter::unflushed` then returns `true`, and an app can warn that the save may not
  survive a power loss. The log says so too. After an unflushed manifest, the previous objects stay, and the next save
  collects them and the previews that the bundle no longer has. An object that could not be flushed still fails the
  save before the manifest is replaced, and the next save flushes the folder of an object it finds in place. A new
  `tiles` or `blobs` folder is flushed into the bundle folder before the manifest is written, and the save fails when it
  can't be.
- `fetch::extract` and `fetch_pinned` go on to the next file, and `report::write` no longer fails a passing gate. Each
  prints a warning.

### craft-design-lint: `atomic/unflushed` reports atomic writes that take a failed folder flush for a failed write

- `test-lint` reports a call of a `craft_atomic` write outside test code when its function does not consider
  `written_but_not_flushed`. `// atomic/unflushed: allow(<reason>)` exempts a caller that needs the flush.

### craft-ui-patterns and craft-ui-widgets: a range row without a unit kind shows the decimals it keeps

- A `ParamKind::Range` row that keeps more than three decimals and has no `UnitKind` shows them all: 0.12345 at
  `decimals(5)` reads "0.12345". It read "0.123" over the full stored value. Rows with a unit kind already did this, and
  apps change nothing.
- A content-sized number field with a range is wide enough for the decimals `display_max_decimals` shows past the typed
  ones. It was sized for the typed ones.
- `SliderField::truncate_display` wins over `FieldDecimals::AtMost`. A percent cut at two decimals reads "66.70" with
  both set. It read "66.7".
- At `NumberPrecision::Stepped`, Alt with an arrow key in a number field whose step is in the twelfth decimal moves by
  the whole step. It moved by a tenth of it, which no field can show.

### craft-ui-contract: the rows of a disabled list look disabled

- `enabled(false)` on a collection (`List`, `Table`, `TileGrid` and the others) now reaches everything it lays out, as it
  does in a container. Rows and column headers show the disabled ink, tiles fade, and at high contrast each row has the
  broken outline. Before this the rows looked enabled.
- A control inside a row, a header cell, the empty state or the body below the rows takes no press while the collection
  is disabled. A row's own button still ran before.
- A disabled collection drops a `request_rename`, and disabling one ends its open rename with
  `CancelReason::HostChanged`. Call `commit_rename` in the frame that disables it to keep the typed name.
- A disabled `CellGrid` or `NodeGraph` still shows what is selected.
- A table inside a disabled container also shows its column headers in the disabled ink.

### craft-ui-patterns and craft-menu: a shared What's New list

- `patterns::whats_new` shows a version's main new features: a picture, a name, one line and Show Me for each, and a
  Turn On switch for a feature with a setting. The app supplies the entries and does what the buttons ask for.
- `WhatsNewButton` opens the list from a title bar or a start screen, with a dot or a count while entries are unread.
  The user can turn the dot off in the list.
- The list draws its pictures at the size of the theme's large sample, with a thin frame, so a picture of a tool or a
  panel is legible. Before, they were large thumbnails. An image larger than that is averaged down to the pixels it
  covers. With the default sizes, give a picture at least 288 x 192 pixels to keep it sharp at 200 %. A theme with a
  larger `size.thumb.sample.lg` needs more. Whether an entry's setting is on or off shows beside the entry's name
  instead of after its switch.
- `HelpMenu::whats_new(true)` adds What's New… to the Help menu. It runs `help.whatsNew`, as the button does.
- `WhatsNewEntry::section` puts entries under a heading, for a list that is too long to read as one.
- `WhatsNewPicture::decoded` takes a function that decodes the picture. The list calls it when the entry scrolls into
  view, for the light or the dark picture in use.

### craft-ui-widgets, craft-ui-patterns: sliders and number fields step from a value between two steps

- A key or a wheel notch on a `Slider`, `SliderField` or `RangeSlider` with a step takes a value between two stops to the
  next stop in its direction, as the number field does. With a step of 0.1, Up from 35.264 gave 35.4 and Alt+Up from
  35.21 went down to 35.2. Both give 35.3. The same applies from an end of the range that is not on a stop.
- Alt with an arrow key is a fine step on a horizontal `Slider` and `SliderField`, as it is on a vertical one. It did
  nothing there.
- With `stored_offsets(Some(places))`, a key or a wheel notch on the slider of a `SliderField` or the popup slider of a
  `NumberField` goes past the stops that those decimals round back to the value. The popup slider does so for the
  `commit_decimals` too with `PopupSliderEscape::Restore`, which rounds its value to them.
- A value typed next to a step, such as 35.299999 with a step of 0.1, goes to 35.3 on Up when the field commits that many
  decimals. It went to 35.4.
- `Param::arrow_step` rounds a step that needs more decimals than the row stores: 0.15 on a row with one decimal moves by
  0.2. Down from 0.5 moved nowhere. A `Param::length` row keeps its step.
- With `stored_offsets`, Alt with the wheel over the number field moves by the whole step when a tenth of it is less than
  the last stored decimal. The value rounded back to where it was.
- A `NumberField` sized to its content has room for the decimals of `display_max_decimals` or `fixed_decimals` when they
  are more than it commits, as on a `Param::short_slider` row. It cut the last digits off. Such a field can get wider.

### craft-ui-widgets: the caption of a mixed `Swatch` takes the place of its mark

- A filled `Swatch` whose values differ shows its caption in place of the dash or question mark, as a ring does. The two
  were drawn over each other. A blank caption leaves the mark. A swatch too narrow for any character of
  its caption, such as a `SwatchShape::Bar`, leaves the caption out and keeps the mark. It drew an ellipsis. Its
  accessible name still starts with the caption.
- With `MixedMark::QuestionOnWhite`, the caption and the global, spot and inverted marks of the white well are dark in every
  theme. In a dark theme they were white on white.

### craft-ui-widgets: the command search finds short Chinese, Japanese and Korean words of a description

- A search finds a word of one or two characters in `HelpEntry::with_words` when it has Han, kana or Hangul letters, and
  finds such a word inside a run without spaces. One kana or Hangul letter is found only where a word starts. A Latin
  word of one or two letters is still not searched there. A command found this way ranks below one found by its label,
  path or id, as before.

### craft-ui-widgets: large document tabs are only taller

- `DocumentTabs::large(true)` makes the tabs taller and nothing else. Their titles keep the type of standard-size tabs,
  and the tabs keep their widths, so an app that shows large document tabs gets smaller titles and narrower tabs.
  `TabTitleWidth` applies to them in the semibold look. Panel tabs and text tabs keep their large type.

### craft-text: style options without include checks

- `TextStyleOptions::unchecked` shows the rows without include checks: every field shows its value and takes input, and
  an edit alone includes its attribute (photocraft#29166).
  Emptying the kerning there sets Metrics, and a missing language is a dash.

### craft-draw: Tab goes from Width to Height in Create Shape

- In the Create Shape dialogs Tab goes from Width to the next field, and reaches the two unit lists after From Center.
  Tab used to stop on the unit list after each size, so a height typed after the width was lost.
- `UnitSelect::unit_tab_last` and `Select::tab_last` give another dialog the same order. In a component of your own,
  `KeyUse::with_tab_last` puts its stop after the others of a dialog's body.

### craft-text: the Paragraph fields show their names

- Resting the pointer on the icon or the value of the indent and space fields of `ParagraphControls` shows the field's
  name as its tooltip. The same `ParagraphWords` entry is its accessible name (photocraft#31467).

### craft-draw: Shift keeps a dragged path segment straight

- With Shift held, a segment dragged under `BezierOverlay` moves along an axis when the drag is less than 30° from it,
  and along a 45° diagonal otherwise, as an anchor does. It followed the pointer before.

### craft-ui-widgets: nested options of a `Select` or `ComboBox` step in evenly

- An option that `decorate` gives a `ListRow::depth` stands one indent step past the level above it. The first nested
  level stood two steps in, and a narrow list took part of the step from the deeper levels. In a narrow list the name
  is now cut before the indent narrows.
- `TreeLeaves::NoDisclosure` gives a `List` of nested rows that never open or close the same layout.

### craft-ui-contract: Undo in the same frame as the typing before it takes that typing back

- When typing, a paste or an input method's text and an Undo arrived in one frame, a text field or an editor that had
  nothing to undo before that frame sent the Undo to the app, which took back a step of the document. The Undo now
  waits for the next frame, with the input after it, so the field or editor takes back its own edit. Redo does the same
  after an Undo. An editor that keeps no history still passes both on to the app, in the order they were pressed.
- Two Undo or two Redo presses in one frame take two steps; only the first one counted before. When the first press takes
  the last step of an editor's own history, the second one goes on to the app.

### craft-ui-patterns: `NamedPresetRow` keeps its icon buttons beside the picker in a narrow panel

- With `NamedPresetStyle::Menu` the Manage presets button, and with `NamedPresetStyle::Icons` the Save and Delete
  buttons, stay on the picker's line. The picker narrows and its name elides, where the buttons went to a second line.
  They wrap only where the picker at its least width leaves them no room. Text buttons and file entries wrap as before.
- `layout::fits_one_line_narrowed` tells whether a line fits its room with every control at its least width.
- The name prompt of a `Menu` row opens after the Manage presets button instead of before it.

### craft-ui-patterns, craft-text: a refused `ui.dialog.set` list leaves Save PDF, Export As and Tab Stops as they were

- When one of these dialogs refuses a field of a list, everything the fields before it changed goes back. Save PDF kept
  the settings of the list's preset and lost the edits made over the opening one, its passwords included. Export As kept
  the list's path, and wrote the selected row's options into the row the list selected. Tab Stops lost the selection,
  the positions to be cleared and a position being typed.

### craft-ui-contract: a field in a `Row` leaves the control beside it its room

- A container that fills its width, such as a `Field`, a `NamedPresetRow` or a `FooterBar`, narrows or wraps in a `Row`
  sized from its content (`Row::new()` without `fill_width`) when the row is too short. It kept the width its content
  took in the whole room, and the control beside it ran past the room. A `Row` given its width shares it as before.
- A column after a picture, such as a `PreviewPane`, in an unwrapped `Row` sized from its content has the room that the
  picture leaves. It was measured as if the picture took the whole row, so its controls were cut or gone, as the Image
  choice of the Color Range dialog was.

### craft-ui-widgets, craft-ui-patterns: whole numbers and slider stops at a fractional range end

- A number typed into a `NumberField::whole_only` field commits the last whole number inside a fractional range end: 101
  in 0 to 100.6 commits 100, where it committed 100.6. A range with no whole number in it keeps its own ends. The
  ends of a field without a unit conversion count exactly, for its popup slider too: a low end just above 1 leaves 1 out.
- On a range row with `Param::arrow_step`, `Param::decimals` and `Param::numeric_range`, a slider stop whose rounding
  passes the track's end stores that end. The stop at 1.6 of a 0.6 to 1.9 track stored 2. Typed numbers use the wider
  range as before.
- A `NumberField` that loses its `popup_slider` while the slider is open closes the popup and commits a running drag of
  the slider or its arrow. The drag never ended, and the popup came back open with the slider.
- `NumberOutput::slid` says that the popup slider made the pass's edit, not the number field.
  `SliderFieldOutput::slid_events` counts the slider's events at the end of `edit.events`, after the number field's.

### craft-ui-patterns: a refused `ui.dialog.set` list leaves a properties dialog as it was

- When `HostedPropertiesDialog` refuses one field of a list, the fields before it go back: a row that had no value is
  empty again, a mixed row is mixed, and a disabled row has its old value. Those rows kept the refused list's values.

### craft-zip: check a whole archive before using any of it

- New `SeekableArchive::verify`. It refuses an archive when any entry is damaged, cannot be checked, or has a local header
  that disagrees with the central directory, also when the caller would not read that entry. A streamed entry whose data
  descriptor is missing, damaged or ambiguous refuses the archive too. It keeps nothing it unpacks, has its own size
  limit, reports progress and can be stopped. Reads are unchanged.

### craft-imaging: a refused `ui.dialog.set` list leaves the full-window workspaces as they were

- When Adaptive Wide Angle, Content-Aware Fill, Filter Gallery, Liquify, Select and Mask or Vanishing Point refuses one
  field of a list, everything the fields before it changed goes back. Strokes and edits of the list stayed in the session
  or left undo steps, and what could be redone was lost.
- The events of the list are dropped. Content-Aware Fill and Select and Mask do not show the limit that refused it.
  In Content-Aware Fill, Liquify, and Select and Mask, a stroke or drag goes on unless the list picked another tool.
  If it did, the gesture ends as after any tool switch. In Vanishing Point that holds for a stamp stroke and a drag of
  the paste, and a drag of a plane's node always goes on.

### Dialogs: a refused `ui.dialog.set` list leaves the other hosted dialogs as they were

- When one of these dialogs refuses a field of a list, everything the fields before it changed goes back: Create Shape,
  Divide Slice, Canvas Size, New Guide, New Guide Layout, New Document, the export format options, the recovery question,
  Print, Layer Style, the adjustment dialogs, Keyboard Shortcuts, Hyperlink, Paragraph, Find and Replace, Check Spelling
  and the file chooser. Some kept values of the list. Create Shape and Canvas Size read their old sizes in the list's
  units.
- What the list asked of the app is dropped with it: a chosen printer, a preset to apply, a contour to edit, a new
  spelling search. A shown refusal of OK stays in Hyperlink and Paragraph.

### craft-behavior: a copy of an `EditHistory` shares the values of its steps

- Cloning an `EditHistory` copies none of the values it keeps for undo and redo. Before, each `ui.dialog.set` list sent to
  a full-window workspace copied every kept session, up to 100 undo steps with all their strokes, also when the list was
  taken.

### craft-behavior: number fields read a quotient of two lengths as a number, and tell two units of one size apart

- `quantity::Reader` reads `10in/2in` as it reads `5`, and `read_tagged` gives no unit for it, so a field that follows
  the typed unit stays in its own. In a field whose bare numbers are in another unit than the one it shows
  (`Reader::bare`, `LengthUnits::bare_in`), `12*(72pt/1in)` was 12 of the shown unit and is now 12 of the bare one.
- A sum of two units that are as long as each other, such as an inch and one percent of a 7200 px page at 72 ppi, is a
  length: `144/(1in+1%)` is 1 and was 5184. Spellings registered with one tag (`Reader::unit_tagged`) and one factor
  still name one unit. Spellings registered with `Reader::unit` are units of their own. No call changes.

### craft-testkit: a loopback port a test can close and open again

- `port::ReservedPort` holds a port number for one test, so a test that stops a server and binds the same port again,
  or needs a port nothing listens on, no longer loses the number to another program. The craft-automation and
  craft-control tests use it.

### craft-draw: Convert Point's handles snap to guides only

- The handles `BezierTool::Convert` and `BezierTool::DirectConvert` pull out of an anchor, and a shown handle they drag,
  no longer snap to layers, the document's bounds and centre or the selection. Guides and the grid still pull them
  (photocraft#33382).

### craft-pdf: an ASCII85 string in a CMap may end over two lines

- A CMap with a `<~ ~>` string whose `~` and `>` have a line end or other white space between them is read whole. The
  string was a syntax error that lost its mapping and the ones after it. Apps change nothing.

### craft-draw: Convert Point's ⌥ on a segment selects or copies its subpath

- `BezierOverlay::alt_takes_subpath`: under `BezierTool::Convert` a click on a segment with only ⌥ held selects its
  subpath and shows only its anchors, and a drag moves a copy of it (`PathEdit::DuplicateSubpath`). Off by default; a
  host turns it on for its Convert Point tool, not for the Pen, whose ⌥ gives the same overlay tool.

### craft-pdf: a font's own glyphs for Indic conjuncts can be found by text

- `fonts::indic_clusters` (feature `fonts`) finds the code of the glyph a shaped PDF has for a whole consonant cluster:
  a conjunct (क्ष), a half form, a reph or a consonant with a nukta. An app that writes new text in such a font can use
  that glyph instead of drawing the letters apart. The app supplies the font's ToUnicode entries and ranges.
- Moved from PdfCraft's text editing (pdfcraft#2509, pdfcraft#10910).

### craft-ui: a right click on a dock tab behind the shown one keeps the shown panel

- With `DockConfig::tab_context_menu`, a right click on a docked or floating tab that is not the shown one opens that panel's menu,
  without Minimize, and no longer brings the panel to the front or expands a minimized group. The dock's rows act
  on the clicked panel. The Menu key, Shift+F10 and a locked workspace keep the menu they had.
- The same goes for a tab behind the shown one in the flyout of a collapsed column. Its menu has no Collapse to Icons
  row, and the flyout keeps the panel it shows.
- `DockGroup::behind_menu` gives the rows, and `DockGroupOutput::item_panel` names the panel a picked item row
  (`PanelRow::Item`) acts on. A command row does not set it and runs in the shown panel's scope, so a host's command has
  to name the panel behind itself.
- With these rows a dock group's strip shows a tab on a primary press only, as document tabs do. A middle click there
  no longer shows a tab; it closes one that can be closed (for a panel, with `DockConfig::tab_close_buttons`). A strip
  without these rows (a locked workspace, a host without `DockConfig::tab_context_menu`) keeps
  showing a tab on any press.

### craft-ui-patterns: a preset browser can forget the row its keys were on

- `PresetBrowser::lead_version`: when a host gives another value, the browser starts its lead over, so no row stays
  marked after the host clears the selection. The list stays scrolled where it is and keeps the key focus.

### craft-draw: Space moves the anchor during a Convert Point drag

- Holding Space while `BezierTool::Convert` or `DirectConvert` drags handles out of an anchor moves the anchor with its
  handles, as Add Anchor's drag does. The move is `PathEdit::Convert`'s new field `by` (`PathEdit::convert_moved`). A
  host that applies the edit itself must first move the anchor and both handles by `by`; `out` includes that move.

### craft-font-catalog, craft-font-manager: a family's names keep their languages, and Traditional Chinese its own

- The font picker shows a family's name in the script of the interface. A Traditional Chinese interface showed the
  Simplified name of a font that listed it first under another tag (`zh-SG` before `zh-MO`), and a Latin Serbian one
  the Cyrillic name. Without a name in that script the picker still shows the language's other name.
- `FaceInfo::localized_families` also lists a language in which the name equals `FaceInfo::family`, except English, so
  an app can tell it from a language the font has no name in. A language that only repeats the English legacy name of
  one weight (`Roboto Light`) is listed with the family name. An app that reads the list as names that differ from the
  family compares each with `FaceInfo::family`.
- A legacy name stays out of the list when the typographic records name the family in the same language under another
  region (`de-AT` beside `de-DE`) or in its usual script without naming it (`sr-RS` beside
  `sr-Cyrl-RS`). Simplified and Traditional Chinese count as two languages, and so does a language in a region that
  writes it in another script (`sr-ME` beside `sr-RS`).

### craft-host: a scripted picker save respects a refused path

- `ScriptedFiles::failing_writes` also refuses `Files::save`: the save answers `Picked::Failed` with the error's message, and
  the path keeps its bytes. The save used to write the path and answer `Picked::Saved`. A test that saves through a picker
  to a refused path now gets the failure.

### craft-host: background jobs have a larger stack

- `ThreadJobs` gives each job's thread an explicit stack size, larger than the platform default, so a job that reads a
  document has more room before the app runs out of stack. Apps change nothing. `RUST_MIN_STACK` no longer sets the size of these
  threads.

### craft-svg: the nesting limit measures the markup in an entity's value as XML readers do

- `guard::prescan` and `guard::deeper_than` hold the elements that a file's entities build to the nesting limit. An
  entity whose tags do not balance, which XML does not allow as an element's content, is over the limit: `preflight`
  and `tree` refuse a file that declares one with `TooDeep`.
- `guard::entities_expand_past` and `guard::entity_holds_markup` also count the entities a file declares as parameter
  entities.

### craft-svg, craft-pdf: embedded SVGs share the attribute, node and entity limits

- With `ImageResolver`, `image_resolver` and `ValidatedImageResolver`, the SVG documents embedded in a drawing's `<image>`
  data URLs may together come to `Limits::attribute_work` and `Limits::xml_nodes`, as they already did for
  `Limits::entity_bytes`. Each document had as much for itself. The drawing around them keeps its own.
- `ImageUsage` counts an embedded SVG that needs more than the ones before it left in `svg_limit_images` and
  `svg_resource_limit_images`. One that is over a limit on its own still counts in `invalid_svg_images`, except that a
  document with more nodes than are left counts with the first two, however many it has.
- `tree::EmbeddedAllowance` is new, for a caller that resolves data URLs itself. Its `check_text` checks an embedded
  document as `tree::check_text` does and takes what it costs from an allowance for all of them.
- The embedded SVGs of a drawing that craft-pdf's `write::svg` writes share the entity, attribute and node limits too. All of
  them together may hold `write::svg::Limits::xml_nodes` nodes, 100,000 by default, and one past that is left out. An
  app whose drawings embed larger SVGs has to raise it. `write::svg::Document::omitted_svgs` is new: how many embedded
  SVGs a drawing leaves out, for a limit or because they are malformed. An image whose data URL can't be decoded isn't
  counted.
- craft-pdf's `write::svg` holds an SVG in a `text/plain` data URL to the limits also when its root element comes after the
  first 4 KiB. Such a document was read without them, and without the caller's style sheet, which the other embedded SVGs
  get.

### craft-svg: the entity limit counts the names a reader compares, and embedded SVGs share it

- `guard::entities_expand_past` is also true when an XML reader would take more than 2^28 steps to find the entities a
  file refers to, however little their values hold. Each reference takes a step for every declared entity, and a step
  for every 8 bytes of the names as long as its own. `preflight` and `tree` refuse such a file with `Entities`, whose
  message now names both limits. A file that declares 250 entities with short names may refer to them about a million
  times.
- The SVG documents embedded in a drawing's `<image>` data URLs share one allowance for their entity references, of
  `Limits::entity_bytes` and those steps, with `ImageResolver`, `image_resolver` and `ValidatedImageResolver`. Each
  document had an allowance of its own. `ValidatedImageResolver` reads an embedded document a second time when it
  repairs an image URL in it, and that read takes from the allowance too. So does a document left out after its
  entities were expanded, such as for `Limits::tree_depth`.
- `ImageUsage` counts an embedded SVG that needs more than the ones before it left in `svg_limit_images` and
  `svg_resource_limit_images`. One that is over the limit on its own still counts in `invalid_svg_images`.
- There is no API change.

### craft-svg: the attribute limits count an entity's elements at each reference

- `guard::too_wide` adds the attributes in an entity's value each time the file refers to the entity, as an XML reader
  builds those elements again. It counted them once.
- An entity that ends inside a tag with attributes, which XML does not allow, is over the limit where it is referenced.
- `guard::too_wide` and `guard::entity_holds_markup` are true of a file that declares an entity whose name is longer
  than 256 bytes. `preflight` and `tree` already refused these files.
- `guard::entities_expand_past` and `guard::too_wide` refuse entities that refer to one another more than 16 deep in
  whatever order the file declares them. In some orders they counted such entities as if they were not that deep.

### craft-svg: the entity limit counts references to empty entities

- `guard::entities_expand_past` is also true when a file's entity references, multiplied by the entities it declares,
  come to more than 2^28. An XML reader goes through the declared entities at each reference, and a reference to an
  entity with an empty value added nothing to the limit. `preflight` and `tree` refuse such a file with `Entities`. A
  file that declares 250 entities may refer to them about a million times. There is no API change.
- References to `&amp;`, `&lt;`, `&gt;`, `&quot;` and `&apos;` add nothing to `guard::entities_expand_past` and
  `guard::too_wide` in a file that declares these entities, as an XML reader does not use the declared values.

### craft-xml: a DTD's names end at XML's own white space

- `dtd::parse` ends names only at a space, tab, carriage return or line feed, so a name keeps the other characters that
  XML allows in it.
- `dtd::parse` returns an error for a declaration whose parts are separated by white space that XML does not have, such
  as a no-break space. It read such a declaration as if it had an ordinary space.
- `dtd::parse` reads no declaration, comment or parameter entity reference inside a processing instruction, and returns
  an error for a processing instruction that does not end.
- `dtd::parse` reads a `<!--` in a quoted string as text. It took it for the start of a comment.
- `dtd::parse` expands no parameter entity reference inside a quoted string. An entity's value is expanded where the
  entity is referenced. A referenced value that held the string's quote ended the string early.

### craft-xml: a limit on the problems that validation lists

- `dtd::validate` lists at most 10,000 problems and 16 MiB of text. A document with more gets one last problem, with an
  empty path, which says that the rest of the document wasn't checked.
- A message shows at most 500 characters of a content model and of an element's children. A longer list ends in `…`.
  When the list of children is cut, the message also names the first child that doesn't match, or says that
  more is needed after the last one.
- When the document can't be read, the message shows at most 500 characters of the error.
- `dtd::validate` reports a missing attribute once when the DTD declares it more than once.

### craft-openpgp: `pgp` 0.23.1 and `rsa` 0.10.0, whose advisories are fixed

- craft-openpgp uses `pgp` 0.23.1 instead of 0.21.0, and craft-pkcs7 and craft-smime use `rsa` 0.10.0 instead of
  0.10.0-rc.18. This removes the versions of `crypto-bigint`, `rsa` and `curve25519-dalek` that RUSTSEC-2026-0387,
  RUSTSEC-2023-0071 (CVE-2023-49092) and RUSTSEC-2026-0620 are about.
- `secret::read` returns `Error::Unreadable` for a file with a secret part that can't be read or that no signature
  binds. Before, that part was left out, and the key could be reported as protected.
- A Public key is read without a subkey that can't be read. Before, some faults in a subkey left out the whole key.
- A version 4 Public key with a subkey of another version isn't read (RFC 9580 §10.1.3). Before, a version 6 subkey was
  kept and others were left out.
- A block of Public keys with a packet of partial or indeterminate length in it isn't read: the limit on the number of
  packets didn't count what followed such a packet.
- An app that pins a release candidate of `rsa` 0.10.0 needs to move to 0.10.0.

### craft-openpgp: revocations and secret keys that reading missed

- `secret::read` returns `Error::Unreadable` for a file with a public subkey that can't be read or that no signature
  binds, and `Error::SeveralKeys` for one with more packets after the end of its key, such as a Public key. Before, a
  revocation there was left out, and `can_sign` could be true for a revoked subkey.
- `secret::read` also returns `Error::Unreadable` for a file with a signature that can't be read, or with a revocation
  by the key itself that doesn't check, such as one after another part of the key than the one it is for. Before, both
  were left out.
- `can_sign` is false when the primary key is revoked.
- When a key holds the same subkey more than once, a revocation on any copy counts. Before, it could be missed.
- `KeyRing::insert` takes a subkey's revocation from a copy of the key that lacks the signature binding the subkey.
- `secret::holds_secret` finds a binary secret key that comes after data of partial length, such as an encrypted
  message.

### craft-openpgp: revocations of old versions and after the end of a key, and the size of a joined key

- A revocation of signature version 2 or 3 by the key itself counts, for the key, a User ID or a subkey, in Public keys
  and in `secret::read`. Before, a Public key with one was read as not revoked, and `secret::read` refused the file. A
  malformed one leaves out the key, as one of version 4 does.
- `PublicKey::parse`, `parse_autocrypt` and `keys_in_message` leave out a key with a revocation that names the key as
  its issuer, or a malformed one, after a packet that ends the key: a trust packet, which old key rings have, or a User ID
  after a subkey. Before, the key was read without it. A key that another revocation revokes whole is still read.
- An address that two User IDs of a key hold is the key's until the later of their self-signatures ends. Before, the first
  one decided.
- A kept signature has nothing in its unhashed area, which isn't signed, but the subpackets that name its issuer and a
  subkey's signature back to the primary key. `KeyRing::insert` could join copies of a key into one whose `to_bytes`
  `PublicKey::parse` refuses as too large. It now adds only the revocations of a copy, with the
  certifications that take one back if they fit, when the two are too large together.

### craft-openpgp: repeated User IDs and subkeys, and malformed signatures, in Public keys

- When a key holds the same User ID more than once, a revocation on any copy counts, unless a newer certification on
  any copy takes it back. Before, the address could stay in `PublicKey::addresses` and `KeyRing::for_address`.
- A User ID or subkey that a key holds more than once is kept once, with the newest self-signature and the revocation
  found on its copies. Before, the copies took up the room for User IDs and subkeys, and `KeyRing::insert` could leave
  out a new subkey of the owner.
- A signing subkey keeps working when its newest binding signature lacks the subkey's signature back to the primary key
  and another of its binding signatures has it. The newest one still says when the subkey ends and whether it signs.
  Before, `KeyRing::insert` could take a copy's binding for the newest one, and the subkey's signatures no longer
  counted.
- Of a subkey's binding signatures made in the same second, one that doesn't let it sign counts, then the one that ends
  first, whatever order they come in. Before, it was the last one, and a copy of the key could change it.
- A signing subkey whose signature back to the primary key uses MD5 no longer signs for the key.
- `PublicKey::parse`, `parse_autocrypt` and `keys_in_message` leave out a key with a malformed revocation after a User ID
  or a subkey, as they did for one after the primary key. One after a user attribute or a subkey that can't be read is
  passed over.
- A key is read, and told as revoked, when a revocation of the whole key checks and another one is malformed. A
  malformed signature after the primary key that is no revocation is passed over. Before, both left out the key.
- Each key of a binary block is read by itself. Before, a key could be left out because the one after it can't be read.
- The documentation says that a revocation made by a Revocation Key (RFC 9580 §5.2.3.23, deprecated) is passed over.

### craft-svg: a drawing with many gradients opens in time that grows with their number

- `vendor/usvg` is a copy of usvg 0.48.1 that lists the gradients, patterns, clip paths, masks and filters of a drawing
  without comparing each with every one before it, and reads the content of a shared one once. The lists and their order
  are the same. An app gets it with
  `usvg = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }` in its own `[patch.crates-io]`.

### craft-svg: long styles are read in time that grows with their length

- `vendor/simplecss` is a copy of simplecss 0.2.2 whose parser reads a long style sheet or `style` attribute in time
  that grows with its length. A sheet keeps at most 4,000,000 rules and declarations, and `StyleSheet::truncated` tells
  whether it left any out. An app gets it with
  `simplecss = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }` in its own `[patch.crates-io]`.
- `tree::parse` and `tree::text` give `Error::Stylesheet` for a drawing whose style sheets hold more than that, instead
  of a result with styles missing, and for one with too many sheets to put in order. The new
  `tree::check_text` counts a style sheet of the caller's own too, and `craft_pdf::write::svg` uses it. An embedded SVG
  left out for this counts in `ImageUsage::svg_resource_limit_images`.
- `paths::import` and `tree` read a style sheet of many at-rules once.

### craft-doc: several layers of a `.pcraft` document from one opened bundle

- With `pcraft-pixels`, `PcraftLayers::open` opens a bundle and reads its manifest once, and `layer_rgba` then reads one
  layer at a time. One set of `Limits` covers the manifest and every layer read, so an app that combines layers can cap
  the bytes read for the whole document with `max_total`. `pcraft_layer_rgba` opens the bundle again on every call.
- `Masks::Enabled` leaves out a layer mask that is turned off without reading its pixels.
- `PcraftLayers::open_with_cancel` takes one cancellation callback for the opening and every read.
- Every call that reads a `.pcraft` bundle opens its ZIP archive once. It opened the archive twice before.

### craft-svg: the checks before parsing read a damaged document type once

- `guard::prescan` measures a file's document type once, so a damaged file does not make it read the same text again
  and again. `guard::prescan` also ends a comment, and `guard::too_wide` a processing instruction, where XML readers do.

### craft-svg: the entity limits read entity names as XML readers do

- `guard::entities_expand_past` and `guard::entity_holds_markup` end an entity's name where XML readers end it, so an
  entity counts under the name that the file's references use. There is no API change.

### craft-pathops: an inset with Bevel joins keeps the shape

- `offset_path` and `try_offset_path` no longer drop a whole island of an inset when its middle lies in the space a
  bevel join leaves at an inward corner. The same goes for a miter join past its limit, for holes when a shape grows,
  and for the space past the butt end of an open path that runs into its own loop.

### craft-draw: a line's side handles change its thickness

- `LineLook::with_sides` puts a handle on each side of a line shown in a `TransformBox`. A drag of one is reported as
  `TransformBoxOutput::line_side` (`LineSideDrag`) for the host to commit, as a free end's is. With side handles, the
  line has no round mark at its middle, and its outline no drawn-only squares.

### craft-ui-patterns: a form's range row can be empty while it is disabled

- `Param::blank_when_disabled` leaves the number field of a disabled range row empty and hides its slider thumb. The row
  keeps its value and shows it once it is enabled. A row whose slider opens in a popup (`popup_slider`) is unchanged.

### craft-ui: a floating window's tabs and icons open the docked menus

- With `DockConfig::tab_context_menu`, a right click on a tab of a floating group opens the short tab menu a docked tab
  has, and the icon menu of a floating window collapsed to icons ends with the host's `DockPanels::tab_rows`. The panel
  menu button keeps the full menu. An app with the option off sees no change in these menus.
- Show All Menu Items in the icon menu of a collapsed column shows the rows the host hid. Until now it did nothing.

### craft-barcode: Code 128 and QR Code symbols from text

- New crate, `craft`'s `barcode` feature. `code128` gives the dark bars of an ASCII text and `qr` the dark modules of a
  QR Code, both on a grid of modules with the quiet zone included, so an app draws them as its own shapes at any size.
  Text a symbol cannot carry is an error that says why.

### craft-artcraft-account: an app can erase the picture records of an account

- `Records::erase` deletes an account's records of pictures, with their descriptions, while no other window can change
  one and write it back. It returns how many records stay: those of pictures that are not done yet or that a window
  works on, and damaged ones. An app that deleted the files in the records folder itself calls this instead.
- A window that could not save its last change of a finished picture's record no longer writes that record back after
  another window deleted it.
- `Records::erase` and `Records::open` also delete the staging files that a crash left in the records folder. Such a
  file could keep a description for good. `Records::open` leaves them, without an error, while another window changes
  a record or when they cannot be deleted.

### craft-artcraft-account: making a picture from a description

- The new feature `generate` (`artcraft-account-generate` in `craft`) adds `ArtCraftAccount::generator` and the module
  `generate`: the models to choose from, the price of the chosen settings, one paid request for each press, and the
  finished picture marked private and saved as a file. It is off by default.
- `Records` keeps a record of each picture in the suite folder, and it is written before the paid request. After a
  restart `Generator::unfinished` lists the pictures that are still being made or not saved.
- No call repeats the paid request. When its answer is lost the job is `JobState::Unsure`, and
  `Generator::candidates` looks for the picture.
- While the system does not give the file of a record, `Generator::submit` returns `NotSent::Record` and sends nothing,
  and `Generator::adopt` returns an error of kind `Storage`. A damaged record holds up neither.
- `Clock` has a new method `date` with a default, and `AccountConfig` has the new fields `generate_timeout` and
  `made_picture_timeout`.

### craft-artcraft-account: unfinished pictures without a session, and a cancel while the connection opens

- `Records::unfinished` lists the pictures with work left without a session, also those whose row the person removed. An
  app that decided from `Records::jobs` at its start whether to go on with a picture calls this instead, since `jobs`
  leaves the removed rows out.
- `Records::open` no longer deletes the record of a row that was removed 30 days ago while that picture has work left,
  such as one that was paid and not downloaded.
- `Generator::submit` looks at the cancel, the age of the approval and the permission once more when the connection for
  the paid request is open. A cancel that came while the connection was opened did not stop the request before.
- The crate needs `ureq` 3.5 or later.

### craft-suite-account: a token refresh does not undo a sign-out that was cut short

- `Store::discard` writes the account's tombstone to the list before it removes the token, and takes the row off the list
  after that. When the app ended in between, or the list could not be written, a token refresh that was under way stored
  its token and signed the account in again. It now gets `Error::StaleGeneration`. The next sign-in or `discard` clears
  up the row that was left.
- When the keychain refuses the sign-out, the list is put back, and the account and its refreshes go on as before.
- `Accounts::locate` answers `Located::Tombstoned` for a row that has a tombstone at its generation or a later one. It
  answered `Located::Active`.
- `Store::accounts` lists such a row at the generation it had before the sign-out started.
- `migrate::adopt` stores the token of the session file for such a row when its own is gone, and leaves the accounts in
  use as they are.
- `migrate::adopt` returns `Error::StaleGeneration` when another application signs an account that is not on the list in
  or out at the same time. It stored the token of the session file over that change. The file stays for the next call.
- `migrate::adopt` also returns it, and leaves the file, when a sign-out that is cut short removes the token of an account
  on the list after the keychain was read. It deleted the file, which then held the only session.

### craft-suite-account: a portable folder and the installed apps keep separate sign-ins

- A portable folder (`ArtCraftSuite`), and a folder `ARTCRAFT_SUITE_DIR` names, has its own keychain entries, which the
  apps of that folder share. Signing in to the same account in both places used to overwrite the other's token, and
  signing out in one removed it for both. `Store::at` and `Store::open` follow the folder, so apps change nothing.
- Nobody is signed out by the update. The first time such a folder uses an account an earlier build signed in, the token
  is copied to the folder's own entry, on each computer the folder is used on. The earlier entry stays for the installed
  apps, and nothing removes it when they do not use it. The copy is of the token the earlier entry holds at that
  moment, which is a newer one when the installed apps signed in again since. It is the same session on the server, so
  the first place that ends it, by a sign-out or by a new sign-in that replaces it, ends it for both.
- `migrate::adopt` removes an app's own session file only after the folder's own entry holds a token. When the
  token can't be copied there, also because the folder can't be written or locked, it returns an error and the file
  stays. Without a usable keychain it still returns `Adopted::Kept`. An app that signs the person out while its file is
  still there removes the file too.
- The folder's id is in the new file `keychain-entries.json` beside `accounts.json`. A portable folder that is moved
  stays signed in. On one computer, a copy of the folder shares its entries.
- Update all apps of a portable folder together. An updated app and an earlier one there share the account list but not
  the tokens: a sign-in, a refresh or a sign-out in one leaves the token of the other as it was.
- `paths::keeps_own_entries` says whether a folder has its own entries. A `TokenStore` gets the folder's id, a dot and
  the account handle for them. A portable folder that is a link to the platform's suite folder is that folder.
- An account list or a session file that grows past its size limit while it is read is refused.

### craft-imaging: RAW Develop's filmstrip takes a raw that finished loading later

- `RawDevelopWorkspace::push_item` adds a tile while the workspace is open, so an app can show the first of several raws
  without waiting for the others. If there was no filmstrip, the shown raw becomes the first tile and is selected alone.
  The raw shown and the undo steps stay, and the new count is announced.

### craft-draw: the Curvature Pen's Alt works on finished paths

- An Alt click on an anchor of a finished path toggles it between smooth and corner, as a double-click does, and an Alt
  drag moves it as a corner. An app that maps `PathEdit::MoveCurvature` to a command of its own must read its new
  `corner` field, or the anchor stays smooth on release. `PathEdit::move_curvature_corner` makes one.

### craft-imaging: the Magnetic Lasso drags the selection it is pressed in

- With no outline open, a plain New press inside the selection drags it as the Lasso's does, and a click there is a zero
  move, which the app takes as Deselect (photocraft#33368). Before, it started an outline.
- A double-click on the outline's start closes it with the first press; the second press neither starts a selection
  drag nor clicks inside the new selection.
- `MagneticLassoTool::snapping` sets what the dragged selection snaps to, as the other selection tools' does.

### craft-artcraft-ui: a panel with the person's own pictures

- `LibraryPanel` lists the pictures and folders of the signed-in ArtCraft account as tiles, with Load More and a menu of
  folders. Place, Enter or a double click on a tile asks the app to place the picture in the document.
- It has a state for signed out, a sign-in that ended, loading, an empty list, a failed or refused reading and no
  connection, says how many pictures could not be read and how the placing of a picture goes. A screen reader is told
  each change once.
- The app reads the lists, loads the small pictures that `LibraryState::take_wanted` lists, and does what each
  `LibraryAction` asks for. The panel keeps 200 small pictures, or as many as are in view when that is more, and empties
  its state when the account changes.
- Its words are in the new set `LibraryWords`.

### craft-menu: the Keyboard Shortcuts table keeps its width under a few short tabs

- The table takes its share of a dialog that its buttons make wider than the table, the detail pane and the header.
  With `Options::area_tabs` and one or two short areas it was as narrow as its column headings, and the shortcuts and
  the add buttons had no room. Apps change nothing.

### craft-menu: an open Keyboard Shortcuts dialog follows the app's rules and options

- When `Options::visible`, or an `Area`'s `rows`, `order` or `tree_rank`, answers differently than on the last pass, the
  table shows it at once. It kept the old rows until something else, such as a search, rebuilt them. The same goes for
  `sort_by_label`, `clicks`, `fixed` and the interface language.
- Show adds and drops its entries as those rules answer. It kept the entries the dialog opened with. When the area on
  screen goes, the dialog moves to the area that lists the selected command, or to the first one. A `ShortcutsPage`,
  which has no Show, stays on its area.
- A recording ends when its cell leaves the table, because a rule hides the row or a click moves to or from the Mouse
  column. With `CellEdit::Pending`, a chord waiting in a row that no area lists any more is dropped, unless the row is
  still on screen.
- The arrow keys go on from the shown category, and not from its old place, when entries or `fixed` rows come, go or
  change places.

### craft-ui-patterns: a number row that never holds its dialog back

- `Param::clamp_quietly()` holds a typed number to a plain number row's bounds without the range alert, so the same
  Enter answers the dialog.
- `Param::unreadable_as(value)` gives text that is no number, empty text included, a value: the field shows invalid while
  it is typed, and OK and Enter stay available (`NumberField::unreadable_as`, `NumberCodec::unreadable_as`). Both options
  are off by default (photocraft#27906).
- `Codec::misreads` tells a text part to show such a draft invalid. The default never does, so other codecs are unchanged.

### craft-ui-shell: the screen mode follows the window out of full screen on Wayland

- When the window system takes the window out of full screen on Wayland, `AppShell` sets its screen mode to Standard, and
  a presentation page no longer holds full screen. The shell kept its full-screen layout there, and choosing full screen
  again did not reach the window.
- Full screen chosen again right after it was left stays on when the window reports the shell's own exit late, if the
  window is back in full screen within a second. The report counted as an exit by the window system.
- When that report comes more than a second late, the screen mode becomes Standard and the window is sent out of full
  screen with it. The window could return to full screen and stay there with the Standard layout.

### craft-dialogs, craft-settings, craft-control: a written file counts as saved when only its folder can't be flushed

- On macOS and Linux a save flushes the file, puts it in place and then flushes the folder. When only the last step
  failed, `Files::save` answered `Picked::Failed` and `Files::write` returned an error, though the new file was there.
  They now answer `Picked::Saved` and `Ok`, and the log says that the save may not survive a power loss.
- `Profiles::export` returned an error for the same case and now returns `Ok`.
- So does `write_connection`: the error made an app stop its agent server after the connection file was published.

### craft-dialogs: a file dialog that can't be used no longer asks for Linux packages on macOS and Windows

- `UnavailableWords::sentence` names the packages to install (xdg-desktop-portal, libdbus, zenity) only on Linux and the
  BSDs. Elsewhere, and in the in-app chooser after a dialog that did open, it is the new text
  `fileService.unavailableNoInstall`.
- The in-app chooser that replaces a refused Save panel starts with the name, the folder and the file type the user gave
  that panel. It started with the request's own before. A leading space in that name is kept.
- A Save in the in-app chooser starts on the file type of the suggested name, as in a system panel, instead of the first.
- The in-app chooser lists `backup.tar.gz` under a type with the extension `tar.gz`.
- A Save in the in-app chooser asks before it replaces a file that the picked type leaves out of the list. It no longer
  asks about a listed file when the type's extension goes onto its name and another file is written. A file that appears
  after Save is pressed in the chooser, and before the app takes the answer, is asked about too.
- Forgetting a save closes its Replace question on the app's dialog host, and no question or second panel opens for a
  save forgotten while its answer is settled.

### craft-draw: the shape gear serves the Ellipse tool

- `BoxConstraintsPopover::kind` words the gear for its tool: for `ShapeKind::Ellipse` the Square radio reads "Circle
  (draw diameter or radius)" and stores the same constraint.
- `BoxConstraintsPopover::path_options` leads the popover with the path Thickness and Color;
  `BoxConstraintsOutput::path_options` and `pick_color` report their edits. Without it the popover is unchanged.

### craft-ui-contract: a painted pointer keeps the white parts of its icon

- `PaintedCursor::Tool` and `PaintedCursor::PointerTool` draw the plain white parts of an app's or an icon pack's icon in
  the color of the pointer's halo. They drew them in the mark color, so a white page with black lines was a solid box and
  a line with a white edge was as thick as its edge. In such an icon a pale color is a shade between the two, and a fill
  registered with `AppIcons::with_fills` is left out of the pointer painted in the window, as it is of the cursor image.
- An icon with no plain white, whose unclassed parts are all white, or with a pale `accent` part looks the same as before.

### craft-ui-contract: Tab hides and shows the panels after a flyout closes or the panels come back

- With `RootEnv::tab_toggles_chrome`, a control that a press had focused still leaves Tab to the panels after a flyout,
  a menu or the menu bar gave it the focus back. Tab went on to the next control of the panel. A control the keyboard
  reached still passes the focus on.
- A floating window that the shell hid and shows again takes no focus: with the panels, after a screen mode that shows
  the document only, and after a page closes. It took the focus from the document canvas. A window the app opens with a
  key still takes it, also when the same key shows the panels.
- A floating window that the shell hides after a press focused a control in it gives the focus back to the canvas or to
  nothing, no longer to another control the focus was on before. Closing the window still gives that control the focus.

### craft-ui-contract: a window's focus is known on Wayland

- A footer button with `FooterButton::armed_after` can be clicked on Wayland, and wherever else the platform tells no
  window position. Its delay never counted there, so the button stayed disabled.
- The delay of `FooterButton::armed_after` no longer counts time in which the window drew no frames before the footer
  was shown, before the window got the focus back, or while a pointer button, Enter or Space was held. An idle window
  could open a question with the button already enabled.
- `DocumentWindow` reports `focused` and `focus_gained` there, and `DocumentWindow::in_list` makes the focused window the
  list's active one.
- `WindowHost::focused` is new: whether a window has OS focus, without the position that `WindowHost::facts` needs.

### craft-atomic: a new file on a volume without hard links is never partly written

- `write_new` and its variants rename the finished file into place on a volume without hard links (exFAT, FAT, some
  network shares), over an empty file that holds the name. They copied the content into the new file, so a reader could
  see a part of it, and a crash could leave a part. The copy stays for a volume that refuses the rename too.

### craft-print: list every paper size of a Windows printer

- `windows_paper_sizes(printer)` lists the sizes in the driver's PrintCapabilities as `WindowsPaperSize`, up to 1024.
  Sides under 1 inch are included, and no margins are read. A custom size, the PostScript custom size included, has the
  size of the paper in the user's Printing Preferences and is marked `custom`. It is left out when the driver gives no
  usable size for those settings, and a roll is left out when their paper does not have its fixed side. Sizes with a
  side that is missing, zero, negative or over 200 inches are left out too. It returns `None` on other systems and when
  the driver can't be read. `printer_papers`, `windows_paper_choices` and `windows_paper_catalog` give the same
  results as before.
- `mac_custom_papers` gives a space for each Unicode line or paragraph separator inside a paper's name.

### craft-ui-widgets, craft-text: a press elsewhere lets go of letters in a strict number field with no report

- A `NumberField` with `strict_decimal` and `cancel_rejected_submit` reports text that is no number in
  `NumberOutput::invalid_entry` only when Enter refused it. A press on another control reported it too, though Tab did
  not. A field with `invalid_entries` still reports both.
- `TextOutcome::refused` tells a component that Enter met such text and the part let go of it.
- The type bar's size field puts the size back and reports letters on Enter only in points. In another unit the text stays
  in the field, marked invalid, as before (photocraft#28396).

### craft-draw, craft-ui-widgets: the transform fields can step by their unit, and a step no longer stalls

- `TransformFields::length_steps` sets what an arrow key, a wheel notch or a scrubbed point changes X, Y and a length W
  or H by, for each field's own unit. With `UnitKind::step`, a field in centimeters moves by 0.1 cm and one in
  millimeters by 1 mm. Without it the fields move by one whole unit, as before.
- An arrow key moves a field whose value lies just below or above the next step. X at 100.7 pixels, shown as 101, used
  to stay there however often Up was pressed. A side too thin to show still takes no such step.
- Up and Down that arrive in one frame both apply, so the field ends where it began. An arrow key that takes a running
  wheel turn back to the value it began from applies too.
- A wheel turn that begins in the frame another one ends, or in the frame of an arrow key, is no longer canceled.
- A W or H left at 0 takes the next value, stepped, typed or dragged. The box used to stay collapsed.
  It also opens after the app moved it or an undo made it flat again.
- `NumberOutput::stepped` reports that a key, a step button or an assistive step ran in the pass and that no value was
  set whole after it.

### craft-color-ui: a No Color paint chip lists the recent colours and swatches

- The popover of a `PaintChip` with no paint shows the host's `recent` colours and `swatches`, as it does for a solid
  paint, and a pick sets that colour. Its No Color page was empty. Apps change nothing.

### craft-theme, craft-ui-contract, craft-ui-widgets, craft-color-ui, craft-layers: disabled controls stand apart at high contrast

- At high contrast a disabled control has a broken outline in place of its solid edge, and no solid fill. That covers
  buttons, icon buttons, fields, check boxes, radio buttons, switches, lamps, segments, tabs, menu and list rows,
  ratings, calendar days, radial menu items, and controls that show data, such as a swatch or a gradient. The knob of a
  slider or a switch is hollow, a link loses its underline, and a disclosure triangle is an outline. A toggle that is on
  has a second, whole line inside the broken one. A disabled button used to look almost like an enabled one, since only
  its color changed. Standard contrast is unchanged.
- `text.disabled` is held to 4.5:1 at high contrast on the background, panel, chrome, raised, sunken, title and control
  surfaces and on the disabled fill, so a disabled label can be read. Enabled text is held to 7:1. A disabled label on a
  selection or on the canvas takes `StyleCx::disabled_ink_on`, which moves the ink where it does not read.
- A disabled segmented row outlines each segment, and a disabled calendar has one outline around it. A tinted button
  loses its tint while it is disabled. A disabled part of a selected list row is in an ink that reads on the selection.
- The outline follows a round or many-sided control, such as a round swatch or a color wheel.
- A split button with one disabled half shows that half's outline, label and chevron in an ink that reads on the
  button's own fill.
- `Draw::disabled_outline`, `Draw::disabled_outline_in` and `StyleCx::disabled_surface` give the same look to a part that
  a component paints itself.

### craft-ui-contract, craft-behavior: the mouse pointer no longer covers a tooltip

- A tooltip opened by a hover stands clear of the mouse pointer: under the pointer's picture, or over the control when
  there is no room below. It used to hang at the control's lower edge, or start at the pointer with
  `TooltipAt::Pointer`, so the arrow lay over its text. It stays where it opened while the pointer moves on the control.
  A tooltip opened by keyboard focus keeps its place at the control. A card painted with `TipStyle::paint` clears the
  pointer too. One that fits whole on neither side of the pointer's picture stays where it was before, and the pointer
  can cover part of it.
- `runtime::cursor::PointerExtent` is the room kept for the pointer. The default fits the standard arrow and hand. A
  host that knows the size of the system's pointer sets it in `RootEnv::values` with `PointerExtent::new`.
- `PlaceRequest::avoid` and `Place::avoiding` name a rect at the anchor an overlay stands off where it would cover it.
  Its body is offered the room past that rect.
- `overlay::Placement` also holds the `size` the overlay was given and the `anchor` it hangs from, which reaches out to
  the avoided rect when the overlay stands off it.

### craft-artcraft-ui: the Generate Image panel

- `GeneratePanel` makes a picture from a description. It shows the account and its credits, the form with the model, the
  shape and the size, the price above Generate, the picture under way or just finished, and the recent pictures with
  what can be done with each. The app gives it a `GenerateView` and one `Draft`, and gets a `GenerateAction` back.
- Generate has the price in its name. It is disabled, and says why, while the price is not known, while another picture
  is being made, and while it is not known whether ArtCraft started the last one. It takes no press for half a second
  after a press or a new price, so that a double click makes one picture.
- `SendDialog` asks before a description is sent. `StopWaitingDialog`, `NewTryDialog` and `QuitDialog` ask before the
  person gives something up. `PermissionRow` shows the permission to send and turns it off.
- `AccountNotices` also shows the notices about the connection and the credits: not enough, used and low.
  `AccountNotices::still_out_of_reach` announces the connection notice again after a try that failed.
  `SignOutDialog::not_private` adds that a new picture may still be visible to other people.
- `WebPage::AboutCredits` is a new page to open. An app that shows the panel needs its address.

### craft-ui-widgets: a text hosted in a notice keeps all its lines

- An inline or card `Notice` measures the components of `Notice::content` at the width they are shown across. A hosted
  text that wraps there used to lose every line after the first.
- A `Text` that is measured for a room of a given size wraps at the width of the room.

### craft-text: the Paragraph controls report refused entries

- `ParagraphControlsOutput::out_of_range` reports a number typed into an indent or space field that was clamped to its
  range, for the host's alert. With `ParagraphControls::invalid_entries`, Enter also lets go of text that is no number
  and `ParagraphControlsOutput::invalid_entry` reports it. A host that uses neither sees no change (photocraft#31463).

### craft-artcraft-ui: the ArtCraft account screens

- New crate, `craft::artcraft_ui` behind the feature `artcraft-ui`. `SignInDialog` shows the code to compare with the
  browser page, counts down the time left and says what went wrong. `IdentityDialog` asks "Is this you?" before a
  sign-in is saved. `AccountPage` and `AccountRow` show the account, its credits and a link to buy more on the website.
  `SignOutDialog` signs out, or removes the sign-in from the computer when ArtCraft cannot be reached, and says when
  the computer did not remove it.
- The notices for a balance that is not known, a sign-in that ended, a locked password storage and a sign-in from
  another Craft app show one at a time under the account and are announced once.
- The screens take plain data and report the button pressed. A press that an automation client injected asks the app for
  nothing. It can still cancel a dialog, choose Not Me or dismiss a notice.

### craft-ui-widgets, craft-ui-panels: buttons at the start of a dialog's footer are as high as the others

- A `Button` shown in the footer content of a dialog, at the start edge of the button row, has the height of the
  dialog's buttons. It used to be lower. Buttons of a footer in a column are unchanged.

### craft-menu: rows with an exact letter, a shared letter or none

- `MenuBarUi::fixed_mnemonics` names the exact letter of a row, or `None` for a row with no letter. Rows of one menu may
  hold the same letter: typing it moves to the next of them, and Enter runs the row it is on.
- `craft_keymap::mnemonic::assign_own` and `Own` assign such letters, and `MenuItem::mnemonic` takes an `Own` as well as
  a `char`.

### craft-ui-widgets: notices with a dismiss button, and primary and loading notice actions

- The dismiss button of a `Notice` no longer makes its first line higher, so the padding above and below a message is
  the same with and without the button.
- `NoticeAction::primary` fills an action's button as the card's main one.
- `NoticeAction::loading` dims an action's button and shows a spinner in it while its work runs. The button keeps the
  focus, ignores presses and reports busy to a screen reader.

### craft-ui-widgets: `IconButtonShape::Glyph`

- An icon button of this shape is as wide as its glyph, and a ghost one has no fill, so it ends where the text and
  controls of its panel end.

### craft-ui-contract, craft-ui-widgets: `Row::center_line` centers in the row's least height

- A row with `Row::least_height` and `Row::center_line` sets its children in the middle of that height. Without
  `center_line` they stay at the top.

### craft-ui-widgets: `DetailText::spoken`, `DetailText::wraps` and `DetailText::align`

- `DetailText::spoken` sets the accessible name in place of the text, for a text a screen reader would misread, such as
  a code spelled letter by letter.
- `DetailText::wraps` continues a text that does not fit on the next line instead of cutting it with an ellipsis, and
  `DetailText::align` places its lines.

### craft-ui-widgets: a card notice that fills the width, `IconButton::loading`, `Link::muted_sentence` and `keep_together`

- A `Notice` in the `Card` layout with `Sizing::FillWidth` wraps its message at the width of its room. Before, its
  surface filled the room and its message still wrapped at the card width.
- `IconButton::loading` shows a spinner in the glyph's place while the work the button started runs. The button keeps
  its box and the focus, ignores presses and reports busy to a screen reader.
- `Link::muted_sentence` sets the words around a link in the muted ink. `Link::keep_together` keeps the words of a link
  in a sentence on one line where the line can hold them.

### craft-ui-panels: a tool rail counts the buttons in its footer, and can hold them in one row

- `ToolRail::footer_cells(n)` counts `n` buttons of the host's footer as cells of the rail, so a toolbar of commands
  takes more than one column when its panel is widened. Count them in the panel's `DockGrid::rail` as well. The default
  is none, and the rail lays out as before.
- With `ToolRail::footer_in_row` the footer follows the rail's buttons in the same row where the width holds all of
  them. `RailFooter::in_row` tells the footer that it stands there. A narrower rail, or one that shows a caption, keeps
  the footer under its buttons (vectorcraft#15057).
- craft-ui-contract: a control of a footer that stands in a scrolling body (`FooterPlace::Body`) is scrolled into view
  when it takes the focus.
- craft-ui-contract: a `Row` in a `Row` measured in a width without a bound no longer takes a NaN width, and a footer
  that stands in the body is as wide as its content right to left too.

### craft-behavior, craft-ui-panels: Up and Down reach every control of a tool rail's scrolling footer

- In a `ToolRail` with `footer_scrolls` and more than one column, Up and Down go to the nearest control of the row above
  or below. They skipped controls in a footer that lays out one control to a line. Left and Right still step through
  the tools and the footer in order. Apps change nothing.
- The tools of a rail keep their accessibility nodes while they are all scrolled out of view above its footer.
- `NavShape::PlacedRows` is that movement for a roving group of an app's own: controls in rows of any length and width.

### craft-ui-panels: `FooterButton::focus_without_enter` is public

- An app's own dialog can give a footer button the first focus while Enter answers nothing.

### craft-ui-contract, craft-window: a bar clears the macOS window buttons at every interface zoom

- `WindowHost::frame`, `WindowHost::lights_room` and `WindowInfo::insets` give the place of the macOS window buttons in
  the interface's points at its current zoom. The zoom does not scale the buttons, so below a zoom of 1 the first
  control or document tab of a title bar lay under them, and above it the bar left too much room. An app that divided
  the inset of `WindowHost::frame` by the zoom itself no longer does.
- `MacInset::at_zoom` converts an inset.

### craft-ui-widgets, craft-review: faint translucent and tinted buttons have an edge at high contrast

- At high contrast a button with a translucent fill is judged by the color that fill makes on the panel. A look without
  an edge of its own whose color there is too faint gets the edge an opaque fill already had.
- `Button::tint` with a color that is too faint on the panel stays inside the button's edge, and so does the pointer's
  overlay over it. The tint used to cover that edge. A tint that stands out fills the whole button as before.
- The flat Reply of a note pop-up (`NoteReplyLook::Flat`) keeps the note's hue in its edge, moved in lightness until the
  edge shows on the note's tint.

### craft-ui-widgets: a picked segment has the accent edge at high contrast

- Under `ActiveLook::Accent`, the default, the picked segment of a `Segmented` row has the edge `accent.border` at high
  contrast, as an icon button that is on does. Its edge used to be `line.control_edge`, which is faint on a panel, or in
  a theme with bevels the bevel alone. Standard contrast and the other looks are unchanged.

### craft-ui-shell: a thin dock band for the options bar

- `AppShell::options_dock_band` sets how many points in from an edge a drop still docks the options bar. A thin line along
  the edge marks it, in place of the area the docked bar takes. Without the call the band stays as high as the bar.

### craft-ui-patterns, craft-behavior: a divider drag in a dock column is one undo step

- `DockAreaOutput::edit` reports a drag of the divider between two groups of a column, of a column's or flyout's edge, or
  between two accordion sections as one gesture: `Begin`, an `Update` per move and a `Commit`. It sent a `Set` in each
  pass of the drag, so a host that records an undo step per edit got many for one drag. The `Commit` holds the heights
  the area saves at the release. A key that moves a divider is still one `Set`, also while a pointer button is held
  elsewhere.
- Escape during such a drag, or the window losing the focus, ends the gesture with a `Cancel` and gives the sizes back,
  as for the divider of a split. It committed the size the drag had reached. `DockColumnOutput::canceled`,
  `StackSectionsOutput::canceled` and `IconicColumnOutput::canceled` tell a host that shows these parts itself.
- A host that takes only commits (`EditPolicy::OnCommit`) now takes such a drag at its release. When a dock action
  such as closing a panel runs during the drag, the gesture ends before that action, at the sizes the drag has reached,
  while the button is still held. The drag of a split's divider and a resize of a floating window inside the main window
  end before such an action too. The resize goes on as another gesture when the pointer moves again. A window that takes
  the size of its content waits with a new size for the end of the gesture.
- The divider of a split (`SplitArea`) follows the pointer when the host takes only the commit. It ran ahead of the
  pointer, and the commit held a size past the release.
- When a change of the host ends such a drag, these dividers set no size until the button is released.
- The events of dividers and in-app window moves hold the values the binding's check gave, and a `Set` the check refuses
  is not reported. The check runs once on each of them. It ran again as the binding was written, and the events held the
  values before the check. If the check restores the value the edit began with, the edit is not reported as a change.
- `Workspace::restore_sizes` sets the sizes of resize actions back to another workspace's, a size the user never set
  included. It does not restore the size of a split or the width of a floating window.

### craft-ui-panels, craft-ui-patterns: a dock divider stays where it is put

- A divider of a dock column, an iconic column, `StackSections`, `SplitViews`, `ColumnBar` or `MarginHandles` goes to
  where the button went up when the last move of a drag comes in the pass of the release. It stayed at the move before.
- In a dock column that does not scroll, a drag or a key on the divider above the last group no longer changes the height
  of a group that was never resized. That group took a new share of the room, which moved the divider away. The shown
  height is saved at the end of the move when it would change (`DockColumnOutput::dividing`).
- `docking::divider::pointer_coord` and `drag_coord` give the coordinate a divider is dragged to in a pass, that of a last
  move in the pass of the release too. A container that reads `Drag::coord` alone misses that move.
- `PressState::final_move` and `PressMachine::final_move` say that a drag ended at a place none of its phases reported.
- The `DragStart` of a drag that starts and ends in one pass has the position where the button went up, not where the
  pointer went after that.

### craft-ui-panels, craft-ui-patterns: a dock column no longer scrolls for its last group's saved height

- A dock column's last open group fills the column, so the height saved for it (from an earlier divider drag or a
  taller window) no longer makes the column scroll over blank room. `stacked_height` counts that group's minimum. The
  column still scrolls when the groups' least heights do not fit. A divider moved in a column that no longer
  scrolls for that saved height stays where it is put: at the end of the move `DockArea` saves the shown height of each
  group above that would change.
- `DockColumnOutput::dividing` says that the pointer drags a divider between two groups, or that a key moved it.
  `DockArea` makes a scrolling column no shorter until such a drag ends, so the divider stays under the pointer.
  `DockColumnOutput::resized` no longer names the last open group of a scrolling column.
- `stacked_saved_height` also counts the height saved for the last open group when another open group is above it. A
  floating window that is sized to its groups uses it, so a divider moved up there can go back down.
- In a scrolling column, the divider above the last open group goes down past that group's minimum and makes the column
  longer.
- `column_scrolls` says whether a column's groups scroll. A rounding error in their heights no longer starts a scroll.

### craft-ui-contract, craft-ui-panels, craft-ui-patterns: Shift+Tab in full screen shows every docked panel

- In body-only mode Shift+Tab shows the start dock and the panels beside the canvas too, not the end dock alone
  (`ShellCx::dock_visible`). A host that keeps its toolbar in the start dock hides it there with `HidePanels::Except`,
  read from `ShellCx::dock_flipped`.
- In body-only mode the groups beside a canvas (a row under it) lie over it between the docks, as the docks do, and the
  canvas keeps the whole body. Before, they took room from it and ran on under the docks.
- `SplitArea::without_dividers` and `FrameRules::groups_over` let a host show such groups, and then their dividers, after
  the canvas.

### craft-ui-shell: an options bar dragged out of the top band

- A bar docked at the top and dragged out to float lands where it was dropped. It landed its own height higher, because
  its corner was kept relative to the body before the body grew over the band the bar left.

### craft-draw: Convert Point can move an anchor that is not drawn

- `BezierOverlay::hidden_anchor_move` (off by default): under `BezierTool::Convert` a drag from an anchor the selection
  does not show moves it and draws the path's anchors, and a click on empty canvas hides them. A click still converts.

### craft-ui-shell: a dragged options bar follows the pointer

- While an options bar is dragged by its grip, the bar with its controls follows the pointer, with the point it was
  grabbed at under it. It used to stay where it was, with an outline where it would land. The band a docked bar is
  dragged out of stays empty until the release. Where a release would dock the bar, it is translucent and the dock mark
  shows. The bar lands where it shows, also over a floating panel, where a release used to leave it in its old place.
- A bar that floats as wide as its content follows the pointer sideways out of a dock too. It used to land at the left
  edge of the body.
- A `BarGrip` outside the options bar's slot no longer moves the shell's options bar: its drag goes to the host's targets.

### craft-ui-shell: floating the options bar in a right-to-left window

- With `AppShell`'s fixed floating options bar, a docked bar dragged out to float in a right-to-left window lands with
  its grip under the pointer. It landed at the window's left edge with only the grip showing.

### craft-ui-contract, craft-ui-widgets: the buttons at the end of a selected row blend with its fill

- The icon buttons and toggles at the end of a selected `ListRow`, its "More" button included, show the pointer and the
  press as a translucent tint over the row's fill, and their glyphs take the ink of that fill. Before, they painted the
  panel's own hover fill, which showed as a gray box on a colored selection. The row's disclosures, a group
  row's own and a trailing one, take the ink too, and so do the parts of the highlighted row of a command list. A
  toggle there that is on, and that would show it in the accent, shows a plate in the ink with a black or white glyph,
  because the accent can be the selection's own color.
- `PaintUi::face_on_fill` paints a part's face that way in any composite, and `StyleCx::on_fill` tells a style that its
  component is such a face.

### craft-ui-panels, craft-ui-patterns: the canvas's bottom edge resizes every row under it

- Dragging the divider under the canvas of a `DockArea` makes all the rows below it taller or lower, each in proportion
  to its height and within its limits. Before, only the row that touches the canvas grew. Columns side by side below
  it change by the same height, each shared among its own rows. Rows beyond a side-by-side split that holds the canvas
  keep their height. The keys and the divider's range follow. A divider between two rows moves as before.
- `FrameRules::canvas` names the canvas for a host that builds its own rules. Without it nothing changes.

### craft-layers: a layer with Lock all on says why its blend mode, Opacity and Fill are greyed

- When an app greys these controls (`LayerProperties::editable` false) on a layer with Lock all on, their tooltip names
  the lock instead of the Background layer, and a click on the greyed Opacity or Fill takes no focus, as on a lone
  Background.

### craft-ui-canvas: a widest outline for the brush cursor

- `BrushCursorOptions::max_outline` sets the widest tip, in screen points, that shows its outline; a wider one shows the
  precise crosshair. Normal Brush Tip reads the tip's diameter, Full Size Brush Tip the width of the outline it draws.
  Without it, the default, nothing changes.

### craft-ui-patterns: Save for Web lists its formats as GIF, JPEG, PNG-8, PNG-24, WBMP, WebP

- `WebFormat::ALL`, the order of Save for Web's format list, is GIF, JPEG, PNG-8, PNG-24, WBMP, then WebP. It was GIF,
  PNG-8, PNG-24, JPEG, WebP, WBMP. Saved settings and presets name the format, so they pick the same one as before.

### craft-cloud-local: a root on a Windows network share is listed and saved to

- On Windows, a `LocalBackend` whose root is on a network share, also one with a drive letter, lists its folders, makes
  new ones and saves over a file. These used a path relative to the current folder of the process, so a listing and a
  save failed, and the save left its temporary file in the folder.
- On Windows, a save of a file whose name ends with a dot or a space, such as `Plan.`, no longer replaces `Plan`, and a
  new file or folder with such a name gets that name.

### craft-cloud-local: a new file on a volume without hard links appears whole

- On a volume without hard links, such as a FAT drive, a `Job::Create` on Linux, macOS, iOS and Windows renames its
  finished temporary file to the document's name with the system call that fails when a file has that name. The document
  used to be written under its own name, where another program could read it half written. That still happens where the
  rename is not available, on an SMB share without hard links that is mounted on Linux, and on a share that marks the
  temporary file hidden. When a volume has the rename and it fails, the save fails with that error.
- On Windows a virus scanner that holds the temporary file for a moment no longer leaves it in the folder: its removal
  is tried again.
- A new file cannot be named `COM0`, `LPT0`, `COM¹` to `COM³` or `LPT¹` to `LPT³`, or have a Windows device name with a
  space before the extension, such as `NUL .txt`. Windows treats these as devices, as it does the names refused before.

### craft-cdr: contours and brush strokes read as groups

- The objects of a linked group, such as the steps of a contour or the strokes of a brush, read as an `Object::Group`,
  placed by the linked group's matrix. They were left out with the unsupported-objects warning.
- A linked group that holds no objects, such as a blend, whose steps the file does not store, is still left out with
  that warning. `LeftOut::linked_groups` counts only these.

### craft-cdr: clipping containers emptied by damage or a stream limit are counted

- `LeftOut::emptied_clips` counts a clipping container whose clipped objects were lost before the drawing was built: a
  list that can't be found or lies in a data stream past a limit, the chunks after an unreadable one, and a compressed
  list that does not inflate. Such a container read as a plain shape and was not counted. A bitmap or text object that
  names such a group counts too, with the unsupported-objects warning.
- A container that lost objects is counted as well when all it keeps is text without characters or 1-bit bitmaps whose
  pixels are all clear: of a color the object has none of, or left clear by the bitmap's mask. It still reads as an
  `Object::Clip`.

### craft-print: a page that fails to print on Windows is named in the error

- On the XPS route, the error for a page that Windows could not draw or add to the print job has the page's number and
  the call that failed, for example "Page 2 could not be drawn (EndDraw) at (300, 300) dpi". It used to say only that
  the page could not be rendered. The resolution, the size in pixels and the Windows error are still there.
- The number is that of the page in the app's PDF, on the XPS and the GDI raster route. When `craft-print` writes
  the copies into one file, the copy comes first: "Copy 2 of 3: Page 1 could not be drawn", or "Copy 1 of 3, the blank
  back of page 3: ..." for a blank back between two copies. The GDI raster route counted the pages from 0.
- An error of a page that has no page number itself, such as a page that could not be read, starts with the page that
  was being printed: "Page 2: Render error: ...", after the copy when it is named.

### craft-ipc: the date check of a link record uses jiff instead of chrono

- `LinkRecord::validate` checks the day in `created` with jiff, because chrono is unmaintained (RUSTSEC-2026-0543). It
  accepts and rejects the same texts as before, a record is written as the same bytes, and the public API is the same.

### craft-artcraft-account: ArtCraft sign-in and credits (new crate)

- `ArtCraftAccount` signs a person in through the browser, checks a saved session, reads the credit balance and signs
  out. It draws nothing and opens nothing. A sign-in is saved only after the person confirms whose account it is.
- `SuiteStore` keeps the sign-in in the suite's shared account store, so one sign-in serves every Craft app. The account
  cloud storage uses stays as it is. An app can keep the sign-in elsewhere with its own `SignInStore`.
- The crate tries to end a sign-in that is refused, canceled or not saved on the server. When that fails, the app gets the
  session back as a `StillOpen` and can try again. When the answer that held the session was lost, there is nothing to try
  again with: `SignInEnded::maybe_open` is set, and the app warns the person. An app that drops an `UnconfirmedSignIn`
  gets no `StillOpen`: the drop makes one attempt and does not report a failure. Call `UnconfirmedSignIn::reject` to get
  the failure.
- `credit_notice` compares a balance with the price of a picture.
- `ArtCraftAccount::library` lists the person's own pictures and folders and downloads a picture or its small version. It
  only reads.
- `craft::artcraft_account` behind the feature `artcraft-account`, which is off by default.

### craft-ui-contract: a fired command says whether a hold binding fired it

- `Fired::from_hold` is `true` when a hold binding of the key (`Hold L`) fired the command, whether the key's wait ended
  at its deadline, at its release, at another key's press or at a modifier change. The release of a momentary or tool
  command carries what its press did, and so does an Undo or Redo that the focused text field or editor has no step for
  and that goes on to the app. `Fired::place` does not tell a hold from a tap: either binding can fire with or
  without a place.

### winit: X11 window levels stay after a window is shown, and the pin's other fixes

- Repinned winit at `b760984a9ed185e0ad3458b5f958f03a05a4cc61`, `craft::egui_fork::WINIT_REV`; egui stays. Apps that
  patch winit set `rev` to this revision.
- On X11, a window created hidden, or hidden and shown again, gets its window level when it is shown, so an
  always-on-top window stays above the ordinary windows (storytold/winit#81).
- On Wayland, `platform::wayland::Clipboard::start_drag` starts a drag out of a window. On X11,
  `WindowExtX11::release_pointer_grab` lets the app's own drag source take the pointer (storytold/winit#78).
- On Windows, deleting the last character of an input method composition ends the composition (storytold/winit#41).
- On macOS, Apple Korean key text that was dropped is committed (storytold/winit#87).
- On macOS, the Space key types the character the keyboard layout gives, such as the zero-width non-joiner of
  Shift+Space on the Persian layout (storytold/winit#82).
- The pin also brings fixes for the Clippy lints of Rust 1.101 (storytold/winit#83).

### craft-suite-account: each service keeps its own account in use

- `Store::shared_for_service`, `Store::sign_in_for_service` and `Store::set_active_for_service` work with the account of
  one service. Signing in to a service, switching accounts there or signing out leaves every other service on its
  account.
- `shared_for_service` returns an error when the account list is there and cannot be read. `shared` still answers
  `Shared::None`.
- `sign_in`, `set_active` and `shared` keep their one current account. `sign_in` and `set_active` also record it as the
  one its service uses.
- `Store::discard` of the current account now moves to another account at the same service. When there is none, nobody is
  signed in for `shared` until the same account signs in again or an application calls `sign_in` or `set_active`. It
  used to move to the first account on the list, whichever service that was for.
- A sign-in, a token refresh or a sign-out refused because the account list cannot be read or would be too large to write
  no longer changes the keychain.
- `Store::has_token` answers `false` for a keychain entry whose bytes are not a token, and `migrate::adopt` replaces that
  entry. Both used to return an error.
- `migrate::adopt` on an account that is on the list with no token stores the token from the file and leaves the accounts
  in use, and the account's details, as they are. It used to sign the account in, which made it the current one.
- `migrate::adopt` answers `Adopted::Kept` and leaves the file and the list alone when the account's row on the list is
  one whose token `shared` never hands out: its service or user no longer matches its handle, or no token may be sent to
  its service. The file goes on a later start, after a sign-in has replaced the row.
- `TokenStore::holds_token` is new, with a default that calls `get`. A sign-in calls it before it takes the accounts lock.
  A `TokenStore` whose `get` fails on bytes that are not a token answers `Ok(false)` for them here, so that a sign-in can
  replace the entry.
- `Accounts` has a new optional field, `active_by_service`. Code that builds an `Accounts` by hand adds it or
  `..Default::default()`. An earlier build reads the file and drops the field when it writes; each service then uses the
  current account when that is at the service, and its most recently used account otherwise.
- Each change to the list puts the account a service uses before the service's other accounts, and raises its `last_used`
  to the latest of theirs when it is earlier. `touch` on another account there can raise it that way.
- `update_token` sets `last_used` to `now` only on the account its service uses. A token refreshed in the background no
  longer counts as a use of another account.
- `Error::InvalidAccount` is new: a service address no token may be sent to, or an empty user. `update_token` answers it,
  and stores nothing, for a row on the list whose token `shared` never hands out.

### craft-ui-contract, craft-window, craft-win32: the drop mark under a dragged floating panel stays in place

- While a floating panel in a window of its own is dragged over a drop target, the target's mark shows in a click-through
  window above the panel, which stays over the target's window however the panel moves. Before, the panel painted a copy
  of the mark, which slid along with the panel between its frames.
- On macOS that window is transparent and shows the whole mark. On Windows and X11 (XWayland included) the window system
  fills a window outside egui with the mark's opaque lines, and the target's window paints only a region's wash or a tab
  strip's tint, under the panel. If the system does not give the window, the target's window paints the whole mark. On Wayland a floating panel is
  part of the main window, so no window opens.
- The window opens with the first mark and closes when the drag ends. It shows nothing while the drag is over no target. A
  drag over targets in several windows opens one for each on macOS, and moves the one on Windows and X11.
- `craft_window::system::WindowSystem::open_rects` opens a `RectsWindow`, a window of filled rects above the others, on
  Windows and X11. An implementation of the trait that leaves it out gets the running platform's window, so one for tests
  overrides it. `FakeSystem` tells what its windows show, and `NoWindows` opens none.
- Where floating panels overlap, the one the desktop shows in front alone gets the drag, shows the mark and takes the drop.
  `craft_window::system::WindowSystem::window_order` tells the order of the app's windows on Windows, macOS and X11
  (XWayland included), and is read only during a drag. An implementation of the trait that wraps `SystemWindows` passes the
  call on; one that leaves it out tells no order. Without one, as on X11 without a running window manager that lists its
  windows (`_NET_CLIENT_LIST_STACKING`) and says so in `_NET_SUPPORTED`, the panel in front is the one that last opened, was
  pressed, got the focus, was raised, was shown again or took its level back.
- A tab let go over a floating panel that covers another window's tab strip no longer joins that strip: where the panel takes
  no drop, the tab tears off.
- Once the button went up over a target, a loss of the focus no longer takes the drop away before the target gets it, as an
  Escape did not. That holds for every framework drag.
- A window that comes over the place of the release before the drop is delivered neither takes the drop nor keeps it from the
  window under it.
- In a drag from another window a target of the whole window (`window_drop_target`) takes no drop let go where another window
  of the app lies over its own. It still takes one let go beside its window. Files dragged from the system are not affected.
- On X11 the main window is found in that order by its id (`X11Window::in_order`, `NativeWindow::of_x11_id`). The other
  windows are found by their titles (`NativeWindow::on_x11`), so two of them with one title keep the place the app knows,
  as does one the app titles through egui itself.
- On macOS a menu, tooltip or drop mark shown above the panels comes in front of a panel that opens or is shown again
  after it, and of one that takes the focus back from it. A level change moves no window there. `NativeWindow::order_front`
  and `craft_window::mac::order_front` do it, without giving the window the focus.
- A drag that marks targets in two windows keeps the windows that show the marks above the dragged panel, also when it
  comes back to the first target.
- `WindowAction::SetTitle` sends a title again after a new title of the window's builder replaced it.
- `WindowHost::viewport_at` and the lists beside it go by that order during a drag. Without one, of windows at one level
  that do not have the focus, one that opened, was pressed, was shown again or took its level since the others came to the
  front is listed before them.
- `craft_win32::picture_window` opens the Windows window, and its `testing` feature adds
  `screen_color`, which reads a pixel of the screen.

### craft-ui-contract: the buttons in a dock group's header show their focus ring

- The focus ring of a container's own part (a dock group's drag band, Float, collapse and Panel Menu buttons) is drawn
  over the container's content. The header's band covered it, so Tab reached these buttons with no ring to see. The
  same holds for a dock's dividers, its column arrows and the icons of a collapsed column.

### craft-ui-contract: Shift+Enter in a rename selects the committed name

- In a list, a table or a tile grid that renames in place, Shift+Enter commits the name and leaves the field open with
  the name selected, as when the rename opened, so typing replaces it. The caret used to stay at the end of the name,
  and the next name was added to it.

### craft-ui-contract: a menu or list of a palette stays open while the focus settles after it opens

- A menu or a list of choices that opens in its own window from a palette no longer closes when, in the first half
  second, a frame passes in which no window of the app has the focus. Before, it closed in the first such frame after
  its window had taken the focus.
- Where the system does not say whether the app is active, switching to another app within that half second closes the
  layer when the half second is over. After it, the layer closes at once, as before.

### craft-ui-contract: a popover placed from its panel follows the panel from inside a memoized view

- An open layer that names `Anchor::Panel` or fills its panel runs its memoized view again when the panel moves or gets
  another size. Before, a view whose own room stayed the same showed the layer at the place of the earlier panel.

### craft-ui-contract: a rename started with the pointer leaves no focus ring around its list

- In a list, a table or a tile grid that renames in place, typing the new name used to count as keyboard use of the
  whole collection: Enter or Escape left a focus ring around it. A rename started with the pointer now ends without
  the ring, and the next arrow key shows it. A rename started from the keyboard still ends with the ring. Shift+Enter,
  Tab to the next item, `commit_rename` and `cancel_rename` follow the same rule.
- `commit_rename` with `request_rename` in one pass opens the field of the second rename. The field used to close in the
  pass that opened it. When both name the same item, the field opens in the next pass, over the name the app then gives.
- An item can be renamed again after `cancel_rename` or `commit_rename` ended its rename with a typed name in the field.
  The next field on that item used to close as it opened.

### craft-behavior, craft-ui-patterns: a closed row below the canvas gives its height to the canvas

- Closing a panel that is alone in a row below the canvas of a `DockArea` makes the canvas taller by that row. The other
  rows keep their heights. Before, the row in the same split grew over the closed one, or a row above it grew with the
  canvas. Reopening the panel brings the row back at its old place and height, and the canvas gives the room.
- `Location::row_height` saves that height with the closed panel, and `Location::grown` the rows that took its room when
  its group closed. Rows come back at their heights in any order. A file without the fields loads as before.
- Rows that do not fit below the canvas when one reopens are all lowered by the same share. The canvas keeps its least
  height, and the rows above it keep theirs.
- Closing a whole group still gives its room to the neighbouring row. A row with several panels side by side and a
  layout no `DockArea` has drawn work as before.

### craft-layers, craft-ui-contract, craft-ui-widgets: Tab in the layer name field can select the layer it moves to

- `LayersPanel::rename_tab_selects(true)`: Tab and Shift+Tab in a layer's name field commit, select the next layer below
  or above and open its field. They pass hidden layers. The Background is selected without a field, and Shift+Tab on the
  top layer goes to it. Off, the default, Tab opens the field of the next renamable row and keeps the selection.
- `List::rename_tab` and `Collection::rename_tab` say so for the rows of any list, with `RenameTab`.

### craft-layers, craft-ui-contract: a rename can ignore the Down arrow

- With `LayersPanel::rename_ignores_down(true)`, the plain Down arrow does nothing in the name field: it stays open on its
  layer with the typed text. `rename_ignores_down` does so for the rename editor of any collection. Without the call
  nothing changes: Down commits the name and moves to the next row.

### craft-ui-panels, craft-ui-patterns: the tab menu of a row under the canvas

- With `DockConfig::tab_context_menu`, a right click on the front tab of a group in a row under the canvas opens the
  short tab menu, as in a dock column, without Collapse to Icons. Before, it opened the group's panel menu, which the
  panel menu button still opens. Groups beside or above the canvas are unchanged.
- `dock_states` disables Minimize for a tab group of the split tree that has no minimized state. It was enabled there,
  and the action was refused.

### craft-ui-panels, craft-ui-patterns, craft-ui-contract: a double click on a panel tab minimizes its group

- `DockConfig::tab_double_click_minimizes` (off by default): a double click on a panel's tab minimizes its group to its
  tab row and a second one restores it, in dock columns, their flyouts and floating windows, as a double click on the
  strip's empty room does. With many tabs the strip has no empty room left, so the tab is the only place to
  double-click. A double click on a tab behind the front one in a minimized group restores the group and shows that tab.
  Both clicks must land on the same tab with no other press between them, of any button and in any of the app's windows:
  a click on a tab that slid under the pointer after a close only shows it. So does the first click on a tab of a
  workspace that replaced another. A double click with Shift, Cmd/Ctrl or Alt does not minimize. A double press that
  turns into a drag also drags the tab, as on the empty room.
- `PanelSpec::tab_double_click_minimizes(false)` keeps a panel's tab out of it. Documents' tabs, the titles in a
  titled header (`DockConfig::titled_headers`) and Enter on a tab never minimize, so keys keep the paths they had, such
  as the group menu's Minimize row (`DockConfig::group_order_items`). `DockGroup::tab_double_click_minimizes` and
  `PanelTitle::tab_double_click_minimizes` carry the same choice for a host that shows `DockGroup` itself.
- craft-ui-contract: `Fixture::latched` sets the modifiers the app latches for every following press, as
  `Frames::latched` does. `CollectionResponse::pressed` gives the row a primary press went down on and the press,
  `CollectionResponse::picked_by` the plain press whose release as a click picked its row, and
  `runtime::pointer::taken_press` the press's modifiers and its number among the presses of any button the app's windows
  took, so a component can tell whether two presses came one right after the other.

### craft-behavior, craft-ui-panels, craft-ui-patterns: a row under the canvas minimizes to its tab strip

- `Action::SetMinimized` takes a tab group in a row under the canvas that has another row below it. The row shows only
  its tab strip, the canvas takes the height it gives up and the other rows keep theirs. The layout keeps the split
  sizes of the open row, so it opens again at the height it had. The lowest row and every other group of the split tree
  still refuse it. The Minimize command and menu row, and a double click on the tab strip (or on a tab, with
  `DockConfig::tab_double_click_minimizes`), do the same, and do nothing where the action is refused.
- `Node::Tabs` has the state as `minimized`, which a saved layout holds only while it is set.
  `Layout::minimized` says whether a panel's group is minimized, `Layout::minimizes` whether it can be.
- A minimized row moved to another row position stays minimized; moved or split to where it is no row, it opens. A
  group moved from a column or floating window into the split tree lands open.
- `Permissions::locked` makes no canvas: `Permissions::is_protected` of its result answers as before the lock. So a
  panel that takes no tabs is not taken for a canvas while the workspace is locked.
- `tree::drag_sizes` names no split that the drag leaves as it was, so a size held at a limit on screen stays as stored.
- `tree::frames`, `drag_sizes`, `drag_range` and `frees` need `P: Clone`.

### craft-ui-contract: a right-click opens a component's menu only where the component shows

- Openers with `Trigger::Context` or `Trigger::Press`, and `Opener::context_release_at`, take a right-click on the part
  of the opener its clip shows, at the position of the release. An area taller than its scroll view no longer opens its
  menu over the panel below, beside that panel's own menu.
- A context menu the app opens through its binding hangs at the pointer only over the visible part of its opener, else
  from the opener.

### craft-ui-contract: a shortcut on an arrow with Cmd, Ctrl or Alt runs with the document canvas focused

- An arrow with Cmd, Ctrl or Alt that the keymap binds runs its command while the document canvas has the focus, as it
  does with nothing focused, when the binding applies to the canvas: an application one, or one in a scope around the
  canvas or of the canvas itself. While that command is disabled the canvas does not nudge. Before, the focused canvas took
  every arrow as a nudge. An unbound arrow, one only another panel binds, a plain one and one with Shift alone nudge as
  before, and a text editor keeps its caret keys.

### craft-ui-contract: a right-click in a rename field opens its edit menu

- The open edit menu keeps the rename field of a list, table or tile grid and what was typed in it. The rename used to end
  as the menu opened, and the typed name was lost.

### craft-ui-widgets: a text control in a memoized view opens its edit menu

- A right-click in the text of a field inside a `MemoView` shows the edit menu. The view used to replay instead of
  running, so no menu came up.

### craft-ui-contract: a shortcut on Cmd or Ctrl+Enter runs with the document canvas focused

- Cmd or Ctrl+Enter that the keymap binds to an enabled command runs it while the document canvas has the focus, as it
  does with nothing focused. Before, the focused canvas took Cmd+Enter (Ctrl+Enter off the Mac) as a forced submit.
  Unbound, that chord still is one, and a text editor keeps it.

### craft-ui-contract: a set interface scale can keep the text size an X11 window carries

- `RootEnv::scale_over_window` (`ScaleChoice::OverWindow`) sets the interface scale over the window's own scale, with
  the desktop's text size where an X11 window under GNOME or Cinnamon carries it. An app that was drawn at the window's
  scale can install a `SystemReader`, for reduced motion and the caret's blink, and keep its size.
- `RootEnv::scale` is unchanged: it takes that text size out, so a set 100% is 100% of the display.

### craft-layers, craft-ui-widgets: the empty part of a layer row can show a tooltip

- `LayerTree::row_tip` gives the tooltip over the empty part of a layer's row, right of its name. It shows below
  the row; the name, the thumbnails and the indicators keep their own. The default is none, so no panel changes until
  its app gives one.
- `ListRow::room_tip` is the same for any list row: a tooltip over the room between the label's end and the trailing
  items, or before the detail on a heading row.

### craft-ui-contract: a tooltip no longer flashes as the pointer goes from one part of a control to the next

- The pointer that goes from a part whose tooltip shows to another part, such as the next segment of a `Segmented`, gets
  that part's tooltip at once. The first tooltip used to fade out with the text of the second and at its place, and the
  second then waited for the whole delay. A part that a scroll brings under a resting pointer still waits for the delay.
- A tooltip inside its window is painted at its own size and place in the frame it opens in. Its first frame used to be
  empty.
- A tooltip that shows at once after a neighbor's stays while the pointer rests. It used to hide after 0.3 seconds and
  come back when its own delay ended.
- On Windows a tooltip, menu, popover or toast opened from a floating palette shows and goes without a fade. Its window
  does not blend with the desktop there, so the fade showed it as a black box.

### craft-ui-contract, craft-ui-shell: a root window can lie over the desktop

- On macOS, `WindowHost::set_root_over_desktop(true)` is for an app whose documents show in windows of their own while
  its bars and docks stay at the edges of the screen. The root's `AppShell` then paints no window background and no
  surround, no room is kept for the frame buttons, `WindowHost::act` refuses to move or resize the root or to set its
  smallest size, a full-screen mode waits until it is off, and the placement store keeps the placement the root had as a
  window. A modal of the root does not dim the desktop, and one in an embedded shell still dims that shell.
  `WindowHost::over_desktop` tells whether it is on. It is off by default and has no effect on other platforms
  or in a browser.
- The app makes the OS window transparent, clears its frames to a transparent color, places it over the screen and lets
  clicks through where nothing shows. `craft_ui::shell::app::run` clears the frames itself.

### craft-ui-contract: a scrolling body's bars are pressed where they are painted, and its content clears them

- The bars and the scroll strips of a body with a side label (`ContainerProps::label`) are pressed where they are
  painted: along the control, clear of a label above or beside it. The end of a body under its label now scrolls into
  view.
- A body that scrolls along both axes scrolls until the end of its content is beside the bars. The last bar's width and
  height of the content used to stay under them. The wheel, the thumbs, the scroll actions of assistive technology,
  `BodyCx::reveal_widget` and `Scroll::anchored_end` all end there. Its content no longer paints under bars with their
  own lanes or takes their presses. A drag held near an edge scrolls by its distance from the edge of the content that
  shows, and one held over a bar scrolls on toward it.
- A body with scroll strips that also scrolls along x (`Scroll::both().strips()`) shows its horizontal bar below them
  when the body is tall enough for whole strips and the bar.
- A bar takes its lane and takes presses only along an axis whose content overflows. The horizontal bar of a body
  whose content fits along y runs to the body's end edge, and a press at that edge reaches the content. Content that
  fits along an axis until the other bar takes its lane gets a bar there too.

### craft-draw: a click outside the artboards hands over to the app's move tool

- Under `ArtboardRules::move_by_label`, a click of the `ArtboardTool` outside the boards reports the new
  `ArtboardEvent::HandOffClick`, with the clicked point and the modifiers. It used to report nothing. While a board is
  being placed the click still places it, and a drag still draws.

### craft-draw: Delete Anchor's ⌥ drag from an anchor copies its subpath

- Under `BezierTool::DeleteAnchor` a drag from an anchor with only ⌥ held moves a copy of the anchor's subpath, on a path
  that takes copies (`EditPath::copies`), reported as `PathEdit::DuplicateSubpath` with the anchor in `grabbed`. It used
  to do nothing. A click still picks the subpath.

### craft-draw: Shift draws a square artboard

- `ArtboardTool`: while a board is drawn, Shift makes it a square of the drag's shorter side. Under rules with
  `multi_select`, where a Shift press draws a marquee, drawing is unchanged.

### craft-draw: Alt draws an artboard from its centre

- `ArtboardTool`: while a board is drawn, Alt makes the press point the board's centre. With Shift as well, the board is
  a square round that point, except under rules with `multi_select`, where a Shift press draws a marquee.

### craft-draw: Add Anchor's ⌥ drag from an anchor copies its subpath

- Under `BezierTool::AddAnchor` a drag from an anchor with only ⌥ held moves a copy of the anchor's subpath, as one from
  a segment does. It used to do nothing. `PathEdit::DuplicateSubpath` has the anchor the drag began on in `grabbed`
  (`None` for a segment), for a host that names the two steps differently.

### craft-dialogs, craft-ui-contract, craft-ui-shell, craft-window: a floating document window stays in front of the main window

- A `DocumentWindow` at `WindowLevel::Palette` belongs to the window it was opened from: owned on Windows, marked with
  `WM_TRANSIENT_FOR` on X11 where that is the main window. It stays in front of the main window while a dialog is open
  and while another app is active, and does not cover that app. Before, it went behind the main window in both cases.
- An app-modal layer that such a window overlaps also shows in a window above it, as menus do. Where that window cannot
  open, or the dialog fills the main window, a document over the dialog makes way for it as before, or hides where its
  owner keeps it in front. A document beside the dialog keeps its place.
- `WindowSpec::owned` applies to a document window at the palette level too.
- A native dialog (`craft-dialogs`) blocks the other windows of its parent on Windows while it is open. Before, a click on
  a window beside it brought that window in front of the dialog.

### craft-ui-contract: AltGr counts as Ctrl+Alt for shortcuts on Windows

- On a Windows layout with AltGr, a key pressed with AltGr outside typing runs the command of Ctrl+Alt and that key, and
  a shortcut recorder records that chord. Before, it ran the command of the bare key. Fields and document editors still
  type the layout's characters with it. A symbol the layout types with AltGr is still the symbol's own key, for the
  shortcut recorder too, while nothing binds the Ctrl+Alt chord.
- On every platform, a window whose dialog or popup is shown in a window of its own now treats the focus leaving that
  dialog or popup window as its own loss of focus, and lets go of the keys held at that moment. This applies when the
  focus goes neither to the owning window nor to another such window of it, for example to another application. Before,
  the owning window was not told.

### craft-ui-contract: floating palettes stay shown on Windows while their window shows a dialog

- On Windows a palette window stays shown while the window that owns it shows a dialog in a layer. The palette takes no
  input. A dialog over a palette shows in front of it, in a window that the dialog's own window owns, so a system dialog
  opened from the dialog comes in front of both.
- On Windows the system does not move or resize a palette that a dialog in another window blocks, where the window's hit
  test uses the app's drag areas (`WindowHost::install_hit_sink`).
- The palette still hides while such a dialog fades in over it or the app is inactive, for a dialog that fills its
  window, for the app's own egui modal, and while a newer modal shows in another window. It also hides for a floating
  layer or a toast over the dialog that reaches past the dialog and over the palette. Palettes without an owner and
  palettes on other platforms hide as before.

### craft-ui-contract, craft-ui-widgets, craft-ui-patterns: a drag sets the check boxes of a group of rows

- In a preferences page, a drag that starts on a check box sets every enabled check box of the same group it passes to
  that box's new value, in both columns of a two-column group and in the rows the host draws. Before, the drag set no
  box in the rows the page draws, since each stood in a row of its own.
- Check boxes in `Field`s of one layout take one drag in every form, as check boxes shown directly in that layout
  already did.
- `Stack`, `Row` and `Grid` have `toggle_sweep` (`ContainerProps::toggle_sweep`): one drag sets the check boxes under
  the container it crosses, in nested stacks and columns too. A nested container with its own `toggle_sweep`, a titled
  section, a list's rows and a popup inside keep their own check boxes apart.
- While such a drag is held, a `MemoView` with check boxes of the group runs in the passes where the pointer crosses one
  of them, or when the drag began on one. The other views of the group replay. Before, all of them ran in every pass.

### craft-text: a canvas text editor's host can take Alt+Backspace and Alt+Delete

- `TextEditorHost::alt_delete_keys` returns the host's `AltDeleteKeys`, which gets both keys with the selection. A host
  without them keeps today's keys: a word delete on the Mac and nothing elsewhere.

### craft-ui-contract: a solid scroll bar's thumb can be seen without the pointer on it

- Under `ScrollBarRest::Solid` the thumb of a scroll area's bar and of a docked bar reaches the non-text contrast
  minimum at rest (3:1, and 4.5:1 in high contrast) on the bar's own track over a panel. In the built-in themes it shows
  more under the pointer. At rest it used to be nearly the track's colour in most themes. A canvas bar with document
  chrome has another track, where Tokyo Night light stays a little under the minimum. Apps that leave `ScrollBarRest` at
  `Thin` see no change.

### craft-ui-widgets, craft-ui-panels, craft-ui-patterns: a search can point at where a result lives

- `CommandPalette` reports the command of the row under the pointer in `PaletteOutput::hovered`, a disabled one too.
- `TargetNote` is a short text beside a part of the window that a `TargetMark` rings. It takes no presses and no focus.
- A `ToolRail` slot tells `commands::shown` where its tools are: its button shows one tool and holds the ones behind it
  (`Shown::holder`). The command palette's callout now rings the slot of a tool, too.
- `commands::shown_all` lists every control that shows or holds a command, not only the first.

### craft-font-instructions: older Chinese and Japanese fonts are drawn with their strokes in place

- A new crate draws glyph outlines in font units and runs the TrueType instructions of the fonts that skrifa lists as
  needing them, such as DFKai-SB and MingLiU. These fonts store a character as strokes that the instructions move into
  place, and without them the strokes are scattered. The outlines of other fonts and all advance widths are unchanged.
- `craft-font-catalog`'s `FontOutline`, the Type 42 fonts of `craft-ps` and the outline measurements of
  `craft-font-manager`'s Appearance filter use it. No call changes.
- The time these instructions can take is limited, for one glyph and for one EPS file. A glyph over a limit is drawn
  without them, as before.
- The instructions run in `vendor/craft-skrifa`, a copy of skrifa 0.47.0 that also limits the work of a single
  instruction. Apps get it with `craft-font-instructions` and need no `[patch]` entry for it.

### craft-ui-contract: a slow second click on a tile without a caption opens no rename field

- In a tile grid that renames in place, two slow clicks on a tile without a caption (a swatch, a brush) used to open a
  rename field over the tile. A slow second click now renames only on a caption. F2 and `request_rename` still open the
  field over a tile without a caption.

### craft-ui-panels: a panel can ask for the width its flyout opens with

- `PanelSpec::flyout_width` is the least width a panel's flyout opens with from a column collapsed to icons. It applies
  while the panel is the one shown and until the user sizes the flyout, and is held to the most width of the panel's
  limits. Such a panel's flyout is also at least the least width of those limits, both when it opens and after the user
  sizes it: when that least width is wider, it wins over the ask. The other panels of the column keep their widths, also
  when that least width is over the column's.

### craft-tablet: a tablet's own mouse or puck is not read as a pen

- The WinTab reader (`wintab`) asks the driver what each cursor is (`CSR_TYPE`). A tablet mouse or a puck reports
  `None`, as a pen that left does, or nothing while the pen is pressing the tablet. Before, its packets were reported
  as a pen's samples.
- It asks again after a tool leaves the tablet, so an airbrush that takes a pen's place reads its wheel.
- A cursor whose type the driver does not report is still read as a pen.

### craft-vectorcraft-format: a member that fails to write is not written again

- After a failed write, `Envelope::field` returns the error without another write. It wrote the buffered rest of the
  member a second time, so a writer that failed once could then receive text with a part missing. `write_file_json`
  writes every member but the document through it. No call changes.

### craft-vectorcraft-format: version 7 for live hearts, arrows and gears

- `VERSION` is 7, and `LIVE_FIGURE_SINCE` names the first version whose documents may hold VectorCraft's live hearts,
  arrows and gears. VectorCraft writes them as plain paths for an older version, and a reader of version 6 refuses a
  version 7 file with `Error::TooNew`.

### craft-table: a delete in an open cell no longer leaves a selection behind

- In an open `CellGrid` cell, Shift+arrows that ended where they began, then Backspace, used to leave the deleted stretch
  marked as selected. The next delete or typed character stopped the app, or in the middle of a text took the wrong
  character.

### craft-font-store: a failed install leaves the files of other programs, and keeps the fonts it replaced

- When an install failed after another program had put its own file in a new font's place, undoing the install deleted or
  replaced that file. It now stays. The font that was installed before is then kept under `.removing/`, and the error
  names the path. When `.removing/` can't be used, the font stays under `.staging/`, and the error says to move it soon,
  because a later install deletes that folder. Before, a font that could not go back was deleted with the temporary
  folder. The check and the move are separate steps, so a file that another program puts there between them can still be
  lost, for example one with the same bytes and time as the new font.
- A failed removal no longer puts a file back over one that another program made in its place meanwhile. The file taken
  out stays under `.removing/`, and the error names the path.
- Files also go back without replacing anything on volumes that have no hard links, where the system has a rename that
  never replaces: on Windows, and on most file systems on Linux, Android and Apple systems. Elsewhere such a file stays
  in the folder that the error names.

### craft-font-store: a removed Language pack's files stay until the removal is on the disk

- When the record of a removal was saved but could not be flushed to the disk, the next operation on the store deleted
  the pack's files all the same. After a power loss the earlier record could then list a pack without files. The files
  are now deleted only after the record is flushed.

### craft-font-store: a Language pack can be removed from a store on a Windows network share

- `remove_language_pack` gave an error on Windows when the font store was on a network share, also on one with a drive
  letter, and the pack stayed. The later cleanup of a removed pack's files did not work there either.

### craft-font-store: files are read and moved in the folder the store holds

- For a family an app made, installs and removals read the files through the folder they hold open, as they already moved
  them. When a link or another folder took the folder's place before the files were compared, an install could report the
  family as installed. It now gives `OwnFontError::InTheWay`.
- An install that has something to change gives `Error::Io` when a link is in the place of `.staging/`, and a removal does
  when one is in the place of `.removing/`. A link in the place of `.staging/` that only keeps old files from being
  cleared away gives no error, and those files stay. No old temporary folder is deleted through a link. An app that
  linked one of the two folders to another folder has to remove the link.
- A failed install puts the files it replaced back also when `.staging/` was renamed meanwhile.
- When a failed removal puts a folder or a link back, it no longer replaces a file or a link made in its place at the same
  moment. What can't go back stays under `.removing/`, and the error names the path.

### craft-font-store: a withdrawn font stays withdrawn when the ledger could not be saved after it

- When `withdraw` or `remove_family` deleted a family's copies in the OS user font folder but could not save
  `os-fonts.json` without them, the next update or reinstall of the family made the copies again. The ledger now lists
  the files with `withdrawing: true` before the copies are deleted, and such an update makes no copies. The version of
  `os-fonts.json` is still 1, and an earlier build reads the file and ignores the new field.
- A change that would save `os-fonts.json` larger than the 16 MiB the store reads now gives `Error::Ledger` and leaves
  the file as it is.
- `withdraw` and `remove_family` give `Error::Io` when a copy can't be read, and the family stays available. Before, that
  copy was left in place and dropped from `os-fonts.json`.

### craft-font-store: font copies in a folder that can't be opened stay listed

- When a family's folder in the OS user font folder can't be opened, `withdraw` and `remove_family` give `Error::Io` and
  the family's copies stay in `os-fonts.json`, so a later withdrawal deletes them. The store took them for gone and
  dropped them from the file, which left the copies in place with nothing to delete them.
- A change to another family no longer drops a copy that a crash left, or a system file the store refers to, while its
  folder can't be opened.

### craft-font-store, craft-font-manager: font previews load again after their threads could not start

- `Previews::request` gives a request back as the new `PreviewError::NotStarted` when no thread of the pool can start,
  and the next request tries again. Before, that request and every later one stayed queued until the app was restarted.
- In the Fonts panel, a license or NOTICE text whose background job could not start or stopped shows the error with a
  Retry instead of no text. An update of the font sources that could not start shows the error too.

### craft-font-store, craft-font-manager: a panic while a font preview loads fails that preview only

- `Previews` gives a request whose load panics back as the new `PreviewError::Stopped`, and its thread goes on to the
  next request. Before, the preview stayed loading and the thread ended. Once every thread had ended, no preview loaded
  until the app was restarted.
- A cached file that panics the WOFF2 decoder is removed and fetched again.
- The Fonts panel offers the whole-family preview for a family whose preview panicked, and does not ask for that preview
  again on its 30-second retry. It asks again when the preview settings change, and when Try Again or a finished
  download ends the notice about a preview server that doesn't answer.
- After a change of the preview settings, the Fonts panel ignores failures that waited from before it.
- A panic in the `Previews::on_ready` callback no longer ends the worker thread that called it.

### craft-font-catalog: a link put in a confined folder after the scan gives no font from outside it

- A font file found in a folder set with `Catalog::set_confined_dirs` is checked again once it is open, by the scan and
  by `load`, `load_within`, `load_single`, `load_family` and `face_data`. A file or folder that was replaced by a link
  after the scan listed it used to give the font the link led to, from any folder the app can read. Loads now give an
  error, or the bytes read from inside the folder while a caller still holds them, and the scan leaves the file out.
- `FaceInfo::open_file` opens a face's file through the same check, without waiting on a named pipe. An app that reads
  font files itself calls it in place of opening `FaceInfo::path`.
- A confined folder is the one its path leads to when `set_confined_dirs` is called. Replacing the folder by a link
  later no longer takes the link's target in; call `set_confined_dirs` again for a folder that moved.

### craft-font-marks: a font in a confined folder is matched only from inside it

- `FaceIndex::update` opens a font file found in a folder set with `Catalog::set_confined_dirs` with the same check as
  the catalog's loads. A link put in the file's place after the scan, to a file of the same size and modification time,
  gave the face the id of the font outside the folder. A rebuild of the index now leaves such a face out until its own
  file is back. Apps change nothing.
- `FaceInfo::read_suitcase_fonts` in craft-font-catalog reads every font of a face's Mac suitcase font with that check.
  An app that calls `read_suitcase_fonts` with `FaceInfo::path` calls it instead.
- `FaceInfo::is_confined` tells whether a face was found in a confined folder. An app that keeps what it reads of font
  files by path keeps confined faces apart from the others.

### craft-ui-panels, craft-ui-patterns: a toolbar that leaves the bottom of the window resizes by steps again

- A panel with a `DockGrid` that `DockArea` moves out of a frame, such as the bottom of the window, or out of a group it
  shared with other panels gets a column of one step. A toolbar too tall for the app window at one step floats there at
  the fewest steps whose tools fit. Its window shows the double arrow, is as tall as its tools and resizes by whole
  steps. Before, the column had no steps: the window kept any size, with blank room below the tools or tools out of
  sight. The outline of the drag is the size of that window, which opens under the pointer.
- `DockArea` reports the `Action::SetColumnSteps` after the move in its actions. A toolbar column an app sets without
  steps still keeps the width it was given, also when it moves or another toolbar joins or leaves it.
- An app that moves such a panel with its own command, or with a `DockDropTarget` of its own, applies the action of
  `DockSizes::missing_steps` after the move.
- A panel dragged out or floated by a command opens under the chrome of its own window: one that keeps to the app window
  (`PanelSpec::allow_native` off) has the band over its title row where other windows open as OS windows, and a compact
  or a grip title row has no rule. Before, such a window opened with too little or too much room for its content.
  `FloatSpace::with_window_chromes` gives a space the chrome by panel, and `chrome_of` and `for_window_of` read it.
  Panels given to `FloatSpace::with_hidden_panels` do not count, unless the window holds no other.
- The window is sized for what it shows: without the panels that only a revealed dock shows, and with the tab that an
  open flyout shows.

### craft-ui-panels: a button after a dock group's tabs stays whole in a narrow group

- Items placed with `HeaderPlace::End` keep at least the room of one control (`size.control.md`) beside a tab strip. In a
  group a little wider than its shrunk tabs, a header button used to get a few points and stood over the drag band,
  which took its clicks. Tabs that no longer fit beside it go to the overflow menu. `HeaderPlace::end(0.0)` keeps
  exactly one control in a crowded header. Headers whose items already had more room see no change.
- A group whose `group_header` shows nothing keeps the same room, so its tabs stay in place when only some of its panels
  have items. Return `HeaderPlace::Start` from `header_place` for a group none of whose panels has any.
- With `HeaderPlace::end_capped(0.0)` the items take one control at every width. The tab strip has the rest of the line,
  where a drag moves the group, and the drag band narrows before any title is cut.
- Tab and assistive technology reach end-placed items after the tabs.

### craft-ui-panels: the empty room of a dock header's end items drags the group

- With `HeaderPlace::End` beside a tab strip, a drag where the `group_header` items leave their room empty moves the
  group, and a double press there minimizes it. A press there only focused the group's panel before, such as in the
  space next to the drag band when the shown panel has no items. It still does. A press on an item, a disabled
  framework control or a label with a tooltip included, moves and minimizes no group. A disabled egui widget of the
  app's own is not told from the empty room. Existing `header_place` and `group_header` code needs no edit.
- A header whose items have a large share, such as `HeaderPlace::end(0.7)`, no longer repaints every other frame at the
  widths where its shrunk tabs start to fit beside one control.

### craft-ui-panels: a press on a tool slot closes its open flyout

- A left press on a `FlyoutButton` or a `ToolRail` slot whose flyout is open closes the flyout, and the release is the
  slot's normal click. Before, the flyout stayed open, and a button with a `click` command ignored that click. A press
  held on opens the flyout again, except on a one-tool button. Where a double-click opens the flyout, it still ends
  with it open, unless it follows a right click at once; on other buttons, such as the rail's "…" slot, a double-click
  closes it (photocraft#28432).

### craft-ui-contract: `EguiStyle::Theme` gives egui's text and outlines the theme's colors, and holds in every OS mode

- Under `EguiStyle::Theme`, labels, weak text, links, warnings, errors, widget text and outlines drawn with egui take the
  theme's colors. Only egui's panel, window and field fills followed the theme before, so an app's own egui text could be
  too faint on the theme's panel. Pressed and strong text, widget fills and the selection stay egui's.
- Where a theme's text color is too faint on the theme's panel or window, in a text edit, or on egui's fill for a widget
  at rest, hovered or open, egui's text is lighter or darker than the theme's, by as much as the contrast minimum asks
  for.
- In a theme whose text is white or black, a label is a step quieter than the theme's text, so strong text stands out.
- With a fixed mode, egui keeps the theme's mode when the OS changes between light and dark. An app that started in the
  OS's mode used to switch egui's style with it.
- With `ModeChoice::System`, egui shows the mode the theme does. The window's own theme follows the OS on macOS, and on
  Windows under a theme with both modes. Otherwise it is the mode the theme shows.
- On Windows, under a theme with one mode or a fixed mode, a window that reports a change of the OS's mode gets the
  theme's mode for its title bar again, shortly after the report and after any press, drag, held key or input method's
  composition. A window whose title bar the app draws is left alone. Another change of the Windows settings can still
  leave the title bar in the OS's mode, because the window does not report it.
- Apps that leave `EguiStyle` at `App` see no change in egui's style or the window's theme.
- In every app, an input method's composition that ends while a system dialog is open (`FrameInput::external_modal`) ends
  in the text field too, and the field gets the committed text. The field used to stay in the composition after the
  dialog closed. Text composed after that, while the dialog is open, still does not reach the field.

### craft-ui-panels: a dialog that gains a footer button keeps every button inside it

- `FooterBar::show_footer_leading` places its dialog buttons by the width they need in the current pass. A dialog with
  footer content whose buttons grew, by a button that appeared or a change from two lines to one, used to keep the
  buttons at their old width: the last ones stood outside the dialog, where a click did not reach them. On Windows this
  was a footer toggle of a properties form with extra buttons; on Linux and macOS it was OK and Cancel.

### craft-ui-panels, craft-ui-canvas: a flyout or a page rename that the app closes stays closed

- The flyout of an `IconicColumn` that `overlay::end_popups` closes stays closed, and the column clears the bound value.
  The flyout used to open again two frames later from the value that still named it, and content that panics did so
  again. An app that clears the value itself after `end_popups` no longer has to. A read-only or disabled
  column cannot clear the value: the flyout stays closed until the value names another panel or none, or the user clicks
  its icon in the read-only column, and the column clears the value once it takes edits. The flyout also stays closed
  after another panic in the column, and when the column is hidden and shows again while it still takes no edits.
- The flyout of a `DockArea` that `overlay::end_popups` closes stays closed while the check of the binding the host gives
  with `flyout` refuses the clear. A change of the open flyout that the check refuses, a click on another tab of the
  flyout too, reports no `DockEvent::FlyoutChanged`; the area used to report it although the value stayed.
- When the panel of the closed flyout leaves the column and the value names the panel that takes its place, that panel's
  flyout opens, also after a panic that ends the run before the popup shows it. The closed flyout stays closed when its
  own panel moves to another place in the column. In a `DockArea` it also stays closed when its panel moves to another
  docked column, and when its column takes another place in the dock because a column before it is removed, inserted,
  hidden or shown again.
- The content of a panel that the check of an `IconicColumn`'s binding refuses or replaces no longer runs for one pass:
  the flyouts follow the value the check leaves.
- `docking::forget_column_flyouts` drops what an `IconicColumn` keeps of its flyouts while it is hidden, and
  `docking::forget_flyouts` drops it for every column of a dock. An app that shows such columns itself calls one of them
  when it removes a column or the dock for good. A `DockArea` does so for its floating windows and its docked columns.
- A rename of a page's name on a `Pasteboard` reports a cancel when `overlay::end_popups` or `overlay::close_popups`
  closes its field. It used to stay open without a field: the name was not shown and could not be renamed again.
- `PopupHandle::ended` tells a component that keeps the open state of its popups in a value of its own that
  `end_popups` closed one of them.

### craft-ui-contract: an app that catches a panic of its UI can close the popups at once

- `overlay::end_popups` closes every popup of the running viewport, and any popup whose content a panic left unfinished,
  without a fade and without running the content again. An app calls it when it catches a panic around its UI and goes
  on. `overlay::close_popups` lets a popup fade, and content that panics did so again in each pass of the fade.
- A panic in a window of its own (`show_viewport_immediate`) reaches the caller after egui has ended that window's pass,
  so the main window's pass goes on. It used to leave the window on egui's stack of running viewports.

### craft-platform, craft-appkit: a drag to another app does not start after the button is released

- On macOS, `SystemDragSource::start` answers `DragError::NoPress` when the primary button is up once AppKit has read the
  drag's picture and made its items. The drag used to start then, with no button held. In craft-appkit, `drag_out::begin`
  checks the button right before the drag starts and has `DragError::NoPress` for it.
- A receiver that takes both the PNG and the TIFF of a dragged picture has the app's decoder read the PNG once, and a PNG
  the decoder can't read is not tried again. The pixels kept for that are let go when the drag ends.

### craft-platform: a panic that repeats is in the crash log once a minute

- The panic hook of `logs::crash` reports a panic with the message, place and thread of the last reported one once a
  minute, and once in each day's crash log. Work an app catches and runs again in each frame used to add a log line and
  a backtrace per frame. `crash::take_last` has every panic as before. When the crash log could not take the report, a
  repeat tries again once a second.

### craft-ui: an app sets the remaining looks of shared components, and puts its own icons in place of shared marks

An app sets these with an `Adjust` of the named style, for the whole app or an area. All are unset or at today's value by
default, and without them everything is drawn as before.

- **Texts.** `TextLook` has `strike`, `align`, `font` and `line_spacing`, which every shared component draws and measures
  with. Text the user edits is not struck, and graph annotations take no line spacing. `TextOptions` and `TextRun` have
  `font` and `line_spacing` too: a family with no face falls back to the role's face, and a spacing that is not finite or
  not above zero sets none. In all of them but graph annotations a line is no higher than the role's line height at the
  text's size, times the spacing, so a component keeps the same room for every family.
- **Marks.** `OwnIcons` lists an app's own icons in place of shared ones: any catalog icon by its name, and the marks
  components draw themselves by the names in `style::marks` (disclosure, submenu, dropdown and scroll arrows, check,
  dash, radio, dots, reset marks, the colour marker). `Looks::own_icons` applies a list to the app,
  `Overrides::own_icons` to an area. A shared icon that the theme's icon pack draws itself, or its built-in set other
  than the default one, shows over a list for the app and under one for an area.
- **Frames.** `ListStyle`, `TableStyle`, `TileGridStyle`, `TabStripStyle`, `UndoListStyle` and `SwatchTableStyle` have a
  `surface`: a frame or a fill round the whole component. `ClipLook` has public fields and is one style for every clip
  lane, row and transition: a line round each clip, the width of the selected outline, where the name stands and what a
  lock stripes.
- **Handles.** `HandleLook::shape` sets the outline of the handles of a transform box and its rotate knob, a path, a
  warp, a blur pin and every other component whose style has a `HandleLook`. The pen tool, the ports of a graph node and
  the cross at the start of a text on a path keep theirs. `CurveGraphStyle::point_shape` sets that of curve points.
  `HandleShape::outline` and `HandleLook::outline` give the shape to a component that paints its own.
- **Rules and bands.** `ContainerStyle` holds how a container draws and spaces its regions: the colour and width of the
  rules, the line and glow of the one above a header (`rule_above_look`, which follows the area's `PanelRules` when
  unset), whether each is drawn where the container asks for one, a band behind the header with its corners and inset, and
  the room around the header's rule, the footer and the end region. `ContainerStyle::is_of` tells which containers it is
  for (`SectionStyle`, `DialogStyle`, and `DialogFrameStyle` for a `DialogFrame`). `TabStripStyle::rule` draws a rule
  under the tabs, `DockGroupStyle::rule` one between a dock group's tabs and its body, and `RibbonRowStyle::rule` those of
  a ribbon's group row.
- **Scroll bars.** `ScrollStyle` is the look of every scroll bar and of the marks at scrolled edges, of scroll areas,
  lists, tables, grids, canvases and timelines: a bar's colours, width, thumb width and shortest thumb (a bar with no
  colour at rest shows only under the pointer), the grips of a thumb whose ends zoom, and the fade and line at an edge
  past which content is hidden. Content leaves the room of the bar as the app sets it.
- **Spacing and sizes.** `FloatingGroupStyle::surface` is the surface of a floating dock group, `StartScreenStyle` the
  padding of the start screen's page and rail, `SwatchTableStyle::gap` and `row_gap` the space between the cells of a
  table of colours, which a `SwatchRoom` follows. `ColorSamplerMarksStyle` has a dot and a gap before the ticks,
  `OutlineStyle::rect_line` places the hover line of a rectangle, `HistogramStyle::quarter_rule` and the grid of
  `CurveGraphStyle::look` set the quarter rules, and `ListRowStyle::sizes` holds how a row draws its stripe.
- The app values `ScrollBarRest`, `ScrollBarSize`, `ZoomEnds`, `ScrollFades`, `SectionRhythm`, `FloatingGroupLook` and
  `GreetingInset` choose what these styles start from; an `Adjust` runs on top and wins.
- `PartsCx::scroll_with` declares a scroll bar whose thumb is as long as its look paints it. A timeline's zoom bar under
  `ZoomEnds::Grips` uses it: a press takes the thumb where it is painted, also when it is at its shortest.

### craft-develop: Shadows and Highlights take about half the time

- `camera_raw`'s Shadows and Highlights give the same bits in about half the time on 2 and 4 cores, and faster still on
  more. They hold up to eight blurred copies at once, up to 110 MB for a large photo while they run; on wasm32,
  which builds the copies one after another, they hold one.

### craft-ui-panels, craft-ui-patterns: a panel floated from an open flyout stays open

- Dragging the open flyout of a column collapsed to icons into empty room, by its tab or by the band beside the tabs,
  floats the panel or group expanded and closes the flyout. When the flyout showed all of the column, the window used to
  stay collapsed: its strip of icons moved to the pointer with the open flyout beside it. The flyout's Float button and
  the Float rows of its menu do the same. A group floats with the tab the flyout showed selected. A column dragged by
  its icons or its grip still floats collapsed.
- `DockArea` closes the open flyout (`DockEvent::FlyoutChanged` with no panel) in the pass that finds its panel out of a
  collapsed column: the panel floated or closed, or the column expanded. The flyout used to open again by itself when
  that column collapsed. The Float button's close now comes in that pass too, once the workspace holds the float.
- `DockDropped::then` lists the actions that expand the column and select the shown tab as needed. A host that applies
  `DockDropped::action` itself applies them in order after its workspace accepts that action.

### craft-ui: an app changes a component's look, or an area's tokens, from its own code

- `Adjust<S>` changes the style `S` of a component after the shared style function ran, so what it does not name keeps
  following the theme, the density and later changes to the shared look. `Looks::adjust` applies it to the whole app,
  `Overrides::adjust` to everything in a `with_env` scope and `Props::adjust` to one instance. They run in that order. A
  scope reaches the parts of composites and the popups opened in it; a dialog shown through a `DialogHost` takes the
  changes around `DialogHost::run`.
- `TokenAdjust` changes the resolved tokens of a scope: `Overrides::adjust_tokens`, or `ThemeScope::adjust` for a
  container's own scope. Its function also gets a `TokenCx`: the mode, contrast and density of the tokens.
  `Overrides::theme` gives a `with_env` scope a theme, mode, contrast or density.
- An `Adjust` restyles the keyboard focus, but can't take it away: where nothing visible is left of it, the control has
  the shared focus ring, and a focus mark a component draws itself has its old colour. A `TokenAdjust` can't clear
  `line.focus` or make `stroke.focus` too thin to see.
- Style fields are open but not stable: this changelog names each one renamed, retyped or removed and what replaces it.
- Component styles are public and exported, those of the private parts of composites included (`TitleFaceStyle`,
  `HeaderTextStyle`, `LabelStyle`, `SegmentStyle`, `SlicerTileStyle` and others), and so is every field that gives its
  look whole when an app sets it alone. A style or field that stays private says why with `#[style(closed = "why")]`,
  which the `style/open` rule of craft-design-lint checks in this workspace. The derive accepts private styles and
  fields as before, so an app's own components need no change.
- The padding of a collection's style goes around its header and rows: the collection counts its columns and tiles, and
  measures its rows, in the room the padding leaves. An app's own `Collection` with a padding in its style that takes this
  padding off its width in `item_layout` or adds it in `ideal_width` returns it from `Collection::padding_in_layout`, or
  the padding comes off twice; one without a padding needs no change.
- `TileGrid::column_width` holds the padding of the grid's style.
- The toggles of a list's sub-rows (`ItemSource::sub_row`) take presses where an adjusted `ListRowStyle::sizes.indent` draws
  them. An app's own `Collection` whose rows draw sub-rows by an adjustable indent returns it from
  `Collection::sub_row_indent`.
- A component without an adjustment looks, measures and takes presses as before.
- `docs/craft-framework.md` 4.6 lists the ways to change a shared component from an app, and `docs/porting.md` follows it.

### craft-ui-patterns, craft-draw: an open preset picker can scroll to a preset

- `PresetPicker::reveal` scrolls a preset into view in the open popover, once, and `PresetState::open_around` opens the
  groups a row stands in.
- `BrushPickerState::reveal` asks the open Brush Preset picker for both, for a preset the user just made.

### craft-ui: an app sets a text's capitals, weight and size, and the options of inner controls

- `TextLook` has `case`, `weight` and `scale`, and `TextRun::look` applies them with the role. Every component that has a
  `TextLook` for a text in its style measures and draws the text with all of it, so an `Adjust` can set menu headings in
  capitals or a tab's label larger. The accessible name stays as written, and text a user edits or copies keeps its
  letters. A look that sets none of the three measures and paints as before.
- Texts in capitals follow the interface's language: in Turkish and Azerbaijani an `i` keeps its dot (`İ`).
  `TextRun::spans` holds the text as written also in a role in capitals, and `TextRun::full_text` gives the capitals.
- `Change` runs an app's code on every component of one type in a `with_env` scope (`Overrides::change`), those a dialog, a
  panel or another composite builds inside included: `Select::change("myapp.every-mode", |select, _| ..)`. The component is
  measured with the changes it is shown with.
- A composite of an app's own that builds a component only to measure it passes it to `MeasureCx::built_child`,
  `built_labelled`, `built_container` or `measure_built_item`, so that an app's changes count there too. `child`,
  `labelled`, `container` and `measure_item` work as before.
- `MenuItemStyle::heading` is the look of a heading row.
- `craft_ui::display::grown_look` replaces `grown_role`, which is deprecated.
- `TextOptions` has four more public fields. An app that builds one field by field adds `..TextOptions::new()`.
- The rule `style/text-role` of craft-design-lint flags a `TextLook` read for its role alone. It checks this workspace.

### craft-ui: five layouts that kept another size than they drew

- An icon-only `ToggleButton` with a trailing icon has room for both icons and the gap between them, in a row and stacked. It
  was measured without the gap, and the icons reached past its edges.
- The number field of a stacked `SliderField` is as high as the other fields of a ribbon whose rows (`RibbonLook::row`) are
  higher than a control. It was squeezed to a control's height, and the room kept for it stayed empty.
- A `ToolRail` with a `ThemeScope` of its own, a dock's columns collapsed to icons and the shortcut dialog's category list
  take their sizes from the area they are shown in. They took the window's, so inside an area with another density a rail
  counted the wrong number of columns and a collapsed window had the wrong height. `StyleCx::with_scoped` gives the style
  context of a scope inside the one a `Ui` is in, and `IconicSizes::of_scope` a collapsed column's sizes there.

### craft-ui-panels: a right click on a tool of a rail can offer its settings

- `RailTool::settings(label)` names a row for the tool's settings. A right click, or the Menu key, on the button that
  shows the tool opens the flyout with that row under the tools and a rule, and a tool alone in its slot opens a menu of
  the row alone. `ToolRailOutput::settings` is the tool whose row ran. A hold, a drag off the button and a double-click
  open the flyout without the row, and a tool with no name set works as before.
- `FlyoutButton` reports the row in `FlyoutOutput::settings_ran`.

### craft-ui-panels: a right click on a tool slot selects its tool

- A right click, or the Menu key, on a `ToolRail` slot with a flyout selects the tool the slot shows as well as opening
  the flyout, as on the Extra Tools slot. A slot whose shown tool is disabled only opens it (photocraft#28433).

### craft-ui-panels, craft-ui-patterns: the Float button in icon-column flyouts is a dock setting

- `DockConfig::flyout_float_button` (builder `flyout_float_button(on)`) shows the Float button in the header of an iconic
  column's flyout, for a panel that may move and float. It is off by default, so a flyout's header has no Float button,
  as before craft-libs#7965. An app that wants the button turns the setting on.

### craft-timeline, craft-ui-widgets, craft-layers, craft-font-manager: widgets follow their own axis under a right-to-left interface

- Right Arrow on a focused `TimelineRuler` steps the playhead to a later frame under a right-to-left interface too, and
  Left Arrow to an earlier one. They were swapped, while the ruler itself runs left to right in both.
- A `NumberField`, `Select` or `FontPicker` that declares `ltr_axis` reads a sideways wheel in that order.
- The marks a `SplitButton`, `Disclosure`, `TextField`, `ListRow`, `FindingsSummary` or `FontPicker` draws, and the
  controls inside a `SliderField`, `LinkedFields` or `BlendPair`, follow the widget's `ltr_axis` as its parts do. They
  used to mirror with the interface, so a `FontPicker`'s warning icon stood away from the part its tooltip hangs on.
- Under a right-to-left interface a long title of a `ListRow` with `heading` no longer runs under the row's detail.

### craft-ui-canvas: a canvas can keep its smart lines on whole pixels

- `Canvas::whole_pixel_smart_lines` draws the smart lines over that canvas as one opaque pixel instead of centred on the
  edge they mark, for an app that wants that look where it draws the picture without the GPU. The default is centred.

### craft-ui-contract: a drag between windows drops in the window under the pointer

- On Windows and Linux, a drag released over a window whose display has another scale than the source window's lands
  under the pointer. The drop used to land at another place in that window, or nowhere. The drop mark and the end the
  source reads are placed the same way.
- A drag whose window closes while the button is held ends without a drop. Its session used to stay, and no other drag
  could start.
- New: `WindowHost::viewports_under(viewport, at)` lists the shown windows under a point of a window, the topmost first,
  at each window's own scale. `WindowHost::viewports_at` still takes a desktop point in one shared scale.
- Of overlapping windows that never had the focus, `WindowHost::viewport_at` and `viewports_at` list first the one that
  is smallest on the desktop, whatever the scales of their displays.
- `WindowHost::viewport_at`, `viewports_at` and `viewports_under` list a palette or another window that stays on top
  before the ordinary windows, and one kept at the bottom after them. On Windows, a window that came to the front is
  listed together with its OS owner and the other windows that owner owns: a focused palette puts the main window in
  front of the document windows that had the focus before it. On X11 the same holds for a document window that belongs to
  the main window, which is listed before it. A window that passes the pointer to the windows behind it
  (a tooltip's) is not listed. A window the app opens with egui itself counts with the level, the visibility, the pointer
  passthrough and the owner of its `ViewportBuilder`, or with the level, the visibility and the passthrough an egui
  command gave it since. `WindowAction::Raise` leaves such a window at its level.
- A window that `WindowAction::Raise` brought to the front is listed before the other windows at its level, the focused
  one included, until a window takes the focus or the focused one is pressed, moved or resized.
- New: `WindowHost::covered_at(viewport, at)` tells whether a point of a window lies behind another window of the app, or
  the window is minimized or hidden. After `drag::front_window_only(ctx)` the running drag drops only in the frontmost
  window under the pointer, and selects no tab in a window behind it. A window-wide target follows the same rule; the one
  in the source's window still takes a drop outside every window of the app. Where the platform tells no window position
  (Wayland), targets take drops as they do without it.

### craft-ui-contract: a container with a left-to-right axis scrolls in that order under a right-to-left interface

- The body of a container that declares `ltr_axis` shows the left of its content at offset zero under a right-to-left
  interface, and the wheel, the scroll bars, a drag held at an edge, a reveal of a child and the AccessKit scroll
  actions all move it in that order. Before, the content started at the right while the bars and the wheel's room were
  registered for the left, so a horizontal wheel did not scroll into the content. The container's header, end region
  and vertical bar keep the left-to-right order too. A labeled container still lines up with the rows around it: its
  label, the places of its header and end region and the side of its vertical bar mirror, and the order inside each
  region does not.
- A horizontally scrolling layer opened from inside such a container takes the wheel in the direction it lays its
  content out in: the interface's, unless the layer declares `ltr_axis` itself.
- In every body that flows right to left, a drag held at the left edge scrolls on and one held at the right edge
  scrolls back; they were swapped. When the bars take lanes of their own, the horizontal bar leaves the corner under
  the vertical bar, at the left. With overlay bars, the horizontal track spans the full width.

### craft-ui-contract: what a component with a left-to-right axis shows from its paint keeps that order

- The children, labeled children, containers and faces that a component with `ltr_axis` shows from `paint` and
  `paint_over`, or measures through `MeasureCx`, run left to right under a right-to-left interface, as its own parts
  do. They used to mirror. Directional icons it draws with `PaintUi::draw` keep that order too. A layer opened from inside still follows the
  interface.
- A face or a member of a collection's run (`Collection::MEMBERS`) that declares `ltr_axis` itself keeps its order, and
  the member's accessibility node, or the face's part's, reports it. The declaration used to have no effect there.
- A horizontal scrub drag (`Component::scrub`) on a component with `ltr_axis` raises the value to the right under either
  interface direction.

### craft-ui-contract: a collection or an edge pane with a left-to-right axis uses one direction

- A collection that declares `ltr_axis` lays out its cells, header labels, empty state, body below the rows and
  painted scroll bars left to right under a right-to-left interface, as its header presses and scroll bar presses
  already worked. Before, a press on a header cell could sort the column on the other side, and the scroll bar was
  painted at the left while it took presses at the right. `ItemCx::env`, and the components shown in the collection,
  have that direction too.
- Components that a collection with a body `transform` shows from `paint_body_under` and `paint_body_over` take their
  context, such as the direction, from the collection. Before, they took the window's.
- An edge pane that declares `ltr_axis` has its resize grip on the edge toward the centre under a right-to-left
  interface. The grip was on the window's edge, so the pane could not be resized from the edge beside the centre.

### craft-ui, craft-platform: a text caret follows the system's blink setting

- Text fields, the notes view and the canvas text editor blink their caret for the times the system gives, and keep it
  shown where the user turned blinking off. They blinked every 0.53 s whatever the setting; that rate stays where the
  system gives none.
- With reduced motion the caret doesn't blink. `MotionMode::Reduced` plays `MotionKind::Blink` as `Playback::Solid`; it
  was `Playback::Run`.
- `Watcher::caret_blink()` and `SystemReader::caret_blink()` read the setting on Windows, macOS, GNOME, and other Linux
  and BSD desktops with GTK settings files, off the UI thread. `CaretBlink` holds the two times;
  `Animate::blink` applies them.
- The main window rereads the desktop's title bar button layout each time it gains focus. The system reader is told
  the app is active each time a window gains focus while no app window had it. Both used to happen only on the main
  window's first focus gain.
- For tests, `craft_ui::testing::style::report_os_caret_blink` and `SystemReader::report_caret_blink` report a setting,
  and `os_activation_count` and `SystemReader::activation_count` count the activations.

### craft-platform: a text caret on Cinnamon follows the desktop's blink setting

- On Cinnamon `Watcher::caret_blink()` and `SystemReader::caret_blink()` read `cursor-blink` and `cursor-blink-time` of
  `org.cinnamon.desktop.interface`, through the settings portal and, for a key it has no value for, `gsettings` (on the
  host from a Flatpak). Before, they read only the user's GTK `settings.ini` files, which do not hold the desktop's
  setting.

### craft-automation, craft-ui-contract: a busy window keeps an agent's request

- A request to a window that is drawn but busy stays in the queue for up to `REPLY_DEADLINE` (60 seconds) and runs when the
  window is free within that time. After it, the request is given back and never runs. The control server used to give it
  back after 2 seconds with the message that the window isn't being drawn, for example while a first agent ran a long
  command. A window that is not drawn still gives its requests back after 2 seconds.
- `AgentLink::limits` serves agents under the app's own `ServerLimits`.
- `control::undrawn_error_after` names the limit in use; the server's replies use it.
- `WindowHost::drawing` is new: any thread may ask whether a pass runs and how many the root window has ended.

### craft-automation: the agent link reads and writes its files off the UI thread

- `AgentLink::sync` no longer reads or writes the token and connection files on the calling thread. A slow settings
  folder used to stop the window for as long as each start, stop and check of the connection file took. The work runs
  in order on one thread. The link asks the root window for a frame when a result changes something, and that frame's
  sync returns `LinkUpdate::requests` or shows the problem. A stop still frees the port before `sync` returns.
- Dropping the link finishes the file work that waits, so the connection file is gone when the app has closed. It waits
  5 seconds at most for a folder that doesn't answer.
- `AgentLinkStatus::starting` is new, and the Agents page shows that the connection is starting (`agents.starting`).
  A status line that changes while the page is open is announced to screen readers.
- `AgentLink::jobs` takes the app's `Jobs`. An app test that reads the link right after one `sync` passes `InlineJobs`.

### craft-behavior, craft-ui-panels: a panel dropped beside the canvas can take a dock column

- `Permissions::side_edge_columns`: a panel dropped at the start or end edge of the docked area becomes the innermost
  column of that edge's dock, or a new dock, instead of a frame of the docked tree, so it collapses to icons and keeps
  its own width. Off by default: nothing changes until an app turns it on. A frame that already stands between the
  canvas and the dock keeps the frame drop, and saved layouts load as they are.

### New Document: print and screen presets show their resolution in pixels per inch or per centimetre

- `NewDocumentDialog::print_resolution_unit` and `screen_resolution_unit` set the unit the preset cards read
  ("4 × 6 in @ 250 ppcm") and the Resolution field takes with a card. The default is pixels per inch, and the
  resolutions themselves stay in pixels per inch.
- A recent document or saved preset reads its resolution in the unit it was made in.
- For an app with its own settings type, `DocumentSettings::set_resolution_units` hands the units to its setup; it does
  nothing by default.

### craft-layers, craft-ui-contract, craft-ui-widgets: a rename can keep only the first line of entered text

- `LineBreaks::FirstLine` is new: a single-line field takes only the first line of typed, pasted, composed or dictated
  text, so no line break gets in. Vertical tab, form feed and the Unicode line ends count as breaks too. Text that
  starts with a line break gets spaces for its breaks.
- `LayersPanel::rename_first_line(true)` switches it on for the name field, and `rename_first_line` does so for the rename
  editor of a `List`, a `Table` or a `TileGrid`. Without the call nothing changes.

### craft-draw, craft-ui-contract, craft-ui-patterns: several brushes can be selected in the Brushes panel

- In `BrushesPanel` a Ctrl or Cmd click adds a brush to the selection or takes it out, and a Shift click selects the
  brushes from the last one to the one clicked. A plain click still selects one brush and loads it. Select All stays with
  the app. Space on the focused brush still loads it, and Ctrl+Space toggles it in the selection. Escape stays with the
  app and leaves the outline.
- New `SpaceAction::PickLead`: Space picks the lead row alone, as a click does, also in a list or grid that selects
  several rows, where the default toggles it. `PresetBrowser` with `view_selection` sets it, and turns off
  `CollectionProps::escape_clears` so that Escape reaches the app.
- With `PresetBrowser::view_selection`, the Delete keys on a selected preset, Delete in the row menu of a selected preset
  and the footer's Delete report one `PresetEvent::Delete` for each selected preset that is shown, in display order; a
  selected preset in a closed group is left out. The Delete keys on a preset that is not selected (one the arrow keys
  moved to, or one a Ctrl or Cmd click took out) report that preset alone, as the row menu does. The Delete keys on a
  group and the row menu's Delete Group report that group alone. The footer still reports `PresetFooterEvent::Delete`
  while no preset that can be deleted is selected.
- With `view_selection`, a pick of a group's row leaves the selection. In the Brushes panel's list a click on a group's
  title removed the loaded brush's outline.
- In the list of a `PresetBrowser` a Ctrl, Cmd or Shift click on a preset's thumbnail selects as it does on the name.
  `CollectionProps::thumb_modified_picks` turns this on for other lists whose thumbnails have no command of their own;
  the default leaves a modified click to the thumbnail.
- `PresetBrowser::select_all(false)` leaves Select All to the commands around a browser that selects several presets.
- `PresetBrowser::rekey_selection` tells a browser with `view_selection` that rows have a new key, so the selection stays
  on the presets the user selected when a move or a delete changes which preset of a shared name comes first.
  `BrushesPanel::browser_id` gives the id to name.

### craft-ui-contract: measuring keeps the focus of an app's own widget

- An app's own egui widget that holds the keyboard focus keeps it while a container measures its body and while
  `measure_slot`, `LiveRoom` and `Pages` measure hidden content. A text field keeps its selection too. Before, the
  hidden run drew the widget disabled and egui dropped its focus, for example in a resizable dialog whose least size
  changed. While a widget holds the focus, the hidden run sees none of the frame's input events, so a key acts once, in
  the run that shows the widget. A widget that is drawn disabled, or only in a hidden run, still loses the focus.

### craft-behavior, craft-imaging: a Fixed Ratio marquee keeps its ratio at the canvas edge

- `MarqueeTool` holds a Fixed Ratio rectangle inside the document at its ratio, also for a press outside it. Its box used
  to run past the edge, where the app's selection cut it to another ratio. The outline of the drag is the committed box.
  A drag that the document's edge leaves with no area, as one beside the document, deselects with New or Intersect and
  reports nothing with Add or Subtract; a drag inside the document that its ratio leaves with no area (along one axis)
  selects the pixel under the press, as before.
- `MarqueeGesture::size_to_inside` is `size_to` for a document that covers a given rectangle.

### craft-font-marks: the user's font library data, read only

- New crate, `craft`'s `font-marks` feature. `LibraryReader` reads the collections, tags, favorites, library folders and
  smart filters of the user's font library. It does not watch the file: call `LibraryReader::refresh` to read a changed
  file again. It never writes, locks or moves the file. A missing, damaged, oversized or newer file gives empty data
  with the reason in `Library::state`.
- `FaceIndex` finds the faces those name among a `craft-font-catalog` catalog's fonts. `ResolvedMembers::missing` lists
  the ones it doesn't find: the font isn't installed, or its file couldn't be read or has changed since the catalog's
  scan.

### craft-ui-canvas, craft-ui-contract: a held Hand or Zoom lasts while another window shows a canvas

- When canvases in several windows share one `Momentary` set, a key hold ends only when its key goes up in the window it
  began in, or that window loses the focus or closes. A canvas in another window used to end it in the same frame, as it
  never saw the key, and the drag went to the selected tool. That window's modifiers no longer change the held tool.
- A drag keeps the momentary tool it began with when another canvas of the set runs after the key goes up.
- The shared momentary Hand, Zoom and Rotate View move, glide and paint only the canvas they were last pressed on; the
  other canvases of the set are left alone.
- Breaking, `craft-ui-contract`: `runtime::commands::HeldDown` gains the public field `viewport` (the window its key
  went down in), so a struct literal or an exhaustive pattern of it outside the crate no longer compiles.

### craft-font-manager: a recently used glyph keeps its font

- The Glyphs panel draws a recently used glyph in the font it was picked from. The same character from two fonts is two
  entries. Settings saved with plain characters still load; those entries show in the panel's font until they are used.
- `GlyphsPanelOutput::font` and `GlyphCellMenu::font` name the font of the picked cell. A host inserts the glyph in that
  font; one that reads only `activated` inserts a recent glyph in another font than its cell shows.
- `GlyphsPanelOutput::recent` and `GlyphCellMenu::recent` say that the picked cell is a recent glyph with a font of its
  own, which keeps it also where it is the panel's.
- One click on a recent glyph selects it, a double-click or Enter inserts it once. Where the host cannot insert, a used
  character still becomes recent.
- One glyph is selected in the panel, in the row or in the grid, and the footer names it. The selection stays on its
  character when the panel's font changes.
- Breaking: `GlyphsPanelSettings::recent` holds `RecentGlyph` (character and font) instead of `String`.
  `RecentGlyph::from("…")` is an entry without a font. An older version can't read the new list.

### craft-font-manager, craft-ui-widgets: tooltips in the Glyphs panel

- A glyph cell whose `GlyphSource::describe` gives a glyph id or a name has a tooltip of its glyph id, code point
  and name; a recently used one also names its font. Any other cell keeps the character and its code point.
- The font, style and category lists and the zoom controls have tooltips.
- `ThumbnailSlider::tooltips` gives the slider's two buttons and its track tooltips; without it they have none, as before.

### craft-font-manager: host sets grouped in a dropdown

- `FamilySet::menu` lists a font picker's host set in a dropdown with the other sets of the same menu name, in both
  filter layouts, instead of giving it a toggle. One set of a dropdown is on at a time, and Any turns it off. The list
  has a search field when it is long. `FamilySet::section` groups the entries under headings, and `FamilySet::series`
  gives an entry a swatch of a theme data color. Sets without a menu keep their toggles.
- Narrowing the list to a set looks each family up once, so a large set no longer costs a scan of its names per row.

### craft-ui-canvas, craft-draw: the active artboard's name is semibold

- `Pasteboard` draws the name of the active artboard in the semibold face and the other names in the regular one; the
  colours stay. The name's click area and its cut follow the wider text, and so does the label area of
  `ArtboardOverlay`, for every board of its selection.

### craft-font-catalog: reading parts of a cataloged font file

- `FaceInfo::is_file_current` says whether a face's file is still the one the catalog read.
- `open_font_file` opens a font file, and only a regular file. On systems with a known nonblocking flag it does not wait
  on a named pipe.
- `read_suitcase_fonts` gives up to 256 fonts of a Mac suitcase font from one read of at most 256 MiB of its resource
  fork. A damaged fork can give only some of its fonts. Off macOS it gives none. It returns an error when the file or
  its fork can't be read at the moment.
- `Catalog::load` returns `FontFileError::Io` when a suitcase font's resource fork can't be read. It returned
  `FontFileError::NotAFont`.
- `Catalog::faces_with_versions` gives the listed faces first, then their other versions, from one catalog snapshot.

### craft-ui-panels, craft-ui-patterns: a dock host greys panel commands and shows the menu button per panel

- `DockPanels::dock_command_enabled` greys a dock command of one panel while the host's state holds it, in the panel
  menu, the tab menu and a docked icon's menu, without changing the panel's permissions. A held command also stops the
  double clicks that run it, and a held Float hides a flyout's Float button. The default enables all.
- `DockPanels::panel_menu_button` shows the panel menu button on the group of one panel that has no rows of its own.
  The default is off, as before.

### craft-mcp-server: a JSON-RPC batch stops once its replies pass 64 MiB

- A legacy JSON-RPC batch (an array of messages) writes a reply line of at most 64 MiB, counting the errors still owed
  to later messages. A result that does not fit beside them is replaced by a -32603 error for its id (the request still
  ran), and the messages after it do not run: each request among them gets the same kind of error, and a malformed one
  gets the error it would get anyway, so every request is still answered. A batch whose errors alone would not fit is
  refused with -32600. A batch is unchanged when its replies and the errors that later messages would get all fit
  together in the 64 MiB; a large result followed by more requests can be cut even when the replies it would have got
  fit, so send large-result calls in their own batch.

### craft-behavior, craft-draw: W and H scale the box of a straight line

- A length typed in W of a box with no height, or in H of a box with no width, scales the box about its reference point,
  and a flip mirrors it. It used to leave the box as it was, because `BoxState::scaled_about_pivot` returned a flat box
  unchanged (storytold/vectorcraft#14536).
- Against a start box with no height or no width, `BoxState::parts` reads the scale of the side it has and the angle. It
  used to read 100 % and 0 degrees whatever the box was.
- A W or H whose side has no length changes nothing, the linked side included. A turned box set to a width of 0
  keeps its direction, and its H and angle read the side it has left. A line set to a length of 0 takes the next one
  typed.
- W and H of a box that its skews fold onto one line both scale the line, with the link off too, and a negative length in
  either field mirrors it along itself. `BoxState` treats a box as collapsed when its corners are on one line up to
  rounding; scaling some of those boxes used to move them off their reference point.

### craft-behavior, craft-draw: a distorted transform box reads its longer sides

- `BoxState::parts` reads W and the angle of a box that is no longer a parallelogram from the longer of its top and
  bottom, and H and H skew from the longer of its left and right. Before, it always read the top and the left, so a
  bottom-right corner pulled out left the fields at 100 % and 0 degrees (storytold/photocraft#25396). A parallelogram
  reads as before.
- `TransformFields::position_decimals` and `TransformBar::position_decimals` set how many decimals X and Y show, apart
  from W and H (storytold/photocraft#28332).

### craft-behavior: a centred reference point stays at the middle of a distorted box

- A reference point at the centre of a transform box stays at the mean of the four corners when a drag distorts the box.
  It used to go where the diagonals cross. `BoxState::point_at` gives the same centre, and `BoxState::origin_of_pivot`
  reads a point there as the centre of the starting rect (storytold/photocraft#27205). A box that is only moved, scaled,
  turned or skewed keeps the centre it had.
- A distorted box scaled about its centre keeps the reference point there. It scales in the document, no longer through its
  perspective, so an even scale keeps its shape (storytold/photocraft#28334). A flip about the centre only swaps the corners.

### craft-window: macOS displays have a work area

- On macOS, with the `appkit` feature and a main-thread listing, `ListingWindows` (and `embed::listed_monitors`) gives
  each display the part of the screen that the menu bar and a visible Dock leave free as `Monitor::work_px`. Placement
  used to take 48 points off the display's height instead, so a window as tall as the screen allows reopened with a
  strip of the desktop under it. Displays of different scales are still not listed.
- `craft_window::restore::place_framed` places a window whose frame is drawn around the saved size. `app::run` uses it
  on macOS when it restores a saved window, so one with a native title bar that is fitted to a display is no taller
  than the work area, its title bar included. A window laid across displays keeps its size as before.

### craft-ui-patterns: Save for Web's automatic color count and a greyed dither amount

- `SaveForWebOptions` gains `auto_colors` (serde `autoColors`, default off) and `automatic_colors()`: with the
  Restrictive table the color count can be automatic, and the Colors field then reads Auto instead of a number.
  Picking Restrictive turns it on (also while Restrictive is held), a typed count turns it off once it is committed,
  and a cleared field with Restrictive turns it back on. Picking another table turns it off again. A preset matches
  the settings by what they show: the count is left out while it is automatic. Hosts that read it keep only the
  table's colors the image uses.
- Automation's `colorTable` and `colors` writes follow the form: Restrictive makes the count automatic and a count
  turns that off. 4-Up's half and quarter panes always carry a count.
- The dither Amount slider of GIF and PNG-8 greys with No Dither and keeps its value.

### craft-ui-patterns, craft-automation: the preferences search lists every match in a results panel

- In the classic `PreferencesWindow`, Enter or a click on the suggestion list's see-all row opens a panel titled
  `Results for "<text>"` with every match and each setting's description under it. The row used to do nothing but
  close the list. The panel works by keyboard: arrows, Page keys, Home and End move, Enter picks, Escape closes it.
- A pick clears the search, shows the setting's page, scrolls to the setting's row and draws a box around it for two
  seconds. No value changes. `PreferencesState::pick_result` does the same from code.
- `patterns::preferences::results` gives every match, `suggestions` the first few of them, and `Suggestion` has the
  setting's `description`.
- `PageInfo::settings` names the settings a custom page draws (`PageSetting`; `PageSpec::settings` and `SettingSpec` in a
  hand-written model), so the suggestions and the results list them. The page draws each one inside `setting_row`, which
  gives it the highlight after a pick. `AgentsPage::settings` lists that page's settings, and the page uses `setting_row`.

### craft-pdf: a decode pays for the encoded bytes it reads

- `DecodeBudget`'s `decode`, `decode_within`, `decode_with_damage`, `decode_strict` and `decode_contents` methods
  charge each decode of a filtered stream at least the length of its encoded data, on success and on failure, a
  decode stopped by its own limit included. A long stream that decodes to little or nothing (whitespace under
  `/ASCIIHexDecode`, say) referenced thousands of times from one page's `/Contents` used to be scanned each time for
  free. Unfiltered streams, and decodes that make at least their encoded size (as Flate and LZW usually do), are
  charged as before. A stream whose `/Filter` can't be read, or whose chain can't be decoded here, still pays
  nothing. `decode_stages_within` is unchanged.
- What those methods return has a capacity of at most twice its length.

### craft-metafile: the writers can invert what is below a shape

- `write::Op::Invert` inverts what is below a path's interior in an EMF or a WMF, as a white fill under the `R2_NOT`
  mix mode. A reader that plays no mix modes paints the path white. `write::Wmf::oversized_inversions` says that a WMF
  left out an inverted path that one record cannot hold.
- `write::PictWriter::invert_poly` writes a QuickDraw `InvertPoly`.
- An app that matches every `write::Op` variant gets a new one to handle.

### craft-metafile: QuickDraw pictures play their transfer modes and more QuickTime images

- `parse_pict_blended` reads a PICT with the blend each item needs (`Blended`, `Blend`), so inverted shapes and the
  pen, text and image modes that read what is below them can be drawn.
- `parse_pict` plays the or, bic, reversed, `blend`, `transparent` and `grayishTextOr` modes, which need no blend. It
  leaves the invert verbs out and draws the other modes opaque, and counts both.
- `CompressedQuickTime` images in PNG, GIF, TIFF, `raw `, `rle `, `rpza` and `smc ` are read as well as JPEG, with
  their transfer mode and mask region, and `UncompressedQuickTime` pixel maps are drawn. A picture's images are held
  to its 40,000,000 pixels before they are decoded.
- An image file pays for the pixels its decoder goes through: the image, a GIF's first frame when it is wider or taller
  than the image, the full width of a TIFF's tiles, the bytes and the strips or tiles of an LZW or deflated TIFF, and
  the scans of a JPEG. A TIFF with JPEG or fax compression, 64-bit offsets, more than 8 samples a pixel, tiles with
  samples that are neither color nor alpha, or strips or tiles that name more bytes than the file has or share them to
  read it many times over is left out (`dropped_images`), in EMF+ too. A PNG's color profile is not inflated, and a
  format other than PNG, JPEG, GIF, TIFF and BMP is not read, whatever the app's `image` crate can read.

### craft-layers: the Visible attribute filter counts a layer in a hidden group as not visible

- `LayerFilter::lists` with the Attribute type on Visible or Not Visible looks at the eyes of the groups around a
  layer too, however deep: a layer in a hidden group is listed under Not Visible with its group, not under Visible.
  `LayerAttribute::shows` and `LayerFilter::shows` see one row and still go by the layer's own eye.

### craft-layers: a footer flag that greys the layer style button

- `LayersFooterState::style_enabled`, `true` in `LayersFooterState::new`, greys the footer's layer style (`fx`) button
  when `false`: the button reports disabled and opens no menu. An app that does not set it is unchanged.

### craft-layers: the Name filter keeps the spaces around its text

- `LayerFilter::shows` with the Name type matches the text as typed, ignoring case: `ink ` no longer lists a layer named
  Ink. A text of only spaces still filters nothing, and the Objects type still trims its text.

### craft-pathops: one anchor where two paths cross

- The boolean and Pathfinder operations, `regions` and `FaceMerger` leave one anchor where two outlines cross. They could
  leave two, up to 0.0006 apart, so an app that rounds corners found an edge there with no room for a corner. The faces
  around a crossing get the same anchor, so no gap opens between them.

### craft-pathops: a point inside a thin curved wall

- `interior_point` finds a point in a curved wall much thinner than the shape is large, such as a ring 2,000 across with
  a wall of 1. It returned `None`, so Live Paint gave the wall no sources and `FaceMerger` fell back to uniting the
  faces.
- `interior_point` closes an open subpath with a straight line. It returned `None` when that line was the left side of
  the shape.

### craft-layers: the filter bar's switch keeps its place for every type

- `LayerFilterBar` with a `switch` gives a type's controls the room of Kind's five buttons, so the switch stands at the
  same place whatever the type: the Name field and the Effect, Mode, Attribute and Color dropdowns are that wide, and
  Selected, Artboard and Group leave the room empty. The Objects type and a bar without a switch are laid out as before.

### craft-layers, craft-ui-contract, craft-ui-widgets: a rename can have a length limit

- `LayersPanel::rename_max_utf16_units(units)` limits the text the name field takes, and `rename_max_utf16_units` does
  so for the rename editor of a `List`, a `Table` or a `TileGrid`. Longer text is cut at a whole character, without a
  message. A name that is longer already opens and commits whole. Without the call there is no limit, as before.
- A text field with a UTF-16 limit keeps the selected text, selected, when nothing of the text entered over it fits.
  A value set through assistive technology none of which fits leaves the field as it was, and a replacement of the
  selection none of which fits leaves the edit open.

### craft-layers: Tab in the filter bar's dropdowns moves the focus

- `LayerFilterBar`'s type and criterion dropdowns keep Tab for moving the focus after a click on them, also in an app
  whose Tab hides the panels from a clicked control (`RootEnv::tab_toggles_chrome`). `Select::tab_moves_on` and
  `KeyUse::tab_moves_on` are the opt-ins; other controls are unchanged.

### craft-cdr: arrowheads of versions 3 to 5 and of `.cmx` files are read

- `Shape::arrowheads` holds the arrowheads of `.cdr` drawings of versions 3 to 5 and of `.cmx` files, as it did from
  version 6. Lines of versions 4 and 5 lost them without a warning, and those of version 3 and of `.cmx` files with
  `Warning::Arrowheads`.
- `Warning::Arrowheads` now means that an open path names an arrowhead the file does not hold. A shape without an open
  subpath no longer gives it.
- `write` refuses a drawing with arrowheads, as before, so one of versions 3 to 5 or from a `.cmx` file that names them
  on a line is refused until the caller clears `Shape::arrowheads`. `write_cmx` leaves them out and sets
  `Written::left_out`.

### craft-cdr: two-color pattern, color bitmap and texture fills read as tiles

- `Shape::tiles` (`Tiles`) holds such a fill of a `.cdr` drawing from version 6: the picture, the matrix of the first tile
  and, for a two-color pattern, its two colors. `Shape::fill` stays `None` for it. Before, these shapes read
  unfilled with `Warning::UnsupportedFills`; the warning is now given only for what of a tile fill is not read, so a
  caller that does not draw tiles checks the field. In a linked group that its matrix moves, the first tile starts at
  the corner of the shape's box after the move.
- Breaking: `Shape` gains a public field, so a struct literal adds `tiles: None` or starts from `Shape::new`.
- `write` refuses a drawing with tiles, and `write_cmx` leaves them out and sets `Written::left_out`.

### craft-cdr: vector pattern fills read as tiles of their drawing

- `Shape::vector_tiles` (`VectorTiles`) holds a vector pattern fill of a `.cdr` drawing from version 6: the objects of
  the pattern's drawing, the part of it that one tile shows and the matrix that places the first tile. `Shape::fill` and
  `Shape::tiles` stay `None` for it. Before, these shapes read unfilled with `Warning::UnsupportedFills`; the warning is
  now given only for what of such a fill is not read, so a caller that does not draw vector tiles checks the field.
- Breaking: `Shape` gains a public field, so a struct literal adds `vector_tiles: None` or starts from `Shape::new`.
- The chunks, objects and coordinates of a pattern's drawing count toward `Limits`. The objects left out of it count once
  in `Drawing::left_out`, however many shapes it fills.
- `write` refuses a drawing with vector tiles, and `write_cmx` leaves them out and sets `Written::left_out`.

### craft-cdr: fountain fills, graded transparency and bitmap crops are read

- `Shape::fountain` (`FountainFill`) holds a linear or radial fountain fill of a `.cdr` drawing from version 13, with the
  color, offset and opacity of each stop. `Shape::fountain_ends` gives the points of the first and the last color of a
  linear one, in the space of the shape's geometry. `Shape::fill` stays `None`. Before, these shapes read unfilled with
  `Warning::UnsupportedFills`; the warning is now given only for the fountain fills that are not read, so a caller that
  does not draw them checks the field. The midpoint is given and not applied to the stops.
- `Shape::opacity_mask` (`OpacityMask`) holds a linear graded transparency of versions 13 to 15, which read as opaque with
  `Warning::Lenses`. A caller that does not draw masks checks the field.
- `Image::clip` holds the outline that a bitmap of version 9 or later is cropped to, in the space of its pixels. The whole
  bitmap showed before. A linked group is placed by the part of a bitmap that shows. Lines, and equal curves, that
  cancel each other by the even-odd rule are left out, and an outline with nothing left is dropped with
  `Warning::Damaged`.
- The stops of all fountain fills count toward the new `Limits::fountain_stops`, a shared fill's once. Past it a shape
  reads without its fountain fill or opacity mask, with `Warning::TooDeep`. A mask past the limit also gives
  `Warning::Lenses`.
- Breaking: `Shape`, `Image` and `Limits` gain public fields. A struct literal adds them, or starts from `Shape::new` or
  `Limits::default()`; an `Image` literal adds `clip: None`.
- `write` refuses a drawing with fountain fills or graded transparency, and `write_cmx` leaves them out and sets
  `Written::left_out`.

### craft-cdr: tile fills have a memory limit of their own

- The pictures of tile fills count toward the new `Limits::tile_bytes` (320 MiB, 160 MiB on wasm32) and no longer toward
  `Limits::bitmap_bytes`. Big fills no longer cause the bitmap objects after them to be left out. A picture that a fill
  and a bitmap object share is decoded once and counts toward the limit of the one read first; when that limit refuses
  it, the other can still read it.
- One read may decode up to `tile_bytes` more than before. Fills whose pictures together take more than `tile_bytes`
  lose the later ones, also when the drawing holds no bitmap objects. A caller that does not draw tiles sets it to 0:
  no picture is then decoded for a tile fill alone, and such a fill reads as no fill, with `Warning::TooDeep`. A fill
  whose picture a bitmap object has read first still shows it.
- A `bitmap_bytes` below `tile_bytes` takes the place of `tile_bytes` in all of the above. A caller that lowered
  `bitmap_bytes` before `tile_bytes` existed keeps a limit on tile fills, and 0 still decodes no picture at all.
- Breaking: `Limits` gains a public field. A struct literal adds `tile_bytes` or ends with `..Limits::default()`.

### craft-pathops: gap bridges between closed contours that touch elsewhere

- `find_gaps`, `try_find_gaps` and the gap-aware Live Paint and Shape Builder maps bridge a near approach of two closed
  contours that touch somewhere else, when the space between them widens past the gap on both sides of the approach
  before they touch. Two contours that touched anywhere got no bridge at all, so after a Shape Builder merge left an
  outline touching its neighbors at one point, the pockets it closed off ran together into one region.
- A narrow channel that runs from a near approach to a place where the contours touch is already closed and gets no
  bridge, nor does a channel that an open path already runs across.

### craft-behavior: a slow click on a part that also drags is a click

- A press held within slop for longer than `press::MAX_CLICK_TIME` (0.8 s) used to start a drag on every part that
  senses one, so a slow click on a checkbox, a list row, a tab, a swatch or a canvas did nothing. A part that senses
  `CLICK | DRAG` now keeps the click however long the press lasts, and a slow secondary or middle click stays a click
  too.
- A long hold still starts the drag at once on a part that senses no `CLICK` and on one that senses `SETS_ON_PRESS`:
  slider thumbs move by a slow small drag as before, and the bars of a step lane and a waveform's playhead, which the
  press sets, follow one too. Over a waveform with a drag source the playhead stays where the press set it.
- A part that asks with the new `Sense::HOLD_DRAGS` starts its drag within slop once the press was held that long and the
  pointer is off the press point; a press that stays still is a click. Parts whose click changes nothing and whose drag
  moves the value by the pointer's travel ask for it: relative dials and point pickers, a scrubbing label inside a field,
  column and row resize edges, the crop frame and the perspective crop's inside, a line's free ends and side handles, path handles, the
  line of a gradient, the ring of a blur pin, tone zones, and in a timeline the gain and fade handles, line keys and
  bends, the work area bar, a transition in its own lane and the Hand tool. An app's own part of that kind adds the bit.
- A slow movement smaller than slop does nothing on a part whose drag puts the value under the pointer or begins
  something new, where a slow click made the value jump: the compass, a default crop frame, the canvas rulers, split view
  dividers, equaliser nodes, blur pin handles, waveform grips and the waveform's Draw tool, and the rail of a slider with
  `TrackPress::DragOnly` or `DesktopDragOnly`.
- The second press of a double click stays a click on a part with `HOLD_DRAGS`, however long it is held.
- `testing::Fixture::drag_slowly_at` presses, holds past the longest click, moves and releases.

### craft-timeline: a handle or line drag commits where the button came up

- Gain and fade handles, line keys, bends, levels and strokes commit the edit at the release, so a last move in the
  release's own frame counts. A handle, key, bend or level dragged by a single move used to commit no change.

### craft-audio: a key, pad or clip slot releases what it struck

- `PianoKeys`, `PadGrid` and `ClipLauncher` release the key the pointer struck. A press on a piano key that came up over
  the next key, after a drift within slop or in the frame of its last move, released that key and left the struck one
  sounding.

### craft-behavior: a corner that shears a box which refuses distorting

- `BoxAllow::with_corner_shear`: in Free Transform, ⌘ on a corner of a box that refuses distorting moves the whole
  side the drag mostly follows with the corner, so the box stays a parallelogram. Off by default, where that drag
  scales as before (storytold/photocraft#25351).

### craft-font-catalog, craft-font-os-fontconfig: fontconfig's fonts in one pass

- On Linux and FreeBSD the scan reads the installed fonts' files from fontconfig's font set in one pass. It looked each
  family up by name, and fontconfig sorted every installed font for each lookup, so a first scan took minutes with tens
  of thousands of fonts.
- New crate `craft-font-os-fontconfig` with `font_files()`, which loads the fontconfig configuration and gives the files
  of its TrueType and OpenType fonts. It returns `None` without fontconfig and on other systems.

### craft-menu: a mixed item shows its dash in the macOS menu bar

- An `ItemKind::Mixed` item shows AppKit's mixed mark, the dash, in the native macOS menu bar. It showed a plain check
  mark. `craft_window::native_menu::Item::mixed` is the new state behind it.

### craft-ui-canvas: Fit on Screen shows an area outside the document

- `ViewTarget::fit_area(rect)` names an area Fit on Screen shows along with the document, such as a transform box whose
  handles lie outside it. The document stays centred. The scroll limits and the other view commands ignore it.
- `ViewTarget::fitted_bounds()` gives the bounds Fit on Screen shows, for a window that sizes itself to the result.

### craft-layers: one lock on a row with the lock column, and a blank cell for a hidden layer's eye

- With `LayersPanel::lock_column(true)` a locked row shows its lock in the column alone. It showed a second one at its
  end, which moved the host's trailing cells out of line with the unlocked rows. A spine has no lock cell and keeps the
  lock at its end.
- The column's lock is filled for Lock All and outlined for any other lock, as the lock at the row's end is, and its
  name and tooltip give `LayerInfo::lock_hint` after "Lock {row}" (the new word `layersPanel.lockCellHint`).
- `LayersPanel::lock_key(chord)` flips the selected layers' locks in the column while the rows have focus, for the
  layers whose rows the list shows. The lock at the row's end was a focus stop and the column's cells are not, so an app
  with the column needs this key, or a command of its own, to unlock a layer from the keyboard.
- `visibility_key` reports nothing for a spine, which has no eye cell. A key of either column reports the layers it
  flipped as one `LayersEvent::Toggle`. It reported one for each.
- The key of a toggle column (`ToggleColumn::key`) flips the selected rows when the lead's own cell is closed. It did
  nothing. Its `ToggleEdit::mods` are none, so a key with Alt or Cmd is not taken for a click with them held.
- `LayersPanel::hidden_eye_box(false)` leaves a hidden layer's eye cell blank in place of the empty box. The cell keeps
  its name and state, and still takes clicks and sweeps. The default draws the box.

### craft-layers: a panel without the effects badge and disclosure

- `LayersPanel::effects_parts(false)` leaves out the `fx` badge and the effects disclosure of a layer with effects, and
  the Shift+Right and Shift+Left effects keys report nothing for it. An app that lists no effects rows under its layers
  turns the parts off and keeps `LayerInfo::has_effects`, which the Effects filter and the row's description read. The
  default is on. A layer with Smart Filters keeps their badge, the disclosure and the keys.
- The default words `layersPanel.hasEffects` and `layersPanel.linked`, which name the `fx` and link badges in their
  tooltips and join the row's description, are now "Effects" and "Linked".

### craft-layers: an app greys the lock buttons that do not apply to a layer

- `LayerProperties::locks_not_applicable`, empty in `LayerProperties::new`, names the locks the active layer's kind does
  not take, such as the pixel locks of a type layer. `BlendRows` and the Layers panel grey those buttons, with the reason
  in the tooltip and the accessible description. An app that does not set it is unchanged.

### craft-layers: the Locked attribute filter counts a layer in a locked group

- The Attribute filter's Locked lists a layer whose `LayerInfo::inherited_lock` is set, as its row's dimmed lock shows,
  and Not Locked leaves it out. Both went by the layer's own locks alone.

### craft-ui-patterns: a range alert that names its bounds without the unit

- `Param::alert_without_unit` writes a plain number row's range-alert bounds as bare numbers ("between 1 and 100"). The
  unit stays beside the field. Rows that do not opt in keep their wording.

### craft-ui-patterns, craft-ui-widgets: an inline range row can drop a typed decimal

- `Param::refuse_typed_decimal` applies to a range row without a popup slider too (`SliderField::refuse_typed_decimal`).
  Such a row used to ignore the option.
- `Param::explicit_plus` writes a range row's positive value with its plus sign, and such a field reads a typed "+30" as
  30. `Param::whole_only_inline_range` and `SliderField::whole_only` make a range row without a popup slider take whole
  numbers only.
- A whole-only number field with `stored_offsets` scrubs by whole numbers without a popup slider too. A scrub to a
  fractional range end holds that end.

### craft-ui-widgets: a whole-only field does not snap a typed value to a fractional step

- A `whole_only` number field with `snap_typed` and a step that is not a whole number commits a typed fraction to the
  nearest whole number. It used to snap to the step first, so 12.49 by 0.25 committed 13. The same holds for
  `SliderField::whole_only` and `Param::whole_only_inline_range`. Keys, the wheel and drags keep the step.

### craft-ui-patterns: a remembered, preset or automation-set range number is stored as an edit stores it

- A range row with `Param::decimals` stores a remembered value, a preset's value and a value from `set_param_field` at
  the decimals an edit of the row stores. A fraction saved before a row took whole numbers used to stay unrounded: a
  field with a unit showed "7 px" while OK sent 6.687. Automation that sets 6.687 on such a row now stores 7, as typing
  it does. A whole-only length popup keeps the digits its shown unit needs, and a row with `truncated_range_display`,
  an exact arrow-step endpoint and values an app binds before opening keep their numbers.
- The current preset, which Rename and Delete are for, is the one applied last while the dialog holds its values, also
  after a rename; once it is deleted, only one whose saved values the dialog holds is current. Else it is the one whose
  saved values the dialog holds, else one it holds once applied at the rows' decimals; when presets with different saved
  values all round to what it holds, none is current. A hosted dialog reads it this way before its first pass too.
  Save as New ends the applied preset only once the catalog holds a new preset; a save the host refuses leaves it
  current.
- Writing back a whole number a row holds, as an int or a number, is no change, so the rows it resets keep their values.

### craft-ui-patterns: which New Document presets take the app's resolutions

- Of the standard presets, only Photo and Print take `NewDocumentDialog::print_resolution`, and only Film & Video takes
  `screen_resolution`. The default size on the Photo tab and the Art & Illustration, Web and Mobile presets keep their
  own resolution and size. Before, every preset took one of the two.
- `DocumentPreset::listed_resolution` marks a preset that keeps its own resolution. An app's own presets follow the
  app's resolutions as before unless they are marked.

### craft-layers, craft-ui-contract: a rename can ignore Shift+Enter and Ctrl+Enter

- With `LayersPanel::rename_plain_enter(true)`, Shift+Enter and Ctrl/Cmd+Enter do nothing in the name field: it stays open
  and Escape still brings the old name back. `rename_plain_enter` does so for the rename editor of any collection. Without
  the call nothing changes.

### craft-ui-canvas: edge autoscroll moves at a deep zoom

- `Autoscroll::scroll` and `Autoscroll::scroll_in` compare the step they apply with their 0.001 threshold in screen
  points instead of document units. A view zoomed in past about 2,000x scrolls during a slow edge drag, where it stood
  still.
- Both return the move the center made. Far from the origin, where the center rounds to numbers that are points apart on
  screen, that differs from the step asked for, and the rounding no longer carries the view past the image's edge.

### craft-ui-contract, craft-color-ui: the Color Sampler's pointer points at its target's centre

- The Color Sampler's pointer puts its hotspot on the centre of the sampler icon's target in every icon set, where
  the colour is read, not at the eyedropper's lower-left corner.

### craft-ui-contract: a live room in a memoized view

- `contract::LiveRoom` lets a memoized view leave a room in its flow for content that changes in nearly every pass,
  such as a status bar's frame-time readout. The view calls `LiveRoom::reserve(ui, content)` where the content would
  stand, and the code around the view calls `LiveRoom::show(ui, content)` after it. The view then replays while only the
  content changes, and the content runs on its own in every pass.
- The content shows at the room's place in the env the view had there. Its AccessKit nodes go under the node of the
  `Ui` that reserved the room, and its focus stops go where the room stands among the view's stops.
- The room takes the size the content took in its last run. Before the content ran, `reserve` measures it, so the first
  frame that shows the room runs no extra pass. When a run of the content takes another size, the frame
  gets a discard pass and the view runs in it at the new size.

### craft-automation: actions and sets in the Actions panel can have a dialog cell

- `StepCells::IncludeAndGroupDialog` gives action and set rows a dialog cell beside the one of their steps: on when every
  step below that has a dialog shows it, off when none does, and mixed otherwise. The other two choices are unchanged.
- `ActionsHost::has_dialog(action, step)` tells the panel which steps have a dialog. A step without one has no dialog cell
  and does not count in the cell of its action or set. It answers `true` unless the app overrides it.
- Escape during a press on the include or dialog cells puts the cells back also when the app began to play after the
  press. The panel used to drop the cancel, and the cells kept the state of the press.

### craft-stencilcraft-format, craft-stencilcraft-document: the newest format version is written only when the content needs it

- New `NEWEST_FORMAT_VERSION` (3). The readers (`File::read`, `read_from`, `read_typed`, `read_typed_from`) now
  accept `FORMAT_VERSION` (2) up to `NEWEST_FORMAT_VERSION`; anything else is still refused with `Error::Version`,
  whose `supported` is now the newest version and whose message names the range. `File::to_json_pretty` still
  writes version 2, and the new `File::to_json_pretty_at(version)` writes any version in the range.
- `Document::required_format_version` names the lowest version that holds a document, and `Document::save_json`
  writes it. A document that uses only what version 2 has saves exactly as before, byte for byte. One that holds a
  turned image, a strategy override, Fill or Raster settings, or an image as a member of an operation saves as
  version 3, so a build that reads only version 2 refuses the file by its header instead of ignoring those fields
  and saving the shorter document over it. Saving a document whose newer content was removed goes back to version 2.
- The features of the newer versions are a table (`FEATURES` in `craft-stencilcraft-document`) with a `*_SINCE`
  constant per feature (`TURNED_IMAGE_SINCE`, `STRATEGY_SINCE`, `IMAGE_MEMBER_SINCE`); `Document::newer_format_features`
  lists the ones a document uses. `Document::save_json_at(version)` writes a chosen version and refuses one below what
  the content needs, naming it; it never drops content to fit. A field added to the document types without a row does
  not compile.
- Observable: `DocError::FormatVersion`'s `expected` is now the newest version (3) and its message reads "this build
  reads versions 2 to 3". Builds that still pin an older craft-libs refuse a version 3 file with their own message.

### craft-objects: the Craft-to-Craft clipboard payload, version 1.0

- A crate for the `application/x-craft-objects-v1` payload: groups (with clip, isolate and knockout), paths with
  ordered fills and strokes, images with their bytes embedded, RGB, CMYK, gray, Lab and spot colours with profiles,
  solid and gradient paints, swatches and fonts by value, and a fallback of simpler nodes or a rendered PNG per node.
- Tables: a `table` node with column widths, rows (height, `at_least` or `exact` height rule, header flag), a reading
  direction, and cells row by row with row and column spans, covered positions and a frameless story each, drawn with
  shared cell formats (fills, a stroke per edge, insets, vertical alignment). `Payload::explode_tables` and
  `Table::explode` turn tables into filled rectangles, border paths and area text frames for apps without tables; a
  table in a clip shape becomes a filled rectangle of its bounds, its clip region. A cell's line fits when its baseline
  is inside the cell less its insets, with its descenders allowed into the bottom inset, and the exploded text frames
  have a bottom inset of 0 so that apps whose area frames keep the whole descent inside show the same lines.
- Tables in the text flow: a paragraph whose text is U+FFFC names a table with `table`, and the story's layout places
  it there, with the paragraph's alignment, indents and space before and after. The table node is in `nodes` but not in
  `roots` (`Payload::inline_tables` in Rust) and has no transform. `encode` and `decode` refuse an inline table that is
  missing, not a table, named twice, placed elsewhere too, has a transform, sits in a cell's story, or whose
  paragraph's text is not U+FFFC. An inline table's unknown values count as its story's, and one that would be replaced
  by its fallback or left out goes with its paragraph. `Payload::lift_inline_tables` takes inline tables out of their
  stories for apps that keep tables only as objects, with the paragraph each came after, for the app to place.
- Editable text: stories of UTF-8 text with runs and paragraphs that carry every character and paragraph attribute
  resolved, text nodes as point, area (with columns, gutter, insets, vertical alignment and first baseline) and on-path
  frames, stories threaded through several frames, and character and paragraph styles by value; a paragraph style may
  give character attributes, so the destination can link it and tell a run's overrides.
- Every name in the JSON is snake_case, and a field at its default (most character and paragraph attributes, stroke
  miter, font weight and width, insets, open subpaths) is left out and reads back as the default stated on it.
- `bundle::encode` writes a deterministic ZIP bundle through craft-document-bundle with each distinct asset once;
  `bundle::decode` reads one within `Limits` (nodes, nesting depth, anchors, assets, text bytes, text runs and
  paragraphs, table cells, decoded bytes, and the bundle's size limits; `#[non_exhaustive]`, built from
  `Limits::DEFAULT`) and refuses
  unresolved references, duplicate node ids, colours with the wrong component count, stories whose runs, paragraphs or
  frames do not match their text and nodes, and tables whose cells do not fill their grid once each or whose cells'
  stories have frames or are shared. `decode`
  reads `objects.json` straight into typed structs, never as a JSON tree of the whole document, and counts the memory
  every list and map takes (its capacity as it grows) against `Limits::decoded_bytes` (1 GiB) as it reads them, so a
  payload over it is refused before that list is built and its peak memory stays within about twice the JSON's size
  and twice that limit; a buffer read to find an object's `type` counts until it is converted. craft-document-bundle's
  `read_raw_with_limits` returns the document entry's bytes for this.
- `bundle::encode(payload, limits)` refuses a payload that `decode` would refuse within the same `Limits`, so an app
  never writes a bundle its readers refuse and paste their fallback flavour instead: `Error::Limit` for a count (taken
  from the payload before it is serialised, through the counting `decode` uses) or for `Limits::decoded_bytes` (the
  serialised `objects.json` read back through `decode`'s counting reader), and `Error::Bundle` for the bundle limits.
  A copying app passes `Limits::DEFAULT` and leaves the flavour out when encoding fails. craft-document-bundle's
  `write_within` writes a bundle and refuses one that `read_with_limits` would refuse within the given `ReadLimits`:
  metadata or a document over the JSON limit, a compressed asset over its limit or too many members, before anything
  is compressed, and members that expand past the archive's size plus the expansion limit, once it is written.
- A later minor version decodes: unknown fields are skipped, and `decode` applies the fallback rule, so apps never see an
  unknown value. A node with a requirement the crate doesn't know (`requires` on the node), an unknown value in its own
  fields or its story, or an image that is neither PNG nor JPEG is replaced by its fallback (a group of its nodes, or an
  image of the rendered PNG); without one, unknown values take their documented defaults and unknown kinds are left out.
  A story's frames go together: when one is replaced by its fallback or left out, those with a usable fallback become
  their fallbacks and the rest are left out, so the text never starts over in a later frame.
  An unknown requirement in the header refuses the payload. `decode` returns `Decoded { payload, report }`, and the
  `Report` lists each replaced or defaulted feature, with at most 64 unknown names; apps add what their conversion
  drops.
- The enums that later minor versions grow are `#[non_exhaustive]`; structs are built with their constructors or
  `..Default::default()`.
- `encode` and `decode` refuse a rendered fallback whose transform times its node's transform is not finite.
  craft-document-bundle's reading refuses a bundle with more than one member for the same asset id.
- `encode` refuses a node with requirements and no fallback, a fallback node with requirements, a fallback or text, and
  a gradient whose stops mix colour spaces. `KNOWN_REQUIREMENTS` lists the requirement names the crate understands
  (none in 1.0).
- Paths use the crate's own subpath, anchor and fill-rule types, with the shape of craft-geom's `PathData` and `From`
  conversions to and from craft-geom's types. Group `clip` is a mode (`none`, `outline`), arrowheads have a `scale`,
  gradients an optional `transform`, and on-path text a `flip`. The meanings fixed for every 1.x version are documented
  on the types they concern.
- `fixtures` has sample payloads, and `fixtures/v1.0-sample.craftobjects` is the version 1.0 sample a test decodes.

### craft-text: a styles panel can duplicate "No character style"

- `TextStylesPanel::duplicate_none` enables Duplicate for character style 0 in the footer, the panel menu and the row's
  menu, and lets its row be dragged onto New in a panel with `highlighting`. Style Options, Delete and Redefine stay
  disabled for that row. Off by default.

### craft-font-manager: the font list's rows show the sample word

- `FontPicker::preview_text` shows in the banner over the list only. Every row shows "Sample", or the chosen one of
  `sample_texts`. A host that wants its own text in the rows offers it through `sample_texts`.

### craft-draw: the Shape bar's Weight keeps a typed unit

- `ShapeBar::weight_unit` shows the Line's Weight in a unit, and `ShapeBarOutput::weight_unit` reports the unit a typed
  length named, for the host to keep: `1 cm` stays 1 cm and the next bare number is in centimetres
  (storytold/photocraft#28400). Only the units of the units menu are reported; a length typed in another one, such as
  feet, converts and leaves the shown unit. The value stays in pixels. Without it the Weight shows pixels as before.

### craft-ui-panels: "Apply to All" for the last unsaved document

- `UnsavedChangesDialog::closes_several(true)` shows the "Apply to All" box also when `remaining` is one, for a command
  that closes several documents of which only the last asked about is modified. The default keeps the box to several
  modified documents, and a revert never shows it.

### craft-behavior, craft-ui-panels, craft-ui-patterns: a drop on the boundary under the canvas adds a row above the bottom row

- A panel, group or window released on the boundary between the canvas and the row of panels under it becomes a new row
  between them, as wide as the canvas, and the boundary is marked while it is held there. The new row takes its room
  from the canvas; the row below keeps its height and its tab strip still takes tabs. Before, the release floated the
  panel, and only the bottom edge added a row, below the others.
- It applies where the canvas's `Permissions::accepts_splits` is on and `DockConfig::drop_edges` has the bottom edge.
- `DockSpot::Row` (constructor `DockSpot::row`), `docking::frame::row_bands`, `register_row_band` and `RowBand`, and the
  constructor `DockPlacement::split_sized`.

### craft-ui-canvas: an app can snap the rulers' zero point itself

- `Rulers::origin_snap` takes a function (`OriginSnap`) from the point where a corner drag would put the zero point, and
  the view on screen, to the point to use. The cross hairs, the X and Y readout, the ticks and `RulersOutput::zero` all have that
  point in the same pass. It is for an app whose snap targets are not in the canvas's `Snap`.
- Shift counts the ticks it snaps a corner drag to from where the drag began. When Shift was pressed after the canvas's
  `Snap` had moved the zero point off the ticks, the drag kept that offset.
- An arrow key on the focused corner of the rulers no longer rounds the coordinate of the zero point it does not move.
- `Rulers::ticks` gives no ticks for values 2^53 ticks or more from the zero point. The tick numbers overflowed there,
  which panicked in builds with overflow checks.

### craft-ui-canvas: the canvas rulers can report a double press on a strip

- `Rulers::double_press_guide(false)` turns off the guide a double press on a ruler strip places.
  `RulersOutput::double_pressed` then names the strip, so an app can open its ruler settings from it. The default is
  unchanged: a double press places a guide and the field stays `None`.

### craft-ui-contract, craft-pages: Select All in a list keeps the lead, and a page list can leave it to the app

- Select All on a focused multi-select collection keeps the lead on its row when that row is in the new selection:
  the `SelectionChange::Set` it reports lists the shown rows in display order with the lead's key moved last, since
  `Set` makes its last key the lead. A click on a row followed by Cmd/Ctrl+A leaves that row current, as in Finder and
  the Adobe panels; before, the last row became the lead. Select All came to collections in craft-libs#7965.
- `PageList::select_all(false)` leaves Select All to the app's commands, as `CollectionProps::select_all` does for any
  collection: an app whose Select All selects the art outside the artboard tool sets it from its tool.

### craft-text, craft-ui-contract: length fields over PostScript points show traditional points

- `DocUnit::stored_points(points_per_inch)` and `LengthUnits::stored_points(points_per_inch)` fix the size of the stored
  points, so a document that keeps PostScript points shows and takes traditional points when the scope's `PointSize` is
  `Traditional`: a stored 24 pt reads 24.09 pt, a typed 24 stores 23.91 pt, and pixels and millimetres read the same at
  either size. Without it the stored points follow the scope's `PointSize`, as before (storytold/photocraft#26009).

### craft-behavior, craft-ui-contract: the hollow arrow can carry a mark

- `PaintedCursor::hollow_arrow_badged(badge)` is the hollow arrow with a mark at its lower right, both in the arrow's
  own colours, for a selection tool whose keys add to what it does. `PaintedCursor::Arrow` has a `badge` for it;
  `arrow` and `arrow_toward` draw as before.

### craft-audio: check a WAV file from its header alone

- `wav_range::probe_header(source)` reads a RIFF/WAVE header without loading sample data: the file header, chunk headers
  up to the first `data` chunk, and at most 40 bytes of each `fmt ` chunk. The `WavHeader` it returns gives the format
  tag, the extensible sub-format GUID, channels, rate, container bits, the data offset, the declared data length and
  the data the file actually holds, and whether the file is integer PCM: tag 1, or `WAVE_FORMAT_EXTENSIBLE` with the
  whole PCM sub-format GUID (`wav_range::SUBTYPE_PCM`), not only its first two bytes.
- Chunks are padded to even sizes. Malformed input is an `AudioError::Malformed`: a `fmt ` chunk shorter than 16 bytes
  or running past the end of the file (reported as truncated), `data` before any `fmt `, a zero channel count or rate,
  a zero sample size in an uncompressed format (compressed formats such as MPEG audio may write zero), and no `data`
  within `wav_range::MAX_HEADER_CHUNKS` (4096) chunks. RF64 and RIFX are refused; `WavRange` still reads RF64.
- `WavHeader::frames()` and `frame_bytes()` are `None` for block-compressed formats such as ADPCM, whose frame count
  the header alone does not give; integer PCM and float (tag 3, or extensible with `SUBTYPE_IEEE_FLOAT`) have them.
  When `fmt ` repeats, these follow the last one, while `integer_pcm` holds only if every one was integer PCM.
- `probe_header_with(source, ProbeOptions::integer_pcm_only())` refuses at the first `fmt ` chunk that is not integer
  PCM, instead of walking on to `data`.

### craft-color-ui: a swatch pair reports a press let go away from its well

- `SwatchPairOutput::released_away` is the well whose press ended over the other well or outside both and was no click.
  `clicked` is as before: a press let go within the click tolerance can be a click even just off its well. A host that
  opens its picker for both reads both fields. Neither reports a press that moved past that tolerance and ended on its
  own well, or one that dragged the well's payload.

### craft-scraft-format: a basic folder track kind

- `TrackKind::BasicFolder`: a folder that groups tracks with no audio path (no bus, fader, inserts, sends or meter).
  New `TrackKind::is_folder()` is true for both folder kinds; `Track::is_folder()` uses it (craft-libs#7265).
- A session holding a basic folder declares `format_version` 4, so readers up to v3 refuse it with
  `SessionError::Version`. Existing v1 through v3 requirements are unchanged for sessions without a basic folder.
- Breaking: `TrackKind` gains a variant, so exhaustive matches on it need an arm, and `TrackKind::ALL` changes type
  from `[TrackKind; 8]` to `[TrackKind; 9]`. `Track::is_folder()` is now also true for a basic folder, so a caller
  that took it to mean a routing folder (one with a bus) must check `kind == TrackKind::Folder`. Affected app:
  SoundCraft (one exhaustive match in `crates/ui-egui/src/mix_window.rs`; `TrackKind::ALL` feeds its New Tracks
  dialog).

### craft-ui-contract: a dialog's OS window is owned by the window it was opened from

- A dialog shown in its own OS window names the viewport it was opened from as its owner (egui
  `ViewportBuilder::with_owner`), and an app-modal one asks for `with_modal`. On Windows the dialog stays
  above that window, minimizes with it and has no taskbar or Alt-Tab entry of its own, and an app-modal
  dialog disables the window while it is shown. Other platforms are unchanged.

### craft-draw: several selected artboards show no handles

- `ArtboardOverlay`: under rules without `multi_select`, several selected boards have no handles. A drag of a label, the
  content or an edge of one of them moves them all. Every selected board is exposed as selected in the accessibility
  tree, not only the active one. A resize that began stays followed to its release or cancel when the selection grows
  to several boards before the press ends. It ends in `Cancel` when its board is locked, or the number of boards or the
  name at its index changes, before then.

### craft-draw: a drag with a path tool keeps the cursor of its press

- `BezierOverlay` shows the cursor chosen at a press on an anchor, a handle or a segment until the press ends. Pressing
  or releasing Alt or Ctrl/Cmd during such a drag no longer changes it, as the drag itself does not change; after the
  release it follows the keys again. The cursor of a press on the empty canvas or a marquee still follows the keys.

### craft-draw: Pulled String Mode disables the catch-up options

- In `PaintBar`'s smoothing options, Stroke Catch-up and Catch-up on Stroke End are disabled while Pulled String Mode is
  on, since neither has an effect there. They keep their values and check marks (photocraft#13163).

### craft-draw: a units menu for each length field of the transform fields

- `TransformFields::length_units` gives X, Y, W and H each a units menu on a right click, the Menu key or Shift+F10; the
  pick and its field come back in `TransformFieldsOutput::length_unit_picked`. An empty list opens no menu, not even the
  edit menu, for fields that only read for now. Without it `size_units` and `unit_picked` work as before, except that an
  empty `size_units` list now opens no menu either; with both set it replaces the W and H menu of `size_units`, and
  `unit_picked` reports no W or H pick.
- `TransformFields::pixels_per_inch` sets the resolution a length typed in another unit converts through. Without it the
  X ruler's unit still implies it, which is 72 for a ruler in pixels.

### craft-draw: a placement menu for Free Transform, and a menu that opens upward

- New `TransformSession::placement_menu` and `has_placement_menu`, off by default, so existing sessions keep the mode
  menu. With it on, the box's right-click menu lists Place, Cancel, the modes without Free Transform, Rotate Object,
  the rotations, Warp with its split rows, Convert Warp Anchor Point, Toggle Guides and the flips, greyed by phase, and
  opens upward from the pointer. Place reports the new `ApplyBy::Menu` and Cancel a discard, so the app commits or
  discards as for Enter and Escape. New `TransformChoice` variants and `TransformMenuWords` rows for the new entries
  (storytold/photocraft#16732).
- `craft-ui-widgets`: new `Menu::side`, so a menu can prefer to hang above its anchor; a right-click menu with
  `Side::Above` has its bottom edge flush at the pointer, and opens below only when that side alone holds it. Menus
  keep opening below by default.

### craft-draw: the Shape bar's Radius and Weight show three decimals

- `ShapeBar` shows a Rectangle's Radius and a Line's Weight in pixels with up to three decimals: 2.3456 shows 2.346
  (storytold/photocraft#28399). The value is still kept whole. The stroke width, the Triangle's Radius, a Radius shown
  in another unit and the Shape panel's cells keep the decimals they had.

### craft-draw, craft-behavior: a reference point placed by hand picks no grid cell

- `TransformFields` and `TransformBar` pick no cell of the reference point grid while the point is on none of the box's
  nine places; they used to show the centre. The relative-position toggle is disabled meanwhile and keeps its state
  (storytold/photocraft#28333).
- A `TransformBox` drag that rounds the box to the pixel grid keeps a reference point on its place of the box. It could
  end up to half a unit beside it.
- A `TransformBox` drag of the reference point keeps the press's offset from it, so a point that snaps to a place of the
  box lands on it. It ended that offset beside the place.
- `BoxState::anchor_of_pivot` gives the nearest place on a box so small that several are in reach, and on a distorted box
  also takes the edges' midpoints and the mean of the corners, where a dragged reference point snaps.

### craft-gcode

- `Writer::scan_line` writes one scan line of a sweep or raster pass: a rapid start followed by
  feed moves (`ScanMove`), repeated once per pass. Rapids are always dark, every feed move carries
  its own `S` and `F` words, and a feed move at power 0 keeps the head at speed with the laser off
  for overscan. A line that is refused leaves the program unchanged.
- `Writer::new`, `Writer::bare`, `Writer::set_feed` and `Settings::validate` now refuse a feed rate too
  large to write to three decimals (about 1.8e305 mm/min and up). It used to be accepted and written
  as `Finf`, which is not a valid program.

### craft-draw, craft-text: a bar's stroke width and type size keep the decimals they show

- `StrokeCells::bar_field` (the Shape bar's stroke width) rounds a width in pixels to two decimals, and `TypeBar`'s size
  field a size in points: 12.345 is stored as 12.35. The size is rounded before its range is checked, so 0.006 pt gives
  the 0.01 pt minimum without `TypeBarOutput::size_out_of_range`. Other units, the panels, Radius and Weight keep every
  decimal typed (storytold/photocraft#28398).

### craft-font-manager: the font list takes the room of the hidden class column

- In `FontPicker`'s `Toolbar` layout, hiding the class column with its toolbar toggle widens the list's name column by
  the room the class column took, so the list fills the menu instead of leaving an empty area beside it. The menu keeps
  its edges, and showing the classes again puts the list back (storytold/photocraft#10086).

### craft-font-manager: Enter in a style search applies the row the arrow keys reached

- In a picker with `FontPicker::search_styles`, the first Down after typing selects the first result, and the next one
  the second. The first result is highlighted while typing, so the first Down used to go to the second.
- After an arrow key, Enter picks exactly the highlighted face, also when the typed text is a family's whole
  name. It used to pick the family without the style. Enter with no arrow key still commits the typed name.

### craft-font-manager: the font list can show the interface language's fonts first

- New `FontPickerSettings::language_fonts_first`, off by default, so existing pickers list as before. With it on, the
  browse list (nothing typed, no filter on) shows the families that cover the interface language's script as a group
  under the recents, then every family as before; the arrows and the wheel on the closed field step through the
  families as before. New `FontScript::of_language` names that script for a language code (Chinese, Japanese, Korean,
  Thai and the Indic scripts the picker reads); a language written in Latin has none, so its list is unchanged. New
  `FamilyRow::language_group` marks the group's rows for apps that draw their own list (storytold/photocraft#15305).

### craft-font-manager and craft-font-catalog: samples of very large font files

- The font picker and the panel draw a sample in a face whose file is larger than 8 MiB from a cut of the face that
  holds only the sample's characters, so a CJK collection of hundreds of megabytes costs the registry a few kilobytes
  per sample. A cut reads only the face's own tables into memory, on the registry's background loader, and drops them
  once it is made. A new sample whose characters the face's last ready cut holds is drawn from that cut at once, and
  while the cut for a sample with other characters loads the face keeps drawing the text it drew before, so typing a
  sample never blanks it (the face remembers its last cut in the context's new `FacesCx::faces_state`). The cuts are
  made with `craft-font-subset` (HarfBuzz, compiled from C++), which craft-font-manager builds only with its new
  `subset` feature (facade: `font-manager-subset`); `ui` does not turn it on. On the web and in builds without
  `subset`, faces of files up to 48 MiB are drawn whole and larger ones are not drawn (storytold/craft-libs#9484).
  A sample whose face can't be drawn, in the panel's cards and style rows and in the picker's rows and preview, shows
  "Unavailable" in its band and carries it as its accessible description; the picker's preview also announces "Preview
  of {family} unavailable" once while its list is open. A sample's band is at least a caption line high.
  On the picker's selected row the sample and its "Unavailable" note are drawn in the selected row's text color
  (`text.on_selected`, or `text.on_accent` under `ChosenOption::Accent`) instead of `text.normal`. With
  `samples_on_white` on, they stay black on the white paper, which a host face row's sample now also gets.
  A picker row with a sample is at least the caption line high (`typography.caption.line_height`), so the
  "Unavailable" note is not clipped in sizes whose caption line is taller than the row. Rows that already hold the
  caption line keep their height.
- A face's registry key carries its file's revision, so a font file saved again is drawn from its new contents once
  the catalog has read it again.
- New `Catalog::load_single`: a face as a single font in bytes of its own. For a face of a file it reads only the
  face's table directory and tables, at most 512 MiB, without waiting on a FIFO, and refuses a file that
  changes meanwhile; a suitcase font's face and a face added as bytes load as `Catalog::load` loads them. New
  `read_single_face` does the same for a font file and face index the catalog doesn't list. New
  `FaceInfo::file_revision`: a number that changes when the face's file is saved again.

### craft-scraft-format: default group attributes

- `Session::group_attribute_defaults: Option<Vec<String>>`: the attributes a new mix group links. `None` is the app's
  built-in set. `Group::use_defaults: bool`: the group links those defaults and follows them when they change
  (storytold/soundcraft#2230). In memory a following group's `attributes` is left as it was and may be out of date.
  When the session defaults are set, every writer saves a following group with them as its `attributes`, whatever
  its own list held, so the file lists what each group links; with `None` the group's own list is written. Defaults
  read from a file are cut to at most 64 distinct names of at most 256 characters each.
- Both are skipped when unset (`None`, `false`), so a session that uses neither saves exactly as before and keeps
  declaring 1, 2 with an instrument route, or 3 with MXF or external media. A session using either new field declares `format_version` 5
  (`Session::FORMAT_VERSION` is now 5; v4 is the basic folder track kind), so readers up to v4 refuse it with `SessionError::Version` instead of opening
  it and dropping the fields on their next save.
- Breaking: `Group` and `Session` gain public fields, so struct literals and exhaustive destructuring patterns of
  them need the new field. Affected app: SoundCraft (a `Group` literal in `crates/engine/src/cmd/track.rs`, and an
  exhaustive `Session` pattern in `crates/engine/src/dirty.rs`). There is no additive form: the file is these
  structs' serde form, so new saved data needs a new field, and marking them `#[non_exhaustive]` instead would break
  every struct literal outside this crate too.

### craft-ui-canvas: a raster display that samples without filtering

- New `RasterDisplay::unfiltered`, off by default, so existing displays are unchanged. With it on, a source picture's
  textures are sampled nearest when shrunk as well as when magnified, at any zoom, with no mip levels: zoomed out,
  each screen pixel shows one document pixel instead of an average, so a black-and-white threshold preview stays black
  and white. This holds for a document no larger than the texture side; for a larger one the base texture is reduced,
  a screen pixel shows one texel, and the source chooses what that texel holds for its block of document pixels, so
  the preview stays black and white there only if the source does not average when it reads at the reduced factor.
  Turning it on or off reads the textures again once (storytold/photocraft#9831).

### craft-draw, craft-color-ui: what a Perspective Crop drag does, and an angle alone in the Info panel

- `PerspectiveCropOutput::zone` says whether the pointer is inside the quad, on a handle or outside it
  (`PerspectiveCropZone`), and keeps the running drag's own; `PerspectiveCropOutput::dragging` says that one runs, and
  `PerspectiveCropTool::drawing` that a box drag is drawing a new quad.
- A Perspective Crop drag that an app undo or a change of the app's value cancels while the button is held no longer
  commits when the button is released. A press still held on the quad when the app removes it commits nothing either,
  whether or not it had started to drag, even when the quad comes back before the release.
- `InfoMeasure::angle` shows an angle A with no length beside it.

### craft-psd: stricter 1-bit plane and layer RGBA conversion

- `unpack_bits` and `plane_to_u8` at depth 1 now return `PsdError::Invalid` when the packed data is
  shorter than the plane's rectangle (it used to be padded with black), and `PsdError::LimitExceeded`
  when the expanded plane is over `MAX_DECODED_BYTES`, before allocating.
- `Layer::user_mask` checks the packed source and the 8-bit output against `MAX_DECODED_BYTES`
  before decoding.
- Observable stricter rejection in the same change: `Layer::rgba8` returns `PsdError::Invalid` for
  a record with a non-empty rectangle and no colour or transparency channel, which used to
  convert to an opaque image (black for RGB, white for CMYK). An empty record still converts to
  an empty image.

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

### craft-behavior, craft-ui-patterns, craft-ui-contract: characters a workspace name cannot have

- `WorkspaceSet::check_name` refuses a name with `&`, `/`, `:` or `\` (`WorkspaceError::SpecialCharacters`) or a period
  (`WorkspaceError::Period`), so `save` and `rename` do too. New Workspace says why under the name.
- A name keeps the spaces around it. A name of only spaces is still refused.
- `WorkspaceSet::save_stored` saves a workspace from old settings under a name `check_name` would refuse today.
- `ListManager::exact_names` and `HostedListManager::exact_names` tell names apart that differ by more than case, such
  as in accents or the spaces around them, and keep those spaces in a rename. Edit Workspaces uses it.
- The `name` field of the hosted Delete Workspace and Edit Workspaces takes the workspace with exactly that name before
  one with that id (Edit Workspaces: then a title, then an id), since a name with spaces around it can hold another's id.
- New `craft_ui::runtime::ime::is_composing(ctx)` says whether the editor that owns the input method in the viewport is
  composing. A text field drops a select-all asked for during a composition.
- New Workspace, when the app judges the name, waits for a composition in the name field to end before it selects a
  refused name, so typing replaces the name.

### craft-ui-shell: a docked options bar's grip stands on the controls' line

- The grip that leads a docked options bar is as tall as the bar, so its icon stands on the line of the bar's controls. It
  stood at the top of the bar. A drag starts anywhere from the bar's start edge to the control after the grip, over the
  bar's full height, and not only on the icon. A bar as tall as its content and a floating bar are unchanged.

### craft-ui-contract, craft-behavior, craft-table, craft-text: text composed through an input method replaces the selection

- Text composed over a selection is shown in the selection's place from its first character on, in every text and number
  field and in an open `CellGrid` cell. The selected text used to stay beside it until the commit, and leaving the field
  while composing kept both: 7 composed over a selected 10 gave 710.
- A cancelled composition leaves the selected text deleted, as in egui's `TextEdit`. The app's value changes once, when
  the composition ends, unless the input method deletes text around it before that.
- The composed text is kept as typed when a composition ends without a commit: by a press in the field or elsewhere, by
  Select All, Cut, Paste or Delete, and by the window losing the focus. A press on another cell commits the text composed
  in the open one, which used to be lost, and a commit the input method still sends no longer opens that other cell. A
  selection an assistive technology set in the shown text meanwhile stays on its characters, unless the app has put
  another value in since.
- A caret move or a selection in an open `CellGrid` cell ends the composition, its text kept as typed, as in the text
  editor of craft-text. So does an arrow or page key that leaves the cell; a commit the input method still sends no
  longer goes into the next cell. In a formula an arrow while composing counts the composing text as typed: after `=7`
  it points at no cell, after `=1+` it does.
- `EditorInput::EndComposition` is new: the window lost the focus, so an editor keeps the marked text it shows as typed
  text, and does nothing when it shows none. The text editor of craft-text and the open cell do so; Wayland used to
  delete the composed text there. An editor of your own that draws composing text handles it too, or the text is lost:
  no commit follows. An editor that has reported none (neither `EditorState::marked` nor `composing`), as `NotesEditor`
  and a canvas's editor part that shows no composing text, gets the text as a commit and has nothing to change. A
  platform that clears the composing text before it reports the lost focus still cancels the composition.
- A number field with a text of its own for rest (`NumberField::format`) puts text composed as the focus leaves into its
  number. It used to go into the text for rest, which is no number, and was lost.
- A `MemoView` with the focus in it runs in the pass in which the window loses the focus.
- Composing text is no undo step; a composition that rested for a second used to leave one. The text typed just before
  it is a step of its own. Undo while text is composed in a text or number field takes back that composition alone, and
  Redo does nothing; neither runs the app's own command.
- A field that turns read-only while text is composed in it shows its value again, without the composing text, also when
  the focus has just left it.

### craft-ui-widgets

- `Select::mixed_label` sets the word a select shows while its value is mixed; without it the select keeps the
  pickers' "Mixed". A mixed select now reads that word as its accessible value instead of an empty one.

### craft-text: Enter over an emptied size in the type bar takes the smallest size

- `TypeBar`'s size field, emptied and committed with Enter, sets the bar's smallest size (0.01 pt) as one edit and
  reports nothing. Before, it kept the size. Leaving the emptied field another way still keeps it
  (storytold/photocraft#28401).

### craft-text: the styles panels can select several styles for Delete alone

- `TextStylesPanel::pick_several` makes Ctrl or Cmd-click, and Ctrl+Space at the keyboard, add or remove a row without
  applying it. While several rows are selected, Delete is the only command on a style that is enabled, in the footer, the
  panel menu and the row menu. Shift selects no range and rows do not drag, unlike `highlighting`. Off by default. It
  does nothing while `highlighting` is on, which keeps its ranges and row drags, nor with a `Bind::kept` or `Bind::given`
  selection, which cannot hold the toggled rows. A check on the selection binding that refuses a pick keeps the rows
  that were selected, and a right-click holding Cmd on an unselected style picks it alone for its menu. A command that
  reaches the panel in a pass that changes the selection is decided on the selection that pass leaves.

### craft-text

- `TextStylesPanel::one_highlight` drops the hover look of the style in use while a row is selected, so the list never
  marks two styles. The "+" of an overridden style stays. The app moves the selection as the type target changes, and
  the row the keys start from follows; while no row is selected, the keys start from the style in use. Off by default.
- `CharacterControls::language_mixed_label` sets the word the Language select shows, and reads as its value, while
  the selected text mixes languages; the other selects keep theirs.
- `TextStylesPanel::renamable` lets the user rename the selected style in its row. `TextStyleCommand::Rename` opens the
  field, `TextStylesPanel::renamable_panel_rows` adds it to the panel menu, and the new name comes back as
  `TextStylesPanelOutput::renamed`. It is off by default.
- `TextStylesPanel::four_button_footer` gives a styles panel a footer of Clear Override, Redefine, New and Delete. Clear
  Override has a circular arrow and New a square plus, and the last three name the panel's kind of style, character or
  paragraph. Style Options and Duplicate stay in the panel menu and the row menu. It is off by default.
- `TextStylesPanel::no_document` disables every command of a styles panel, for an app with no document open. Rows it
  still lists report no action, and the footer takes none of them.
- `TextStylesPanel::layer_clicks` makes Shift-click on a row apply the style and keep the overrides, as a click does
  (with `highlighting` it still selects a range), and Alt-click do nothing, for a type target that is a whole layer.
  `alt_click_tip(false)` leaves Alt-click out of the rows' descriptions. Both keep the panel as it was unless an app
  sets them.
- `TextStylesPanel::alt_click_keeps`, with `layer_clicks`, makes Alt-click apply the style and keep the overrides, as a
  click does, instead of doing nothing. It is off by default.
- `TextStylesPanel::redefine_unchanged` sets where Redefine is on offer while the text overrides nothing of its style:
  on the footer button and in the panel menu (the default, as before), in the panel menu only, or in neither.

### craft-platform: high contrast on Cinnamon and GNOME follows the desktop while the app runs

- Where the settings portal gives no contrast preference, `Watcher::contrast()` answers from the desktop's own settings
  (`gsettings`). They were read once per run, so a change needed a restart. They are now read again each time the app
  becomes active and after the portal's contrast changes, off the UI thread.
- The desktop's animation switch, and its text size where the portal has none, are read again at the same times.
- When the portal's service restarts, high contrast from the desktop's own settings stays. It was dropped.

### craft-platform: an app that goes back to the system's mode shows the mode the system has now

- On macOS and Windows `Watcher` reads the system's light or dark mode once a second, and `Watcher::current()` and
  `SystemReader::read()` answer it. The mode used to come from the window alone, which reports no change while the app
  fixes it to light or dark: an app that went back to System could show the mode from before.
- A change that `SystemReader::report_theme` tells still counts at once, and stands until the next read.

### craft-platform: a theme changed just after an app starts shows at once on Linux

- `appearance::Watcher` applies changes from the settings portal while it still reads the window layout, the icon theme
  and the caret blink for the first time. With a portal or `gsettings` slow to answer, a change made then waited for
  those reads, each of which can take seconds.
- An answer that is older than such a change no longer replaces it.
- While the motion settings are read again after one of them changed, other changes no longer wait for that read.
- A portal that gives no color scheme and no caret blink stays followed after it sends a change of any setting. Before,
  the watcher left it and tried again after 5 seconds or more.

### craft-platform: `owner_only::runs_at_high_integrity` reads the process token

- On Windows it reads the integrity level from the process's access token. Before, it started `whoami` and waited for
  it for up to 10 seconds, and answered `false` when that did not finish. An app can now call it on its UI thread.
- `owner_only::TOOL_LIMIT`, the time limit of the tools the module ran, is removed: it runs none.

### craft-platform: a text paste on macOS and Linux no longer waits for the clipboard's owner on the calling thread

- `SystemClipboard`'s `read_later`, `try_read_later` and `try_read_later_with_text` leave text and HTML to their
  closure on macOS, Linux and the BSDs, as they do the other types. Before, the call itself read them, and an X11
  owner that did not answer held it for 2 seconds. On X11 the call now only asks the owner for its formats, which
  takes at most 250 ms, plus the connection.
- The closure reads what the clipboard holds when it runs. It gives `Ok(None)` when the text is gone by then, or when
  an X11 owner that gave no list of its formats turns out to hold none. A clipboard nobody owns still gives no closure.
- On X11, and on Wayland with a data-control protocol, a deferred text or HTML read keeps the 2-second limit of a read
  now, and one that passes it is `ClipboardError::TimedOut`, as is every deferred text or HTML read after it until the
  owner answers or the read ends. Two reads that are both inside the limit do not fail each other. Through
  `wl_data_device` a deferred read has the 30 seconds of the other deferred types, and reads as nothing when the
  source stops sending.

### craft-platform: app-owned clipboard types and a copy with the app's snapshot

- `clipboard::ClipFormat` names a format an app or the suite owns, with its MIME type, a macOS pasteboard type and a
  Windows registered format name; `CRAFT_OBJECTS` is the suite's shared format for copied objects. `register` adds
  one to a process-wide registry and `flavor` makes a flavour in it; reads and writes then go by MIME type through the
  usual calls. `register` answers whether the format is registered: one with an empty, over-long or control-character
  name, a name the crate or a platform uses for its own types, or a name another registered format has, in any letter
  case, is refused and logged.
- A registered format is an app type. `SystemClipboard` writes it as given, on macOS, Windows, Wayland and X11, beside
  the copy's other flavours or alone, under the format's macOS and Windows names and its MIME type on Wayland and X11,
  and reads it back by MIME type through `read`, `read_later`, `try_read_later`, `has` and `formats`. A flavour of a
  MIME type that is neither registered nor one the crate names is left out of a system clipboard write. A deferred
  read leaves an app type to the closure, as it does SVG and PDF. `formats` lists a registered format's native name as
  its MIME type too. On Windows a read may give a few zero bytes past the bytes written.
- `ClipboardLimits::app_bytes` (128 MiB) limits one app flavour: a write or copy leaves a larger one out and writes the
  rest, as it leaves out a part that renders `None`; a write or copy whose flavours are all left out writes nothing
  and is `TooLarge` when one of them was over the limit, else `NoFormat`. A read of a larger one fails with
  `TooLarge`. A read of several types runs under the largest of their limits, and the flavour it gives is checked
  against its own.
- `ClipboardLimits` and `ClipboardError` are `#[non_exhaustive]` (breaking): outside craft-platform, start from
  `ClipboardLimits::DEFAULT` and set the fields to change, and give a `match` on `ClipboardError` a wildcard arm.
  `ClipboardError::TimedOut` is a read that waited past its deadline: an arboard read on Linux and the BSDs runs on a
  worker thread with a time limit, so an X11 owner that never answers no longer stalls the caller.
- `Clipboard::copy` writes a `ClipCopy`: the app's own snapshot of what was copied (`ClipCopy::local`, any
  `Arc<dyn Any + Send + Sync>`) and its flavours, best first. A `CopyPart` is a `Flavor` now or a `Render` function
  for a MIME type (`CopyPart::later`); `copy` renders each one when it writes the copy, in order, and leaves out one
  that renders `None`. A copy whose parts all render `None` is `ClipboardError::NoFormat` and leaves the clipboard and
  the earlier snapshot as they were; a copy with no parts empties the clipboard, as an empty `write` does. A fenced copy
  renders and writes nothing; `Clipboard::is_synthetic` tells a caller that renders flavours itself to skip them. `write` and `write_image` are copies without a snapshot, so they drop an earlier one. A render
  function must not use the same `Clipboard`.
- `Clipboard::own_copy::<T>()` gives the snapshot back while the clipboard still holds that copy. On X11 the check
  reads the first flavour written, and its text and HTML, and compares them with the copy; a read that times out
  answers "not ours" for that paste and keeps the snapshot. On the OS clipboard, whose backend answers
  `ClipboardBackend::process_wide` with its `ProcessWide` numbered writes, every `Clipboard` of the process shares the
  snapshot of the latest copy, so paste in another window of the app takes it back; on any other backend it is the
  `Clipboard`'s own. A backend wrapper forwards `process_wide` to share the snapshot.
- `SystemClipboard` writes one owner token per process, and its record of the last write (the macOS change count,
  whether the Windows owner marker was added, the Wayland and X11 marks) is the process's, so `owns` on any
  `SystemClipboard` of the process answers for the last copy any of them wrote. Its writes are numbered in the order
  they reach the clipboard (`ProcessWide::written_serial`), and `ProcessWide::holds_write` tells whether the
  clipboard still holds a given write, so a later write of any window, or one made on the backend directly, retires
  the shared snapshot, and `Clipboard::holds_ours` answers for the `Clipboard`'s own last write.

### craft-draw, craft-ui-patterns: the Brushes panel can select a group

- `BrushesPanel::select_groups` lets a click select a group: the panel outlines it and reports the change, and loads no
  brush. Off by default.
- `PresetBrowser::toggle_picked_groups` keeps the grid's one-click open and close of a group when `select_groups` is on.

### craft-ui-contract: a clipboard copy with the app's snapshot

- `ClipboardHandle::copy(local, items)` copies `items` with the app's snapshot, and `ClipboardHandle::own_copy::<T>()`
  gives it back while the clipboard holds that copy (`craft_platform::clipboard::Clipboard::own_copy`). `offer` is a
  copy without a snapshot. A measuring run records the effect as `clipboard::copy`.
- `ClipItem::Later` (`ClipItem::later(mime, render)`) is an item whose bytes `render` makes when `copy` runs, before
  it takes the installed clipboard, so `render` may use the clipboard handle. A copy whose items all render `None` is
  `ClipboardError::NoFormat`, as in `Clipboard::copy`.

### craft-platform: a system clipboard copy carries every flavour

- `SystemClipboard::write` puts every flavour it has a format for on the clipboard as one offer, in the caller's
  order, so a copy of text and a bitmap keeps both. macOS gets one pasteboard item with text, HTML, RTF, MathML, SVG,
  PDF, the PNG and a TIFF of the pixels; Windows one opening of the clipboard with `CF_UNICODETEXT`, CF_HTML, RTF,
  MathML, SVG, `PNG`, `CF_DIBV5`, the opaque `CF_DIB`, `CF_HDROP` and the owner marker; Wayland and X11 one offer of
  every part, the text under every plain-text name on Wayland and its UTF-8 names on X11. Copied files go in the same
  offer as the rest: as file URL items beside the macOS item, as `CF_HDROP` on Windows, and on Wayland with GNOME
  Files' list and the owner marker.
- The index a write reports is the first of the caller's flavours written, and a PNG with no decoder to read it is
  offered as its bytes. A flavour with no bytes is not offered (empty text is).
- On Wayland and X11 a copy with HTML, RTF or MathML and no text offers that markup under the plain-text names too;
  RTF and MathML go under them only when the copy has no bitmap and no HTML. Text, HTML and MathML that aren't UTF-8
  are offered with replacement characters, as on macOS and Windows.
- Windows writes and reads PDF (`Portable Document Format` and `application/pdf`) and enhanced metafiles
  (`CF_ENHMETAFILE`, as `image/emf`); every format is prepared before the clipboard is emptied, so a write with nothing
  that can be set leaves the clipboard as it was. `ClipboardSession` keeps the clipboard open across several reads on
  one thread. macOS reads a PDF from Apple's own PDF type too, and declares UTF-8 in the HTML it writes.
- Copied file paths go on the clipboard as given, made absolute, so a copied symbolic link pastes as the link; X11
  serves them resolved. A Windows network path goes in a URI list as `file://server/share/f` and reads back as the
  same path. GNOME Files' list ends its lines with a line feed alone.

### craft-wayland: a clipboard read ends at the caller's deadline (breaking)

- `WaylandClipboard::read(mime, limit, end)` gives up at `end`: a transfer not finished by then is
  `ReadError::Failed`. A caller that reads several types gives each the same `end`, so an owner that stalls costs the
  whole read once rather than 5 seconds per type.
- `clipboard::read_pipe(pipe, limit, end, stall)` reads an offer's pipe until its writer closes it, at most `limit`
  bytes, and gives `Ok(None)` when the writer sends nothing for `stall` or hasn't closed the pipe by `end`.
  `clipboard::READ_STALL_TIMEOUT` (2 s) is the stall time the crate's own reads use. craft-platform reads
  `data-control` offers through it.
- Breaking: `read` takes the third argument. A caller that wants the earlier limit passes
  `Instant::now() + Duration::from_secs(5)`.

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

### Breaking change for Wasm embedders — browser clocks and locale

On `wasm32-unknown-unknown`, clock and locale services previously pulled in JavaScript
even for standalone engines. Browser embedders using these services now need the `js`
feature on `craft` or the relevant direct dependency (`craft-platform`, `craft-host`,
`craft-i18n`). `craft/platform-browser`, `craft-platform/browser` and the Wasm UI contract
already enable it. Cargo combines features from every dependency path. Making `js` a
default on the shared crates would let an indirect dependency re-enable browser imports
even when the embedding binary disables defaults.

- Without `js`, elapsed time stays zero and logs read the Unix epoch. A scheduled autosave
  never comes due from that clock. Use `Autosave::autosave_now` to request a save explicitly.
  `Autosave::due` and `Autosave::deadline` now take or return `craft_host::time::Instant`,
  and `logs::timestamp` takes `craft_host::time::SystemTime`. With `js`, these remain the
  original `web_time` types. Standalone callers should use the Craft types.
- VectorCraft's web editor and CadCraft's web UI reach the browser feature through
  `craft-ui-contract`. AniCraft's web autosave uses its own timer. Check non-UI binaries
  separately when updating the pin, especially workers built without the editor.
- Standalone Wasm defaults to English and UTC. WASI keeps its system clocks, but no longer
  selects the JavaScript locale provider by default. Enabling `js` also selects that provider
  on WASI and requires a JavaScript host for locale lookup. Native behavior is unchanged.

### craft-layers: the app chooses which layers take a Smart Filter drop

- New `LayerTree::accepts_filter_drop(transfer)`, given the `RowTransfer` a drop of Smart Filter rows onto another
  layer would report. Its default keeps the rule the panel had, that only a smart object takes them, so existing apps
  are unchanged. An app whose drop converts the target to a smart object first answers `true` for the layers it can
  convert, and the panel then shows the drop marker there and reports the `LayerDrop::Transfer`
  (storytold/photocraft#12810). `takes_smart_filters(to)` stays, and the default of `accepts_filter_drop` asks it.
- Smart Filter rows released on the top half of their own layer's row now stay on that layer. That half means the gap
  above the row, which handed them to the layer above when it took them.

### craft-layers, craft-ui-contract: an Alt-drag of the only layer copies it

- An Alt-drag of the only layer of a Layers panel, or of every layer it lists, now reports a copy: `Before` the layer on
  the top half of its row, else `After` it, and always `Before` a Background. The panel names a place by a layer the drag
  leaves in the list, and there was none, so it refused the drop (storytold/photocraft#27084).
- In a tree whose reorder rule copies, a copy of every top-level row released over its own rows lands beside the row
  under the pointer. A drop there used to be inside the dragged row and was refused. Moves are still refused there.

### craft-layers: the app rules on where a layer move lands

- New `LayerTree::accepts_layer_move(movement)`, given the `LayerMove` a drop of layers would report: the target layer
  and the side of it. Its default takes every move, so existing apps are unchanged. `accepts_drop` gets a position among
  the displayed rows, which counts open groups' layers and effects rows; an app that keeps a layer in place, such as a
  Background at the bottom, asks here instead. A refused move shows no marker and no canvas preview and reports no drop;
  the stacking commands (`LayersPanelCommands::event`) make none either (storytold/photocraft#27083).
- The stacking commands name a place as a drag does (`LayerMove`): `Into` a group at its first slot, `After` a
  layer whose effects or Smart Filter rows show above the place, else `Before` the next sibling, else `After` the last
  one. They used to report `After` the layer passed on the way down.
- `LayerPosition` is `PlainData`.

### craft-layers: an app's hint on a layer row's lock

- New `LayerInfo::lock_hint`, `None` by default, so existing rows are unchanged. With a text, the row's lock indicator
  is named "Unlock {row}: {hint}" (new word `layersPanel.unlockHint`) for screen readers and its tooltip, so an app can
  say what a partial lock means: PhotoCraft's Background, whose pixels can still be painted and whose lock converts it
  to a normal layer (storytold/photocraft#6740). An empty hint keeps the plain "Unlock {row}".

### craft-i18n: upper case that keeps Georgian as written

- New `to_display_upper`, `str::to_uppercase` with Georgian left as written, and `Folder::to_upper` uses it. Unicode maps
  Georgian Mkhedruli to Mtavruli, a display style that many Georgian fonts lack and draw as boxes. Section captions
  (`TypeRole::SectionCaption`), overline and band section headings (`craft-ui-panels`, `craft-ui-contract`) and the
  dock switcher's capitals use it, so a Georgian heading stays as written while other scripts become capitals.

### craft-imaging: the Single Row and Single Column Marquees snap to guides and the grid only

- A click or drag of `MarqueeTool` with `MarqueeKind::SingleRow` or `MarqueeKind::SingleColumn` selects the line under
  the pointer beside a layer's edge or centre and the document's edge or centre, which used to pull it onto themselves.
  Guides and the grid still pull it. The rectangle, the ellipse and a dragged selection snap as before
  (storytold/photocraft#28579).

### craft-imaging: the Layer Style host names and picks the Blend If entries

- New `LayerStyleDialog::blend_if_entries` and `HostedLayerStyle::blend_if_entries`, beside `blend_if_names` (one
  name per entry, unchanged), which they take the place of when both are given: the Blend If entries the select
  lists, as `Entry<usize>`s whose value is the entry's `BlendIf::channel`, shown as given ("Gray", "Red", "Green",
  "Blue"). An entry of the style that none of them names is left out of the list and keeps its ranges, so a Lab host
  can list Lightness, a and b without Gray; when the draft's `blend_if_channel` is not listed, the page shows the first
  listed entry. The Channels check boxes keep the channel names. Without it nothing changes
  (storytold/photocraft#14858).

### craft-behavior, craft-ui-widgets, craft-text: an invalid Character size entry is reported

- `NumberCodec::strict_decimal` and `NumberField::strict_decimal`, off by default, read the locale's decimal mark
  strictly: where it is `.` or `,`, the other one is never a digit-group mark, so "12.345" under a decimal comma is read
  as the number in front of the mark and flagged as an entry with the other mark, instead of 12345, and with
  `share_of_start` "12.345%" is no share but that flagged entry too. Other fields read as before.
- `NumberOutput::invalid_entry` carries the range alert for such an entry, and for text that is no number in a strict
  field that cancels a rejected Enter (`cancel_rejected_submit`), with the value the field keeps.
- The Character panel's size field reads strictly under a decimal-comma locale, and
  `CharacterControlsOutput::invalid_size` reports an invalid entry ("abc", "0.004", "12.345") on Enter, with no size
  edit, so the host can show its invalid-entry alert (storytold/photocraft#17865). Under a decimal point the field
  reads as before and reports nothing. There the field keeps typed sizes until they commit, so the valid start of an
  invalid entry is not applied while it is typed; a scrub applies a valid typed size before it starts, and a preset
  pick ends it. A host that reuses `CharacterControls` across selections must set `CharacterControls::edit_target`:
  without it a size typed under a decimal comma and not yet committed can apply to the next selected text of the same
  size. While the selection mixes sizes and the entry is no number, the report's `typed` and `kept` are NaN.
- The scrub and preset behaviour above is in shared code, so it also holds for every other `NumberField` with
  `commit_typed(true)` (the Layers Opacity and Fill fields, the color picker's channel fields, `SliderField` with
  `commit_typed`): a drag that starts on a scrub source, such as the side label of a field with `scrub_by_label()`,
  first applies a valid typed but uncommitted value as its own edit, so the scrub steps from it and not from the
  applied value, and a preset pick ends a typed but uncommitted entry. Fields without `commit_typed` are unchanged.

### craft-draw: several paths can be selected in the Paths panel

- `PathsPanel::multi_select` lets the user select several rows with Cmd/Ctrl-click and Shift-click; off by default. The
  panel then reports `PathsEvent::SelectSeveral` for more than one row, with the row a Cmd/Ctrl-click or Space
  added, and the footer's Delete gets every selected or dragged row.
- New `CollectionProps::escape_clears` and the same setting on the collections, on by default as before. Off, Escape on
  a focused multi-select collection leaves the selection alone and reaches the app; the Paths panel turns it off.

### craft-ui-patterns, craft-behavior: an app can judge New Workspace's name itself

- `HostedNewWorkspace::held_ok` keeps OK enabled for any name and files the answer for the app, which accepts it or
  refuses it with a reason. After a refusal the dialog stays open with the name selected. Without it nothing changes.
- `WorkspaceSet::reserved` holds names the app keeps for itself; `check_name` refuses them like a built-in's name.

### craft-behavior, craft-draw: the Shape bar reports text its length fields cannot read

- The Shape bar's stroke width, Radius and Weight read the locale's decimal mark only, so `1.000` is no thousand under a
  decimal comma. Text they cannot read keeps the number it begins with, or the value from before the edit, and
  `ShapeBarOutput::invalid_entry` reports it when it commits (storytold/photocraft#28395). `StrokeCells` does the same
  with `StrokeCells::invalid_entries`, off by default; the Shape panel is unchanged.
- `NumberCodec::keeps_leading_number`, off by default, and `Reader::leading_number` read that number.

### craft-draw: an emptied Brush or Shape bar field is reported

- The Brush's Flow and Smoothing and the Shape bar's stroke width, Rectangle Radius and Weight, emptied and committed,
  keep their value as before and now report it in `out_of_range`, so an app that shows its range alert for that shows
  it here too (storytold/photocraft#28397). An emptied Polygon Sides is in the new `ShapeBarOutput::emptied`, and
  `StrokeCells` reports an emptied width in the new `StrokeCellsOutput::emptied`.

### craft-ui-contract: a layer that resizes by its corners only

- New `Resize::corners_only` field and `Overlay::resize_corners_only`, off by default, so existing layers are
  unchanged. With it on, only the corner grips of the resize edges stand: a popover with `RIGHT` and `BOTTOM` resizes
  by its bottom right corner and not by either edge. Keyboard Size mode still moves the edges
  (storytold/photocraft#19786).

### craft-ui-contract: a corner grip can show a mark

- New `Resize::corner_marks` field and `Overlay::resize_corner_marks`, off by default, so existing layers are unchanged.
  Each corner that resizes the layer then shows short diagonal lines in `text.muted`, inside the frame.

### craft-behavior: the page-switch keys belong to collections of pages

- Cmd+Shift+] and Cmd+Shift+[ on macOS, and Ctrl+Page Down and Ctrl+Page Up elsewhere, switch pages only while a
  collection of pages (`KeyRole::pages`, such as a tab strip) has the focus. Before, any focused control took them and
  nothing happened; now they reach the app's shortcuts (storytold/vectorcraft#12844).
- The keys a control does use are unchanged: Ctrl+Page Up and Ctrl+Page Down still scroll a document canvas sideways,
  and a collection reordered by the stacking keys still moves its items on Cmd+Shift+] and Cmd+Shift+[.

### craft-behavior, craft-ui-widgets, craft-ui-patterns, craft-layers: number fields that refuse a typed letter

- `NumberCodec::refuse_letters_but_units()` refuses a typed or pasted letter as `refuse_letters()` does, but keeps the
  characters of the reader's unit spellings and spaces, so "12 cm" still types while `q` never reaches the text.
  `Reader::spells_unit_with(c)` tells whether a registered unit spelling has the character.
- A `NumberField` whose codec refuses letters takes a refused key out before it reaches the text, so it neither
  replaces the selection nor moves the caret (`TextOptions::refuse_keys`).
- `UnitSelect::refuse_letters(true)` turns this on for the number field. Image Size's Width, Height and Resolution use
  it; Canvas Size does not.
- The Layers panel's Opacity and Fill fields refuse a typed letter (photocraft#19862). Typed arithmetic still reads.

### craft-ui-widgets: a document tab's own text in the overflow list

- `DocumentTab::list_label` gives the text of the tab's entry in the overflow list, such as the document's name without
  its zoom and colour mode. A tab without one is listed by its label, as before. `TabStrip::entry_label` is the same
  for a strip's own keys.

### craft-ui-widgets: semibold document tab titles can use the regular-width face

- `TabTitleWidth`, an env value an app sets at its root, picks the face of a document tab's title under
  `DocumentTabLook::Semibold`. The default, `Condensed`, keeps the tab-title family's condensed face where the font
  stack has it. `Regular` draws the title and its `*` in the label's semibold face at the label's size, and the strip
  widens the tabs to fit. An app can offer it as a preference. The other document tab looks are unaffected.

### egui pin on egui's next branch; right-to-left menus align their items to the right

- Repinned egui at `58dd45e6ca9dad66a23207499769e4b8c76fbee0`, the merge of storytold/egui#127 into egui's `next`
  branch, matching `craft::egui_fork::REV`. The previous pin, `2d57eb58`, was the head of #127's branch and is in this
  one. The new pin also brings storytold/egui#82: with `Style::right_to_left`, menus (`Popup::menu`, submenus, context
  menus and combo box lists) align their items to the right and stay as wide as their contents, and a button's
  `shortcut_text` goes to the left while `left_text` and `right_text` keep their sides. Left-to-right menus are
  unchanged. storytold/egui#128 changes only documentation comments. The winit pin does not change.

### Font tags that break the OpenType tag rules no longer panic

- Repinned egui at `2d57eb587d2aca5d58b965ff48a5a59e435f08cf` (storytold/egui#127), matching
  `craft::egui_fork::REV`. A document face or a run whose variation coordinates carry an axis tag that breaks the
  OpenType tag rules, such as an `fvar` tag that starts with a space, is laid out instead of panicking with "Invalid
  variation axis tag" (`FaceBytes::coords`, `DocRun::coords`). The tag keeps its bytes, so it still sets the face's
  axis with the same tag. The same holds for OpenType feature tags given as bytes. The winit pin does not change.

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

### craft-draw: the transform bar can count X and Y from a point of the document

- `TransformBar::position_zero` sets the document point X and Y count from, such as the corner of an artboard. Without
  it they count from the document's origin, as before; a relative position ignores it.

### craft-color-ui, craft-ui-widgets, craft-ui-contract: a swatch pair's back well shows its whole mixed mark

- The well at the back of a `SwatchPair` shows its mixed mark in the part that the front well leaves in view. The front
  well and the gap round it used to cover a corner of the mark. The question mark is beside the front well, and the dash
  is under or over it. In a round well the mark is in the crescent. A mark with too little room is drawn smaller.
- `Draw::mixed_well_in` and `paint_mixed_ring_in` paint a mixed well with its mark in a part of the well, for a host that
  paints something over the rest. `Draw::mark_within` centers a short text run in a rect by the bounds of its glyphs, turned
  as the run is, and scales it down where the whole pixels of the rect hold less. In a rect too small for the smallest
  glyph, the mark is cut to the whole pixels inside the rect, or to the pixel at its middle where it has none.

### craft-ui-widgets, craft-color-ui: a mixed stroke well stays a ring

- A ring well whose values differ (a `Swatch` with `stroke()`, a `PaintChip` or a `SwatchPair` well with `ring(true)`)
  is drawn as a neutral ring with its mixed mark in the open middle. It used to be drawn as a filled well, so a mixed
  Stroke looked the same as a mixed Fill.
- `paint_mixed_ring` paints that ring for a host that paints its own wells.
- The channel bar and the caption of a `Swatch` with `stroke()` are drawn over its ring, which used to cover the bar. The
  caption takes the ink that reads on the surface behind the open middle, the ring widens to hold it there, and a mixed
  ring shows it in place of its mark. The parts of a caption that cross the band, as in a ring of a fixed size, take the
  ink that stands out from the band where the surface's ink does not read on it. The open middle ends at its rounded
  corners.
- The caption and corner marks of a `Swatch` with `stroke()` take the ink that reads on a translucent color over the
  surface behind the well, and on the white of `MixedMark::QuestionOnWhite`.
- On a `Swatch` with `CellMarks::transparent`, the caption, the mark of a mixed ring and the global, spot and inverted
  marks take the ink that reads on the checker in its half, and in the other half the ink that reads there. They used to
  take one ink for the whole well.
- A toggle chip with a caption, which is a ring when off, takes a ring's width on and off.
- A lone square `Swatch` is measured with its caption in capitals, as it is drawn, so a long caption is no longer cut.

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

### craft-text: letters in the type bar's size field are reported

- Enter over text that is no number ("abc", "a7b") in `TypeBar`'s size field puts the size back in the field and is
  reported once in `TypeBarOutput::size_invalid_entry`. Before, the text stayed in the field, marked invalid, with no
  report (storytold/photocraft#28396).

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

### craft-audio: AC-3 and E-AC-3 encoder quality

- Short transforms only at onsets: the transient detector follows the encoder guidance of ETSI TS 102 366 §7.2.2
  (a high-pass filter at 8 kHz, then peak ratios at three time scales in the newer half of each block). The old
  detector compared the energy of 32-sample chunks, so it switched most blocks of bass-heavy or tonal music to the
  short transforms, whose leakage then took most of the frame's bits, at every bit rate.
- Stereo is rematrixed (§6.5, §7.2.6): in each rematrixing band of each block, the sum and difference are coded
  instead of left and right when one of them is the weakest of the four, so centred material spends its bits once.
- Zero-bit mantissas are dithered (§7.2.9) except in short blocks and the block after them, so the parts of the
  spectrum the bit allocation leaves out come back as noise at about their level instead of as holes.
- Wider bands at the higher rates. At 48 kHz the coded band ends near 22 kHz from 96 kbit/s per channel and at the
  top of the format (23.7 kHz) from 160 kbit/s per channel (it was 20 kHz from 64 kbit/s). At 44.1 kHz it ends at the
  top of the format (21.8 kHz) from 96 kbit/s per channel (it was 20 kHz). At 32 kHz nothing changes: the band
  already ended at the top of the format (15.8 kHz, below the 16 kHz Nyquist frequency) from 48 kbit/s per channel.
  Above 19 kHz the threshold in quiet leaves most coefficients without bits, so the wider band costs little more than
  its exponents.
- The fast gain code is 0 instead of the basic encoder's 4 (§7.2.12), so a band masks more of itself and the bits
  go to the bands that stand above their neighbours. E-AC-3 sends the codes in each block (`frmfgaincode`).
- Short blocks code the whole band when the frame can hold it, with the masking curve 24 dB lower in the top four
  bit allocation bands (46 to 49, which start at 14.7 kHz at 48 kHz, 13.5 kHz at 44.1 kHz and 9.8 kHz at 32 kHz;
  delta bit allocation, §6.2.2.6; E-AC-3 turns on `dbaflde` in syncframes with a short block). A frame that does not
  fit with full-band short blocks at any bandwidth of its long blocks is coded again with its short blocks ending at
  the bandwidth of its long blocks. The second short transform starts at the middle of the block at full window
  gain, so a steady sound has a step there that only the highest coefficients carry; without them each onset left a
  click above 16 kHz (at 48 kHz) at the middle of its block.

### craft-ui-panels: a panel's least width can follow its content

- `PanelSpec::least_width_from_content` keeps the panel's group at least as wide as the group measures at its least
  with the panel shown, padding included. `DockArea` measures it in each pass that runs the panel's group and applies
  it to the splits, dock columns and floating windows that hold the panel from the next pass, on top of
  `PanelSpec::limits`. A minimized group, a group the host's `group_view` shows and a `host_body` panel are not
  measured, and a stepped column (one with steps and a valid `PanelSpec::grid`) keeps the widths of its steps.

### craft-layers: a Selected filter type

- `FilterBy::Selected`, after Smart Object in `FilterBy::ALL` and the filter bar's type select ("Selected", no
  controls), lists the selected layers without the artboards and groups that hold them, also inside closed groups. It
  is always active, so with nothing selected it lists no row. `LayerFilter::lists` reads the current selection; an app
  that keeps the set selected when the type was picked answers from it in `LayerTree::listed`. `FilterBy::ALL` is now
  an array of 11, and a bar or panel that offers the default types now offers Selected too.

### craft-color-ui, craft-ui-panels: a swatch pair can fill its width

- `SwatchPair::fill_width(true)` grows the two wells, in proportion, to take the width of a room wider than their full
  size, such as under a two-column tool rail. The Default and Swap buttons and the widths of the outlines, the gap and
  the frame stay. It is off by default.
- Round wells drawn smaller or larger than their full size keep corners of half their drawn side.
- A `ToolRail` with `footer_scrolls` measures a footer item whose height follows its width, as this pair's does, at the
  width the rail gives it.

### craft-ui-canvas: a plain round brush shows small up to 5 points

- `BrushCursor::round_brush(true)` marks the tip as a plain round brush: under Normal Brush Tip it shows inside the small
  tip's arms while its diameter is under 5 points on screen. Without it the limit stays at `PaintedCursor::SMALL_TIP`.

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

### craft-tablet: the egui adapter reads a browser pen's pressure

- `egui::Tablet::start_web(ctx, canvas, options)` (wasm32) installs the browser pen reader on the page's egui canvas.
  With `Options::frame_force` on, each frame gets the pen's pressure through `egui::pen_force` while the pen touches
  the canvas, and the frame of its release gets it once more; a real 0 stays 0. The sink hears nothing in a browser.
- The `egui` feature now turns on `web`. Its dependencies build on wasm32 only, so desktop builds are unchanged.
- The reader's listeners (`web::install` and `start_web`) run in the capture phase, and read moves, releases and cancels
  on the canvas's document, so a pen dragged off the canvas keeps reporting; only a press that starts on the canvas
  counts. A pen's release the page never saw ends its press at the next move with no button down, and another pointer's
  event on the canvas no longer makes a held pen's next 0 or 0.5 read as no pressure.
- `web::install` keeps one reader per canvas: installing on a second canvas no longer silences the first, and `web::take`
  gives the pressure of all of them (the last installed that has one wins). Installing again on the same canvas replaces
  its reader.
- Breaking, on wasm32 only: `egui::Tablet` is no longer `Send` or `Sync` there, as it holds the page's listeners. On macOS
  and Windows it already stays on its thread.

### craft-ui-panels, craft-ui-patterns: docks can lie over the canvas in a normal window

- `DockConfig::docks_over_canvas` lays the start and end docks over the canvas, which keeps the whole room, as they lie
  in body-only mode: for a full-screen mode that keeps its panels. Off by default.
- A panel dropped on a dock that lies over the canvas, in body-only mode too, no longer lands in the canvas group under
  the dock.
- The wheel, a pinch included, over a dock that lies over the canvas, in body-only mode too, no longer moves the canvas
  under the dock (`WheelTaker::covers`, which `runtime::pointer::hold_ground` registers).
- When `docks_over_canvas` changes during a press, the docks move once the press is over, so a click or a drag in one
  ends there (`runtime::pointer::press_running`).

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

### craft-layers: a rename in the Layers panel keeps the spaces typed around the name

- `LayersEvent::Rename` carries the name as typed. Spaces at the start and end used to be removed, and a name of only
  spaces was dropped. An empty field still reports no rename. An app that wants trimmed names trims the event's text.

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

### craft-behavior: raw wheel resolution

- Add `Wheel::scroll_fine` and its builder to retain raw-scroll fineness before events are summed. It defaults to
  `false`, follows scroll shares and is cleared from zoom-only shares. `Wheel` remains non-exhaustive and existing
  constructors retain their behavior. Ctrl+Shift page navigation keeps fine raw wheel input at its classified distance.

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

### craft-media: a media file opens without blocking on every Unix system

- `FileReader` opens a file with `O_NONBLOCK` on every Unix system. It did so on Linux, Android, macOS, iOS and the BSDs
  only: on another one, such as illumos or Solaris, a clip that a named pipe had replaced made the open wait for a
  writer. It is now refused there too. The flag comes from `libc`, a new dependency on Unix. The public API is the same,
  and apps change nothing.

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

### craft-material-source: the ambientCG material catalog (new crate)

- A read-only client for ambientCG's CC0 materials: `Client::search`, `lookup`, `preview` and `download`,
  with bounded pages, previews, archives and redirects. The app supplies a `Transport`, or uses the `Https`
  one behind the `net` feature. A request that fails after its cancel flag is set returns
  `Error::Cancelled` (storytold/vectorcraft#2561).

### craft-publish: YouTube uploads and Google sign-in (new crate)

- FilmCraft's publishing crate, moved here: `youtube` (`videos.insert` over the resumable upload
  protocol, with YouTube's metadata limits, retries and mapped errors), `oauth` (sign-in for
  installed apps with PKCE and a loopback redirect, token exchange and refresh) and `http` (the
  `Transport` trait, with an HTTPS client behind the `net` feature). The app passes its name for the
  sign-in page and its `User-Agent` (storytold/filmcraft#3819).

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

### craft-develop: Light controls for rendered pixels

- New module `image_tone`: Exposure, Contrast, Highlights, Shadows, Whites and Blacks on display-referred sRGB pixels,
  as an adjustment layer needs them. `ImageCopy` measures the whole image once on a small copy, `ImageTone` resolves the
  controls against it and changes any part of the image, with the same result however it is cut into tiles.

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
- AV1: `Decoder::decode_first` decodes a chunk up to its first picture, for stills. `Decoder::reset` forgets the stream and
  keeps the worker threads, so one decoder can read many stills. `Decoder::set_frame_budget` caps the luma samples of the
  frames it decodes, hidden ones included. `Decoder::frame_budget` returns what is left, and `Decoder::frame_samples`
  what a frame counts for.
- The `mjpeg` feature turns on `craft-media`, so the crate builds with `mjpeg` as its only feature. It failed to compile
  before, because `TrackDecoder` takes `craft_media::CodecParams`.

### craft-image-codecs, craft-jpeg: JPEG decoding and TIFF encoding report memory they cannot get

- `decode` of a JPEG, `decode_jpeg_inks`, `validate_jpeg_rgba8`, `convert_samples`, `Image::from_u16`, `from_f16`,
  `from_f32` and `from_normalized`, and `encode` to TIFF return `CodecError::LimitExceeded`, with a message that starts
  with "cannot allocate", when the system refuses the memory for the picture. Such a refusal used to end the process.
  For a JPEG whose coefficients the decoder holds for the whole picture, as for a progressive one, there must be room
  for those as well.
- `craft_jpeg::decode` and `decode_reduced` return `Error::LimitExceeded` the same way, also for the buffers that
  interpolate subsampled components. `Bands::new` does for its maps. The new `Bands::try_reader` does for a reader's
  buffers, where `Bands::reader` ends the process. `JpegBands` and `craft-video`'s MJPEG decoder use it.
- Converting an `Image` through floating point no longer makes two `f32` copies of the whole picture. The bytes it
  returns are the same.

### craft-image-codecs, craft-jpeg: JPEG headers are read in linear time, and past stray bytes

- `validate_jpeg_rgba8`, `probe_stored_size`, `jpeg_components`, `jpeg_dimensions`, `jpeg_icc_profile` and
  `decode_jpeg_inks` no longer take time that grows with the square of the number of Extended XMP fragments in a file.
  `decode` already hid the fragments from its decoder, and now also does after a restart marker or 0xFF 0x00 in the
  headers.
- `jpeg_info`, `jpeg_worst_case_coefficients`, `craft_jpeg::frame` and the metadata of `decode` are read past bytes
  between two segments that belong to neither, as the pixels are. Such a byte used to end the read, so a progressive
  file reported no frame and no coefficients, and a CMYK file with its APP14 marker after it decoded with inverted inks.
- `decode` reads a file with 0xFF 0x00 between two segments, which it could refuse as one that ends early.
- Where a panic ends the process, as in the browser, a restart marker or a frame header of an unsupported coding no
  longer hides a frame that the JPEG decoder panics on. `craft_jpeg::finer_than_first` finds such a frame too, and is
  false for a frame of a coding that decoder never reads (SOF6, SOF10, SOF14).
- `probe_stored_size` refuses a JPEG with Extended XMP when two copies of its headers are over `max_alloc`, because it
  now holds two.

### craft-image-codecs, craft-heif: grid tiles are decoded once

- A picture that several cells of an AVIF or HEIF grid show is decoded once, so a small file that lists one tile
  thousands of times no longer takes thousands of decodes.
- AVIF decodes only the first picture of each item, and the AV1 frames of an image, hidden ones included, may hold
  eight times the pixels of its pictures together (or of 16 megapixels, in a smaller image). An alpha plane has a limit
  of its own. The coded data of an AVIF grid's distinct tiles may add up to four times the file.
- The coded data of the distinct tiles of a HEIF alpha image or thumbnail may add up to the size of the file, as the main
  image's already could. So may the `hvcC` parameter sets of the distinct tiles of any HEIF grid, not counting 4096
  bytes of each tile's, and what is read of the other properties of an image's items: the strings of `auxC`, `hvcC`
  properties that a later one replaces, and all of them again for each reference from an auxiliary image. Items that
  aren't read don't count. A file whose references would take over 268 million steps to look up is refused.
  `decode_thumbnail` returns the smallest thumbnail whose data can be read, of the eight smallest that are large enough.

### craft-ui-contract: UTF-16 text insertion budgets

- `TextOptions::max_utf16_units` adds an optional UTF-16 insertion budget; the default is unbounded and the existing
  character limit keeps its meaning. Supplementary characters remain whole when an insertion is cut to the budget.
- Source compatibility: `TextOptions` is a public exhaustive struct, so consumers constructing every field explicitly
  must add `max_utf16_units: None` or use `..TextOptions::default()`. Default-based construction is unchanged.
- Ordinary IME commits record their actual displayed-text splice before deferred accessibility selections replay,
  including commits whose preedit suffix is removed by the budget.

### craft-ui-widgets: document tabs that shrink before they overflow

- New `DocumentTabLook::Fitting`: the default look's tabs, fitted as PhotoCraft asks. Titles stay whole while they
  fit; short of room the widest tabs shrink first, the shown tab keeping its width, each title cut at its end with an
  ellipsis and a modified tab's `*` kept after it. A tab shrinks no further than its title's first three letters and
  the ellipsis; then the last tabs go to the overflow menu, and the first of them peeks out, cut off, before the overflow
  button, where a click shows it and a dragged tab drops beside it. It keeps its modified mark, which
  `TabStrip::marks` (`TabMark`, `TabMarks`) gives the strip. `TabKind::peeks_in` says whether a strip does this.
  The other looks are unchanged.
- `craft_behavior::fit::fit_each`: tabs that shrink around the selected one, each down to a least width of its own.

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

### craft-ui-contract: a second click on a field closes its list

- A click on the preset field while its list is open now closes it. The press gave the field the focus, the list closed
  for the focus leaving, and the release of the same click opened it again.
- `Dismiss::focus_left` no longer closes a layer while a press on its opener holds the focus. If the click does not close
  the layer, or the button comes up off the opener, it closes in the pass after the release.

### craft-ui-contract: inert components

- New `Component::inert` method, `false` by default, so existing components are unchanged. A component that returns
  `true` takes no space and skips painting, accessibility and interaction, in flow and at an explicit rect: a leaf, a
  face or a measured child measures as zero, paints nothing and adds no node, hover target or key capture; a container
  runs no body, opens no focus scope, captures no keys or wheel, does not block the controls behind it as a modal layer,
  and leaves the flow where it was when shown with `show_at_taking_room`. A labelled inert leaf shows no label.
- Collection items, members included, ignore `inert`. A read-only numeric collection member keeps its read-only state
  on its accessibility sub-node.

### craft-ui-contract: Tab hides the panels while no document is open

- `runtime::focus::host_empty_canvas(ctx)`, called in each pass that shows the document area with no document in it, lets
  Tab toggle the window's panels as over a document canvas (`RootEnv::tab_toggles_chrome`). Shift+Tab, and Tab from a
  text field or a control the keyboard focused, still move the focus. In a window with no focus stop at all, the bare
  Tab toggles the panels and Shift+Tab stays in egui's input.
- Escape or F10 on a menu bar that took the keyboard with nothing focused lets go of it over an empty document area, so
  the next Tab brings the panels back. A bar the focus reached by Tab or a click keeps it, as it does over a canvas.
- The Tab gate now reads each press of a frame in turn: within one frame, a Tab after a Tab that moved the focus moves
  the focus on instead of toggling the panels. This reaches any window whose Shift+Tab chrome command is disabled or
  rebound, not only one that declares an empty area.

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

### craft-host, craft-platform, craft-web-host: Save a Copy tells the host

- `WriteIntent::Copy`: write a copy elsewhere, the document keeps its own place.
- `BrowserFiles::page_saves_for` hands the page hook the `WriteIntent`. Copies bypass the older boolean `page_saves` hook and download in the browser.
- `<app>:save` carries `saveAs` and `export` (`SaveKind`): a copy posts `saveAs: false, export: true`, Save As `saveAs: true, export: false`. `Host::post_save_kind` and `files::page_save_for` post it; `post_save` stays.
- A host advertises `export: true` in its `<app>:host` reply to receive copies separately. For a host without that capability, direct calls to `Host::post_save_kind(..., SaveKind::Export)` return an error for the caller to handle. `BrowserFiles` falls back to a browser download when configured with `files::page_save_for`.

### craft-ui-widgets: compact text field

- `TextField::compact()` sets the text in the caption role with hairline (`space.gap.tight`) side padding, so a short
  word fits a narrow slot such as a rail's page box. The height is unchanged. A monospace field is set in the caption
  size too, `width_chars` counts its characters at that size with the tight padding, and a text `prefix` follows the
  field's role (and, in monospace, its size) whichever of the two calls came first. A compact field is not held at
  `size.length.short`, so `width_chars` can make it narrower. A compact `width_chars` field leaves room for its
  prefix and buttons on top of its characters.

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

- Uniform transparency of versions 7 to 12 sets `opacity` and `blend`, as it does from version 13. A transparency made
  of a fill that is not uniform (a fountain, pattern or texture) was read as uniform from version 13; it now leaves the
  object opaque with `Warning::Lenses`, and so does a record that does not start with 5, the number of a transparency.
  `synth::transparency_of` lays the argument out for a version and a fill.
- Text of versions 7 to 15 reads as `Object::Text`, with its paragraphs, runs, fonts, sizes and colors. A match on
  `Object` that lists every variant needs a `Object::Text` arm.
- `Limits::text` caps the paragraphs, characters and character styles of all text in a read. A text in a clipped group
  is charged again for each container that names the group, together with the frames of its record. A `Limits`
  written as a struct literal adds `text`, or ends with `..Limits::default()`.
- `Drawing::left_out` (`LeftOut`) counts the objects left out by kind (text, bitmaps, linked groups, other) and the clipping containers
  that lost what they clip. A `Drawing` written as a struct literal adds `left_out: LeftOut::default()`.

### Lists that flow into columns

- `List::flow_columns(aspect)` and `PresetBrowser::list_columns(aspect)`: once a list is as wide as two cells,
  `aspect` times as wide as a row is high and `space.gap.tight` apart, its rows keep the cell width and fill a column as tall as the list shows before the next one to the right; Left and
  Right go across a column (`NavShape::ColumnFlow`, `SpanLayout::flow`). Narrower lists, unbounded heights and trees
  with groups keep one column across the width.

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

### craft-text: the style options editor as a page of a dialog

- `TextStyleOptions::page` shows the editor as one named page of a dialog: no title row, since the dialog has the title
  and the close button, the page's name as a heading over the rows, and the Enter that ends an edit stays in its field,
  so only the next one presses the dialog's OK. A row's check has a narrow column and the field takes the rest. The
  dialog picks the rows of each page. An app whose `NumberEnter` is `Commits` keeps every Enter in the page's number
  fields. Without `page` nothing changes.
- `TextField::enter_ends_edit` gives a text field the same Enter; number fields have it as `NumberEnter::EndsEdit`.
- Under both, an Enter on typed text the field refuses stays in the field too. It used to go on to the dialog's OK, which
  could close the dialog with the value from before the edit.

### craft-color-ui: the color picker dialog keeps its size

- `ColorPickerDialog` has no resize grips, so a drag in the padding beside its title moves it again. The grips every
  `Dialog::new` got took that strip.
- A `Dialog::new` that is `resizable(false)` no longer restores a size saved while it had grips, so the picker opens at
  its content's size; the saved position is still restored.

### craft-text: the checked style options cover the rows of a paragraph style

- `TextStyleOptions::checked_entries()` reports a clamped number in the three indents and the two spaces too, and
  `TextStyleOptionsOutput::invalid_indent` text that is no number in an indent. Over a paragraph style, Up and Down add
  0.05 pt to a start indent in points as it is (0.5 pt with Shift), and the size keeps its usual steps and is silent
  about text that is no number.
- `NumberField::arrow_step(step)`: Up and Down add `step` to the value as it is, ten times that with Shift; every other
  way to step keeps the field's own step, a Shift arrow that `shift_fine_arrows` makes fine among them.

### craft-text: the style options can check typed values as a character style's options do

- `TextStyleOptions::checked_entries()`: size and leading shown in points go down to 0.01 pt, automatic leading reads
  "(Auto)" and takes a typed `Auto`, a typed tracking is rounded to a whole number, and Shift+Up and Shift+Down add ten to
  a size as it is. `TextStyleOptionsOutput::out_of_range` and `invalid_size` report a clamped number and refused text for
  the host's alerts. Without the call the editor is unchanged.
- `NumberField::shift_adds_ten()`: Shift+Up and Shift+Down add ten steps without going to a multiple of ten first; every
  other key steps as before.
- An options bar's number field (`NumberField::bar_steps`) reads Ctrl from the arrow's own press, not from the modifiers
  held when the pass ends. `Intents::take_pressed_move` (hidden from the docs) gives a move with its press's modifiers.

### craft-text: the style options editor can set kerning, case, position and Roman alignment

- `StyleAttribute` has `Kerning`, `Case`, `Position` and `UprightRoman`. They are not in `StyleAttribute::CHARACTER`: an
  app that stores them lists them in its rows. A Kerning row right before Tracking shares its line, and a line stands
  above Case. The kerning menu has only Metrics and Optical.
- `CharacterValues::upright_roman` and `CharacterChange::UprightRoman` carry the Roman alignment: `true` stands the
  letters upright in vertical type.

### craft-text: the style options editor can set the scales and the language

- `StyleAttribute` has `VerticalScale`, `HorizontalScale` and `Language`, which an app lists in its rows as it does
  Kerning. They have no include check: a scale the style does not define is a blank field, and the Language list reads
  "Multiple". Typing or picking sets the attribute. Emptying a scale reports `StyleOptionsChange::Include` with `on`
  false.
- The scales take whole numbers from 0 to 1000 %. Vertical scale, Horizontal scale and Baseline shift share one line when
  they follow each other, and a line stands above Language.
- `TextStyleOptions::languages` gives the list its `(tag, name)` pairs. Without them there is no Language row.

### craft-text: the style options editor can show what a style leaves out as blank

- With `TextStyleOptions::blank_unset` the character rows have no include checks. What the style does not define is an
  empty field, Normal, no tick, or a white well with a question mark, and an edit alone sets it. That goes for the
  scales and Language too: with the option no `StyleOptionsChange::Include` with `on` true comes before their value, so
  an app that keeps the included attributes adds the attribute when it applies the value. Emptying the size, the
  tracking, the baseline shift or a scale reports `Include` with `on` false. Emptying the kerning sets Metrics, and
  emptying the leading, or passing it empty with Tab, sets Auto. A Tab that leaves text the leading field refuses sets
  nothing. An edit of an unset size, leading, kerning, tracking, baseline shift or scale reports the attribute not
  included as its value from before, so a cancelled one leaves it out. So does the `Update` of an unset one that is
  empty again while still being edited. The switches are checkboxes with their names. Without the option nothing changes.
- `Swatch::mixed_label` is what a mixed well reads to assistive technology in place of "Mixed".

### craft-text: the style options editor can switch OpenType features

- `StyleAttribute::OpenType` is a row of ten checkboxes in two columns, from Standard Ligatures to Fractions, which an app
  lists in its rows. They have no include check: a box is ticked while its tag is in `CharacterValues::opentype`, and a
  click reports `CharacterChange::OpenType`.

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

### craft-scanner: document acquisition

- Move the reusable part of PdfCraft's scanner work (storytold/pdfcraft#9274) into a shared crate.
  Query capabilities before submitting a job. Acquire from a local eSCL address, an installed Windows
  scanner or a Linux SANE driver. Apps choose the scanner, confirm the scan and build the document.
- Linux, Android and macOS discovery checks the OS route and binds each TCP socket to the receiving
  interface. Elsewhere use a known local address or an installed scanner where supported. TWAIN is
  outside this extraction.
- Retain completed transfers on cancellation and report partial results. Jobs sharing a device ID
  share a lease and cooldown within one process. A separate app can still submit a job.
- Keep discovery routes scoped to their link and host. Keep the capability peer through eSCL acquisition
  and cleanup. Both documents and errors expose `check_before_retry()` when the job is unconfirmed.
  The device stays reserved after cooldown until the caller independently checks and confirms it is idle.
  Report the source after an uncertain feeder check and preserve transfer counts and feeder faults.
- Keep the device reserved during pending Linux cleanup. On Windows, retry completed files after a stop
  and tell the caller which temporary folder to check if cleanup is pending or fails.
- Pass every discovered route intact to the scanner client, numeric addresses and their `mdns-link`
  fragments included, so it can check the link and the destination.
  Check the OS route before each discovered connection, including IPv6. Keep automatic source selection
  and retries on one peer. Withhold the HTTPS hostname when the host also advertises loopback.
  Windows retains the device and scan folder until the watcher confirms that the job ended. An unfinished
  feeder job blocks glass fallback.
- Report whether Windows confirmed cancellation, completed the scan, returned an error or
  left the stop unconfirmed. Preserve that outcome with recovered pages and on failure.
- Separate restricted scanner routes, retain shared manual reservations and check PDF framing at cancellation.
  Publish expired discovery routes promptly, use child-only Linux interrupt masks and keep NetBSD browsing unsupported.
- Keep eSCL endpoint reservations and complete framed PDFs during cancellation. Track both
  address families and listen on both discovery sockets. Use Linux acquisition evidence for
  hardware settings. Check Windows cropping support and recover the final list after status loss.
- Keep numeric routes for UTF-8 scanner names, exclude departed links from follow-up queries
  and report route verification timeouts. Preserve Windows stop outcomes after a status read fails.
- Check Windows scan limits during transfer and at completion, including pending files.
  Apps can select a spool directory with `WindowsJob::acquire_in`. Windows can continue
  writing after cancellation, so the scan limits cannot enforce a disk quota. The scanning process
  holds its scan folder open against deletion until the job has ended, and Windows closes that handle
  when the process ends; add `windows_scan::scan_folder_in_use`, so an app, also after a restart,
  deletes a left folder only once no running scan holds it. A scan whose folder cannot be held does
  not start.
- Keep IPv4 discovery active alongside IPv6, validate service hosts and retry missed questions on
  the correct links. Bound route checks by the transfer deadline and retain independent diagnostics.
  A missing completed Linux feeder page blocks automatic glass fallback.
- Make the Windows Runtime ready through `windows-core`'s safe factory call, so the crate builds for 32-bit
  Windows again. A thread outside any apartment joins the process's multithreaded apartment; a caller's own
  apartment is kept.
- Report WIA's reason when Windows refuses to open a scanner. A device still finishing a cancelled job
  now fails as `Busy`, which a caller can retry, instead of `Other`.
- Wait out a busy or locked Windows scanner when it opens: `WindowsScanner::open_with_busy_wait` retries that
  refusal for up to 30 seconds by default, `with_open_busy_wait` sets the wait for the reopen of `prepare` and
  acquisition, and zero makes one attempt. Only the opening is retried, for WIA's busy and device-locked codes, and
  only while the open operation has not started or has ended; a warming-up scanner, a failed status read, the
  capability probes, configuration and submission are never retried, so no job is submitted twice. A busy refusal
  in those steps names the step it came from. `prepare_until` takes a cancel callback, and an exhausted wait
  returns the last busy refusal, never `Resting` or `Offline`.
- Report Windows' own error code beside the kind: `ScanError::windows_code` and `WindowsScan::windows_code`.
  Windows can report a failure as an unspecified error with nothing scanned.
- Add `SaneJob::acquire_in`, so an app chooses where `scanimage` writes its pages, as `WindowsJob::acquire_in`
  does on Windows.
- On Linux, name a scan folder the crate could not remove in the scan's warning or error, also when an automatic
  scan goes on to the glass. A driver still stopping, or a group member that outlives a kill, keeps the folder and the
  lease until no process of the group is left, and the warning says so; the folder stays until the scan has collected
  its pages. A clean scan or query stops any group member that outlives its driver. The folder is marked with its
  driver's group and the scanning process before the driver starts, and a scan whose folder cannot be marked does not
  start. Add
  `linux_scan::scan_folder_in_use`, so an app, also after a restart, deletes a left folder only once neither the
  instance that ran the scan nor any process of its driver group runs. Whether they run is asked with an empty signal,
  which reaches another user's processes even where `/proc` hides them: only "no such process" counts as ended. A folder
  written from another process namespace, such as another container, from another system sharing the directory, or before
  this system last started, is always in use. Add `linux_scan::scan_folder_from_another_boot`, which says whether a
  folder's marker names another boot ID than the current one. That alone does not free the folder: another system, or
  a container with its own boot ID such as systemd-nspawn gives each one, may still be scanning into it; only an app
  that knows neither uses the directory may delete such a folder after a restart. Add `linux_scan::take_unremoved_scan_folders`, which names each folder whose removal,
  left until its driver stopped, then failed, with the reason. It does not count the calling
  process, so an app also leaves alone the folders its own scans are still using.
- On Linux, a clean scan whose group leader is slow to exit keeps its lease and folder, so no cooldown follows it; a
  driver that exits successfully without a page has its group stopped; a page density of zero reports an unconfirmed
  resolution, not 0 dpi; a relative `SANE_CONFIG_DIR` still works while `scanimage` runs in the scan folder, as does
  a configuration in the app's working directory, which SANE searches by default, and a relative one that cannot be
  resolved there is refused before the scan starts; a size
  the driver does not read back no longer counts as covering the paper; a size, source or colour the device sets
  itself is read back too, and a change since it was listed that would crop the paper or scan another source or colour
  is refused when the job is prepared, as is a source, colour or sides the job sets that the driver does not keep;
  the scan then reports them as unconfirmed, with its source as the device's
  default, since they may still change before the scan; a note that a setting was not confirmed starts no rest of the
  device on its own; a driver that fails after saying the feeder is out of documents still reports that failure with
  the pages it kept, and with no page that failure is the scan's error, not an empty feeder an automatic scan would
  answer with the glass; a driver that had to be killed while it still ran, a scan ended by a panic included, leaves a
  check that the scanner is idle with the scan or its error (`SaneScan::check_before_retry`) and with the refusal of
  the device's next job, as its job on the scanner may still be open; a job holds its driver's own device name as
  well as a device ID given with `with_device_id`, so jobs prepared before and after that call exclude one another;
  a completed page that cannot be read no longer costs the pages completed after it; a feeder's own duplex switch
  is checked when the job is prepared, and leaves the scan's source unconfirmed; a PNG chunk length that would
  overflow a 32-bit address gives an unknown resolution, not a panic; and a scan folder path past the system limit
  is refused before the driver starts, counting the `.part` suffix a page's file has while it is written.
  `SaneScanner::open` and `SaneScanner::prepare` start a driver that opens the scanner, so they take the device's
  slot first: they return `Busy` while a job of the device runs in this process, and `CheckRequired` while one that
  may still be running waits for its check, as a settings change does on Windows. A rest alone does not refuse them.
  `SaneScanner::open_with_device_id` opens under a physical device ID, so opening is also refused beside another
  route's job on that device.
  A scan folder's marker is removed last, so a folder whose removal stops part-way still says whose it was.
  A driver that offers only one of `--x-resolution` and `--y-resolution` keeps its resolutions, and the pages' own
  density then says what the scan's resolution was. A source, colour or sides setting the driver reads back as
  inactive is reported as unconfirmed. A page is returned
  only when its chunks make a whole PNG file, checksums included; the image itself is not decoded.
- On Windows, the feeder's whole area is found with larger page sizes and both orientations; a fault while reading a
  scanner's settings or probing its resolutions or its cropping, such as the device being busy, is reported instead of
  "unsupported" when no setting survives; a page size and orientation
  are selected in whichever order the driver takes; a stop that ends in a Windows error, such as a jam, keeps that
  error's reason and code; the folder of pages a stop keeps lies inside the scan folder and is removed, or named,
  with it; a file the final list cannot name is read from the scan folder, when the job completed, and the list's
  failure keeps Windows'
  code; a page saved before a stop stays in the scan, in its place and with a warning, when the final list leaves it
  out; the file limit, when it falls among complete files created at one moment, keeps those up to it; a final list
  that names no file no longer costs the completed files still in the scan folder; a file known to be completed
  before a stop is read again after it also when later files were created at its moment; a kept file the driver still
  had open as the stop was asked for is read again once the job has stopped; a final list that names fewer files
  than Windows counted no longer costs the completed files still in the scan folder, which are kept in their places
  with a warning; a link put in a scan file's place is refused, not followed; a page saved before a stop keeps its
  place when the final list can be read only in part; a final list that fails with no page read gives its own
  kind of error; a scan whose kept pages rest on Windows' count of completed files alone, with no list naming them,
  says so in its warning; a page saved before a stop that the final list names is read again from its file, so
  bytes saved while the driver was still writing it are not returned, also when a later entry of the list cannot
  be read; such a page whose file is still there and cannot be read again is tried once more, then keeps its saved
  bytes and fails the list; a file the final list names that cannot be read no longer costs the other completed
  files still in the scan folder, and one that is gone leaves its place to no file the driver had not finished; a
  completed page that still cannot be read when a stopped scan returns is said in the warning; and a settings
  change is refused
  with `CheckRequired` while a job that may still be running waits for its check.
- Merged capabilities offer an automatic source only from one native driver that has both a glass and a feeder.
- eSCL replies are limited after decompression as well; the connection time is shared only by addresses that pass
  the route check, and checking an alternative, also one that passes, leaves a verified address at least half of
  it; a job the scanner reports cancelled keeps a feeder fault reported with it in its reason; a cancel the scanner
  reported keeps the reason of a document rejected with it; discovery keeps its HTTPS hostname routes when a host also
  has a link-local address, publishes route changes that arrive without a reply, also before an exchange that sent
  nothing is retried, gives a target whose name a URL host cannot hold, such as one with an underscore, its numeric
  routes, and reports `Unsupported` where the system cannot bind a socket to an interface; a timed read from a
  discovered scanner that a signal interrupts is tried again within the time left, not reported as unreachable; and
  a hostname route for one advertised address connects to that address, also when a lookup of the name would return
  only another of the host's addresses; the document size limit holds for the PDF an inspector returns as well; and
  discovery counts the services and hosts it remembers for each link, so one network's records cannot keep another
  network's scanners out; a scanner whose host name has a backslash in it, or is as long as DNS allows, is
  listed; and an eSCL scanner known to count pages whose count is larger than the documents received, with no PDF
  inspector to count their pages, returns its PDFs with a `warning` that the scan could not be confirmed complete.
- A Linux scanner driver that a signal ends while it scans, with no stop asked for or by another signal than the
  interrupt a stop sent, leaves the device waiting for its check (`check_before_retry`), as a driver killed here does.

### craft-scraft-format: a plugin's own values of driven parameters

- `Insert::own_params: BTreeMap<String, f32>`: the plugin's own values of parameters the host was driving when `state`
  was captured, so an app can return a parameter to what the user set once no automation lane drives it, also after
  reopening. This only stores the values: SoundCraft fills and applies them in its own change
  (storytold/soundcraft#2917). `Insert::set_state_bytes` clears them, since they belong to the state it replaces.
- It is skipped when empty, and sessions without it load and keep their previous required version. A nonempty map
  declares format version 6, preventing an older reader from silently dropping these user settings on save. Clearing
  the last map restores the previous content-driven minimum version.
- Breaking: `Insert` gains a public field, so struct literals and exhaustive patterns of it need the new field.
  Affected app: SoundCraft (the literal in `window_view`, `crates/ui-egui/src/panels/plugins.rs`). There is no additive
  form: the file is this struct's serde form.

### craft-behavior, craft-ui-canvas, craft-draw: a guide drawn across one board pulls only there

- `SnapTarget::pulls_within` limits where along its line a target pulls, also with `SnapTargets::reach_past_spans`. A
  guide drawn across one artboard sets it and leaves alone what lies outside that board.
- `Snap::apply_point` and `Snap::apply_at` snap a point, or a coordinate whose extent on the other axis is known, with
  that limit. The tools' `ToolContext::snap` and `snap_to`, the ruler's zero point, the gradient, connector and object
  handles, and the slice and artboard drags use them. Targets without the limit pull as before.

### craft-ui-contract, craft-ui-panels, craft-ui-patterns: a dock can mark drops with lines

- `DockConfig::drop_marks` picks how a dock marks where a dragged panel would land. `DropMarks::Regions`, the default,
  marks the area the panel takes, as before. `DropMarks::Lines` marks a line along the edge it docks at, as long as the
  column or row it makes, a frame around the group and a tint over its tab strip for a tab join, and nothing for a
  float. `DockDropTarget::marks` is the same choice for a target an app builds itself.
- `DropMark::Slot` is an area of which only a line is painted, or nothing. `DropMark::Tabs` is a group a payload joins:
  its frame, its tab strip and the place of the tab.
- The line of a tab dropped on the free room of a tab strip shows after the last tab, where the tab goes in. It used to
  show at the start of the strip.

### craft-draw: a transform box can read out its drags in whole pixels

- `BoxReadout`, set once at the app's root, picks how a `TransformBox` writes the readout beside the pointer. `Compact`
  shows whole pixels in pixel rulers, a move as an arrow and a distance along each axis, and a turn as the angle alone.
  The default, `Labelled`, reads as before.

### Image readers: an OpenEXR display window counts at its image's size, and AVIF skips an impossible crop

- `craft-image-codecs`: `Limits::max_alloc` counts an OpenEXR image that opens on its display window at its own channels
  and sample size. Before, every pixel of the window counted as 16 bytes, so a gray half-float image was refused at an
  eighth of the limit. `exr_stream` counts the two or four F32 channels of its bands. `exr_info`, `decode_exr_channels`
  and `decode_cryptomatte` do not use the display window's size and no longer refuse a file because of it.
- `probe_size` and the decoder skip the clean aperture (`clap`) of an AVIF file when it is smaller than one pixel on a
  side or ends half a pixel or more outside the image. The file opens uncropped, and its rotation and mirroring still
  apply. Before, an aperture outside the image was moved or cut to fit.
- `craft-design-lint`: `test-lint` has the new rule `image/copied-samples`. It reports `Image::from_u16`, `from_f16` and
  `from_f32` outside test code in `craft-image-codecs` and `craft-raster-codecs`, because they copy the samples that a
  decoder just filled. A `// image/copied-samples: allow(<reason>)` marker exempts a call.

### craft-heif: an impossible clean aperture opens the whole image

- `probe`, `decode`, `decode_ne_bytes` and `decode_thumbnail` skip a clean aperture (`clap`) that is smaller than one
  pixel on a side or reaches outside the image after it is rounded to whole pixels. The image opens uncropped, and its
  rotation and mirroring still apply. Before, `decode` returned `Error::Malformed`, and `probe` returned the size of the
  crop for an aperture that was only shifted outside the image. `craft-image-codecs` opens such HEIF files too.
- A photo whose `clap` has a zero denominator is still refused with `Error::Malformed`, as an AVIF file is. A thumbnail
  with such a box is still passed over.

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
