# Changelog

All crates share the workspace version. See [the versioning policy](docs/versioning.md).

## Unreleased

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

### craft-dwg

- Updated the DWG bridge to `acadrust` 0.6.9 from the storytold/acadrust fork, pinned to the
  unmodified upstream 0.6.9 revision. Adapted bridge conversions to preserve DWG compatibility,
  including table styles, proxy objects and text across DXF round trips.

### Windowless root

- Repinned egui at storytold/egui#91 (`399fc6e0`) and winit at `3fd7ae64`. `AppSpec::windowless_root` and
  `InstallSpec::windowless_root` run eframe's windowless root: it is never shown, every document window is a child,
  and the app ends with its last document window. See `docs/craft-framework.md` 2.2.

### craft-usd writer: animation, transforms, references, payloads and variant sets

- `UsdValue` gains `Bool`, `Float`, `Vec3d`, `Quatf` (real part first) and `Matrix4d` (rows), and
  `UsdAttr::with_samples` writes an attribute's `timeSamples`, to `.usda` and `.usdc`.
  `UsdLayer` can carry `startTimeCode`, `endTimeCode` and `timeCodesPerSecond`.
- `UsdPrim` gains a `specifier` (`UsdPrim::over`), `references` and `payloads` (`UsdArc`) and
  `variant_sets` (`UsdVariantSet`, `UsdVariant`), written to `.usda` and `.usdc` (references and
  payload list ops, variant set names and selections, variant set and variant specs). Both formats
  were checked by opening the written files with another USD reader: the composed stage, the
  selected variant's opinions and every time sample read back as written.
- Fix: reading a `.usdc` layer with a reference or payload to another layer's default prim no
  longer fails with "path index out of range" (that empty path has an index the path table does
  not store).
- Readers keep the time samples: `Prop::samples` holds `(time code, value)` in file order.
  Value-block samples (`None`) are dropped.
  `Prop::value` is unchanged (the default, else the first sample).
- Source-compatible for code that builds these types with their constructors; code that matches
  `UsdValue` exhaustively or builds `UsdPrim`, `UsdAttr`, `UsdLayer` or `Prop` by struct
  literal needs the new variants and fields.

### StencilCraft document model

- Geometry is stored once in `Document.shapes`. Organizational layers reference shape IDs
  through `Layer.members`, and the independent, ordered `Document.operations` hold production
  passes with their own `OperationSettings` and shape memberships. Guide operations are non-output.
- The native header now uses format version 2. This pre-release format supersedes the earlier
  schema: readers reject version 1 and other unsupported versions. Builds predating this change
  cannot open version 2 files.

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
