# craft-font-catalog

The installed fonts for the Craft apps: discovery on every platform, lookup by family and style or by any other name, and loading shared between threads.

## What it finds

A `Catalog` reads, in this order:

| Where | Source | Platforms |
|---|---|---|
| The platform's font folders (`font_dirs`) | `System` | all |
| The suite's font store (`font_store_dir`) | `Store` | all |
| The app's own folders (`Catalog::set_app_dirs`, for example `office_font_dirs`) | `App` | all |
| Files the platform's font service knows (`system` feature, through fontique) | `System` | macOS, Windows, Linux, FreeBSD |
| The registry's font list | `System` | Windows |
| Files from injected listers (`Catalog::with_lister`) | `System` | all |

The font folders:

- macOS: `/System/Library/Fonts`, `/Library/Fonts`, `/Network/Library/Fonts`, `~/Library/Fonts`, `/System/Library/Assets` and the font assets macOS downloads on demand (`AssetsV2/com_apple_MobileAsset_Font*`).
- Windows: `%WINDIR%\Fonts` and `%LOCALAPPDATA%\Microsoft\Windows\Fonts`.
- Linux and the BSDs: `/usr/share/fonts`, `/usr/local/share/fonts`, the Flatpak host folders (`/run/host/fonts`, `/run/host/local-fonts`, `/run/host/user-fonts`), `~/.local/share/fonts`, `~/.fonts`, `$XDG_DATA_HOME/fonts`, `$XDG_DATA_DIRS/*/fonts`, and the `<dir>` and `<remap-dir>` entries of the fontconfig configuration with its includes and the user's own. Inside a Flatpak sandbox, also the host's folders from `/run/host/font-dirs.xml` and from the host's configuration under `/run/host/etc/fonts`.
- Haiku: the system's and the user's `data/fonts` folders.

The font service covers fonts outside those folders:

- macOS: CoreText's available fonts, which include fonts that Adobe Fonts, RightFont and other font managers activate from their own folders.
- Windows: DirectWrite's system font collection, which includes per-user fonts. Its files are listed without opening them. GDI's font list adds the fonts that font services such as Adobe Fonts load at run time. The registry adds fonts that programs register by full path.
- Linux and FreeBSD: fontconfig, loaded at run time (`fontconfig-dlopen`), so a system without it still runs. The catalog reads the files of all TrueType and OpenType fonts from fontconfig's font set in one pass (`craft-font-os-fontconfig`), so the time does not depend on the number of families. When fontconfig has no font, the shared collection holds the font store's fonts alone.

`listed_font_files(refresh)` gives the files the font service and the registry list, for an app that scans the font folders with its own catalog.

`FontEnv` holds the environment all of this depends on (`HOME`, the XDG variables, `FONTCONFIG_FILE`, `FONTCONFIG_PATH`, `WINDIR`, `LOCALAPPDATA`, `CRAFT_FONT_STORE`, a file system root), so tests can describe any system without touching the process environment.

## The font store

`font_store_dir` is the one per-user folder that the suite's font store installs fonts into and every app's catalog reads. No other program reads it.

| Platform | Folder |
|---|---|
| macOS | `~/Library/Application Support/Craft Fonts` |
| Windows | `%LOCALAPPDATA%\Craft Fonts` |
| Linux, BSDs, Haiku | `$XDG_DATA_HOME/craft-fonts` (`~/.local/share/craft-fonts`) |

`CRAFT_FONT_STORE` replaces it, for portable installs and tests.

## Scanning

The scan reads each file's table directory and its `name`, `OS/2` and `fvar` tables, at most 1 MiB per table, never the whole file. Faces without outline tables (`glyf`, `CFF `, `CFF2`, `VARC`) are left out. Files in folders count when they have a font extension (`.ttf`, `.otf`, `.ttc`, `.otc`); files a font service or lister names count whatever their name. Mac suitcase fonts are read from their resource fork. Damaged files give no faces, never a panic. A file that can't be opened, or that the system fails to read a needed part of, is read again by each rescan until a read is whole; until then it keeps the faces the reads gave.

Each face (`FaceInfo`) has its family and style, legacy family and style, family names in other languages, full name, PostScript name, weight, width, italic, a named instance's axis settings, `fsType`, the OS/2 code page bits, its file and index, and its source. Each named instance of a variable font is a face of its own.

### Between launches

`Catalog::set_saved_list_dir(Some(dir))`, called before the first scan, keeps a list of the scanned fonts in `dir`, so the first scan of the next launch reads only new and changed font files. Without it, every launch reads every font file.

- Each launch still lists the font folders. A file's faces come from the list while the file has the same size, modification time, change time where the file system keeps one (on Windows with the `system` feature), and file number (creation time on Windows). Removed files leave the list. A file that gave no faces, or that changed during the scan or within 3 seconds before it, is read again at the next launch.
- A list that is damaged, larger than 64 MiB or from another build of the app is not used, and the scan reads every file. So the first launch after an update reads every font file once. Confined folders are checked as they are for a file the scan reads.
- The list holds font paths, which can include the user's name. Name a folder of the app's own data on this computer; a portable copy names its own data folder. Only the user can read the file, and on Windows SYSTEM too. On Unix, a list whose mode lets others read it is made private again at the next launch, and on macOS its access control list is removed then. Where the system refuses either change, the list is used as it is. On Windows, a list that others can read is made private the next time it is written. A drive that keeps no permissions, such as one with FAT32 or exFAT, can't protect it.
- The list is replaced in one step after a scan that found a change, once lookups no longer wait for that scan. Several copies of one app can share a folder. Apps with different font folders each need their own.

## Lookup

- `families()` and `styles(family)`.
- `family(name)` and `resolve(name, style)` accept any name of a family: its own name ignoring ASCII case, its names in other languages and its legacy names ignoring case and anything but letters and digits. `resolve` also accepts a legacy family with its legacy style (`Roboto Light` / `Regular`), a full name, and a PostScript name.
- Within a family, `resolve` matches the style by name (any of its names). Otherwise it picks the nearest weight, with italic differing counting as 1000, then the nearest width. It returns `Match::Exact` or `Match::NearestStyle`, so the app decides about substitutes.
- `by_postscript_name(name)`.
- `generic_family(Generic::SansSerif)` (also `Serif`, `Monospace` and `SystemUi`) names the installed family to use when a document names no family or one that is not installed. With the `system` feature it takes the first family the font service lists for it that the catalog has (fontconfig's configured aliases on Linux and FreeBSD). Otherwise, or when the catalog has none of those, it takes the first installed family of a fixed list for the catalog's platform (`Arial` for sans-serif on Windows, `Helvetica` on macOS, `DejaVu Sans` on Linux), then of the other platforms' lists. `SystemUi` tries the platform's sans-serif families before the other platforms' lists. It returns `None` when none of them is installed.
- `faces()`, `families()` and the lookups list each face once: of faces with the same family, style, PostScript name and variations they keep the first (added faces, then installed files by path), except that the font store's face wins over a scanned copy elsewhere, such as one in the OS font folder, and that a file the store's `manifest.json` lists wins over another in the store, such as an earlier build that a program holds open. `versions(face)` gives the face from every file that has it, for an app that offers another version of a font. `scanned_faces()` lists every face the scan found, the same font in two places included, for telling copies apart (craft-font-store's conflict check).
- `read_faces(path, source)` reads one file's faces, named instances included, as a scan does, without a catalog.

## Loading and threads

- The first scan runs on first use, or on a background thread after `scan_in_background`. Lookups wait for it.
- `stop(limit)` is for the end of the process. It tells the running scans, change checks and watches to stop, waits at most `limit` for them and returns whether all have ended. A scan stops between two fonts and keeps nothing it read. Afterwards the catalog starts no scan and no watch, and lookups find the fonts of the last finished scan and the added ones.
- Lookups read an immutable snapshot, so a rescan never blocks them.
- `load_family` reads a family's files once. Other threads asking for the same family wait and share the result; other families load at the same time. Faces of one file share its bytes (`Arc<[u8]>`).
- `load_faces_within(faces, max)` loads several faces, each file within a byte limit. It opens the resource fork of a Mac suitcase font once for all its faces, where `load`, `load_within` and `load_single` open it for each face. All of them read the fork's list of fonts and only the fonts asked for. `load_family` loads its faces this way.
- If `load` cannot read a regular font file, it can reuse bytes still held for the requested face's indexed file version. The cache stores a new read only when the file metadata matches before and after the read.
- `set_confined_dirs` names folders whose fonts are read only from inside them. The scan and the loads check each font file of such a folder again once it is open, so a file or folder replaced by a link after it was listed gives no font from outside. The `manifest.json` of a font store in such a folder is read the same way. A caller that reads a face's file itself calls `FaceInfo::open_file` in place of opening `FaceInfo::path`.
- `add_bytes` and `add_file` add fonts from documents, downloads or the app's bundle, within `Limits`. Added faces win over installed faces of the same family and style. `remove_added` removes a source's faces, for example when a document closes.
- `add_static` adds a font the app carries in its binary without copying it. Its faces are not read when it is added. The catalog reads pending faces on the next of these calls: a lookup that searches the faces, `faces` or `families`, a scan or rescan (including one already running), a successful `add_bytes` or `add_file` call, or `generation` or `changes_since` once the first scan has finished. `face_data(face)` gives such a face's static bytes; `load(face)` gives a copy, shared while it is held.

## Shaping

`ShapingFace::new(&face_data, variations)` makes a face that shapes text at one setting of its axes. Keep it for as long as the face is in use: it holds the parsed layout tables and the latest shaping plans. `shape_run` takes a `RunInput` (one direction, with its language, features and the text around it) and returns the glyphs with their source bytes, advances and offsets in font units.

## Changes

- `rescan` scans again, reading only new and changed files.
- `installed_fonts_changed` compares the modification times of every folder the scan read (and the folders of files a font service named), the size and modification time of up to 8,192 font files the scan read (those in the app's folders and the font store first, so a font saved again in place under the same name is a change) and, on Windows, the registry's font list. It costs `stat` calls, not a scan.
- When a save changes the file size or modification time, `changes_since` lists the family after the next scan and loading reads the file again. This includes files added with `add_file`. The change check detects saves to added files in folders that the scan reads. If the size and modification time stay the same, the scan can reuse cached faces and loading can reuse held bytes.
- `font_services_changed` asks the listers, and the font service of macOS or Windows, for their files and tells whether they name others than at the last scan. It doesn't ask fontconfig. A font manager that turns a font on or off without installing it changes no font folder, so `installed_fonts_changed` doesn't see it. Asking takes about 7 ms with 800 fonts and 70 ms with 3,800 on macOS.
- `rescan_if_changed` rescans when `installed_fonts_changed`; apps call it when their window is activated.
- `store_changed` compares the modification times of the font store's folders only, cheap enough to poll every second.
- `watch(interval, on_change)` waits on a background thread for the system to say that fonts may have changed, then rescans and calls `on_change` if they did. The table lists what it hears. It also looks without a notice every 30 seconds, or every `interval` when that is longer. While a font folder can't be watched, on systems with kqueue and without the `system` feature it looks every `interval`.

  | System | Hears | Doesn't hear |
  | --- | --- | --- |
  | macOS | Changes in the font folders, and the notice that the fonts registered for the login session changed | That notice, in a process whose main thread runs no run loop. A font file edited in place outside the font folders is found by the look without a notice. A font folder made after the last scan is found within `interval`. |
  | Windows | Changes in the font folders and the registry's font lists, and `WM_FONTCHANGE`, also in a process without a window | A font loaded by a program that neither broadcasts `WM_FONTCHANGE` nor registers it. A font file edited in place outside the font folders is found by the look without a notice. A font folder on a drive that was missing is found within `interval` after it becomes available. |
  | Linux | Changes in the font folders, in folders made later, and in the folders of the files fontconfig names | A new fontconfig configuration |
  | FreeBSD | As on Linux, but not a font file written in place | A new fontconfig configuration |

  On every system, if a link in a font folder leads to a font file outside the watched folders, an edit in place is found by the look without a notice. Only Linux and FreeBSD watch the folders of files named by the font service outside the font folders. A network drive can send no notices on any system.
- `generation` counts the catalog's changes; `changes_since(generation)` names the families added, removed and changed since then (`full` when the history of the last 64 changes no longer reaches back that far).

## In an app

`app::start(AppFonts { .. })` at launch sets the app's folders, starts the first scan on a background thread and follows the font store's folders, so a family the launcher installs shows without an activation. It waits for the system's notices as `watch` does, with `AppFonts::store_poll` (one second by default) as the `interval`. When notices are unavailable, it compares the folders' times every `store_poll`. On wasm32, `start` scans on the calling thread and watches nothing. `app::on_activated()` on window activation rescans on a worker thread when any folder or font file changed or a font service turned a font on or off, with a full rescan at most every five minutes. `AppFonts::on_change` wakes the app after a change; the app then calls `app::changes_since` with the generation it last saw. A CLI calls `app::configure` instead, which neither scans in the background nor watches the store.

When the app quits, it calls `app::stop()` after its last window has closed and before `main` returns. This stops the global catalog and waits at most two seconds. When it returns `true`, no thread of the catalog is inside the system's font service any more. `false` means that some work of the catalog had not ended after that time: a call of the font service, or `AppFonts::on_change`, which runs as part of an activation's rescan. A test program that starts the scan calls it at its end.

## Shared collection for the UI and documents

With the `system` feature, `system::collection()` returns the process's fontique `Collection` with the system's fonts and the font store's. On Windows a scan lists DirectWrite's files and the font store's, and does not build the collection: the first call of `collection()` does, or a scan for which DirectWrite gives no list. Elsewhere the first scan builds it and lists its files. craft-ui's font fallback queries the same collection on every system. On Linux and FreeBSD each build loads fontconfig's fonts twice, once through fontique and once to list the files directly. If fontconfig has no fonts, the build leaves out fontique's system fonts. The collection is kept until a refresh, and on Linux and FreeBSD so is that file list. A rescan builds a new collection, on Windows only when there is one already. `system::generation()` tells holders of an older clone to take a new one.

## Try it

```sh
cargo run -p craft-font-catalog --example fonts             # counts, folders, faces outside them
cargo run -p craft-font-catalog --example fonts -- Arial     # a family's faces
cargo run -p craft-font-catalog --example fonts -- --watch   # report fonts installed or removed
cargo run --release -p craft-font-catalog --example launch_time   # time the font lookup, with and without a saved list
cargo run --release -p craft-font-catalog --example quit_during_scan   # count how processes end that quit during the scan
```
