# craft-web-host

The host messages between a Craft app's web build and the page that hosts it, as one contract and one bridge for every app (storytold/craft-libs#358). A page frames the app with `?host=parent`, or runs it directly with `data-host="page"` on its canvas; either way the same messages pass files in, saves out, and unsaved-changes state, so a page can host any of the apps the same way.

The crate has three parts:

- **The contract** (all targets): the message kinds and their `<app>:<kind>` types, the contract version, how the hosting mode is read from the URL and the canvas, and the clean-up of file names a host passes in. Pure, tested natively.
- **The bridge** (`web`, wasm32 only): `Host::connect(app, canvas)` finds the host, `listen` hears its messages, and `post_ready`, `post_save`, `post_dirty`, `post_failed` and `post_handoff` answer it. Only the same-origin parent window is heard and answered; with a parent on another origin the app runs as if unframed.
- **The file service** (`files`, wasm32 only, deprecated): `BrowserFiles::new(wake, max_read)` wraps `craft_platform::browser_files::BrowserFiles`, which holds its picks and saves (`Files::save`). It installs `page_saves` so saves and writes post the bytes through the connection `Host::connect` made; when no page takes a save, the browser picker or download handles it. New code uses the platform service directly.

## Messages

| Kind | Direction | Fields | Meaning |
|---|---|---|---|
| `ready` | app → host | `version`, `appVersion?`, `file?` | the app can take a document; `file: true` means it reads a `File`/`Blob` in slices |
| `host` | host → app | `version`, `handoff?` | what the host supports; `handoff: true` means it routes hand-offs |
| `open` | host → app | `name?`, and `bytes` or `file` + `size` | open a document as File › Open would |
| `save` | app → host | `name`, `bytes`, `id?`, `saveAs?` | Save, Save As or Export: the host stores the file |
| `saved` | host → app | `id` | the save with that `id` is stored; the app clears dirty |
| `dirty` | app → host | `dirty` | unsaved changes appeared or went away |
| `failed` | app → host | `error`, `id?` | a document or a save could not be taken |
| `handoff` | app → host | `name`, and `bytes` or `file` + `size` | this file belongs to another app |
| `handoff-done` | host → app | `name`, `app` | the host gave it to the app that edits it |

With `?host=parent` a message is an object with `type` (`pdfcraft:open`) and the fields, sent with same-origin `postMessage`; `bytes` go as a transferred `ArrayBuffer`. With `data-host="page"` it is a `CustomEvent` of that type on the canvas, with the fields in `detail`.

Compatibility with the bridges shipped before this crate:

- Fields marked `?` are optional. A host answers `saved` only for a `save` that carries an `id`; an app that sends none treats its save as done once it is posted.
- A host that never sends `host` gets the behaviour of the earlier bridges.
- `size` beside `file` is for hosts and older bridges; this crate takes a `Blob`'s length from the `Blob` itself.
- A page host may dispatch an event while the app's handler runs (a `saved` answering the `save` it just posted). The bridge holds it and calls the handler again once the running call returns, so messages arrive one at a time and in order.
- `version` is `"1"`. The earlier bridges put the app's own release in it (`"0.14.0"`), so a host treats a `version` it doesn't know as `"1"`. The crate sends the release as `appVersion`.

## Use in an app's web shell

```rust
#[cfg(target_arch = "wasm32")]
if let Some(host) = craft_web_host::web::Host::connect("pdfcraft", &canvas) {
    host.listen(move |message| match message {
        craft_web_host::web::Message::Open { name, data } => {
            // name: Option<String>, None when the host sent no usable name.
            // Check data.size() against the app's limit before copying it in.
        }
        craft_web_host::web::Message::Saved { id } => { /* clear dirty for that save */ }
        _ => {}
    });
    let _ = host.post_ready(env!("CARGO_PKG_VERSION"), false);
    // Saves: host.post_save(name, &bytes, None, save_as); unsaved state: host.post_dirty(dirty).
}
```

The page command API is [`craft-web-api`](../web-api/README.md) (storytold/craft-libs#413): `window.<app>.request` and the command functions. It sits beside these messages. Opening, saving, the document name and the dirty flag stay here.

## Optional file providers

An app that supports file providers registers `Host::listen_provider` alongside `Host::listen` and calls `Host::post_ready_with_provider` to include `provider: true` in `ready`. The host explicitly activates the provider by sending `provider-resources` with a connection ID. An empty list activates the provider with no recent files. The host can send later lists for the same connection, pause or resume new requests with `provider-enabled`, and end the connection with `provider-disconnect`.

Both transport modes use the existing message envelope and delivery rules. An app can continue to call `post_ready` and `listen` for the original contract. A host that does not opt in continues to handle ordinary `open`, `save` and `saved` messages as before.

| Kind | Direction | Fields |
|---|---|---|
| `provider-resources` | host → app | `connectionId`, `resources` (array of `{ id, name, updatedAt? }`) |
| `provider-enabled` | host → app | `connectionId`, `enabled` |
| `provider-disconnect` | host → app | `connectionId` |
| `provider-open` | app → host | `connectionId`, `id`, `resourceId` |
| `provider-opened` | host → app | `connectionId`, `id`, `name`, and either `bytes` or `file` |
| `provider-open-failed` | host → app | `connectionId`, `id`, `error` |
| `provider-choose-destination` | app → host | `connectionId`, `id`, `documentId`, `name`, `saveAs`, `resourceId?` |
| `provider-destination` | host → app | `connectionId`, `id`, `destination` (`provider`, `device`, or `cancel`), `name?`, `resourceId?` (provider only) |
| `save` | app → host | `connectionId`, `id`, `documentId`, `name`, `saveAs`, `resourceId?`, `bytes` |
| `provider-saved` | host → app | `connectionId`, `id`, `resourceId` |
| `provider-save-failed` | host → app | `connectionId`, `id`, `error` |

The app sends requests through `Host::post_provider`. The `id` field correlates each request with its response. Hosts use `connectionId` on a `save` to route it to the provider, then answer with `provider-saved` once storage is durable or `provider-save-failed` on failure. The `device` destination asks the app to use its device save route. The `cancel` destination ends the request.

The host owns authentication, authorization and storage. Use a fresh `connectionId` for each account connection and discard replies from earlier connections or app sessions. The app matches replies to its own active connection and pending requests. Identifiers are for correlation and may contain up to 160 ASCII letters, digits, `_`, `.`, `:`, or `-`. Filenames have a 255 UTF-8 byte limit and must have no path separators or control characters. `updatedAt` is at most 64 UTF-8 bytes and `error` is at most 512 UTF-8 bytes. Optional fields may be omitted or `null`.

Lists can contain up to 100 distinct resource IDs. Files can contain up to 80 MiB. The bridge drops invalid messages before delivering them to the app and uses actual binary length for admission. Incoming `bytes` stay as a view of an `ArrayBuffer` or `Uint8Array`, or `file` stays a `File`/`Blob` that the app can read in slices. Check ownership and the current size before any app-side copy. Outgoing save bytes use a transferable `ArrayBuffer`.

## Second window

A popup link (`popup::PopupOpener`, `popup::PopupPeer`, and `link::WindowLink`) carries app text between an app window and a window it opened, over same-origin `postMessage`, bounded by `link::LinkLimits`.
