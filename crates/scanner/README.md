# craft-scanner

Document acquisition from scanners: the [Mopria eSCL protocol](https://mopria.org/mopria-escl-specification)
over the local network, installed Windows scanners through `Windows.Devices.Scanners`, and SANE drivers on Linux
through the system's `scanimage`. Not available on wasm32.

- `discovery`: browses the DNS-SD scanner and printer services (`_uscan`, `_uscans`, `_ipp`, `_ipps`) over mDNS
  and merges them with installed Windows or SANE scanners and printer queues into one `Device` list. Browsing
  never contacts a scan service.
- `Scanner`: an eSCL client. `capabilities` reads the scanner's sources, colour modes, resolutions and scan areas
  without starting a job; `acquire` and `acquire_with_progress` run one job with the caller's `Settings` and
  return the received PDFs. `ScannerOptions` carries a private CA certificate for an `https` address.
- `windows_scan` and `linux_scan`: the same capabilities, settings and progress events for installed drivers.

## Limits and network boundary

- Scanner addresses must resolve to loopback, link-local or private addresses (RFC 1918, IPv6 unique local).
  Proxies are off, redirects are refused, and a job location must stay inside the scanner's scan service.
- Capability XML is read up to 2 MiB, a document up to 128 MiB, a job up to 512 MiB and 512 documents.
- A capability query never starts a job. Creating a job is never retried, since a timed-out request may
  already be feeding paper. A feeder that jams after delivering documents keeps the complete transfers
  and explains how the job ended in `warning`.
- `with_pdf_inspector` lets the caller check each delivered PDF before it counts as complete.
- On Windows, mDNS shares UDP port 5353 with the Windows DNS Client through a PowerShell helper
  (`src/discovery/windows_socket.ps1`).

Choosing a device, confirming a scan, building a PDF from the pages and every user-visible decision
stay in each app. Errors are English text.

## Attribution

Moved from PdfCraft `crates/network-scan` (package `pdfcraft-network-scan`) in
[storytold/pdfcraft#9274](https://github.com/storytold/pdfcraft/pull/9274) at
`f5dd690224a26786bbde196d8f03739c4460efca` (MIT OR Apache-2.0), written by LevyBytes.
