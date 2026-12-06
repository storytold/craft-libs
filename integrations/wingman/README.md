# Wingman

| Change | Location |
| --- | --- |
| Chat, providers, tools, rich text, and shared UI | [craft-wingman](all/runtime) |
| Build integration used by all editors | [all/source](all/source) |
| One editor’s tools, UI, native changes, and guide | [editors](editors)/<editor>/ |

Build an editor with `cargo build --release`. Its Cargo manifest pins this repository. A `craft_wingman::host! { … }` boundary surrounds the original items in each affected native target. The compiler builds that target with its own crate attributes, features, private modules, and undo history. Unaffected targets compile as usual.

Each editor owns one named patch under `editors/<app>/<app>.patch`. The builder applies only the current package’s changes to a mirror in Cargo’s build directory. Independent edits stay in place; an ambiguous or missing edit target reports its file and hunk. No installer, sibling repository or source rewrite is involved. See [verification](overlays) for the historical and current-checkout checks.

Edit the shared runtime or the appropriate editor directory here, then bump the app's pin and lockfile. Keep the app's own guide under `docs/wingman.md`. Wingman's licenses and artwork attribution live with the [shared crate](all/runtime/NOTICE); the desktop panel can display them with `/licenses`.
