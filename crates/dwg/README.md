# craft-dwg

A byte-level bridge between DWG and DXF. It does not expose `acadrust` types: callers pass bytes,
choose limits, and receive converted bytes plus notes about data the conversion could not preserve.
Application document mapping remains with the caller.

The default limits reject DWG inputs over 512 MiB and stop DXF output over 1 GiB. The bridge
also catches panics from the dependency and validates its conversion diagnostics. Because a small
hostile file can declare very large internal sections, size checks alone cannot prevent an
allocation failure inside the decoder. On native applications, call `use_own_worker()` during
startup and call `serve_if_asked()` before normal argument handling. Subsequent `decode` and
`encode_*` calls then run in a child process with a 30-minute timeout; a crash or stack overflow
is contained to that child. The worker has no operating-system memory limit yet. Without a
configured worker, conversions are refused rather than run in the current process: call
`allow_in_process()` only for input that is known to be trusted (tests, or bytes this process
produced itself). Conversions, once a worker is configured but cannot start, also fail closed.

`decode_with_cancel` is `decode` for a read the user can stop. It takes a cancel check and a progress
sink, both called on the calling thread. Cancel stops the worker process (`DecodeError::Cancelled`); the
worker reports how far the DWG objects are decoded (thousandths) and each later stage on its standard error,
which the reply format and protocol version do not carry. Without a worker, and with `allow_in_process()`,
the conversion runs in this process and cannot be stopped part-way: cancel is checked before and after.

The bridge is not built for `wasm32` or FreeBSD/aarch64. Those targets retain the public API and
return a clear unsupported-build error. The `acadrust` 0.6.9 dependency comes unmodified from the
[storytold/acadrust fork](https://github.com/storytold/acadrust/tree/468b9d8e317755209020d5d3f2f1c8a76210c47f)
at commit `468b9d8e317755209020d5d3f2f1c8a76210c47f`, under MPL-2.0; its license and third-party notices are in `licenses/dwg/` at the workspace root.
