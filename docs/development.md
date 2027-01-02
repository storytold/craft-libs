# Development workflow

How to build, test and look at this workspace without waiting for it. Porting an app onto the framework is described in [porting.md](porting.md). The rules here exist because a cargo workspace of 157 crates, with a framework that every domain crate links, rebuilds far more than the change touched whenever two commands disagree about features or profiles.

## The commands

`tools/cl` is the entry point for every local cargo command (put it on your PATH, or run `tools/cl` from the worktree):

| What | Command | Builds |
|---|---|---|
| check a crate you changed but don't test | `cl check <crate>` | `cargo check` of the crate's lib, bins and tests |
| build its tests | `cl test <crate> --no-run` | `cargo test -p <crate> --tests --no-run`; prints each test binary's path |
| run some trials | `cl test <crate> -- <filter> --test-threads 4` | nothing new when warm; then runs each test binary with the filter |
| the debug gallery | `cl build gallery` | the `craft-ui-gallery` binary only |
| one component's stories as PNGs | `cl render <crate\|ui> <Component> [--story <name>] [--out <dir>]` | the `story-render` binary with that crate's feature |
| anything else | `cl cargo <args>` | what you asked for, through the job pool, nothing added |
| the features `cl` adds for a crate | `cl features <crate>` | nothing |

`cl check craft-ui-contract` and `cl test craft-ui-contract` also select the package `craft-ui-contract-tests`, which builds the tests in `crates/ui-contract/tests/it`. With cargo alone, run them with `cargo test -p craft-ui-contract-tests`. To run them with color glyphs or installed fonts, turn on the feature of the test package, `craft-ui-contract-tests/color_fonts` or `craft-ui-contract-tests/system_fonts`: it turns on the library's feature too, and the tests read it.

For a crate whose tests you build next, skip `cl check`: a check is a separate cargo build (metadata only) of the same crates, so after a framework edit the check and the test build each compile the edited crates' front end, and the test build reports the same errors at about the same point.

`<crate>` is the package name with or without `craft-` (`color`, `craft-ui-widgets`). `cl` uses `<worktree>-target` as the target directory when that directory exists beside the worktree, else `CARGO_TARGET_DIR`, else `target/`.

### The one-minute component loop

A fix to one gallery component, from the edit to its old/new picture on a page: edit the component's crate, then `cl render <crate> <Component>` (about 10–25 s warm: the changed crate, the renderer's link, the render) and compare the PNGs with the previous ones; put the old and the new image side by side in whatever image viewer or comparison page you use. `story-render` links the framework and only the domain crates its features name, so a change in craft-color-ui rebuilds craft-color-ui and the renderer, not the gallery and its 17 crates. `cl render ui <Component>` renders the framework's own components.

## One feature resolution

cargo compiles a crate once per distinct feature set, and every crate above it once more, and it unifies features only over the packages a command selects. A framework crate's tests have no eframe in their graph; a domain crate's tests do; the gallery adds every domain crate, whose dependencies turn on more features of egui, wgpu, craft-window, image and others below the framework. Each kind of command would build its own copy of the framework, and wgpu with it.

`cl` selects the `feature-root` package beside the package of every command (`-p <crate> -p feature-root`). Its dependencies are the gallery's, with every domain crate's `suite`, so every local build resolves features as the gallery does, and a target directory holds one build of each crate. Nothing of `feature-root` is compiled: its one target is a bin no `cl` command selects (`cl` names the crate's own targets), and only the targets a command names are built, so a render still links one domain crate and a framework crate's tests still link no app. On top, `cl` adds the crate's own test feature (`suite`, else `screen-testing`, else `testing`). The Mac's and CI's commands never select `feature-root` and are unaffected.

Five manifest facts keep this true, and `cl doctor` checks them: the gallery links each domain crate's stories as an optional dependency behind a feature of its own (so a render links one domain crate); `feature-root` lists every optional domain crate of the gallery with the gallery's features, and depends on the gallery without its default features (so the gallery lib's own features stay each command's: `apps` for the gallery, one crate for a render); the story renderer asks its shared dependencies for no feature beyond what the gallery's lines turn on (one those features imply, as `suite` implies `testing`, adds nothing); dev-dependency lines ask the egui crates (egui, epaint, epaint_default_fonts, emath, ecolor) for no feature that `feature-root`'s or the normal lines lack (a feature there differs between a crate's tests and everything else); the proc-macro crate pins syn's and proc-macro2's features to everything other derive crates may add, so the one syn every proc macro shares is the same with or without design-lint in the graph. `cl` names any new build of a framework crate in the target directory after each command; after a manifest change one is expected, otherwise run `cl doctor`.

The `testing` feature (or `screen-testing` on domain crates) supplies fixtures and helpers for app tests. The `suite` feature implies that kit and adds framework stories, registrations, trials, snapshots, and the suite runner. Framework and gallery tests enable `suite`; apps should use the kit without it.

### The features of the whole workspace

`crates/ci-root` does the same for CI, whose jobs build with `--all-features`. It has an optional dependency on every member with a library and on every dev-dependency from outside the workspace. The names of these dependencies start with `x-`, as in `x-craft`, because `--workspace --features craft/psd` turns on the dependency `craft` of every package. A command that selects some crates and `-p ci-root --example ci-root --all-features` builds the shared crates with the features they have in a `--workspace --all-features` build. `scripts/library-stage.py` has three commands: `libraries` builds the libraries through ci-root alone, `build` builds a group of tests on them, and `test` runs that group.

`scripts/gen-ci-root.py` writes the manifest of ci-root. Run the script after you add or remove a crate, a feature, a dev-dependency or a feature of a dev-dependency, and commit the manifest and `Cargo.lock`. The lint job fails when the manifest is out of date. A `--workspace --all-features` command that builds no tests needs `--exclude ci-root`, because ci-root also turns on the features that only tests use.

`library-stage.yml` checks this on Linux, macOS and Windows. It is started by hand (`gh workflow run library-stage.yml -f group=1`), builds the libraries in one job, builds and runs one test group in another, and fails when the second job compiles a library again. The log then has Cargo's reason in a line that starts with `Dirty`. A library without such a line was not in the first job's build in that form: its features, its profile or the environment differ. When its features differ, `HAND` in `scripts/gen-ci-root.py` needs a row for them.

## App workspaces

`tools/cl` finds its workspace with `git rev-parse --show-toplevel` from the current directory, so `/path/to/craft-libs/tools/cl` run inside an app's tree builds and tests that tree. An app workspace is one whose root `Cargo.toml` has a `[workspace.metadata.cl]` table. There every command selects the same packages (`selection`), in test mode, without `--features` (the test features come from the dev-dependencies). Each package brings features the others lack, so a command that drops one builds a second copy of the shared crates below it (in PhotoCraft egui, photocraft-io and craft-affinity) and of everything above them. The craft-libs workspace has no such table and keeps the commands above.

| to | run | what it does |
| --- | --- | --- |
| test one crate | `cl test <crate> [-- <filters>]` | builds `--lib --tests` over the selection, then runs only that crate's test binaries |
| test a crate's lib fast | `cl test <crate> --unit [-- <filters>]` | builds and runs the lib binaries only |
| the integration round | `cl test all [-- <filters>]` | builds all, runs every binary of the selection `run_slots` at a time, longest first |
| check | `cl check <crate>` | `cargo check --lib --tests` over the selection (the selection is fixed, so every package is checked) |
| an example | `cl build <example>` | `cargo test --no-run --example <example>` over the selection |
| the packages and builds | `cl doctor` | the selected packages exist; the target holds one build of each `expected_features` crate, with those features |

`<crate>` is the package name, or the name without its first word (`ui-egui` and `engine` in PhotoCraft; `photocraft` for the app). `--no-run` builds only.

The keys of `[workspace.metadata.cl]`; cl refuses a table with an unknown key or a value of the wrong type:

| key | type | default | what it does |
| --- | --- | --- | --- |
| `selection` | list of packages | required | the packages every command selects |
| `tracked` | list of crates | none | crates whose new builds in the target directory are named after each command, besides the framework's |
| `expected_features` | table: crate = list of features | none | the features of the one build of each crate that `cl doctor` expects in the target directory |
| `unset_env` | list of variable names | none | removed from every command's environment: variables that change a build input, so a command run with another value rebuilds |
| `set_env` | table: name = value | none | set in every command's environment |
| `shard` | table: `"<package>/<test target>"` = count | none | runs that test binary as that many shards when no filter is given |
| `default_seconds` | table: `"<package>/<test target>"` = seconds | none | orders the first `cl test all` run, longest first; later runs use the times recorded in `<target>/cl-test-times.json` |
| `run_slots` | integer | 1 | test binaries run at once |
| `test_threads` | integer | libtest's | `--test-threads` for each test binary, unless the command passes its own |

PhotoCraft's root `Cargo.toml` is the worked example: 11 packages selected, `TMPDIR=/tmp` set (its tests keep a scratch reserve that a TMPDIR on a nearly full disk trips), `RUST_MIN_STACK`, `CARGO_INCREMENTAL` and `CRAFT_FONTS_DIR` unset (the text crate's build script tracks the fonts directory), three binaries at a time with four test threads each, and the ui-egui lib binary in three shards.

A shard is chosen by top-level module from the binary's `--list` (a module over a shard's share of the tests is split by its submodules); each test runs in exactly one shard. The last line of `cl test` is `N passed, M failed, B binaries, K overflowed stacks, T s`; failures follow as `binary test_name`.

`CL_LAUNCHER` and `CL_RUNNER` play the same roles as in craft-libs (see [The job pool](#the-job-pool)): every cargo command runs through `CL_LAUNCHER`, every test binary through `CL_RUNNER`.

Refused in an app workspace, with the reason: a selection other than the whole of `selection` (one `-p <crate>`, or none, through `cl cargo`), `--features`/`-F`/`--no-default-features`, `--all-features`, `--workspace`, and a `cargo test` without `--lib`, `--tests` or `--example`. After every command, a new build of a `tracked` or framework crate is named with its feature set. `CL_DRY_RUN=1` prints the composed cargo command and the environment and runs nothing.

## Property tests

A `proptest!` test runs with inputs that proptest makes from a seed. CI for pull requests and for `main` sets `PROPTEST_RNG_SEED=1592629887` (`craft_testkit::prop::SEED`), so a property test gets the same cases on every run and cannot fail a change that has nothing to do with it. `nightly.yml` chooses a new seed for each run, so the tests keep searching. `vector-kernel.yml` leaves the variable unset, and the shared SonarCloud workflow does not set it yet. A local run without the variable takes a new seed, unless the test's config names one, as `craft_testkit::prop::config` does.

- **Repeat a failure**: run the test with the seed of the failed run, `PROPTEST_RNG_SEED=<seed> cargo test -p <crate> --all-features <test>`. The nightly run prints its seed and this command in its summary; set `CRAFT_HOSTILE_DIVISOR=1` as it does. For a failure in pull request CI, also set the `PROPTEST_CASES` and `CRAFT_HOSTILE_DIVISOR` that the failed job's workflow sets, if it does (64 and 8 in `workspace.yml`). `gh workflow run nightly.yml -f seed=<seed>` repeats a whole nightly run.
- **Search with other seeds**: set `PROPTEST_RNG_SEED` to another number, and `PROPTEST_CASES` to more cases, for example `PROPTEST_CASES=5000 PROPTEST_RNG_SEED=7 cargo test -p <crate> <test>`. In `proptest!` both variables replace what the test's config says; a `TestRunner` made directly from `ProptestConfig::with_cases(..)` keeps its own count.
- Keep a failure as a named test with its input.

`scripts/test-property-seeds.py` fails when a workflow runs tests without the seed, and the lint rule `test/random-seed` when a test draws input that the seed does not reach ([craft-design-lint](../crates/design-lint/README.md)).

## Suites for a whole app

`craft_testkit::contract` checks what holds for every command, every way to write a file and every kind of art of an app: undo steps, refused parameters, whole files, and paint inside its bounds. The app describes itself once, and each suite takes its rows from the app's own lists ([craft-testkit](../crates/testkit/README.md#contract)). `crates/testkit/tests/it/contract.rs` has a small app that keeps every rule, and faults that the suites have to find, each with the rules that it breaks and no other. Add one there with a new rule, or when a rule covers a new case.

## Tests that end early

A test that needs a program, a display or a file that is not there prints a line such as `SKIPPED: qpdf is not on PATH` and returns. It then counts as passed, and nextest does not show what it printed. The workflows of this repository run nextest through `scripts/early-tests.py`, which lists these tests after the run, in the log of the step, with one line for each test: its package, its name and what it printed. The list is there after a failed run too. When no test ended early, one line says so. When a run passed and nextest left no report of it, the step fails. The SonarCloud run has no list, because its shared workflow starts nextest itself.

- **What fails the step**: a test that misses something that the job itself provides. The jobs of `workspace.yml` get the craft-fonts faces, the translations, the PhotoCraft corpora and the PDF test fonts, each with its variable (`CRAFT_FONTS_DIR`, `CRAFT_I18N_DIR`, `CRAFT_PSD_CORPUS` and `CRAFT_PDF_TEST_FONT_DIR`). The error names the tests. `PROVIDED` in the script has this table, with the words by which it recognizes each input in a printed line. A job that does not set the variable only lists the test.
- **What the script finds**: a line with the word "skipped" or "skipping", or `SKIP` in capitals. A test that returns early therefore prints a line that starts with `SKIPPED:` and names what is missing; `craft_testkit::skip` writes one. The rule `test/silent-skip` of `craft-design-lint test-lint` finds a test that returns without such a line. A test whose input has no part small enough for a pull request asks `craft_testkit::hostile::full_run`, which prints the line when `CRAFT_HOSTILE_DIVISOR` is above 1, so the list names these tests in every run with a divisor. The list also names the tests that skip only a part, such as one file of several, and the tests of the skip helpers in craft-testkit, which print such lines without missing anything.
- **Which jobs have the programs**: the Linux jobs of `workspace.yml`, `nightly.yml`, `pr-tests.yml`, `library-stage.yml` and `full-validation.yml` install qpdf and a software Vulkan driver, and set `CRAFT_PDF_ORACLES_REQUIRED=1` and `CRAFT_REQUIRE_FILTER_GPU=1`. The PDF job of `full-validation.yml` has only qpdf and its variable. `audio.yml`, `media.yml` and `video.yml` install ffmpeg and set `CRAFT_MEDIA_REQUIRE_ORACLES=1`; `media.yml` also runs the tests of craft-captions and the JPEG-LS tests of craft-image-codecs. With its variable set, a test that misses the program or the driver fails.
- **Locally**: `python scripts/early-tests.py cargo nextest run -p <crate>`. `.config/nextest.toml` has no setting for this.

`scripts/test-early-tests.py` fails when a workflow runs nextest without the script. It also fails when a job that runs these tests installs one of the programs without its variable or sets the variable without the program, and when one of the jobs above has neither. The workflows that run `cargo test` do not have the list.

## Git downloads in CI

A git download that stalls would keep a job waiting until its time limit. Every workflow with a job that runs cargo in its own steps sets five variables in its top-level `env`, so that cargo drops the download after 30 seconds and tries again, and `git` drops one that stays under 10,000 bytes a second for 60 seconds. `actions/checkout` then tries again. `scripts/test-git-downloads.py` lists them with the reason for each, and fails when a workflow lacks one. The shared workflows of craft-common-actions set their own; a job that gives the shared gate a `setup-command` that runs cargo passes the two variables of `git` in the gate's `env` input.

## Time limits and cache entries in CI

Every job sets `timeout-minutes`, and a job that calls a shared workflow passes it as an input. The shared `house-rules.yml` has a fixed limit and no such input. Without a limit GitHub stops a job only after 6 hours.

A gate call that saves a dependency cache entry on `main` has a `cache-name` and `cache-version` pair that no other saving call uses on the same system. `nightly.yml` restores the entry of the Workspace Linux leg, so it passes the same names, and `cache-mode: read` keeps it from saving one. A job that caches files itself restores them with `actions/cache/restore` and saves them with `actions/cache/save`, not for a pull request: other pull requests cannot restore that entry. `scripts/test-workflow-limits.py` checks these rules.

## Downloaded test files in CI

`crw.yml` and `audio.yml` test with files from other sites: the CC0 CRW samples and the Opus conformance vectors. A run on `main` stores them as the artifacts `crw-samples` and `opus-testvectors-rfc8251-6b26a22f` for 90 days, and stores them again when they are over 30 days old. `scripts/fetch-stored-files.py` reads the newest artifact of `main`, in pull requests from forks too. A CRW file comes from its own site only when it is not stored or has another hash than the pinned one. `scripts/fetch-crw-samples.py` goes round over the missing files for up to 11 minutes, and a file that is then still missing fails the job. The files that arrived are stored all the same: on `main` for every later run, and in a pull request for one day as the artifact `crw-samples-of-this-run`, which only a later attempt of the same run reads. Use "Re-run failed jobs" to go on with them, since "Re-run all jobs" removes the artifacts of the run. The Opus vectors come from their own sites when neither the artifact nor the Actions cache has them.

A pull request decodes the CRW samples only when it can change the result. `scripts/package-changed.py craft-crw HEAD^1` compares the package with the base branch: its entries in `Cargo.lock`, the settings of the root `Cargo.toml`, and the folders of the packages it uses. Without a change the job ends early, passes, and says so in its summary. Every run on `main` decodes them.

## Ubuntu packages in CI

A job with its own steps installs Ubuntu packages with the `install-apt-packages` action of craft-common-actions, not with `apt-get`. It keeps the downloaded packages in the Actions cache, and it stops and repeats a download from a slow mirror. The package lists and the packages each get three attempts of 5 minutes, so an install can take about 32 minutes when nothing is cached. The job's `timeout-minutes` leaves room for that on top of its tests. Jobs that need the same packages on the same runner image share one cache entry.

## What not to run locally

- `--all-features`: enables `snapshot`, `system_fonts`, `color_fonts`, text's `all-languages` and more, a set no loop uses; it rebuilt 206 dependency crates and every framework crate once. CI runs it.
- `--bins` on the gallery: three 1 GB executables nobody opens locally.
- Workspace-wide builds and tests (`--workspace`): 43 minutes for the test build alone. Locally, build the crate you changed and run its trials; `workspace.yml` runs the workspace-wide checks in CI.

What CI covers (.github/workflows). Pushes to `main` and `next` and every pull request run the workflows whose paths changed; on `next` the Linux jobs run:

- `workspace.yml` runs `cargo fmt --check`, clippy and tests for the whole workspace, with and without `--all-features`, on every push to `main` and every pull request. After a push it runs on Linux, Windows and macOS. For a pull request it runs on Linux, and with the label `full-ci` also on the other two. This is the full gate.
- `ui.yml` is the framework's fast gate: clippy and tests of the seven ui crates (`craft-ui` and the six it re-exports) with and without `--all-features`, their docs, and a wasm check of the facade. It runs on changes under those crates, `craft-ui-macros` and `craft-i18n`.
- `theme.yml` covers craft-theme and craft-theme-store, and checks that craft-ui's library still builds.
- `docs.yml` builds the documentation of the workspace in three jobs. Each documents about a third of the crates, which `scripts/ci-docs-part.sh` picks by name. `scripts/test-split-jobs.py` checks that these jobs and the ones of `pdf.yml` leave nothing out.
- `formats.yml` covers the shared format crates; `video.yml` covers craft-video.
- Leaf crates with their own path-filtered workflow: ai-core, atomic, audio, cms, crw, dialogs, doc, docpath, ecproj-format, font-store, i18n, jpeg, keymap, media, menu, pcraft-format, pdf, print, proof, update, vectorcraft-format, web-api, web-host, window.
- `house-rules.yml` runs the organisation's shared house-rules check.

A crate without its own workflow (craft-behavior, craft-host, the domain crates that use the framework, the gallery, the story renderer and the benchmark) is tested only by `workspace.yml` in CI. Locally, check it with its own `cl test`.

### Checks for one pull request

A push whose last commit message has `[skip ci]` starts nothing on GitHub. A person who can start workflows then runs the lint and the tests of the changed crates by hand:

```sh
gh workflow run pr-tests.yml -f pr=<number>
```

`pr-tests.yml` checks out the pull request's head merged with the newest base, or the head alone when the two conflict, and sets two commit statuses on the head:

- `lint` runs the commands of the Workspace gate's Linux lint leg, with clippy only for the crates that own a changed file, without and with `--all-features`. When the root manifest, the toolchain, `.cargo/`, `.config/` or `clippy.toml` changed, or more than 8 crates did, clippy runs for the whole workspace. It also runs the tests that compare every crate with a table, whichever crate changed: the feature list of `crates/craft/Cargo.toml`, the crates that may panic (`crates/craft/tests/lints.rs`), and the design rules of the crates with a layer map (`crates/design-lint/tests/workspace.rs`). A changed crate that `OTHER_SYSTEMS` in `scripts/pr-tests.py` lists is also checked for `wasm32-unknown-unknown`, `x86_64-unknown-freebsd` or `x86_64-pc-windows-gnu`, unless more than 8 crates changed. The WASM and FreeBSD lists follow the commands of the other workflows, and `scripts/test-pr-tests.py` fails when a crate is added to only one side.
- `tests` runs the tests of the crates that own a changed file, or that name it in `[package.metadata.craft] reads`, with `--all-features`. Its text says how many passed or which ones failed, and how many skipped something that was missing ([Tests that end early](#tests-that-end-early)); the log of the run names those. A build or a test run that is not finished after 50 minutes is stopped. The status passes when nothing failed until then, and its text says how many of the tests passed; it fails when a test failed or the build had an error.

A package that builds the tests of another crate, as `craft-ui-contract-tests` does, counts as an owner of that crate's files in both checks.

A change that is in no crate, such as one to the documentation or the workflows, runs no tests and passes. So does a change to the root manifest, the toolchain, `.cargo/` or `.config/`, one in more than 8 crates, and one to `Cargo.lock`, `craft-i18n.rev` or `vendor/` alone; the text then says that the full CI tests it. `scripts/pr-tests.py` has the limit and the reason for it.

These checks do not replace `workspace.yml`. They leave out the crates that depend on the changed ones, the crates that read the whole repository, doctests, the tests with features off, the replay audit, macOS, the tests on Windows and the lint of the crates that need a C compiler for Windows.

## Profiles

`cl` passes the dev settings below to every cargo command as `--config` arguments (`DEV_PROFILE_CONFIG` in `tools/cl`), so Cargo.toml's `[profile]` table stays the one CI's cache key hashes and local builds keep these settings.

- Dependencies build at `opt-level = 2` in dev and test builds, once per target directory, so screen tests and the debug gallery run at a usable speed.
- `lto = "off"` in dev: with cargo's default (`lto = false`) rustc runs thin-local LTO across every optimised crate's codegen units on each rebuild; off, a one-line edit re-optimises only the changed units (widgets' one-line rebuild went from 41 s to 4 s).
- craft-theme, craft-behavior and craft-proof build at `opt-level = 1`: their code runs in every screen-test frame (colour maths, behaviour cores) or in dictionary-sized tests, and they are rarely edited. Every other workspace crate, the runtime (craft-ui-contract) included, builds at 0, where rustc shares generic instantiations across crates and an edit rebuilds in seconds (the runtime's 65k lines cost 35–90 s of codegen per edit at opt-level 1).

## Measuring frame time

Frame-time numbers come from the release build of the gallery, the build a developer runs on the target machine: `cargo run --release -p craft-ui-gallery`. Build it in a worktree kept for measuring only, so its release build stays warm and a rebuild after a change compiles only the crates the change reaches. Build the old gallery with the same settings, so a ratio compares the code and not the optimisation. Measure the old and the new gallery at the same time, on two virtual displays, in every round: load on a shared machine moves both by more than one fix does, and the same load cancels in the comparison. What a frame runs (passes per frame, measuring runs, runs per interaction) is asserted by count trials, not counted in the measured build.

## The job pool

cargo gives each build a jobserver with one token per core, so a build alone uses the whole machine, but several builds at once (worktrees, agents) each take every core and slow each other down. To share one job pool between them, set `CL_LAUNCHER` to a command that runs its arguments with a shared jobserver in `MAKEFLAGS` (cargo joins a jobserver it finds there). `cl` runs every cargo command through that command, in craft-libs and in every app workspace; without `CL_LAUNCHER` it runs cargo directly.

Test binaries take no tokens: each starts its own test threads, and screen tests a software renderer's threads as well. `cl test` therefore builds with `cargo test --no-run` through `CL_LAUNCHER` and then runs each test binary itself, as cargo would (from its package's directory, the lib's unit tests first, stopping at the first that fails), through `CL_RUNNER` when it is set: a command that limits how many test binaries run at once. `cl render` runs the story renderer through `CL_RUNNER` too. Keep the two apart: a limit held for a whole build only queues the builds behind it, and the job pool already shares the cores between builds.

## Build records

Every build `cl` composes passes cargo's `--timings`: a report per build in `<target>/cargo-timings/` (each unit's start and duration, whether it was fresh, and how many units waited for a job token; the newest 200 are kept). Every `cl` command also appends one line to `<target>/cl.log`: when it started, the command, the wall time of its build and of its test runs, the exit code and the build's report. A slow loop is read from these, not timed again: a build much longer than its report's units points at a wait before cargo started, a run much longer than the tests' own `finished in` at a wait for `CL_RUNNER`.

## A new worktree's first build

A new target directory builds the dependencies once (about 240 crates, 2–3 minutes with 16 cores) and then the framework for the first crate you work on (contract, widgets, panels, canvas, patterns, shell: another 1–2 minutes). After that, a one-line edit in a framework crate rebuilds that crate (seconds) and its test binary; a domain crate's test binary after a framework edit takes about 25 s (the chain above the edit at opt-level 0).
