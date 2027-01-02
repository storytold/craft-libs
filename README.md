Craft App Libraries
===================

<a href="https://sonarcloud.io/project/overview?id=storytold_craft-libs"><img alt="Scanned by SonarCloud" src="https://img.shields.io/badge/Scanned_by-SonarCloud-4b9fd5?style=flat-square&logo=sonarqubecloud&logoColor=white"></a>
<a href="https://coderabbit.ai"><img alt="Reviewed by CodeRabbit" src="https://img.shields.io/coderabbit/prs/github/storytold/craft-libs?style=flat-square&label=Reviewed%20by%20CodeRabbit&logo=coderabbit"></a>

This repo contains libraries used by the various Craft Apps. It's a Rust monorepo workspace, and the libraries can be included by any Craft Apps that need them.

In the future this may grow to include non-Rust library code.

If any libraries grow beyond Craft App usage, eg. RAW format support, they may be promoted out and into their own libraries for the broader ecosystem to take advantage of.


> **Release status (2026-12-22):** the workspace uses version `0.1.0` and
> contains 278 crate manifests. The planned release tag `v0.1.0` is not yet
> published. Existing apps can use a reviewed immutable commit for their
> dependencies. The tag example below describes the intended release format;
> follow [versioning](docs/versioning.md) for current pin guidance.
> [Issue #2084](https://github.com/storytold/craft-libs/issues/2084) and
> [PR #3262](https://github.com/storytold/craft-libs/pull/3262) track the
> remaining installation example correction.

## Layout

A Cargo workspace (edition 2024, resolver 3). Each library is a crate under `crates/<name>`, named
`craft-<name>`, with `version`, `edition`, `license` and `repository` inherited from the workspace
(`license.workspace = true`, and so on) and `[lints] workspace = true`. A crate that another
member depends on is registered in `[workspace.dependencies]` in the root `Cargo.toml`.

## Use a released version

The first coordinated release is **[v0.1.0](https://github.com/storytold/craft-libs/releases/tag/v0.1.0)**.
It gives consumers a fixed baseline while development continues on `main`. All five crates
share this version. They require Rust 1.95 or later; the UI integrations use egui 0.36.

Add only the crates you need, using the same tag for every craft-libs dependency:

```toml
[dependencies]
craft-ui = { git = "https://github.com/storytold/craft-libs", tag = "v0.1.0" }
craft-settings = { git = "https://github.com/storytold/craft-libs", tag = "v0.1.0" }
# Optional, for egui close handling and the macOS application menu:
craft-quit = { git = "https://github.com/storytold/craft-libs", tag = "v0.1.0", features = ["menu"] }
```

`craft-atomic` and `craft-print` use the same dependency syntax. Enable `craft-ui`'s
`serde` feature if you need to serialize its docking layout. These are Git releases;
crates.io publication is deferred.

Release tags are never moved or reused. For a commit pin, resolve the tag with
`git ls-remote https://github.com/storytold/craft-libs 'refs/tags/v0.1.0^{}'` and replace
`tag = "v0.1.0"` with `rev = "<full commit SHA>"` on every craft-libs dependency.
Use either `tag` or `rev`, not both. An existing commit pin keeps working; switching to this
release may require adapting to changes since that commit.

Commit your application's `Cargo.lock` and build with `cargo build --locked` for reproducible
Rust dependency resolution. A Git pin fixes craft-libs source, not every transitive dependency.
A library's own lockfile does not constrain its downstream consumers. Upgrade deliberately:
read the release notes, update all craft-libs pins together, refresh the lockfile with
`cargo check`, and run your application's tests and affected workflows before committing.

See the [release notes](CHANGELOG.md) for included functionality and known limits, and the
[versioning policy](docs/versioning.md) for compatibility guarantees and release checks.

## Libraries

- [`craft-platform`](crates/platform/README.md): optional native dialog lifecycle, Linux/BSD desktop appearance observation and browser download ownership; application policy stays in the apps.
- [`craft-aep`](crates/aep/README.md): After Effects projects: the `.aep` (RIFX) and `.aepx`
  container as a lossless chunk tree that writes back byte for byte, and a typed, read-only view
  of compositions, layers, properties, keyframes, effects, masks, shapes, text and footage.
  Clean room, from EffectCraft. Mapping onto an app's document stays in the app.

- [`craft-agent`](crates/agent/README.md): the in-app agent window: the person's own Claude Code, Codex or OpenCode run against an app's tools over a token-guarded loopback MCP endpoint, every call confined to the agent folders, and with `ui` the chat panel. From FigCraft.
- [`craft-ai`](crates/ai/README.md) *(spec)*: AI provider abstraction — BYO API keys (OpenAI-compatible) and one-click curated local models with capability probing, resumable checksummed downloads, and document segmentation that protects markup while translating prose;
- [`craft-ai-core`](crates/ai-core/README.md): the data model and contract for AI in the Craft Apps (connections, models, tools, requests, jobs, consent, history, route spec). Pure, no I/O, wasm-safe. Contract in [docs/ai-shared-layer.md](docs/ai-shared-layer.md).
- [`craft-pe`](crates/pe/src/lib.rs): PE/COFF headers (`.exe`, `.dll`, `.sys`, `.efi`) from untrusted bytes, from Craft Anything: the COFF header, PE32/PE32+ optional header with its data directories bounded by the header's real size, the section table, RVA-to-file mapping and the decoded Rich header.
- [`craft-pdf`](crates/pdf/README.md): independently optional PDF parsing, interpretation, rasterization and guarded authoring. Apps retain layout, fonts, editing and export policy; writer-only consumers do not enable the shared reader.
- [`craft-pdn`](crates/pdn/README.md): Paint.NET documents (`.pdn`, PDN3), read: the layer list, blend modes and chunked gzip pixel blocks, with a data-only MS-NRBF (.NET binary serialization) reader. From PhotoCraft.
- [`craft-aaf`](crates/aaf/README.md): clean-room AAF (Edit Protocol, structured storage) and OMF Interchange 2.0 (Bento) readers and writers over one mob-style composition model with exact times, clip gain, markers, nested compositions and embedded PCM essence. From FilmCraft.
- [`craft-avid-media-composer`](crates/avid-media-composer/README.md): read-only reader for Media Composer bins (`.avb`): object indexing and decoding of the supported identity, attribute, descriptor, location, timeline and effect objects, with unknown objects kept raw. From FilmCraft.
- [`craft-prproj`](crates/prproj/README.md): reader for Premiere project files (`.prproj`), derived from an MIT-licensed parser, gzip or plain XML, into an app-free document: bins and project items, sequences, tracks, clips with exact ticks, links, transitions, markers, captions and the clip controls it understands (Motion, intrinsic audio, Lumetri scalars); `import` maps it onto craft-timeline's shared interchange project. Bounded against hostile input. From FilmCraft.
- [`craft-assuan`](crates/assuan/README.md): the Assuan protocol and gpg-agent's operations (key lookup, signing a digest, decrypting a session key) over any `Read + Write` stream, with a bounded canonical S-expression reader. No sockets; everything the agent sends is capped.
- [`craft-affinity`](crates/affinity/README.md): bounded reader for native Affinity documents (`.af`, `.afdesign`, `.afphoto`, `.afpub`): archive, object stream and a neutral document model with layers, artboards, vectors, text, tables, images and masks. Read only; mapping onto an app's document stays in the app.

- [`craft-automation`](crates/automation/README.md): drive a running app from tests, agents and the CLI: control channel, screenshot queue, frame profiler and trace (native only); recorded actions, their playback and the Actions panel (every target).
- [`craft-atomic`](crates/atomic/README.md): Crash-safe atomic file writing and replacement with same-directory staging, directory fsync, Apple `F_FULLFSYNC` fallback, transient lock backoff, and fault injection for the Craft suite.
- [`craft-barcode`](crates/barcode/README.md): Code 128 and QR Code symbols made from text, as dark bars or modules on a grid with the quiet zone included, for an app to draw at its own size. QR Code symbols are built by `qrcodegen`.
- [`craft-xtask`](crates/xtask/README.md): a library for the apps' `cargo xtask` binaries: the gate's step runner (steps in order, stop at the first failure, the ok, FAIL and skip summary, workspace tests that exclude the running xtask package), the asset attribution check, an optional slot lock held across processes, an optional per-step JSON report, and PNG images packed into `.ico` and `.icns` files. Each app keeps its step list and its own policy. Planned for DesignCraft and LightCraft; icon packing for DeckCraft, CADCraft, craft-launcher and MaterialCraft.
- [`craft-captions`](crates/captions/README.md): caption and subtitle files behind one neutral
  model (cues with exact tick times): SubRip, WebVTT, Scenarist SCC, MacCaption MCC, EBU STL and
  TTML / IMSC1 / DFXP readers and writers, and CEA-608 / CEA-708 byte-pair coding. Carved from
  FilmCraft.
- [`craft-asr`](crates/asr/README.md): speech recognition behind one streaming protocol
  (`start` / `feed` / `finish` / `poll`, partial and final segments), bounded microphone audio
  resampled to 16 kHz mono, the Whisper model manifest with size and SHA-256 verification, and a
  consent-gated download loop. Optional `candle` feature for CPU Whisper inference. Carved from
  DeckCraft's live subtitles; caption layout, capture devices and slide-show timing stay with the
  app.
- [`craft-cdr`](crates/cdr/README.md): bounded reader and writer of `.cdr` drawings: versions 1 to
  27 and `.cmx` files read into one drawing model (pages, layers, groups, shapes, fills and
  outlines), and version 15 `.cdr` files written.
- [`craft-cfb`](crates/cfb/README.md): clean-room Compound File Binary ([MS-CFB], OLE structured
  storage) reader and writer: the container of legacy Office files, Outlook messages, encrypted
  OOXML packages and AAF. Bounded on hostile input; what the streams hold stays with each format.
- [`craft-dav`](crates/dav/README.md): WebDAV multistatus documents (RFC 4918) with the CalDAV and
  CardDAV namespaces, from MailCraft: read fail-closed into a bounded `craft-xml` tree with fixed
  prefixes, and the successful properties of each response. No I/O.
- [`craft-browse`](crates/browse/README.md): browsing: standard folders, volumes and lazy folder
  listings, linked-file statuses kept current, file thumbnails decoded by the app in jobs, and
  (`ui` feature) the tile grid, media bin, places tree, compare tile, links list and relink dialog.
- [`craft-cms`](crates/cms/README.md): pure-Rust ICC v2/v4 colour management: profile parsing
  and writing, transforms, rendering intents, black point compensation, soft proofing, gamut
  checks, 3D LUTs and built-in profiles (sRGB, Display P3, synthetic coated CMYK and others).
- [`craft-crs`](crates/crs/README.md): Adobe Camera Raw settings (the `crs:` namespace of an XMP packet or `.xmp` sidecar, read through craft-metadata): the settings by name, numbers, tone curve points, local corrections and the crop, read and written. From PhotoCraft.
- [`craft-codepage`](crates/codepage/README.md): legacy 8-bit code pages, one table each: the single-byte Windows pages, Mac OS Roman and fifteen DOS pages, keyed by Windows code page number, with the RTF/Word font charsets. craft-rtf, craft-dxf and craft-mime decode through it.
- [`craft-fill-blend`](crates/fill-blend/README.md): partial Fill transfers on premultiplied pixels, with integer-depth and HDR behavior, independent of a compositor's layer buffers and styles.
- [`craft-color-ui`](crates/color-ui/README.md): colour picker, wells, swatch tables, ramps and the hex
  field; the Color Picker dialog, droppers, eyedropper, samplers, screen picker, Color and Swatches
  panels (`ui` feature); swatch files, the display transform and harmonies.
- [`craft-crw`](crates/crw/README.md): clean-room Canon CRW (CIFF) raw decoder, from LightCraft:
  the heap container, the entropy coding derived by black-box analysis (frozen code tables), sensor
  black and white levels and as-shot white balance. The complete derivation record (plan, sources
  log, scripts, verification) is in `crates/crw/clean-room/`. Colour stays in each app.
- [`craft-csv`](crates/csv/README.md): delimited text (CSV, TSV) and SYLK: encoding detection (UTF-8, UTF-16, Windows-1252 or Windows-1256), delimiter sniffing, a record parser with a cap on fields per record, field quoting for writers, and a SYLK (`.slk`) reader with R1C1 formulas rewritten to A1.
- [`craft-cutout`](crates/cutout/README.md): an image as flat sheets of cut paper: tone bands traced
  into regions with shared, simplified, anti-aliased outlines. From PhotoCraft.
- [`craft-dds`](crates/dds/README.md): DirectDraw Surface (DDS) textures, read and written: the
  top mip level of uncompressed, BC1 to BC3 (DXT1/3/5) and BC4/BC5 (grayscale data and normal
  maps) textures, legacy and DX10 headers, and our own block encoder with optional mip chains. No dependencies (rayon behind `parallel`), so an
  app that only exports textures needn't take the whole `craft-image-codecs` codec set and its
  licences; `craft-image-codecs` reads and writes DDS through it.
- [`craft-dialogs`](crates/dialogs/README.md): native file and message dialogs that never block
  the event loop: queued requests shown at the end of the frame and answered on a later frame,
  free-standing Open and Folder panels and Save sheets on macOS, case-insensitive filters. What
  to do with the answer stays in each app.
- [`craft-doc`](crates/doc/README.md): reads PhotoCraft `.pcraft`, VectorCraft `.vectorcraft`
  and EffectCraft `.ecproj` documents without the apps: the kind and version, the previews and
  PDF they carry, and their pages and layers. Rendering and editing stay in each app.
- [`craft-doc-binary`](crates/doc-binary/README.md): the Word 97-2003 binary format (`.doc`, [MS-DOC]) read into
  `craft-wordmodel`, with XOR, RC4 and RC4 CryptoAPI password protection. WordCraft's reader, on `craft-cfb`.
- [`craft-docpath`](crates/docpath/src/lib.rs): decides whether a path or `file:` URL stored in a
  document may be opened. Paths stored in documents are followed only when they are local or on the
  document's own network share; other network paths, device paths and non-file URLs are refused.
  `links` keeps a document's linked files: their status, the identity check, folder remaps and
  folder searches.
- [`craft-dpx`](crates/dpx/src/lib.rs): DPX (SMPTE ST 268) and Kodak Cineon frames, from PhotoCraft,
  FilmCraft and EffectCraft: header fields and code values at 8, 10, 12 and 16 bits in both byte
  orders, filled and packed, RGB, RGBA, ABGR, luma and Y'CbCr descriptors, and a writer for both
  formats. Bounded on hostile input. Colour conversion and orientation stay in each app.
- [`craft-drawingml`](crates/drawingml/README.md): the DrawingML that PPTX, DOCX and XLSX share:
  EMU units and `a:xfrm`, colours with theme slots and colour transforms, preset shape outlines
  (`a:prstGeom`), custom geometry with guide formulas (`a:custGeom`) and preset text warps
  (`a:prstTxWarp`). From DeckCraft. Takes `craft-xml` trees; packages stay with each format.
- [`craft-ease`](crates/ease/README.md): easing curves, keyed tracks, constant-speed motion paths
  and damped springs for animation: named eases, CSS `cubic-bezier()`, speed and influence,
  editable custom and sampled curves, hold keys and a spring stepped by its exact solution.
  From AniCraft and EffectCraft. No dependencies without the optional `serde` feature.
- [`craft-elf`](crates/elf/src/lib.rs): ELF program headers and dynamic section entries from untrusted bytes, from Craft Anything: 32- or 64-bit in either byte order, bounded counts and overflow-checked offsets, virtual-address-to-file mapping through `PT_LOAD`, and segment, permission and dynamic tag names.
- [`craft-eps`](crates/eps/README.md): Encapsulated PostScript files as a container: the binary
  preview header (read and write), the DSC header comments and bounding boxes (also `(atend)`),
  the EPSI preview bitmap, ASCII85 data, and telling EPS, PostScript and Illustrator files
  (PostScript- or PDF-based) apart. No PostScript interpreter.
- [`craft-docx`](crates/docx/README.md): DOCX (WordprocessingML) read and written on `craft-wordmodel`, with
  Word XML (Flat OPC) and Word 2003 XML, password-protected packages and Restrict Editing hashes.
  WordCraft's DOCX crate on `craft-opc`, `craft-xml` and `craft-offcrypto`.
- [`craft-draw`](crates/draw/README.md): vector and shape tools; the gradient editor and
  on-canvas gradient overlay, the pen and path overlays, the crop frame and perspective crop, and the
  free transform box and fields (`ui` feature).
- [`craft-dxf`](crates/dxf/src/lib.rs): DXF tag reader and writer, from CADCraft: ASCII and
  binary DXF as (group code, value) tags, split into sections and entities, with pre-2007 code
  pages and version detection, and written back; and `model`, the drawing above the tags (header
  variables, tables, blocks, layouts, entities) and its writer (R12 to 2018), merged from CADCraft's and VectorCraft's readers;
  and `acis`, a REGION's solid-modeler data (SAT text or SAB binary) read as a filled outline, from VectorCraft;
  and `parts`, a large file read from any source that can seek, in batches of blocks and entities. Bounded
  on hostile input. Mapping the model onto a document stays in each app.
- [`craft-deckcraft-format`](crates/deckcraft-format/README.md): the DeckCraft `.deckcraft` package:
  identity and sniffing, the `presentation.json` envelope with the presentation as a type
  parameter, NaN-safe JSON and the reader for older files with `null` numbers, member names and
  compression, and bounded, budgeted member reads. The presentation model and its mapping stay in DeckCraft.
- [`craft-dwg`](crates/dwg/README.md): bounded byte-level DWG↔DXF conversion with diagnostics,
  capped output and an optional child-process worker, and the DXF of a large DWG written out as it
  is made; the `acadrust` dependency remains isolated
  behind bytes and is unavailable on wasm32 and FreeBSD/aarch64.
- [`craft-ecproj-format`](crates/ecproj-format/README.md): the envelope of EffectCraft `.ecproj`
  project files: `savedBy`, the schema version and its check, and the file object with the
  project and its saved view as type parameters. The project model stays in EffectCraft.
- [`craft-fig`](crates/fig/README.md): clean-room reader and writer for the `.fig` container
  (Figma Design and FigJam local copies): the ZIP archive, the chunked canvas with its kiwi schema
  and message, images, and the vector network and geometry blobs. Bounded on hostile input.
  Carved from FigCraft.
- [`craft-epub`](crates/epub/README.md): EPUB packages: the OCF ZIP container, the package document (metadata, manifest, spine) and the navigation document, written as EPUB 3 (reflowable and fixed layout) and read (EPUB 2 and 3) with bounded entry sizes. Content documents are the caller's.
- [`craft-figma-rest`](crates/figma-rest/README.md): typed model of the Figma REST API file JSON
  (document tree, paints, effects, text styles, layout, component metadata), read and written with
  serde without losing fields it has no name for. The neutral model the `.fig` and `.sketch`
  readers map onto, with their extensions documented.
- [`craft-ews`](crates/ews/README.md): the SOAP layer of Exchange Web Services, from MailCraft, without
  sockets: the request envelope and an escaping element builder, and the answer envelope, faults
  and response messages with their codes, read with `craft-xml`. The operations and everything
  over HTTP stay in each app.
- [`craft-exr`](crates/exr/src/lib.rs): OpenEXR pieces shared by PhotoCraft and EffectCraft: layer
  and channel names, the channels that make a colour picture, and Cryptomatte IDs, metadata keys,
  manifests and rank channels. The optional `decode` feature adds bounded part listing, flat
  decoding (scan lines, tiles, every compression of the `exr` crate) and writing; `parallel` adds
  decompression on a thread pool.
- [`craft-flags`](crates/flags/README.md): Feature flags shared by the Craft apps and the ArtCraft Launcher: one per-user `ArtCraft/flags.toml`, a `CRAFT_FLAGS` override, every flag off by default (`AI-MCP`, `AI-MODELS`).
- [`craft-flow`](crates/flow/README.md): the flow model every text format maps to (paragraphs with a kind, lists and formatted spans; tables; pictures, fields, notes, equations), converted to and from a craft-wordmodel `Document`.
- [`craft-imaging`](crates/imaging/README.md): raster image editing; the scope counting (every
  target) and, with the `ui` feature, the warp grid, the levels editor, the Channels panel and the
  scope panel with its clipping overlay.
- [`craft-font-catalog`](crates/font-catalog/README.md): the installed fonts on every platform
  (font folders, fontconfig and Flatpak host folders, CoreText, DirectWrite, the font store),
  lookup by family, style, localized, legacy, full and PostScript names, family loads shared
  between threads, and rescans when fonts are installed or removed.
- [`craft-font-info`](crates/font-info/README.md): what a font face offers for fine typography:
  variation axes and named instances by the font's own names, and every OpenType feature with
  its stylistic-set or character-variant name and the characters it changes.
- [`craft-font-instructions`](crates/font-instructions/src/lib.rs): glyph outlines in font units,
  with the TrueType instructions run for the older fonts whose strokes they move into place.
- [`craft-font-manager`](crates/font-manager/README.md): Craft Font Manager as a library: search
  and filters over the Google Fonts index, installed fonts by family, the font store interface,
  and (`ui` feature) `FontsPanel`, the whole interface as one panel for the launcher's Fonts tab
  and the standalone app.
- [`craft-font-marks`](crates/font-marks/README.md): the user's font library data, read only:
  collections, tags, favorites and library folders, re-read on `refresh` when the file has changed,
  and matched by face identity to the installed fonts of `craft-font-catalog`.
- [`craft-font-os-fontconfig`](crates/font-os-fontconfig/src/lib.rs): the fontconfig calls
  `craft-font-catalog` needs on Linux and FreeBSD to list the files of every installed font in one
  pass, behind a safe API.
- [`craft-font-os-windows`](crates/font-os-windows/src/lib.rs): the Win32 calls `craft-font-store`
  needs on Windows to make a font available to every app of the user (the per-user font
  registry, `AddFontResourceW`, `WM_FONTCHANGE`), and the ones `craft-font-catalog` needs to hear
  that the session's fonts changed, behind a safe API.
- [`craft-font-store`](crates/font-store/README.md): the suite's font store: the pinned Google
  Fonts and Noto indexes plus indexes the user adds (never curated), exact lookup by family and
  style or PostScript name, and installs from each source's URLs (jsDelivr, then raw GitHub)
  checked by size, sha256 and parsing, with the licence, a manifest, and removal. Off until the
  user turns downloading on; agents can't.
- [`craft-fonts-build`](crates/fonts-build/README.md): embeds the optional craft-fonts faces
  from an app's `build.rs` (`CRAFT_FONTS_DIR`, `CRAFT_FONTS_REQUIRED`, script filters) as a table
  of `EmbeddedFace`s. No dependencies; the app picks the faces.
- [`craft-gainmap`](crates/gainmap/README.md): HDR gain maps, from LightCraft: the ISO 21496-1
  metadata and Adobe `hdrgm` XMP (read and write), measuring a gain map from SDR and HDR
  renditions, applying one, and Apple's legacy maps. Encoding and the container stay in each app.
- [`craft-gcode`](crates/gcode/src/lib.rs): Grbl-style G-code writer: polylines in
  millimetres to `G0`/`G1` moves with laser power and feed, for cutting lasers and plotters, as a
  commented file or as bare lines for streaming. Its `grbl` module has the real-time command bytes
  and the status and acknowledgement parsers.
- [`craft-geom`](crates/geom/README.md): the 2D vector drawing kernel (RFC-0030), carved from
  VectorCraft: the anchor-based editable path model (`PathData`, whose serde form is a published
  format with a frozen wire shape and a hostile-input anchor budget), shape generators, hit
  testing, live corners, shape recognition and snapping math, all over kurbo. No UI, no I/O, no
  app types.
- [`craft-pathops`](crates/pathops/README.md): path algebra on `craft-geom`'s `PathData`:
  curve-preserving booleans over linesweeper (no polygon flattening), Pathfinder operations,
  Shape Builder regions, Live Paint planar maps, offset path, outline stroke and simplify, with
  explicit refusal (`try_` variants) of non-finite, degenerate or over-budget input.
- [`craft-trace`](crates/trace/README.md): Image Trace, raster to `craft_geom::PathData`: palette
  quantisation, noise removal, boundary following with sub-pixel edges, and Bézier fitting that
  puts corners back and recognises lines and circles; centre-line stroke tracing and abutting or
  overlapping colour layers included. Clean room, from the published ideas (the potrace paper,
  classic quantisation).
- [`craft-gif`](crates/gif/src/lib.rs): GIF block reader, from PhotoCraft: the logical screen,
  every frame's position, delay, disposal and transparent colour, the loop count and the first
  frame's colour table, without decompressing pixels. Tells an animation from a still and whether
  a file can hold the picture it declares before a decoder runs.
- [`craft-gpu-yuv`](crates/gpu-yuv/README.md): the `craft.yuv` GPU provider. It converts RGBA to
  NV12, P010 and I420, scaled to the output size, in BT.601, BT.709 and BT.2020 at limited or full
  range, through the `craft-gpu` job registry on the null context or on a device. Each output texel
  averages the part of the source it covers. The crate also has the render passes for a caller's
  own encoder, read-back layouts with unpacking to a packed frame, and the same conversion on the
  CPU. Encoders and scopes stay in each app.
- [`craft-gpu-device`](crates/gpu-device/README.md): choosing and opening a wgpu device: Auto,
  low power, a named adapter that survives a reordered list and a driver update, or software;
  corrections for drivers that crash; the next adapter and then a software one when a device fails
  to open; a capability report; device-loss and error recording without panics; and what to reopen
  after a loss. Settings pages and the window stay in each app.
- [`craft-gridcraft-format`](crates/gridcraft-format/README.md): GridCraft's native JSON workbook
  (`.json`, `.scjson`): the extensions, the reader, the pretty writer, and newer entries kept
  unread and written back into a list. The workbook model and what follows a read stay in GridCraft.
- [`craft-guard`](crates/guard/README.md): keeps a program's memory, time and child processes within limits:
  a budget for the memory of a job, worker processes that are measured and ended when they go over a limit,
  and the free space of a disk. Native only.
- [`craft-hdr`](crates/hdr/src/lib.rs): Radiance HDR (RGBE) picture reader, from FilmCraft: flat,
  old and new run-length scan lines and all eight axis orders, to linear float RGB. Scan lines are
  validated before the picture is allocated.
- [`craft-heif`](crates/heif/README.md): optional HEIF/HEIC still-image decoder, from LightCraft:
  heic-rs reads the container and HEVC pictures, and this crate converts to 16-bit RGB to match
  libheif (VUI range and matrix, chroma upsampling, `imir`, ICC on grid tiles). Also orientation,
  alpha, EXIF/XMP and thumbnails. It never panics, and apps put it behind a non-default feature.
- [`craft-html`](crates/html/README.md): the bottom layer of reading and writing HTML: a tolerant tokenizer (text, start tags, end tags; elements to drop or to read as raw text are options), character references with the legacy names browsers accept without `;`, escaping, and the character set a page declares. With the `flow` feature, HTML documents read into and written from the craft-flow model.
- [`craft-hwp`](crates/hwp/README.md): HWP 5.0, the binary format of Hancom Hangul documents (a
  compound file of record streams), read into `craft-wordmodel`. The records are rebuilt as OWPML
  and read through `craft-hwpx`, so both formats read the same way. WordCraft's reader, on
  `craft-cfb`.
- [`craft-hwpx`](crates/hwpx/README.md): HWPX, the XML format of Hancom Hangul documents (OWPML,
  KS X 6101), read into `craft-wordmodel` and written: edits saved back into the file read (only
  what changed rewritten), or a new package. WordCraft's reader and writer, on `craft-zip` and
  `craft-xml`.
- [`craft-i18n`](crates/i18n/README.md): translations over the embedded craft-i18n catalogs:
  lookup with fallback (`pt-br` → `pt` → English), plurals, language names, the system locale and
  a pseudo locale. The catalogs stay a fully optional build input; apps keep `tl!` and their
  language setting.
- [`craft-i18n-build`](crates/i18n-build/README.md): embeds the optional craft-i18n catalogs
  from an app's `build.rs` (`CRAFT_I18N_DIR`, `CRAFT_I18N_REQUIRED`) as the table `craft-i18n`
  reads, with each regional locale's parent and the app's own catalogs merged in. No
  dependencies.
- [`craft-raw`](crates/raw/README.md): camera raw files, the file-format layer, from LightCraft with
  what PhotoCraft's and FilmCraft's readers added: container parsing and decompression to a neutral
  raw image (samples, CFA, black and white levels, active area, crop, orientation, colour tags,
  opcode lists, embedded previews), one Cargo feature per format. DNG reading and writing,
  Hasselblad 3FR/FFF, Minolta MRW, Epson ERF, Mamiya MEF, Kodak DCS, Pentax PEF, Samsung SRW, Canon CR2, Nikon NEF/NRW, Panasonic RW2, Fujifilm RAF, Olympus ORF (uncompressed), Sony ARW, Canon CR3 and Canon CRW (through
  `craft-crw`) so far; demosaicing and everything after stay with the develop
  pipeline.
- [`craft-render-parity`](crates/render-parity/README.md): test support for the shared develop
  pipeline (#587): how far two renders of the same photo are apart (per-channel error, CIEDE2000,
  the worst pixel) and whether that is within a stated tolerance.
- [`craft-tga`](crates/tga/src/lib.rs): Truevision Targa, from FilmCraft (reader) and PhotoCraft
  (writer): true-colour, grayscale and colour-mapped pictures, raw or run-length encoded, any
  origin, to RGBA8, and a run-length writer whose packets end with their scan line. Bounded on
  hostile input.
- [`craft-idml`](crates/idml/README.md): IDML (InDesign Markup Language) packages: the ZIP container read with bounded part sizes and lenient part names, `designmap.xml` with its includes in place, the `<Properties>` form on craft-xml elements, value codecs and the package writer; and InDesign Tagged Text, read and written.
- [`craft-ical`](crates/ical/README.md): iCalendar (RFC 5545) building blocks, from MailCraft: content
  lines, DATE/DATE-TIME values, durations, TEXT escaping, the common subset of recurrence rules,
  and `VTIMEZONE` definitions read and written. No time-zone database; what events and to-dos
  mean stays in each app. Bounded and panic-free on hostile input.
- [`craft-stream-codecs`](crates/stream-codecs/README.md): byte-stream and bi-level image codecs that
  PDF, PostScript and TIFF share: LZW, ASCII85, ASCIIHex, RunLength, TIFF and PNG predictors,
  CCITT Group 3 and 4 decoding and Group 4 encoding, JBIG2 decoding and lossless encoding. Every
  decoder is bounded and returns its partial output on damage. From PdfCraft; a PDF filter chain
  is built on it in `craft-pdf`.
- [`craft-time`](crates/time/README.md): exact rational ticks and SMPTE time across media, with a `soundcraft` compatibility module retaining SoundCraft's sample-index timebase, tempo maps, grids and session serialization semantics.
- [`craft-scraft-format`](crates/scraft-format/README.md): SoundCraft's typed `.scraft` session schema, versioned reader/writer, hostile-input validation, and `.scraftz` bundle reader/writer. Engine and UI mapping stays in SoundCraft.
- [`craft-tiff`](crates/tiff/README.md): TIFF and BigTIFF IFD reader and writer, from LightCraft:
  every field type, the IFD chain, SubIFDs and Exif/GPS/Interop pointer IFDs, maker-note IFDs
  (Canon, Nikon, Sony, Fujifilm, Olympus, Panasonic, Pentax), strip and tile layout. Bounded and
  panic-free on hostile input. Pixel decompression stays with the callers.
- [`craft-metafile`](crates/metafile/README.md): Windows metafiles, from DeckCraft, WordCraft and
  VectorCraft: a WMF, EMF and EMF+ reader into a neutral picture (paths with line styles, pattern
  fills, bitmaps, text, clip regions and clip paths) and, behind `write`, EMF and WMF writers.
  Bounded and panic-free on hostile input. Mapping the picture onto a document stays in each app.
- [`craft-psd`](crates/psd/README.md): Adobe Photoshop PSD and PSB reader and writer, from
  PhotoCraft: a lossless format-level model (layers, masks, tagged blocks, image resources,
  descriptors, all four compressions, lazy reading from a file) that writes an unmodified file
  back byte for byte, a builder for new files, and the Photoshop resource files that share its
  primitives (`.abr`, `.asl`, `.aco`, `.act`, `.ase`, `.grd`, `.pat`, `.atn`, `.csh`, `.shc`) and
  the Photoshop blocks of a layered TIFF. Bounded and panic-free on hostile input. Compositing
  and the mapping onto a document stay in each app.
- [`craft-ipc`](crates/ipc/README.md): Craft apps talking on one machine: per-user local sockets (Unix socket, Windows named pipe), token auth, instance discovery, launch on demand, focus hand-off, frame transfer and linked-file watching. Native only: it does not build for `wasm32`. Protocol in [PROTOCOL.md](crates/ipc/PROTOCOL.md).
- [`craft-jmap`](crates/jmap/README.md): the JMAP protocol core (RFC 8620), from MailCraft, without
  sockets: session, requests of method calls with back-references, responses, ids, address
  templates, credentials and the judgement of HTTP answers, over any HTTP implementation. Bounded
  on hostile answers; what a program asks and makes of the answers stays in it.
- [`craft-jpeg`](crates/jpeg/README.md): clean-room JPEG decoder for 12-bit and arithmetic-coded
  frames (T.81 SOF0/SOF1 at 12 bits, SOF9, SOF10), band decoding, and an optimized 8-bit baseline
  encoder, from PhotoCraft; includes a frame probe for routing. Metadata interpretation stays in
  each app.
- [`craft-raster-codecs`](crates/raster-codecs/README.md): small raster formats, one module each,
  from PhotoCraft: DDS (BC1 to BC3 read and write, BC4 and BC5 read), DICOM, FITS (read and write), IFF/ILBM (read
  and write), PCX, PNM/PAM/PFM (read and write) and XPM, into one flat image type. Bounded and
  panic-free on hostile input. Colour, orientation and the document mapping stay in each app.
- [`craft-kiwi`](crates/kiwi/README.md): clean-room decoder and encoder for the kiwi binary schema
  format (the encoding inside `.fig` files): a schema of enums, structs and messages, and messages
  decoded with it into a tree keyed by field name. Bounded on hostile input. Carved from FigCraft.
- [`craft-keymap`](crates/keymap/README.md): keyboard bindings: chords and their text forms,
  scopes, conflicts, user overrides stored through craft-settings and import of other
  applications' shortcut sets. Command catalogs, file readers and the shortcut editor UI stay
  in each app.
- [`craft-layers`](crates/layers/README.md): the Layers panel over the app's `LayerTree`: rows
  with thumbnails and masks, blend, opacity, lock and fill rows, the filter bar, Layers Panel
  Options, drag and drop, and events the app applies with its own commands and undo. UI-only.
- [`craft-audio`](crates/audio/README.md): audio file I/O and codecs (WAV, AIFF, FLAC, AAC, Opus,
  AC-3/E-AC-3, MP1/MP2, MP3 encoding), streaming and seeking, and packet decoding for any demuxer. See its
  README for formats and features.
- [`craft-latex`](crates/latex/README.md): LaTeX documents read (the everyday subset) and written (a standalone article), to and from the craft-flow model.
- [`craft-macho`](crates/macho/src/lib.rs): Mach-O header pieces from untrusted bytes, from Craft Anything: universal (fat and fat64) slice tables checked against the file, CPU and load command names, the fixed size each load command needs before its fields are read, and the thread-state program counter.
- [`craft-markdown`](crates/markdown/README.md): Markdown read and written (a CommonMark subset with GitHub tables and strikethrough), to and from the craft-flow model.
- [`craft-math`](crates/math/README.md): equations as one tree (the Office Math object model) with its syntaxes, read and written: OMML, presentation MathML, LaTeX math and the UnicodeMath linear format.
- [`craft-media-catalog`](crates/media-catalog/README.md) indexes designated folders and verifies OP-Atom and Broadcast Wave media by embedded identity.
- [`craft-media`](crates/media/README.md): bit-level I/O (`bitstream`), clean-room MP4/MOV
  (`isobmff`), Matroska/WebM (`matroska`) and MXF (`mxf`) demuxers and muxers, Ogg (`ogg`), AVI (`avi`), Bink (`bink`) and
  MPEG-TS/PS (`mpegts`) demuxers, from FilmCraft, a Sierra VMD (`vmd`) demuxer, and an ISO BMFF box reader. Containers only; codecs are in `craft-audio`, and
  video codecs will go in a separate crate.
- [`craft-lottie`](crates/lottie/README.md): Lottie (Bodymovin) JSON: the document model of
  lottie-spec 1.0 (animation, assets, layers by type, shape items, masks, effects, text, markers)
  with a bounded reader and a writer that keep what they do not know, and the encodings of its
  values (keyframes, ease tangents, bezier paths, gradients, data URIs). From EffectCraft; mapping
  onto an app's document stays in the app.
- [`craft-memory`](crates/memory/README.md): the physical memory a program can still take, the memory it or another process holds, and the installed memory, on Linux, macOS and Windows.
- [`craft-menu`](crates/menu/README.md): an app's menus as a macOS menu bar: the Mac layout
  (app menu, Window, Help, system-key clashes), a platform backend trait, and key equivalents
  fed back to egui as the input egui-winit would have made. Commands and their enabled state
  stay in each app.
- [`craft-mesh`](crates/mesh/README.md): 3D mesh file formats behind one neutral model (meshes
  of polygons with per-corner indices, materials, a node hierarchy): STL, OBJ with MTL, PLY,
  glTF 2.0 / GLB, FBX and 3MF, one feature each. Readers are bounded by `Limits`, never open a file
  themselves and never panic. Carved from EffectCraft, SolidCraft, TextureCraft and MaterialCraft.
- [`craft-mesh-ops`](crates/mesh-ops/README.md): operations on triangle meshes: smooth normals,
  MikkTSpace tangents, welding, UV unwrapping, a UV-space G-buffer, primitives with UVs,
  triangulation of polygons with holes, beveled extrusion of 2D outlines, a BVH for ray casts,
  and an orbit camera. From TextureCraft, MaterialCraft and EffectCraft.
- [`craft-midi`](crates/midi/README.md): Standard MIDI Files: a bounded reader for formats 0, 1 and
  2 and a format-1 writer, over a neutral model of notes and channel events in ticks at 960 per
  quarter note. From SoundCraft.
- [`craft-mime`](crates/mime/README.md): Internet messages and MIME, read and written: RFC 5322
  header fields, MIME parts and multiparts, encoded-words, RFC 2231 parameters, base64 and
  quoted-printable, character sets, address lists, dates, mbox files and the `multipart/related`
  lookups of MHT web archives. What a message means (body, attachments, flags) stays in each app.
- [`craft-model-list`](crates/model-list/README.md): the list of models that a runner can offer for download, with
  the exact revision, size, SHA-256 and license of each. The reader leaves out a bad entry with a reason. The `check`
  feature has the program `model-list-check`, which asks the hosts whether the entries are right.
- [`craft-model-store`](crates/model-store/README.md): the AI models that a program has installed. A worker
  process downloads the files, goes on after a cut-off, and checks the size and SHA-256 of each one before the
  model takes its place. The list of models and the program stay in the app. Native only.
- [`craft-naming`](crates/naming/README.md): file-name templates: `{name}`, `{num}`, `{seq:3}`,
  `{date:%Y%m%d}`, folder and photo-metadata tokens and typed text, expanded into a name every file
  system can hold, and safe folder levels. The caller fills the input; no I/O. From LightCraft.
- [`craft-native-crash`](crates/native-crash/src/lib.rs): crashes that are not Rust panics (fatal signals, unhandled
  Windows exceptions), written to the crash log that `craft_platform::logs::crash` writes panics to.
- [`craft-nest`](crates/nest/README.md): nesting, packing shapes onto a sheet or roll: the bottom-left
  box skyline, and the voxel skyline for concave shapes. No I/O and no units of its own; which
  shapes, which rotations and what to do with one that does not fit stay in the apps. From
  VectorCraft and StencilCraft.
- [`craft-openpgp`](crates/openpgp/README.md): OpenPGP as mail carries it: PGP/MIME and cleartext
  Digital signatures checked, attached Public keys and `Autocrypt:` headers read, a secret key
  file inspected without using it. Built on rPGP; no I/O, and every size and count is capped.
- [`craft-odf`](crates/odf/README.md): OpenDocument packages (ODF 1.3 Part 2), read and written: the ZIP container with its `mimetype` and manifest within limits, password protection (AES-256-CBC with PBKDF2, as LibreOffice writes it) and flat single-file documents. With the `text` feature, OpenDocument Text documents read into and written from the craft-flow model.
- [`craft-prc`](crates/prc/README.md): a reader for PRC (ISO 14739-1), the 3D model format of PDF 3D
  annotations: container, bit-level primitives, schema, tessellations and the product tree as
  placed, coloured triangle meshes and a model tree. Bounded on hostile input. From PdfCraft;
  rendering stays in the app.
- [`craft-material-document`](crates/material-document/README.md): the document model of a procedural
  material: packages, graphs, nodes, connections, exposed inputs and typed parameters, with
  cycle-checked editing, output size rules and serde support. It reads no files and evaluates no
  graphs. From MaterialCraft.
- [`craft-material-nodes`](crates/material-nodes/README.md): the function graphs of a procedural material,
  compiled and evaluated on the CPU with limits on repeated calls and steps, and the image sampling
  and resizing they use. It has no image or pattern nodes. From MaterialCraft.
- [`craft-material-source`](crates/material-source/src/lib.rs): a read-only client for the ambientCG
  catalog of CC0 materials: bounded search, exact-ID lookup, previews and texture archive downloads,
  with each request and redirect limited to the provider's HTTPS endpoints. The HTTPS client is behind
  the `net` feature; when to contact the service and where to install a material stay in the app.
- [`craft-http-log`](crates/http-log/README.md): the log targets under which the HTTP client writes
  request bytes and whole addresses, whether the app's log records them, and the level a logger gives
  them. Crates that send a token ask it before each request.
- [`craft-publish`](crates/publish/README.md): publishing media to video platforms: YouTube uploads
  that resume after a dropped connection or a restart, YouTube's metadata limits, and Google sign-in
  for installed apps (OAuth with PKCE and a loopback redirect). The HTTPS client is behind the `net`
  feature; the OAuth client, the stored account and the interface stay in the app. From FilmCraft.
- [`craft-artcraft-account`](crates/artcraft-account/README.md): the ArtCraft account without its
  screens: sign-in through the browser with a code to compare, the session check, the credit balance
  and its notices, the person's own pictures and folders to list and download, and sign-out. One sign-in, kept in the suite's shared account store, serves every
  Craft app. The feature `generate` adds making a picture from a description for credits.
- [`craft-offcrypto`](crates/offcrypto/README.md): clean-room Office document cryptography ([MS-OFFCRYPTO]): password-encrypted OOXML packages on `craft-cfb` (agile and standard encryption read, with the integrity check enforced; agile written), unsupported schemes named, the RC4 and RC4 CryptoAPI encryption of the Office 97-2003 binary formats, and the password hashes of document and sheet protection.
- [`craft-ods`](crates/ods/README.md): OpenDocument spreadsheets (`.ods`, `.ots`) on `craft-odf`: the tables of `content.xml` with typed values, displayed text, formulas as text, style names, repeats expanded and merged cells, with dates and durations as serial numbers. Bounded cells, merges and text; strict XML.
- [`craft-opc`](crates/opc/README.md): Open Packaging Conventions, the ZIP container of DOCX, XLSX and PPTX
  files: bounded readers (every part up front, or on demand), part names, relationships, content
  types and a deterministic package writer. What the parts hold stays with each format's crate.
- [`craft-pages`](crates/pages/README.md): pages for the document apps: page layout and fit modes,
  paper sizes and page setup, page ranges and numbering; with `ui`, the page view, thumbnails, Page
  Setup, margin handles, header and footer zones, text selection, reading view, page list and
  document tables. The document, its layout and rendering stay in each app.
- [`craft-pcraft-format`](crates/pcraft-format/README.md): the envelope of PhotoCraft's `.pcraft`
  bundle: `Manifest<D>` with the document as a type parameter, `TileRef`, the entry paths, the
  manifest decode limits and the migration runner. The document model stays in PhotoCraft.
- [`craft-pkcs7`](crates/pkcs7/README.md): the formats of digital signatures, read, verified and
  written: ASN.1 DER, X.509 certificates and chains, CMS SignedData (PKCS #7), PKCS #12 identity
  files, RFC 3161 timestamps, and CRL / OCSP revocation evidence. What a signature means for a
  document or a message stays in each app.
- [`craft-penpot`](crates/penpot/README.md): clean-room reader and writer for the Penpot 2.x export
  container (`.penpot`): the ZIP archive, its manifest, the per-file, per-page and per-shape JSON
  members and media objects, as the JSON the file holds. Bounded on hostile input. Carved from
  FigCraft.
- [`craft-plotter`](crates/plotter/README.md): cutter and pen-plotter command languages: HP-GL,
  DMPL and GP-GL (plain and the Silhouette dialect, three generations, registration marks) from a
  job in millimetres, plus the Silhouette device queries and reply parsers. No I/O.
- [`craft-plugin-ui`](crates/plugin-ui/README.md): the panels of plug-ins, which the app draws from the list of items
  a plug-in returns as JSON, with the checks and the values of their fields, and the question before a plug-in is
  installed (`ui` feature).
- [`craft-ppt-binary`](crates/ppt-binary/README.md): the PowerPoint 97-2003 binary format (`.ppt`, `.pot`, `.pps`;
  [MS-PPT], [MS-ODRAW]) read into `craft-pptx`, on `craft-cfb`. Import only. DeckCraft's reader.
- [`craft-pptx`](crates/pptx/README.md): PresentationML, the model of a `.pptx` presentation:
  masters, layouts, slides, shapes, placeholders and their inheritance, transitions and animations,
  comments, sections, media and kept parts. From DeckCraft. DrawingML comes from `craft-drawingml`.
- [`craft-press-print`](crates/press-print/README.md): press-accurate printing: a PDF page separated
  into plates by `craft-prepress`, composited into the printer's RGB profile and printed through
  `craft-print`'s RGB transport, application-managed.
- [`craft-print`](crates/print/README.md): PDF submission to CUPS and Windows, printer discovery,
  duplex/copies/colour and driver preferences. PDF generation stays in each app.
- [`craft-problem-report`](crates/problem-report/README.md): the text of a problem report for the Help menu:
  summary, sections, masks for private names, size limits, a filled-in GitHub issue and the report file. It has
  no interface and sends nothing. Partly from LightCraft.
- [`craft-proof`](crates/proof/README.md): proofing per language (spelling, suggestions, grammar,
  hyphenation, a Hunspell reader, user words, Language packs). The word lists and patterns are
  craft-i18n's `language-data/`, embedded at build time from `CRAFT_I18N_DIR`: English and the
  carry-over locales by default, the set `CRAFT_PROOF_EMBED` names otherwise (`en` for English
  only); other languages come from installed Language packs.
- [`craft-pst`](crates/pst/README.md): Outlook personal folders files (`.pst`, [MS-PST]) read over any
  `Read + Seek`, from MailCraft: the node database, property and table contexts, folders, messages,
  recipients, attachments, attached messages and named properties, ANSI and Unicode, encoded or not,
  with a password. Salvages damaged files. Bounded and panic-free on hostile input. What an item
  means stays in each app.

- [`craft-quit`](crates/quit/README.md): native macOS quit, a window close held for unsaved
  documents, the Quit menu item id and the unsaved-changes question one document at a time
  (`CloseGuard`). The prompt and the saving stay in each app.
- [`craft-raster3d`](crates/raster3d/README.md): a CPU renderer for a prepared 3D scene, from
  EffectCraft: clipping, rasterization with a top-left fill rule, physically based shading,
  shadow maps, a box resolve of supersampled output and sRGB encoding. The `ray-trace` feature adds
  a ray-traced render of the same scene with soft shadows. Scenes and sizes are
  checked before the target is allocated. `Limits` bounds sizes and coverage work. Preparation can
  allocate clipping and triangle buffers before a work-limit error. Building the scene stays in each app.
- [`craft-rtf`](crates/rtf/README.md): Rich Text Format: a tokenizer, text decoding in the file's code pages
  (`\uN`, `\'hh`, single-byte and East Asian multibyte pages), escaping and dates, and a reader and writer
  for a small neutral model (paragraphs, character formatting, outline levels, tables).
- [`craft-runner`](crates/runner/README.md): the apps' side of an optional runner, a program on the same
  computer that does jobs for the apps, such as finding an object in a picture. It finds the runner or
  starts it, sends the picture, and gives back a job that the app looks at when it draws. The
  message types build for `wasm32`; the client is native only. The `testing` feature has a stand-in runner.

- [`craft-review`](crates/review/README.md): review: the comments panel, comment pins, thread
  popover and composer, Acrobat's annotation tool, the signature pad, version history and the
  revisions panel, presence, voting, cursor chat and join over the app's own transport (`ui`
  feature).
- [`craft-scanner`](crates/scanner/README.md): document acquisition from local eSCL addresses, installed
  Windows scanners and Linux SANE drivers. On Windows, supply the eSCL address directly.
  Choosing a device and building the PDF stay in each app. From PdfCraft.
- [`craft-artcraft-ui`](crates/artcraft-ui/README.md): the ArtCraft account screens: the sign-in dialog with its code,
  "Is this you?", the account page and row with the credits and their notices, and signing out. Also a panel with the
  person's own pictures and folders, and the Generate Image panel with its dialogs. They take plain data and report the
  button pressed, and build for the web.
- [`craft-settings`](crates/settings/README.md): `config.toml` settings storage for every app: platform folders, portable mode and overrides, atomic saves while running, backup, damaged-file recovery and schema migrations, plus remembered dialog options and preset folders (also on wasm32). Policy in [docs/settings-storage.md](docs/settings-storage.md).
- [`craft-shared-vec`](crates/shared-vec/README.md): an ordered, indexed list whose clones share storage, for document trees kept in an undo history: an edit copies the blocks on its path instead of the whole list, and `bytes_not_in` counts what keeping two versions costs. Reads and writes as a plain sequence with `serde`.
- [`craft-sheet`](crates/sheet/README.md): spreadsheet vocabulary shared by `craft-xls`, `craft-xlsx` and `craft-ods`: cell positions and A1 text, cell values and error values, sheet-name quoting, Excel's built-in number formats and indexed colour palette. Not a file format; no dependencies.
- [`craft-sf2`](crates/sf2/README.md): SoundFont 2 (`.sf2`) reader: the sample pool and, per preset, the key and velocity regions a note sounds, with tuning, loop points, pan, level and volume envelope resolved from the preset and instrument zones. Bounded on hostile input. From LoopCraft.
- [`craft-silhouette-studio`](crates/silhouette-studio/src/lib.rs): bounded, fail-closed reader for Silhouette Studio `.studio` and `.studio3` documents: outlines, line colours and page size in millimetres. Protected designs are refused.
- [`craft-stencilcraft-format`](crates/stencilcraft-format/README.md): the versioned `.stencilcraft` JSON wire schema and envelope: required members, version 1 defaults, optional fields, and header checks.
- `craft-stencilcraft-document`: StencilCraft's typed document model, geometry helpers, validation, and native `.stencilcraft` codec.
- [`craft-sketch`](crates/sketch/README.md): clean-room reader for the `.sketch` container (Sketch 48 and newer): the ZIP archive, the version cut, `document.json`, the pages in document order and images, as the JSON the file holds. Bounded on hostile input. Carved from FigCraft.
- [`craft-svg`](crates/svg/src/lib.rs): SVG. `sniff` recognises SVG and SVGZ data; `svgz` unpacks
  SVGZ within a byte limit, decodes UTF-8, UTF-16 and ISO 8859-1, and compresses; `guard` bounds
  element nesting and entity expansion before any XML reader sees the text; `paths` reads geometry
  (shapes, transforms, `<use>`/`<symbol>` instances and the CSS cascade as Bézier paths in
  millimetres, each tagged by the caller); `color` parses CSS colours; `write` writes documents
  (elements with escaping, path data, numbers). Feature `tree`: the full parser, usvg at the one
  version every Craft app uses, re-exported behind an entry point that runs those checks first
  (plus nesting with references followed, attribute counts, bounded embedded SVGs), and a budget
  check for drawing a tree with resvg. Apps take usvg from here, not as their own dependency.
- [`craft-svg-paths`](crates/svg-paths/src/lib.rs): the former name of `craft-svg`'s `paths`,
  `color` and `write`; re-exports them for existing users.
- [`craft-table`](crates/table/README.md): spreadsheet widgets: the cell grid with Excel's
  keys, outline bands, the PivotTable field list, the condition builder, chart painting, slicers,
  reference picking, selection statistics, error tags and filter buttons (`ui` feature).
- [`craft-testkit`](crates/testkit/README.md): test support for the apps and the craft-libs crates. Its `bin` module
  finds a package's binary from its integration tests, also from a relocated nextest archive, and runs it with a
  limit on its output; SoundCraft, VectorCraft, TextureCraft, FilmCraft and DeckCraft each carry a copy of the
  lookup today. Its `guards` module
  reports source patterns that broke platforms before: muda's predefined Quit item, WGSL float literals
  out of range, and `std::time::Instant` in code the web build runs. Its `fonts` module makes test fonts
  from font bytes the caller supplies: a face with a renamed family and a TrueType collection. Its
  `deadline` module fails a test whose body runs past a limit, or whose condition does not hold in time;
  a variable the caller names replaces each limit. Its `hostile` module runs a parser on every truncation
  and on seeded damaged copies of a valid input, and fails the test with the case that panicked or did
  not finish. Its `rng` module holds two seeded generators for repeatable test input. Its `skip` module
  prints a `SKIPPED:` line when a test lacks a program, a corpus or the craft-fonts faces, or fails the
  test when the variable the caller names is `1`. Any other value of that variable except empty fails
  the test as a configuration error. Its `corpus` module (the `corpus` feature) checks a corpus folder
  against a pinned SHA-256 list. Its `oracle` module finds external programs such as ffmpeg and qpdf for
  tests and reads their version under a byte limit and a timeout. Its `fixtures` module (native targets
  only) generates test fixtures under `target/fixtures` and publishes each one under a lock. Its `temp`
  module makes a new test folder, private to the user on Unix, that is removed with its contents when
  dropped (best effort). Its `port` module (native targets only) holds a loopback port number for one
  test, which can close it and listen on it again. Its `peak_memory` module (Linux only) measures how far a
  call raises the peak of the memory a process has allocated. Behind its `geom` feature (RFC-0030) sit the vector kernel's proptest
  strategies and geometry assertions (Hausdorff closeness); that feature alone pulls in `craft-geom`,
  `kurbo` and `proptest`, and the kernel crates take it from integration tests only. Not published.
- [`craft-text`](crates/text/README.md): text processing below the composer: line breaking, bidi and
  segmentation (hyphenation is craft-proof's). With `ui`, the canvas text editor, Character and
  Paragraph controls, text style panels and Check Spelling dialog, and the paged-text controls
  (ruler, Tabs, Paragraph, Columns and Hyperlink dialogs, notes editor, find); `spell` and `find`
  (regex) are features.
- [`craft-texture`](crates/texture/README.md): linear float image planes, gray or RGBA, with
  nearest and bilinear sampling that repeats or clamps, resizing and display conversion, and
  (optional features) PNG, TIFF, Radiance HDR and OpenEXR decoding that keeps 16-bit and float
  samples. Sizes are bounded by `Limits`. From MaterialCraft.
- [`craft-timeline`](crates/timeline/README.md): timelines: exact media time, frame rates,
  timecode, the playback clock, a frame cache and frame server, and editorial interchange (ALE,
  CMX 3600 EDL, Final Cut Pro 7 XML, FCPXML, OpenTimelineIO), all egui-free; the timeline panel,
  ruler, clips, keyframe lanes, graph editor, transport, timecode fields, preview, overview and
  render queue (`ui` feature).
- [`craft-metadata`](crates/metadata/README.md): photo metadata, from LightCraft: EXIF (read and write,
  maker-note lens and focus point, every tag by name), IPTC-IIM, XMP packets (read, write, and a merge
  that keeps what another program wrote), GPX track logs, and the blocks that carry them in JPEG, PNG,
  WebP, TIFF-based, RAF and CR3 files. One `Metadata` model for all of them. Built on `craft-tiff`.
- [`craft-vectorcraft-format`](crates/vectorcraft-format/README.md): the envelope of VectorCraft's
  `.vectorcraft` file: its members, versions, embedded images and the data after the JSON, with the
  document as a type parameter. The document and its migrations stay in VectorCraft.
- [`craft-vectordrawable`](crates/vectordrawable/src/lib.rs): Android Vector Drawable writer: a model of
  paths, groups, clip outlines, strokes and linear, radial and sweep gradients; the XML as Android
  Studio formats it; and the mapping of a gradient on any affine frame to what a drawable can say.
  What a drawable cannot draw is the caller's to bake in or leave out. No reader.
- [`craft-web-api`](crates/web-api/README.md): the page command API every Craft web build offers its page — one
  `window.<app>` shape (`request`, `execute`, `commands`, `docInspect`, `uiInspect`, `screenshot`) over the app's
  JSON control channel.
- [`craft-web-host`](crates/web-host/README.md): the host messages between a Craft app's web build and the page that hosts it (`?host=parent` or `data-host="page"`): one contract and one bridge for every app.
- [`craft-webp`](crates/webp/src/lib.rs): the WebP container, from EffectCraft (reader) and
  PhotoCraft (writer): canvas size, alpha and every animation frame's timing from the chunk
  headers without decoding, and the RIFF container around an encoded VP8 frame with alpha, ICC,
  EXIF and XMP chunks. The VP8 and VP8L codecs are not part of it.
- [`craft-xls`](crates/xls/README.md): clean-room Excel 97-2003 workbook (`.xls`, BIFF8) reader: worksheets, cell values, formulas as A1 text (shared and array formulas included), cell formats with resolved palette colours, merged cells, column and row records, defined names, print areas and calculation settings, with limits on records, cells and text.
- [`craft-wordmodel`](crates/wordmodel/README.md): a word-processing document model (stories, paragraphs,
  runs, tables, sections, styles, numbering, fields, notes, comments, revisions, drawings, math): what the
  text-format crates read into and write from. WordCraft's model without its editing code.
- [`craft-xlsx`](crates/xlsx/README.md): Excel workbooks (`.xlsx`, `.xlsm`, SpreadsheetML, transitional and strict) and binary workbooks (`.xlsb`) on `craft-opc`: the workbook part, shared strings, the styles tables and worksheet rows streamed one at a time, with limits on the package, the XML and the binary records.
- [`craft-ora`](crates/ora/README.md): OpenRaster documents (`.ora`): the ZIP archive and the `stack.xml` layer tree as written, read with bounded sizes and written. From PhotoCraft.
- [`craft-sniff`](crates/sniff/src/lib.rs): what a file is from its first bytes: one dependency-free, wasm-safe signature table naming the format, its media type, extension and family for images, audio, video, 3D models, archives, compressed streams, executables and databases. Identifies only; parsing stays with each format's reader.
- [`craft-tar`](crates/tar/src/lib.rs): TAR (v7, ustar, GNU long names and base-256 sizes, local and global pax overrides) and cpio (newc, crc, odc) member walkers for hostile input, from Craft Anything: list each member, its kind, mode, link target and where its data lies, without extracting. Bounded by the input and a member cap; an optional `serde` feature serializes listings.
- [`craft-y4m`](crates/y4m/src/lib.rs): YUV4MPEG2 (`.y4m`) reader, from FilmCraft: the stream
  header, colour space layouts at 8 to 16 bits, a frame index built from the `FRAME` lines without
  loading the file, and plane access. Bounded on hostile input.
- [`craft-kra`](crates/kra/README.md): Krita documents (`.kra`, `.krz`), read: the ZIP archive, the `maindoc.xml` node tree as written, and the tiled pixel files with their LZF compression, a tile at a time. From PhotoCraft.
- [`craft-xcf`](crates/xcf/README.md): GIMP XCF images (`.xcf`, `.xcf.gz`), read: header, properties, parasites, layers with their item paths, channels, and tiled pixels (uncompressed, RLE, zlib) at every precision, under a caller's byte budget. From PhotoCraft.
- [`craft-xml`](crates/xml/README.md): bounded XML for hostile input: an owned element tree with limits on size, depth, nodes and attributes, streaming of repeated elements, namespace handling (as written, by local name, or canonical prefixes by URI), escaping and a writer. No DTDs and no entity expansion.
- [`craft-zip`](crates/zip/README.md): ZIP archives from untrusted files: an entry-count check before the archive is indexed (ZIP64 included), entry reads within per-entry and total budgets that count real bytes, duplicate-name detection, a strict structure preflight, and a deterministic stored/deflate writer. The shared ZIP layer for the package formats. With the `lenient` feature, also a reader of the raw bytes without the `zip` crate, from Craft Anything, for inspectors that must describe damaged archives rather than refuse them: the central-directory listing with ZIP64, prepended-stub and multi-volume checks, CP437 and Info-ZIP Unicode Path names, and entry reads (stored, DEFLATE, and bzip2, LZMA, XZ and Zstandard behind `lenient-*` features) checked against the declared size and CRC-32.
- [`craft-snappy`](crates/snappy/src/lib.rs): Snappy raw (unframed) compression from untrusted bytes: decompress to the length the caller expects, checked before anything is allocated; compress; read a stream's declared length. Written from the public Snappy format description; used by Hap video.

## Craft framework

A shared crate change becomes part of an app when that app adopts its revision
and actually uses the shared crate for the relevant operation. For example,
VectorCraft uses `craft-geom` and `craft-pathops`, while Image Trace still uses
its own `vectorcraft-trace` package. The shared `craft-trace` crate can be updated
independently; VectorCraft requires a separate compatibility and integration
step before its Image Trace uses those improvements. See the application's
[workspace manifest](https://github.com/storytold/vectorcraft/blob/main/Cargo.toml)
for its current dependency selection.


The shared UI layer of the Craft apps: the design system, the UI library on egui, the host convention and the
feature families above. Assets, localization and commands stay in each app. Requires Rust 1.95 or later. Design and
architecture: [docs/craft-framework.md](docs/craft-framework.md).

- [`craft`](crates/craft/README.md): the facade: one dependency, one pin and one import root for an app, with a
  feature per crate.
- `craft-ui`: the UI library's facade, which re-exports its six crates under one root (`craft_ui::…`):
  - `craft-ui-contract`: runtime, style, fonts, primitives, the component contract, layout and the test kit;
  - `craft-ui-widgets`: the components (buttons, choices, fields, lists, menus, pickers, tabs, tables, bars);
  - `craft-ui-panels`: sections, dialogs, docking and rails;
  - `craft-ui-canvas`: the canvas, its tools and controls, and the full-window dialogs;
  - `craft-ui-patterns`: ready-made dialogs, presets, preferences and dock areas;
  - `craft-ui-shell`: the app shell, the title bar and the eframe entry point.
- [`craft-vcard`](crates/vcard/README.md): vCard contacts, from MailCraft: vCard 2.1, 3.0 and 4.0 read
  (legacy character sets, quoted-printable, labels and Apple label groups, `KEY` certificates and
  OpenPGP public keys), vCard 3.0 written. Bounded and panic-free on hostile input. The mapping onto
  an app's contact type stays in each app.
- `craft-ui-macros`: the derives and macros of the library (`Component`, `Props`, `ComponentStyle`, `Pattern`,
  `CommandSet`, words, stories and trials); use them through `craft-ui`.
- `craft-behavior`: the behaviour cores with no egui: press lifecycle, value drags, navigation, item layouts, edit
  events and the dock model.
- [`craft-theme`](crates/theme/README.md) and [`craft-theme-store`](crates/theme-store/README.md): the token model,
  the built-in themes and the suite's theme selection ([docs/suite-themes.md](docs/suite-themes.md)).
- [`craft-host`](crates/host/README.md): the services an app installs once and every feature reads.
- [`craft-owner-only`](crates/owner-only/README.md): files and folders that only their user can use, through access lists
  on Windows and macOS. `craft-platform` exposes it as `owner_only`.
- [`craft-unix-connect`](crates/unix-connect/README.md): a connection to a Unix socket that ends at a time limit.
- `craft-win32`: the window-procedure, window-handle, display colour-profile, file security and socket Win32 calls that need `unsafe`, behind a safe API.
- Tools, not shipped in apps: `craft-ui-gallery` (the story viewer), `story-render` (one component's stories to
  PNG files), [`craft-design-lint`](crates/design-lint/README.md), `craft-ui-bench`, `craft-ui-test-kit`,
  `craft-ui-contract-tests`.

Framework docs:

- [Craft framework](docs/craft-framework.md): the design, installation, architecture, design system, foundations,
  components, accessibility, tests, and the migration and landing plan.
- [Development workflow](docs/development.md): the `cl` commands, the one fixed feature set, what not to run
  locally, CI coverage, the profiles, the job pool and what a new worktree's first build costs.
- [Writing a component](docs/authoring.md), the [component index](docs/components-index.md), the
  [contract API](docs/contract-api.md) and the [glossary](docs/glossary.md).
- [Docking](docs/ui-docking.md): the dock model, `DockArea`, `SplitArea` and `PaneArea`.
- [Dialogs](docs/ui-dialogs.md): `Dialog`, `DialogHost`, the dialog stack and the standard prompts.

## License and credits

craft-libs is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
Copyright (c) 2026 ArtCraft Team and the craft-libs contributors. Required notices are in [NOTICE](NOTICE).

Bundled fonts, icons, images and other assets keep their own open licenses; each one is listed
with its author, source and license in [ATTRIBUTION.md](ATTRIBUTION.md).
