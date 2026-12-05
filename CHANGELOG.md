# Changelog

All crates share the workspace version. See [the versioning policy](docs/versioning.md).

## Unreleased

### craft-font-manager: the picker's Appearance filter

- `FontFilters::properties` (`FontProperties`, with `Grade`, `FontCase` and `FontFigures`) keeps the families that have
  every chosen property of weight, width, height, contrast, case and figures, and `FontPicker::properties(true)` offers
  a dropdown for each: under the toggle row in the `Toolbar` layout, and behind an Appearance chip after Font Technology
  in the `Chips` layout (turning the chip off clears the choices). Without the setting the picker is unchanged. Additive:
  `FontFilters` is `#[non_exhaustive]`. The outline properties are read synchronously, on the thread that lists, the
  first time a list needs them. The script filter reads the face at the index `Catalog::load` returns, so a face taken
  out of a suitcase file is read.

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

### craft-font-manager: font picker reads through host jobs

- The font picker reads the Appearance filter's outline properties and the script filter's coverage through the host's
  jobs and caches them per family, instead of on the thread that lists. While reads are pending, the open list shows
  and announces "Font information is loading." (new words `fontPicker.informationLoading` and `fontPicker.listReady`),
  and matching families appear as their reads finish. The script filter, which read coverage synchronously, now waits on
  its reads too, so a list narrowed by a script shows its rows a pass or more later and a test that reads rows right
  after opening must run the host's jobs first. The closed field's arrows and wheel wait for the complete filtered order
  before changing the family. The headless `family_rows` still reads synchronously. A family whose face cannot be read
  is cached as unreadable for the catalog generation. Each pass submits at most 64 new reads; on WebAssembly each picker
  runs at most one queued read per frame on the UI thread.

### craft-dwg

- Updated the DWG bridge to `acadrust` 0.6.9 from the storytold/acadrust fork, pinned to the
  unmodified upstream 0.6.9 revision. Adapted bridge conversions to preserve DWG compatibility,
  including table styles, proxy objects and text across DXF round trips.

### Windowless root

- Repinned egui at storytold/egui#91 (`399fc6e0`) and winit at `3fd7ae64`. `AppSpec::windowless_root` and
  `InstallSpec::windowless_root` run eframe's windowless root: it is never shown, every document window is a child,
  and the app ends with its last document window. See `docs/craft-framework.md` 2.2.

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

### craft-font-manager: closed-field stepping

- The font picker's closed field (its arrows and its wheel) queues its input and replays it in the next pass, for every
  picker, with or without filters. Each wheel gesture and each arrow is its own edit: an arrow, or a new gesture that
  arrives while a wheel gesture is open, commits that gesture (one pick for it), and the rest of the queue replays in the
  next frame. A host that changes the family or the host row before the replay drops the queued steps; a gesture that
  the device cancels drops its queued notches; a picker that becomes read-only or disabled drops its queued steps. A
  wheel step takes at most one pass over the stops, and a non-finite delta takes no step. The queue holds at most 64
  passes of input.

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
- `Mesh::map_material_uvs` and `Mesh::map_material_uvs_with` now return `Result<()>` instead of `()`,
  and callers must handle or propagate it; ignoring it is an `unused_must_use` warning. Before, they
  never failed: an invalid mesh, a material that shares triangles with another material or a map
  that returned a NaN UV was remapped anyway and could leave the mesh broken. Now they return
  `GeomError::Invalid` and leave the mesh unchanged when `Mesh::validate` fails, `m` is not a
  material of the mesh, a submesh starts or ends inside a triangle, another material also lists
  one of the material's triangles, the remap could push a vertex index past `u32`, or the map
  returns a non-finite UV. To migrate, add `?` (or handle the error) at each call; no crate in
  this repository outside mesh-ops calls either function.
- After a remap, the tangents of the material's vertices are computed again from the new UVs, so
  a map that turns or mirrors the UVs no longer leaves tangents along the old U axis. A map that
  leaves every UV as it was keeps the stored tangents, and other materials keep theirs. Where the
  new tangent frames differ between the corners of one vertex (a mirrored UV, for example), the
  vertex is split and the copy is appended to the mesh, so the vertex count can grow
  by more than the shared vertices the remap already duplicated. Callers that keep per-vertex
  data beside the mesh must expect appended vertices and re-indexed triangles of the material.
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
