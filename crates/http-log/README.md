# craft-http-log

The HTTP client `ureq` writes two things to the `log` crate at trace level that can hold a credential:

| Target | What it writes at trace level |
|---|---|
| `RAW_TARGET` (`ureq_proto::util`) | The bytes of requests and answers: every header, and the bodies of answers |
| `ADDRESS_TARGET` (`ureq::util`) | Turns off the hiding of paths and queries: whole addresses then appear in the client's debug lines, a redirect's `Location` too |

## A crate that sends a credential

Call `records_bytes()` right before each request that carries a token, a password or a secret, and do not send it when
the answer is `true`. When the address itself is a secret, such as an upload session, call `records_addresses()` too.
`craft-design-lint test-lint` checks each function that adds a credential to a request of `ureq` for a call to
`records_bytes()` (`http/logged-credential`). A credential in a query needs `records_addresses()` too.
A call in a helper in the same file counts if the helper adds no credentials. Calls in every caller of a private
function in the same file also count.

Both functions ask the installed logger's `enabled`. They cannot see a level that is raised while an answer is on its
way, or a logger that writes records its `enabled` refuses.

## An app's logger

Give each target no more than `level_for(target, level)` in `enabled` and in `log`. This also covers the two cases
above. `craft_platform::logs` does this for every filter, `RUST_LOG=trace` included.
