# craft-scanner

Document acquisition from scanners: the [Mopria eSCL protocol](https://mopria.org/mopria-escl-specification)
over the local network, installed Windows scanners through `Windows.Devices.Scanners` or a classic TWAIN driver,
and SANE drivers on Linux through the system's `scanimage`. Not available on wasm32.

On Linux, install `scanimage` separately. The system's `/bin/cat` holds the driver's process group
during cancellation by waiting on a private pipe. It receives no scanner data. The driver starts
only after the group is ready. Neither program ships with this crate. `SaneJob::acquire` has
`scanimage` write its pages to a unique folder under the process temporary directory;
`SaneJob::acquire_in` lets an app choose an existing parent directory, for example one with an
independently enforced storage quota. Choose a directory in which no other user can rename or replace
the scan folder: its pages are read by path, and only that each is a whole PNG file is checked of what
is found there. The crate's limits apply to returned data: `scanimage` can
write past them between checks. The crate removes the folder when the scan ends, its marker last, so
a removal that stops part-way leaves a folder that still says whose it was, and the warning or
error names it if that fails. A driver still stopping then keeps its folder until no process of its
group is left; the warning or error says so. A `craft-scan-` folder left that way, or by a process that ended
first, remains under the chosen directory and may contain document files. The driver runs in its own
process group, which can include helpers that outlive `scanimage`, and does not end with the app. So
the app, a restarted one included, deletes such a folder only once `linux_scan::scan_folder_in_use`
says no: before the driver starts, the folder names its driver's group and the process that ran the
scan (a scan whose folder cannot be named does not start), and the function
answers yes while any process of that group runs, while that process runs if it is another one, as
another instance does until it has collected its pages, or when it cannot tell, as for a folder
written from another process namespace, such as another container sharing the directory, from another
system sharing it, or before this system last started. `linux_scan::scan_folder_from_another_boot`
says whether a folder's marker names another boot ID than the one the app sees now. That is no proof
of a restart: another system sharing the directory has its own boot ID, and so may a container, as
systemd-nspawn gives each container start a random one, while its scan still runs. Only an app that
knows neither uses the directory may take a yes to mean the folder was left before a restart and
delete it; any other folder stays protected. It asks the
system with an empty signal, which reaches another user's processes even where `/proc` hides them;
only "no such process" counts as ended. Within one
process, check only folders no scan of its own is still running in. A finished scan or query, a
clean one included, stops any member of its driver's group that outlives the driver. If the system does not show its
processes in `/proc`, a stopped scan's folder and device reservation are kept for the life of the
process. A folder left to be removed once its driver stops, which then cannot be removed, is named by
`linux_scan::take_unremoved_scan_folders` with the reason, once each.

- `discovery`: browses the DNS-SD scanner and printer services (`_uscan`, `_uscans`, `_ipp`, `_ipps`) over mDNS
  and lists them alongside installed scanners and printer queues. Advertised UUIDs apply only on the
  same link and host. Only an exact configured eSCL endpoint can join an installed scanner, and it does
  not bring other advertised addresses with it. Discovery excludes loopback routes. Browsing never
  contacts a scan service. Multicast discovery requires both route lookup and interface binding.
  The services and hosts it remembers are counted for each link, so records heard on one network
  cannot keep another network's scanners out.
  On Android the host must declare `android.permission.CHANGE_WIFI_MULTICAST_STATE` and hold a
  [Wi-Fi MulticastLock](https://developer.android.com/reference/android/net/wifi/WifiManager.MulticastLock)
  for the entire browse, releasing it afterward. Otherwise Wi-Fi can silently discard replies.
  It is available on Linux, Android and macOS. On other platforms, including iOS, BSD and Windows,
  `browse` reports `ErrorKind::Unsupported`, as it does where the system refuses to bind a socket to an
  interface (a Linux or Android kernel without the option, or one that keeps it for privileged
  processes). Use an installed scanner where available or pass
  a known local eSCL address to `Scanner::new`.
- `Scanner`: an eSCL client. `capabilities` reads the scanner's sources, colour modes, resolutions and scan areas
  without starting a job; `acquire` and `acquire_with_progress` run one job with the caller's `Settings` and
  return the received PDFs. `ScannerOptions` carries a private CA certificate for an `https` address, and what a
  model's finished-job image count counts (`ImageCount`), when the app knows it. The capabilities
  retain the supplying peer through confirmation and acquisition, including when an app reconstructs
  the client. If peers conflict, refresh capabilities and confirm the settings again. A client keeps
  the peer it first reached, so it does not follow a scanner to a new address. When the same scanner
  moves to a new address, or to select a replacement scanner, start with a new client, read fresh
  capabilities and confirm the settings again. The hostname remains available for TLS.
- `windows_scan` and `linux_scan`: the same capabilities, settings and progress events for installed drivers.
  Windows uses the system scanner API, and `twain` reaches a scanner whose driver is available only through
  TWAIN. `twain` loads the TWAIN manager the user installed (`TWAINDSM.dll`) from the app's own folder or the
  Windows system folder, never `PATH` or the working folder, at run time and ships, links and reads none of it.
  It is loaded by its full path, so one the app's process has already loaded from elsewhere is not used. A
  64-bit app can use only 64-bit TWAIN drivers. Each TWAIN session enters a single-threaded COM apartment, which
  some drivers need; listing and opening run on the calling thread, so call `twain::installed` and
  `TwainScanner::open` from a thread that is not already in the multithreaded apartment: on a thread that is,
  they return `Unsupported` and load nothing. Scans run on a thread of
  their own.
  A Windows scanner stores the device ID. Inspection, preparation and acquisition each open it on the
  calling thread. A thread outside any apartment joins the process's multithreaded apartment; a
  caller's own apartment is kept. This works on 32-bit and 64-bit Windows. Only acquisition submits a job.
  A failure Windows reported carries its code in `ScanError::windows_code` (and `WindowsScan::windows_code`
  when pages survived). Windows can report a failure as an unspecified error (`0x80004005`) with nothing
  scanned: ask the user to check the sheets and offer a retry rather than treating it as final.
  Opening a scanner that Windows refuses as busy or locked, such as one still finishing a cancelled job, is tried
  again for up to 30 seconds by default. `WindowsScanner::open_with_busy_wait` takes that wait, and
  `with_open_busy_wait` gives it to the reopen that `prepare` and acquisition make; zero makes one attempt and no
  retry, and a wait over 10 minutes is taken as 10 minutes. The pauses grow from 250 ms to 2 s. The wait is one
  budget counted from before the first attempt, and
  each attempt's own 10-second limit is cut to the budget left, so no attempt starts after the budget is spent. When
  it runs out, the last busy refusal is returned with the time waited, keeping its kind and Windows code; it is never
  reported as `Resting` or `Offline`. Cancellation is checked before each attempt, during each pause (at least every
  50 ms) and after an open that just succeeded, and `open_until` and `prepare_until` return `Cancelled` promptly.
  Cancellation and the timeout are cooperative: a driver call that cannot be interrupted is not a hard wall-clock
  limit. Only the opening is retried, and only for the busy and device-locked codes, and only while the open operation
  has not started or has ended. A warming-up scanner returns at once. The capability probes, configuration,
  submission and transfer are never retried, so no job is submitted twice; a busy refusal in those steps names the
  step, such as "while configuring the scanner". Opening a scanner, or preparing it, does not start or clear a rest,
  and success is not permission to submit: a later acquisition may still refuse with `Resting` or `CheckRequired`.
  `WindowsJob::acquire` creates a unique folder under the process temporary directory.
  `WindowsJob::acquire_in` lets an app choose an existing parent directory, for example one
  with an independently enforced storage quota. Keep it available until the driver stops.
  Choose a directory other users cannot write into: a scan file is opened as itself, and a link
  put in its place is refused, but nothing else is checked of a file another program wrote there.
  The crate checks the spool during transfer and at completion. Its limits apply to returned
  data. [Windows writes directly to the folder](https://learn.microsoft.com/en-us/uwp/api/windows.devices.scanners.imagescanner.scanfilestofolderasync)
  and can exceed those limits between checks or keep writing after cancellation. Applications
  that require a hard disk limit must enforce it separately for the process writing the files.
  If Windows still owns the job or cleanup fails, the warning or error names the scan folder under
  the selected directory. It may contain document files. A stop holds completed candidates through
  hard links in a separate `craft-recovery-` folder beside the original `craft-scan-` folder,
  under the same private parent. Ordinary scans remove these links; a later scan retries a failed
  ordinary removal in the same process. The scanning process holds each driver's scan folder open so that no other process can
  delete it, and Windows closes that handle when the process ends, however it ends. So an app, a
  restarted one included, deletes a left `craft-scan-` folder only once
  `windows_scan::scan_folder_in_use` says no. That answer says no process holds the folder now, not
  that Windows will write nothing more into it: Microsoft documents no such guarantee for
  `ScanFilesToFolderAsync`, so a folder deleted then can appear again, and is deleted the same way.
  A scan whose folder cannot be held does not start. A later scan retries failed deletions in the
  same process.
  After a failure of its own, such as a jam, Windows may delete the files it had completed before it
  reports the error: Microsoft documents that `ScanFilesToFolderAsync` deletes its transfer files upon
  failure and that the document is scanned again. Such a scan can return its error with no page.
  Read `WindowsScan::stop` for retained pages and `ScanError::stop_outcome` for a failed scan.
  The Windows job may finish, fail or remain unconfirmed after a cancellation request.
  A page saved before a stop stays in the scan when Windows' final list of files leaves it out, in
  its place among the listed pages; `warning` then says so, and the stop is not taken as cleared.
  It keeps that place when the list could be read only in part, too.
  A completed file that cannot be read as the stop is asked for, as while the driver still has it
  open, is read again once the job has stopped, or three seconds after the stop was asked for when
  Windows has not confirmed it by then. A page still unread is not among the returned pages.
  If the stop is unconfirmed and an eligible link may still hold an unread page, the warning or
  error names the separate recovery folder and the original scan folder. The original scan folder
  and scanner lease follow the normal completion watcher. Wait until
  `windows_scan::scan_folder_in_use` says the original folder is no longer in use before checking
  or copying the links. Only the existing completed candidates are linked, not arbitrary spool
  files. Known sizes and candidate counts are checked against the remaining return limits; a
  metadata I/O error may leave size unknown. If an unwanted link could not be removed, the
  warning says the recovery folder can also contain previously returned or over-limit pages.
  The completion count by itself does not prove a candidate is complete. Verify before importing;
  nothing is imported automatically. Delete the recovery folder manually when done. Do not
  automatically sweep `craft-recovery-` folders on restart: an unread-page handoff
  deliberately survives both future scans and process exit. It is not a retry of the scanner job.
  If the links could not be made, are gone, or the remaining return limits cannot accommodate them,
  the warning or error says no recovery link was retained. Recovery does not impose a disk quota.
  A file the final list cannot name is looked for in the scan folder only when the job completed:
  after a stop or a failure, a file the driver had not finished could be taken for it. Windows
  documents no promise that a completed job's folder holds only finished files, so a page taken
  this way is not a confirmed one: `warning` says the pages rest on Windows' count, and to check
  that each is whole.
  A final list that names no file, or fewer files than Windows counted as completed, does not cost
  those still in the scan folder: they are read before the folder is removed, each in its place
  among the listed pages, and `warning` says so. A counted file the driver has removed is not there
  to read, and a scan is given no warning for that alone.
  Pages kept after a stop, a lost job or such a list are the files Windows counted as completed,
  taken in the order they were created. Microsoft does not document that files complete in that
  order: a driver that finished a later file first could leave an unfinished page among those kept.
  The count names no file, so `warning` says when a scan's pages rest on it alone; a final list that
  names every kept page confirms them once each has been read again from the file it names, and
  nothing is said then. A kept page whose file is gone, or cannot be read again, keeps the warning.
  Only `StopOutcome::Cancelled` confirms cancellation of the operation. It does not prove
  the paper has stopped moving. Check the actual source before giving device guidance.
  If Windows cannot confirm a stop, the watcher keeps the device and folder reserved. After ten
  minutes it polls less often. An unreadable status can keep the reservation for the life of the process.

## Windows hardware check

Run once, on a Windows machine with the scanner attached, to produce the hardware receipt for a pull request:

Procedure, from a clean checkout of the commit under test:

```text
git status --porcelain            # must print nothing: the tree is clean
git rev-parse HEAD                # the full commit id to pass below
cargo run --locked -p craft-scanner --example wia_hardware_check -- [part of the scanner's name] <full commit id>
```

`--locked` builds the dependencies the lock file pins. The revision may also come from `CRAFT_SCANNER_REV`. Without an
exact commit id the receipt says "not recorded" and cannot pass. The author passes the commit id that `git rev-parse HEAD`
printed for the clean tree, and shares only the block between the `=== WIA hardware check ===` and `=== end ===` lines.
The scanner is chosen by part of its name, or by number. The receipt shows the scanner's model and a shortened SHA-256 of its device
id, not the id, and no full folder path. The id is hidden before the scanner is opened, and every line the run prints,
including driver warnings and errors, has the id and the folder paths replaced, so a failure early in the run cannot
print them either.

It scans one page on the glass, then from the feeder with the scan cancelled after the first page completes. It prints
each file returned and each kept for recovery, with its size and SHA-256 (of the bytes the library returned or
recovered), then checks whether the device opens again, and ends with a summary block to paste into the pull request.
The summary gives the revision, platform, scanner model, settings, and a PASS, FAIL or NOT CHECKED line per check. The
process exits zero only for PASS or PASS WITH UNCHECKED ITEMS; a FAIL, a NOT COMPLETED run, or a platform where the check
does not run (no result is made) exits nonzero.

The summary's `Counts` lines give the driver's completed-file count for each scan, and for the feeder the count at which
the cancel was sent (or "not sent"). A glass scan must return exactly one page, where its file's page count is checked. A
receipt without an exact commit id (a full SHA, 40 or 64 hex digits) is a FAIL, as its revision line then names no commit
and the receipt cannot pass.

A clean run's best result is PASS WITH UNCHECKED ITEMS, not PASS, and that is not a failure. The incomplete-page line is
NOT CHECKED unless an incomplete file is found, and the recovery line is NOT CHECKED when no recovery folder was made,
even after a confirmed cancel. Those lines are the checks the run does not make. The feeder's cancel is split into two
lines: "first page returned after the cancel" is PASS when the page came back, and "cancel confirmed by driver" is PASS
only when the driver confirmed the cancel. A slow confirmation (`Unconfirmed`) or any other stop outcome is NOT CHECKED,
with the outcome named, never FAIL: the library keeps the job's folder until its watcher releases it.

What the checks do and do not show:

- An end marker (PNG `IEND`, JPEG `EOI`, PDF `%%EOF`) shows only that a file was not cut short. It is not a decode, and
  the hashes are not compared with anything the driver wrote on its own.
- A page count is checked only for PNG and JPEG, one image per file. A returned or kept file in any other format (such as
  TIFF or a multi-page PDF) is NOT CHECKED for its page count, and the format is named.
- Whether the cancel left an incomplete page that was neither returned nor kept is NOT CHECKED. An incomplete file that
  is returned or kept is a FAIL.
- The pages a feeder run returns and keeps are compared with the driver's completed count, where each page count is checked
  (PNG and JPEG). A mismatch is a FAIL. The driver's count can include a page that Windows removed after a failure; such a
  FAIL is a reason to look at the files and the driver's warning, not proof of a device fault.
- An empty or absent recovery folder is NOT CHECKED, not a PASS. A scan folder that cannot be listed is NOT CHECKED for
  its release; a recovery folder that cannot be read is a FAIL.
- The format is not pinned: the public `Settings` has no format option, so the driver chooses it.

Before any scan, the run checks its SHA-256 against published values; a mismatch is a FAIL and no scan is made. After each
scan it waits up to ten minutes for the scan folder to be released. Only a released folder (Ready) lets the run read its
recovery files and reopen the device. If the wait ends with the folder still in use (Pending), or the folder cannot be
listed (Unknown), those lines are NOT CHECKED with the reason, and no recovery file is read. A source that
cannot be scanned is a FAIL line, and the run still reaches the summary. It uses the `windows_scan` API and the crate's
public types (`Capabilities`, `ScanError`, `ScanEvent`, `Settings`, `Source`, `StopOutcome`), and `chrono` for
timestamps, which the crate already depends on; it adds no dependency.

## Testing discovery

The default tests use synthetic routing replies and loopback sockets. On Linux or macOS with a
connected non-loopback IPv4 subnet of prefix length 1 through 30 that has a host address no local
interface uses, run
`cargo test -p craft-scanner --features route-tests real_route_backend` to exercise the system
lookup. The route query does not require a scanner or send it a packet.

## Testing a TWAIN scanner

The default tests use scripted drivers and a stand-in TWAIN manager. On Windows with a TWAIN driver
and its scanner, put a page on the glass and two or more sheets in the feeder and run
`cargo test -p craft-scanner --features twain-hardware-tests a_real_twain_driver -- --ignored --nocapture`
with `CRAFT_TWAIN_DEVICE` set to part of the driver's product name. Build for the driver's width;
a 32-bit driver needs `--target i686-pc-windows-msvc`. The test plants a crash marker and checks
that nothing loads, then lists and opens, and asks for a glass scan while the feeder holds paper: it
is refused where the driver senses paper in its feeder, and otherwise scans the glass's one page.
It then cancels a feeder scan after its first page and, once the device has rested, scans the glass
again, for one page. Where that is refused, as the driver senses sheets the cancel left in the feeder,
the test scans those sheets instead. A scan that is not cancelled must finish without a failure, except that the
scan after the cancel is tried up to three times while the driver reports an error without saying which.
It prints a line for each step, then a summary block to paste into the pull request, also when a step
fails: the commit, the device, the driver's width, the settings, each scan's page count, the steps and
each try that failed.

## Shared contract and maintenance

PdfCraft is the first identified consumer. It supplies the picker, confirmation, PDF inspection and
document assembly. This crate owns discovery, driver sessions, limits and the results of acquisition.
Every caller needs to know which transfers finished before cancellation, whether the device can take
another job and which settings the driver actually reported. Divergent rules can discard completed
pages or send a second job while the first is stopping.

Under [RFC-0010](https://github.com/storytold/craft-contrib/blob/main/rfcs/0010-shared-infrastructure-admission.md),
[FredApps approved admission](https://github.com/storytold/craft-libs/pull/7757#issuecomment-7989267661)
with PdfCraft as the first consumer because acquisition and device ownership require a shared backend
contract. The craft-libs maintainers own compatibility, releases and security updates, and will review
continued shared ownership at the first release after adoption if no second app has adopted it.
The crate's one lint exception is TWAIN's: under
[RFC-0137](https://github.com/storytold/craft-contrib/blob/main/rfcs/0137-windows-twain-unsafe.md) its `Cargo.toml`
copies the workspace lints with `unsafe_code = "deny"` instead of `"forbid"`, allowed only in `src/twain/ffi.rs`.

## Limits and network boundary

- Routes using the same physical device ID through `with_device_id` share a lease and cooldown in this
  process. Other processes, including another instance of the same app, can still submit a scan.
- Inspect `check_before_retry()` on `Acquisition`, `SaneScan`, `TwainScan` and `ScanError`. A returned `DeviceCheck`
  means the previous submission or release is unconfirmed; on Linux, that the driver was killed
  while it still ran, or ended in a way the scan could not see, which can leave its job open on the scanner. Keep the documents that arrived.
  The same device key remains blocked after cooldown (`ErrorKind::CheckRequired`). Only after
  independently verifying that the scanner is idle, call `DeviceCheck::confirm_idle()`. This
  acknowledges that job only. It sends no request and does not shorten the cooldown. The check
  lives in this process, so apps that restart must preserve their own recovery state.

- Pass each discovered address intact from `Device::addresses` or `Device::services` to `Scanner::new`
  or `Scanner::with_options`. The local URL fragment identifies the receiving interface even on
  numeric addresses. Before connecting, the client checks the OS route for the destination. Both
  IPv4 and IPv6 must use that interface exclusively. Linux and Android query the kernel routing table.
  macOS uses the system `/sbin/route` utility. A rejected route leaves other eligible addresses
  available within the original deadline. The TCP socket is bound to the checked interface before
  connecting. No discovered connection can proceed without that binding. A timed read on it that a
  signal interrupts is tried again within the time left.
- An mDNS target whose name is not plain ASCII letters, digits and inner hyphens, such as a non-ASCII
  name or one with an underscore, can supply screened numeric routes. Discovery omits its hostname URL
  because a URL parser can change the name. HTTPS then requires a certificate for the address.
- For HTTPS, each screened address normally has a route using the certificate hostname. Such a route
  connects to its own address and does not look the name up, as a lookup may return only another of
  the host's addresses; the name still goes to TLS. A link-local IPv6 address is not offered as a
  route: it needs a zone, which these addresses do not carry. If the host
  advertises both a loopback address and a private address, discovery withholds the hostname and
  offers the private address only as a numeric route. The certificate must then cover that address.
  Before an address record arrives, only a private or link-local IPv4 address on the receiving
  subnet qualifies. Route fragments stay out of HTTP requests.
- Explicit addresses may resolve to loopback, link-local or private addresses (RFC 1918, IPv6 unique local).
  Proxies are off, redirects are refused, and a job location must stay inside the scanner's scan service.
- Capability XML is read up to 2 MiB, a document up to 128 MiB, a job up to 512 MiB and 512 documents.
- Documents are asked for uncompressed (`Accept-Encoding: identity`). Where the HTTP library decodes a
  compressed response all the same, as when another crate of the build turns on its gzip support, it no
  longer says how the response was framed. Such a document is read as one with no stated length: a cancel
  while it arrives gives `ErrorKind::Cancelled` without that document, as for a response the scanner ends by
  closing the connection.
- A capability query never starts a job. Creating a job is never retried, since a timed-out request may
  already be feeding paper. A feeder that jams after delivering documents keeps the complete transfers
  and explains how the job ended in `warning`.
- `with_pdf_inspector` lets the caller check each delivered PDF before it counts as complete. Scanners count a
  finished job's images as pages or as documents. When `ScannerOptions::image_count` does not say which, a count
  that one reading confirms and the other leaves a document short keeps the PDFs, with a `warning` that the
  scan could not be confirmed complete. A count of pages needs the inspector's page counts: without them, a
  count larger than the documents received gets the same `warning`. A count of
  documents (`ImageCount::Documents`) is checked against the documents received, with or without it.
- Linux pixel geometry needs a known coordinate scale. The umax_pp Astra 610 uses its
  300-pixel-per-inch sensor grid independently of the output resolution. For `Paper::Full`, the maximum reported
  dimensions are used when millimetre ranges or a known pixel scale are available. With no usable
  geometry, the driver default applies and may cover less than the full bed.
- Linux hardware-controlled settings are checked against the acquired pages. Missing or
  inconsistent density gives an unknown resolution (zero) and a warning. The density is the one
  the driver wrote into each page, so a change made at the scanner between sheets shows only if
  the driver writes it. A hardware-controlled
  deskew switch without acquisition evidence yields `Deskew::Unconfirmed`. No second driver
  session is opened to infer what happened during a scan. A feeder's own duplex switch is read
  again when the job is prepared: the job is refused if it changed since the scanner was opened,
  and the scan reports its source as unconfirmed, as the switch can change again before the scan.
- `SaneScanner::open` and `SaneScanner::prepare` start the driver to read and try the scanner's
  settings, so they take the device's slot first, under the driver's own name and a device ID given
  with `with_device_id`. They return `Busy` while a job of the device runs in this process, and
  `CheckRequired` while a job that may still be running waits for its check. A rest after a failed
  job does not refuse them. `SaneScanner::open` knows only the driver's own name: when another
  route reaches the same device, open with `SaneScanner::open_with_device_id`, which holds the
  device ID from its first probe.
- A completed SANE page that is missing or cannot be read is the scan's failure, said once in
  `warning`. The pages the driver completed after it are still returned, and their names show the gap.
  A page is returned only when its chunks make a whole PNG file, checksums included; the image
  itself is not decoded.
  A SANE driver that says the feeder is out of documents and then fails, with any exit status but 7,
  has failed: with no page that is the scan's error, and an automatic scan does not go on to the glass.
- Two discovered routes with different links or different pinned IPs have separate endpoint
  reservations. A link-only route overlaps every pin on that link. A manual address without a
  restriction overlaps every route with the same normalized service URL. Conflicting routes block
  a retry without handing out another route's idle-check token. An explicit physical device ID
  still excludes other jobs for that device across routes. A SANE job holds its driver's own
  device name as well as such an ID, so jobs prepared before and after
  `SaneScanner::with_device_id` exclude one another.
- A configured device ID and its eSCL endpoint share the job reservation, idle check and
  cooldown. A connection refusal before submission leaves both free.
- A feeder can pull sheets slightly crooked. A TWAIN feeder scan asks the driver to straighten its pages
  (`ICAP_AUTOMATICDESKEW`, counted only when the driver's setting reads back as on), and a SANE feeder scan
  turns on the driver's own on/off deskew option when it lists one. Every result's `deskew` says whether the
  pages were asked for straight. eSCL's scan request and `Windows.Devices.Scanners` have no such setting: their
  feeder scans report `Deskew::Unavailable`, which an app should pass on to the user. This crate does not
  straighten pages itself. `Settings::with_straightening(false)` turns the driver's straightening off, so the
  pages arrive as fed. A TWAIN or SANE driver that keeps straightening on anyway reports `Deskew::StillOn`.
- `Source::Auto`, offered when a scanner has a glass and a feeder, scans the feeder when it holds paper and
  the glass otherwise, with the settings both accept. eSCL uses the same peer for the feeder status
  check, submission and any glass retry. If a hostname cannot be reached to select a peer, the scan
  stops. Once a peer is selected, a failed status request or missing feeder state selects the glass
  even when paper is loaded, with a warning identifying the source.
  Windows, TWAIN and SANE try the feeder first and turn to the glass only if it reports no paper before
  any page arrives. `WindowsJob::acquire` holds the reservation internally. Glass fallback runs only
  while it holds that reservation. If the feeder reports no paper and Windows does not confirm that
  the feeder job stopped, the glass scan does not start and the scan returns `Busy`. TWAIN turns to
  the glass only when the driver never started the feeder scan or has disabled it. Once a stop was asked it does
  not, whether the driver's settings, its start or its first transfer found the feeder empty: the empty feeder is
  then the scan's error, with that attempt's stop outcome.
  A TWAIN glass scan is refused with `ErrorKind::Unsupported`, before the scan starts, when the driver
  reports both that its feeder senses paper and that it holds some: such a driver may scan the feeder's
  sheets for a glass scan. Opening a TWAIN driver, and every scan, turns off the settings by which it chooses the
  source or the colour mode itself, which it may remember from an earlier session. A scan is `Unsupported` when the
  driver goes on choosing the colour mode, or goes on choosing the source and does not say whether its feeder holds
  paper. A driver that refuses to turn such a setting off and fails to say whether it is on counts as one that goes on.
  A jam or other fault is the scan's error. `Source::AutoDuplex`, offered when the feeder scans both sides, does the
  same with a two-sided feeder scan. Its resolutions are those both sources take; for a scanner that advertises
  very many resolution ranges, `Capabilities::resolutions_complete` says when that comparison hit its bound.
- A TWAIN scan gives up when the driver reports no page ready within two minutes; its error gives the driver's own
  reason if the driver failed on a message meanwhile. `cancelled` is checked during that wait and between pages. A page
  transfer in progress cannot be interrupted, since TWAIN offers no way to abort it.
  A caller that needs a hard time bound runs the scan where it can abandon it, such as another process. The scan runs on a
  thread of its own, which handles the driver's window messages, so the calling thread's own messages stay in its
  queue. `report` and `cancelled` still run on the calling thread, and a panic in either goes on there once the
  scan has ended; a panic in the scan itself is an `ErrorKind::Other` with no pages, and with the check that the
  scanner is idle once the driver was told to start. Read `TwainScan::stop` for retained pages and
  `ScanError::stop_outcome` for a failed scan, as for Windows: `StopOutcome::Cancelled` means the driver disabled
  the scan after the stop, and `StopOutcome::Unconfirmed` that it did not, so the scanner may still be running.
  A scan stopped before the driver was told to start is `ErrorKind::Cancelled` with no stop outcome.
  A driver whose windows are off can report a failure without saying which (`ErrorKind::Other`), as a Brother
  MFC-L8900CDW does to a scan started a few seconds after a three-sheet feeder scan was stopped: ask the user to
  check the scanner and offer a retry rather than treating it as final.
  When the driver showed its own window, where the person may change the source, `TwainScan::source` and
  `ScanError::stop_outcome` name the one the driver reported once a page was ready, and the one asked for when it
  reported none, as in a scan stopped before then. A driver that cannot say which source it uses after showing that
  window ends the scan as `ErrorKind::Unsupported`, as its pages cannot be named. `TwainScan::dpi` is the first
  page's horizontal resolution, whatever later pages report (`TwainScan::page_dpi`). When the driver gave that page
  none, it is the requested resolution if the driver's window stayed hidden, and 0 if the driver showed its window. A
  page over half an inch wider or longer than the paper chosen, by its `page_dpi`, is kept, and `TwainScan::warning`
  says so; a smaller excess, or a page of unknown resolution, gets no such warning.
  The driver is asked to keep its progress window off as well as its settings window, since progress goes to
  `report` and a stop comes from `cancelled`; a driver without that setting still scans, and may show its window.
- A TWAIN driver runs inside the app, so a driver that crashes takes the open documents with it (RFC-0137).
  Nothing loads the TWAIN manager or a driver until called: call `twain::installed` only when the person opens
  TWAIN scanning or asks to list TWAIN scanners, never at startup or in background discovery, and
  `TwainScanner::open` only once they pick a scanner. Both take a `twain::DriverMarker`, a file the app chooses,
  and a scanner's jobs keep the one it was opened with. It records what is loading and empties on a clean close or
  cancel. If the app stopped with the manager or a driver loaded, listing, opening and acquiring return
  `ErrorKind::ConfirmReload` without loading anything until the app
  shows the person `DriverMarker::left_over` and they agree, then calls `DriverMarker::confirm_reload` with the
  `LeftOver` they were shown. A marker that records another load by then, even a later load of the same driver, is
  not cleared, and returns `ConfirmReload` again. A driver that does not close keeps the marker as well, also when
  the scan ended by a panic; the device then takes no job until the app has checked that it is idle, and a
  job by another route under the same device ID is refused with that check (`ScanError::check_before_retry`). A
  TWAIN job is refused before that, with no check: as `Busy` while the driver is left open, as below, and else as
  `ConfirmReload`. A driver that does not close after `TwainScanner::open` read what it offers leaves the same
  check, which the open's error names, on the driver and on the device it was opened under; no job was sent, so
  neither rests. A manager or driver left open stays loaded
  in the app, so listing, opening and acquiring then return `Busy` until the app is restarted. So does
  `confirm_reload`: a driver still loaded may yet stop the app, so the next run asks. While the app runs with
  a driver left open it keeps the marker locked: another instance that shares the marker gets `Busy`, not
  `ConfirmReload`, and loads nothing until this one has stopped.
- `TwainScanner::open` takes a driver's product name, and opens the driver only when one installed driver has
  that name: where two share it, neither is opened (`ErrorKind::Unsupported`), as nothing says which the person
  picked. A scan opens the driver again by that name, and only while it still names the maker it named when it
  was opened (`ErrorKind::NotInstalled` otherwise). A manager that lists more than 256 drivers is an error, in
  `twain::installed` too: its list was not read to the end.
- Reading what a driver offers sends it settings, so `TwainScanner::open` is refused while a job of that driver
  runs (`Busy`) or waits for its check (`CheckRequired`) in this process. When the driver's physical device is
  known, `TwainScanner::open_with_device_id` names it before the read, which is then refused beside another
  route's job on that device as well; `with_device_id` names it only afterwards.

Choosing a device, confirming a scan, building a PDF from the pages and every user-visible decision
stay in each app. Acquisition errors use `ScanError`. Its `message()` gives an English explanation and
its `kind()` identifies conditions such as `FeederEmpty`, `PaperJam`, `CoverOpen`, `Busy` or `Resting`.
Windows enumeration returns the underlying Windows error.

## Attribution

Moved from PdfCraft `crates/network-scan` (package `pdfcraft-network-scan`) in
[storytold/pdfcraft#9274](https://github.com/storytold/pdfcraft/pull/9274) at
`f5dd690224a26786bbde196d8f03739c4460efca` (MIT OR Apache-2.0), written by LevyBytes.
