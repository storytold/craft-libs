# craft-dwg

A byte-level bridge between DWG and DXF. It does not expose `acadrust` types: callers pass bytes,
choose limits, and receive converted bytes plus notes about data the conversion could not preserve.
Application document mapping remains with the caller.

The default limits reject DWG inputs over 512 MiB and stop DXF output over 1 GiB.
`Limits::for_machine` (opening) and `Limits::for_saving` (saving a drawing the process holds) let
the DXF take what the free memory holds at 16 bytes per byte, from 1 GiB up to 8 GiB: on Linux
`MemAvailable`, bounded by the process's cgroup v2 limits; elsewhere, or to assume another figure
(never less than 16 GiB), the `CADCRAFT_MEMORY_GB` variable. Where a limit below the cap follows the
memory, an exceeded limit says what was known of the free memory (read, set, or not read on this
system) rather than that the file is damaged. That note is left out at the 8 GiB cap
and in every 32-bit build (which keeps the 1 GiB default): opening a DWG then reports that the file
is probably damaged, and saving reports only the size of the DXF. The bridge
also catches panics from the dependency and validates its conversion diagnostics. Because a small
hostile file can declare very large internal sections, size checks alone cannot prevent an
allocation failure inside the decoder. On native applications, call `use_own_worker()` during
startup and call `serve_if_asked()` before normal argument handling. Subsequent `decode` and
`encode_*` calls then run in a child process with a 30-minute timeout; a crash or stack overflow
is contained to that child. The worker has no operating-system memory limit yet. Without a
configured worker, conversions are refused rather than run in the current process: call
`allow_in_process()` only for input that is known to be trusted (tests, or bytes this process
produced itself). Conversions, once a worker is configured but cannot start, also fail closed.

The bridge is not built for `wasm32` or FreeBSD/aarch64. Those targets retain the public API and
return a clear unsupported-build error. The `acadrust` 0.6.9 dependency comes unmodified from the
[storytold/acadrust fork](https://github.com/storytold/acadrust/tree/468b9d8e317755209020d5d3f2f1c8a76210c47f)
at commit `468b9d8e317755209020d5d3f2f1c8a76210c47f`, under MPL-2.0; its license and third-party notices are in `licenses/dwg/` at the workspace root.
