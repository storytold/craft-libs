# craft-print

Submit a print-ready PDF to the system spooler. Used by PdfCraft and DesignCraft;
there are no dependencies on either app or on a UI framework. Requires Rust 1.95.

```rust,no_run
let job = craft_print::Job { title: "Report".into(), ..Default::default() };
let receipt = craft_print::submit(&pdf_bytes, &job)?;
```

The caller generates the PDF, checks document permissions, and handles page selection,
imposition, marks and bleed. This crate discovers printers, exposes CUPS driver options,
opens Windows printer preferences, takes a Windows driver's own settings for one job, and
submits jobs with copies, collation, duplex and color.
`command_preview` returns diagnostics without creating files or starting a process.

For **manual two-sided printing**, `manual_duplex::plan` splits already-imposed sides into
one-sided passes. It preserves a blank final back when needed, reverses back order for the
reloaded stack, and flags backs that need a half-turn. The caller assembles each pass PDF,
submits it one-sided, and asks the operator to reload. Track spooler replies with
`manual_duplex::Phase`: a known early back-pass failure offers the backs again. If any
output may have been accepted, ask the operator to check the stack before another job.

The [print acceptance matrix](docs/acceptance.md) has repeatable queue cases and checks for
captured output.

- **macOS/Linux:** CUPS `lpstat`, `lpoptions` and `lp`. Jobs stream through stdin. Exact-size
  sheets use IPP `print-scaling=none` and the older `fit-to-page=false`; `fit-to-page` alone
  does not override a queue's `print-scaling-default`, and IPP Everywhere's `auto` shrinks a
  paper-sized sheet into the printable area (A4 with 3 mm margins at 97 %,
  storytold/pdfcraft#7207). Shrink-to-fit uses IPP `print-scaling=auto-fit`.
- **CUPS media:** `cups::media_catalog` looks up the selected queue on a worker. It uses
  dimensions and labels from a local PPD, media choices from `lpoptions`, and IPP
  media attributes for local queues without a PPD. For a remote queue it can supplement
  `lpoptions` with the installed `ipptool` client over TLS at the scheduler selected by
  `lpstat -H`. The catalog uses the credentials libcups can access without interaction.
  If stock `ipptool` cannot answer an authentication challenge without a terminal, the bounded
  query leaves the client-visible paper choices available. `cups::media_catalog_at` queries an
  explicitly selected IPP endpoint.
  The catalog lists fixed choices in points. When structured IPP media describes several
  roll widths, each retains its own allowed lengths. A fixed key or `MediaCatalog::custom_media`
  can be sent as `Job::options`'s `media` value through `lp`. Submitting a media choice
  from this catalog requires the `lp` transport.
- **macOS paper tray:** a job whose options name no `InputSlot` also sends `AP_D_InputSlot=`,
  the system Print dialog's Paper Feed: Auto Select. Without it CUPS uses the PPD's default
  tray, and a printer whose default tray is empty holds the job while CUPS reports it completed
  (storytold/pdfcraft#3752). A tray the job names wins, as does one in the user's `lpoptions`
  defaults, which `lp` adds to every job. `apply_queue_defaults` puts the same choice in the
  driver's tray option: `AUTO_SELECT` (an empty keyword, which `lp_args` never sends), labelled
  "Auto Select", first and as the default unless the user's defaults name another tray. Options
  listed by `lpoptions` because no local PPD gives any don't get this choice. Apps
  may show their own translation of the label. Other CUPS builds don't know `AP_D_InputSlot`,
  so Linux jobs are unchanged.
- **Flatpak:** the Freedesktop runtime has libcups but not `lpstat`/`lp`/`lpoptions`, so the app
  bundles them (the apps' manifests build them from CUPS as a `cups-client` module). What each
  piece is for:
  - `lpstat` and `--socket=cups`: the printer list. Without either it is empty, and a missing
    `lpstat` is logged.
  - `--system-talk-name=org.freedesktop.Avahi`: driverless network printers (`lpstat -e`).
    Without it the list keeps the spooler's queues and loses only those.
  - `lp`: submitting jobs.
  - `lpoptions` and `--share=network`: driver options (`printer_options`). For a queue of the
    local scheduler they come from its PPD in `/etc/cups/ppd`, and `lpoptions` marks the current
    choices. When that PPD gives none of them, as in a Flatpak, where the host's
    `/etc` is hidden, or for a queue on a remote server, the options and their choices come from
    `lpoptions -p NAME -l`. With CUPS 2.4.7 and only `--socket=cups`, `lpoptions` can't get the
    PPD ("No printer-uri found") and the list is empty.
  - `--filesystem=~/.cups:ro`: the user's default printer and saved options, and a server named
    in their `client.conf`. A network server also needs `--share=network`. A server named only
    in the host's `/etc/cups/client.conf` is invisible in the sandbox, as is all of `/etc`;
    `flatpak override --user --env=CUPS_SERVER=host:port <app-id>` names it for that one app.
  - A socket path in `client.conf`: Flatpak mounts the socket it chooses at
    `/var/run/cups/cups.sock`, so the manifests' wrapper around the tools points CUPS there when
    CUPS' socket is the one Flatpak chose, and fails when it isn't rather than reach another
    server. Server names and `CUPS_SERVER` are left alone.
- **Windows:** in this process, with no PowerShell, script or other program started, so
  printing works where App Control for Business or AppLocker enforce script rules. Printers
  come from `EnumPrinters` (local queues and `\\server\queue` connections) and the default from
  `GetDefaultPrinter`. `printers` also reads each driver's PrintCapabilities to report two-sided
  support, which can wait on the device (a networked printer in power save); `printer_queues`
  lists the same queues without asking any driver, so a Print dialog's list never waits on a
  device, and `two_sided(name)` asks the driver of just the printer picked. `printer_papers(name)` lists the papers that driver offers (its PrintCapabilities'
  page sizes; empty elsewhere, where `cups::media_catalog` lists a CUPS queue's papers). A job asks the
  driver too before it is sent; `submit_cancellable` with a
  `Cancel` token lets the app stop a job still waiting on it, and a cancelled job is never
  sent. A job is drawn as vectors by the in-box `Windows.Data.Pdf` with Direct2D
  into the XPS print API (the `winprint` crate), and copies, collation, duplex, colour, paper,
  orientation and "no scaling" travel in a PrintTicket that the driver validates first; a
  driver that would change the paper, orientation or scaling is refused before anything is
  sent. Paper is the driver's own option for the sheet's size (to 0.25 mm), preferring the one
  named like the standard size ("ARCH D" over a custom 24 × 36 in entry). Windows' ticket merge
  renames a driver's vendor namespace prefix (`brpsk` to `ns0000`) once the ticket uses one of
  its names, and a Brother driver then fails every page with `0x80040003`; the validated ticket
  is given the prefixes of the driver's own default ticket back (`ticket::respell`). This backend
  comes from storytold/pdfcraft#599 and #1132.
  A job has one ticket, so one paper and orientation. Sheets of the other orientation are
  turned back with `/Rotate`, so portrait and landscape sheets still print as one job. Exact
  size refuses sheets of different sizes and paper the driver lacks. Shrink-to-fit uses the
  driver's matching paper, else its default paper, and puts every sheet on it: a sheet that
  doesn't fit inside the paper's widest hardware margin is shrunk, a smaller one keeps its
  size, and both are centred. Both are done by appending an incremental update to the PDF
  (new versions of the pages that need it, the original bytes untouched); the crate reads
  only cross-reference sections, object streams and the page tree for this, leniently and
  with every size bounded. Encrypted PDFs can be turned but not reframed. Annotations on a
  reframed page are dropped; print-ready PDFs have them flattened. Nondefault or invalid
  `/UserUnit` is refused because the native renderer does not reliably honor physical units.
  Parsing caps cumulative cross-reference/object-stream records at 500,000, decoded streams
  at 16 MiB each and 32 MiB per job, and parsed nodes/tokens at 250,000/16 MiB per job and
  32,000/1 MiB per object. Files exceeding these limits return a clear error.
  Long-edge duplex is `TwoSidedLongEdge` and short-edge `TwoSidedShortEdge`.
  For Printer default, the selected Windows queue supplies its current DEVMODE. A two-sided
  default is sent explicitly only when that device supports automatic duplex. An accepted
  Properties ticket for the same queue or an explicit job binding takes precedence.
  Explicit bindings use `JobDuplexAllDocumentsContiguously` when it offers the requested standard option,
  otherwise `DocumentDuplex` when that feature offers that exact binding. Discovery and selection
  resolve option names against their in-scope namespaces, including the default namespace. Validation accepts either
  scope and rejects missing, changed or conflicting bindings before submission.
  When the driver exposes no usable duplex default, the ticket leaves it unspecified. Driver-specific defaults remain in Windows printer
  preferences (`rundll32 printui.dll`, the one process this crate starts, and only when asked).
- **PostScript printers on Windows:** `postscript::submit` sends a PostScript program that the
  caller made to the printer unchanged, so the named inks in it (a `CutContour` separation, spot
  colors) keep their names. `postscript::is_postscript` tells whether the printer takes one: its
  driver is `PSCRIPT5.DLL` or has a PPD file. The answer is `None` when the driver can't be read
  or is not installed on this computer. `postscript::prefetch` asks ahead of time while a Print
  dialog is open, and `postscript::resolve` names the default printer for both calls. The program
  sets copies, paper, tray and duplex; the driver's settings do not apply. If a job fails after
  it starts, the spooler is asked to delete it. The error tells when the spooler did not accept that
  request. An accepted request does not confirm that printing stopped: a printer set to print
  directly may print part of the job.
- **Browser/other targets:** discovery is empty and submission reports an unsupported
  platform; callers can offer PDF export instead.

Windows PDF jobs briefly use a file in a private temporary folder (random name, this user's only),
named after the job's title because the spooler shows it as the document name; the folder is
removed once the spooler has the job, on success and failure. Failed and canceled terminal
package statuses are errors, including failures received after every sheet was processed.
Before writing that file, the Windows PDF path gives embedded TrueType and OpenType fonts
distinct names so an installed font cannot substitute its glyphs for the subset's glyphs
(storytold/pdfcraft#3132). The spool copy preserves the fonts' glyph numbers and encodings.
Encrypted PDFs and font programs that cannot be rewritten keep their original names.
A PostScript job uses no file, and `postscript::submit` returns once the spooler has the job,
without following it to the printer.

The Windows spool copy also tiles large image XObjects below the renderer's 2²²-pixel
downsampling threshold before renaming embedded fonts. It keeps the original sample depth
and dimensions. Unsupported codecs, incompatible masks, resource-dependent colour spaces,
and jobs beyond the preparation limits keep their original images.

For grayscale jobs, Windows can use a grayscale PDF spool copy prepared by craft-print.
The conversion covers device RGB and CMYK drawing operators, nested forms, and plain
8-bit device RGB images in uncompressed or Flate streams. The job still requests grayscale
from the driver. If a sheet uses paint the conversion cannot verify, such as a custom colour
space, pattern, shading, inline image, or annotation, the driver handles grayscale for the
whole job. A caller that has already made its pages grayscale can set `Job::grey_pages`.
The shared conversion skips caller-marked jobs and keeps the existing ticket checks for them.
PdfCraft's older best-effort copy can set `grey_pages` while unconverted paint remains in
colour. Completing the PdfCraft migration requires setting the flag only after checking all
paint sources, or delegating grayscale to the shared path once it covers the necessary
content. A v3 transparency-flattening step must preserve the grayscale result.

`Job::windows_route` set to `WindowsRoute::GdiRaster` sends a Windows job through winprint's
`GdiPdfPrinter` instead of the XPS print API. Each page is drawn as a bitmap of at most 300 dpi on a
GDI printer DC created with the ticket's DEVMODE, at its own size from the sheet's corner. The route
is for a printer whose driver does not render XPS (`xps_driver(name)` is `Some(false)`) and refuses
jobs on the XPS route. A job for a driver that renders XPS, or whose driver type can't be read, is
refused before anything is sent. The route is chosen before submission: a job that fails on one route
is never sent again on the other. The ticket goes through the same driver validation as on the XPS
route, and the DEVMODE it converts to is converted back and checked for the same paper,
orientation, scaling, copies, collation, sides and color. Each job is followed in the spooler:
submission returns once the spooler reports it printed or sent to the printer whole. A job deleted
before that, a job that leaves the queue with neither status, and a job the spooler reports nothing
new about for two minutes are reported as `Failure::OutcomeUnknown` with the job's ID. A document
that can't be opened, a ticket that can't become a DEVMODE, a printer DC that can't be created and
a failed `StartDoc` are `Failure::NotSubmitted` for the first copy; every other failure is
`Failure::OutcomeUnknown`. The output is raster: text and vector art reach the printer as pixels, so
the route does not suit cutters, engravers or plotters, which follow vector paths.

`submit_drawn` prints sheets the application draws itself. The application implements
`SheetPainter`: `open` gets the PDF as it will print, and `paint` draws one sheet into the page
through `rgb::Document`, as an enhanced metafile (`play_metafile`) or as pixels. The driver gets the
metafile's lines and curves as vector calls, so an engraver, cutter or plotter can follow them. The
job is sent with the driver's DEVMODE, not a PrintTicket. craft-print starts from the settings chosen in the
driver's dialog, or else from the user's own settings for the printer, and sets the public fields
for the paper, orientation, sides and color of the job. It also sets a scale of 100% and one page
per sheet where the settings have those fields. The driver completes them before anything is sent. The job is refused when no paper of the sheet's
size (to one point) comes back, when the driver drops the two-sided or color setting, or when it
scales the job; with shrink-to-fit the user's own paper is used when no paper of the sheet's size
does. A driver can keep options such as a booklet or several pages on a sheet in its private
settings. Those stay as the user chose them. The application draws
every copy, so the driver is asked for one. Several pages on a sheet, binding or stapling would then
join the copies. For more than one copy craft-print has the driver convert the settings to a
PrintTicket, and refuses the job when the ticket has one of these options, when its settings for the
sides contradict each other or name a choice craft-print does not know, or when it cannot be read.
When neither the ticket nor the driver's DEVMODE has a setting for the sides, the copies count as
one-sided. An option that the driver reports only under
a name of its own is not found. `submit_drawn` returns once the spooler has the job. An
error before the spooler job exists is `Failure::NotSubmitted`; every later one is
`Failure::OutcomeUnknown` with the job's ID.

`cargo run -p craft-print --example draw_through_gdi -- "Printer"` draws a test sheet of lines this
way.

`draw_refused` prints with `submit_drawn` a job that `submit_cancellable_with_receipt` refused. It
draws the job only when the failure is `Failure::NotSubmitted`, the job was not canceled, and
`xps_driver(name)` is `Some(false)`. Otherwise it returns the failure it was given. An application
calls it itself; the other submission functions never do. The failure is `Failure::NotSubmitted`
when Windows does not create the XPS job for the printer or its PDF renderer is missing. Until
Windows is asked to create the drawn job, the same `Cancel` stops it.

A missing completion notification times out after two minutes after the native print control
is closed and requests cancellation. Calls into a driver and interactive output-file dialogs
are not covered by this notification timeout. Windows answers when the job is in
the queue ("spooled 3 sheet(s)"): a paused queue or an offline printer keeps it there. CUPS jobs
never use a PDF temporary file. Printing is synchronous; UI callers should submit on a worker.
`submit_with_progress` reports `(processed, sheets)` before the first Windows sheet and after
each sheet is successfully added to the native print job. These are source PDF sheets, excluding
copies and duplex; the events describe sheet processing, and do not confirm physical output.
The callback runs on the thread calling submission, can capture non-`Send` state, and should
return promptly. It is never retained. Keep waiting for the final `Result` even at full progress:
the job can still fail. `submit_cancellable` can cancel a job only until it starts reaching
the spooler (on Windows after craft-print's driver queries and preflight DEVMODE conversion;
with CUPS before `lp` starts); a job already being sent completes. On Windows, winprint repeats
the DEVMODE conversion after that boundary. Cancellation is already unavailable during this
repeat, so a driver that stalls there can still block submission. CUPS reports no progress.
UI callers must forward events to their own progress state; adopting the API alone does not
change an application's UI.
Receipts are backend messages, not portable job IDs. `Job::duplex = None` preserves the queue's
duplex default; `Some(Duplex::Off)` forces simplex. `Job::scaling` defaults to `Scaling::Exact`;
callers exporting arbitrary document sizes can choose `Scaling::ShrinkToFit`. Exact mode reports
a driver paper-size mismatch. On Windows `command_preview` describes the in-process job
(`xps-print`, then the printer and options as `key=value`) instead of a command line. The crate
does not make PostScript, separations, trapping or colour-managed device rendering.

The `color` feature adds application-managed colour (`craft_print::color`): the RGB and gray
ICC profiles installed on the system (`installed_profiles`, from the system's colour folders and
one level of subfolders, at most 2,000 files and 32 MB a profile), and `ManagedColor::convert`,
which converts sRGB page pixels into the chosen printer profile with a rendering intent and
optional black point compensation. Files are read only when they are regular files, checked
before and after a nonblocking open, so a FIFO or device named `.icc` can't hang the listing.
The app chooses the profile and renders the pages; the driver's own colour management should be
off for the job, or the pages are converted twice.

A `Proof` on `ManagedColor` makes the printer show a press condition: the colours go into a
`PressProfile` (an RGB, gray or CMYK profile that converts both ways; `PressProfile::builtins` lists
the built-in CMYK conditions) with the print's rendering intent, and from there onto the printer.
With `simulate_paper` the second step is absolute colorimetric, so the press's paper white and
black ink print as they are.

This conversion is optional and is only a change of pixel values: the pages leave the app already
in the printer's colour space. It is not colour-managed device rendering, which is the driver, the
spooler or the printer applying a profile and a rendering intent to a job it is sent; this crate
neither does that nor reports whether the device did. Without the `color` feature, or without a
`ManagedColor`, pages go to the driver as they are.

Windows shrink-to-fit refuses pages with annotations when their geometry needs fitting.
Callers must flatten annotation appearances into page content first. Exact-size printing and
rotation retain the annotations. This avoids losing printed comments, forms or other marks.
The Windows renderer uses viewer visibility. Native submission therefore accepts only plain
visible printable annotation flags (`F=4`); annotations without Print, with NoView, or with
other visibility/rotation flags require caller flattening. This prevents printing comments
that were marked nonprinting or omitting print-only marks. A visible Square appearance with
`F=4` was rendered in the Windows qualification fixture; other appearance types still need
their own fidelity checks.

Native Windows PDF submission checks the driver's validated copy count and explicit
simplex/duplex and grayscale requests before sending. Collation must be retained when both
the page count and copy count exceed one. A driver that offers one of these options and drops
or changes it is refused; select supported options or flatten grayscale into the print-ready
page content. A queue with no duplex feature accepts simplex. A queue with no colour feature
accepts grayscale. When the driver exposes no collation control for several pages, prints fewer
copies than the job asks for, or drops the copy count, craft-print sets the ticket to one copy
and arranges the copies itself. Collated copies repeat the document. Uncollated copies
repeat each sheet, keeping its front and back together. On duplex jobs an odd page count gets a
blank back wherever another sheet follows. If one job can't safely hold the ordered sheets
(for example, due to annotations, encryption, or finishing settings), craft-print sends collated
copies as separate jobs. It reports an error for uncollated copies before sending anything.
Without an explicit duplex request, the queue default applies. Without a grayscale request the
ticket names no colour, so the colour in the user's printing preferences (Properties…, or
Windows Settings) applies, black and white included. Single-page or single-copy jobs have no
collating order to check.

`driver_settings_dialog(&mut job, parent)` opens the job printer's driver dialog
([`DocumentProperties`](https://learn.microsoft.com/en-us/windows/win32/printdocs/documentproperties)),
modal to the `parent` window handle, for that one job: options craft-print does not set, such
as media type, print quality and the driver's own options. The dialog opens on the job's
earlier choices in it for the same printer, without the ones the job decides (below), when the
driver still reads them, else on the settings the driver gives a new job; either way with the
job's copies and collation. OK stores the settings in `Job::driver_settings` for that printer.
Cancel leaves the job unchanged, and so do settings the dialog returns exactly as it opened on
them: some drivers return OK from Cancel with the settings they were given. Earlier settings
the driver can no longer read are replaced even then. Some drivers read settings that set no
fields (a DEVMODE whose [`dmFields`](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-devmodew) is 0
and that has no private section) without an error instead of refusing them; such settings stay
on the job after Cancel, and after OK with nothing changed. craft-print keeps the settings in
the job only and does not save them as the printer's defaults (`open_printer_preferences` does
that). When the job is printed, Windows converts the settings to a PrintTicket
([`PTConvertDevModeToPrintTicket`](https://learn.microsoft.com/en-us/windows/win32/api/prntvpt/nf-prntvpt-ptconvertdevmodetoprintticket)),
craft-print removes from it what the job's own ticket decides, and merges the job's ticket
after it. The dialog's copies, collation, paper, orientation and scaling are removed, and so
are its pages per sheet, binding (booklets included) and poster features. Its two-sided choice
is removed when `duplex` is `Some`, and its color when grayscale is on. A grayscale job's dialog
opens on grey (the grey option the driver lists, and a monochrome DEVMODE), and its settings
are converted with their public color (`dmColor`) set to monochrome, so a vendor's own color
mode kept in them cannot print the job in color; a driver that offers grey and still returns the
job's ticket in color is refused, even when the pages were already made grey (`grey_pages`).
The dialog does not open on the job's two-sided choice, so when the job later leaves that choice
open, the dialog's settings decide it; grey kept in the dialog does the same once grayscale is
off. `driver_settings_dialog_choices` returns the color and two-sided choice of the new settings
(`DriverChoices`, also `DriverSettings::choices`), so an app can show them in its own Grayscale
and two-sided controls. `driver_settings_dialog_sheet` returns the paper and orientation the user
changed in the dialog (`DriverSheet`: the upright paper's size in micrometers, and whether it is
turned), so an app can set its own paper controls to them. What the dialog returns as it opened
on it is `None`, and the size is also `None` when the driver names a paper that it does not list
and gives no size. The driver's other options, vendor options and private
settings included, are kept, so a driver that also keeps pages per sheet in its private
settings can still apply it from there. The dialog's borderless choice is kept too, and on a
driver that enlarges the page for borderless printing it changes the printed size. The checks
above still run on the ticket the driver validates; they read the validated ticket, not the
driver's private settings. The job is refused when the driver replaces the dialog's media type,
resolution or print quality while it validates the job's ticket, which it can do when one
conflicts with the job's paper. Settings are used only on the printer whose name they were
chosen for: Windows may replace settings meant for another printer with defaults.
`command_preview` marks them as not used when the job, or the default printer for a job that
names none, is another printer. It does not ask the driver to read them, and it lists two-sided
printing and color that the job leaves open as the dialog's settings or the default. An error
names the step that failed: the printer, reading the driver's settings, the dialog (a driver
without one), the driver refusing the settings, or the driver replacing one of them.
`HAS_DRIVER_SETTINGS_DIALOG` is false and the call returns an error on other platforms, and CUPS
jobs ignore `driver_settings`. `examples/driver_settings_dialog.rs` opens the dialog for a
printer named on the command line and prints a one-page test sheet with the settings chosen.

`submit_cancellable_with_receipt`, `spool::Spool::submit_with_receipt` and the direct CUPS
`submit_with_receipt_at` expose queue evidence. An accepted receipt carries the native job ID
and status when available. An ambiguous failure can retain a receipt already received from the
queue, such as a request ID followed by a helper crash. Inspect the queue before resubmitting
an ambiguous job. Windows' currently pinned XPS wrapper supplies terminal HRESULTs and page
progress. The isolated backend also reports native process exit codes. The direct CUPS route
refuses driver settings and secure-print or held-job options it cannot represent.

`cargo test -p craft-print` tests CUPS transport (including pipe-sized jobs and refusal),
printer parsing, PPD options and argument mapping, and on every platform the Windows pieces that
need no printer: the PrintTicket, what is removed from the driver dialog's settings, the
dialog's Cancel, the checks on the driver's validated ticket and capabilities,
paper matching, job file names, and the PDF sheet reader and its update (classic and compressed
cross-references, turning, reframing, refusal, and thousands of truncated and corrupted files
that must fail without a panic). On Windows it also submits a mixed-orientation exact-size job
and a shrink-to-fit job to a temporary paused queue (inbox "Generic / Text Only" driver on
`LPT1:`) and checks each arrives as one job with all its sheets. The queue portion explicitly
skips if the driver or administrative rights are absent. Windows CI installs the inbox test
driver and sets `CRAFT_PRINT_REQUIRE_QUEUE=1`, making queue preparation/submission mandatory on
its runner. Ignored tests check a real printer by hand: `an_installed_driver_validates_the_ticket`
and `the_driver_dialogs_settings_leave_the_jobs_own_options` (`CRAFT_PRINT_TEST_PRINTER`; send no
job) and `an_installed_printer_prints_a_file`
(`CRAFT_PRINT_TEST_PRINTER`, `CRAFT_PRINT_TEST_FILE`, optional `CRAFT_PRINT_TEST_SCALING=shrink`
and `CRAFT_PRINT_TEST_DUPLEX=long`). Physical printer fidelity remains a hardware check.

The Workspace gate (`.github/workflows/workspace.yml`) runs formatting, Clippy and this crate's
tests on Windows, Linux and macOS. Its Windows leg installs the test print queue and runs the
spooler regression above with `CRAFT_PRINT_REQUIRE_QUEUE=1`; physical printer fidelity still
requires hardware verification.

Windows discovery reports driver duplex support in `Printer::two_sided` (a two-sided option in
the driver's PrintCapabilities); CUPS leaves it unknown. Explicit simplex/duplex choices that the driver
drops are refused before submission.

`windows_paper_catalog(queue)` reads one driver's default paper key, sheet sizes and printable
areas using the same serialized PrintTicket provider as submission. It reports up to 256 finite
sheets and measures the first 64. Use `WindowsPaper::conservative_margins` for a size-based
preview when several driver options share the same size, including a borderless option.
Request the catalog on a worker because a driver may take time to respond.

`windows_paper_sizes(queue)` lists the sizes in one driver's PrintCapabilities, up to 1024, with
sides under 1 inch included and no margin queries. A custom size, the PostScript custom size
included, is marked `custom` and has the size of the paper in the user's Printing Preferences, or
in the printer's defaults when Windows gives no preferences for the user. A custom size has another
paper's size while those settings choose that paper, and is left out when the driver gives no
usable size for them. A roll, which fixes one side, is left out when the settings' paper does not
have that side. Sizes with a side that is missing, zero, negative or over 200 inches are left out,
except a standard paper with one side missing or zero. It is listed at its standard size when a job on
that size prints on it: the driver's option is one of the Print Schema keywords for A0 to A5, Letter,
Legal, Tabloid, ANSI C to E and ARCH A to E, the known side is within 0.25 mm of the standard side
before and after rounding the standard side to the nearest hundredth of a point, the driver's name,
if it gives one, is that paper's, and no other option of the driver fits the size as well.
`windows_paper_catalog`, `printer_papers` and `windows_paper_choices` infer a standard size by
the same rule, and the paper choice has no `form`.
The result is `None` when the driver can't be read. Call it on a worker too.

Windows dependencies: the maintained [`winprint` fork](https://github.com/storytold/winprint.rs)
(BSD-3-Clause, pinned to an immutable Git revision, its PDFium-downloading `pdfium` feature off) and `winsafe` (MIT) hold every Win32 and WinRT call, so the crate keeps `unsafe` forbidden;
`roxmltree` reads PrintTickets and `miniz_oxide` inflates PDF streams. With its
`pdfium` feature off, `winprint` does not depend on `webpki-root-certs`. An app running `cargo deny` needs a license exception
for `webpki-root-certs` (CDLA-Permissive-2.0, CA list data) only when its audited graph contains
that crate (`cargo tree -i webpki-root-certs` with the audit's targets and features). An app whose audit
includes `winprint` needs an advisory ignore for RUSTSEC-2024-0370 (`proc-macro-error`
unmaintained, a compile-time proc macro of winprint's `fmt-derive`).

`craft_print::rgb` exposes the safe `craft-winprint-gdi` API for native driver settings,
printable geometry, RGB pages and caller-composed vector strokes. Applications retain
document layout, labels and print-mark composition. The shared transport validates
single-copy DEVMODE settings before emitting manual copies and checks GDI errors. Color policy
is explicit: application-managed/unmanaged RGB disables DC and old-style halftone correction
with `ICM_DONE_OUTSIDEDC`, reapplied after `StartPage`; driver-managed RGB uses `ICM_OFF`.
Vendor driver automatic color correction remains a driver setting and requires qualification.
Other platforms return `rgb::PrintError::Unsupported`. The Windows PDF backend and its existing
completion dependency pin are independent of this additional MIT OR Apache-2.0 API.

## Print settings and feedback (`ui` feature)

`craft_print::ui::State` holds the transient printer selection, copies, duplex and grayscale settings,
plus discovery and submission receivers. Hosts supply `Discover` and `Submit` workers; neither
the state nor the controls invokes an OS spooler or generates PDF content. Apps map `Settings`
to ``Job`` and own the Print action, page selection, preview and export behavior.

`State::run` polls the workers and draws `PrintPanel` over the settings, starting discovery on the first pass; apps
that draw their own dialog around the panel use it. `PrintDialog` is Photoshop's Print Settings: a preview of the
paper, printable area, image box and marks (when the app gives a `PrintSheet`; without one the dialog shows its
`message`), the panel, and the app's `PrintSection` rows (`ParamRows`), with Print,
Cancel and Done in the footer. Dragging the image box reports its total travel from the press in paper points as
`EditEvents`. The window is titled "Print Settings" ("Print" with `PrintLayout::Document`) unless the app sets
`title`. `HostedPrint` is the same dialog owned by a `DialogHost`. It holds no discovery closure: it asks with
`take_refresh` (the first pass and each Refresh) and the app answers with `listen`, passing `discover()` or its own
receiver, so a list that needs the app's session works too. `State::listen` takes the receiver and refuses while a
discovery or a job runs.

`PrintLayout::Stacked` (the default) stacks the printer panel and every section beside the preview.
`PrintLayout::Sections` puts the preset row, `PrintPanel` in `PrintPanelLayout::PrinterOnly` (the printer, Refresh
and, with `driver`, a Setup… button whose press is `PrintDialogOutput::setup` and `HostedPrint::take_setup`) and the
`header` rows above a list of the sections beside the shown one; the preview, its readout and the sheet step stand
under the list. The shown section is the dialog's memory unless the host binds it with `section`.

`PrintMode::PresetEditor` replaces the preset, printer and header rows with a Preset name field whose refusal
(`check_name`) shows under it; OK reads "Save Preset" and there is no Done.

`PrintPresets` fills the preset row: the presets, the held one (`[Custom]` shows while none is) and the built-in
names. The dialog keeps no store: the row's Apply, Create, Rename and Delete go to `PrintDialogOutput::presets`
(`HostedPrint::take_preset_events`) and the host answers with `HostedPrint::set_presets`.

A `PrintSheet` with `count(n)` more than one shows Previous, "{n} of {count}" and Next under the preview; a step is
`PrintDialogOutput::sheet` and `HostedPrint::sheet_index`. `outlines` draws each sheet's rectangle on the paper.

Automation lists `section`, `sheet`, `preset` and, in the editor, `name` beside the settings keys. `choice: "done"`
makes the next `confirm` answer Done; any other value is refused. `held_ok` keeps the dialog open until the app
answers its Print or Done with `answer_ok`, and the Done button files its answer for `take_ok` as `choice: "done"`
does; an `Err` shows its reason under the sections.

Apps render typed `Feedback` using their own translations. `poll` requests occasional repaints
while work is pending. Refresh disables submission until the new printer list arrives, preserves
a still-present selection, and otherwise chooses the system default or first available printer.
An empty or failed discovery cannot leave a stale printer ready to submit.

`ready` is false while a job is pending. `begin` refuses replacing an active job receiver;
dropping a receiver does not cancel a native job. Apps must test readiness before invoking the
host submit callback and keep active work alive when closing a window. Queue-default duplex is
represented by `None`, independently of explicit one-sided, long-edge or short-edge choices.
Receipts and backend errors remain unmodified data for the app to display. These controls work
on WASM too; browser PDF printing remains an app-owned service.
