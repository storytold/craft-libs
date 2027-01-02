# Local skrifa 0.47.0 copy, renamed craft-skrifa

This is the crates.io skrifa 0.47.0 package (MIT OR Apache-2.0) under the name `craft-skrifa`, with the local patches
listed below. `.cargo_vcs_info.json` names the commit it was packaged from,
`59fcc3b4833c3e5032309bf1b75e50c5cff8fda2`, in
[googlefonts/fontations](https://github.com/googlefonts/fontations/tree/59fcc3b4833c3e5032309bf1b75e50c5cff8fda2/skrifa).

Every file here except this one, `SOURCE.json`, `rustfmt.toml` and the files in the table below is byte for byte the file
in the `.crate` archive. `rustfmt.toml` keeps the workspace's `cargo fmt --all` from changing them. `SOURCE.json` records
the hash of the `.crate` download (`source_archive_sha256`) and, for every file kept, the hash in the package
(`source_sha256`) and the hash here (`sha256`). `local_patches` describes each local change. No file of the package is
left out.

## Local changes

A TrueType program may run 1,000,000 instructions, and the instructions a condition skips have a limit of the same size.
Some instructions do an amount of work that the font chooses, which neither limit counted: a glyph program of 32 KB with
20 points ran for 25 seconds. The `craft-font-instructions` tests in `src/interpreter_tests.rs` cover each change in the
interpreter.

| File | Change |
|---|---|
| `src/outline/glyf/hint/engine/outline.rs` | FLIPPT, SHP, SHPIX, IP and ALIGNRP repeat for the loop counter that SLOOP sets, up to 65,535 times, and an empty stack gave them point 0 each time. When the stack holds fewer values than the count, they now reset the counter to 1 and pop and move no points, or give `ValueStackUnderflow` in pedantic mode. FreeType does the same. Code comments label the change `Craft patch (loop count over the stack)`. |
| `definition.rs`, `engine/definition.rs`, `engine/misc.rs`, `engine/mod.rs`, `engine/outline.rs` and `engine/stack.rs` in `src/outline/glyf/hint` | The limit on skipped instructions also counts the values that NPUSHB, NPUSHW, PUSHB, PUSHW and GETVARIATION push (a quarter each), the values that MINDEX moves (1/64 each), the definitions that CALL, LOOPCALL, FDEF, IDEF and an instruction defined by IDEF search when the number is not its own index (1/16 each), the contours that IUP walks (1/16 each), and the instructions in the body of FDEF and IDEF. Past the limit the program ends with `ExceededExecutionBudget`. Code comments label the change `Craft patch (work of one instruction)`. |
| `engine/outline.rs`, `projection.rs` and `zone.rs` in `src/outline/glyf/hint` | MIRP with a twilight point multiplies the distance by the freedom vector as a 2.14 number, which gave a quarter of the distance before. ISECT negates with wrapping, and IUP and the instructions that measure in the unscaled outline (MD, MDRP) subtract with wrapping, where a difference of 2^31 stopped a build with overflow checks. FreeType does the same. Code comments label the change `Craft patch (arithmetic of FreeType)`. |
| `control_flow.rs`, `dispatch.rs` and `outline.rs` in `src/outline/glyf/hint/engine` | Each program starts with an empty stack, where the control value program had the values that the font program left. JMPR, JROT and JROF to before the program give `InvalidJump`, where the program ended without an error. MSIRP with a twilight point sets the original point before it moves it, where the original point kept its old position plus the distance. FreeType does the same. Code comments label the change `Craft patch (state of FreeType)`. |
| `hint.rs`, `mod.rs`, `glyf/mod.rs`, `glyf/hint/error.rs`, `glyf/hint/instance.rs` and `delta.rs`, `dispatch.rs`, `mod.rs` and `outline.rs` in `glyf/hint/engine`, all in `src/outline` | `DrawSettings::with_work` and `HintingInstance::new_within` take the work of the programs from a number of instructions that the caller keeps for many glyphs. Each instruction counts as one, and so do each skipped instruction, each point or value that SLOOP or a DELTA instruction takes from the stack, four points that IUP, SHC, SHZ, FLIPRGON or FLIPRGOFF can visit, and 16 values of the memory that a program gets; the work of one instruction counts as in the row above. When less is left than a program needs, the number becomes 0, and the drawing ends before anything is sent to the pen, with an error for which `HintError::is_over_work_limit` is true. Without such a number nothing changes. Code comments label the change `Craft patch (work of many programs)`. |
| `Cargo.toml`, `Cargo.lock` | The package is named `craft-skrifa` and the library `craft_skrifa`. |

Every change here updates this table and `SOURCE.json` in the same commit.

## Using it

The directory is excluded from the workspace. `craft-font-instructions` depends on it by path and runs TrueType
instructions with it. The name differs from skrifa's so that a project that takes `craft-font-instructions` by git gets
this copy without an entry in its own `[patch.crates-io]`, and so that it does not clash with `vendor/skrifa`, which such
entries name. No type of this copy is in the interface of `craft-font-instructions`. Everything else that uses skrifa 0.47
still gets it from crates.io.

A change of the skrifa version in the root manifest needs the same version here, with the changes above.

## Tests

The package's own tests read fonts from the `font-test-data` crate. `Cargo.toml.orig` names it as a dev-dependency, but
the published `Cargo.toml` leaves it out, so the tests do not build from the archive. No workflow runs clippy on this
copy. Check that the copy builds on its own from this directory:

```sh
cargo check --locked
```

Cargo writes to `target/` in this directory, which the root `.gitignore` excludes.
