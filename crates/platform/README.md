# craft-platform

Small platform lifecycle services for Craft applications. Application state, settings, palettes,
document policy and native command routing remain in their current owners. Only the services a host enables
pull in heavier dependencies.

| Feature | Shared responsibility |
| --- | --- |
| default | Typed dialog outcomes; `PlatformText`; `open` (see below); no backend or toolkit. |
| always (not wasm) | `dialogs`: reserve waiting workers before eager UI-thread native picker creation; serial requests, failure delivery and completion wakeups. The backend factory belongs to the app. |
| `appearance` | `From<appearance::Reading> for craft_theme::SystemAppearance`, so a host hands the OS answer to `Base::resolve`. |
| `appearance` | Linux/BSD XDG desktop preference observation (colour scheme, contrast, reduced motion, GNOME's text scale, button layout, caret blink); light or dark mode, contrast, reduced motion and caret blink on Windows and macOS, and the text size on Windows; browser contrast and motion media queries; owned cancellable subscriptions, bounded reads/helper capture, legacy compatibility and reconnect. |
| `browser` | Wasm download pacing, link/object URL ownership, cleanup on setup failure or abandonment, and cleanup timer registration before clicking; the file picker and save. |
| always | `clock::Clock`: monotonic seconds (in a browser, enable `js` or `browser`) for animation, autosave and deadlines, with a manual mode tests set and advance; `monotonic_ms`, `unix_ms`. |
| `js` | On `wasm32-unknown-unknown`, use the page clock for timers and logs, and the browser locale and time zone through `craft-host/js`. The `browser` feature enables this automatically. Without `js`, these services add no JavaScript bindings. Other features such as `appearance` can still require JavaScript. The real `Clock`, `monotonic_ms` and `unix_ms` stay at zero, so a `WorkSlice` with a positive time budget never expires, so bound the work separately. A manual clock can still advance. |
| always | `pacing`: `FrameCap` (desktop frame-rate cap without vsync), `WindowVisibility` (shown or hidden), `WorkBudget`/`WorkSlice` (background work per call, paused or sliced while hidden). No egui. |
| always | The app log writes `log` records to standard error and `<dir>/<app>.log` with `RUST_LOG`-style filters (no filter raises the HTTP client's `ureq_proto::util` and `ureq::util` above debug, where it writes access tokens), rotation to `.1`/`.2`, per-instance logs while another instance runs, a size cap, and one line for each record (line breaks and control characters escaped). `logs::crash` provides the panic hook, crash log, last panic for the error window, and `catch`. The hook removes quoted text and paths and writes to standard error when no logger takes errors. Crash logs take at most 1 MiB a day in two files. Cleanup runs in `logs::crash::install` and with the first entry in a day's file. It removes files more than a week away. The files of the nearest other day with an entry stay at any age. On native targets, `AppLogger::log_paths` lists the logs of this run and earlier ones and `logs::crash::log_paths` lists the crash logs. `logs::crash::log_paths` is empty on the web. |
| always | `session::Session` and `SessionKeeper`: the documents open at the last quit and where the user was in each, stored in the app's settings (serde) for a "Reopen Last Session" preference; `to_reopen` skips what is already open; a stored list longer than 64 documents is cut. No egui. |
| `usage` | `usage::sample`: the process's resident memory and the memory it may still use (`MemorySample`, `None` when unknown), for the status readout's Scratch and Efficiency items. Linux reads `/proc`; other platforms return `None`. |
| `diagnostics` | `diagnostics::collect`: a one-time snapshot of the OS, processor, and RAM for an opt-in report on Linux, macOS, and Windows, with optional active renderer details supplied by the caller. `diagnostics::FactReader` reads more facts at the same time, each on its own thread and within a time limit (2 s by default): the macOS build number, a translated build, the package kind, Flatpak permissions, missing printing programs, the computer model, the virtual machine or container, the displays with usable area, scale, refresh rate and HDR, the Linux desktop with its version, and the portal versions. `FactReader::folder` tells the kind of place that a file is in (local, removable, network, cloud, portal, memory), its file system, free space, and whether it is read-only or not downloaded. A `Fact` without an answer in time is `NotAnswered`; while that question still runs, the next one of its kind is `NotChecked`. The reader does not collect serial numbers, user names, computer names, network addresses or paths as facts. The computer model is text the maker put in the firmware. The app's display list in `AppFacts` stands in when the system has no list (as on Wayland) or takes too long to answer. |
| always | `open::FileIntake` with `IntakeSender` (OS open requests, second-instance hand-over, the web host and `IntakeSender::dropped` and `quit` feed it; `open::apple_events` under `apple-events` on macOS): one queue, in arrival order, for files the OS asks the app to open (`open`, as `Intake::Open`), files it asks to open for one of the app's own actions such as combining (`open_for`, as `Intake::OpenFor` with the action's name; made absolute and sorted like `open`), files that arrive as bytes with no path (`open_bytes`, as `Intake::Bytes`), files dropped on the window (`DroppedFile`, `DropTarget`: canvas, tab strip or window) and the OS asking the app to quit (`Intake::Quit`). Each batch stays separate, empty input is ignored, and every sender call wakes the UI. `natural_cmp` and `same_file` for opening order and duplicates; `reveal` (on the caller's thread; on Linux and BSD it can wait up to 2 s for the file manager, so hosts run it on their `Jobs`), `open_external` (on the web, a new tab without `window.opener`), `open_url_with` (a URL in a chosen browser; on macOS and in a Flatpak sandbox it can wait about 2.5 s for the launcher to refuse, so hosts run it on their `Jobs`), `open_with` and `is_application`; the shared open-error texts. No egui. |
| always | `autosave::Autosave` (due documents, results by revision and failed discard retries). On `wasm32-unknown-unknown` without `js`, the clock never reaches a scheduled deadline. Call `autosave_now` before `due` to request a save. `recovery_dir`, `adopt_legacy_recovery` and `RecoveryStore`: the recovery folder of copies with a JSON sidecar each (`RecoveryEntry`, the fields craft-ui's `RecoveryDialog` lists), `AUTOSAVE_FAILED`. The app serializes its documents. |
| `clipboard`, `clipboard-system` | `clipboard` has no system crates: `Clipboard`, `EventClipboard` (with `LateOffers`), `MemoryClipboard` and the probe. `clipboard-system` adds `SystemClipboard`. `clipboard::Clipboard` over a `ClipboardBackend`: every copy and paste goes through it, with size limits (`ClipboardLimits`, `TooLarge`), a fence that keeps synthetic (automation) input from replacing what the user copied, and `holds_ours` to tell the app's own copy from another app's. `SystemClipboard` (arboard) reads text, HTML, RTF, SVG, PDF, an enhanced metafile (Windows), an encoded PNG, one bitmap and copied files, and writes one offer; `EventClipboard` is the browser's, fed from paste events (`flavors_from_event`). `EventClipboard` keeps an offered paste for the pass it was offered in and counts passes itself (the pass clock the host gives it), so a menu Paste in a later pass finds nothing and the app has nothing to call at the end of a pass. A write reports which flavor the backend wrote; `holds_ours` asks the backend's owner marker first (`ClipboardBackend::owns`) and compares that flavor's content only when the backend cannot tell. The web writes only the best flavor (eframe makes each copy command its own `navigator.clipboard` write, so a second replaces the first). `has` and `formats` never read or decode: they list the formats on offer (`offer::formats`: Windows' and macOS' formats, Wayland's MIME types, X11's `TARGETS`); a bitmap counts only as `image/png`, the one arboard reads on Linux. On Windows and macOS, `has` of `image/png` means an encoded PNG on offer, not any bitmap (`image/*`), and RTF, SVG, PDF and PNG are looked up by the one format a read takes, so they are found past the formats listed. RTF, SVG, PDF and PNG, and text and HTML on every platform but Windows, are read in `try_read_later`'s closure, off the calling thread. `ClipboardProbe` asks a second handle on a worker thread whether Paste has anything, so a slow owner never stalls a frame. Bitmap reads give straight RGBA8, not PNG: the `BITMAP` and `RGBA8` reads return an `image/x-rgba8` flavor (width and height as little-endian `u32`s, then the pixels) and `read_image` returns `ClipboardImage`; an `image/png` read takes the encoded bytes the clipboard holds. `SystemClipboard::decoder` takes the app's PNG decoder for writes, which make the platform's bitmap formats from pixels. A write puts every flavor it has a format for on the clipboard as one offer, in the caller's order: text, HTML, RTF, MathML, SVG, PDF, an enhanced metafile on Windows, the bitmap (as PNG, with a TIFF on macOS and `CF_DIBV5` and `CF_DIB` on Windows) and copied files (file URL items on macOS, `CF_HDROP` on Windows); where a platform has one PNG type it holds the first of the caller's PNG and pixels, the pixels encoded on Windows, Wayland and X11. RTF, SVG and PDF are read on all four (PDF on Windows under the `Portable Document Format` and `application/pdf` names, on macOS from Apple's PDF type too); a bitmap offered only as `image/jpeg` or `image/bmp` on Wayland reads as `None`. App types (registered `ClipFormat`s, with `CRAFT_OBJECTS`) are written as given beside the other flavours or alone and read back by MIME type, on all four, under the format's macOS pasteboard type and Windows format name and its MIME type on Wayland and X11; a MIME type that is neither registered nor one the crate names is left out of a write; reads defer them like SVG and PDF, and `ClipboardLimits::app_bytes` (128 MiB) caps them on a write and on a read. |
| `drag-out`, `drag-out-system` | `drag_out`: a drag from the app's window to another app. `DragOut` takes the `ClipCopy` a Copy would write, a picture that follows the pointer (`DragPicture`), the app's PNG decoder and a callback for the end; `DragSource::start` starts it from a window's `raw-window-handle` while the primary button is held. Only copying is offered, and the app's own windows take nothing. A receiver gets the names and bytes a clipboard write uses. `CopyPart::Later` parts are made when their format is asked for, once; a list of copied files is made at the start. The system takes the button's release, so the app ends its own press only when `start` returns `Ok`. `drag-out` has no system crates: the types, `DragError` and `MemoryDragSource` for tests. `drag-out-system` adds `SystemDragSource` (macOS; on other native platforms `is_supported` is `false` and `start` answers `NotSupported`; not built for the web) and `Flavor::files`. It does not turn on `clipboard-system`, so Linux and BSD builds need no Wayland or X11 libraries for it. |
| always | `watch::FileWatch` and `Changed`: open files and folder listings that changed on disk. One worker thread (`craft-file-watch`) compares each file's metadata (`FileStamp`) and folder entry names and sleeps while nothing is watched. With `watch-events` (on by default; `notify`: ReadDirectoryChangesW, inotify, FSEvents, kqueue) it looks when the system reports a change in a watched file's folder and every 2 s besides (`BACKSTOP`, for network drives and dropped events); a folder it can't watch, and a build without the feature, are looked at every 250 ms; a changed file is reported once it has settled and, with `ReadPolicy::Whole`, looks complete. The app's own saves are recognised by `known_now`, which also takes a SHA-256 digest of the version's bytes on a thread (`craft-file-digest`), and `wait_for_digest` waits for that digest; `known_stamp_only` records a save's stamp without reading the file (a write-only grant), so without the saved bytes any later change of stamp is a difference; `check_disk` answers at Save time (`DiskCheck`), comparing a file whose stamp changed with those bytes on a thread (`craft-file-compare`), so the same bytes put back by a sync client are no change; `disk_differs` is the synchronous answer; `take_changes` runs on the frame the worker's `Wake` asks for. |
| always (native) | `default_app::make_default`: the Preferences button that makes the app the system default for its file types. Windows opens Settings › Default apps (`SettingsOpened`), Linux and BSD run `xdg-mime default` (`MadeDefault`, refused inside Flatpak or without an installed desktop entry), macOS answers `Unsupported`. `path_from_arg` and `rejoin_split_paths` read the paths a launcher hands the app. Only a button may call it. |
| always (native) | `temp::TempDir` and `TempFiles`: private temporary folders created exclusively for the user only (mode `0700`, on macOS without an inherited access control list; on Windows an access list of the user and SYSTEM only), named with the process id and a counter, removed on drop. `TempDir::create` also creates a file in the folder that way (mode `0600`, `create_new`). `TempFiles::create` returns a path in a new folder for a file the caller creates. |
| always (native) | `owner_only`: files only their user can read on Windows, as mode `0600` makes them on Unix. `restrict_to_owner` gives a file an access list of the user and SYSTEM only, `create_private_dir` and `create_private_file` create a folder or file with that access list from the start, `open_new_private_file` opens such a new file for writing, the functions whose name ends in `_where_kept` create an ordinary file or folder on a volume that keeps no access lists (FAT32, exFAT), where the others fail, `restrict_to_owner_where_kept` makes an existing file or folder private and leaves it as it is on such a volume, `read_with_sddl` reads a file with its security descriptor through one handle, `sddl_of_file` reads the descriptor of an open file, and `foreign_access` says why a descriptor is not the user's alone. They call the Windows security functions in this process through `craft-win32` and start no other program. On macOS, `remove_access_list` takes the access control list of a file or folder away, `restrict_to_owner_where_kept` also takes the mode bits of the group and others away, and `create_private_dir_where_kept` creates a folder with mode `0700` and none. The module is the crate [`craft-owner-only`](../owner-only/README.md). `runs_at_high_integrity` reads the integrity level from the process's access token the same way. |
| always | `PlatformText`: a user-visible message of a platform service (id, English text with `{name}` placeholders) that the app looks up in its own catalog. The open, clipboard, drag-out, watch, default-app and temp services and craft-dialogs' save flow use it. No words table lists them yet, so the missing-translation list does not show them. |
| `screen` | Screen capture for the screen colour picker (`craft_platform::screen`). |
| `apple-events` | Apple Events requests on macOS (`open::apple_events`): open-documents and quit, through `craft-appkit`. GetURL is not taken. |


## Autosave when the clock stands still

If a host passes the same instant to `due(now, docs)` on every wake, it never reaches a future
`deadline()`. With autosave enabled, the app must schedule saves and retries using its own timer
or events. On each scheduled wake, call `autosave_now()` and then `due(now, docs)` with the current
documents. Process both the `save` and `discard` lists.

Report each write through `finished` and each recovery copy removal through `discarded`.
After either fails, schedule another pass. It retries a write if the document still needs saving
and a removal if the document is still clean or closed. Pass an empty document list if the last
document has closed so cleanup can still run.

## Native dialogs

`dialogs::wait_prepared(create, deliver)` reserves the worker first. Call it on the native UI thread.
`create` must call `pick_file`, `save_file`, or the equivalent backend method **before returning its
future**. Putting that call inside an async block delays native sheet creation until the worker
polls it. Worker reservation failure never opens the sheet. No live picker has a timeout.

`NativeDialogs<Request, Answer>` provides an optional serial queue. Pump it on the event-loop
thread before consuming answers and after code that can request a picker. Replies become visible
only after the pump releases transport ownership, so a continuation can enqueue the next picker.
Dropping a stale reply does not release the actual picker. A host-specific preflight is optional;
it runs off-thread and must be bounded. Unknown capability permits a picker. Proven absence may
request an application-owned fallback. Custom save-format sheets and portal choices remain intact.

`Outcome::Selected`, explicit `Cancelled`, `Failed` and `Indeterminate` have different evidence.
An rfd `None` is `Indeterminate`; it cannot prove user cancellation rather than backend failure.
Disconnected workers are failures. Apps own localization, document identity/revision checks, filters,
actual save receipts, chained continuations and the decision to close.

Retain the actual parent window through queued requests, preflight, the native picker AND any
unconsumed application continuation. A close request that arrives meanwhile never grants permission to
discard work: the app runs its normal close policy again afterward.
`appearance::Watcher` caches the desktop preference and wakes only on changes. Subscription precedes
the first read. ReadOne/legacy Read, the standard namespace and GNOME fallback are handled together;
on GNOME the "default" (Light) setting and portal value 0 read as light; elsewhere 0 is no preference.
Malformed values retain the last valid answer, and explicit no-preference clears it.
`SystemReader::read()` gives colour scheme, contrast and reduced motion in one call on every target: the watcher on the desktop, the browser's contrast and motion queries on the web, and the colour scheme the host reports from its windowing integration (`report_theme`). On Linux/BSD the watcher's answer wins where it has one. On Windows and macOS a report counts at once (on Windows, one that differs from the report before; the first counts only where the watcher has read no mode) and stands until the watcher's next read, at most a second later: a window fixed to light or dark reports no change of the system's mode, so the watcher reads it from the system (`UISettings`' text color, the user default `AppleInterfaceStyle`). `SystemReader::generation()` rises on each change a source reports (the watcher's theme, contrast or motion, a reported theme), the change notice the craft-ui runtime and apps re-resolve themes on.

`Watcher::wait_first(timeout)` blocks until the first answer, a known absence, or the timeout (about 250 ms in an eframe creator), so the first frame uses the desktop theme. Disconnection
retains the last valid value until a fresh answer. A later service owner triggers a reread; session
reconnection has bounded backoff. Dropping cancels asynchronous work and waits at most 100 ms
for acknowledgement, joining only an already-finished worker. A synchronously blocked OS call or caller wake callback can outlive
the watcher: that exceptional worker is detached and retains its resources until it returns,
possibly until process exit. Wake callbacks must be nonblocking. No per-helper reader threads
are created.

App-selected Light/Dark/System, custom palettes, window decorations and unknown-theme fallback remain
application policy. `set_active(false)` suppresses wake notifications while continuing to cache.
Four existing custom-palette service hooks retain their current signatures and receive change-only
notifications even in manual mode; they do not change the chosen palette.

`Watcher::button_layout()` is GNOME's `org.gnome.desktop.wm.preferences` `button-layout`, read and
followed on the same portal connection (ReadOne, then legacy Read; `gsettings` once when the portal
has no answer). It is the string as the desktop reports it, `None` until one arrives, and a change
runs the same wake callback. Malformed values keep the last one. `wait_first` does not wait for it.
`craft_window::policy::LayoutWatch` turns it into the caption layout; craft-window takes the string,
so it needs no D-Bus dependency.

### Contrast and reduced motion

`Watcher::contrast()` (`Contrast::Standard` or `High`) and `Watcher::reduced_motion()` follow the
portal's `org.freedesktop.appearance` `contrast` and `reduced-motion` keys. Reduced motion
combines the portal key, KDE's animation setting and GNOME's `org.gnome.desktop.interface`
`enable-animations`: any source that turns animation off wins. The portal's three keys (colour
scheme, contrast, reduced motion) are read beside each other, so `wait_first` returns with them,
and a change runs the same wake callback. `None` means no answer yet or no such key; where the
portal has none, the desktop's settings files are read (`appearance/files.rs`); the `gsettings`
fallback doesn't read them.
On Cinnamon and GNOME the desktop's own schemas answer contrast where the portal says no preference or
nothing, and reduced motion beside the portal. `gsettings` reads them, and the text size the portal has no
value for, off the UI thread: at the start, on each `set_active(true)`, and after the portal changed one
of them. A read that fails keeps the last answer, unless the portal's contrast changed since: then
the portal's answer counts, and the contrast is `None` when the portal has none.
On macOS and Windows a worker polls the system's contrast and reduced-motion settings once a second
(`NSWorkspace`; `AccessibilitySettings` and `UISettings`) and runs the wake callback when it changes. On the web, `browser_contrast()` and `browser_reduced_motion()` evaluate the
`prefers-contrast: more` and `prefers-reduced-motion: reduce` media queries on each call, with
no change notification.

### Caret blink

`Watcher::caret_blink()` and `SystemReader::caret_blink()` give a `CaretBlink`: how long a text caret shows, then
hides, or a steady caret where the user turned blinking off.

- Windows: `GetCaretBlinkTime`, once a second. `INFINITE` is a steady caret.
- macOS: the accessibility setting for a caret that doesn't blink (macOS 15 and later), then the user defaults
  `NSTextInsertionPointBlinkPeriodOn` and `NSTextInsertionPointBlinkPeriodOff`, once a second.
- GNOME: `org.gnome.desktop.interface` `cursor-blink` and `cursor-blink-time`, through the portal with its change
  signal. For a key the portal has no value for, `gsettings`, at the start and on each `set_active(true)`.
- Cinnamon: the same two keys of `org.cinnamon.desktop.interface`, read and followed the same way.
- Other Linux desktops and the BSDs: `gtk-cursor-blink` and `gtk-cursor-blink-time` in the user's
  `gtk-4.0/settings.ini` and `gtk-3.0/settings.ini`, at the start and on each `set_active(true)`. A file that
  can't be read keeps the values it last had; a removed file or key clears them.

`None` means no answer or a time no caret can blink at. craft-ui then uses `CaretBlink::DEFAULT`, 530 ms shown and
530 ms hidden. `CaretBlink::from_millis` lists the limits. A change updates the cache even while the watcher is
inactive and runs the wake callback only while active. It leaves `generation()` unchanged.

## Browser downloads

`PreparedDownload::{bytes,blob}` owns a detached anchor and URL until click or drop. Call `click`
with the application's positive URL lifetime; setup/attachment/timer failure releases resources
without clicking. Downloads share a page-wide pacer; a delayed click is scheduled before return.
Applications own names, MIME types, capture hooks and user activation. File System Access
and print iframe lifetimes remain separate. This service has no native filesystem semantics.

Browser picks requested by reference return handles without reading bytes. `browser_files::take_file`
removes the corresponding browser file from the page table for the importer to read.

## Integration

Enable only the services a host uses. Applications retain palettes, settings, document identity,
close policy, filters, names, MIME types and native command routing. Existing craft-settings,
craft-atomic, craft-print, craft-docpath and craft-quit remain canonical. `craft-window` owns
decoration selection and window-button layout; appearance observation here
do not choose a frame or draw an application header.
