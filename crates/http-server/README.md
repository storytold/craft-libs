# craft-http-server

A small, bounded, blocking HTTP/1.1 server for an app's local API, on `std::net` with no async
runtime and no TLS. One thread per connection, one request per connection (`Connection: close`).

The server enforces:

- a request-line-and-headers limit (default 8 KiB, 431) and a header count limit (default 32, 431);
- a `Content-Length` limit checked before any of the body is read (default 64 KiB, 413);
- one deadline for receiving the whole request (default 10 s, 408), and the same for writing the reply;
- a connection limit (default 16, 503);
- `Transfer-Encoding` refused (400), and a missing, malformed or repeated `Content-Length` handled.

Refusals are `{"error": "..."}` as `application/json`; the crate docs list each status and message.
Every reply carries `Content-Length`, `Cache-Control: no-store` (unless changed),
`X-Content-Type-Options: nosniff` and `Connection: close`, and a 401 carries
`WWW-Authenticate: Bearer`.

The caller binds the listener and keeps routing and policy: a `Handler` can refuse a request from
its head alone (`admit`, before the body is read), answers the whole request (`respond`), and is
told each reply's status for a log (`finished`). `Head::bearer_matches` checks a bearer token in
constant time, `Head::header` refuses a repeated header, and `Head::is_json` reads `Content-Type`.
Host, Origin and CORS policy, what the token guards, and which address to bind stay in the app.

```rust,no_run
use craft_http_server::{Limits, Request, Response, serve};

let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
serve(&listener, &Limits::default(), |request: &Request| match request.head().path() {
    "/v1/ping" => Response::json(200, &serde_json::json!({ "ok": true })),
    _ => Response::error(404, "No such resource"),
});
# Ok::<(), std::io::Error>(())
```

## Attribution

Extracted from BoxCraft's two local servers, `apps/boxcraft-cli/src/rest.rs` and
`apps/boxcraft-server/src/web.rs`, at storytold/boxcraft `509b2160` (MIT OR Apache-2.0).
