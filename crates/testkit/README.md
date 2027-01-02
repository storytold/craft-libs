# craft-testkit

Test support shared by the Craft apps and the craft-libs crates. Apps and craft-libs crates take it
under `[dev-dependencies]`:

```toml
[dev-dependencies]
craft-testkit = { git = "https://github.com/storytold/craft-libs", rev = "<commit>" }
```

## Overview

`craft-testkit` provides lightweight, non-panicking source guards that prevent applications in the Craft ecosystem from repeating platform defects that were previously diagnosed and resolved in peer applications:

1. **`predefined_quit`**: Flags direct calls to `muda`'s `PredefinedMenuItem::quit` outside comments, strings and character literals, also with whitespace or a line break around `::`, in the qualified form `<muda::PredefinedMenuItem>::quit`, and through a `use muda::PredefinedMenuItem as ...` rename. A type of the same name reached through another crate or module, such as `other::PredefinedMenuItem::quit`, is not flagged. On macOS, this predefined menu item routes directly to `NSApplication terminate:`, completely bypassing application dirty document checks and unsaved changes save prompts. Applications should instead wire Quit through `craft-quit` lifecycle interceptors.
2. **`wgsl_float_literals` / `wgsl_float_literals_in`**: Scans WGSL shader sources and flags decimal and hexadecimal float literals whose value, rounded to `f64`, exceeds `f32::MAX` (such as `3.40282347e38` or `0x1p+500f`), or 65504, the largest finite `f16`, for a literal with an `h` suffix. A literal that exceeds the maximum by less than `f64` precision rounds to the maximum and is not reported. Integer literals are not checked. Some native compilers round such literals down, but browser WebGPU compilers reject them with pipeline compilation errors, forcing applications into CPU fallback rendering. `f32::MAX` can be written as the hex float `0x1.fffffep+127f`, which equals it, or as the decimal `3.4028234663852886e38`, which rounds to it.
3. **`std_instant`**: Flags `std::time::Instant` outside comments and strings: the full path, `<m>::Instant` where a `use` binds `m` to `std::time`, and each `use` that imports `std::time::Instant` or `std::time::*`, under any name. The parts of a path may be split by whitespace, comments or line breaks. Other crates' `Instant` (such as `web_time::Instant` or `tokio::time::Instant`) is not flagged, and neither is an item whose `cfg` attribute is false on `wasm32-unknown-unknown`; code before that attribute or after its item on the same line is still checked. A `mod name;` inside such an item also skips the module's file (`name.rs` or `name/mod.rs`, or the file a `#[path]` attribute names) and the files of the modules declared in it, when they are among the files passed in and no declaration outside such items also reaches them. On that target, `std::time::Instant::now()` panics at runtime with `"time not implemented on this platform"`. Code targeting the web must use `web_time::Instant`.
4. **`rust_sources`**: Recursively discovers a crate's `.rs` source files while excluding integration tests (`tests/`), benchmarks (`benches/`), examples (`examples/`), test modules (`tests.rs`, `tests_*.rs`, `*_tests.rs`, `*_test.rs`, `test.rs`), build artifacts (`target/`, any folder holding a `CACHEDIR.TAG` file that starts with the line `Signature: 8a477f597d28d172789f06886806bc55`, `.git/` and other folders whose name starts with `.`) and symbolic links, which it does not follow. A file over 8 MiB, more than 256 MiB in all or more than 50,000 files returns an error; `rust_sources_with_limits` takes other limits. It is not built for `wasm32`.

## Random test input: `rng`

`craft_testkit::rng` holds two seeded generators for repeatable test input. They are not suitable for cryptography.

| Type | Recurrence | Output |
|---|---|---|
| `XorShift64` | `x ^= x << 13; x ^= x >> 7; x ^= x << 17` | the new state |
| `XorShift64Star` | `x ^= x >> 12; x ^= x << 25; x ^= x >> 27` | the new state multiplied by `0x2545_F491_4F6C_DD1D` |

Each type has `new(seed) -> Result<Self, SeedError>`, which returns `SeedError::ZeroSeed` for a seed of 0, and these methods:

- `next()` advances the state and returns one draw.
- `below(n)` returns one draw modulo `n`. A bound of 0 returns 0 and still takes a draw. A draw is never 0, so it is one of the 2^64 - 1 values from 1 to 2^64 - 1. When `n` divides 2^64 - 1, every result is equally likely: `below(3)` is unbiased over all nonzero states. For any other `n`, the results from 1 to (2^64 - 1) mod `n` each come from one more state than the other results, and the bias can be large: on a 64-bit target, `below(2^63 + 1)` returns 1 twice as often as 0.
- `byte()` returns the low 8 bits of one draw.
- `fill(out)` sets each byte of `out` to one `byte()`, in index order. An empty slice takes no draw.

A suite that switches to `rng` keeps the generator and seed it uses today, so its inputs do not change. The module builds for `wasm32-unknown-unknown`.

## Epistemic Scope: Syntactic Guards vs Runtime Validation

Source-level guards provide deterministic syntactic evidence about codebase structure:

### What They Establish
- Checked source files do not contain forbidden symbol invocations, known out-of-range literal representations, or platform-hazardous imports.
- Reusable, deterministic checks that run in milliseconds as regular Cargo tests without external runners.

### What They Cannot Establish
- **Runtime execution safety**: Syntactic checks do not verify whether code branches actually execute at runtime.
- **Semantic type resolution**: The scanners follow `use` renames within one file only. They do not resolve paths through other modules or re-exports, a rename of `std` itself, or expand macros.
- **Complex target predicates**: `std_instant` evaluates `cfg` predicates (`all`, `any`, `not`, `unix`, `windows` and the `target_*` keys) for `wasm32-unknown-unknown`, on outer attributes for the item that follows and on inner attributes (`#![cfg(...)]`) for the rest of the module, and on `mod name;` declarations for the module's file and its descendants. It compares file paths as text, so the files must come from one `rust_sources` call or be named the same way. A predicate that depends on a feature or on `test` is not known from the source, so its item is checked. Applications should scope `std_instant` tests to the specific crates that compile into their web distribution.
- **Driver and host OS behavior**: Syntactic checks do not verify WebGPU driver compatibility or host window manager event dispatch.

Source guards serve as fast, zero-dependency regression gates in application test suites, complementing platform integration tests and CI workflows.

## Consumer Adoption Examples

### 1. PhotoCraft: Adopt `wgsl_float_literals` and `predefined_quit`

In `photocraft/crates/gpu/src/lib.rs`, replace the in-tree `decimal_float_literals` helper with `craft_testkit::wgsl_float_literals`:

```rust
#[test]
fn shader_float_literals_fit_f32() {
    let bad = craft_testkit::wgsl_float_literals(SHADER);
    assert!(
        bad.is_empty(),
        "float literals outside f32 finite range reject on WebGPU (Tint):\n{}",
        bad.iter().map(|f| f.to_string()).collect::<Vec<_>>().join("\n")
    );
}
```

In `photocraft/apps/photocraft/tests/native_menu_tests.rs`:

```rust
#[test]
fn no_unintercepted_predefined_quit_in_menu() {
    let sources = craft_testkit::rust_sources("src").expect("scan sources");
    let findings = craft_testkit::predefined_quit(&sources);
    assert!(
        findings.is_empty(),
        "predefined muda Quit bypasses dirty document save prompts:\n{}",
        findings.iter().map(|f| f.to_string()).collect::<Vec<_>>().join("\n")
    );
}
```

### 2. FilmCraft: Adopt `std_instant` and `wgsl_float_literals`

In `filmcraft/crates/engine/src/wasm_clock_tests.rs`, replace in-tree textual search with `craft_testkit::std_instant`:

```rust
#[test]
fn no_std_instant_in_code_the_web_build_runs() {
    let sources = craft_testkit::rust_sources(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .expect("scan engine sources");
    let findings = craft_testkit::std_instant(&sources);
    assert!(
        findings.is_empty(),
        "std::time::Instant panics on wasm32; use web_time::Instant:\n{}",
        findings.iter().map(|f| f.to_string()).collect::<Vec<_>>().join("\n")
    );
}
```

## Test fonts

The `fonts` module makes test fonts from font bytes the caller supplies. It reads no file and no environment variable, prints nothing, and builds for `wasm32-unknown-unknown`.

- **`fonts::rename_family(bytes, from, to)`** returns a copy of one standalone face with the family name `from` replaced by `to`, which must have the same length in UTF-16 code units. It changes the family name records (name IDs 1, 16 and 21) whose value is `from`, and full names (ID 4) that are `from` or start with `from` and a space. At least one family record must hold `from`. It reads UTF-16BE and Macintosh Roman records, writes only ASCII names into Macintosh Roman records, leaves the PostScript name (ID 6), other names and other tables as they are, and writes the `name` table checksum and the `head` table's `checkSumAdjustment`.
- **`fonts::collection(faces)`** returns a TrueType collection (TTC 1.0) holding standalone faces. Each face gets its own copy of every table, tables start on four-byte boundaries, offsets count from the start of the collection, `checkSumAdjustment` is zero, and every table checksum matches the bytes in the collection.

Both return a `fonts::FontError` instead of panicking: names of different lengths, a name that no family record holds, a face shorter than its table directory, a table or name string out of range, a collection given as a face, or output past the 4 GiB a collection's offsets reach. The layouts come from the OpenType font file and `name` table chapters: <https://learn.microsoft.com/en-us/typography/opentype/spec/otff> and <https://learn.microsoft.com/en-us/typography/opentype/spec/name>.

The tests that call the copies in VectorCraft, DesignCraft and WordCraft need each app's font database and its bundled fonts, so they stay in the apps. `tests/it/fonts.rs` tests the module on faces it assembles from bytes.

## Test JPEG files

**`jpeg::gray(factors, scans)`** returns a baseline JPEG of 8 x 8 pixels with three components whose samples are all 128. `factors` has the sampling factors of each component as the frame header holds them, and `scans` has the numbers of the components in each scan. Use it to test a reader with a frame that encoders seldom write, such as one whose first component has fewer samples than the second. It builds for `wasm32-unknown-unknown`.

## deadline

The `deadline` module is not built for `wasm32`.

The limits in this module guard against a hang. Elapsed time does not decide a result: a test fails on
a limit only when nothing has arrived by then.

`with_deadline(limit, label, f)` runs `f` on its own thread and returns its value. A panic in `f` is
raised again in the test with its original payload. A value or panic that arrives after the limit is
still the result. When `f` has neither returned nor panicked within the limit, the test fails with a
message that names `label`, the limit and the variable that sets it. The limit counts from the start
of the thread.

`wait_until(limit, what, &signal, cond)` calls `cond` on the test's thread at once, and again each
time another thread calls `signal.raise()`, until `cond` returns `true`. The thread that changes the
state `cond` reads raises the `Signal` after each change. A raise that comes while `cond` runs makes
`wait_until` call `cond` again straight after. The limit counts from the start of the call. When the
limit has passed and the latest call of `cond` returned `false`, the test fails with a message that
names `what`, even if the signal is still being raised.

```rust
use std::time::Duration;
use craft_testkit::deadline::{DeadlineLimit, Signal, wait_until, with_deadline};

// The default of 30 s; CRAFT_TEST_TIMEOUT_SECS replaces it.
let pixels = with_deadline(Duration::from_secs(30), "decode seed 7", move || decode(&bytes));

// The app's own variable replaces the default instead.
let limit = DeadlineLimit::new(Duration::from_secs(30)).with_variable("FILMCRAFT_HOSTILE_TIMEOUT_SECS");
with_deadline(limit, "hostile input 12", move || parse(&input));

// The export job calls `done.raise()` after it changes its state.
let done = Signal::new();
wait_until(Duration::from_secs(10), "the export to finish", &done, || job.is_done());
```

### The limit variable

A `Duration` reads `CRAFT_TEST_TIMEOUT_SECS`. `DeadlineLimit::with_variable` names another variable.
The variable is read on every call; neither function sets or caches it.

| Value | Result |
|---|---|
| Not set | The default limit applies. |
| Decimal digits above zero, such as `30` or `007` | That many seconds replace the default. |
| Empty, signed (`+5`, `-5`), fractional (`1.5`), with spaces or units (`5s`), zero, or larger than a `u64` | The test fails with the variable's name and value, before `f` runs or `cond` is called. |
| Not Unicode | The test fails with the variable's name, before `f` runs or `cond` is called. |

A zero default, a variable name that is empty or holds `=` or a NUL character, and a limit that ends past
the latest time the platform's clock can represent also fail the test before any work starts.

FilmCraft's `filmcraft-testkit` uses the default when the variable holds something other than a
number or holds zero. This module fails the test instead. `craft-media-testkit`'s `with_deadline`
calls this module's.

### Limits

- When a body has no result within its limit, the test fails, but the body's thread is left running
  until the test process exits. A body that never returns can keep the test binary alive after its
  tests finish.
- A `cond` that blocks is not interrupted, so it must return promptly.
- A state change that nobody signals is not seen: when the signal is not raised, `wait_until` fails
  at the limit even if `cond` would now return `true`.
- Neither function returns elapsed time. Tests of this crate use channel handshakes and an injected
  wait in place of the limits.

## hostile

`mutations(seed, rounds)` yields `rounds` damaged copies of a valid seed. Each round makes one to four
edits: a bit flip, a random byte, a 1, 2, 4 or 8-byte overwrite with an extreme value
(0, 1, 0x7F, 0x80, 0xFF, 0xFFFF, 0x8000_0000 or `u64::MAX`) in either byte order, a deletion of up to
16 bytes, or a truncation. Each copy carries a label that lists its edits, such as
`flip[3].5 del[7..9]`. The xorshift64* generator behind it is seeded from the seed's length, so the
same seed length and round count give the same edits on every run and every platform. An empty seed
yields no copies. `mutations` and `Rng` build for `wasm32`.

`hammer(&config, seed, parse)` runs `parse` on the unmodified seed, on every truncation of it
(lengths 0 to one less than its length), and on `mutations(seed, rounds)`. The cases run one after
another on one worker thread, and the test's thread fails the test when a case is still running once
its limit has passed since it started. The limit guards against a hang: a case that finishes passes
or fails on what `parse` did, however long it took, and the number of cases depends only on the seed,
the rounds and the divisor. The test fails on the first case that
panics or does not finish, with a message that names the config's label, the case
(`the unmodified seed`, `truncation to N` or the edits), the input's length and the panic's message.
`parse` must be `Fn(&[u8]) + Send + Sync + 'static`, since a case that does not finish keeps running
on the worker thread after the test fails. `hammer` is not built for `wasm32`.

```rust
use std::time::Duration;
use craft_testkit::DeadlineLimit;
use craft_testkit::hostile::{HammerConfig, hammer};

// 2,000 rounds times CRAFT_HOSTILE_MULT; 5 s per case, or CRAFT_TEST_TIMEOUT_SECS.
hammer(&HammerConfig::new("png seed 3", 2_000), &seed, |data| {
    let _ = decode(data);
});

// The app's own variables instead.
let config = HammerConfig::new("mxf primer", 5_000)
    .with_multiplier_variable("CRAFT_MEDIA_HOSTILE_MULT")
    .with_timeout(DeadlineLimit::new(Duration::from_secs(5)).with_variable("FILMCRAFT_HOSTILE_TIMEOUT_SECS"));
hammer(&config, &primer, |data| {
    let _ = parse_primer(data);
});
```

### The rounds

The rounds are the config's iterations times the multiplier variable, `CRAFT_HOSTILE_MULT` unless
`with_multiplier_variable` names another. The limit for each case is 5 s, replaced by
`CRAFT_TEST_TIMEOUT_SECS` or the variable that `with_timeout` names, as in `deadline`. Both variables
are read once, before any case runs. `HammerConfig::rounds` returns the rounds or the error that `hammer` would fail with.

| Multiplier value | Result |
|---|---|
| Not set | The multiplier is 1. |
| Decimal digits above zero, such as `10` | The rounds are multiplied by that number. |
| Empty, signed, fractional, with spaces, zero, or larger than a `usize` | The test fails with the variable's name and value before `parse` is called. |
| Not Unicode | The test fails with the variable's name before `parse` is called. |

A product of the iterations and the multiplier that does not fit in a `usize`, a call that would run
more than `MAX_CASES` (10,000,000) cases in all, and a limit variable that `deadline` would reject
also fail the test before `parse` is called.

### Quick runs

`CRAFT_HOSTILE_DIVISOR=N` runs a fraction of every sweep: the unmodified seed, every N-th truncation
(lengths 0, N, 2N, ...) and the rounds divided by N, rounded up. It takes the same values as the
multiplier. The Workspace gate sets it on every run and the nightly run leaves it unset, so every
case still runs once a day. A sweep written without `hammer` reads it with `hostile::divisor()` and
runs the cases whose index plus an offset is a multiple of it, with a different offset for each input
so that the inputs together still reach every index. A failing case is found again with the same
value.

A test, or a part of one, whose input cannot be smaller asks
`hostile::full_run("a table of 1,000,000 cells")`. When the divisor is above 1, it prints a `SKIPPED:`
line with that text and returns `false`, and the test leaves that input out.

Changes from `craft-media-testkit`'s `hammer`:

- A case that does not finish fails the test after its limit with the case's label. Before, a case
  was timed after it returned and failed only when it took longer than 5 s.
- A panic's message is part of the failure.
- Every truncation runs. Before, a seed of 8,192 bytes or more ran every `len / 4096`th truncation.
- The caller names the multiplier variable. Before, it was always `CRAFT_MEDIA_HOSTILE_MULT`, and a
  value that was not a number counted as 1.
- An empty seed runs once. Before, it ran once more for each round.
- A mutation's label joins its edits with single spaces. Before, every edit ended with a space, so
  each label ended with one.
- `parse` is owned and runs on a worker thread. A closure that borrows from the test needs its data
  moved or shared with an `Arc`.

## bin

`bin` is native only: it is not built for `wasm32` or ESP-IDF.

`bin_path!("my-program")` expands in the calling integration test and returns the path of the
package's binary `my-program`. The name is the binary target's name with its hyphens. It reads, in
order:

1. `NEXTEST_BIN_EXE_my-program`,
2. `CARGO_BIN_EXE_my-program` when the test runs (Cargo 1.94 and later, nextest 0.9.130 and later),
3. `NEXTEST_BIN_EXE_my_program` (nextest 0.9.113 and later), read only when the name holds a `-`,
4. `CARGO_BIN_EXE_my-program` as Cargo set it when it compiled the test.

On Windows, for a name that holds `_` and no `-`, the first two are read in the other order.
Windows environment names ignore case, so in a package with `CLI_tool` and `cli-tool`, `NEXTEST_BIN_EXE_cli_tool` for `cli-tool` replaces
`NEXTEST_BIN_EXE_CLI_tool`. If the exact nextest variable names the colliding alias, the lookup
tries the requested `<name>.exe` beside that alias. This also works when the nextest archive was
unpacked elsewhere and the build machine's path is unavailable.

The variables with the exact name come first, so a package with both `cli-tool` and `cli_tool`
finds each binary under its own name when one of them is set. When only
`NEXTEST_BIN_EXE_cli_tool` is set and it names the file of `cli_tool`, `bin_path!("cli-tool")` uses
the `cli-tool` file beside it, or passes the value over when there is none. A file name that differs
in more than `-` and `_` is used as it is.

A value counts only when it is an absolute path to an existing regular file; an empty, relative or
missing path, or a folder, is passed over. A test run from an extracted nextest archive therefore
starts the extracted binary, and not the build machine's path that Cargo compiled into the test
([nextest: archiving](https://nexte.st/docs/ci-features/archiving/),
[nextest: environment variables](https://nexte.st/docs/configuration/env-vars/),
[Cargo: environment variables](https://doc.rust-lang.org/cargo/reference/environment-variables.html)).
When no variable names a file, the macro fails the test with a message that lists each variable,
its value and why it was passed over. `.exe` is never added. `resolve_binary` returns that message
as a `BinPathError` instead.

`run(path, args, env, max_output)` starts the program with stdin connected to nothing and returns
its `Output`. The child inherits the test's environment with the `env` pairs set on top; the test's
own environment is not changed. stdout and stderr are read at the same time, each into at most
`max_output` bytes. A stream that passes the limit stops the child, waits for it and returns an
`io::Error` holding `OutputLimitExceeded`. `DEFAULT_MAX_OUTPUT` is 1 MiB for each stream, a value of
this crate. A non-zero exit status is returned in the `Output`. `run` has no time limit. It returns
after the child exits and both output streams reach their end, so a process the child started that
keeps stdout or stderr open holds `run` until that process closes the stream.

`run` goes through the same process runner as `oracle`. On Unix the child runs in its own process
group, so it does not receive a terminal's Ctrl-C, and when a stream passes the limit the whole
group is killed. On Windows the child and its descendants run in a Job Object, which is closed when
`run` returns, so a process the child started that is still running then ends. After a failure,
`run` waits up to 2 seconds for the readers of the child's output.

```rust
use std::ffi::OsString;

#[test]
fn help_prints_usage() {
    let output = craft_testkit::bin::run(
        &craft_testkit::bin_path!("soundcraft-cli"),
        &[OsString::from("--help")],
        &[(OsString::from("SOUNDCRAFT_NO_PREFS"), OsString::from("1"))],
        craft_testkit::bin::DEFAULT_MAX_OUTPUT,
    )
    .unwrap();
    assert!(output.status.success());
}
```

## oracle

`craft_testkit::oracle` finds the external programs that tests compare against, such as ffmpeg, ffprobe, qpdf, `pdftoppm` and `pdftotext`. It is not built for `wasm32` or ESP-IDF.

`find(program, version_arg)` takes a bare file name: a name that is empty, `.` or `..`, or contains `/`, `\`, `:` or NUL returns `OracleError::InvalidName`. It looks in this order:

1. The file that `CRAFT_<PROGRAM>` names, for example `CRAFT_FFMPEG`. `find_with` takes the variable name from the caller, such as `FILMCRAFT_FFMPEG` or `CRAFT_MEDIA_FFMPEG`. An empty value counts as unset. When the value fails the startable-file check that step 2 describes, or its launch is denied permission, the lookup returns `OracleError::InvalidExplicitPath` and does not search further. Other failures to start it, `EPERM` on Unix included, return `OracleError::Start`.
2. Each directory on `PATH`, in order. Empty entries are skipped, and a relative entry is resolved against the current directory at the time of the lookup. On Windows the search tries `<name>` with each supported suffix in `PATHEXT` order, first in lowercase and then with the suffix's original spelling when it differs. Suffixes are deduplicated without regard to ASCII case; empty entries and unsupported suffixes are skipped. An unset or empty `PATHEXT` uses `.COM;.EXE;.BAT;.CMD`. Elsewhere it tries the bare name, then `<name>.exe`. On every platform a name that already has an extension, such as `tool.v2` or `qpdf.exe`, is tried only as given, with no suffix added. A file the OS cannot start is skipped: on Windows a file whose extension is not `.com`, `.exe`, `.bat` or `.cmd` (in any case), and on Unix a file the current process does not have permission to execute.
3. The install folders `known_dirs()` returns: `/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`, `/opt/local/bin` and `/snap/bin`. On Windows, the folder is `%ProgramW6432%\ffmpeg\bin`, or `%ProgramFiles%\ffmpeg\bin` when `ProgramW6432` is unset. An unset, empty or non-absolute base omits this fallback. A program installed elsewhere on Windows, for example by Chocolatey, is found through `PATH` or the explicit variable.

A `version_arg` containing NUL returns `OracleError::InvalidVersionArg` before the search, including when the program is missing.

The program found is run once with `version_arg` and standard input connected to the null device. `Oracle::version()` is the first non-blank line of its standard output, or of its standard error when standard output is blank. `ProbeLimits` bounds the run: each output stream may hold at most `max_output_bytes`, and the child is killed and reaped when it passes `timeout` or the byte limit. On Unix the child runs in its own process group, and the whole group is killed only when the run fails, for example when it passes `timeout` or the byte limit. A run that ends on its own, with any exit status, leaves the other members of the group running. When the child does not exit within 2 seconds of being killed, or its exit cannot be checked, the probe returns `OracleError::Unreaped`; on Unix a background thread then waits for the child, so it does not stay a zombie. At most 64 such threads may be alive in the test process; a child past that limit, or one whose thread cannot be started, is not waited for. On Windows the child and its descendants run in a Job Object and are stopped together through `process-wrap`. On Windows, a process that escapes the job and holds an output pipe keeps that pipe's reader blocked until it exits; at most 64 readers may be alive in the test process, and a probe that would pass that limit waits up to 30 seconds for readers of earlier runs to end, then returns `OracleError::Read` without starting the program. The wait is not part of the probe `timeout`. `ProbeLimits::VERSION` (the default) allows 64 KiB per stream and 5 seconds, and `ProbeLimits::LISTING` allows 1 MiB per stream and 5 seconds. These values are this crate's own defaults. A timeout too long to set a deadline, such as `Duration::MAX`, returns `OracleError::InvalidTimeout` without starting the program. The probe runs in the current directory captured for the lookup. A successful lookup is cached for the process under every input it read; a failed lookup is not cached, so the next call searches again. When the current directory could not be captured or is no longer a reachable directory, the probe inherits the process's current directory and its result is not cached. The cache does not check the file itself, so a program replaced at the same path during the process keeps the version first probed.

On Windows, drive-relative paths such as `C:tools\qpdf.exe` use the captured current directory on the same drive, or that drive's current directory otherwise. Returned executable paths are absolute. The resolved executable path is part of the cache key.

On Windows, the search skips a non-`.exe` path with an appended `.exe` sibling, such as `tool.cmd` beside `tool.cmd.exe`. An explicit path with that ambiguity returns `OracleError::InvalidExplicitPath`. `Oracle::command()` returns `Result<Command, OracleError>` and checks for the sibling again, returning `OracleError::AmbiguousPath` if it exists.

After one version probe succeeds, concurrent and later lookups with the same cache key reuse its
result. A failed probe can be retried by a waiting or later lookup.
If a Unix permission query is unavailable, the lookup attempts to start the candidate. On every
platform, an execution permission denial continues the search, or rejects an explicit path. Other failures to start return
`OracleError::Start`. On Unix `EPERM` can come from a refused process-group setup, which says nothing
about the file: the search goes on, but when no other candidate is left, or the path is explicit, the
lookup returns `OracleError::Start` and not `OracleError::Missing`. Unix process-group
cleanup sends a signal directly. An exit observed after the probe deadline returns a timeout.

`find_in` takes the explicit path, the `PATH` list and the install folders as arguments, so a test can search folders it made without changing the process environment.

`ffmpeg_supports_format(ff, name, limits)` runs `ffmpeg -hide_banner -formats` and looks for `name` in the name column only. A run that fails to start, passes `limits` or exits with a failure status returns an error. `ffmpeg_version(ff)` reads the version from ffmpeg's banner line.

No function panics. `require_oracle!`, `require_ffmpeg!` and `require_ffprobe!` expand in the calling test:

```rust
let qpdf = craft_testkit::require_oracle!(craft_testkit::oracle::find("qpdf", "--version"), "PDFCRAFT_ORACLES_REQUIRED");
let ff = craft_testkit::require_ffmpeg!("FILMCRAFT_FFMPEG", "FILMCRAFT_REQUIRE_ORACLES");
```

A missing program goes to `skip::skip` with the required variable the caller names (`skip::REQUIRED_VAR`, `CRAFT_TEST_REQUIRED`, by default). The test prints a `SKIPPED:` line and returns, or fails, under the rule in the `skip` section below. `oracle::outcome` sorts a lookup result into `Outcome::Missing` and `Outcome::Fail` without reading the required variable's value. A required variable name that is empty or holds `=` or a NUL character fails the test even when the program is found. Every other error, such as a wrong explicit path, a timeout or output over the limit, fails the test.

## temp

`TempDir::new(tag)` makes a new, empty folder `craft-testkit-<tag>-<random characters>` in the system temporary directory and returns an error instead of panicking. Dropping it removes the folder with its contents, also when the test panics; removal on drop is best effort, and `close()` removes it and returns the error. A folder with a name that is already taken is skipped and left as it is. On Unix `new` asks for mode 0o700 (the umask can remove more bits), and returns an error when the folder it made is a link, is open to other users or is owned by another user. It returns `PermissionDenied` when the mode lacks owner read, write or search permission. The check reads mode bits only. It does not read POSIX or NFSv4 access control lists, so an entry that grants another user access is not detected. On Windows the folder gets the inheritable access entries of the temporary directory (the user's own `%LOCALAPPDATA%\Temp` by default) and is not checked. When `TMP` or `TEMP` names a shared folder, other users may be able to open the new folder, depending on that folder's access entries. `path()` returns the canonical path (`/private/var/...` on macOS, `\\?\...` on Windows). `file(name)` returns the path of `name` in the folder. On every platform, `new(tag)` and `file(name)` return `InvalidInput` for an empty tag or name, `.`, `..`, or a tag or name with `/`, `\`, `:`, `<`, `>`, `"`, `|`, `?`, `*`, NUL or a control character U+0001 to U+001F. The module is not built for `wasm32`.

```rust
let dir = craft_testkit::TempDir::new("export")?;
std::fs::write(dir.file("out.png")?, &png)?;
```

On macOS, `temp::share_new_entries(dir)` gives a folder an access control list entry that every file and folder made in it from then on also gets, and that lets every account read them. Make a private file in such a folder to test that it does not keep the entry.

## log

The `log` feature adds `craft_testkit::log` and the `log` dependency. The module is built on every target except `wasm32`.

| Function | Captures | Returns |
|---|---|---|
| `warnings(f)` | warnings and errors logged on the calling thread while `f` runs | `Result<(T, Vec<String>), CaptureError>` with the messages |
| `records(level, f)` | records at `level` or more severe logged on the calling thread while `f` runs | `Result<(T, Vec<CapturedRecord>), CaptureError>` with level, target and message |
| `capture_global(level)` | records at `level` or more severe logged on any thread | `Result<GlobalCapture, CaptureError>`; `drain()` takes the records captured since the last drain |

`log::set_logger` can be called once per process, so the first capture to install the logger sets the mode for the whole test binary: per thread (`warnings`, `records`) or process wide (`capture_global`). The functions return these errors without running the closure or changing the maximum level:

| Error | When |
|---|---|
| `LoggerAlreadySet` | another logger was installed first |
| `ModeConflict` | the binary already captures in the other mode |
| `NestedCapture` | `warnings` or `records` is called inside a capture on the same thread |
| `GlobalCaptureActive` | another `GlobalCapture` is alive; dropping it ends that capture, and the logger stays installed |

A capture raises `log::max_level()` to the level it asks for and never lowers it. When the closure panics, the capture on that thread ends and the panic continues. Records from other threads do not appear in a per-thread capture.

A capture keeps at most `MAX_RECORDS` (4,096) records and `MAX_BYTES` (1 MiB) of message and target text. Formatting a message stops at the first write that would take it past `MAX_BYTES`. A record over either limit is dropped and counted, and the capture returns `CaptureError::Overflow { dropped }` instead of a partial list. For `drain`, the limits apply to each interval between drains.

Run process-wide captures in a binary of their own, for example a `[[test]]` with `harness = false`:

```rust
fn drop_the_plugin() {
    log::warn!("plugin dropped off the main thread");
}

fn main() {
    let capture = craft_testkit::log::capture_global(log::LevelFilter::Warn).expect("capture");
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(drop_the_plugin)
        .expect("spawn")
        .join()
        .expect("join");
    let records = capture.drain().expect("drain");
    assert!(records.iter().any(|r| r.message.contains("off the main thread")));
}
```

## `image` feature

`craft-testkit = { ..., features = ["image"] }` adds `craft_testkit::image` and `assert_similar!`. It depends on `png` 0.18.

| Item | What it does |
|---|---|
| `Rgba8`, `Gray8` | Borrowed 8-bit views. `new` returns an error when a side is 0 or the buffer is not exactly `width × height × channels` bytes. |
| `diff_rgba`, `diff_gray` | `DiffStats`: differing pixels, maximum and mean absolute sample difference, nearest-rank p99 of each pixel's largest difference, and PSNR with a peak of 255. RGBA counts alpha as a fourth sample. |
| `psnr(a, b, peak)` | PSNR of two `u8` or `u16` planes. The caller passes the peak (255, 1023, 4095, 65535). Equal planes give `f64::INFINITY`; empty or unequal planes and a peak that is not finite and positive are errors. |
| `Tolerance`, `compare_rgba`, `compare_gray` | Gates for maximum difference, p99, minimum PSNR and the share of bad pixels, each inclusive. With `neighborhood`, a pixel is bad only when nothing in the other image's 3×3 window is within `channel`, checked in both directions. |
| `diff_image` | An opaque RGBA image of each absolute sample difference times 8, with alpha differences shown in every color channel. |
| `decode_png`, `encode_png`, `encode_gray_png`, `read_png`, `write_png`, `write_gray_png` | 8-bit PNG reading and writing under `PngLimits` (default 16,384 × 16,384 pixels, 64 MiB encoded, 256 MiB decoded). Palette, low bit depths, 16-bit samples, `tRNS` and interlacing are converted to 8-bit gray or RGBA. Gamma, ICC and sRGB chunks are not applied. |
| `check_golden`, `assert_similar!` | Compare an image with a reference PNG. The reference is written only when the variable named in `GoldenOptions::bless_var` (default `CRAFT_BLESS`) is exactly `1`; otherwise a missing reference is an error. A failed check writes `<name>.actual.png` and `<name>.diff.png` into `GoldenOptions::failures_dir`, using `<name>-1`, `<name>-2` and so on rather than replacing a file. `assert_similar!` fails the calling test. |

The views, statistics, PSNR, tolerances, the difference image and the in-memory PNG functions build for `wasm32`. The file functions, the bless variable and the golden check are native only.

```rust
use craft_testkit::image::{GoldenOptions, Rgba8, Tolerance};

let options = GoldenOptions { bless_var: "FILMCRAFT_BLESS", ..GoldenOptions::new(&failures, "title_card") };
let tolerance = Tolerance { min_psnr: Some(45.0), max_abs: Some(12), max_p99: Some(2), ..Tolerance::EXACT };
craft_testkit::assert_similar!(&reference, Rgba8::new(width, height, &pixels)?, tolerance, options);
```

## fixtures

The `fixtures` module (native targets only) generates missing test fixtures and shares them between test runs and processes:

- `fixtures_root(var)` is the nonempty value of `var` (default `CRAFT_FIXTURES_DIR`) or `<workspace>/target/fixtures`. The workspace is the one that holds the package under test, found from the `CARGO_MANIFEST_DIR` that Cargo and nextest set when they run tests: the folder named by the package's `package.workspace` key, or else the nearest folder whose `Cargo.toml` has a `[workspace]` table. A test binary run without `CARGO_MANIFEST_DIR` needs the root variable. `CARGO_TARGET_DIR` does not move the root. `fixtures_dir(sub, var)` creates a folder below the root and rejects an absolute `sub`, one containing `..`, and on Windows one with a drive inside it (`group\C:outside`). It creates the folder one level at a time and returns an error, without creating the rest, when a level resolves outside the root or is not a folder, for example a symbolic link or junction under the root that points elsewhere. The check uses paths, so it does not detect a folder that another process replaces with a link while the call runs or after it returns.
- `temp_path(out)` creates a new, empty sibling of `out` with `create_new`, keeping the extension. A name that already exists is never reused.
- `publish(tmp, out)` moves a nonempty regular file into place while holding a lock on `<out>.fixture-lock`. When `out` is already a nonempty regular file, it is kept and `tmp` is removed; the check reads only the type and length of `out`, so a nonempty `out` that cannot be read is kept too. A directory at `out` is an error, and so are an `out` whose name ends with `.fixture-lock` and a file system that does not support the lock.
- `generate(out, required_var, make)` and `generate_with(out, required, make)` return a cached fixture without calling `make`, or run `make` on a claimed temporary file and publish it. The temporary file is removed when `make` fails, panics, writes nothing or makes `out` name the temporary file, and such an `out` is not returned. When `make` fails after another process published `out`, the published file is returned. A fixture that cannot be made follows the [skip](#skip) rule with the required variable `generate` is given (default `CRAFT_TEST_REQUIRED`): unset or empty prints `SKIPPED: <reason>` on standard error and returns `None`, `1` fails the test, and any other value, `0` included, fails the test as a configuration error. Only `generate` reads the required variable. `generate_with` uses the caller's `required` value instead: `true` fails the test, and `false` prints the skip line and returns `None`.
- `run_generator(cmd, env, max_output)` runs a generator with `env` added to the child's environment only, and keeps at most `max_output` bytes of each output stream (`DEFAULT_MAX_OUTPUT` is 64 KiB). The variables and stream settings stay on `cmd`, so use a new `Command` for each call that needs a clean environment.
- `report(name, status)` and `generate_and_report(name, outputs, generate)` print one of these lines on standard output, which FilmCraft's `cargo xtask fixtures` counts:

  ```text
  FIXTURE made <name>
  FIXTURE cached <name>
  FIXTURE skipped <name>
  ```

A complete fixture is a nonempty regular file. A consumer that needs a valid media file checks its format after generation.

## mcp

The `mcp` feature adds `craft_testkit::mcp` and the `serde_json` dependency. The module is built on every target except `wasm32`, and it opens no network connection.

`McpChild::spawn(path, args, env)` starts an MCP server program with its stdin and stdout piped. The variables in `env` are set for the child only; the test process's environment is not changed. `McpChild::connect(reader, writer, limits)` talks to a server that runs in the test process; its reading thread stops when the server drops its end of `reader`, or at the next line the server writes after `close()`. Each message is one line of JSON-RPC 2.0, as the [MCP stdio transport](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports) describes.

| Call | What it does |
|---|---|
| `initialize(version)` | Sends `initialize` with `version` (`mcp::PROTOCOL_VERSION` is `2025-06-18`), validates the reply, then sends `notifications/initialized`. The result must contain `capabilities` and `serverInfo` objects, with string `serverInfo.name` and `serverInfo.version` fields. Invalid fields return `Protocol` and close the connection. A reply with another version returns `UnsupportedVersion` and closes the connection. |
| `request(method, params)`, `request_within(.., timeout)` | Sends a request with a new numeric id and returns the `result` of the reply with that id. Well-formed replies with other ids are skipped. An error reply returns `Rpc` with its code, message and data, and the connection stays usable. |
| `call_tool(name, args)`, `call_tool_within(.., timeout)` | Sends `tools/call` and returns the tool result unchanged, `content` and `isError` included. |
| `list_tools()` | Reads `tools/list` pages through `nextCursor` and returns the tools as sent. More than `max_pages` pages returns `TooManyPages`, and tools that add up to more than `max_line_bytes` of JSON return `ToolListTooLarge`. |
| `notify(method, params)` | Sends a notification, which has no id and gets no reply. |
| `take_notifications()` | Returns the notifications kept so far without waiting. |
| `close()` | Closes the child's stdin, waits for it to exit, stops it after the grace period, and returns its exit status, whether it was stopped, and the stderr kept. After the child exits, it waits up to 5 s for the rest of stderr to be read. |

Tool results require a `content` array. Optional `isError` must be a boolean, and optional
`structuredContent` and `_meta` must be objects. Both tool helpers reject a malformed envelope
with `Protocol` and close the connection. Requests and notifications from the server require
object-valued `params` when that field is present. `close()` drains and discards stdout while
waiting for the child; incoming output does not extend the grace period.

While a call waits, the client answers the child's `ping` with an empty result and its other requests with error -32601. Server requests require string or integer IDs. A line on stdout that is not a JSON-RPC 2.0 message, a reply with neither or both of `result` and `error`, a line over the length limit, a missed deadline and the end of stdout each return an error and close the connection; later calls return `Closed`. A terminal failure discards queued writes and unread messages. A write already in progress may finish. After the end of stdout or an I/O error, `close()` or dropping the connection reaps the child. Other terminal failures stop and reap it immediately. Dropping an `McpChild` stops and reaps a child that is still running. Setup returns a `Result` and nothing in the module panics.

`McpLimits` holds the limits. These defaults are the crate's own values:

| Field | Default | Range |
|---|---|---|
| `max_line_bytes` | 64 MiB, for one stdout line, for the whole `list_tools` result, and for the total compact JSON bytes of retained notifications | at least 1 |
| `request_timeout` | 30 s | more than zero, at most 1 hour |
| `initialize_timeout` | 60 s | more than zero, at most 1 hour |
| `close_grace` | 2 s | at most 1 hour |
| `max_pages` | 64 | at least 1 |
| `max_notifications` | 0 (notifications are not kept); oldest entries are dropped to satisfy both this count and the `max_line_bytes` byte budget | at most 4096 |
| `stderr_tail_bytes` | 0 (stderr goes to the null device); otherwise the last bytes written are kept | at most 16 MiB |

A notification whose compact JSON encoding exceeds `max_line_bytes` is discarded without removing previously retained notifications.

`McpLimits::timeouts_from_var(name)` sets both deadlines from a variable that holds a whole number of seconds from 1 to 3600; `mcp::TIMEOUT_VAR` (`CRAFT_TEST_MCP_TIMEOUT_SECS`) is the default name. Any other value returns an error.

```rust
use craft_testkit::mcp::{McpChild, PROTOCOL_VERSION};

let mut mcp = McpChild::spawn(craft_testkit::bin_path!("my-cli"), ["mcp"], [("MYCRAFT_CONFIG_DIR", dir.path())])?;
mcp.initialize(PROTOCOL_VERSION)?;
let result = mcp.call_tool("doc.new", serde_json::json!({}))?;
assert!(!result["isError"].as_bool().unwrap_or(false));
assert!(mcp.close()?.status.is_some_and(|s| s.success()));
```

The tests that start a real child are in `tests/mcp_child.rs`, a target with `harness = false`: the child is that test program, and the standard harness writes its own lines on stdout. Both test targets build to nothing on `wasm32`.

## corpus

`craft_testkit::corpus` is behind the `corpus` feature and is native only. It parses a corpus manifest and checks a folder of files against it.

A manifest has one row per file, with tab-separated columns: the SHA-256 as 64 hexadecimal digits in either case, the path relative to the corpus folder with `/` between its parts, and optional license and URL columns. Blank lines and lines whose first character other than a space or a tab is `#` are skipped. LF and CRLF line endings are both read.

- `Manifest::parse(text)` returns a `ManifestError` naming the line for a row with fewer than 2 or more than 4 columns, a digest that is not 64 hexadecimal digits, a path that is empty, starts with `/`, has an empty, `.` or `..` part, or holds a `\`, a `:` or a control character (NUL included), and a path listed twice. An empty optional column is `None`. The parser does not check that a name is valid on a given file system: a name Windows reserves (`<`, `>`, `"`, `|`, `?`, `*`, a trailing `.` or space, a device name such as `NUL`) or two names that differ only in case are accepted, so a manifest must use names that every file system it is verified on supports.
- `Manifest::read(path, &limits)` reads a manifest file, stopping one byte past the size limit. A path that is not a regular file, such as a folder or a named pipe, returns `ManifestError::NotAFile` without being opened.
- `verify(dir, &manifest)` checks that each listed file resolves inside `dir` after symbolic links are followed, is a regular file within the size limit, and has the listed SHA-256. It returns a `VerifyError` naming the path. A manifest with no rows is an error.
- On Unix, `Manifest::read` and `verify` open each file with `O_NONBLOCK` and check the opened file's type again, so a path replaced by a named pipe after the first check fails at once. After the open, `verify` also checks that the opened file is inside `dir`: on Linux, Android and Apple platforms by the path the kernel reports for the open file, and on other Unix systems, or on Linux and Android when `/proc/self/fd` cannot be read, by resolving the listed path again and comparing its device and inode with the opened file's. On Apple platforms an error from the path query fails verification with `VerifyError::Read` instead of falling back to the second lookup. That second lookup goes through the path again, so a folder changed during it is not detected. On Windows the location of the opened file is not checked again, so a part of the path changed into a link out of `dir` between the check and the open is not detected. In every case the opened file must still have the listed SHA-256.
- `pinned(var, manifest)` is the gate a test calls. `var` names the folder variable, and `None` reads `CRAFT_CORPUS`. With the folder variable unset, it calls `skip::skip` with the reason `corpus not given: set <var> to its folder` and the required variable `<var>_REQUIRED` (by default `CRAFT_CORPUS_REQUIRED`), so the [skip](#skip) rule applies: unset or empty prints `SKIPPED: corpus not given: set <var> to its folder` to stderr and returns `None`, `1` fails the test, and any other value, `0` included, fails the test as a configuration error. With the folder variable set to an empty value, a manifest that does not parse or a folder that does not match, it fails the test. A `var` that is empty or holds `=` or a NUL character fails the test before the environment is read. Otherwise it returns the folder.

`Limits` sets the size limits: by default a manifest of at most 1 MiB and 10,000 rows, and files of at most 8 GiB each, read 64 KiB at a time. No function downloads a file or changes the process environment.

## skip

The `skip` module is not built for `wasm32`. A test that needs something a test environment may lack
(a program, a corpus file, the craft-fonts faces) skips or fails under one rule:

The variable is read only when something is missing.

| Value | Result |
|---|---|
| Not set or empty | The helper prints `SKIPPED: <reason>` and one line feed to stderr, and the test returns and passes. Carriage returns and line feeds in the reason are printed as `\r` and `\n`. |
| `1` | The test fails. No skip line is printed. |
| Any other value, such as `0`, `true`, `yes`, ` 1` or `1` followed by a line feed | The test fails with the reason and the variable's name and value. No skip line is printed. |
| Not Unicode | The test fails with the reason and the variable's name. No skip line is printed. |

A variable name that is empty or holds `=` or a NUL character also fails the test, before the
environment is read.

`skip::required(var)` returns the same decision without failing the test: `Ok(false)`, `Ok(true)`,
or a `RequiredError` that names the variable. Every module of this crate that reads a required
variable reads it with `skip::required`, so one rule applies to all of them.

The caller passes the name its repository uses today, such as `CRAFT_MEDIA_REQUIRE_ORACLES`,
`CRAFT_PDF_ORACLES_REQUIRED`, `PDFCRAFT_ORACLES_REQUIRED` or `FILMCRAFT_REQUIRE_ORACLES`.
`skip::REQUIRED_VAR` (`CRAFT_TEST_REQUIRED`) is the default name.

The example assumes `find_qpdf()` reports only an absent program. Use `require_oracle!` with
`oracle::find` so other lookup errors fail the test. Optional skips ignore stderr write failures.

```rust
use craft_testkit::skip::{REQUIRED_VAR, craft_fonts, skip};

#[test]
fn renders_with_qpdf() {
    let qpdf = craft_testkit::or_skip!(find_qpdf(), REQUIRED_VAR);
    // ...
}

#[test]
fn draws_japanese() {
    if !craft_fonts(HAS_CRAFT_FONTS, CRAFT_FONTS_REQUIRED) {
        return;
    }
    // ...
}
```

`or_skip!` evaluates a `Result` once, binds the `Ok` value, and on `Err` skips with the error's
`Display` text as the reason. The two-argument form returns `()`; a test that returns a `Result`
passes the value to return as the third argument, for example `Ok(())`.

`craft_fonts(present, required)` takes both values from the caller's build: a build constant, an
`option_env!` value, or the table `craft-fonts-build` generates. A required failure names
`CRAFT_FONTS_REQUIRED=1`.

`craft_fonts_cover(text, faces)` needs the `font-coverage` feature, which adds skrifa. It returns
`true` when one face maps every character of `text` that is not whitespace. Each face is font data
with its index in a collection (`0` for a single font). A face that does not parse covers nothing,
and coverage is not combined across faces.

The module does not change the process environment. Its tests that read a real variable run the
test binary again as a child process with that variable set.

## serial

`serial` is native only.

- `TestLock::new()` is `const`, so a lock can be a `static`:
  `static L: TestLock = TestLock::new(); let _g = L.hold();`.
- The thread that holds a lock can call `hold()` again. The lock is released when the last of that
  thread's guards is dropped, in any order.
- A test that panics while it holds a lock does not block the next one, and a poisoned internal
  mutex is recovered.
- `gpu_lock()` is the one lock of the process for tests that build a GPU harness or device.
  `hold_gpu_lock()` takes it and keeps it until the calling thread ends; a second call on the same
  thread does nothing more.
- A guard is not `Send`. The lock covers one process: under nextest each test runs in its own
  process.
- The module reads no environment variables and prints nothing.

The tests use channel handshakes and contain no sleeps or time limits.

## peak_memory

`peak_memory` is Linux only. It measures the peak of the memory that a call allocates, for a test that
keeps a decoder within a memory limit.

```rust
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: craft_testkit::peak_memory::PeakAlloc = craft_testkit::peak_memory::PeakAlloc;

#[cfg(target_os = "linux")]
#[test]
fn a_large_image_stays_within_the_limit() {
    use craft_testkit::peak_memory;

    peak_memory::isolated("a_large_image_stays_within_the_limit", || {
        let (decoded, grown) = peak_memory::growth(|| decode(FILE, LIMIT));
        assert!(decoded.is_ok());
        assert!(grown < LIMIT, "decoding raised the peak by {grown} bytes");
    });
}
```

- `isolated(name, measure)` starts the test binary again with only the test `name` in it, and runs
  `measure` there. The name includes the modules of the test, such as `tests::a_large_image`. The test
  fails when the name is that of no test or of another test.
- `measure` must be a closure written in the calling test. If two tests pass the same function,
  `isolated` cannot tell them apart when one names the other.
- `growth(run)` returns the result of `run` and how many bytes it raised the peak, memory that `run`
  freed again included. It fails the test when the test binary does not install `PeakAlloc` as its
  global allocator, because nothing is counted then. A binary has one global allocator, so install it
  once.
- `PeakAlloc` counts the bytes that the code asks for, on every thread. A reallocation counts as a new
  buffer beside the old one. Resident memory is not used: how much of an allocation is resident depends
  on the C library, and the kernel's figure can be wrong by several MiB on a machine with many
  processors.
- `run` must not call `growth` because that resets the peak.
- The thread of the test harness can add a few hundred bytes.

## port

`port` is native only. A test that needs a port number nothing listens on, or that closes a listener
and binds its number again, takes a `ReservedPort` instead of binding port 0 and dropping the
listener. With port 0 the system can give the number to another program in between.

```rust
let reserved = craft_testkit::port::ReservedPort::new()?;
let listener = reserved.listen()?; // or pass `reserved.port()` to the server under test
drop(listener);
let again = reserved.listen()?;
```

- The number is from 20000 to 26999, below the ports that Linux, macOS and Windows hand out by
  default.
- Until it is dropped, a `ReservedPort` holds the UDP port of the same number, so no other
  reservation in any process gets the number. Declare it before the servers that use it.
- A program that binds a fixed port in the range during the test is not kept out.

## prop

The `prop` feature adds the `prop` module and the `proptest` dependency. The module is not built for
`wasm32`.

`prop::config(cases)` returns a `proptest::test_runner::Config` with failure persistence off. It
reads proptest's own variables:

| Variable | Not set | Set |
|---|---|---|
| `PROPTEST_CASES` | `cases`. A `cases` of 0 makes `config` panic. | The value as a `u32` greater than 0. Any other value, 0 included, makes `config` panic. |
| `PROPTEST_RNG_SEED` | `prop::SEED` (`0x5eed_9a7f`) | The value as a `u64`. Any other value makes `config` panic. |

A suite under `prop::config` repeats the same cases on every run. To run it with other cases, set
`PROPTEST_RNG_SEED` to another number, as the nightly run does. CI sets the variable to `prop::SEED` for every other
property test, except in `vector-kernel.yml` and the SonarCloud run, which leave it unset
([docs/development.md](../../docs/development.md), "Property tests"). No file under `proptest-regressions/` is read
or written, so a minimal failure found with other seeds or counts is kept as a named regression test
in the suite.

`config` uses the generator that `PROPTEST_RNG_ALGORITHM` names: `xs` (XorShift), `cc` (ChaCha) or
`rc` (Recorder). Any other value, including `pt` (the pass-through generator, which reads
caller-supplied bytes instead of a `u64` seed), makes `config` panic. When the variable is unset,
`config` keeps the generator from `Config::default()`. To
repeat a failing run, set the same `PROPTEST_RNG_ALGORITHM` value as well as the same seed and count,
and keep every other `PROPTEST_*` variable the run had, such as `PROPTEST_MAX_DEFAULT_SIZE_RANGE`.

```rust
use proptest::prelude::*;

proptest! {
    #![proptest_config(craft_testkit::prop::config(64))]

    #[test]
    fn parse_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
        let _ = my_crate::parse(&bytes);
    }
}
```

## waiting

This module is available only on native targets.

`waiting::fill_waiting_places` tests a local server whose clients sign in with a token. It fills every
place for connections that have not signed in with silent ones, opens a new one for each that the
server closes, and checks that a client with the token is served and that one that signed in before
stays connected. The server needs places for two signed-in clients at once.

```rust
let silent = craft_testkit::waiting::fill_waiting_places(
    MAX_WAITING,
    || connect(address),               // sends nothing; has a read timeout
    || signed_in(address, token),      // connects, shows the token and reads the answer
    |client| client.ping(),            // one more request and its answer
);
```

- For each new connection the server has to close the one that has waited longest, and no other.
  `craft_control_protocol::connections::Connections` does this.
- The server's time limit for signing in must not pass during the test. Set it far off, or stop the
  server's clock. The read timeout only stops a hung test.
- `silent.closed` holds what the server sent on each connection it closed, and `silent.waiting` the
  connections it left open.

## contract

The `contract` feature adds suites that hold for every command, every way to write a file and every kind
of art of an app. The app describes itself once, and the rows of a suite come from its own lists, so a
command that is added later is checked without a new test. The module is not built for `wasm32`.

| Suite | The app gives | What holds |
|---|---|---|
| `commands::check` | `App`: documents, the commands with their parameters, and how to run one, count its undo steps, undo and redo | A command that changes nothing adds no undo step, and one that changes the document adds one. Undo gives the document back, and redo repeats the change, each with the right number of steps. A command that fails changes nothing. A call that the command takes, and that changes the document and leaves it in front, runs a second time under the same rules. A parameter of the wrong type or out of its stated range is refused, and so is a fraction where a parameter takes whole numbers. The type of a parameter of `Kind::Other` is not checked. A command with `keeps_no_step` may change the document and leave the undo steps as they are, with or without ending the steps to redo, and a step that it adds keeps the same rules. |
| `writers::check` | `WritesFiles`: the ways to write a file, the failures that the app can cause, and how to stop a write | For each writer and each state of the destination (the document's own file, a link to it, one that another program changed, a folder, a folder in which this user can make no file), and for a write that is canceled or that fails in any way that the app can cause: every file is as before or whole, and a write that reports success has made all of its files. No temporary file stays, and the writer makes no file beside the folder that it is given. A symbolic link in the place of a file breaks a rule, also when it leads to equal bytes. |
| `painting::check` | `Paints`: scenes, their pictures and the bounds that the app reports | Paint lies inside the bounds, the bounds are not much larger, and a picture drawn in parts equals the whole. Each picture has the size that it is asked for. |

```rust
use craft_testkit::contract::{Part, commands};

#[test]
fn commands_keep_the_rules_1() {
    // The first of four tests that share the commands.
    let report = commands::check(&MyApp::new(), Part { index: 0, of: 4 });
    assert_eq!(report.problems(KNOWN), Vec::<String>::new());
    // At most a quarter took no call. A part is empty when there are more parts than commands.
    assert!(report.unchecked.len() * 4 <= report.rows().len(), "{:?}", report.unchecked);
}
```

- `KNOWN` lists the faults that the app has today as `Known { rule, rows, cause }`. The test fails on a
  fault that is not in the list, and on a row of the list that no longer fails, so the entry goes with
  the fix. Check with `unknown_rows` that no entry names a command that is gone.
- `report.unchecked` has the rows that were not checked, with the reason. They are no failure, so the
  test has to look at them.
- For `commands::check` these are the commands that took none of the calls made for them, and every
  command when the app gives no document. Give them values in `App::values`, a whole call in `App::calls`,
  or a document in `App::special`.
- For `writers::check` and `painting::check` they have each writer and each scene whose check ended early:
  a writer that fails or panics in an empty folder, and a scene whose picture is empty, reaches its edge,
  has the wrong size or panics. Such a row also has a failure that says why.
- A known fault in an unchecked row, or in a row with a new failure, is not reported as one that no longer
  fails.
- For `writers::check` there are also `save / canceled-at-0` and the later steps for a writer `save` that
  cannot be canceled and writes nothing then, and the same for each failure of `WritesFiles::failures`.
- For `writers::check` there are also the two destinations in a locked folder, `save / locked-folder` and
  `save / file-in-locked-folder` for a writer `save`, when the user of the tests can write there all the
  same: a superuser, or any user on Windows. The suite prints a line for each, such as
  `SKIPPED: save / locked-folder: this user can write in every folder`. Run the suite as an ordinary user on
  Linux or macOS too.
- A row with a parameter or a destination is written `shape.move / dx`. One with the step at which a write
  stops is written `save / canceled-at-0`, or `save / failure-disk-full-at-0` for a failure that
  `WritesFiles::failures` calls `disk-full`.
- A command that takes a fraction for a whole number breaks the rule `commands::FRACTION`. When its
  description says that it rounds, describe the parameter with `whole: false`.
- `writers::check` gives each writer a folder inside a temporary folder of its own, and compares only the
  files in there. It does not notice a file that a writer makes anywhere else.
- `WritesFiles::is_complete` compares the size of a file, with some room, and its first four bytes, because
  two files of one document can differ in dates and ids. A file of the right size that is damaged after its
  start passes. An app that can read its files back overrides this method with a check of its own.
- `Writer::file` is the name of one file, without a folder. A writer that gives its files other names when
  theirs are taken keeps the rules, as long as it writes each of them once, in the same folder and with the
  same ending. A file with a hidden name, or one that ends in `.part` or `.tmp`, counts as a temporary one.
- Put many kinds of objects in one document of `App::fixtures`, with some of them turned, in groups, hidden
  and locked, and leave a step to redo: a command that changes nothing has to keep it.
- `commands::check` opens the document again for each call, so `App::open` has to be quick and
  give the same ids each time. A selection or a tool that one call leaves behind has no part in the next
  one.
- No suite reads a clock, and none compares exact pixels.

## Origin

### serial

| Module | Source repository | Path | SHA |
|---|---|---|---|
| `serial` | storytold/photocraft | `crates/testkit/src/gpu.rs` | `0d3b1e8523` |
| `serial` | storytold/deckcraft | `crates/ui-egui/src/gpu_lock.rs` | `b0c77ebd6a` |
| `serial` | storytold/effectcraft | `crates/ui-egui/tests/it/gpu_test.rs`, `crates/gpu/src/tests.rs` | `f029bbadb2` |
| `serial` | storytold/pdfcraft | `apps/pdfcraft/src/tests.rs` | `346d803080` |

`a_panicked_holder_does_not_block_the_next_test` and `holders_take_turns` keep their names from
PhotoCraft and DeckCraft. `holders_take_turns` waits on channels where the copies slept 2 ms.

### guards

| Module | Source | Path | Commit |
|---|---|---|---|
| `guards` | storytold/craft-libs#163 (zachshallbetter), with the rules of PhotoCraft's shader float test and FilmCraft's web clock test | `crates/testkit/src/guards.rs` | `e92825e427` |

### fonts

| Module | Source | Path | Commit |
|---|---|---|---|
| `fonts` | storytold/vectorcraft, `rename` and `collection` | `crates/text/src/tests/sysfonts.rs` | `bada8e1710` |
| `fonts` | storytold/vectorcraft, `renamed` | `crates/testkit/src/fonts.rs` | `bada8e1710` |
| `fonts` | storytold/designcraft, the family renaming and `collection` | `crates/fonts/src/fontdb/tests/sysfonts.rs` | `8b169f8ee7` |
| `fonts` | storytold/wordcraft, `renamed_to` and `collection` | `crates/fonts/src/fontdb/tests/sysfonts.rs` | `f8c66d0692` |
| `fonts` | storytold/wordcraft, `renamed` | `crates/fonts/src/fontdb/user/tests.rs` | `f8c66d0692` |

### deadline

| Code | Repository | Path | SHA |
|---|---|---|---|
| `with_deadline`, its panic and timeout tests (`a_slow_body_passes`, `a_panic_in_the_body_is_re_raised`, `a_hang_fails_and_names_the_input`) | storytold/filmcraft | `crates/testkit/src/deadline.rs` | `cff7e144` |
| `with_deadline` under `CRAFT_TEST_TIMEOUT_SECS`, tests `with_deadline_completes` and `with_deadline_times_out` | storytold/craft-libs | `crates/media-testkit/src/lib.rs` | `75a654f4` |
| `within`, a deadline that returns the body's value | storytold/lightcraft | `crates/engine/src/demo/tests.rs` | `487833ad` |
| `within`, a deadline that returns the body's value | storytold/gridcraft | `crates/math/src/lib.rs` | `c2aba7a3` |
| `wait_until` | storytold/photocraft | `crates/ui-egui/src/canvas/paint_thread_tests.rs` | `0d3b1e85` |
| `wait_until` | storytold/lightcraft | `crates/engine/src/availability.rs` | `7ebbb17a` |
| `wait_until` | storytold/effectcraft | `crates/engine/src/footage/footage_reload.rs` | `53576d22` |
| `wait_until` | storytold/filmcraft | `crates/ui-egui/tests/it/export_ui.rs` | `cff7e144` |

### hostile

| Code | Repository | Path | SHA |
|---|---|---|---|
| `Rng`, the edits of `mutations` and `hammer` | storytold/craft-libs | `crates/media-testkit/src/hostile.rs` | `75a654f4` |

### oracle

| Code | Repository | Path | SHA |
|---|---|---|---|
| Search order, `find_in`, format and version parsing, `require_ffmpeg!`, `require_ffprobe!` | storytold/filmcraft | `crates/testkit/src/oracle.rs`, `crates/testkit/src/lib.rs` | `e4ab3c6a99c355290ad536d012421e06ed33e11b` |
| `Oracle`, the version probe, install hints, `or_skip!` | storytold/pdfcraft | `crates/oracle/src/lib.rs` | `eead45410575e6bc69e887d744387af6a1555f35` |
| The same probe, with `CRAFT_PDF_ORACLES_REQUIRED` | storytold/craft-libs | `crates/pdf/tests/cos/oracle.rs` | `75a654f4f83d0aa0a825c767fc498d43dde1b840` |
| Search order and install folders | storytold/craft-libs | `crates/media-testkit/src/lib.rs` | `75a654f4f83d0aa0a825c767fc498d43dde1b840` |

### temp

| Code | Repository | Path | SHA |
|---|---|---|---|
| `temp_dir`, `TempDir` | storytold/vectorcraft | `crates/testkit/src/lib.rs` | `bada8e1710` |
| `ScratchDir` | storytold/pdfcraft#6124 | `crates/testkit/src/scratch.rs` | `92e2071199` |
| `private_dir` | storytold/craft-libs | `crates/media-testkit/src/lib.rs` | `75a654f4f8` |
| `TempDir` | storytold/cadcraft | `crates/engine/tests/support/temp_dir.rs`, `crates/ui-egui/tests/support/temp_dir.rs` | `8e69890223` |

### log

| Code | Repository | Path | SHA |
|---|---|---|---|
| `log` (per thread) | storytold/craft-libs | `crates/docx/src/test_log.rs` (the same file as `crates/wordmodel/src/test_log.rs` and WordCraft's `crates/doc/src/test_log.rs` and `crates/formats/src/test_log.rs`) | `e3e31693` |
| `log` (process wide) | storytold/soundcraft | `crates/clap-host/tests/editor_main_thread.rs:18-41` | `e6cbf761` |

### image

| Code | Source |
|---|---|
| Statistics, PNG reading and writing, golden check | FilmCraft `crates/testkit/src/golden.rs` at `e4ab3c6a99` |
| Per-pixel channel tolerance and bad-pixel share | AniCraft `crates/engine/tests/golden/mod.rs` at `3435e98681` |
| Gray view and 3×3 neighborhood comparison | PdfCraft `crates/oracle/src/pixels.rs` at `eead454105` |

### fixtures

| Part | Repository | Path | Commit |
|---|---|---|---|
| Locations, publication with winner reuse, reporting, and the moved tests | storytold/filmcraft | `crates/testkit/src/fixtures.rs` | `e4ab3c6a99` |
| `generate_with` and the required rule, with `failed_generator_skips_when_optional` and `failed_generator_fails_when_required` | storytold/craft-libs | `crates/media-testkit/src/lib.rs` | `75a654f4f8` |

### mcp

| Code | Repository | Path | SHA |
|---|---|---|---|
| `Conn`, `request`, `call_tool`, `MAX_LINE`, deadlines, and the 14 tests of `child_tests.rs`, written again here | storytold/craft-ai-integrations | `crates/ai-mcp/src/apps/child.rs` | `e8b31cb0` |
| The MCP end-to-end helpers | storytold/vectorcraft | `apps/vectorcraft-cli/tests/it/mcp_e2e.rs` | `460d2119` |
| `mcp_recv` | storytold/photocraft | `apps/photocraft-cli/tests/it/cli.rs` | `58d11d91` |

### corpus

| Code | Repository | Path | SHA |
|---|---|---|---|
| The manifest rows and the digest check of `pinned` | storytold/craft-libs | `crates/affinity/tests/support/corpus.rs:18-35` | `75a654f4` |

### peak_memory

| Code | Repository | Path | Commit |
|---|---|---|---|
| `isolated`, `growth` | storytold/craft-libs | `crates/image-codecs/tests/it/common/peak_memory.rs` | `5aea2fa511` |

### skip

| Code | Repository | Path | Commit |
|---|---|---|---|
| `skip!`, `record` | storytold/lightcraft | `crates/testkit/src/lib.rs` | `7ebbb17a82` |
| `or_skip!`, `REQUIRED_VAR` | storytold/pdfcraft | `crates/oracle/src/lib.rs` | `ee9bf28126` |
| `require_*!`, `skip` | storytold/filmcraft | `crates/testkit/src/lib.rs`, `crates/testkit/src/oracle.rs` | `cff7e1442e` |
| `skip`, `skip_with` | storytold/craft-libs | `crates/media-testkit/src/lib.rs` | `75a654f4f8` |
| `craft_fonts_cover` | storytold/gridcraft | `crates/ui-egui/src/theme.rs` | `06c2b1440b` |

### rng

| Module | Source | Path | Commit |
|---|---|---|---|
| `rng` (`XorShift64`) | storytold/filmcraft | `crates/dnx/tests/it/fuzz_hostile.rs:9-20` | `0a881266` |
| `rng` (`XorShift64`) | storytold/craft-libs | `crates/video/tests/dnx/fuzz_hostile.rs:9-20` | `9f10d434` |
| `rng` (`XorShift64Star`) | storytold/craft-libs | `crates/jpeg/tests/mutation.rs:28-46` | `97c83dc9` |

### bin

| Module | Source | Path | Commit |
|---|---|---|---|
| `bin` (`bin_path!`, both nextest spellings) | storytold/soundcraft | `apps/soundcraft-cli/tests/common.rs` | `2688ccac8859c45cc0830fb193c5979952507b16` |
| `bin` (`bin_path!`, runtime `CARGO_BIN_EXE_`) | storytold/vectorcraft | `apps/vectorcraft-cli/tests/it/main.rs` | `bada8e17103db9917de44e40a1cead5a7fc71c3c` |
| `bin` (lookup tests `cli_binary_prefers_relocated_runner_path`, `cli_binary_defaults_to_cargo_path`) | storytold/texturecraft | `apps/texturecraft-cli/tests/cli.rs` | `386630ee85cb22679295b24013575d1aecb39ad2` |
| `bin` (test `cli_executable_is_resolved`) | storytold/filmcraft | `apps/filmcraft-cli/tests/it/main.rs` | `e4ab3c6a99c355290ad536d012421e06ed33e11b` |
| `bin` (`run`: null stdin, environment on top of the inherited one) | storytold/soundcraft | `apps/soundcraft-cli/tests/it/behaviour.rs` | `2688ccac8859c45cc0830fb193c5979952507b16` |

### prop

| Code | Repository | Path | SHA |
|---|---|---|---|
| `config` and `SEED` | storytold/vectorcraft | `crates/pathops/tests/common/mod.rs:3-20` | `34627134` |

## Migration

### guards

| Consumer | Guard | Replaces | State |
|---|---|---|---|
| PhotoCraft | `wgsl_float_literals` | `crates/gpu/src/tests.rs` scanner | Not started |
| FilmCraft | `std_instant` | `crates/engine/src/wasm_clock_tests.rs` search | Not started |

### fonts

| Consumer | Guard | Replaces | State |
|---|---|---|---|
| VectorCraft | `fonts::rename_family`, `fonts::collection` | `crates/text/src/tests/sysfonts.rs` and `crates/testkit/src/fonts.rs` helpers | Not started |
| DesignCraft | `fonts::rename_family`, `fonts::collection` | `crates/fonts/src/fontdb/tests/sysfonts.rs` helpers | Not started |
| WordCraft | `fonts::rename_family`, `fonts::collection` | `crates/fonts/src/fontdb/tests/sysfonts.rs` and `crates/fonts/src/fontdb/user/tests.rs` helpers | Not started |

### rng

| Consumer | Code it replaces | State |
|---|---|---|
| craft-libs `video` | the generator in `tests/dnx/fuzz_hostile.rs` and the other `fuzz_hostile.rs` suites (`rng::XorShift64`) | Not started |
| craft-libs `jpeg` | the generator in `tests/mutation.rs` (`rng::XorShift64Star`) | Not started |
| FilmCraft | the generator in `crates/dnx/tests/it/fuzz_hostile.rs` (`rng::XorShift64`) | Not started |

### deadline

| Consumer | Code it replaces | State |
|---|---|---|
| FilmCraft | `filmcraft-testkit`'s `with_deadline` (`FILMCRAFT_HOSTILE_TIMEOUT_SECS`) and the export UI tests' `wait_until` | Pending |
| LightCraft | `within` in the demo tests and `wait_until` in the availability tests | Pending |
| GridCraft | `within` in the tests of its `crates/math` | Pending |
| PhotoCraft | `wait_until` in the paint thread tests | Pending |
| EffectCraft | `wait_until` in the footage reload tests | Pending |
| `craft-media-testkit` | `with_deadline` (`CRAFT_TEST_TIMEOUT_SECS`) | Done |

An adoption keeps the variable name the app uses today.

### hostile

| Consumer | Code it replaces | State |
|---|---|---|
| `craft-media-testkit` | `hostile::hammer` (`CRAFT_MEDIA_HOSTILE_MULT`), called by the ISO BMFF, AVI, Matroska, MXF and MPEG TS hostile tests | Done |
| `craft-cfb` | its `hostile_input_never_panics` test, through `craft-media-testkit` | Done |
| CADCraft | the mutation loop of `hostile_files_never_panic` in `crates/fonts/src/shx/tests.rs` | Pending |
| TextureCraft | the `hammer` of `malformed_meshes_are_errors` in `crates/formats/src/mesh_import/tests.rs` | Pending |

CADCraft's and TextureCraft's loops make other edits than `mutations`. Their adoptions say which
cases change, and keep the test names.

### bin

| Consumer | Replaces | Source commit | State |
|---|---|---|---|
| SoundCraft | `apps/soundcraft-cli/tests/common.rs` lookup, `tests/it/behaviour.rs` runner | `2688ccac88` | Planned |
| VectorCraft | `apps/vectorcraft-cli/tests/it/main.rs` lookup | `bada8e1710` | Planned |
| CADCraft | `apps/cadcraft-cli/tests/it/cli.rs` runner | `8e69890223` | Planned |
| DeckCraft | `apps/deckcraft-cli/tests/it/main.rs` lookup, `cli.rs` runner | `b0c77ebd6a` | Planned |
| FilmCraft | `apps/filmcraft-cli/tests/it/main.rs` lookup, `cli.rs` runner | `e4ab3c6a99` | Planned |
| GridCraft | `apps/gridcraft-cli/tests/it/cli.rs` runner | `f2044337c7` | Planned |
| PdfCraft | `apps/pdfcraft-cli/tests/it/help.rs` runner | `eead454105` | Planned |
| TextureCraft | `apps/texturecraft-cli/tests/cli.rs` lookup | `386630ee85` | Planned |
| WordCraft | `apps/wordcraft-cli/tests/it/help.rs` runner | `f8c66d0692` | Planned |

### oracle

| Consumer | Code it replaces | State |
|---|---|---|
| `craft-media-testkit` | `tool`, `ffmpeg`, `ffprobe`, `oracles_required` | Pending |
| `craft-pdf` | `tests/cos/oracle.rs` | Pending |
| FilmCraft | `filmcraft-testkit`'s `oracle` | Pending |
| PdfCraft | `pdfcraft-oracle` | Pending |
| EffectCraft | `crates/opusenc/tests/it/ffmpeg.rs` and the tests that call ffmpeg or ffprobe | Pending |
| SoundCraft | `crates/video/src/tests.rs` | Pending |

Each adoption keeps the variable names the repository uses today. Its required variable then follows the `skip` rule, and the adoption says which values change, as the `skip` table below describes.

### temp

| Consumer | Code it replaces | State |
|---|---|---|
| VectorCraft | `temp_dir` and `TempDir` in `crates/testkit/src/lib.rs` | Pending. `temp_dir(tag)` shares one folder per tag in a process; its test of that is not moved. |
| PdfCraft | `ScratchDir` in `crates/testkit/src/scratch.rs` (#6124) | Pending. `ScratchFile` has no counterpart; `TempDir::file` returns a path in a `TempDir`. |
| CADCraft | `crates/engine/tests/support/temp_dir.rs`, `crates/ui-egui/tests/support/temp_dir.rs` | Pending. Its `TempDir` empties a leftover folder of the same name; `temp` makes a new one. |
| `craft-media-testkit` | `private_dir()` in `crates/media-testkit/src/lib.rs` | Pending. `private_dir()` is unchanged. |

### log

| Consumer | Code it replaces | State |
|---|---|---|
| craft-libs `docx`, `wordmodel` | their private `test_log.rs` | Pending: a separate pull request switches both |
| WordCraft `doc`, `formats` | their private `test_log.rs` | Pending: a separate pull request in WordCraft |
| SoundCraft `clap-host` | the logger in `tests/editor_main_thread.rs` | Pending: a separate pull request in SoundCraft switches it to `capture_global` |

### image

| Consumer | Today | State |
|---|---|---|
| FilmCraft | `golden.rs`, `FILMCRAFT_BLESS` | Not started |
| AniCraft | `crates/engine/tests/golden/mod.rs`, `UPDATE_GOLDENS` | Not started |
| PdfCraft | `pdfcraft-oracle` `pixels.rs` | Not started |
| VectorCraft | `crates/testkit/src/raster.rs` (comparison only) | Not started |
| DesignCraft | `crates/render/tests/it/effects.rs`, `DESIGNCRAFT_BLESS` | Not started |

### fixtures

| Consumer | Copy it replaces | State |
|---|---|---|
| FilmCraft | `crates/testkit/src/fixtures.rs` (passes `FILMCRAFT_FIXTURES_DIR` and `FILMCRAFT_REQUIRE_ORACLES`) | Not switched |
| EffectCraft | `crates/media/tests/it/footage.rs` | Not switched |
| craft-libs `audio` and `video` tests | `crates/audio/tests/codecs/testkit.rs`, `crates/video/tests/vp8/common/mod.rs` | Not switched |
| `craft-media-testkit` | its `fixtures` module and `temp_path` (keeps its public names) | Not switched |

### mcp

| Consumer | Code it replaces | State |
|---|---|---|
| VectorCraft | `apps/vectorcraft-cli/tests/it/mcp_e2e.rs` | Pending |
| PhotoCraft | `apps/photocraft-cli/tests/it/cli.rs` | Pending |
| CADCraft, DeckCraft, DesignCraft, EffectCraft | the MCP helpers in their CLI tests | Pending |
| FigCraft, FilmCraft, GridCraft, LightCraft, PdfCraft, SoundCraft | the MCP helpers in their CLI tests | Pending |
| craft-ai-integrations | `crates/ai-mcp/src/apps/child.rs`, production code | Kept as it is |

### corpus

| Consumer | Code it replaces | State |
|---|---|---|
| craft-libs `affinity` | `tests/support/corpus.rs`, which parses `corpus.tsv` (four tab-separated columns) and checks the folder `AFFINITY_CORPUS` names | Pending |
| craft-libs `raw` | `tests/it/raf_corpus_manifest.rs`, which checks the rows of the tab-separated `docs/raf-corpus.sha256` but not the files | Pending |
| LightCraft | `crates/raw/tests/it/corpus.rs` checks the RAF list | Pending |
| PhotoCraft | `crates/io/tests/it/corpus.rs` and `xtask/*-corpus.sha256` (two-space lists, to be converted to tabs) | Pending |
| CADCraft | `crates/io/src/roundtrip/tests.rs` scans `CADCRAFT_CORPUS_DIR` without a checksum list | Pending: needs a pinned list first |
| VectorCraft | `crates/affinity/tests/support/corpus.rs` reads a two-space list, to be converted to tabs | Pending |

### peak_memory

| Consumer | Code it replaces | State |
|---|---|---|
| craft-libs `image-codecs` | `tests/it/common/peak_memory.rs` | Done |
| craft-libs `raster-codecs` | `peak_rss_bytes` in `tests/it/pnm.rs`, in an ignored test | Done |

### skip

| Consumer | Code it replaces | State |
|---|---|---|
| LightCraft | `lightcraft-testkit`'s `skip!`, which keeps its JSON skip log on top of `skip` | Not started |
| PdfCraft | `pdfcraft-oracle`'s `or_skip!`, which reads any value of `PDFCRAFT_ORACLES_REQUIRED` | Not started |
| FilmCraft | `filmcraft-testkit`'s `require_*!` and `skip`, which accept `1`, `true`, `yes` and `on` | Not started |
| GridCraft | `craft_fonts_cover`, which reads GridCraft's embedded face table | Not started |
| craft-libs `craft-media-testkit` | `skip` and `skip_with`, which accept `1`, `true`, `yes` and `on` | Not started |
| craft-libs `pdf` tests | `or_skip!` in `crates/pdf/tests/cos/oracle.rs`, which reads any value of `CRAFT_PDF_ORACLES_REQUIRED` | Not started |

After an adoption, an app that reads any value as required skips on an empty value, and fails as
a configuration error on every other value except `1`, `0` included. An app that accepts `true`, `yes`
and `on` fails on those values as a configuration error.
Each adoption says which values change and keeps the variable name.

### serial

| Consumer | Module | Switched |
|---|---|---|
| PhotoCraft | `serial` | No |
| DeckCraft | `serial` | No |
| EffectCraft | `serial` | No |
| PdfCraft | `serial` | No |

### prop

| Consumer | Code it replaces | State |
|---|---|---|
| VectorCraft `pathops` | the `Config` of `tests/props.rs` and `tests/prop_pathops.rs` | Pending |
| craft-libs | the 34 `Config` values that set `cases` directly, and the eight committed `proptest-regressions` files outside `vendor/` | Pending |
| LightCraft, FilmCraft | the property suites that set their case count | Pending |

Each adoption names every suite whose seed changes from random to pinned, and turns committed
regression cases into named tests.

## The `geom` feature (RFC-0030)

The vector kernel's test helpers sit behind the `geom` feature: `strategies` (proptest strategies for points, rectangles, star and convex polygons, ellipses and whole `PathData` paths) and `geom` (geometry assertions: approximate equality, curve sampling, directed and symmetric Hausdorff distance, areas, finiteness). The feature alone pulls in `craft-geom`, `kurbo` and `proptest`; the default build depends on no craft-libs crate.

The kernel crates (`craft-geom`, `craft-pathops`, `craft-trace`) take this feature from integration tests under `tests/` only, never from `#[cfg(test)]` unit tests: a unit test taking it would build a second `craft-geom` whose types do not match the crate under test. VectorCraft's engine-command strategies stay in VectorCraft's own testkit; they are app scope.
