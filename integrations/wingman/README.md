# Wingman

| Change | Location |
| --- | --- |
| Chat, providers, tools, rich text, and shared UI | [craft-wingman](all/runtime) |
| Build integration used by all editors | [all/source](all/source) |
| One editor’s tools, UI, native changes, and guide | [editors](editors)/<editor>/ |

Build an editor with `cargo build --release`. Its Cargo manifest pins this repository. A `craft_wingman::host! { … }` boundary surrounds the original items in each affected native target. The compiler builds that target with its own crate attributes, features, private modules, and undo history. Unaffected targets compile as usual.

The builder applies the editor’s `native.patch` to its **current working sources** in Cargo’s build directory. Unchanged subtrees refer back to the checkout; no installer, sibling repository, or source rewrite is involved. If upstream changes the context of an edit, compilation names the file and hunk to reconcile. The [capture tool](overlays) records the native changes independently of the app's Git history.

Edit the shared runtime or the appropriate editor directory here, then bump the app's pin and lockfile. Keep the app's own guide under `docs/wingman.md`. Wingman's licenses and artwork attribution live with the [shared crate](all/runtime/NOTICE); the desktop panel can display them with `/licenses`.
