# Shared VBA process bridge

The bridge handles bounded process requests, cancellation, deadlines and portable form data.
It has no application, UI or workbook dependency. The native transport is excluded from WebAssembly.
The host decides whether a request may start a process. A separate process does not provide an OS sandbox.

Run `cargo test --locked -p craft-vba-bridge` at the workspace root.
The interpreter and Windows wrappers are reviewed separately. See [the architecture proposal](https://github.com/storytold/craft-contrib/pull/158).
