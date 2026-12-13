# craft-scanner

Document acquisition from scanners: the [Mopria eSCL protocol](https://mopria.org/mopria-escl-specification)
over the local network, installed Windows scanners through `Windows.Devices.Scanners`, and SANE drivers on Linux
through the system's `scanimage`. Not available on wasm32.

- `discovery`: browses the DNS-SD scanner and printer services (`_uscan`, `_uscans`, `_ipp`, `_ipps`) over mDNS
  and merges them with installed Windows or SANE scanners and printer queues into one `Device` list. Browsing
  never contacts a scan service.
- `Scanner`: an eSCL client. `capabilities` reads the scanner's sources, colour modes, resolutions and scan areas
  without starting a job; `acquire` and `acquire_with_progress` run one job with the caller's `Settings` and
  return the received PDFs. `ScannerOptions` carries a private CA certificate for an `https` address, and what a
  model's finished-job image count counts (`ImageCount`), when the app knows it.
- `windows_scan` and `linux_scan`: the same capabilities, settings and progress events for installed drivers.

## Limits and network boundary

- Scanner addresses must resolve to loopback, link-local or private addresses (RFC 1918, IPv6 unique local).
  Proxies are off, redirects are refused, and a job location must stay inside the scanner's scan service.
- Capability XML is read up to 2 MiB, a document up to 128 MiB, a job up to 512 MiB and 512 documents.
- A capability query never starts a job. Creating a job is never retried, since a timed-out request may
  already be feeding paper. A feeder that jams after delivering documents keeps the complete transfers
  and explains how the job ended in `warning`.
- `with_pdf_inspector` lets the caller check each delivered PDF before it counts as complete. Scanners count a
  finished job's images as pages or as documents. When `ScannerOptions::image_count` does not say which, a count
  that one reading confirms and the other leaves a document short keeps the PDFs, with a `warning` that the
  scan could not be confirmed complete. A count of pages needs the inspector's page counts; a count of
  documents (`ImageCount::Documents`) is checked against the documents received, with or without it.
- A feeder pulls sheets slightly crooked. A TWAIN feeder scan asks the driver to straighten its pages
  (`ICAP_AUTOMATICDESKEW`, counted only when the driver's setting reads back as on), and a SANE feeder scan
  turns on the driver's own on/off deskew option when it lists one. Every result's `deskew` says whether the
  pages were asked for straight. eSCL's scan request and `Windows.Devices.Scanners` have no such setting: their
  feeder scans report `Deskew::Unavailable`, which an app should pass on to the user. This crate does not
  straighten pages itself. `Settings::with_straightening(false)` turns the driver's straightening off, so the
  pages arrive as fed; a TWAIN or SANE driver that keeps its straightening on anyway reports `Deskew::StillOn`.
- `Source::Auto`, offered when a scanner has a glass and a feeder, scans the feeder when it holds paper and
  the glass otherwise, with the settings both accept. eSCL asks the scanner's status first; Windows, TWAIN and
  SANE try the feeder and turn to the glass only when it reports no paper before any page arrives. A jam or
  other fault is the scan's error. `Source::AutoDuplex`, offered when the feeder scans both sides, does the
  same with a two-sided feeder scan. Its resolutions are those both sources take; for a scanner that advertises
  very many resolution ranges, `Capabilities::resolutions_complete` says when that comparison hit its bound.
- A TWAIN scan gives up when the driver reports no page ready within two minutes, and `cancelled` is checked
  between pages. A page transfer in progress cannot be interrupted, since TWAIN offers no way to abort it. A caller
  that needs a hard time bound runs the scan where it can abandon it, such as another process. The scan runs on a
  thread of its own, which handles the driver's window messages, so the calling thread's own messages stay in its
  queue. `report` and `cancelled` still run on the calling thread.
- On Windows, mDNS shares UDP port 5353 with the Windows DNS Client through WinRT datagram sockets marked
  multicast-only, one per network adapter.

Choosing a device, confirming a scan, building a PDF from the pages and every user-visible decision
stay in each app. Every route fails with a `ScanError`: its `message()` is English text and its `kind()` says
what the caller can do about it, such as `FeederEmpty`, `PaperJam`, `CoverOpen`, `Busy` or `Resting`.

## Attribution

Moved from PdfCraft `crates/network-scan` (package `pdfcraft-network-scan`) in
[storytold/pdfcraft#9274](https://github.com/storytold/pdfcraft/pull/9274) at
`f5dd690224a26786bbde196d8f03739c4460efca` (MIT OR Apache-2.0), written by LevyBytes.
