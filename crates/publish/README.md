# craft-publish

Publishing media to video platforms. YouTube is first. From FilmCraft
([storytold/filmcraft#2626](https://github.com/storytold/filmcraft/issues/2626)).

## Use

```rust,no_run
use craft_publish::http::UreqTransport; // feature `net`
use craft_publish::oauth::{ClientConfig, SignIn};
use craft_publish::youtube::{UPLOAD_SCOPE, Uploader, VideoMetadata};
use craft_publish::{Control, PublishError};
use std::{sync::atomic::AtomicBool, time::Duration};

fn publish(client_json: &[u8], path: &str, meta: &VideoMetadata, control: &mut dyn Control) -> Result<String, PublishError> {
    let transport = UreqTransport::new("MyApp/1.0");
    let client = ClientConfig::from_google_json(client_json)?;

    let (sign_in, loopback) = SignIn::start(&client, UPLOAD_SCOPE, "MyApp")?;
    println!("open {}", sign_in.url);
    let code = loopback.wait(&sign_in, &AtomicBool::new(false), Duration::from_secs(300))?;
    let tokens = sign_in.exchange(&transport, &client, &code)?;

    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let uploader = Uploader::new(&transport, &tokens.access_token);
    let session = uploader.start(meta, size, "video/mp4", control)?;
    Ok(uploader.upload(&session, &mut file, control)?.watch_url())
}
```

## What is here

- `http`: the `Transport` trait every uploader sends through.
  - Responses come back whatever their status, and redirects are not followed, so YouTube's
    `308 Resume Incomplete` reaches the uploader.
  - Feature `net` adds `UreqTransport`, the HTTPS client: ureq and rustls with the ring crypto
    provider, as in `craft-update`, and the operating system's certificate verifier. The app
    passes its `User-Agent`; characters a header can't carry (anything but visible ASCII and
    spaces) are left out.
  - ureq writes whole requests and addresses to the `log` crate at trace level. While the app's log
    records them, `UreqTransport` sends nothing, and the step ends at once with
    `PublishError::LogRecordsRequests`. An upload under way can be resumed later. The level can be
    raised while an answer is on its way, so the app's logger must also keep ureq's targets below
    trace; see [`craft-http-log`](../http-log/README.md). The log of `craft-platform` does.
  - A transport of the app's own builds its answers with `Response::new` and its errors with
    `TransportError::new`.
  - The feature is off by default and in wasm builds.
- `youtube`: [YouTube Data API v3](https://developers.google.com/youtube/v3/docs/videos/insert)
  `videos.insert` over the
  [resumable upload protocol](https://developers.google.com/youtube/v3/guides/using_resumable_upload_protocol).
  - `VideoMetadata::validate` applies YouTube's limits before anything is sent:
    - title: 1–100 characters
    - description: at most 5000 bytes
    - tags: at most 500 characters together, where quotes around a tag with spaces count, and so do
      the commas between tags
    - no `<` or `>` in any of them
  - Privacy defaults to `private`.
  - `Uploader::start` opens a session. The session address must be on the upload server's origin,
    because the access token goes with every request.
  - `Uploader::upload` sends the file in chunks of a multiple of 256 KiB (8 MiB by default).
    - Before the first chunk and after every failure, it asks the server how many bytes it has
      (`Content-Range: bytes */<total>`) and goes on from there. A dropped connection, a server
      error or an app restart therefore costs at most one chunk. The `UploadSession` is serde so the
      caller can keep it.
    - Status 500, 502, 503, 504 and 429, the reasons `rateLimitExceeded`, `userRateLimitExceeded`
      and `backendError`, and lost connections are retried with exponential backoff (1 s … 64 s)
      or the server's `Retry-After` (at most 10 minutes). It gives up when a ninth failure in a row follows 8 retries. A status query that shows the server kept more bytes than before ends the run, so a flaky link that still moves the upload isn't given up on.
      Other 5xx answers are not retried: the step fails at once.
  - Account and quota errors map to `PublishError` variants with messages a user can act on:
    - `Unauthorized`: refresh the token
    - `NoChannel`
    - `QuotaExceeded`
    - `UploadLimitExceeded`
    - `SessionExpired`
  - `Control` reports progress and waits between attempts. Either one can cancel.
    - Progress also moves while a chunk goes out (`Transport::send_watched`), so a slow
      connection doesn't look stuck for a whole chunk, and a cancel stops the chunk there.
    - `ThreadControl` sleeps in 100 ms steps and stops when a cancel flag is set.

- `oauth`: signing in with Google through
  [OAuth 2.0 for installed apps](https://developers.google.com/identity/protocols/oauth2/native-app).
  - `ClientConfig::from_google_json` reads the file Google Cloud downloads for a *Desktop app*
    client. A Web application client, a non-Google client id, or endpoints that aren't Google's
    are refused with a reason.
  - `SignIn::start` (desktop builds; not in wasm) creates a random state and a PKCE verifier (RFC 7636, `S256`)
    and listens on `127.0.0.1` on a free port. `SignIn::url` is the address to open in the
    browser. Only the challenge goes there, never the verifier or the client secret.
  - `Loopback::wait` waits for the browser's return, which it checks against the state. It
    answers other requests (`/favicon.ico`) with 404 and stops on cancel or timeout. The page the
    browser shows calls the app by the name it passed, and escapes that name and everything that
    came from the request. Up to 16 connections stay open while their request heads are read side
    by side. If more than 16 are still unfinished, the oldest is answered with what it has sent,
    or closed if its request line hasn't arrived in full.
  - `Loopback::bind_at` listens for a redirect address with a path, and `Loopback::receive` hands
    each request there to the caller, for a sign-in with a service other than Google. `Pkce`,
    `random_text`, `form` and `parse_query` name no service either.
  - `SignIn::exchange` trades the code for tokens, and `refresh` gets a new access token.
    - A revoked or expired refresh token (`invalid_grant`) is `Unauthorized`: the user signs in
      again.
    - `Tokens::grants` tells whether the user left YouTube upload ticked on the consent page.

Error messages and `Debug` output never contain tokens, the client secret, the PKCE verifier or
the session address, which authorizes the upload.

## What stays in the app

- The OAuth client. The crate has none built in; the app passes Google's client file.
- Keeping the account and its refresh token between runs.
- Asking the user before a video is made public.
- Jobs, commands and the user interface.

## Limitations

- YouTube is the only platform.
- It can't revoke a token at Google.
- Messages are in English.

## Tests

- `src/youtube_tests.rs` runs the protocol against scripted server replies:
  - chunks, partial chunks, dropped connections, resume after a restart
  - `Retry-After`, backoff, giving up, stalls
  - every mapped error, hostile `Range` headers and response bodies
  - progress and cancel in the middle of a chunk
- `src/oauth_tests.rs` covers:
  - the RFC 7636 PKCE test vector
  - client files, good and refused
  - the browser address
  - callbacks: wrong state, denied, malformed, hostile
  - the token exchange and refresh form fields
  - every token error, hostile token answers, percent-encoding
- `tests/it/sign_in.rs` runs the whole sign-in on real sockets:
  - A fake browser follows the address to the loopback listener.
  - A fake token server checks the PKCE verifier against the challenge the browser carried.
  - It also covers denial, an escaped hostile answer, silent connections, an unfinished request
    head, cancel and timeout.
- `tests/it/fake_server.rs` runs the real `UreqTransport` against a local fake upload server. The
  server cuts the connection in the middle of a chunk, answers `503 Retry-After: 1`, and a new
  uploader resumes from a saved session. Progress rises while one large chunk goes out, and a
  cancel stops that chunk before the server has it. A `User-Agent` with line breaks and other
  characters no header can carry is sent without them.

No test touches the network. The crate's dev-dependency on itself with `net` lets
`cargo test --workspace` and clippy build the transport.
