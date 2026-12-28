# craft-design-lint

Design-system lint for Craft apps. Two halves:

- **clippy**: `clippy.template.toml` lists the stock egui widgets and raw colour constructors apps must not call. `check-clippy` fails unless the app's `clippy.toml` carries every entry and no other `clippy.toml` (a package directory or a parent below the root) or `CLIPPY_CONF_DIR` makes clippy read a different file. `clippy --write` merges the template in.
- **syntax**: `check` parses the configured directories with `syn` (each file once) and reports literal sizes, named colour constants, style mutation and crate-wide clippy allows.

```
craft-design-lint check [--config design-lint.toml] [--summary] [--deny-unused] [--baseline FILE | --write-baseline FILE]
craft-design-lint clippy [--write] [--clippy-toml PATH]
craft-design-lint check-clippy [--clippy-toml PATH]
```

Exit code: 0 clean, 1 findings (or a rise over the baseline, or clippy drift or shadowing), 2 usage, configuration or I/O error.

craft-libs itself: `cargo run --release -p craft-design-lint -- check --config design-lint.toml --summary` (the root config lists the framework and family UI paths).

## Config

```toml
[lint]
paths = ["src"]          # relative to the config; tests are skipped unless include-tests = true
deny-unused = true       # marker/unused and exemption/unused become errors

[[exempt]]               # path-wide allowance
path = "src/canvas"
rules = ["literal-size"] # ids or families; omit for every rule except parse
reason = "document-space drawing"
```

`warn = ["props/shadow"]` in `[lint]` reports the named rules (ids or families) as warnings, so an app's config can phase a rule in; craft-libs leaves it empty, so `props/shadow` is an error there.

`parse` findings are never exempt. An exemption that matches no checked file or silences no finding is reported as `exemption/unused`. The report lists every exemption with its rules and reason.

## Rules

| Rule | Flags |
|---|---|
| `literal-size/vec2` | `vec2`, `Vec2::new/splat`, `Vec2 { x, y }` with a literal |
| `literal-size/add-space` | `.add_space(lit)` |
| `literal-size/corner-radius` | `CornerRadius::same/from`, struct form, `.corner_radius`, `theme::corner_radius`, the radius argument of `.rect`, `.rect_filled`, `.rect_stroke`, `Shape::rect_*`, `RectShape::new/filled/stroke` |
| `literal-size/stroke` | `Stroke::new`, `PathStroke::new`, struct form, `theme::stroke` (width); `(width, colour)` tuples passed to `.stroke`, `.rect*`, `.line_segment`, `.circle*`, `Stroke::from`, or `.into()` |
| `literal-size/margin` | `Margin::same/symmetric/from`, struct form, `.inner_margin`, `.outer_margin`, `theme::margin`, `theme::margin_x` |
| `literal-size/font-id` | `FontId::proportional/monospace/new` (size); `.size(lit)` on a `RichText::..` chain |
| `raw-colour/const` | `Color32::WHITE` and the other named constants; `Rgba::{WHITE, BLACK, RED, GREEN, BLUE}` |
| `style-mutation` | `style_mut`, `spacing_mut`, `visuals_mut`, `set_style`, `set_visuals`, `set_zoom_factor`, `override_*` |
| `tooltip/stock` | `on_hover_text`, `on_disabled_hover_text`, `on_hover_ui`, `on_disabled_hover_ui`, `on_hover_text_at_pointer`, `on_hover_ui_at_pointer`, `show_tooltip_text`, `show_tooltip_ui`, `egui::Tooltip::for_enabled/for_disabled/for_widget/always_open`; the message names the `craft_ui::contract` call that replaces it (`Props::tooltip`, or `Show::show_with_tip` for a tooltip with a body). craft-ui's own tooltip module is not in the paths an app lints |
| `clippy/inner-allow` | `#![allow(clippy::disallowed_*)]` or `#![expect(..)]` in any scope; list the file in an `[[exempt]]` to accept it. Outer `#[allow]`/`#[expect]` of those lints are counted in the summary line. |

## Egui-ban and API rules

`check_with_scope` runs these beside the rules above; `check` does not. Each rule is a module under `src/contract/`, listed once in `contract/mod.rs` (`REGISTRY` and `IDS`). "Allowed in" locations come from a `RuleScope` (the per-crate layer map implements it; `StaticScope` is the in-memory form). A permission key is a rule id, or `rule:sub` for a sub-permission (`contract/platform:target`, `contract/motion:clock`); a rule id does not cover its sub-permissions.

| Rule | Flags |
|---|---|
| `contract/egui-import` | egui paths into memory, layers, `Order`, AccessKit, options, input and pass control; `memory`, `options`, `input_mut` closures, `begin_pass`, `end_pass`, `add_plugin`, `move_focus` |
| `contract/runtime-egui` | a layer 5 or 6 module naming `runtime::egui` |
| `contract/text-edit` | `runtime::egui::text_edit` outside `primitives::text_adapter` (and the adapter's own module and the test kit) |
| `contract/allocate` | `allocate_*`, `interact`, `interact_opt`, `put`, `add_sized`, `new_child` with `max_rect` |
| `contract/egui-widget` | `button`, `checkbox`, `selectable_*`, `radio*`, `hyperlink*`, `separator`, `image`, `ui.label`, `heading`, `monospace`, `colored_label`, `code`, `small`, `text_edit_*` and egui `RichText`/`Label` in layer-mapped modules, egui `Button`, `TextEdit`, `DragValue`, `Slider`, `ComboBox` constructors, `add_space` with an argument that is neither a literal nor a token read |
| `contract/access` | `widget_info`, `labelled_by`, `accesskit_*`, `accessibility_*`, live settings |
| `contract/layers` | `Area`, `Popup`, `Modal` calls, `Order`, `move_to_top`, `set_sublayer`, `set_transform_layer`, `on_hover_text`, `menu_button`, `context_menu`; `swallow_outside_press` in every file |
| `contract/memory` | `get_temp`, `insert_temp`, `remove_temp*`, `data_mut`, `data`/`scope` closures, `make_persistent_id`, `next_auto_id`, `push_id`, `Id::unique`, `UiBuilder::id_salt`, `scope_builder` with an id salt |
| `contract/keys` | `key_pressed`, `key_down`, `key_released`, `consume_key`, `consume_shortcut`, egui `Event::Key`, `Event::Text`, `Event::Ime` |
| `contract/pointer` | drag and click queries, `interact_pointer_pos`, `press_origin`, `dragged_id` |
| `contract/motion` | `animate_*`, `request_repaint_after`, `animation_time`, reduced-motion reads; `Instant::now` and `SystemTime::now` (`contract/motion:clock`) |
| `contract/containers` | egui panels, `Window`, `CollapsingHeader`, `Resize`, `TableBuilder`, `show_rows`, `show_viewport`; `ScrollArea` in every file |
| `contract/platform` | `cfg(target_os ..)` and `cfg!` on the OS or wasm (`contract/platform:target`; an item-level `cfg(target_arch = "wasm32")` gate on what the web lacks is allowed); `copy_text`; `ctx.open_url` and `egui::OpenUrl` by path, so `Cx::open_url` is not flagged |
| `test/layout`, `test/kit`, `test/harness`, `test/cfg-test`, `test/literal-size`, `test/ignored` | integration tests outside `tests/it/` in an egui-linked crate; `egui_kittest` outside the kit; `#[test]` in a `harness = false` target; `#[cfg(test)]` modules in an egui-linked crate; float literals asserted in a test that shows a component or reads tokens (not in layer 0 or 1); `#[ignore]`d tests. They read test code, so the config sets `include-tests` |
| `api/non-exhaustive` | `pub` enums, struct-like variants and structs with `pub` fields without `#[non_exhaustive]`, unless on the scope's closed list; private modules, `#[doc(hidden)]` items and test code are not public API |
| `behavior/pipeline-only` | in layers 5 to 7, a `use` of the behaviours the pipeline runs: `PressMachine` and the other press-lifecycle types, `Gesture`, the focus-scope builders, `TypingRun`. Allowed in `craft_ui::{contract, primitives, edit}` |
| `props/reserved-setter`, `props/hand-setter` | in layers 5 to 8, an inherent builder method on a component named like a `Props` setter; one that only stores its argument in one field |
| `props/own-field`, `props/shadow`, `props/point-size` | a component's own `enabled`, `id_salt` or `tooltip` field; a `#[prop]` field whose setter is named like a `Props` setter (an error; `warn` makes it a warning); in layers 5 to 8, a size in points as a `#[prop]` field or a builder argument of a component: `f32`, `f64`, `Vec2` (also in an `Option`), a newtype named `Px`, `Points`, `Pt`, `Size`, `Width` or `Height`, an integer whose name has a size word (`width`, `height`, `size`, `side`, `gap`, ..), and an enum variant `Px`, `Points` or `Pt` that carries a number. A number that is not a size declares `#[prop(quantity = "..")]` |
| `style/state-pick`, `style/match-state`, `style/states-field`, `style/size-arm`, `style/token-read`, `style/instance-setter`, `style/to-egui` | in layers 5 to 8: an `if` on response state that picks a colour; a `match` arm on a `State` variant; `States<_>` or `*_hover`, `*_pressed`, `selected_*` fields in a `*Style` or `*Look` struct; a `match` arm on a `ControlSize` variant; `.tokens()`, `.token_group()`, `Tokens::of` outside a function that takes a `StyleCx` or is named `style`; a by-value builder named `style`, `look`, `colors` and the like or taking a `*Style` or `*Look`; `.to_egui()` inside such a style function. Allowed in `craft_ui::style` |
| `contract/entry` | in layers 5 and 6 (not layer 8): an inherent `pub fn show`, `show_at`, `show_in` or `ui` on a `pub` type that the file does not make a `Component` or `Pattern`; a `pub fn` taking `&mut Ui` and returning a `*Response` |
| `contract/shadow`, `contract/widget`, `contract/overlay-flag` | an inherent `show`, `show_at`, `show_in`, `show_with_tip` or `show_at_with_tip` on a component; `impl egui::Widget`; an `overlay` override on a type without `#[component(overlay)]`. Derive output is the only allowed place, so no file is |
| `contract/registration` | an `impl Component for` or `impl Pattern for` a type defined in the file that neither derives that trait nor appears in a `register_contract!(..)` invocation of the file. |
| `layout/radio-row` | in every layer: `Row::new()..show(..)` whose body makes two or more `Radio::new(..)`, in a loop too, with no `.wrap(..)` or a last call of `.wrap(false)`. The last call decides. Arguments such as `.wrap(narrow)` are accepted. A row kept in a local before it is shown is not followed |
| `contract/no-global-state` | every `static` (including `static mut` and statics inside functions), `thread_local!` and `lazy_static!`; `std::fs` by path or `use`; `impl MemoProps for` and `impl PlainData for` (only the derives implement them; no allowed location); any source occurrence of `__split_for_bind` (only the `bind_tracked!` expansion calls it; no allowed location). Skipped: `#[cfg(test)]` modules, `build.rs`, `src/bin/`. Allowed in: stories and `ui-contract`'s `testing`, and the reviewed per-item list `NO_GLOBAL_STATE` in `workspace.rs` (a file and the item's identifier or `std::fs`), each entry with the fact or test-data cache that covers it. Clocks, called or passed as a fn value, are `contract/motion:clock`; `unsafe_code` is the workspace `forbid` plus `contract/unsafe-allow` |

Egui paths are resolved through the file's `use` items (one table per file, grouped, renamed and glob imports), so a craft type that shares a name with an egui type is not flagged unless it is imported from egui.

Names are resolved through the file's `use` items, per module scope: grouped imports, renames (`use egui::Margin as M`), module aliases (`use crate::theme as t`) and glob imports (`use crate::theme::*`) all reach the rule table, so `margin(4.0)` is flagged after `use crate::theme::margin`. A bare name that a fn in the same module defines is not extended through globs. Imports in a module do not apply in sibling modules.

A literal is a number, optionally negated, parenthesised, cast or in arithmetic; zero is never flagged. A name is flagged when a `const` or `static` in the same file with that name has such a value, unless it is a component constant: a module- or impl-level `const` with a doc comment, the named place for a dimension of one component's own drawing (craft-framework.md 5.4). A name that resolves to a component constant is not a literal size, and its initializer is its definition, so the literals in it are not flagged either. A `const` inside a fn body, a `static` and an undocumented `const` are flagged as literals. Consts are keyed by module and impl scope: a bare name takes the innermost scope that defines it, `Self::X`, `self::X`, `super::X`, `crate::X`, `Type::X` and `module::X` (last two segments) the scope they name, and a name with several candidates is flagged when any is non-zero.

## Markers

| Form | Covers |
|---|---|
| `// design: allow(reason)` at the end of a line | findings starting on that line |
| same, alone on a line | the next statement, match arm, field initialiser or item. For a `fn`, `impl`, `trait`, `mod`, `if`, `for`, `while`, `loop`, `match` or block it covers the header up to the opening brace, not the body |
| `//! design: allow(reason)` | the whole file |
| `allow[rule, family/..](reason)` | the same range, only for the listed rules |

`parse` and `clippy/inner-allow` findings cannot be covered by a marker. Markers with a short reason are `marker/empty`; unknown rules or an unclosed list are `marker/invalid`; a marker that covers nothing is `marker/unused`.

## Baseline

An existing code base can gate on new findings only:

```
craft-design-lint check --write-baseline design-lint-baseline.toml
craft-design-lint check --baseline design-lint-baseline.toml
```

The baseline stores error-finding counts per file and rule. The check fails when a count rises (a new file or rule counts from zero) and prints the findings of the rising files and rules. A file that does not parse always fails, and no baseline is written while one exists.

## Time bounds in tests

```
craft-design-lint time-bounds [--root DIR] [--baseline FILE | --write-baseline FILE | --all]
```

`time-bounds` scans `.rs` files under `crates/`, skipping `fixtures` folders. It reports test code that bounds wall-clock time. Such a test fails when a busy runner is slow.

| Rule | Flags |
|---|---|
| `time-bound` | `assert!`, `debug_assert!` or `prop_assert!` whose condition holds only while a clock reading stays under a limit (`t.elapsed() < limit`, `Instant::now() < deadline`, `limit > took`); `assert_eq!` and its variants with a clock reading on either side; a `then` or `else` block that panics once a clock reading passes a limit |
| `time-bound/marker` | a `// time-bound: allow(..)` marker that has no reason, is malformed, or covers nothing |
| `parse` | Syntax errors in files the check parses. It parses files that can hold a finding or declare an out-of-line module. It also parses a file if the initial scan skips more whitespace and comment bytes than the file contains. It reports files larger than 16 MiB and gives their size without reading them. |

A clock reading is a measured span (`elapsed`, `duration_since` and its `saturating_` and `checked_` forms, or the difference of two instants) or the current instant (`Instant::now()`, `SystemTime::now()`, or a module's `now()` such as `motion::now()`). Method calls and arithmetic can carry a reading through operations such as `min`, `max`, and `saturating_add`. A `let` or an assignment can store a reading in a local. The check skips span-reading methods on a local that a `let` binds to a non-clock value, such as a controllable clock.

A local set to `Instant::now()` or `SystemTime::now()` holds a sample. A local set to an offset instant such as `Instant::now() + wait` holds a deadline. Subtracting an untracked duration from an instant keeps the instant's classification. The check flags a comparison that requires a sample to be earlier than a deadline. A lower bound such as `t.elapsed() >= wait` or `Instant::now() >= deadline` passes on a slow runner. The time left until a kept instant (`deadline.saturating_duration_since(Instant::now())`) shrinks on a slow runner, so the check flags `remaining > Duration::ZERO`.

The check also flags a lower bound on a fixed duration minus elapsed time, such as `WAIT.saturating_sub(start.elapsed()) > Duration::ZERO`. An upper bound inside a disjunction with a literal `true` operand is exempt from the check.

A block or an `if` expression can return a reading through a tail expression. A `match` can return one through an arm body. The check tracks possible values after an `if`, a `match`, or a loop, including both elapsed and remaining time. A match with arms merges their outputs. The check tracks values across loop iterations and includes paths that skip a `for` or `while` body. Values at a trailing `break` contribute to the state after the loop. After the file-wide loop pass limit, the check scans each loop body once and merges its result with the entry state. It also tracks paths that skip the right operand of `&&` or `||` and classifies arithmetic operands in evaluation order. In a condition, a true `&&` result or a false `||` result requires the right operand to run. A `for`, `while let`, or `if let` pattern shadows outer locals in its body. A `let` chain also uses the new binding for later conditions. A `match` arm's pattern shadows outer locals in the guard and body of that arm. The check scans closures and async blocks and confines their assignments to their bodies.

A call of a local closure, or of a function that the same file declares, holds what the body returns, through its tail expression or a `return`, also inside `Some` and `Ok`. The check therefore flags a comparison of two timings, such as `let (small, large) = (time(1_000), time(8_000)); assert!(large < small * 9)`. `values.map(closure)` holds what the closure returns, and so do `and_then`, `filter_map`, `flat_map` and `map_while`, also with a function or a local that holds a closure. The check reads the closure once for each different element, up to a file-wide limit, and after that once with all of the elements. It does not follow whether a `Result` that the closure of `map` returns is `Ok`. A `?` on the time between two instants can return early, so whether the closure or function gives `Ok` or `Some` then depends on the clock. A closure or a function that returns a truth value, such as `took.is_zero()`, returns no reading. A method that the check does not know, such as `took.is_budget()`, may return a time. The check does not follow a time that a helper keeps in a `static` or a thread local and reads back. When a function, or a closure in a local, returns a time of its own beside one that it is given, the check follows only its own. A `let` of a tuple or a slice gives each local its own element, also in nested ones, and `pair.0` and `times[1]` read or assign one. A comparison of two tuples or arrays compares their elements; `<`, `<=`, `>` and `>=` stop at the first two that are different literals. A tuple or an array with more than 256 values counts as one value, and any field of it may hold a time that one holds. The check finds a function by its name in the enclosing blocks and their module, through an import from a module around it, or through `self::` or `super::`. It finds a type alias in the function's return type the same way. It follows a chain of up to eight functions. A `return` ends its path, unless it is under `#[cfg(..)]`. It does not follow methods, associated functions, or functions and aliases of other files. A function that returns the span between two instants it does not sample, such as `fn left(end: Instant, now: Instant) -> Duration`, returns no reading, because a test can pass it fixed instants. The time since `UNIX_EPOCH` counts as the instant it is taken from.

Test code is a test file (`tests.rs`, `*_test.rs`, `*_tests.rs`, a `tests_*` file or folder, anything under `tests/` or `benches/`, a `testing` folder below `src/`, `crates/testkit`), a file that test code declares with `mod`, a file with `#![cfg(test)]`, an item under `#[cfg(test)]`, or a function with a test attribute. The check also treats an explicit Cargo `[[test]]` target and the modules it declares as test code. Out-of-line module declarations may contain nested block comments. When a declaration loads a file using `#[path = "..."]`, the check looks for that file's child modules beside the file. For a plain declaration that loads `name.rs`, the check looks under `name/`. The check skips tests inside `proptest!` bodies.

Replace a time bound with a deterministic check: count the work done or assert a cap on it, wait on a handshake (a channel, a barrier, a flag the code under test sets), or pass the code a clock the test controls. A test whose purpose is timing takes `// time-bound: allow(<reason>)` at the end of the flagged line, or alone on the line above it. A standalone marker skips blank lines, line comments, and block comments. It covers the whole test function when the next code line starts the function's first attribute other than a doc comment, its signature, or `fn`.

`design/time-bounds.toml` can list files with a count of the time bounds each may keep. It lists none, so every time bound fails the check. The check fails when a file has more findings than its entry (a file that is not listed counts from zero) and prints the new findings. When a fix removes a site, the check passes and names the file: lower its count, or delete the file's table when the count reaches 0. Do not raise a count or regenerate the file to make room for a new bound. CI's Linux lint leg runs `cargo run --locked -q -p craft-design-lint -- time-bounds` on every pull request. The `--all` option lists every site without failing and counts the files sent to the parser. The library report also counts the markers it recognizes, including malformed and unused markers.

## Tests that pass on one system, by luck of timing, or without a check

```
craft-design-lint test-lint [--root DIR] [--baseline FILE | --write-baseline FILE | --all]
```

`test-lint` scans the same test code as `time-bounds`. `time-bounds` without options also runs it, so CI's Linux lint leg checks both on every pull request.

| Rule | Flags | Write instead |
|---|---|---|
| `test/temp-path-text` | an equality assertion between the text of a temporary folder's path (`dir.path().display().to_string()`) and an entry of a JSON report (`folders["read_folder"]`). A program that canonicalizes its folders reports `/private/var/..` on macOS and a `\\?\` path on Windows | canonicalize both sides |
| `test/committed-text` | an equality assertion between the whole text of a committed file (`include_str!`, `include_bytes!`, or a read of a path built from `CARGO_MANIFEST_DIR` and literals) and text that is not computed from a committed file, when `.gitattributes` does not fix the file's line endings. A Windows checkout can give the file CRLF | add `<path> text eol=lf` to `.gitattributes`, or compare lines |
| `test/thread-jobs` | `Host::builder(..)` without `.jobs(..)`, in a test that settles or idles a fixture and reads `texture_id`, itself or through functions of its file. The default jobs run on threads, so a picture can arrive after the fixture stops | `.jobs(Arc::new(InlineJobs))` |
| `test/control-click` | a click while a test holds Control without Alt or Command, in a function that names no operating system. On macOS it is a secondary click | give the fixture a fixed system, or expect what macOS does |
| `test/no-assertion` | a test with no assertion, panic, `unwrap`, `expect` or `?` that calls no function of the crate's test code or of a test kit that has one. Exempt are `#[should_panic]` and `#[ignore]` tests, tests that only name types, and tests whose name or file name has the word `hostile`, `panic`, `crash` or `overflow`, or a form such as `panics` or `overflowing` | assert what the code returns or changes |
| `test/sleep` | `thread::sleep` in the body of a test. A sleep in a loop that waits for a condition, in a closure or in a helper function is not flagged | wait for a channel, a flag or the state itself, or drive a controllable clock |
| `test/save-key` | a string literal in `SaveKey::new(..)` or `SaveKey::named(..)` that is not `crate_prefix.name`, in tests and in other code. The call compiles and panics when it runs. A key from a constant or a `format!` is not read, and neither are the calls under `#[should_panic]` and in a closure that `catch_unwind(..)` or a helper named for a panic runs. A closure in a local that the code also calls by its name elsewhere is read | `SaveKey::new("craft_dialogs.export.place")` |
| `test/held-folder` | in the code of `craft-font-store`'s store (`src/store.rs` and `src/store/`) outside tests, `std::fs`, `File::open` or a method such as `path.is_file()` on a file of a folder that the function holds open: `std::fs::read(folder.join(name))` after `Folder::hold(&folder)`. The path can lead to another folder by then. A folder is held from the call that opens it, by a parameter or a struct field of the type `Folder` or `Dir`, up to a `drop(..)`, also when only one branch drops it and goes on. Paths are followed through locals, `.join(..)` and the functions of the file, not into the functions of other files. A look at the folder's own path is not flagged, and neither is a folder that is used by path (`Folder::ByPath`). The module that implements the two types is not read | the method of the held `Folder` or `Dir` (`held.find(&path)`) |
| `test/name-count` | an assertion that the nodes of an access tree with a name are a number other than zero, when the count looks at the name alone (`tree.keys().into_iter().filter(\|key\| tree.name_of(*key) == Some("Save")).count()`), itself or through a local that is not `mut`, a closure or a function of the file. One row or button can put its name on several nodes. An expected number that is only a parameter or a constant is not flagged | take the nodes of one role (`fixture.by_role(Role::TREE_ITEM)`) and compare their names with the expected list |
| `test/visible-center` | an assertion that a clip or a view (`clip`, `clip_rect`, `viewport`, `view`, `visible`, `shown`) contains the center of a rect: `clip.contains(row.center())` holds while half of the row is cut off. A center held in a local or that the test also clicks or moves to is not flagged, nor is a rect that another condition of the test compares with the view, one axis of a view, or a comparison in a helper function. A center that the test only prints is flagged | `clip.contains_rect(row)` |
| `test/window-os` | the test kit's `Windows::new()` or `Windows::default()`, or `Windows::with(..)` over `ShellInfo::default()`, in a test that opens a window of the runtime (`WindowSpec`, `DocumentWindow`, `ViewportWindow`, `DockArea`, `Palette::full_window`, `Mount::viewport`) and reads its level, owner or visibility (`.window_level`, `.owner`, `.visible`, or a pattern, comparison, `contains` or assertion of `ViewportCommand::WindowLevel` or `ViewportCommand::Visible`), itself or through functions of its file, when none of them names an operating system. The test runs on the build host's system: a palette is topmost on Linux and macOS, while on Windows it is an ordinary window that its owner carries. A command that the test only sends is not flagged, nor is a test whose viewports egui opens | run the test for each system: `ShellInfo::default().os(os).caps(Caps::native(os))` |
| `atomic/unflushed` | a call of an atomic write of `craft_atomic` (`atomic_write`, `write_new` and their variants, also on `WriteOptions`) outside test code, in a function that names neither `written_but_not_flushed` nor a helper with `unflushed` or `not_flushed` in its name. The write also fails when the file is in place and only its folder could not be flushed, so its caller reports a failed save. `let _ = ..` is not flagged, nor is a write passed on as a value, and `craft_atomic` itself is not checked | `match atomic_write(path, bytes) { Err(e) if written_but_not_flushed(&e) => Ok(()), written => written }`, or a marker that says why the caller needs the flush |
| `test/wheel-focus` | a wheel (`wheel(..)`, `wheel_lines(..)`, `trackpad(..)`, `Event::MouseWheel`) turned with the pointer over one number field after the test typed into another one and did not move the focus. A focused number field takes the wheel wherever the pointer is, so it steps instead of the field under the pointer. Fields go by the label the test finds them by, also through functions and closures of the file. A function that only finds a place stands for the control that it finds, whatever label it takes. A label counts as a number field's when a test of the file types a number into it or reads it with `number(..)`. Each fixture has its own focus. A test that reads the focused field after the wheel is not flagged, also when a function of the file reads it or turned the wheel, nor is one that presses Tab or Escape, clicks, or calls a function of another file that can move the focus. A wheel with Alt, Control or Command is not flagged, also while `Fixture::hold` holds one, nor is an event kept in a local. A test that sets `pointer_scoped_field_wheel(..)` to anything but `false`, itself or in a function of the file that it calls, is not flagged. After a click on another control, only `number(..)` and an assertion read the field, until the test types into it again. A read of another fixture does not count when the function built both fixtures in locals and drove both, when it built the one that it reads from no other local, or when it takes both as parameters of one type and one of them as `&mut`. A local for a control (`let field = right.target("Width")`) reads the fixture that the control is in, and a function of the file that takes several fixtures reads the one whose parameter it uses | click the field, then turn the wheel: `fixture.click(&field)` |
| `thread/spawn` | `std::thread::spawn` or `Scope::spawn` outside test code, called or passed on as a value. Both panic when the system can start no more threads. A scope is the parameter of the closure that `std::thread::scope(..)` runs, or a parameter of the type `std::thread::Scope`, also through a `let`; one in a field is not followed. The `spawn` of another library is not flagged, nor is an item under a `cfg` that only tests or a feature for tests turn on (`any(test, feature = "testing")`), a file that only such items declare, a build script or an example, or a file that only those declare. Code under `any(test, windows)` is checked, and so is a file that a product module and a test both declare. A name is followed through imports, the modules written out in the file, and `self`, `super` and `crate` within the file. The arguments of `stringify!`, `quote!` and `quote_spanned!` are not read, unless the file defines or imports another macro of that name | `std::thread::Builder::new().spawn(..)` or `.spawn_scoped(scope, ..)`, and do the work on the calling thread or return the error when it fails |
| `file/private-mode` | `.mode(0o600)`, `.mode(0o700)` or another mode for the owner alone, outside test code, for a file or folder that gets the access list of its folder on Windows, since its function gives it none there. The functions `create_private_*`, `open_new_private_file*` and `restrict_to_owner*` of `craft_platform::owner_only`, which is the crate `craft_owner_only`, give one. A `DirBuilder` needs one for a folder and `OpenOptions` one for a file; for a builder that the function does not name, the owner's execute bit makes it a folder. They count in the code of the function that Windows compiles, and in the functions of the file that this code calls. A local or a parameter with the name of a function hides it while it is in scope. One counts for every file, or every folder, of its function, and a `cfg` that also depends on a feature counts as one that holds. For a function with `#[cfg(unix)]`, the function of the same name for Windows is read, and one without a counterpart is not flagged. Neither is a call with no `cfg` around it in its file, which is a file for Unix. For `self.name(..)`, a method of the type in the same module is read first, then one of a type of that name anywhere in the file. A call such as `Store::<T>::name(..)` is read as one of the method in an `impl` for the same arguments or for a parameter in their place, and `Store::name(..)` as one in an `impl` for every argument. A parameter that is there twice takes one type only. A method of an `impl` with bounds counts only for `self.name(..)` and `Self::name(..)` in an `impl` with the same arguments and bounds, since the rule does not read which types have a trait. A mode can be a constant of the file, one of a type or trait included, a choice, or integer literals in any radix with `&`, `\|`, `^` and `!`. An import or a constant outside test code counts in the whole file. A mode set with `set_permissions(..)` is not read, and neither is a function of another file or one named by a path that starts with `crate`. The rule reads the files that `thread/spawn` reads | under `#[cfg(windows)]`, `owner_only::create_private_dir(..)` for a folder and `owner_only::create_private_file_for_current_user(..)` or `owner_only::open_new_private_file(..)` for a file; for one that holds no credential and has to work on FAT32 and exFAT too, the function whose name ends in `_where_kept` |
| `http/logged-credential` | outside test code, in a file that names `ureq`, a credential that is added to a request in a function that does not ask `craft_http_log::records_bytes()`. At trace level the client writes the bytes of requests to the log. A credential is a `.header(..)` or `.header_raw(..)`, or an `insert` or `append` on `headers_mut()` (including through `?`, `.unwrap()`, `.expect(..)` and parentheses), whose name says so (`Authorization`, `Cookie`, `X-Api-Key`, a name with the word `token`) or comes from the caller, and a field such as `client_secret` or `refresh_token` in `.send_form(..)`, `.query(..)`, `.query_pairs(..)`, `.query_raw(..)` or `.query_pairs_raw(..)`. Local bindings follow scope, including patterns, constants of a function and names bound to string literals or to other locals. An assignment inside a branch, loop, closure or `cfg` part keeps a possible credential, and so does a `let` under a `cfg`. Headers on responses built from `Response` or returned by `call`, `send*` or `run` are skipped. A credential in a query needs `records_addresses()` too. A function is not flagged when it calls one of the file that asks and adds no credential, nor is a private one when every function of the file that names it passes. Calls of methods are followed on `self`, a local for it and a parameter of the type. A call of an `async` function that asks counts even when nothing awaits it. A question in a closure, an async block or a statement under a `cfg` covers only what that part sends, and its place in the function does not count. An import counts in its whole module, and a question in the closure of `is_some_and`, `and_then`, `map_or` or `map_or_else` counts for the function. A function of another file is not followed, and neither are a user name and password in an address, a secret in a JSON body, and a map of headers kept in a local. Rare forms are not told apart either: a header name that a loop sets after the request, for its next turn, and a field in an array written `[pair; 1]` are not found, two functions of one name inside two other functions count as one, a call by a name that a local under a `cfg` has too does not count as a call of the function, and an attribute such as `#[cfg(test)]` on an element of a list is not read. The code that `thread/spawn` leaves out for tests, build scripts and examples is not checked | `if craft_http_log::records_bytes() { return Err(..) }` right before the request |
| `server/waiting-places` | a `for` loop over `listener.incoming()` outside test code whose body keeps no place from `admit` or `admit_tcp`. A place that no pattern names, as in `if let Err(why) = connections.admit_tcp(&stream)`, is not kept, except in a `match` or an `if let` whose own code uses the connection, as in `Ok(_) => serve(stream)`, in the guard `Ok(_) if serve(&stream)` or in a later condition of the same `if`: the place is there until that code ends. A connection that is served after that code has no place, so a use there does not count when later code in the loop's body uses the connection again, unless the first use gives the connection away by value or its code ends with `continue`, `break` or `return`. A `break` out of a labeled block ends only that block. A value given away in code that may not run, as on one branch of an `if`, on one arm of a `match`, in the body of a `while` or behind a further condition, can still be used later. Later code is the statements after the one with the place: a use in the rest of the same statement, as in the block of an `if` whose condition is the whole `match`, is not looked at. The new value of `let stream = match connections.admit_tcp(&stream) { .. }` counts as the same connection, because it can be made from it. A question to the connection, as in `stream.peer_addr()` or `TcpStream::peer_addr(&stream)`, a setting, `shutdown` and `drop(stream)` are no use, before or after, and neither is a use in an arm or a field under `#[cfg(test)]`. A macro's arguments, an `async` block that is awaited directly and a closure that is called on the spot count as code that runs there, but a call of `admit` in a macro's arguments is not followed. A use in a closure without `move` counts there too, also when the closure takes the connection and runs later. A call in a closure in the loop body counts. The rule checks files whose source contains `Listener` (such as `TcpListener` or `UnixListener`). In those files, a loop over another type's `incoming()` is also reported and takes a `// server/waiting-places: allow(<reason>)` marker. A server that counts the connections that have not signed in together with its clients lets them keep a client with the token out. A loop around `listener.accept()`, an iterator kept in a local and a call of `admit` in another function are not followed. `self.incoming()` is not flagged, nor is the code that `thread/spawn` leaves out for tests, build scripts and examples | a place of `craft_control_protocol::connections::Connections` for each connection, from `admit_tcp` for a `TcpStream` or from `admit`, which takes a function that closes the connection, for another stream such as a `UnixStream`, and `craft_testkit::waiting::fill_waiting_places` in the server's tests |
| `test/random-seed` | a generator of `rand` that the system seeds (`thread_rng()`, `rand::rng()`, `rand::random()`, `from_entropy()`, `from_os_rng()`, `OsRng`) in test code: the test gets other input on every run and can fail a change that has nothing to do with it. Also a `TestRunner` whose seed or generator the `PROPTEST_RNG_SEED` of CI and of the nightly run does not replace: `TestRunner::deterministic()`, `TestRunner::new_with_rng(..)`, or `rng_seed: ..` in a function that makes a runner and does not read the variable. In `proptest!` the variable replaces the config's seed, so any config passes there. `getrandom` passes too, since the tests use it for names of folders and sockets | a property test with the default seed or `craft_testkit::prop::config`, or a generator seeded with a number |
| `test/system-unwrap` | `unwrap`, `unwrap_err`, `expect`, `expect_err` or `panic!` under a `cfg` with `test` inside `all(..)` that also names a system, such as `#[cfg(all(test, unix))]`. The clippy settings that allow them in tests do not see that `test`, so clippy refuses them, and only on that system. A `#[test]` function is not flagged, nor is code with a `#[cfg(test)]` of its own around it, with an `allow` of the clippy lint or of `clippy::restriction` in the file, or in the value of a constant, where clippy allows it. A file that such an item declares is not read, and neither are integration tests and the lint levels of the crate's root | two attributes: `#[cfg(test)]` and `#[cfg(unix)]` |
| `root/unchecked` | each place outside test code and test support that runs a command as root: `run_as_root` of `craft-update`, the field `run` of `Root` (only in `craft-update` files), a call of `pkexec()` other than `pkexec().is_some()` and `pkexec().is_none()`, and a string that is the name or the path of `pkexec`, `sudo`, `doas` or `run0`. The rule goes by names, so it also reports uses of another function named `run_as_root` or, in `craft-update`, another field named `run`. A renamed import of `run_as_root` or `pkexec` is followed in the module or the block that has it, and in the modules of the same file through `self::` and `super::`, also in a `use self::..` or a `use super::..`. Through another module's name it is not followed. A parameter or a local with the same name as such a renamed import is reported when code uses it. When two imports under different `cfg`s give the same name, another import of that name follows only the first. An attribute such as `#[cfg(test)]` on an element of a list is not read, so the element is reported. A program name written with escapes, such as `\x73udo`, is found only in a file that also contains `run_as_root` or the plain name of one of the programs. A file that the command installs can change while the password prompt is open. The two functions that find and start `pkexec`, in `craft-update`'s `src/install.rs`, are not read. Neither are a shell script in a string and a macro whose arguments are not expressions | for a command of `craft-update` that installs a file, `root_step::with_checked_copies(&command, &[root_step::target(&download)])`, which copies the file as root and compares its SHA-256. `root_step` is private to `craft-update`, so a command of another crate that takes a file does the same itself: it copies the file as root and checks the copy before it uses it. Every such place has a marker that says why the command is safe |
| `random/source` | a random value outside test code that another run can have too, or random numbers whose error is dropped. It reports the time (`SystemTime::now()`, `Utc::now()`, `unix_now()`) or `process::id()` in a value whose name has the word `entropy`, `guid`, `id`, `key`, `nonce`, `salt`, `secret`, `seed`, `token` or `uuid`, or in what a hash reads, also through the locals of the function: `let now = SystemTime::now(); let salt = mix(now);`. In a call like `set_key(unix_now())`, the rule uses the called function's name regardless of the parameter's name. A name with the word `pid`, `process` or `thread` is not flagged. It reports the standard library's `RandomState::new()` and `RandomState::default()`, whose keys are the same on every page load in a browser, except as the hasher of `with_hasher(..)`. It reports `getrandom::fill(..)`, `getrandom::u64()` and `try_fill_bytes(..)` under `let _ =`, `.ok();`, `drop(..)`, `.unwrap_or(..)`, `.unwrap_or_default()`, `.or(Ok(..))` or `.or_else(\|_\| Ok(..))`, including when a local holds the result. It does not follow the time into another function or a field, and does not find an error that a `match` or an `if` drops. Neither does it follow a random result through braces or parentheses around the call or its pattern or through `map_or_else(..)`, a hash that a local gets after its `let`, or a local that a block copies and then sets again inside the value. It skips assignments that take a tuple apart and `Hasher` and `Default` methods called by the trait's name | a number from `getrandom`, with its error returned or shown |
| `test/marker` | a marker of one of these rules that has no reason, is malformed, or covers nothing | |

The marker `// <rule>: allow(<reason>)`, such as `// test/sleep: allow(the server measures this idle time)`, covers only the rule it names. It covers the same lines as a `time-bound` marker. An `atomic/unflushed`, `thread/spawn`, `random/source` or `file/private-mode` marker above a function outside test code covers that function. An `http/logged-credential` or `root/unchecked` marker covers only its line or the next code line.

`design/test-lint.toml` lists the files that had findings when the check was added, with a count per file and rule. It works like `design/time-bounds.toml`: the check fails when a count rises and prints the new findings. Do not raise a count to make room for a new one.

## Workspace check

`craft-design-lint structure --config design-lint.toml` from the repository root runs the structure checks and, over the config's paths, every rule of the egui-ban and API tables. The layer map is the rules' scope: a file's layer comes from the map, "allowed in" locations from spec 24.1 (`runtime::egui` and its submodules), egui linkage from `cargo metadata` dependencies, and `harness = false` targets from the `[[test]]` tables. Exit code 1 on any error. `cargo test -p craft-design-lint --test workspace` runs the same check.

## Structure checks

`craft-design-lint structure [--root DIR] [--config design-lint.toml]` runs the repository-wide checks of spec chapter 24 from `cargo metadata --no-deps` and the files under `design/`. Without `--config`, the repository's `design-lint.toml` supplies exemption sites when it exists. With `--config`, the command also runs the workspace check described above. Every file starts with `config_version = 1`. Findings are rustc-style lines; exit code 1 on any error.

| Rule | Reports |
|---|---|
| `layer/map` | a malformed layer file: module outside the crate's range, duplicate path, bad internal range, `row` misuse, a map for a crate that does not exist |
| `layer/unmapped` | a module of a multi-layer crate with no entry |
| `layer/import` | a `use` or qualified path whose defining module (through `pub use` re-exports and globs, across crates) is in a higher layer |
| `layer/internal` | a use from a layer above an internal module's range |
| `exception/unlisted`, `exception/stale`, `exception/expired`, `exception/invalid` | sites without an entry or beyond its count; entries listing more than exist (the ratchet: counts fall, never rise); entries whose `expires` milestone landed; malformed entries |
| `graph/layer`, `graph/tokens-services`, `graph/egui` | normal dependencies against the layer ranges; `graph/egui` covers layers 0 and 1 (egui family, winit, wgpu; `accesskit` in layer 0) |
| `features/gate` | a Cargo feature of a mapped crate that gates no optional dependency, directly or through a workspace crate's feature |
| `clone/baseline`, `clone/slack` | a family's duplicated tokens above or below its baseline |

`graph/*` and `features/gate` breaches are excused by exception entries with the same rule and the subject as `path` (`craft-window->egui`, `<crate>/<feature>`).

### Layer map: `design/layers/<crate>/`

```toml
# crate.toml
config_version = 1
lowest = 2          # with highest; or `outside = true` for a crate outside the layers
highest = 7
# row = "tokens"    # layer-0 crates only: "tokens" or "services"
```

```toml
# <family>.toml (any file name but crate.toml)
config_version = 1

[[module]]
path = "primitives::sense"   # relative to the crate root; `crate` is the root file only
layer = 3                    # or `outside = true`
internal = [2, 4]            # optional: layers above 4 may not use it
```

The longest matching path wins; a crate with `lowest == highest` needs no entries. The root file takes the highest layer unless `crate` is mapped.

### Exceptions: `design/exceptions/<crate>/<family>.toml`, `design/exceptions/milestones.toml`

```toml
config_version = 1

[[exception]]
name = "window-egui-dependency"   # unique across all files
kind = "dependency"               # marker, exempt, expect, probe, bridge, shim, pointer-only, canvas-tool, menu-entry, dependency, feature
rule = "graph/egui"               # rule id, family or `*`
path = "craft-window->egui"       # file, directory or subject; omit for the whole crate
reason = "native window code calls egui until the cut-over"
count = 1                         # default 1
expires = "cutover-3"             # required for bridge and shim
```

`milestones.toml` holds `config_version = 1` and `done = ["cutover-1"]`. Sites come from `// design: allow[rule](reason)` markers, `#[expect]`/`#[allow]` of `clippy::disallowed_*` lints, `[[exempt]]` entries of the `--config` file, and the graph and features checks.

### Clone baselines: `design/clones/<crate>/<family>.toml`

```toml
config_version = 1
paths = ["crates/ui-widgets/src/buttons"]
duplicated-tokens = 0   # default 0
```
