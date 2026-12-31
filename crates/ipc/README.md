# craft-ipc

`craft-ipc` is how a Craft app talks to another Craft app on the same machine. It has a server, a client, instance discovery, launch on demand and focus hand-off. It has no async runtime. The wire protocol is in [PROTOCOL.md](PROTOCOL.md). The crate depends on no app and on two small Craft crates, `craft-atomic` and `craft-control-protocol`. On Windows it also depends on `craft-platform`, for files that only the user can read.

**Native only.** `craft-ipc` does not build for `wasm32-unknown-unknown`, because `interprocess` (local sockets and named pipes) has no wasm32 build. An app gates the dependency by target. The pure data modules (`moniker`, `record`, `payload`, `asset`, `ids`) use only `std` and `serde`.

## Boundaries

- Never crashes: no panics, no `unsafe`.
- Every connection must present a 64-character hex token. The default deadline is 2 seconds. On a Unix socket the server also checks the peer's effective user id. On Windows there is no such check: the access list of the named pipe admits only its owner and SYSTEM. At most 16 authenticated connections are open, and beside them, by default, at most 4 that have not authenticated yet. `Server::start_with_limits` can change the deadline and the limit of 4. When that many wait, a new connection normally closes the one that has waited longest. [Section 1 of PROTOCOL.md](PROTOCOL.md#1-transport-and-framing) lists the cases in which the server refuses the new connection instead.
- One UTF-8 JSON object per line, at most 4 MiB per line. A request can arrive in pieces with pauses between them. `wire::LineReader` keeps the partial line. Do not read control lines with a stateless `read_line` on a stream that has a receive timeout.
- On Unix, the socket file is mode `0600` inside a `0700` directory.

## Modules

| Module | Role |
|---|---|
| `server`, `client`, `wire`, `bulk`, `auth`, `launch`, `activate`, `discovery` | transport, session, frames, focus hand-off, instance records |
| `moniker`, `record`, `payload`, `asset`, `ids` | pure data types |
| `picture` | pictures from the client to the server: `Client::picture_open`, `PictureClient`, and the trait `Pictures` for the server's side (`Server::start_with_pictures`) |
| `refresh` | `Tracker` (poll, epoch bump, relink) and `write_atomic` for linked files |
| `fetch` | `FrameFetcher`: ticket, a few `BulkClient` workers, a RAM cache keyed `FrameKey` with a byte budget and LRU eviction. `fetch` never waits past its `wait` argument. A late frame still lands in the cache |
| `watch` | `Watcher` thread that polls `Tracker`s: shallow every second, deep every 30 seconds. `IntervalTicker` runs on real time and `ManualTicker` is for tests |
| `trust`, `cache` | `check_executable` guards every launch (absolute path, regular file, executable, owner and mode checks). `private_cache_dir`, `write_private` and `read_private` make a `0700` cache with no `/tmp` fallback; on macOS new directories and files get no access control list and `read_private` removes the one of an existing file, and on Windows new directories and files have an access list of the user and SYSTEM only |

- `server::Limits` holds the connection limits: auth deadline 2 s, started line 10 s, idle 1 h for unsubscribed control connections, 4 unauthenticated beside the 16 authenticated.
- `payload::check_peer_path` is the one path filter: absolute, no NUL, no `..`. The media probe only touches regular files and never opens a FIFO.
- `Server::start_with(config, Extensions { assets, caps })` adds an asset provider and extra caps. `InstanceRecord` keeps `caps` in `extra`. Use `caps()` and `add_cap()`.
- Discovery: each app writes one JSON record, mode `0600` (on macOS also without an access control list, on Windows with an access list of the user and SYSTEM only), into a per-user runtime directory. On macOS `Discovery::scan` removes the access control list of a live record if its mode has no group or other permission bits. A record whose list stays is listed too. A lock file held for the life of the app shows whether the owner is alive.
- Launch: `launch::resolve` finds an app binary (environment, a read-only parse of the launcher's install record, `PATH`, usual install locations). `launch` starts it only when `trust::check_executable` accepts the file.
- Loopback TCP is available only when the app opts in. It binds 127.0.0.1 and runs the same handshake. A TCP client reads the port and token from the instance record (`Client::connect_tcp`).

## Schemas and fixtures

`schemas/instance-record.schema.json` and `schemas/link-record.schema.json` describe the stored records. `tests/it/schemas.rs` checks that each schema and its Rust type agree, and that the stored records in `tests/fixtures/` stay valid.

## Tests

A forked child holds a copy of every open file descriptor until exec, so a `flock` released by `drop` can look held. Unit tests that start a process take `crate::SPAWN_GUARD.write()`. Unit tests that publish or scan a discovery lock take `.read()`.
