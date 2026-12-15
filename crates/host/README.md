# craft-host

The services every Craft library feature reads from the app: who the app is (`AppInfo`, and its
icon), the catalogs and current language, settings sections, command words and background jobs. The app builds
one `Host` at startup and installs it on the egui context; features read it with `Host::of(ui)` and
never take services as parameters.

```ignore
let host = craft_host::Host::builder(craft_host::AppInfo { id: "photocraft", name: "PhotoCraft", version: "1.0" })
    .icon_png(include_bytes!("../assets/icon-128.png"))
    .i18n(i18n)
    .settings(settings)
    .build();
host.install(&ctx); // feature `ui`
```

Every service has a default, so a test writes `Host::builder(app).install(ctx)`:

| Service | Trait | Default |
| --- | --- | --- |
| Settings sections | `SectionStore` | `MemorySections` |
| Command words | `Commands` | `NoCommands` (English labels) |
| Background work | `Jobs` | `ThreadJobs`; `InlineJobs` on wasm32 |
| Catalogs | `craft_i18n::I18n` | none (English) |

`queue::JobQueue` runs prioritised background work with one job per key on the host's `Jobs`.
Stories and tests step it with `ManualJobs`, which keeps each job until `run_next` runs it.

`PickRequest::by_reference` asks the browser for files it holds without reading their bytes; the pick answers
them in `Files::take_handles`, beside `take_answer`, so `Picked` keeps its variants. Each `FileHandle` carries a
name, size and page-table key; native pickers continue to return paths.

`Host::install_scoped` installs a host until the returned `HostScope` drops, then puts back the
one installed before. A story swaps in a fake service this way for the time it draws.

`caption_layout` is what a Linux desktop says about the window buttons, with no I/O: whose setting places them
(`LayoutDesktop::detect`, from the session's variables and the running window manager), a value in its source's own
grammar (`RawLayout`), where it came from (`LayoutSource`, best first) and KWin's configuration cascade, with its
locks and deletions as KDE's own reader applies them. craft-window turns a reading into the buttons at each end.

## Boundaries

- Depends on `craft-i18n`, `serde` and `toml` only. Implementations depend on this crate:
  `craft-settings` implements `SectionStore`, `craft-keymap` implements `Commands`.
- Feature `ui` adds egui for `install` and `of`. It never depends on `craft-ui`.
- A settings section is a serde struct saved as one TOML table under `Section::KEY`.
