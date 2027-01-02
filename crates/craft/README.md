# craft

The craft libraries in one dependency. An app pins one revision of this crate and turns on features; everything is imported as `craft::<crate>`.

```toml
[workspace.dependencies]
craft = { git = "https://github.com/storytold/craft-libs", rev = "…" }

# crates/ui-egui/Cargo.toml
craft = { workspace = true, features = ["ui", "color-ui", "draw", "imaging", "keymap", "platform-appearance"] }
```

## Always on

`craft::theme`, `craft::i18n`, `craft::host`.

## Features

- One feature per crate, named after the crate without `craft-`: `color-ui` turns on `craft-color-ui` and re-exports it as `craft::color_ui`.
- `gpu-yuv` enables the GPU YUV provider through `craft::gpu_yuv`.
- `ui` turns on `craft-ui` (`craft::ui`), re-exports `egui` (`craft::egui`, the egui the library is built with) and forwards `ui` to every enabled crate.
- `screen-testing` implies `ui` and forwards to every enabled crate.
- `js` enables browser time and locale in `craft-host`, `craft-i18n` and, if selected, `craft-platform`. Browser applications can enable it directly or through `platform-browser`. Without it, the base facade and `platform` can run on `wasm32-unknown-unknown` with no JavaScript. Elapsed time is zero and the defaults are English and UTC. Additional features such as `ui` may enable JavaScript themselves.
- Each crate feature is forwarded as `<crate>-<feature>` (`platform-appearance`, `text-find`, `ui-window-frame`).
- A crate whose `ui` needs another family's `ui` turns that family's feature on (`draw` turns on `color-ui`).

The `[features]` table in `Cargo.toml` is written by `tests/features.rs` from the member crates' manifests. After changing a member's features or adding a crate, run `UPDATE_FACADE=1 cargo test -p craft -- integration::features` and commit the result. A comment on a feature line marks a crate that does not build for `wasm32-unknown-unknown`.

Reached through other crates, not named in the facade: the six library crates (`craft-ui-contract` to `craft-ui-shell`), `craft-ui-macros` and `craft-behavior` through `craft-ui`, `craft-owner-only` through `craft-platform` (`platform::owner_only`), `craft-unix-connect` through `craft-ipc`, `craft-ipp`, `craft-print` and `craft-wayland`, and `craft-win32` through `craft-window`.

Not in the facade, because they are tools or test harnesses: `craft-ui-gallery`, `story-render`, `feature-root` (the features local builds resolve with), `ci-root` (the features of a build of the whole workspace), `craft-ui-bench`, `craft-ui-test-kit`, `craft-ui-contract-tests`, `craft-fonts-build` (a build-script helper), `craft-design-lint`, `craft-plate-test`, `craft-media-testkit`, `craft-render-parity`.

## Family dependencies

`tests/families.rs` fails when one family crate's `ui` depends on another family crate's `ui`. `craft-color-ui` is the base family that any family may use.

## egui fork

`craft::egui_fork::{GIT, REV}` name the egui fork the library is built with, and `check_lockfile(lock)` checks that an app's `Cargo.lock` takes every egui package from it. `WINIT_GIT` and `WINIT_REV` name the winit fork that this egui revision needs (its egui-winit calls `with_tool_window`, on X11 `with_skip_taskbar`, and on Wayland handles `WindowEvent::HoveredFileMoved`), and `check_lockfile` also checks that winit comes from it. An app's xtask calls it in its `ci` and `check` commands. The app's workspace must also patch egui and winit to these forks, since `[patch]` applies only at the workspace root. An app that moves its egui pin without moving its winit pin fails to compile on Windows, X11 and Wayland. For the same reason it patches skrifa to `vendor/skrifa` with `skrifa = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }` at its craft-libs `rev`: epaint draws hinted text with skrifa 0.44, and without the entry the first draw of a tall narrow letter in a face without hinting instructions can fail to return.
