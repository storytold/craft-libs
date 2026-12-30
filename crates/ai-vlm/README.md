# craft-ai-vlm

Shared vision-language recognition for the Craft apps: bounded image bytes in, text or JSON
out. One recognizer protocol serves table OCR, handwriting mathematics and captions; the app
owns the UI, the model panel and the worker thread.

```rust
use craft_ai_vlm::{FakeRecognizer, Recognizer, TABLE_PROMPT, VisionRequest};

let recognizer = FakeRecognizer::new(r#"{"headerDetected":true,"rows":[["Item","Qty"],["Pens","4"]]}"#);
let image = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1];
let answer = recognizer.recognize(&VisionRequest {
    image: &image,
    media_type: "image/png",
    prompt: TABLE_PROMPT,
})?;
assert!(answer.contains("Pens"));
# Ok::<(), craft_ai_vlm::VlmError>(())
```

## What is here

- `Recognizer` — `name`, `is_local`, and `recognize(image, media_type, prompt) -> String`.
  Implementations validate before they allocate, encode or send. `FakeRecognizer` is
  deterministic and scripted for tests.
- `VisionRequest` — at most 16 MiB of PNG, JPEG or WebP, with at most 8192 pixels per side and
  64 megapixels in total (read from the image header, never decoded here). The declared media type
  must match the bytes' magic; mismatches, unreadable headers, oversized dimensions, empty prompts
  and prompts over 16 Ki characters are refused before a backend sees them.
- `OpenAiVision` — an OpenAI-compatible `/chat/completions` endpoint with the image as a
  `data:` URL. It covers OpenAI, Azure, Ollama, LM Studio and llama.cpp's server, and uses an
  injectable `HttpClient` so tests never touch a socket. A remote endpoint must be `https://`;
  plain `http://` is accepted only on loopback. Replies over 4 MiB, empty answers and
  completions cut off at `max_tokens` are refused.
- `LocalVlm` (feature `local`) — the local Qwen3-VL GGUF path. A pinned manifest
  (`qwen3_vl_2b()`), a model folder, a re-hashing installed-state check before every request,
  and a loopback-only llama.cpp server adapter. It never spawns the server or downloads at
  startup; `server_command()` shows the command a model panel can run, binding the endpoint's
  loopback host and port (`--host`/`--port` come from the endpoint) and listing the language
  model (`-m`) then its `mmproj` projector (`--mmproj`), the only file roles construction
  accepts. A relative model root is resolved once to an absolute path. A plain
  `http://localhost` endpoint is rewritten to `127.0.0.1` so the client dials the address the
  command binds; `https://localhost` keeps its hostname for certificate checks, and an
  IPv6-only server is reached with `http://[::1]:port/v1`. For `https://localhost` the generated
  command still binds `127.0.0.1`, so a server started from it must listen there; use
  `https://127.0.0.1:port/v1` with a matching certificate or an app-managed server otherwise.
  `server_command()` passes no certificate or private-key arguments and starts a plain-HTTP
  server: for an `https://` endpoint the app must run an SSL-enabled llama.cpp server configured
  with its own certificate and key, or provide its own TLS endpoint.
- `ModelManifest`, `Consent`, `download` — the `crates/asr` policy: pinned sizes and SHA-256,
  safe portable file names, HTTPS on the model host only (and every redirect hop), a disclosure
  pinned to the accepted manifest, and a download loop that refuses without consent, holds one
  install lock per model folder, writes an exclusively created temporary file, bounds the body,
  verifies size and digest, then renames. The model folder is opened once as a no-follow
  directory handle and the lock, every create, verification, rename and sidecar write resolve
  through that handle, with each final name opened without following a link, so replacing the
  folder with a symlink mid-install does not redirect a write. Temporary files live in the
  installer's own hidden `.craft-ai-vlm-part.{name}.{pid}.{attempt}.part` namespace; the next
  install attempts (best effort — listing or removal errors are ignored) to reclaim any file in
  that namespace, whatever manifest entry it belonged to, and leaves every other name alone. The
  lock file honours the creating process's umask; targets that are neither Unix nor Windows have
  no no-follow directory handle, so an install there is refused (`Unsupported`) and an existing
  lock file is not followed, leaving the folder reading as incomplete. No weights are committed.
- `TABLE_PROMPT` asks for one JSON object (`headerDetected`, rectangular `rows`); `MATH_PROMPT`
  asks for one LaTeX expression. Both instruct "no prose, no markdown".

## Model policy

The shipped manifest is `Qwen/Qwen3-VL-2B-Instruct-GGUF` at revision
`52d6c8ffea26cc873ac5ad116f8631268d7eb503`: the 1,107,409,952-byte Q4_K_M language model and
its 445,053,216-byte Q8_0 vision projector, Apache-2.0. Digests were read from that pinned
revision. The user accepts the disclosure before any download, or places verified files in
`<model root>/qwen3-vl-2b-instruct-q4-k-m`.

llama.cpp's `llama-server` loads the pair and exposes the OpenAI chat shape on loopback:

```text
llama-server -m Qwen3VL-2B-Instruct-Q4_K_M.gguf --mmproj mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf --host 127.0.0.1 --port 8080
```

The app decides when (and whether) to run that process. `LocalVlm` refuses a non-loopback
endpoint, and reports a missing or corrupt model as an error naming the folder before sending a
request. The loopback endpoint is trusted but not authenticated: requests carry no token, so the
app must stop submitting when the server it launched exits — another local process binding the
same address and port would otherwise receive the image; the files being verified says nothing
about who is listening. An install or a manifest change replaces files on disk only, so the app
must restart the server before a new revision answers requests.

## Features

- Default: `http`, the OpenAI-compatible transport and its ureq client.
- `local`: the Qwen3-VL GGUF policy and loopback server adapter (implies `http`).
- `download`: the verified HTTPS download transport for model files, `download::HttpTransport`
  (implies `http`); without it the chat client is available but no raw model-host fetcher is.
- No feature downloads, loads a model, probes the network or reads the filesystem at startup.

## Limits

All input is hostile: images, prompts, endpoints, manifests, sidecars and model files are
bounded and checked; functions return errors instead of panicking. A local model is only as
accurate as its runtime and prompt — the adapter does not retry, invent cells or repair LaTeX.
