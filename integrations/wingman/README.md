# Wingman editor integrations

Each `editors/<app>/panel/mod.rs` compiles as that application's native `wingman` module. An editor binds it with one declaration:

```rust
#[cfg(not(target_arch = "wasm32"))]
craft_wingman::bind!(photocraft);
```

The build script generates module declarations in Cargo's output directory. Rust reads ordinary source files from the pinned dependency. The adapter retains the editor's private API, target flags, command history and tests. Nothing patches a working tree, runs at startup or requires a sibling checkout.

Change chat, rendering or providers in [craft-wingman](../../crates/wingman/). Change editor tools, permissions, parity checks and documentation in the matching editor directory here. Native engines use the same dependency with default features disabled; only the desktop UI enables `panel`. CLI builds do not acquire egui through Wingman.

The app keeps the places only it can register: document state, preferences, ribbon placement and native commands. Update its craft-libs revision and Cargo.lock together. Run adapter tests in the owning app, where the editor and engine types exist.

For a formatting check of the bound modules, run the following from the craft-libs root:

```sh
find integrations/wingman/editors -name '*.rs' -exec rustfmt --edition 2024 --config skip_children=true --check {} +
```
