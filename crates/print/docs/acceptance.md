# Print acceptance matrix

Record a case against [craft-libs#4859](https://github.com/storytold/craft-libs/issues/4859)
after inspecting what came out of the named queue. A successful submission is evidence about
the spooler. Record the emitted sheets or captured PDF before marking a print case passed.
Run the same cases through each application's Print command before migrating it.

## Run a case

From the repository root, build the opt-in example and list queues.

```text
cargo build --locked -p craft-print --example print_acceptance
cargo run -p craft-print --example print_acceptance -- list
cargo run -p craft-print --example print_acceptance -- submit first-three "Lab queue"
```

The example always needs an explicit queue and only submits the selected case. Use a test
queue. Start with small jobs and reserve the paper and device for `large` and `plotter`.
Use Letter for the small portrait sheets, with device scaling disabled. Set the intended
paper, tray, authentication, print quality and other device defaults before each run.
On Windows, append `--driver-settings` to exercise the per-job driver dialog, then
record the options selected in that dialog. The example uses the desktop PDF path.

The terminal shows the queue title for correlating with spooler records, the job's settings
and reported progress, and the final acknowledgement or error. For an app, browser or
sandboxed run, generate the same fixture without sending anything.

```text
cargo run -p craft-print --example print_acceptance -- fixture baseline source.pdf
```

| Case | Expected in the output |
|---|---|
| `baseline` | IDs 1, 2, 3, 4 in order. Red and blue swatches, two-inch scale bar, both corner marks and readable TOP and BOTTOM labels on each page. The queue's default duplex mode applies. |
| `first-three`, `third`, `last-two` | IDs 1–3, then ID 3 alone, then IDs 3–4 in three jobs. Inspect every face, especially the third face in the first job. On the reporting Windows v3 Konica Minolta C451i Universal PCL queue, begin with 600 dpi. Record driver version and run again at 300 dpi for comparison. Add the reporter's document if it is available and permitted to share. |
| `range` | IDs 2, 4. The example submits a preselected PDF. In an app, open `baseline` and select those pages in its Print command to verify the app's selection. |
| `long-edge`, `short-edge` | Two sheets with IDs 1/2 and 3/4. The backs read upright when flipped on the requested binding edge. Use portrait paper and inspect the physical backs. |
| `gray` | Four pages with both swatches visibly present and neutral gray. Compare with `baseline` on the same queue. Repeat with the driver dialog and choose Colour there to probe private driver settings overriding the job request. |
| `collated`, `uncollated` | Eight printed faces, in groups 1, 2, 3, 4, 1, 2, 3, 4 and 1, 1, 2, 2, 3, 3, 4, 4 respectively. |
| `large` | Exactly 104 ordered IDs and no blank pages. |
| `plotter`, `fit` | One ID on a 24 × 36 in page containing a 4096 × 4096 px image. For `plotter`, measure the exact sheet size and inspect all image tiles. For `fit`, use a queue whose largest supported paper is smaller, then verify the marks and the entire image fit proportionally inside the printable area. |
| `error` | Supply a deliberately nonexistent queue. The library must reject it and give an error. When verifying an app, also capture the user-visible error and the corresponding log entry. |
| `cancel` | A real queue name, a cancellation result and no entry with the run's title in the queue or spooler history. This case cancels before submission. Verify cancellation of an app's running job independently where supported. |

### Verify a held job on the Konica Minolta copier

Use the numbered synthetic PDF for all three comparisons. Record the Windows version, exact driver name and version, queue model, selected media and driver resolution. Use the same queue and driver for each comparison. Keep the PIN, full driver settings and screenshots of the authentication dialog out of reports.

Before submitting paper, you can isolate the Windows driver's DEVMODE → PrintTicket → DEVMODE conversion. Run both commands against the same installed queue. The first reads the queue default. In the second, select Secure Print in Properties and accept it. Neither command creates a print job.

```powershell
.\print_acceptance.exe probe-settings "Konica lab queue" --queue-default
.\print_acceptance.exe probe-settings "Konica lab queue"
```

Record only the comparison. `changed` or `removed` means the driver returned different private bytes; normalization can also change the bytes. `unchanged` means those bytes survived this conversion. `no-input-private-settings` means the input contained no private bytes. `cancelled-or-unchanged` means the dialog provided no new selection to compare. The app merges job options later, and the copier decides whether to hold the job. Verify those steps with the synthetic document below.

1. Open `numbered.pdf` in the browser that normally holds jobs. Select Secure Print in the driver's Properties, submit, and confirm the copier lists the job as held while its output tray stays empty. Authenticate at the copier and check the four numbered sides. Record this as the control.
2. Open the same file in PdfCraft. Choose the same queue, select Secure Print from Properties and repeat the observations. Record the app version or candidate revision. Repeat once after cancelling Properties to check the previously accepted choice in the same print draft.
3. Exercise the shared pipeline independently with the commands below. The first command lists the Windows queues. Replace the sample queue name in the second command with the exact installed name. Choose Secure Print in the driver dialog. Use the job title printed by the tool to match the job at the copier. Record whether it stayed held, when paper first emerged, and the page numbers after release. If a sheet emerges before authentication, record that outcome and end the Secure Print check.

```powershell
.\print_acceptance.exe list
.\print_acceptance.exe submit baseline "Konica lab queue" --driver-settings
```

For the separate blank-third-sheet report, use the same test queue at 600 dpi. Submit `first-three`, `third` and `last-two` as separate jobs. Record the physical page IDs from each and whether a sheet was missing or blank. Repeat at 300 dpi. For duplex, submit `long-edge` and `short-edge` and inspect the orientation of the back of each sheet.

### Verify captured PDF output

Use Python 3 and Poppler's `pdftoppm` on PATH. Pass IDs in expected output order.
The verifier checks count, order, marks, text ink, swatches and scale-bar coverage at
the intended sheet size. `--gray` requires neutral swatches and `--plotter` checks
exact 24 × 36 in geometry and samples the large image. Inspect `fit` output manually.

```text
python crates/print/examples/print_acceptance/verify.py captured.pdf 1 2 3
python crates/print/examples/print_acceptance/verify.py gray-capture.pdf 1 2 3 4 --gray
python crates/print/examples/print_acceptance/verify.py plotter-capture.pdf 1 --plotter
```

The source fixtures are generated by [fixture.rs](../examples/print_acceptance/fixture.rs)
from original labels, drawing instructions and a synthetic checkerboard under MIT OR
Apache-2.0. They embed no font or external artwork.

## Record results

Use one entry per case and queue. Check the underlying device or driver rather than inferring
physical output from a capture queue.

```text
Date / tester:
craft-libs revision / app and revision:
OS / sandbox or browser / backend:
Queue / printer model / driver name and version / v3 or v4 / connection:
Case / paper / DPI / tray / driver settings:
Job title or spooler ID / acknowledgement or error:
Expected and observed IDs, faces, order, content, colour and dimensions:
Evidence (capture or observation, error log for failures):
Result (pass, fail, blocked, or unsupported):
```

| Queue type | Duplex edges | Ranges | Large / image / plotter | Colour and gray | Copies and collate | Error shown and logged | Cancel |
|---|---|---|---|---|---|---|---|
| Windows v4 XPS including Microsoft Print to PDF | Virtual driver refused; hardware to check | Preselected PDF captured; app range to check | 104 pages and exact 24 × 36 in captured; physical output to check | Virtual colour captured; grayscale refused; hardware to check | Virtual collated capture passed, uncollated failed; hardware to check | Library refusal seen; app and log to check | Pre-send cancel observed; running job to check |
| Windows v3 GDI/PCL including Konica Minolta Universal PCL | To check | To check | To check | To check | To check | To check | To check |
| Windows PostScript | To check | To check | To check | To check | To check | To check | To check |
| Windows network, secure release, label and plotter | To check | To check | To check | To check | To check | To check | To check |
| macOS CUPS driverless, PPD and authenticated queues | To check | To check | To check | To check | To check | To check | To check |
| Linux CUPS native and Flatpak, with and without CUPS CLI | To check | Virtual queue captured a preselected range | Virtual queue captured 104 pages; plotter and images to check | Virtual queue captured colour; grayscale to check | Both copy orders passed on the virtual queue | Library refusal and log observed; app to check | Pre-send cancel observed; running job to check |
| Browser dialog and Save as PDF | Browser-managed | To check | To check | Browser-managed | Browser-managed | To check | Browser-managed |

For secure release, confirm the queue holds the job until authentication. For Flatpak,
record whether enumeration and submission work in the installed app, with its actual CUPS
socket permission and bundled tools. Without `lp`, record the refusal and the app's
feedback. In the browser run the app's normal Print path and verify the resulting
Save as PDF capture and any error feedback.

### Linux CUPS virtual queue

On a disposable Ubuntu 24.04 runner with a Rust toolchain, install the CUPS client, scheduler,
PDF filter and rendering tools. Build as the normal runner account.

```bash
sudo apt-get update
sudo apt-get install -y cups-daemon cups-client cups-filters python3 poppler-utils
cargo build --locked -p craft-print --example print_acceptance
bash crates/print/examples/print_acceptance/cups_capture.sh \
  "${CARGO_TARGET_DIR:-target}/debug/examples/print_acceptance" cups-capture-results
```

The script uses noninteractive sudo to run a disposable scheduler and read its capture
files. It creates unique temporary subdirectories under Ubuntu's standard CUPS paths,
where the installed AppArmor profile permits scheduler access. It starts its own Unix
socket and removes its scheduler state on exit. The harness and PDF verifier run as the
invoking account. The virtual queue writes to a local PDF file, which is retrieved after
the matching job leaves the active queue. The desktop example uses the installed `lpstat`
and `lp` programs. The queue's default is A4, with `--media Letter` requested per job so
the verifier can check Letter geometry. The virtual driver generates copies in its filters.

The result directory retains spooler IDs, logs, captured PDFs, verifier results, and
SHA-256 hashes. The script checks baseline colour, a prepared range, 104 pages, both copy
orders, missing-queue refusal and pre-send cancellation. Inspect results before updating
the matrix. Driverless, Flatpak, grayscale and physical duplex need separate runs.

The virtual driver comes with Ubuntu's cups-filters package. The private configuration uses
[CUPS file devices](https://openprinting.github.io/cups/doc/man-cups-files.conf.html) and the
[Ubuntu cups-filters PDF driver](https://packages.ubuntu.com/noble-updates/amd64/cups-filters/filelist).

The installed PPD confirms the fixture's A4 default. A separate client probe on CUPS
2.4.7 found that `lpoptions -l` failed to retrieve that PPD even with an explicit `-h`
for the private socket. Both invocations also tried `::1:631` after reading the advertised
localhost printer URI. The PPD was available over HTTP on the private socket itself.
On the shared catalog candidate, both `media_catalog` and its explicit IPP counterpart
reported A4 as the default and Letter at 612 × 792 pt. [Ubuntu catalog probe](https://github.com/storytold/vectorcraft/actions/runs/46970123364)

#### Ubuntu 24.04 CUPS virtual queue, 2026-12-02

Library candidate `fa63a22393bb03f40e33accbffa67c51465ee327` ran on CUPS 2.4.7 with
Ubuntu's Generic PDF Printer. The queue defaulted to A4 and each submitted job
requested Letter. Poppler verified Letter geometry, colour, registration marks and
scale on every captured page.

| Case | Captured result |
|---|---|
| `baseline` | 4 pages, IDs 1–4 |
| `range` | 2 preselected pages, IDs 2 and 4 |
| `large` | 104 pages, IDs 1–104 |
| `collated` | 8 pages, IDs 1, 2, 3, 4, 1, 2, 3, 4 |
| `uncollated` | 8 pages, IDs 1, 1, 2, 2, 3, 3, 4, 4 |
| `cancel`, `error` | Cancelled before send and nonexistent queue refused. Neither case added a job or produced a capture. |

The artifact contains the five PDFs, verifier logs and SHA-256 manifest. The private
scheduler shut down normally. [Ubuntu QA run](https://github.com/storytold/vectorcraft/actions/runs/46971356196) · [Capture artifact](https://github.com/storytold/vectorcraft/actions/runs/46971356196/artifacts/15654609783)

### Windows v4 virtual queue, 2026-12-02

Library revision `18ef25250134ae260d7d5073a320d1c762daaa7b`, Windows 11 Pro build 26200,
Microsoft Print To PDF driver v4 version 10.0.26100.4484 (`xps_driver = Some(true)`).
The temporary queue `Craft Print Acceptance 4859` used that inbox driver and a Local Port
named with an absolute PDF output path on the test VM. Queue defaults were Letter, colour,
and simplex. Each counted PDF was written by the queue and opened by the verifier.

| Case | Pages in → output | Result |
|---|---|---|
| `baseline` | 4 → 4, IDs 1–4 with colour marks | Pass |
| `first-three`, `third`, `last-two` | 3 → 3, 1 → 1, 2 → 2. Captured IDs 1–3, 3, 3–4 respectively. | Pass on v4 |
| `range` | 2 preselected pages → 2, IDs 2 and 4 | Pass for shared transport |
| `large` | 104 → 104, IDs 1 through 104 in order | Pass |
| `plotter` | 1 → 1 at 1728 × 2592 pt. Page ID, marks and large-image samples verified. | Pass |
| `fit` | 1 → 1 at 1728 × 2592 pt. Driver selected matching paper despite the Letter default. | Smaller-paper fit still to check |
| `collated` | 4 × 2 → 8, IDs 1, 2, 3, 4, 1, 2, 3, 4 | Pass |
| `uncollated` | 4 × 2 → 8. Expected 1, 1, 2, 2, 3, 3, 4, 4. Captured 1, 2, 3, 4, 1, 2, 3, 4. The spooler reported success. | Fail on this driver |
| `gray`, `long-edge`, `short-edge` | Requested printer settings were refused by craft-print's driver ticket validation. | Unsupported on this queue |
| `error` | 4 → no capture. The library identified the nonexistent queue and suggested refreshing the printer list. | Library refusal observed |
| `cancel` | 4 → no capture. The library reported cancel before submission, and the isolated queue had zero active jobs. | Pre-send cancel observed |

SHA-256 of the `large` capture is
`6e4f39e5b190550c8e2e119f4b0c629ba2943b3407059ebcdc6c816ef0580acd`.
SHA-256 of the `uncollated` capture is
`035184574a77172da431b9922f68c7fc3020bd3e2fa54232bc92aca37395a2b6`.

### Windows v4 grayscale output, 2026-12-02

The baseline above records the shared library before software grayscale preparation. A
second run on the same Windows test host exercised integration revision
`2d78336d7` with that preparation enabled. A disposable Microsoft Print to PDF
queue used a dedicated file port and Letter paper. Neither job supplied private
driver settings.

| Request | Independent capture check |
| --- | --- |
| Colour | Four pages in order (1–4), with red and blue source marks preserved. |
| Grayscale | Four pages in order (1–4). Both coloured source marks rendered with gray channels on every page. |

The colour PDF's SHA-256 was
`70c43c5bbcd3459062a8d8a3a52b7831f3bf4ee2cb3d0812cd7bdc47eb3cab2b`.
The grayscale PDF's SHA-256 was
`7e03873310a0f10ef189cf57e91828bc78da691133d14c4bb5ef39819cc24896`.
This fixture exercises device-colour vector marks. Coverage of the per-job driver
dialog, complex artwork and physical output is tracked separately in #4859.
