//! The `test-lint` check: tests that pass on one system or by luck of timing, and tests that check nothing.
//!
//! Rules, each with its own id:
//!
//! - `test/temp-path-text`: an equality assertion between the text of a temporary folder's path
//!   (`dir.path().display().to_string()`) and an entry of a JSON report (`folders["read_folder"]`). A program that
//!   canonicalizes its folders reports `/private/var/..` on macOS and a `\\?\` path on Windows;
//! - `test/committed-text`: an equality assertion between the whole text of a committed file and text that is not
//!   computed from a committed file, when `.gitattributes` does not fix the file's line endings. A Windows checkout
//!   gives the file CRLF. The file is named by `include_str!`, `include_bytes!`, or a read of a path built from
//!   `CARGO_MANIFEST_DIR` and literals. Without fixed line endings, two more files are reported where `include_str!` or
//!   `include_bytes!` names them: in test code, a file in a folder for fixtures (`testdata`, `fixtures`, `golden`,
//!   `snapshots` and the like) that is no Rust source, and anywhere, a file for Linux by its extension (`.sh`, `.repo`,
//!   `.sources`, `.service`, `.desktop`, `.install`, `.flatpakrepo`). In `lib.rs` and `main.rs`, the definition of a
//!   macro that nothing expands includes no file;
//! - `test/thread-jobs`: `Host::builder(..)` without `.jobs(..)`, in a test that settles or idles a fixture and reads
//!   `texture_id`, itself or through functions of its file. The default jobs run on threads, so a picture's job can
//!   finish after the fixture stops;
//! - `test/control-click`: a click while a test holds Control without Alt or Command, in a function that names no
//!   operating system. On macOS a Control-click is a secondary click;
//! - `test/no-assertion`: a test with no assertion, panic, `unwrap`, `expect` or `?` that calls no function of the
//!   crate's test code or of a test kit that has one. Tests whose name, or whose file's name, says that they check for
//!   panics (`hostile`, `panic`, `crash`, `overflow`) pass, and so do tests that only name types, which the compiler checks;
//! - `test/sleep`: `thread::sleep` in the body of a test. A sleep in a loop that waits for a condition, in a closure
//!   or in a helper function passes;
//! - `test/short-limit`: a real time limit under 5 seconds that a test gives to the code under test and has to finish
//!   within: `receive(&job, TransferLimits { retry: Duration::from_millis(650), ..limits }).unwrap()`. A limit is a duration
//!   in a field, a parameter, a function or a local named for one (`timeout`, `deadline`, `retry`, `budget`, `window`,
//!   `wait` and the like), or in any field of a struct named `*Limits`, `*Timeouts`, `*Budget`, `*Deadlines` or `*Waits`
//!   except a pace such as `poll`. The rule follows it through locals and a socket's `set_read_timeout(..)` into the call
//!   that works under it, and from there the result. A test needs the result when it has an `unwrap`, an `expect`, a `?`, a
//!   `match` or a `let` that otherwise panics or returns an error from the test, or an assertion of success or of an error
//!   that is no timeout. A limit that one branch of an `if` leaves counts after it, and what a closure in a local sets counts
//!   where the test calls it. The test uses a socket, a thread, a program or a file lock, itself or through functions of its
//!   crate's test code or of a test kit. A test that expects the limit to end the work passes, also when its
//!   `#[should_panic]` can take the panic after the limit, and so does one that uses a name with the word `clock` in it,
//!   since it sets the time itself. A client or a server that is made with a limit is not followed, and neither is a helper that
//!   takes the limit and unwraps the result inside;
//! - `test/save-key`: a string literal in `SaveKey::new(..)` or `SaveKey::named(..)` that is not `crate_prefix.name`. The
//!   call compiles and panics when it runs. This rule also reads code outside tests. A key from a constant or a
//!   `format!` is not read, and neither are the calls under `#[should_panic]` and in a closure that `catch_unwind(..)` or a
//!   helper named for a panic runs. A closure in a local that the code also calls by its name elsewhere is read;
//! - `test/held-folder`: in the code of `craft-font-store`'s store outside tests, `std::fs` or a method of `Path` on a file
//!   of a folder that the function holds open: `std::fs::read(folder.join(name))` after `Folder::hold(&folder)`. The path
//!   can lead to another folder by then, while the methods of `Folder` and `Dir` use the one that was opened. A folder is held
//!   from the call that opens it, by a parameter or a field of these types, up to a `drop(..)`. Paths are followed through
//!   locals and `.join(..)`, and into the functions of the file, not into those of other files. A look at the folder's own
//!   path passes. The module that implements the two types is not read;
//! - `test/name-count`: an assertion that the nodes of an access tree with a name are a number other than zero, when the
//!   count looks at the name alone: `tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Save")).count()`.
//!   One row or button can put its name on several nodes. A count is followed through a local that is not `mut`, a
//!   closure or a function of the file. An expected number that is only a parameter or a constant passes, since it can
//!   be zero;
//! - `test/visible-center`: an assertion that a clip or a view contains the center of a rect, as in
//!   `clip.contains(row.center())`, which holds while half of the row is cut off. The view goes by its name: `clip`,
//!   `clip_rect`, `viewport`, `view`, `visible`, `shown`, `canvas_clip`. A view with another name, one axis of it
//!   (`view.y_range()`), a view and a rect that a helper function compares, and a view looked up by a label or a role
//!   pass. So does a center outside an assertion or held in a local, one that the test also clicks or moves to by the same
//!   expression, and one whose rect another condition compares with the view, as for a row that is taller than the view. To
//!   print the center is no such use;
//! - `test/window-os`: the test kit's `Windows::new()` or `::default()`, or `::with(..)` over `ShellInfo::default()`, in a
//!   test that opens a window of the runtime (`WindowSpec`, `DocumentWindow`, `ViewportWindow`, `DockArea`,
//!   `Palette::full_window`, `Mount::viewport`) and reads its level, owner or visibility (`.window_level`, `.owner`,
//!   `.visible`, or a pattern, comparison, `contains` or assertion of `ViewportCommand::WindowLevel` or `::Visible`),
//!   itself or through functions of its file, while none of them names an operating system. Each takes the build host's
//!   system, and a palette is topmost on Linux and macOS, while on Windows its owner's window carries it. A test that
//!   opens viewports of egui only passes: egui does the same on every system;
//! - `test/wheel-focus`: a wheel (`wheel(..)`, `wheel_lines(..)`, `trackpad(..)`, `Event::MouseWheel`) turned with the pointer
//!   over one number field after the test typed into another one and did not move the focus. A focused number field takes the
//!   wheel wherever the pointer is, so it steps instead of the field under the pointer. Fields go by the label the test finds
//!   them by, also through functions and closures of the file, and a label counts as a number field's when a test of the file
//!   types a number into it or reads it with `number(..)`. Each fixture has its own focus. A test that reads the focused
//!   field after the wheel passes, also when a function of the file reads it or turned the wheel. So does one that presses
//!   Tab or Escape, clicks, or calls a function of another file that can move the focus. A wheel with Alt, Control or Command
//!   passes, also while `Fixture::hold` holds one, and so do an event kept in a local and a test that sets
//!   `pointer_scoped_field_wheel(..)` to anything but `false`, itself or in a function of the file that it calls. In a file
//!   with such a function, a wheel on a fixture that a function takes passes too. The rule follows the focus of one fixture
//!   at a time. While the field has the focus, any mention of it other than as a place to click, point or type is a read.
//!   So is its name in the arguments of a function of the file, unless the function only clicks, points or types there.
//!   A function of the file that does nothing but find a control or a place is no reader, and a closure uses the name as
//!   the function around it does. A function that hands the name to any other lookup function of the file, or whose closure
//!   keeps the control that it finds in a local, counts as a reader of the field.
//!   After a click on another control, only `number(..)` and an assertion read it, until the test types into it again. A
//!   read on one branch counts for a wheel before the branches, and not for a wheel on another one. A read of another
//!   fixture does not count when the function built both fixtures in locals and drove both, when it built the one that it
//!   reads from no other local, or when it takes both as parameters of one type and one of them as `&mut`. A local for a
//!   control (`let field = right.target("Width")`) reads the fixture that the control is in, and a function of the file that
//!   takes several fixtures reads the one whose parameter it uses;
//! - `test/random-seed`: test code that uses a generator of `rand` seeded by the system (`thread_rng()`, `rand::rng()`,
//!   `rand::random()`, `from_entropy()`, `from_os_rng()`, `OsRng`), whose test gets other input on every run, or a
//!   `TestRunner` with a seed or generator that `PROPTEST_RNG_SEED` does not replace: `TestRunner::deterministic()`,
//!   `TestRunner::new_with_rng(..)`, or `rng_seed: ..` in a function that makes a runner and does not read the variable.
//!   In `proptest!` the variable replaces the config's seed, so any config passes there. `getrandom` passes too, since the
//!   tests use it for names of folders and sockets;
//! - `test/system-unwrap`: `unwrap`, `unwrap_err`, `expect`, `expect_err` or `panic!` under a `cfg` with `test` inside
//!   `all(..)` that also names a system, such as `#[cfg(all(test, unix))]`. The settings of clippy that allow them in tests
//!   do not see that `test`, so clippy refuses them, and only on that system. A `#[test]` function passes, and so does code
//!   with a `#[cfg(test)]` of its own around it, with an `allow` of the clippy lint or of `clippy::restriction` in the
//!   file, or in the value of a constant, where clippy allows it. A file that such an item declares is not read, and
//!   neither are integration tests and the lint levels of the crate's root;
//! - `atomic/unflushed`: a call of an atomic write of `craft_atomic` outside test code, in a function that names neither
//!   `written_but_not_flushed` nor a helper with `unflushed` or `not_flushed` in its name. Such a write also fails when the
//!   file is in place and only its folder could not be flushed, so its caller reports a failed save. `let _ = ..` passes,
//!   and so do a write that is passed on as a value and the code of `craft_atomic` itself. A method named `write_new`
//!   counts only when its receiver names `WriteOptions`, since other types have one too. A function that considers the
//!   flush for one of its writes passes for all of them, and an import outside test code counts in the whole
//!   file;
//! - `thread/spawn`: `std::thread::spawn` or `Scope::spawn` outside test code, called or passed on as a value. Both panic
//!   when the system can start no more threads, and the `spawn` and `spawn_scoped` of `std::thread::Builder` return the
//!   error. A scope is the parameter of the closure that `std::thread::scope(..)` runs, or a parameter of the type
//!   `std::thread::Scope`, also through a `let`; one in a field is not followed. The `spawn` of another library passes.
//!   So does an item under a `cfg` that only tests or a feature for tests turn on (`any(test, feature = "testing")`, not
//!   `any(test, windows)`) or in a file that only such items declare, and so do build scripts and examples with the files
//!   that only they declare. A name is followed through imports, the modules written out in the file, and `self`, `super`
//!   and `crate` within the file;
//! - `file/private-mode`: `.mode(0o600)`, `.mode(0o700)` or another mode for the owner alone, outside test code, for a
//!   file or folder that gets the access list of its folder on Windows, since its function gives it none there. The
//!   functions `create_private_*`, `open_new_private_file*` and `restrict_to_owner*` of `craft_platform::owner_only`, which
//!   is the crate `craft_owner_only`, give one. A module of that name in another module or crate does not. A `DirBuilder`
//!   needs one for a folder and `OpenOptions` one for a file; for a builder that the function does not name, the owner's
//!   execute bit makes it a folder. They count in the code of the function that Windows compiles, and in the functions of
//!   the file that this code calls. One counts for every file, or every folder, of its function, and a `cfg` that also
//!   depends on a feature counts as one that holds. The function of the same name for Windows is read for a function with
//!   `#[cfg(unix)]`, and one without a counterpart passes. The `cfg` attributes of the `mod` declarations that lead to a
//!   file count as if they were around its code, except in the crate `craft_owner_only`. A file is for the systems of
//!   any declaration that loads it outside test code. A file that is also a library or program of its own is for every
//!   system. A call with no `cfg` around it, there or in its file, passes, since its crate is for Unix.
//!   For `self.name(..)`, a method of the type in the same module is read first, then one of a type of that
//!   name anywhere in the file; a method of the type itself goes before one of its traits. `name(..)` alone is never a
//!   method. A mode can be a constant of the file, one of a type or trait included, a choice, or integer literals in any
//!   radix with `&`, `|`, `^` and `!`. An import or a constant outside test code counts in the whole file. A mode set with
//!   `set_permissions(..)` is not read, and neither is a function of another file or one named by a path that starts with
//!   `crate`. The rule reads the files that `thread/spawn` reads.
//!   On macOS, `open_new_file_without_list` and `replace_if_listed` cover new files.
//!   `create_private_dir*_where_kept` covers new folders. `remove_access_list*` and
//!   `restrict_to_owner_where_kept` cover new folders and existing files or folders. `has_access_list` also covers
//!   existing files and folders. Helpers count in the function or a function it calls in the same file.
//!   A comparison such as `meta.mode() & 0o077 == 0` or `meta.mode() & 0o777 == 0o600` also needs an existing-file
//!   helper on macOS. With a mask of more bits than `0o077`, only one with a mode that gives the group and others nothing
//!   counts. All callers in the file can supply the helper for a function with no `pub`, other than a method, one that an
//!   import gives another name, or one that the code keeps, returns or passes on. One that it passes to `all`, `any`,
//!   `is_none_or`, `is_ok_and`, `is_some_and`, `map_or` or `map_or_else` counts as called there. The rule does not read a module in another file as a caller, even when it can call the function, nor a call through
//!   another name of its module. It compares the arguments of types as text and infers none, so it doesn't always find the
//!   method that Rust calls. A place flagged on both systems gets one finding;
//! - `root/unchecked`: each place outside test code and test support that runs a command as root. A marker there says
//!   why no file the command takes can change after its checksum was checked. In `craft-update`, `with_checked_copies`
//!   builds a command that compares the SHA-256 again as root. The rule finds `run_as_root`, the field `run` of
//!   `Root` (only in `craft-update` files), a call of `pkexec()` other than `pkexec().is_some()` and `pkexec().is_none()`,
//!   and a string that is the name or the path of `pkexec`, `sudo`, `doas` or `run0`. The rule goes by names, so it also
//!   reports uses of another function named `run_as_root` or, in `craft-update`, another field named `run`.
//!   Renamed imports of `run_as_root` and `pkexec` in the same file are checked where the alias is used. The two functions
//!   that find and start `pkexec`, in `craft-update`'s `src/install.rs`, pass. A shell script in a string and a macro whose
//!   arguments are not expressions are not read;
//! - `http/logged-credential`: outside test code, in a file that names `ureq`, a credential that is added to a request in a
//!   function that does not ask `craft_http_log::records_bytes()`. A credential is a `.header(..)` or `.header_raw(..)`,
//!   or an `insert` or `append` on `headers_mut()` (including through `?`, `.unwrap()`, `.expect(..)` and parentheses),
//!   whose name says so (`Authorization`, `Cookie`, `X-Api-Key`, a name with the word `token`) or comes from the caller,
//!   and a field such as `client_secret` or `refresh_token` in `.send_form(..)`, `.query(..)`, `.query_pairs(..)`,
//!   `.query_raw(..)` or `.query_pairs_raw(..)`. Local bindings follow scope, including patterns, constants of
//!   a function and names bound to string literals or to other locals. An assignment inside a branch, loop, closure or
//!   `cfg` part keeps a possible credential, and so does a `let` under a `cfg`. Headers on responses built from
//!   `Response` or returned by `call`, `send*` or `run` are skipped. A credential in a query needs `records_addresses()` too. A function also passes
//!   when it calls one of the file that asks and adds no credential, and a private one passes when every other
//!   function of the file that names it passes. Calls of methods are followed on `self`, a local for it and a parameter of
//!   the type. A call of an `async` function that asks counts even when nothing awaits it. A question in a closure, an
//!   async block, or a statement, match arm or struct field value under a `cfg` covers only what that part sends.
//!   Checks come from `craft_http_log`, `craft::http_log`, or imports from those paths. An import counts in its whole module, and a question in the
//!   closure of `is_some_and`, `and_then`, `map_or` or `map_or_else` counts for the function. A function of another file
//!   is not followed, and neither are a user name and password in an address, a secret in a JSON body, and a map of
//!   headers kept in a local. The code that `thread/spawn` leaves out for tests, build scripts and examples passes;
//! - `random/source`: a random value outside test code that another run can have too, or random numbers whose error is
//!   dropped. It reports the time (`SystemTime::now()`, `unix_now()`) or `process::id()` in a value whose name has the word
//!   `entropy`, `guid`, `id`, `key`, `nonce`, `salt`, `secret`, `seed`, `token` or `uuid` (a local, a field, a static, the
//!   argument of a function, or what a function returns) or in what a hash reads, also through the locals of the function.
//!   In a call like `set_key(unix_now())`, the rule uses the called function's name regardless of the parameter's name.
//!   It reports the standard library's `RandomState::new()` and `::default()`, whose keys are the same on every page
//!   load in a browser. It also reports `getrandom::fill(..)`, `getrandom::u64()` and `try_fill_bytes(..)` under
//!   `let _ =`, `.ok();`, `drop(..)`, `.unwrap_or_default()`, `.or(Ok(..))` or `.or_else(|_| Ok(..))`, including
//!   when a local holds the result. A name with the word `pid`, `process` or `thread` passes, and so does the hasher
//!   of `with_hasher(..)`. The rule does not follow the time into another function or a field, read `Instant::now()`
//!   or macros whose arguments are not expressions, or find an error that a `match` or an `if` drops. It skips
//!   assignments that take a tuple apart and `Hasher` and `Default` methods called by the trait's name. It reads
//!   the files that `thread/spawn` reads;
//! - `server/waiting-places`: in files whose source contains `Listener` (such as `TcpListener` or `UnixListener`), checks
//!   `for` loops over `listener.incoming()` outside test code for a place from `admit` or `admit_tcp`, the methods of
//!   `craft_control_protocol::connections::Connections`. A call in a closure in the loop body counts. Immediately
//!   discarding the place does not count; a `match` or an `if let` keeps it until its own code ends. A server that counts the connections that have not signed in together with
//!   its clients lets them keep a client with the token out.
//!   In those files, a loop over another type's `incoming()` is also reported and takes a
//!   `// server/waiting-places: allow(<reason>)` marker.
//!   A loop around `listener.accept()`, an iterator kept in a local and a call of `admit` in another function are not followed.
//!   `self.incoming()` passes, and so does the code that `thread/spawn` leaves out for tests, build scripts and examples;
//! - `ci/freebsd-lint`: a crate with a `cfg`, `cfg!` or `cfg_attr` outside test code whose condition can hold on one of
//!   Linux and FreeBSD alone, such as `target_os = "linux"` or `not(any(windows, target_os = "macos", target_os = "linux"))`,
//!   when `.github/workflows/freebsd.yml` does not lint the crate. The rule tries every value of the condition's features
//!   and other settings, with `test` off, so `any(target_os = "linux", target_os = "freebsd")` passes. A condition with
//!   more than 12 settings counts as differing if it includes a predicate specific to Linux or FreeBSD.
//!   The workflow names a crate twice, as `'crates/<name>/**'` under `paths` and as `-p <package>` in the clippy
//!   command for all targets and features. A crate that only one list has is a finding too, and so are an entry
//!   for a crate that does not exist and a workflow without that command.
//!   The packages `craft` and `craft-pkcs7` need no workflow entry because they compile C code that needs FreeBSD's
//!   headers. The rule skips code under a `cfg` that holds on neither system, such as `#[cfg(windows)]`.
//!   It checks files declared by such items separately. The rule reads only the first argument of a `cfg_attr`.
//!   Conditions in a `Cargo.toml` are not read, and neither is the code that `thread/spawn` leaves out for tests, build scripts
//!   and examples. A root without the workflow has no finding. No marker covers this rule.
//! - `image/copied-samples`: `Image::from_u16`, `Image::from_f16` or `Image::from_f32` in `craft-image-codecs` and
//!   `craft-raster-codecs` outside test code, called or passed on as a value. They copy the slice that they get, so a
//!   decoder that fills a buffer of samples for them holds the picture twice, and `Limits::max_alloc` counts it once.
//!   The rule goes by these names, so it does not follow a renamed import of `Image` or `Self::from_u16`.
//!   It skips macros whose arguments it cannot read as expressions.
//! - `file/process-text`: outside test code, `read_to_string` on the file `status`, `stat`, `comm`, `cmdline` or `environ` of
//!   a process in `/proc`, as a function or as the method of `Read`. The name, the arguments and the environment of a
//!   process can have bytes that are not UTF-8, and the call then fails for the whole file. The rule reads the strings in
//!   the call, also in a `format!(..)`. The whole path must be in one string, so `format!("/proc/{pid}/{}", "status")`
//!   is missed. The rule does not follow a path in a local or a constant, one put together with
//!   `join(..)`, or a file that a local holds. It skips macros whose arguments it cannot read as expressions.
//!   `/proc/stat` and `/proc/cmdline`, which belong to no process, pass. The rule reads the files that `thread/spawn` reads;
//! - `test/harness`: a `#[test]`, `#[tokio::test]`, `#[rstest]` or `#[test_case(..)]` that never runs, because no target
//!   that the standard harness runs compiles its file: a target with `harness = false` does, or only targets that
//!   `cargo test` skips do. It skips targets with `test = false`, and examples and benchmarks without `test = true`.
//!   Where only skipped targets compile the file, the rule also reports a `#[trial]`. A library's trials can run in the
//!   crates that use it, so there it reports only a trial under `#[cfg(test)]`, which is off for them. The targets come
//!   from the manifests, and their module declarations tell which files they compile, `#[path]` included. A test inside
//!   a macro's tokens counts too. The `cfg` of a module declaration is read only for the trials of a library;
//! - `test/system-helper`: a private function, constant or static of test code that only code under a `cfg` for other
//!   systems uses, such as a helper of `#[cfg(unix)]` tests. It is dead code in the test build of the systems left out,
//!   and only their lint job says so. The `cfg` of the item, of what is around it and of the declarations that lead to the
//!   file count, and a use in another helper counts where that one is used. A name in a macro, a string or an attribute is
//!   a use. The rule skips a name that a local, a parameter or a second module has too, an item under an `allow` of dead
//!   code or with an attribute it does not know, and a file whose modules in other files can use the helper;
//! - `test/feature-off`: a test under a `cfg` that needs a feature off, in a crate whose `[dev-dependencies]` name the crate
//!   itself with that feature. Cargo then turns the feature on in every test build, also with `--no-default-features`, so
//!   the test never runs. The features that the listed ones turn on count, and so do the default ones unless
//!   `default-features = false`. The rule reads the `cfg` attributes of the test and of what is around it in its file, not
//!   those of a module declaration in another file, and no dependency under a `target`. A dependency with
//!   `workspace = true` counts with what the root's entry adds. The rule skips a library's `#[trial]` outside
//!   `#[cfg(test)]`, which the tests of another crate can run;
//! - `test/replay-count`: `assert_eq!` of how often a memoized view ran with an earlier count held in a local, which says
//!   that the view replays. The replay audit (`CRAFT_UI_AUDIT_REPLAY=1`), with which CI runs the interface tests again, runs
//!   each view that would replay. The count is a static, a `thread_local!` or a local that the function or closure given to
//!   `MemoView::new(..)` adds one to in each run. Between the two counts a frame has to run: a call of a method of
//!   `craft_ui::testing::Fixture` or `Frames` that runs one, of `Context::run_ui`, or of a function or a closure of the
//!   file that does so. The rule does not see a frame that a method of another type or a function of another file runs. A
//!   test passes when it, the view or a function of the file that it calls names `in_audit_run`, or `audit_replays` other
//!   than to turn the audit on;
//! - `test/socket-wait`: in a test that Windows compiles, `shutdown(Shutdown::Both)` or `Shutdown::Read` on a socket that a
//!   thread reads, when the test then waits for a thread. The end of a `std::thread::scope` waits for the threads that the
//!   scope started, and for no other. On Windows, `shutdown` does not end a read that has begun.
//!   `cancel_io`, `CancelIoEx` or `CancelSynchronousIo` on the same socket after the shutdown ends it. On an open socket
//!   the read can start to wait again. Where a test cancels a read, the rule reports
//!   `read.join().unwrap().unwrap()` on the reading thread, since a canceled read returns no bytes on some versions of
//!   Windows and fails on others. The end of the other side ends the read too, so a test passes when it drops something or
//!   shuts another socket down before the wait, or gives a local to a thread that does not read this socket. The drop of
//!   a lock's guard or of the test's own handle of the socket, and `Shutdown::Read` on another socket, do not count. A
//!   cancel of a socket that no thread reads ends every read, unless both sockets come from calls that name no other local,
//!   as in `let socket = connect();`. A shutdown in a test that names `windows` or `unix` passes;
//! - `test/lost-error`: `assert!(result.is_ok())` in test code, whose failure does not say what the error was. An
//!   assertion passes when its message prints the result (`"{result:?}"`, `result.err()`). A message that prints only
//!   something else, such as the name of a case, does not count. Each side of an `&&` is read, and neither side of an `||`.
//!   The outcome of `thread.join()` or `catch_unwind(..)` passes, since the panic prints its own message. The rule does not
//!   follow a truth value kept in a local or returned by a closure, as in `results.iter().all(|r| r.is_ok())`;
//! - `test/either-outcome`: an assertion in test code that holds for any success and also for an error:
//!   `matches!(result, Ok(_) | Err(Error::Limit))`, or `result.is_ok() || result.is_err()`. For an `Option`, one that
//!   holds for `Some(_)` and for `None`, and for any value, `matches!(value, _)`. A pattern that says what the success
//!   holds, as in `Ok(0) | Err(_)`, passes, and so do a pattern with a guard and an assertion of `!matches!(..)`. The two
//!   sides of an `||` count together when they name the same value without a call of a method, which can give another
//!   value each time;
//! - `test/silent-skip`: a test that leaves checks out for what the machine has or lacks and prints no line about it, so a
//!   run only says that it passed. The rule reads the conditions around a `return`: whether they depend on a variable, a
//!   file, a program, a link, a socket, a graphics adapter or the user's rights, also through a function of test code. For
//!   a `continue`, and for an `if` with no `else` around an assertion, only a program, a link and the user's rights count,
//!   and only when the test asks for them itself, since a file, a variable or a lookup also picks the data of a test. A
//!   `return` in a helper that holds assertions and gives no value counts when it is for something missing. A line passes
//!   when it has the word `skipped` or `skipping`, as the ones of `eprintln!("SKIPPED: no display")` and
//!   `craft_testkit::skip::skip(..)` do, and the code for the condition or a function that it calls prints it. A value
//!   right before the word, as in `{count} skipped`, is taken for a count of cases, which makes no such line, unless it is
//!   printed with `{:?}`. One after the word is taken for a name. A test passes when it checks something between the
//!   condition and the `return`, when it has done all of its checks before, under `#[should_panic]`, which fails a test that
//!   returns early, and for a variable that its file gives a child process with `.env(..)` or in a field `env`. A test that
//!   ends in a failure or in a `loop` that no `break` leaves passes only through a `return`. In such a test, a `return`
//!   counts only when it is for something missing, and a `continue` or an `if` only when the code that it leaves out does
//!   not end in a `return`. A line or a check in an `if` or a `match` before the `return` counts only when each branch has
//!   one, apart from a branch that returns itself, also in a loop or a closure. A line in the code for the condition counts
//!   in the same way, but there one branch is enough when the machine decides which one runs. A variable that a child process
//!   gets through an argument of a helper counts as missing. What a method, a macro or a function outside test code asks is
//!   not seen, and neither are a name that a `for` binds, a `match` arm that does nothing, a `break`, a `continue` before a
//!   check in a loop, the locals around a closure in `proptest!`, and a module of a test kit under another name. Any text
//!   with the word counts as a printed line, also one that a function prints in some cases only and one behind `&&` or
//!   `||`;
//! - `test/built-path`: `env!("CARGO_BIN_EXE_name")` or `option_env!` of it in test code, the path of a binary on the
//!   computer that built the test. CI runs the tests from an archive on other computers, where that path does not exist.
//!   `craft_testkit::bin_path!("name")` looks the path up when the test runs. The built path passes as an argument of
//!   `resolve_binary`, and in a function, constant or macro that also reads `NEXTEST_BIN_EXE_name` or
//!   `CARGO_BIN_EXE_name` with `var` or `var_os`, which can have the built path as its last choice. The rule does not
//!   follow a lookup in another function.
//!
//! In code that ships, six more:
//!
//! - `socket/unbounded-connect`: `connect` or `connect_addr` of `std::os::unix::net::UnixStream`, called or passed on, and
//!   `connect_sync` on options with no `wait_mode`, or with `ConnectWaitMode::Unbounded`. On Linux they wait with no
//!   limit while the server's queue is full;
//! - `image/unchecked-palette`: a file that can be a PNG or an ICO file decoded with `image` or `tiny_skia`, or with
//!   `png::Decoder` when its transformations expand palettes, in a function that has not called `craft_png::check_palette`
//!   or `check_icon_palettes` before. A check in another branch does not count, and one in an `if` counts after it. The
//!   rule does not compare the bytes. A decoder that another function configured is not seen;
//! - `image/uncaught-panic`: `new` and `from_codestream` of `hayro_jpeg2000::Image`, and `decode` or a `decode_..`
//!   function other than `decode_headers` of such an image or of a `zune_jpeg::JpegDecoder`, outside a closure that is
//!   given to `catch_unwind` or to a helper named `guarded`. The closure can also be a local that the function uses only there.
//!   Both decoders panic on some files. This rule also reads the copies in `vendor`. A decoder that a field holds, that
//!   another function returns or that another crate calls, such as `image`, is not seen;
//! - `geometry/area-from-origin`: a sum, through `sum()`, `fold`, `+=`, `-=` or `area = area + ..`, of the cross products of
//!   neighboring points of a polygon, written as `cross`, `perp_dot` or `a.x * b.y - b.x * a.y`, when neither point is a
//!   difference. Coordinates that are locals of their own, as in `ax * by - bx * ay`, are not seen;
//! - `vendor/stale-hash`: an entry of `files` in the `SOURCE.json` of a copy in `vendor` whose `sha256` is not the SHA-256
//!   of the file in the copy, an entry whose file the copy does not have, and a `.rs` file of the copy without an entry.
//!   Other files without an entry, links to folders and folders with a valid `CACHEDIR.TAG` are not seen;
//! - `vendor/unlisted-patch`: a file that `SOURCE.json` of a copy in `vendor` records with a local change, and that the
//!   `README.craft.md` beside it does not name. A copy without one of the two files passes.
//!
//! The five rules from `test/save-key` to `test/wheel-focus` go by names, so a helper, a closure or a rect can hide a
//! finding on another one of the same name.
//!
//! Test code is what [`check_time_bounds`](crate::check_time_bounds) takes as test code. `test/random-seed`,
//! `test/lost-error`, `test/either-outcome` and `test/silent-skip` also read the functions in `proptest!`, and the last three
//! read a closure in it. `test/random-seed` does so only in test code.
//!
//! The marker `// <rule>: allow(<reason>)`, such as `// test/sleep: allow(the pause is what the test measures)`, covers
//! the findings of that rule on its line, or on the next code line when it stands alone. An `http/logged-credential`,
//! `file/process-text` or `root/unchecked` marker covers nothing else. A `thread/spawn`, `random/source` or `file/private-mode` marker alone
//! above a function with a finding of that rule covers the whole function for that rule. Other markers alone above a
//! function in test code, or above one with an `atomic/unflushed` finding, cover the whole function. `test/marker`
//! reports a marker that has no reason or covers nothing.

mod area_sum;
mod built_path;
mod connect_wait;
mod copied_samples;
mod decoder_panic;
mod feature_off;
mod fixture_text;
mod freebsd_lint;
mod held_folder;
mod logged_credential;
mod outcomes;
mod png_palette;
mod private_mode;
mod process_text;
mod properties;
mod random_seed;
mod random_source;
mod replay_count;
mod root_command;
mod shipped;
mod short_limit;
mod silent_skip;
mod socket_wait;
mod system_helper;
mod system_unwrap;
mod thread_spawn;
mod ui_rules;
mod unflushed;
mod vendored_patch;
mod waiting_places;
mod wheel_focus;
mod window_os;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;

use proc_macro2::{LineColumn, Span, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Attribute, BinOp, Block, Expr, ExprCall, ExprClosure, ExprMethodCall, Item, Lit, Macro, Member, Pat, Signature, Token, Type, UseTree, Visibility,
};

use self::feature_off::Gated;
pub(crate) use self::feature_off::{TestFeatures, own_features};
use self::freebsd_lint::Difference;
use self::unflushed::AtomicWrites;
use self::wheel_focus::WheelFocus;
use crate::harness::{self, HARNESS, is_quoting};
use crate::report::{Finding, Report};
use crate::rules::{PARSE, is_test_attr, is_test_support_attr};
use crate::systems::Systems;
use crate::time_bounds::{
    FileModules, FileUse, FunctionLines, Marker, MarkerForm, Purpose, Sources, Targets, apply_markers, bound_name, file_uses, function_lines,
    is_crate_root, is_developer_source, is_test_harness, markers, normalize, parse_finding, render_named_check,
};
use crate::{Baseline, Error};

/// Rule id of a temporary folder's path compared as text with a path a program reports.
pub const TEMP_PATH_TEXT: &str = "test/temp-path-text";
/// Rule id of a committed text file compared with generated text when a checkout may change its line endings.
pub const COMMITTED_TEXT: &str = "test/committed-text";
/// Rule id of a fixture's host that runs its jobs on threads while the test reads the pictures they make.
pub const THREAD_JOBS: &str = "test/thread-jobs";
/// Rule id of a Control-click that does not consider macOS.
pub const CONTROL_CLICK: &str = "test/control-click";
/// Rule id of a test that checks nothing.
pub const NO_ASSERTION: &str = "test/no-assertion";
/// Rule id of a sleep in test code.
pub const SLEEP: &str = "test/sleep";
/// Rule id of a short real time limit that the code under test has to finish within.
pub const SHORT_LIMIT: &str = "test/short-limit";
/// Rule id of a saved slot's key that panics when the code runs.
pub const SAVE_KEY: &str = "test/save-key";
/// Rule id of a file that the font store uses by path while it holds the file's folder open.
pub const HELD_FOLDER: &str = "test/held-folder";
/// Rule id of a count of access tree nodes by name, whatever their role.
pub const NAME_COUNT: &str = "test/name-count";
/// Rule id of a rect whose center alone is asserted to be in view.
pub const VISIBLE_CENTER: &str = "test/visible-center";
/// Rule id of a test of windows' levels, owners or visibility that runs on the build host's system alone.
pub const WINDOW_OS: &str = "test/window-os";
/// Rule id of a wheel over a number field while another one has the focus and takes it.
pub const WHEEL_FOCUS: &str = "test/wheel-focus";
/// Rule id of test input that differs on every run, or that `PROPTEST_RNG_SEED` cannot reach.
pub const RANDOM_SEED: &str = "test/random-seed";
/// Rule id of an `unwrap` that clippy refuses in the tests of one system alone.
pub const SYSTEM_UNWRAP: &str = "test/system-unwrap";
/// Rule id of a helper that is dead code in the test build of a system, since only the tests of others use it.
pub const SYSTEM_HELPER: &str = "test/system-helper";
/// Rule id of a test that needs a feature off, in a crate whose test builds always have it.
pub const FEATURE_OFF: &str = "test/feature-off";
/// Rule id of a test that expects no run of a memoized view, which the replay audit runs.
pub const REPLAY_COUNT: &str = "test/replay-count";
/// Rule id of a test that ends a read of a socket on another thread the way only some systems do.
pub const SOCKET_WAIT: &str = "test/socket-wait";
/// Rule id of an assertion of a success that does not say what the error was.
pub const LOST_ERROR: &str = "test/lost-error";
/// Rule id of an assertion that holds for a success and for a failure.
pub const EITHER_OUTCOME: &str = "test/either-outcome";
/// Rule id of a test that starts a binary by its path on the computer that built the test.
pub const BUILT_PATH: &str = "test/built-path";
/// Rule id of an atomic write whose caller takes a failed folder flush for a failed write.
pub const UNFLUSHED: &str = "atomic/unflushed";
/// Rule id of a thread whose start panics when the system can start no more threads.
pub const THREAD_SPAWN: &str = "thread/spawn";
/// Rule id of a file or folder that is private by its mode alone, and open to others through the access list of its folder
/// on Windows or macOS.
pub const PRIVATE_MODE: &str = "file/private-mode";
/// Rule id of a place that runs a command as root and has no marker that says why its files cannot change.
pub const ROOT_UNCHECKED: &str = "root/unchecked";
/// Rule id of a credential sent through `ureq` without asking whether the log records requests.
pub const LOGGED_CREDENTIAL: &str = "http/logged-credential";
/// Rule id of a random value that another run can have too, or of random numbers whose error is dropped.
pub const RANDOM_SOURCE: &str = "random/source";
/// Rule id of a server that does not count the connections that have not signed in apart.
pub const WAITING_PLACES: &str = "server/waiting-places";
/// Rule id of a crate whose FreeBSD code the workflow `freebsd.yml` does not lint, and of a crate that only one of the
/// workflow's two lists has.
pub const FREEBSD_LINT: &str = "ci/freebsd-lint";
/// Rule id of an image made with a copy of the samples that a decoder or a conversion just filled.
pub const COPIED_SAMPLES: &str = "image/copied-samples";
/// Rule id of a connection to a Unix socket that waits with no limit while the server's queue is full.
pub const UNBOUNDED_CONNECT: &str = "socket/unbounded-connect";
/// Rule id of a file decoded by a decoder that panics on a PNG palette that ends inside a color.
pub const UNCHECKED_PALETTE: &str = "image/unchecked-palette";
/// Rule id of a call into an image decoder that panics on some files, where nothing catches the panic.
pub const UNCAUGHT_PANIC: &str = "image/uncaught-panic";
/// Rule id of a polygon's area measured from the origin.
pub const AREA_FROM_ORIGIN: &str = "geometry/area-from-origin";
/// Rule id of a file of a vendored copy whose SHA-256 is not the one that the copy's `SOURCE.json` records, and of a Rust
/// source of the copy that has no entry there. A folder directly in `vendor` with a `Cargo.toml` and no `SOURCE.json` has
/// this id too; a folder deeper in `vendor` is not checked for it.
pub const STALE_HASH: &str = "vendor/stale-hash";
/// Rule id of a patched file of a vendored copy that the copy's `README.craft.md` does not name.
pub const UNLISTED_PATCH: &str = "vendor/unlisted-patch";
/// Rule id of a file of `/proc` with a process's name, arguments or environment that is read as UTF-8.
pub const PROCESS_TEXT: &str = "file/process-text";
/// Rule id of a test that leaves checks out for what the machine has or lacks and prints no line about it.
pub const SILENT_SKIP: &str = "test/silent-skip";
/// Rule id of a `// <rule>: allow(<reason>)` marker that has no reason, is malformed, or covers nothing.
pub const TEST_MARKER: &str = "test/marker";

/// The baseline `craft-design-lint test-lint` reads by default, relative to the root.
pub const TEST_LINT_BASELINE: &str = "design/test-lint.toml";

const FORMS: [MarkerForm; 37] = [
    MarkerForm { prefix: "test/temp-path-text: allow", rule: TEST_MARKER, covers: "test/temp-path-text finding" },
    MarkerForm { prefix: "test/committed-text: allow", rule: TEST_MARKER, covers: "test/committed-text finding" },
    MarkerForm { prefix: "test/thread-jobs: allow", rule: TEST_MARKER, covers: "test/thread-jobs finding" },
    MarkerForm { prefix: "test/control-click: allow", rule: TEST_MARKER, covers: "test/control-click finding" },
    MarkerForm { prefix: "test/no-assertion: allow", rule: TEST_MARKER, covers: "test/no-assertion finding" },
    MarkerForm { prefix: "test/sleep: allow", rule: TEST_MARKER, covers: "test/sleep finding" },
    MarkerForm { prefix: "test/short-limit: allow", rule: TEST_MARKER, covers: "test/short-limit finding" },
    MarkerForm { prefix: "test/save-key: allow", rule: TEST_MARKER, covers: "test/save-key finding" },
    MarkerForm { prefix: "test/held-folder: allow", rule: TEST_MARKER, covers: "test/held-folder finding" },
    MarkerForm { prefix: "test/name-count: allow", rule: TEST_MARKER, covers: "test/name-count finding" },
    MarkerForm { prefix: "test/visible-center: allow", rule: TEST_MARKER, covers: "test/visible-center finding" },
    MarkerForm { prefix: "test/window-os: allow", rule: TEST_MARKER, covers: "test/window-os finding" },
    MarkerForm { prefix: "test/wheel-focus: allow", rule: TEST_MARKER, covers: "test/wheel-focus finding" },
    MarkerForm { prefix: "test/random-seed: allow", rule: TEST_MARKER, covers: "test/random-seed finding" },
    MarkerForm { prefix: "test/system-unwrap: allow", rule: TEST_MARKER, covers: "test/system-unwrap finding" },
    MarkerForm { prefix: "atomic/unflushed: allow", rule: TEST_MARKER, covers: "atomic/unflushed finding" },
    MarkerForm { prefix: "thread/spawn: allow", rule: TEST_MARKER, covers: "thread/spawn finding" },
    MarkerForm { prefix: "file/private-mode: allow", rule: TEST_MARKER, covers: "file/private-mode finding" },
    MarkerForm { prefix: "root/unchecked: allow", rule: TEST_MARKER, covers: "root/unchecked finding" },
    MarkerForm { prefix: "http/logged-credential: allow", rule: TEST_MARKER, covers: "http/logged-credential finding" },
    MarkerForm { prefix: "random/source: allow", rule: TEST_MARKER, covers: "random/source finding" },
    MarkerForm { prefix: "server/waiting-places: allow", rule: TEST_MARKER, covers: "server/waiting-places finding" },
    MarkerForm { prefix: "image/copied-samples: allow", rule: TEST_MARKER, covers: "image/copied-samples finding" },
    MarkerForm { prefix: "file/process-text: allow", rule: TEST_MARKER, covers: "file/process-text finding" },
    MarkerForm { prefix: "test/harness: allow", rule: TEST_MARKER, covers: "test/harness finding" },
    MarkerForm { prefix: "test/system-helper: allow", rule: TEST_MARKER, covers: "test/system-helper finding" },
    MarkerForm { prefix: "test/feature-off: allow", rule: TEST_MARKER, covers: "test/feature-off finding" },
    MarkerForm { prefix: "test/replay-count: allow", rule: TEST_MARKER, covers: "test/replay-count finding" },
    MarkerForm { prefix: "test/socket-wait: allow", rule: TEST_MARKER, covers: "test/socket-wait finding" },
    MarkerForm { prefix: "socket/unbounded-connect: allow", rule: TEST_MARKER, covers: "socket/unbounded-connect finding" },
    MarkerForm { prefix: "image/unchecked-palette: allow", rule: TEST_MARKER, covers: "image/unchecked-palette finding" },
    MarkerForm { prefix: "image/uncaught-panic: allow", rule: TEST_MARKER, covers: "image/uncaught-panic finding" },
    MarkerForm { prefix: "geometry/area-from-origin: allow", rule: TEST_MARKER, covers: "geometry/area-from-origin finding" },
    MarkerForm { prefix: "test/lost-error: allow", rule: TEST_MARKER, covers: "test/lost-error finding" },
    MarkerForm { prefix: "test/either-outcome: allow", rule: TEST_MARKER, covers: "test/either-outcome finding" },
    MarkerForm { prefix: "test/built-path: allow", rule: TEST_MARKER, covers: "test/built-path finding" },
    MarkerForm { prefix: "test/silent-skip: allow", rule: TEST_MARKER, covers: "test/silent-skip finding" },
];
/// The rule that each entry of [`FORMS`] exempts.
const RULES: [&str; 37] = [
    TEMP_PATH_TEXT,
    COMMITTED_TEXT,
    THREAD_JOBS,
    CONTROL_CLICK,
    NO_ASSERTION,
    SLEEP,
    SHORT_LIMIT,
    SAVE_KEY,
    HELD_FOLDER,
    NAME_COUNT,
    VISIBLE_CENTER,
    WINDOW_OS,
    WHEEL_FOCUS,
    RANDOM_SEED,
    SYSTEM_UNWRAP,
    UNFLUSHED,
    THREAD_SPAWN,
    PRIVATE_MODE,
    ROOT_UNCHECKED,
    LOGGED_CREDENTIAL,
    RANDOM_SOURCE,
    WAITING_PLACES,
    COPIED_SAMPLES,
    PROCESS_TEXT,
    HARNESS,
    SYSTEM_HELPER,
    FEATURE_OFF,
    REPLAY_COUNT,
    SOCKET_WAIT,
    UNBOUNDED_CONNECT,
    UNCHECKED_PALETTE,
    UNCAUGHT_PANIC,
    AREA_FROM_ORIGIN,
    LOST_ERROR,
    EITHER_OUTCOME,
    BUILT_PATH,
    SILENT_SKIP,
];

const USAGE: &str = "usage:
  craft-design-lint test-lint [--root <dir>] [--baseline <path> | --write-baseline <path> | --all]
      tests under <root>/crates that pass on one system or by luck of timing, that have to finish within a short
      time limit which they set for the code under test, or that check nothing, atomic writes that
      report a file in place as a failed save, threads whose start panics when the system can start no more, files made
      for their user alone by mode but exposed on Windows or macOS, checks of existing files that go by mode alone
      on macOS, credentials sent without asking whether the log records them, random values made from the time or
      the process id, servers that do not count connections that have not signed in apart, font store files used by
      path in a folder that is held open, images made with a copy of the decoded samples, commands that run as
      root and do not say in a marker why they are safe, tests that never run because their target has no test
      harness, cargo test skips it or a feature they need off is always on, fixtures and scripts that a Windows
      checkout changes, helpers that only the tests of some systems use, tests that the replay audit of memoized
      views fails, tests that end the read of a socket the way only some systems do, assertions that fail without
      saying what the error was or that hold for a success and for a failure, tests that start a binary by its
      path on the computer that built them, tests that leave checks out for what the computer lacks and print no
      line about it, files of /proc with a process's name read as UTF-8, connections to Unix sockets that wait
      with no limit, PNG files decoded with no check of the palette, calls into an image decoder that panics on
      some files where nothing catches the panic, also in <root>/vendor, areas of polygons measured from the origin,
      files of a copy in <root>/vendor that do not have the hash in its SOURCE.json, Rust sources there without an
      entry in it, patched files there that its README.craft.md does not name, and crates whose FreeBSD code
      <root>/.github/workflows/freebsd.yml does not lint.
      Fails when a file has more findings of a rule than its entry in the baseline (default
      <root>/design/test-lint.toml; none when that file is missing). --write-baseline records the current counts;
      --all lists every site and does not fail.";

const HEADER: &str = "# craft-design-lint test-lint baseline: findings in test code, counted per file and rule.\n\
# `craft-design-lint test-lint` fails when a file's count of a rule rises above its entry here.\n\
# When a fix removes a site, lower the count, and delete the file's table when it is empty.\n\
# Do not raise a count: fix the new test, or exempt it with `// <rule>: allow(<reason>)`.\n\n";

/// The `craft-design-lint test-lint` command; see the usage text.
pub fn run_test_lint(args: &[String]) -> Result<ExitCode, Error> {
    let mut root = PathBuf::from(".");
    let (mut baseline, mut write, mut all) = (None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--all" {
            all = true;
            continue;
        }
        let value = args.next().filter(|v| !v.starts_with("--")).map(PathBuf::from);
        match (arg.as_str(), value) {
            ("--root", Some(v)) => root = v,
            ("--baseline", Some(v)) => baseline = Some(v),
            ("--write-baseline", Some(v)) => write = Some(v),
            _ => return Ok(usage()),
        }
    }
    if usize::from(baseline.is_some()) + usize::from(write.is_some()) + usize::from(all) > 1 {
        return Ok(usage());
    }
    let report = check_tests(&root)?;
    if all {
        for f in &report.findings {
            println!("{f}");
        }
        let rules: Vec<String> = report.counts_by_rule().into_iter().map(|(rule, n)| format!("{rule} {n}")).collect();
        println!("test-lint: {} findings ({}), {} files parsed", report.findings.len(), rules.join(", "), report.files);
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(path) = write {
        if report.findings.iter().any(|f| f.rule == PARSE) {
            report.findings.iter().filter(|f| f.rule == PARSE).for_each(|f| println!("{f}"));
            eprintln!("test-lint: not writing a baseline while a file does not parse");
            return Ok(ExitCode::from(1));
        }
        let counts = Baseline::from_report(&report);
        std::fs::write(&path, counts.to_toml_with_header(HEADER)).map_err(|source| Error::Io { path: path.clone(), source })?;
        println!("test-lint: wrote {} with {} findings", path.display(), counts.total());
        return Ok(ExitCode::SUCCESS);
    }
    let path = baseline.clone().unwrap_or_else(|| root.join(TEST_LINT_BASELINE));
    let counts = match Baseline::load(&path) {
        Err(Error::Io { source, .. }) if baseline.is_none() && source.kind() == std::io::ErrorKind::NotFound => Baseline::default(),
        loaded => loaded?,
    };
    let (text, code) = render_named_check("test-lint", &counts, &report, &path);
    print!("{text}");
    Ok(ExitCode::from(code))
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// Checks every `.rs` file under `<root>/crates`, except those in `fixtures` folders, and returns the findings with
/// paths relative to `root`. It also reads the Cargo manifests, `.github/workflows/freebsd.yml` and the folders directly
/// in `<root>/vendor` that have a `SOURCE.json`, or a `Cargo.toml` without one. For `image/uncaught-panic` alone, it
/// reads the Rust files of the copies there that name a decoder of that rule.
/// A Rust file that does not parse is a `parse` finding.
pub fn check_tests(root: &Path) -> Result<Report, Error> {
    let Sources { texts, targets, mut report } = Sources::read(root)?;
    report.files = texts.len();
    let mut scans =
        scan_files(&texts, &targets, &|path| may_convert(root, path), &mut report).map_err(|source| Error::Io { path: root.to_owned(), source })?;
    keep_limits_of_real_work(&mut scans);
    silent_skip::keep(&mut scans);
    let asserting = Asserting::of(scans.iter_mut().map(|scan| (scan.path.as_path(), std::mem::take(&mut scan.bodies))));
    let mut differences = BTreeMap::new();
    // The threads take the files in any order, and the finding of a crate goes to its first file.
    scans.sort_by(|a, b| a.path.cmp(&b.path));
    for scan in &mut scans {
        if let Some(difference) = scan.freebsd.take() {
            differences.entry(crate_of(&scan.path)).or_insert_with(|| (scan.path.clone(), difference));
        }
    }
    for scan in &mut scans {
        let (unbuilt, functions) = feature_off::check(&scan.path, std::mem::take(&mut scan.gated), &targets.test_features);
        scan.findings.extend(unbuilt);
        scan.functions.extend(functions);
    }
    let mut packages = targets.packages;
    packages.retain(|folder, _| folder.parent() == Some(Path::new("crates")));
    report.findings.extend(freebsd_lint::check(root, &packages, &differences)?);
    report.findings.extend(vendored_patch::check(root)?);
    let vendored = decoder_panic::vendored_sources(root, &mut report)?;
    report.files += vendored.len();
    let vendored =
        scan_files(&vendored, &Targets::default(), &|_| false, &mut report).map_err(|source| Error::Io { path: root.to_owned(), source })?;
    scans.extend(vendored.into_iter().map(|scan| scan.only(UNCAUGHT_PANIC)));
    for scan in scans {
        report.markers += scan.markers.iter().map(Vec::len).sum::<usize>();
        let path = scan.path.clone();
        report.findings.extend(scan.finish(&asserting).into_iter().map(|finding| Finding { path: path.clone(), ..finding }));
    }
    report.findings.sort_by(|a, b| (&a.path, a.line, a.column).cmp(&(&b.path, b.line, b.column)));
    Ok(report)
}

/// Parses and scans `texts` on several threads, and adds a `parse` finding to `report` for each text that does not
/// parse. A syntax tree cannot leave its thread, so each thread keeps the trees it parsed until the module
/// declarations of every file have told which files are test code.
fn scan_files(
    texts: &[(PathBuf, String)],
    targets: &Targets,
    converts: &(dyn Fn(&Path) -> bool + Sync),
    report: &mut Report,
) -> std::io::Result<Vec<FileScan>> {
    /// Enough for a deeply nested expression in a debug build.
    const STACK: usize = 64 * 1024 * 1024;
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(16);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..threads {
            let (send_modules, modules) = channel::<Vec<(usize, Result<FileModules, Finding>)>>();
            let (send_uses, uses) = channel::<Arc<HashMap<usize, FileUse>>>();
            let next = &next;
            let worker = std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, move || {
                let mut trees = Vec::new();
                let mut modules = Vec::new();
                while let Some((i, (path, src))) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, texts.get(i)?))) {
                    modules.push((
                        i,
                        syn::parse_file(src)
                            .map(|tree| {
                                let modules = FileModules::of(path, &tree);
                                trees.push((i, tree));
                                modules
                            })
                            .map_err(|e| Finding { path: path.clone(), ..parse_finding(&e) }),
                    ));
                }
                // Both channels fail only when another thread panicked, which `join` reports.
                if send_modules.send(modules).is_err() {
                    return Vec::new();
                }
                let Ok(uses) = uses.recv() else { return Vec::new() };
                let file = |i| uses.get(i).copied().unwrap_or_default();
                trees.iter().map(|(i, tree)| FileScan::of(&texts[*i].1, tree, file(i), &texts[*i].0, converts)).collect()
            })?;
            workers.push((worker, modules, send_uses));
        }
        let mut modules = Vec::new();
        for (_, receive, _) in &workers {
            for (i, parsed) in receive.recv().unwrap_or_default() {
                match parsed {
                    Ok(file) => modules.push((i, file)),
                    Err(finding) => report.findings.push(finding),
                }
            }
        }
        modules.sort_by_key(|(i, _)| *i);
        let files: Vec<_> = modules.iter().map(|(_, file)| file).collect();
        // The files of test support do not ship, but only `cfg(test)` makes a file test code.
        let tests = file_uses(&files, targets, Purpose::Test);
        let support = file_uses(&files, targets, Purpose::TestSupport);
        let uses = tests.into_iter().zip(support).map(|(file, support)| FileUse { ships: support.ships, systems: support.systems, ..file });
        let uses: Arc<HashMap<usize, FileUse>> = Arc::new(modules.iter().map(|(i, _)| *i).zip(uses).collect());
        for (_, _, send) in &workers {
            // A worker that panicked has no receiver; its `join` below reports it.
            let _ = send.send(Arc::clone(&uses));
        }
        let mut scans = Vec::new();
        for (worker, ..) in workers {
            match worker.join() {
                Ok(found) => scans.extend(found),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        Ok(scans)
    })
}

/// The findings of one file's source at `path` (from the workspace root), with no path set. `test_file` makes the
/// whole file test code. `converts` tells whether a checkout may change the line endings of the committed file at a
/// path from the workspace root. Helpers of other files are unknown, so `test/no-assertion`, `test/short-limit` and
/// `test/silent-skip` count only this file's.
/// This function does not check `ci/freebsd-lint`, `test/harness` or `test/feature-off`, which need the manifests.
pub fn analyze_tests(src: &str, path: &Path, test_file: bool, converts: &dyn Fn(&Path) -> bool) -> Vec<Finding> {
    match syn::parse_file(src) {
        Ok(tree) => {
            let crate_root = is_crate_root(path, &Targets::default());
            let ships = !test_file && !is_developer_source(path);
            let file = FileUse { test: test_file, ships, crate_root, ..FileUse::default() };
            let mut scan = FileScan::of(src, &tree, file, path, converts);
            keep_limits_of_real_work(std::slice::from_mut(&mut scan));
            silent_skip::keep(std::slice::from_mut(&mut scan));
            let asserting = Asserting::of(std::iter::once((path, std::mem::take(&mut scan.bodies))));
            scan.finish(&asserting)
        }
        Err(e) => vec![parse_finding(&e)],
    }
}

/// Keeps the `test/short-limit` findings of the functions that do real work, themselves or through functions of their
/// crate's test code or of a test kit.
fn keep_limits_of_real_work(scans: &mut [FileScan]) {
    let crates: HashSet<PathBuf> = scans.iter().filter(|scan| !scan.limited.is_empty()).map(|scan| crate_of(&scan.path)).collect();
    if crates.is_empty() {
        return;
    }
    // The question is which functions do real work here, not which assert, and the search through their calls is the same.
    let real = |body: &Body| {
        let works = body.calls.iter().any(|call| short_limit::is_real_work(call));
        Body { asserts: works, calls: body.calls.clone(), ..Body::default() }
    };
    let read = scans.iter().filter(|scan| is_kit(&scan.path) || crates.contains(&crate_of(&scan.path)));
    let working = Asserting::of(read.map(|scan| (scan.path.as_path(), scan.bodies.iter().map(|(name, body)| (name.clone(), real(body))).collect())));
    for scan in scans {
        for (finding, calls) in std::mem::take(&mut scan.limited) {
            if calls.iter().any(|call| short_limit::is_real_work(call) || working.covers(&scan.path, call)) {
                scan.findings.push(finding);
            }
        }
    }
}

struct Cx<'a> {
    path: &'a Path,
    converts: &'a dyn Fn(&Path) -> bool,
}

/// What one file holds, before the helpers of other files are known.
struct FileScan {
    path: PathBuf,
    findings: Vec<Finding>,
    /// The `test/no-assertion` finding of each test that asserts nothing itself, with the names it uses.
    silent: Vec<(Finding, HashSet<String>)>,
    /// The `test/short-limit` findings, with the calls of the function around each that can tell whether it does real work.
    limited: Vec<(Finding, HashSet<String>)>,
    /// The places that are a `test/silent-skip` finding when no function that they call prints a line.
    ends: Vec<silent_skip::End>,
    /// The markers of each of [`FORMS`].
    markers: [Vec<Marker>; FORMS.len()],
    functions: Vec<FunctionLines>,
    /// The functions with a finding of each rule of [`SHIPPED`], for the markers of that rule.
    shipped: [ShippedFunctions; SHIPPED.len()],
    /// The functions and macros of test code, by name.
    bodies: Vec<(String, Body)>,
    /// The first condition outside test code that holds on one of Linux and FreeBSD alone.
    freebsd: Option<Difference>,
    /// The tests under a `cfg` that names a feature.
    gated: Vec<Gated>,
}

/// The rules for code that ships whose marker above a function covers the function's findings of that rule.
const SHIPPED: [&str; 3] = [THREAD_SPAWN, RANDOM_SOURCE, PRIVATE_MODE];

/// The functions with a finding of one rule of [`SHIPPED`], also in a file that is test code and ships.
#[derive(Default)]
struct ShippedFunctions {
    /// The lines of the rule's findings.
    lines: BTreeSet<usize>,
    functions: Vec<FunctionLines>,
}

impl FileScan {
    fn of(src: &str, tree: &syn::File, file: FileUse, path: &Path, converts: &dyn Fn(&Path) -> bool) -> Self {
        let lines: Vec<&str> = src.lines().collect();
        let test = usize::from(file.test || is_kit(path) || tree.attrs.iter().any(is_test_attr));
        let mut facts = FileFacts::of(tree, src.contains("texture_id"));
        // Both rules follow locals, so they read only the files that can hold a finding.
        facts.ui_rules = ["name_of", "label", "center"].iter().any(|name| src.contains(name)).then(|| ui_rules::name_counters(tree));
        facts.limits = src.contains("Duration").then(|| short_limit::Declared::of(tree));
        if [".env", "env: ", "envs: "].iter().any(|word| src.contains(word)) {
            facts.given = silent_skip::given(tree);
        }
        let own = crate_of(path) == Path::new("crates/atomic");
        facts.atomic_writes = (!own && src.contains("craft_atomic")).then(|| AtomicWrites::of(src, tree));
        let mut outside_tests = if src.contains("SaveKey") { ui_rules::save_keys(tree) } else { Vec::new() };
        let (unrun, unrun_functions) = harness::check(tree, file.gap);
        outside_tests.extend(unrun);
        if test == 0 && held_folder::applies(path) {
            outside_tests.extend(held_folder::check(tree));
        }
        // Clippy knows that a file is test code when `#[cfg(test)]` declares it. A file of a `tests` folder belongs to another
        // crate than the library, whose root has the `deny` of these lints.
        if !file.test && src.contains("cfg") {
            outside_tests.extend(system_unwrap::check(tree));
        }
        if (test > 0 || src.contains("test")) && src.contains("cfg") {
            outside_tests.extend(system_helper::check(tree, test > 0, file.test_systems));
        }
        if socket_wait::applies(src) {
            outside_tests.extend(socket_wait::check(tree, file.test_systems));
        }
        if built_path::applies(src) {
            outside_tests.extend(built_path::check(tree, test > 0));
        }
        if src.contains("MemoView") {
            outside_tests.extend(replay_count::check(tree));
        }
        // A file that a product module and a test both declare ships too.
        if file.ships && !is_kit(path) && src.contains("spawn") {
            outside_tests.extend(thread_spawn::check(tree, file.crate_root));
        }
        // The module for macOS of `craft_owner_only` has the functions that the rule asks for.
        let systems = if crate_of(path) == Path::new("crates/owner-only") { Systems::ALL } else { file.systems };
        if file.ships && !is_kit(path) && private_mode::applies(src, systems) {
            outside_tests.extend(private_mode::check(tree, systems));
        }
        if file.ships && !is_kit(path) {
            outside_tests.extend(root_command::check(src, tree, path));
        }
        if file.ships && !is_kit(path) && src.contains("ureq") {
            outside_tests.extend(logged_credential::check(tree, file.crate_root));
        }
        if file.ships && !is_kit(path) && random_source::applies(src) {
            outside_tests.extend(random_source::check(tree));
        }
        if file.ships && !is_kit(path) && src.contains("incoming") && src.contains("Listener") {
            outside_tests.extend(waiting_places::check(tree));
        }
        let names_a_target = src.contains("target_os") || src.contains("target_env");
        let freebsd = (file.ships && !is_kit(path) && names_a_target).then(|| freebsd_lint::difference(tree)).flatten();
        if file.ships && copied_samples::applies(path) {
            outside_tests.extend(copied_samples::check(tree));
        }
        if file.ships && !is_kit(path) {
            outside_tests.extend(shipped_code_rules(src, tree));
        }
        let cx = Cx { path, converts };
        let mut walk = Walk {
            cx: &cx,
            facts: &facts,
            test,
            test_trait: false,
            system: usize::from(tree.attrs.iter().any(cfg_names_a_system)),
            owner: None,
            must_panic: false,
            shipped: SHIPPED.map(|rule| ShippedFunctions {
                lines: outside_tests.iter().filter(|f| f.rule == rule).map(|f| f.line).collect(),
                functions: Vec::new(),
            }),
            findings: outside_tests,
            silent: Vec::new(),
            limited: Vec::new(),
            ends: Vec::new(),
            functions: Vec::new(),
            bodies: Vec::new(),
            window_uses: src.contains("Windows::").then(Vec::new),
            wheel_focus: ["wheel", "MouseWheel", "trackpad"].iter().any(|word| src.contains(word)).then(|| WheelFocus::of(tree)),
        };
        walk.visit_file(tree);
        let Walk { mut findings, silent, mut limited, ends, mut functions, shipped, bodies, window_uses, wheel_focus, .. } = walk;
        if let Some(declared) = &facts.limits {
            // A function of this file that is no test code is not the one that another file's tests have by that name.
            for (_, calls) in &mut limited {
                calls.retain(|call| !declared.declares(call) || bodies.iter().any(|(name, _)| name == call));
            }
        }
        findings.extend(window_uses.iter().flat_map(|uses| window_os::check(uses)));
        findings.extend(wheel_focus.into_iter().flat_map(WheelFocus::findings));
        findings.extend(random_seed::check(src, tree, test > 0));
        // The walk takes no function for a test that only a `cfg_attr` makes one.
        functions.extend(unrun_functions);
        if src.contains("include_") {
            // A comparison of the file is reported once, as a whole.
            let mut included = fixture_text::check(tree, path, file.declared, test > 0, converts);
            included.retain(|(file, include)| {
                let named = format!("`{file}`");
                let compares = |f: &Finding| f.rule == COMMITTED_TEXT && (f.line..=f.end_line).contains(&include.line) && f.message.contains(&named);
                !findings.iter().any(compares)
            });
            findings.extend(included.into_iter().map(|(_, finding)| finding));
        }
        let markers = FORMS.each_ref().map(|form| markers(form, src, &lines));
        let gated = if src.contains("feature") { feature_off::gated(tree, file.ships) } else { Vec::new() };
        Self { path: path.to_owned(), findings, silent, limited, ends, markers, functions, shipped, bodies, freebsd, gated }
    }

    /// The scan with the findings and the markers of `rule` alone.
    fn only(mut self, rule: &str) -> Self {
        self.findings.retain(|finding| finding.rule == rule);
        self.silent.clear();
        self.markers.iter_mut().zip(RULES).filter(|(_, other)| *other != rule).for_each(|(markers, _)| markers.clear());
        self
    }

    /// The findings after the markers, when `asserting` names the helpers that assert.
    fn finish(self, asserting: &Asserting) -> Vec<Finding> {
        let silent = self.silent.into_iter().filter(|(_, calls)| !calls.iter().any(|call| asserting.covers(&self.path, call)));
        let mut findings: Vec<Finding> = self.findings.into_iter().chain(silent.map(|(finding, _)| finding)).collect();
        findings.sort_by_key(|f| (f.line, f.column, f.rule));
        findings.dedup_by_key(|f| (f.line, f.column, f.rule));
        let mut out = Vec::new();
        for ((form, rule), markers) in FORMS.iter().zip(RULES).zip(&self.markers) {
            let of_rule = findings.iter().filter(|f| f.rule == rule).cloned().collect();
            let shipped = SHIPPED.iter().zip(&self.shipped).find(|(shipped, _)| **shipped == rule);
            let functions = match shipped {
                Some((_, shipped)) => shipped.functions.as_slice(),
                None if matches!(rule, LOGGED_CREDENTIAL | PROCESS_TEXT | ROOT_UNCHECKED) => &[],
                None => self.functions.as_slice(),
            };
            out.extend(apply_markers(form, markers, of_rule, functions));
        }
        out.sort_by_key(|f| (f.line, f.column));
        out
    }
}

/// The findings of the rules that read only the text and the code of a file that ships.
fn shipped_code_rules(src: &str, tree: &syn::File) -> Vec<Finding> {
    let mut findings = Vec::new();
    if process_text::applies(src) {
        findings.extend(process_text::check(tree));
    }
    if connect_wait::applies(src) {
        findings.extend(connect_wait::check(tree));
    }
    if png_palette::applies(src) {
        findings.extend(png_palette::check(tree));
    }
    if decoder_panic::applies(src) {
        findings.extend(decoder_panic::check(tree));
    }
    if area_sum::applies(src) {
        findings.extend(area_sum::check(tree));
    }
    findings
}

// --- what a file declares ---

/// Facts of a whole file that the rules of one function need.
struct FileFacts {
    /// Struct fields whose type is a temporary folder of the `tempfile` crate.
    temp_fields: HashSet<String>,
    /// The names that the file's imports give `tempfile::TempDir` and `tempfile::tempdir`.
    from_tempfile: HashSet<String>,
    /// The names that the file's imports give `std::thread::sleep` and `std::thread`.
    sleeps: HashSet<String>,
    threads: HashSet<String>,
    /// Where the calls start whose result gets `.jobs(..)`, on the call itself or on the local it is bound to.
    with_jobs: HashSet<(usize, usize)>,
    /// The functions whose every call in the file is one of `with_jobs`.
    sets_jobs: HashSet<String>,
    /// The functions with type parameters and an empty body, such as `fn send<T: Send>() {}`: a call checks its type
    /// when it compiles.
    type_checks: HashSet<String>,
    /// The functions that run in a test of this file that settles or idles a fixture and reads the textures it paints.
    picture_tests: HashSet<String>,
    /// The functions that count an access tree's nodes by name; `None` when the file can break neither
    /// `test/name-count` nor `test/visible-center`.
    ui_rules: Option<HashSet<String>>,
    /// `None` when the file cannot break `atomic/unflushed`.
    atomic_writes: Option<AtomicWrites>,
    /// The durations and the parameters for limits that the file declares; `None` when it names no `Duration`.
    limits: Option<short_limit::Declared>,
    /// The variables that the file gives a child process.
    given: HashSet<String>,
    /// What the file imports, as `module::name`, by the name that it has in the file.
    imported: HashMap<String, String>,
}

impl FileFacts {
    /// `pictures` tells whether the file names `texture_id` at all.
    fn of(tree: &syn::File, pictures: bool) -> Self {
        #[derive(Default)]
        struct Collect<'t> {
            pictures: bool,
            fields: Vec<(String, &'t Type)>,
            from_tempfile: HashSet<String>,
            sleeps: HashSet<String>,
            threads: HashSet<String>,
            imported: HashMap<String, String>,
            type_checks: HashSet<String>,
            /// Every function by name, with the identifiers of its body and whether it is a test.
            functions: Vec<(String, HashSet<String>, bool)>,
            calls: Vec<Call>,
        }
        impl<'ast> Visit<'ast> for Collect<'ast> {
            fn visit_field(&mut self, field: &'ast syn::Field) {
                if let Some(name) = &field.ident {
                    self.fields.push((name.to_string(), &field.ty));
                }
            }
            fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
                for (parent, name, local) in imports(&item.tree, "") {
                    self.imported.insert(local.clone(), format!("{parent}::{name}"));
                    match (parent.as_str(), name.as_str()) {
                        ("thread", "sleep") => _ = self.sleeps.insert(local),
                        ("thread", "*") => _ = self.sleeps.insert("sleep".to_owned()),
                        ("std", "thread") | ("thread", "self") => _ = self.threads.insert(local),
                        ("tempfile", "TempDir" | "tempdir") => _ = self.from_tempfile.insert(local),
                        ("tempfile", "*") => self.from_tempfile.extend(["TempDir".to_owned(), "tempdir".to_owned()]),
                        _ => {}
                    }
                }
            }
            fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
                if f.block.stmts.is_empty() && f.sig.generics.type_params().next().is_some() {
                    self.type_checks.insert(f.sig.ident.to_string());
                }
                if self.pictures {
                    self.calls.extend(calls(&f.block));
                    self.functions.push((f.sig.ident.to_string(), Words::of(f.block.to_token_stream()).idents, is_test_fn(&f.attrs)));
                }
                visit::visit_item_fn(self, f);
            }
        }
        let mut collect = Collect { pictures, ..Collect::default() };
        collect.visit_file(tree);
        let (mut with_jobs, mut sets_jobs, mut without) = (HashSet::new(), HashSet::new(), HashSet::new());
        for (name, start, jobs) in collect.calls {
            if jobs {
                with_jobs.insert(start);
                sets_jobs.insert(name);
            } else {
                without.insert(name);
            }
        }
        sets_jobs.retain(|name| !without.contains(name));
        let temp_fields = collect.fields.iter().filter(|(_, ty)| is_temp_type(ty, &collect.from_tempfile)).map(|(name, _)| name.clone()).collect();
        Self {
            picture_tests: picture_tests(&collect.functions),
            temp_fields,
            from_tempfile: collect.from_tempfile,
            sleeps: collect.sleeps,
            threads: collect.threads,
            type_checks: collect.type_checks,
            with_jobs,
            sets_jobs,
            ui_rules: None,
            atomic_writes: None,
            limits: None,
            given: HashSet::new(),
            imported: collect.imported,
        }
    }
}

/// What a `use` tree after the path segment `parent` imports: the segment before each name, the name (`*` for a glob)
/// and the name it gets in the file.
fn imports(tree: &UseTree, parent: &str) -> Vec<(String, String, String)> {
    let import = |name: String, local: String| vec![(parent.to_owned(), name, local)];
    match tree {
        UseTree::Path(p) => imports(&p.tree, &p.ident.to_string()),
        UseTree::Group(g) => g.items.iter().flat_map(|tree| imports(tree, parent)).collect(),
        UseTree::Name(n) => import(n.ident.to_string(), n.ident.to_string()),
        UseTree::Rename(r) => import(r.ident.to_string(), r.rename.to_string()),
        UseTree::Glob(_) => import("*".to_owned(), "*".to_owned()),
    }
}

/// A call's function, where it starts, and whether its result gets `.jobs(..)`.
type Call = (String, (usize, usize), bool);

/// The calls in a function's body, without those of nested functions.
fn calls(block: &Block) -> Vec<Call> {
    /// Where each local is bound and where a `.jobs(..)` is called on it, by the position after the `let` and of the use.
    #[derive(Default)]
    struct Locals {
        bound: Vec<(String, (usize, usize))>,
        jobs: Vec<(String, (usize, usize))>,
        /// Where a `.build()` is called on it without `.jobs(..)` in the same chain.
        plain: Vec<(String, (usize, usize))>,
        /// The chains already read from their outermost call.
        seen: HashSet<(usize, usize)>,
        /// The chains whose result is assigned to the local they start from.
        reassigned: HashSet<(usize, usize)>,
    }
    impl Locals {
        /// Whether the local that the `let` ending at `end` binds gets jobs before another `let` takes its name, and
        /// before any chain builds it without them.
        fn get_jobs(&self, name: &str, end: (usize, usize)) -> bool {
            let next = self.bound.iter().filter(|(other, at)| other == name && *at > end).map(|(_, at)| *at).min();
            let used =
                |uses: &[(String, (usize, usize))]| uses.iter().any(|(other, at)| other == name && *at > end && next.is_none_or(|next| *at < next));
            used(&self.jobs) && !used(&self.plain)
        }
    }
    impl<'ast> Visit<'ast> for Locals {
        fn visit_item(&mut self, _: &'ast Item) {}
        fn visit_local(&mut self, local: &'ast syn::Local) {
            if let Some(name) = bound_name(&local.pat) {
                self.bound.push((name, end_of(local.span())));
            }
            visit::visit_local(self, local);
        }
        fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
            if let (Expr::Path(to), Expr::Path(from)) = (&*e.left, chain_root(&e.right))
                && to.path.get_ident() == from.path.get_ident()
            {
                let start = from.span().start();
                self.reassigned.insert((start.line, start.column));
            }
            visit::visit_expr_assign(self, e);
        }
        fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
            if let Expr::Path(p) = chain_root(&e.receiver)
                && let Some(name) = p.path.get_ident()
            {
                let start = (name.span().start().line, name.span().start().column);
                if self.seen.insert(start) {
                    let methods = chain_methods(e);
                    let has = |name: &str| methods.iter().any(|method| method == name);
                    // `builder = builder.jobs(..)` sets the jobs of every later use.
                    let set = self.jobs.iter().any(|(other, at)| name == other && self.reassigned.contains(at));
                    if has("jobs") {
                        self.jobs.push((name.to_string(), start));
                    } else if has("build") && !set {
                        self.plain.push((name.to_string(), start));
                    }
                }
            }
            visit::visit_expr_method_call(self, e);
        }
        fn visit_macro(&mut self, mac: &'ast Macro) {
            macro_args(mac).iter().for_each(|arg| Locals::visit_expr(self, arg));
        }
    }
    struct Calls {
        locals: Locals,
        seen: HashSet<(usize, usize)>,
        calls: Vec<Call>,
    }
    impl Calls {
        fn add(&mut self, expr: &Expr, jobs: bool) {
            let Expr::Call(call) = chain_root(expr) else { return };
            let Expr::Path(path) = &*call.func else { return };
            let start = call.span().start();
            if let Some(name) = path.path.segments.last()
                && self.seen.insert((start.line, start.column))
            {
                self.calls.push((name.ident.to_string(), (start.line, start.column), jobs || chain_has_jobs(expr)));
            }
        }
    }
    impl<'ast> Visit<'ast> for Calls {
        fn visit_item(&mut self, _: &'ast Item) {}
        fn visit_local(&mut self, local: &'ast syn::Local) {
            if let (Some(name), Some(init)) = (bound_name(&local.pat), &local.init) {
                self.add(&init.expr, self.locals.get_jobs(&name, end_of(local.span())));
            }
            visit::visit_local(self, local);
        }
        // The outermost expression of a chain comes first, and `seen` skips its inner ones.
        fn visit_expr(&mut self, expr: &'ast Expr) {
            self.add(expr, false);
            visit::visit_expr(self, expr);
        }
        fn visit_macro(&mut self, mac: &'ast Macro) {
            macro_args(mac).iter().for_each(|arg| Calls::visit_expr(self, arg));
        }
    }
    let mut locals = Locals::default();
    locals.visit_block(block);
    let mut found = Calls { locals, seen: HashSet::new(), calls: Vec::new() };
    found.visit_block(block);
    found.calls
}

fn end_of(span: Span) -> (usize, usize) {
    let end = span.end();
    (end.line, end.column)
}

/// What a chain of method calls starts from.
fn chain_root(mut expr: &Expr) -> &Expr {
    while let Expr::MethodCall(m) = expr {
        expr = &m.receiver;
    }
    expr
}

/// The methods of a chain, from its last call.
fn chain_methods(mut e: &ExprMethodCall) -> Vec<String> {
    let mut methods = vec![e.method.to_string()];
    while let Expr::MethodCall(m) = &*e.receiver {
        methods.push(m.method.to_string());
        e = m;
    }
    methods
}

/// Whether a chain drops a CR at the end of a text: with all white space, or by name as in
/// `trim_end_matches(['\r', '\n'])`.
fn chain_trims(expr: &Expr) -> bool {
    let mut at = peel(expr);
    while let Expr::MethodCall(m) = at {
        let method = m.method.to_string();
        if method == "trim" || method == "trim_end" || (method.starts_with("trim") && m.args.to_token_stream().to_string().contains("\\r")) {
            return true;
        }
        at = &m.receiver;
    }
    false
}

fn chain_has_jobs(mut expr: &Expr) -> bool {
    while let Expr::MethodCall(m) = expr {
        if m.method == "jobs" {
            return true;
        }
        expr = &m.receiver;
    }
    false
}

/// The arguments of a macro that takes expressions, such as `assert_eq!`.
fn macro_args(mac: &Macro) -> Vec<Expr> {
    mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated).map(|args| args.into_iter().collect()).unwrap_or_default()
}

/// The expressions a macro evaluates.
fn evaluated_macro_args(mac: &Macro) -> Vec<Expr> {
    let Some(name) = mac.path.segments.last().map(|name| &name.ident) else { return Vec::new() };
    if is_quoting(name) {
        return Vec::new();
    }
    // `vec![value; count]`
    let repeated = mac.parse_body_with(|input: syn::parse::ParseStream| {
        let value: Expr = input.parse()?;
        input.parse::<Token![;]>()?;
        Ok(vec![value, input.parse()?])
    });
    repeated.unwrap_or_else(|_| if name == "matches" { mac.parse_body_with(matched).unwrap_or_default() } else { macro_args(mac) })
}

/// The expressions in the arguments of `matches!(value, pattern if guard)`.
fn matched(input: syn::parse::ParseStream) -> syn::Result<Vec<Expr>> {
    let mut args = vec![input.parse()?];
    input.parse::<Token![,]>()?;
    Pat::parse_multi_with_leading_vert(input)?;
    if input.parse::<Option<Token![if]>>()?.is_some() {
        args.push(input.parse()?);
    }
    input.parse::<Option<Token![,]>>()?;
    Ok(args)
}

/// The names of the functions that a test uses, for each test that settles or idles a fixture and reads
/// `texture_id`, itself or through the file's functions.
fn picture_tests(functions: &[(String, HashSet<String>, bool)]) -> HashSet<String> {
    let mut by_name: HashMap<&str, Vec<&HashSet<String>>> = HashMap::new();
    for (name, idents, _) in functions {
        by_name.entry(name).or_default().push(idents);
    }
    let reads = |idents: &HashSet<String>| idents.contains("texture_id");
    let stops = |idents: &HashSet<String>| idents.contains("settle") || idents.contains("idle");
    let mut out = HashSet::new();
    if !functions.iter().any(|(_, idents, _)| reads(idents)) {
        return out;
    }
    for (name, idents, _) in functions.iter().filter(|(_, _, test)| *test) {
        let mut used = HashSet::from([name.as_str()]);
        let (mut read, mut stopped) = (reads(idents), stops(idents));
        let mut pending = vec![idents];
        while let Some(idents) = pending.pop() {
            for ident in idents {
                let Some((&callee, bodies)) = by_name.get_key_value(ident.as_str()) else { continue };
                if used.insert(callee) {
                    for body in bodies {
                        read |= reads(body);
                        stopped |= stops(body);
                        pending.push(body);
                    }
                }
            }
        }
        if read && stopped {
            out.extend(used.into_iter().map(str::to_owned));
        }
    }
    out
}

fn is_temp_type(ty: &Type, imported: &HashSet<String>) -> bool {
    match ty {
        Type::Path(p) => is_tempfile(&p.path, imported),
        Type::Reference(r) => is_temp_type(&r.elem, imported),
        _ => false,
    }
}

/// Whether a path names `TempDir` or `tempdir` of the `tempfile` crate, which keeps the path as the system gives it.
/// craft-testkit's `TempDir` is canonical. `imported` holds the names that the file's imports give the two.
fn is_tempfile(path: &syn::Path, imported: &HashSet<String>) -> bool {
    let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    match names.as_slice() {
        [krate, name, ..] if krate == "tempfile" => name == "TempDir" || name == "tempdir",
        [name, ..] => imported.contains(name),
        [] => false,
    }
}

/// The identifiers and string literals of a token stream, also inside macros.
#[derive(Default)]
struct Words {
    idents: HashSet<String>,
    strings: Vec<String>,
}

impl Words {
    fn of(tokens: TokenStream) -> Self {
        let mut words = Self::default();
        words.add(tokens);
        words
    }

    fn add(&mut self, tokens: TokenStream) {
        for tree in tokens {
            match tree {
                TokenTree::Ident(i) => {
                    self.idents.insert(i.to_string());
                }
                TokenTree::Literal(l) => {
                    if let Lit::Str(s) = Lit::new(l) {
                        self.strings.push(s.value());
                    }
                }
                TokenTree::Group(g) => self.add(g.stream()),
                TokenTree::Punct(_) => {}
            }
        }
    }

    fn has(&self, ident: &str) -> bool {
        self.idents.contains(ident)
    }

    /// Whether the code names a system: `target_os = ..`, `Os::Mac`, `os_of`, `on_windows`.
    fn names_a_system(&self) -> bool {
        self.idents.iter().any(|ident| {
            ident.split('_').any(|word| matches!(word.to_ascii_lowercase().as_str(), "os" | "mac" | "macos" | "windows" | "linux" | "platform"))
        })
    }
}

// --- which functions assert ---

/// The functions and macros of test code that assert, by name: those of each crate, and those of the test kits that
/// every crate uses.
struct Asserting {
    crates: BTreeMap<PathBuf, Helpers>,
    kits: Helpers,
}

/// The functions and macros of a crate's test code, or of the test kits.
#[derive(Default)]
struct Helpers {
    /// Whether the one that a file defines under a name asserts. A file's own definition comes before another file's.
    files: HashMap<(PathBuf, String), bool>,
    /// The names that assert in some file.
    names: BTreeSet<String>,
}

/// What a function or macro does itself. A free function or a macro goes by its name, an associated function by
/// `Type::name` and a method by `.name`, so `Dir::new` in a test kit says nothing about another type's `new`. A call
/// through a module, such as `kit::same(..)`, is `::same`.
#[derive(Clone, Default)]
struct Body {
    asserts: bool,
    calls: HashSet<String>,
    /// What `test/silent-skip` reads of it.
    skips: silent_skip::Facts,
}

impl Asserting {
    fn of<'a>(files: impl Iterator<Item = (&'a Path, Vec<(String, Body)>)>) -> Self {
        let mut crates: BTreeMap<PathBuf, Vec<_>> = BTreeMap::new();
        let mut kits = Vec::new();
        for (path, bodies) in files {
            let group = if is_kit(path) { &mut kits } else { crates.entry(crate_of(path)).or_default() };
            group.extend(bodies.into_iter().map(|(name, body)| (path.to_owned(), name, body)));
        }
        let kits = Helpers::of(&kits, &BTreeSet::new());
        let crates = crates.into_iter().map(|(name, bodies)| (name, Helpers::of(&bodies, &kits.names))).collect();
        Self { crates, kits }
    }

    /// Whether the function or macro that the file at `path` calls by `name` asserts.
    fn covers(&self, path: &Path, name: &str) -> bool {
        let helpers = if is_kit(path) { Some(&self.kits) } else { self.crates.get(&crate_of(path)) };
        // The files hold no name that starts with `::`, so a qualified call looks at every file.
        let own = helpers.and_then(|helpers| helpers.files.get(&(path.to_owned(), name.to_owned())));
        let name = name.strip_prefix("::").unwrap_or(name);
        own.copied().unwrap_or_else(|| self.kits.names.contains(name) || helpers.is_some_and(|helpers| helpers.names.contains(name)))
    }
}

impl Helpers {
    /// Those of `bodies`, each with its file and name, that assert or call one that does, in `bodies` or in `known`.
    fn of(bodies: &[(PathBuf, String, Body)], known: &BTreeSet<String>) -> Self {
        let mut in_file: HashMap<(&Path, &str), Vec<usize>> = HashMap::new();
        let mut in_crate: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, (path, name, _)) in bodies.iter().enumerate() {
            in_file.entry((path, name)).or_default().push(i);
            in_crate.entry(name).or_default().push(i);
        }
        let mut callers = vec![Vec::new(); bodies.len()];
        let mut pending = Vec::new();
        for (i, (path, _, body)) in bodies.iter().enumerate() {
            let mut asserts = body.asserts;
            for call in &body.calls {
                let (call, own) = match call.strip_prefix("::") {
                    Some(name) => (name, None),
                    None => (call.as_str(), in_file.get(&(path.as_path(), call.as_str()))),
                };
                asserts |= own.is_none() && known.contains(call);
                for &callee in own.or_else(|| in_crate.get(call)).into_iter().flatten() {
                    callers[callee].push(i);
                }
            }
            if asserts {
                pending.push(i);
            }
        }
        let mut asserts = vec![false; bodies.len()];
        while let Some(i) = pending.pop() {
            if !std::mem::replace(&mut asserts[i], true) {
                pending.extend(&callers[i]);
            }
        }
        let mut helpers = Self::default();
        for ((path, name, _), asserts) in bodies.iter().zip(asserts) {
            *helpers.files.entry((path.clone(), name.clone())).or_default() |= asserts;
            if asserts {
                helpers.names.insert(name.clone());
            }
        }
        helpers
    }
}

/// Whether the file at `path` belongs to a test kit: a crate whose name ends in `testkit` or `test-kit`, or a `testing`
/// folder or module below `src/`.
fn is_kit(path: &Path) -> bool {
    path.components().nth(1).and_then(|c| c.as_os_str().to_str()).is_some_and(|name| name.ends_with("testkit") || name.ends_with("test-kit"))
        || crate::is_testing_module(path)
        || path.file_name().is_some_and(|name| name == "testing.rs")
}

/// The first two components of a path from the workspace root: `crates/<name>`.
fn crate_of(path: &Path) -> PathBuf {
    path.components().take(2).collect()
}

impl Body {
    /// Notes a use of `name`, after the path segment `owner` if there is one.
    fn name(&mut self, owner: Option<&str>, name: &str) {
        self.asserts |= is_assertion(name);
        self.calls.insert(match owner {
            None | Some("self" | "super" | "crate") => name.to_owned(),
            Some(owner) if owner.starts_with(char::is_uppercase) => format!("{owner}::{name}"),
            // Another module's or crate's function, which the file's own one of that name is not.
            Some(_) => format!("::{name}"),
        });
    }

    fn method(&mut self, name: &str) {
        self.asserts |= is_assertion(name);
        self.calls.insert(format!(".{name}"));
    }

    /// Reads the names in a macro's arguments.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut last = None;
        let mut joined = String::new();
        for tree in tokens {
            match tree {
                TokenTree::Ident(ident) => {
                    let name = ident.to_string();
                    match joined.as_str() {
                        "." => self.method(&name),
                        "::" => self.name(last.as_deref(), &name),
                        _ => self.name(None, &name),
                    }
                    last = Some(name);
                    joined.clear();
                }
                TokenTree::Punct(p) => {
                    self.asserts |= p.as_char() == '?';
                    joined.push(p.as_char());
                }
                TokenTree::Literal(_) => joined.clear(),
                TokenTree::Group(g) => {
                    self.tokens(g.stream());
                    joined.clear();
                }
            }
        }
    }

    /// Writes the calls to `Self::name` as calls to `owner::name`.
    fn resolve_self(&mut self, owner: &str) {
        self.calls = self.calls.drain().map(|call| call.strip_prefix("Self::").map(|name| format!("{owner}::{name}")).unwrap_or(call)).collect();
    }
}

impl<'ast> Visit<'ast> for Body {
    // A nested function counts only through a call; the walk over the file reads its body.
    fn visit_item_fn(&mut self, _: &'ast syn::ItemFn) {}
    fn visit_impl_item_fn(&mut self, _: &'ast syn::ImplItemFn) {}
    // `let _ = helper;` names a function and calls nothing. Anywhere else, whatever takes a function can call it.
    fn visit_local(&mut self, local: &'ast syn::Local) {
        let named = matches!(&local.init, Some(init) if matches!(&*init.expr, Expr::Path(_)));
        if !(named && matches!(local.pat, Pat::Wild(_))) {
            visit::visit_local(self, local);
        }
    }
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let mut names = path.segments.iter().rev().map(|segment| segment.ident.to_string());
        if let Some(last) = names.next() {
            self.name(names.next().as_deref(), &last);
        }
        visit::visit_path(self, path);
    }
    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        self.method(&e.method.to_string());
        visit::visit_expr_method_call(self, e);
    }
    // `?` fails the test like an `unwrap`.
    fn visit_expr_try(&mut self, e: &'ast syn::ExprTry) {
        self.asserts = true;
        visit::visit_expr_try(self, e);
    }
    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.visit_path(&mac.path);
        self.tokens(mac.tokens.clone());
    }
}

/// Whether a macro, method or function of this name fails the test on a wrong result.
fn is_assertion(name: &str) -> bool {
    const NAMES: [&str; 9] = ["panic", "unreachable", "todo", "unimplemented", "unwrap", "unwrap_err", "fail", "exit", "abort"];
    NAMES.contains(&name) || name.split('_').any(|word| matches!(word, "assert" | "ensure" | "expect"))
}

// --- the walk ---

struct Walk<'a> {
    cx: &'a Cx<'a>,
    facts: &'a FileFacts,
    /// Test contexts around the current node; 0 outside test code.
    test: usize,
    /// Whether the trait around the current node is only for tests.
    test_trait: bool,
    /// Items around the current node that a `cfg` limits to some systems.
    system: usize,
    /// The type whose `impl` block the current node is directly in.
    owner: Option<String>,
    /// Whether the function around the current node has `#[should_panic]`.
    must_panic: bool,
    findings: Vec<Finding>,
    silent: Vec<(Finding, HashSet<String>)>,
    limited: Vec<(Finding, HashSet<String>)>,
    ends: Vec<silent_skip::End>,
    functions: Vec<FunctionLines>,
    /// What each rule of [`SHIPPED`] found, and in which functions.
    shipped: [ShippedFunctions; SHIPPED.len()],
    bodies: Vec<(String, Body)>,
    /// What each function does with windows; `None` when the file cannot break `test/window-os`.
    window_uses: Option<Vec<window_os::WindowUse>>,
    /// What the file's tests do with the wheel; `None` when the file names none.
    wheel_focus: Option<WheelFocus>,
}

impl<'ast> Visit<'ast> for Walk<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Mod(i) => i.attrs.as_slice(),
            Item::Impl(i) => &i.attrs,
            Item::Macro(i) => &i.attrs,
            Item::Const(i) => &i.attrs,
            Item::Static(i) => &i.attrs,
            _ => &[],
        };
        let (test, system) = (usize::from(is_test_code(attrs)), usize::from(attrs.iter().any(cfg_names_a_system)));
        self.test += test;
        self.system += system;
        let owner = match item {
            Item::Impl(i) => type_name(&i.self_ty),
            _ => None,
        };
        let outer = std::mem::replace(&mut self.owner, owner);
        visit::visit_item(self, item);
        self.owner = outer;
        self.test -= test;
        self.system -= system;
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.shipped_function(&f.attrs, &f.vis, &f.sig, f.span());
        self.function(&f.attrs, &f.vis, &f.sig, f.span(), &f.block);
        let test = usize::from(is_test_code(&f.attrs));
        let outer = std::mem::replace(&mut self.must_panic, must_panic(&f.attrs));
        self.test += test;
        visit::visit_item_fn(self, f);
        self.test -= test;
        self.must_panic = outer;
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        self.shipped_function(&f.attrs, &f.vis, &f.sig, f.span());
        self.function(&f.attrs, &f.vis, &f.sig, f.span(), &f.block);
        let test = usize::from(is_test_code(&f.attrs));
        let outer = std::mem::replace(&mut self.must_panic, must_panic(&f.attrs));
        self.test += test;
        visit::visit_impl_item_fn(self, f);
        self.test -= test;
        self.must_panic = outer;
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        let outer = self.test_trait;
        self.test_trait |= is_test_code(&item.attrs);
        visit::visit_item_trait(self, item);
        self.test_trait = outer;
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        self.shipped_function(&f.attrs, &Visibility::Inherited, &f.sig, f.span());
        // The rules for tests do not read the default methods of a trait.
        if let Some(block) = f.default.as_ref().filter(|_| self.test == 0 && !self.test_trait) {
            self.function(&f.attrs, &Visibility::Inherited, &f.sig, f.span(), block);
        }
        let test = usize::from(is_test_code(&f.attrs));
        self.test += test;
        visit::visit_trait_item_fn(self, f);
        self.test -= test;
    }

    fn visit_item_macro(&mut self, m: &'ast syn::ItemMacro) {
        if let Some(name) = &m.ident {
            let mut body = Body::default();
            body.tokens(m.mac.tokens.clone());
            body.skips = silent_skip::Facts::of_macro(m.mac.tokens.clone());
            self.bodies.push((name.to_string(), body));
        } else if properties::is_proptest(&m.mac) {
            self.properties(m.mac.tokens.clone());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if properties::is_proptest(mac)
            && let Some((parameters, block)) = properties::closure(mac.tokens.clone())
        {
            self.property(&parameters, &block, self.must_panic);
        }
    }
}

/// The last segment of a type's path.
fn type_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        Type::Reference(r) => type_name(&r.elem),
        _ => None,
    }
}

/// Whether an attribute is a `cfg` that names a system, such as `#[cfg(not(target_os = "macos"))]`.
fn cfg_names_a_system(attr: &Attribute) -> bool {
    attr.path().is_ident("cfg") && Words::of(attr.meta.to_token_stream()).names_a_system()
}

/// `#[test]` and the attributes [`is_test_harness`] lists, and `#[trial]`, the test attribute of the UI test kit.
fn is_test_fn(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| is_test_harness(a) || a.path().segments.last().is_some_and(|s| s.ident == "trial"))
}

/// Whether the attributes make code test code or test support.
fn for_tests(attrs: &[Attribute]) -> bool {
    is_test_fn(attrs) || attrs.iter().any(is_test_support_attr)
}

/// Whether a test with these attributes passes only when it panics.
fn must_panic(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("should_panic"))
}

/// Whether the attributes of an item or a function make it, and what is inside it, test code.
fn is_test_code(attrs: &[Attribute]) -> bool {
    is_test_fn(attrs) || attrs.iter().any(is_test_attr)
}

impl Walk<'_> {
    /// Notes the lines of a function for each rule of [`SHIPPED`] with a finding in it.
    fn shipped_function(&mut self, attrs: &[Attribute], vis: &Visibility, sig: &Signature, span: Span) {
        for shipped in &mut self.shipped {
            if shipped.lines.range(span.start().line..=span.end().line).next().is_some() {
                shipped.functions.push(function_lines(attrs, vis, sig, span));
            }
        }
    }

    /// Reads the functions of a `proptest!`.
    fn properties(&mut self, body: TokenStream) {
        for property in properties::parts(body).into_iter().filter_map(|part| part.property) {
            self.functions.push(property.lines);
            if let Some(block) = &property.block {
                self.property(&property.parameters, block, property.must_panic);
            }
        }
    }

    /// Reads the body of one property, which is a test, and the functions in it. One that `must_panic` fails when it returns
    /// early.
    fn property(&mut self, parameters: &[Pat], block: &Block, must_panic: bool) {
        self.findings.extend(outcomes::check(block));
        let mut body = Body::default();
        body.visit_block(block);
        let (_, ends) = silent_skip::Function {
            block,
            parameters: parameters.iter().collect(),
            is_test: true,
            owner: self.owner.as_deref(),
            calls: &body.calls,
            given: &self.facts.given,
            imported: &self.facts.imported,
        }
        .read();
        if !must_panic {
            self.ends.extend(ends);
        }
        self.test += 1;
        self.visit_block(block);
        self.test -= 1;
    }

    fn function(&mut self, attrs: &[Attribute], vis: &Visibility, sig: &Signature, span: Span, block: &Block) {
        let is_test = is_test_fn(attrs);
        if self.test == 0 && !is_test_code(attrs) {
            // A function inside a method of a test trait is no more read than the method.
            if self.test_trait {
                return;
            }
            let unflushed = self.facts.atomic_writes.as_ref().map(|writes| writes.check(block)).unwrap_or_default();
            if !unflushed.is_empty() {
                self.functions.push(function_lines(attrs, vis, sig, span));
                self.findings.extend(unflushed);
            }
            return;
        }
        self.functions.push(function_lines(attrs, vis, sig, span));
        let mut rules = FunctionBody {
            cx: self.cx,
            facts: self.facts,
            is_test,
            shows_pictures: self.facts.picture_tests.contains(&sig.ident.to_string()),
            jobs_set_later: self.facts.sets_jobs.contains(&sig.ident.to_string()),
            with_jobs: self.facts.with_jobs.clone(),
            locals: HashMap::new(),
            held: HashSet::new(),
            findings: Vec::new(),
            waits: 0,
            closures: 0,
        };
        rules.visit_block(block);
        let mut findings = rules.findings;
        if findings.iter().any(|f| f.rule == CONTROL_CLICK)
            && (self.system > 0 || attrs.iter().any(cfg_names_a_system) || Words::of(block.to_token_stream()).names_a_system())
        {
            findings.retain(|f| f.rule != CONTROL_CLICK);
        }
        self.findings.extend(findings);
        if let Some(name_counters) = &self.facts.ui_rules {
            self.findings.extend(ui_rules::check(block, name_counters));
        }
        self.findings.extend(outcomes::check(block));
        if let Some(wheel_focus) = &mut self.wheel_focus {
            wheel_focus.function(sig, block);
        }
        let mut body = Body::default();
        body.visit_block(block);
        if let Some(owner) = &self.owner {
            body.resolve_self(owner);
        }
        let parameters = sig.inputs.iter().filter_map(|arg| if let syn::FnArg::Typed(input) = arg { Some(&*input.pat) } else { None }).collect();
        let (skips, ends) = silent_skip::Function {
            block,
            parameters,
            is_test,
            owner: self.owner.as_deref(),
            calls: &body.calls,
            given: &self.facts.given,
            imported: &self.facts.imported,
        }
        .read();
        body.skips = skips;
        // A test that has to panic fails when it returns early.
        if !must_panic(attrs) {
            self.ends.extend(ends);
        }
        if let Some(declared) = &self.facts.limits {
            let found = short_limit::check(attrs, sig, block, declared).into_iter();
            self.limited.extend(found.map(|finding| (finding, short_limit::calls(sig, block, &body, self.owner.as_deref()))));
        }
        if let Some(uses) = &mut self.window_uses {
            let family = |a: &Attribute| a.path().is_ident("cfg") && window_os::cfg_family(a.meta.to_token_stream());
            let system = self.system > 0 || attrs.iter().any(|a| cfg_names_a_system(a) || family(a));
            uses.push(window_os::WindowUse::of(sig, self.owner.as_deref(), is_test, system, block, &body));
        }
        // A test that panics on purpose, or that `#[ignore]` keeps from running.
        let skipped = must_panic(attrs) || attrs.iter().any(|a| a.path().is_ident("ignore"));
        if is_test && !skipped && !body.asserts && !returns_result(sig, block) {
            self.no_assertion(sig, block, &body);
        }
        let name = sig.ident.to_string();
        let Some(owner) = &self.owner else {
            self.bodies.push((name, body));
            return;
        };
        if sig.receiver().is_some() {
            self.bodies.push((format!(".{name}"), body.clone()));
        }
        self.bodies.push((format!("{owner}::{name}"), body));
    }

    fn no_assertion(&mut self, sig: &Signature, block: &Block, body: &Body) {
        // A test named for it (`hostile_input_never_panics`) checks that the code returns at all.
        let file = self.cx.path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        if checks_for_panics(&sig.ident.to_string()) || checks_for_panics(file) || only_checks_types(block, &self.facts.type_checks) {
            return;
        }
        let found = finding(
            NO_ASSERTION,
            sig.ident.span(),
            format!(
                "test `{}` asserts nothing, so a wrong result passes; assert what the code returns or changes, or say in its \
                 name that the code never panics",
                sig.ident
            ),
        );
        self.silent.push((found, body.calls.clone()));
    }
}

/// Whether a test ends in the `Result` of a call, as in `validate()`, whose error fails the test. `Ok(())` cannot.
fn returns_result(sig: &Signature, block: &Block) -> bool {
    let syn::ReturnType::Type(_, ty) = &sig.output else { return false };
    let Some(syn::Stmt::Expr(last, None)) = block.stmts.last() else { return false };
    let ok = matches!(last, Expr::Call(c) if matches!(&*c.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "Ok")));
    type_name(ty).is_some_and(|name| name == "Result") && !ok
}

/// Whether the name of a test or of its file says that its tests look for panics.
fn checks_for_panics(name: &str) -> bool {
    const WORDS: [&str; 9] = ["hostile", "panic", "panics", "panicking", "crash", "crashes", "overflow", "overflows", "overflowing"];
    name.split('_').any(|word| WORDS.contains(&word))
}

/// Whether a test runs nothing and makes the compiler check a type: it calls only `type_checks`, as in
/// `send::<TrackDecoder>()`, gives a local a type, as in `let _: fn(&Path) -> File = open;`, or names a trait's item, as
/// in `<Guard as NotSend<_>>::item`.
fn only_checks_types(block: &Block, type_checks: &HashSet<String>) -> bool {
    struct Finder<'a> {
        type_checks: &'a HashSet<String>,
        checks: bool,
        runs_code: bool,
    }
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item(&mut self, _: &'ast Item) {}
        fn visit_expr_call(&mut self, e: &'ast ExprCall) {
            let checks = matches!(&*e.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| self.type_checks.contains(&s.ident.to_string())));
            self.checks |= checks;
            self.runs_code |= !checks;
            visit::visit_expr_call(self, e);
        }
        fn visit_pat_type(&mut self, _: &'ast syn::PatType) {
            self.checks = true;
        }
        fn visit_qself(&mut self, _: &'ast syn::QSelf) {
            self.checks = true;
        }
        fn visit_expr_method_call(&mut self, _: &'ast ExprMethodCall) {
            self.runs_code = true;
        }
        fn visit_macro(&mut self, _: &'ast Macro) {
            self.runs_code = true;
        }
    }
    let mut finder = Finder { type_checks, checks: false, runs_code: false };
    finder.visit_block(block);
    finder.checks && !finder.runs_code
}

fn finding(rule: &'static str, span: Span, message: String) -> Finding {
    let (start, end) = (span.start(), span.end());
    Finding::new(rule, start.line, start.column + 1, end.line, message)
}

/// The rules that read one function's body.
struct FunctionBody<'a, 'ast> {
    cx: &'a Cx<'a>,
    facts: &'a FileFacts,
    /// Whether the function is a test, not a helper of one.
    is_test: bool,
    /// Whether the function runs in a test that reads the pictures a fixture paints.
    shows_pictures: bool,
    /// Whether every call of the function in its file sets jobs on the builder it returns.
    jobs_set_later: bool,
    /// Where the calls start whose result gets jobs in this function.
    with_jobs: HashSet<(usize, usize)>,
    /// What each local was bound to last.
    locals: HashMap<String, &'ast Expr>,
    /// The fixtures that hold Control without a modifier that keeps the click primary on macOS.
    held: HashSet<String>,
    findings: Vec<Finding>,
    /// Loops around the current node that wait for a condition.
    waits: usize,
    /// Closures around the current node.
    closures: usize,
}

impl<'ast> Visit<'ast> for FunctionBody<'_, 'ast> {
    // The walk over the file visits nested items.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        if let (Some(name), Some(init)) = (bound_name(&local.pat), &local.init) {
            self.locals.insert(name, &init.expr);
        }
    }

    // A fixture holds Control after branches when it does after any of them.
    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.visit_expr(&e.cond);
        let before = self.held.clone();
        self.visit_block(&e.then_branch);
        let then = std::mem::replace(&mut self.held, before);
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
            if matches!(&**other, Expr::Block(b) if diverges(&b.block)) {
                self.held.clear();
            }
        }
        if !diverges(&e.then_branch) {
            self.held.extend(then);
        }
    }

    fn visit_expr_match(&mut self, e: &'ast syn::ExprMatch) {
        self.visit_expr(&e.expr);
        let mut before = self.held.clone();
        let mut after = HashSet::new();
        for arm in &e.arms {
            self.held.clone_from(&before);
            if let Some((_, guard)) = &arm.guard {
                self.visit_expr(guard);
                // The next arm follows a guard that failed, or a pattern that did not match. `&&` and `||` can skip a
                // part of the guard.
                let guard = guard.to_token_stream().to_string();
                if matches!(arm.pat, Pat::Wild(_)) && !guard.contains("&&") && !guard.contains("||") {
                    before.clone_from(&self.held);
                } else {
                    before.extend(self.held.iter().cloned());
                }
            }
            self.visit_expr(&arm.body);
            let leaves = match &*arm.body {
                Expr::Block(b) => diverges(&b.block),
                body => is_jump(body),
            };
            if !leaves {
                after.extend(self.held.drain());
            }
        }
        self.held = after;
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        if let Some(name) = bound_name(&e.pat) {
            self.locals.insert(name, &e.expr);
        }
        let waits = usize::from(leaves(&e.body));
        self.waits += waits;
        visit::visit_expr_for_loop(self, e);
        self.waits -= waits;
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        let waits = usize::from(!counts(&e.cond, &stepped(&e.body)) || leaves(&e.body));
        self.waits += waits;
        visit::visit_expr_while(self, e);
        self.waits -= waits;
    }

    fn visit_expr_loop(&mut self, e: &'ast syn::ExprLoop) {
        let waits = usize::from(leaves(&e.body));
        self.waits += waits;
        visit::visit_expr_loop(self, e);
        self.waits -= waits;
    }

    fn visit_expr_closure(&mut self, e: &'ast syn::ExprClosure) {
        self.closures += 1;
        visit::visit_expr_closure(self, e);
        self.closures -= 1;
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        self.host(e);
        visit::visit_expr_call(self, e);
        let Expr::Path(path) = &*e.func else { return };
        let segments: Vec<String> = path.path.segments.iter().map(|s| s.ident.to_string()).collect();
        let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
        let Some(name) = segments.last() else { return };
        self.pointer(name, None, e.args.iter(), e.span());
        let sleeps = match segments.as_slice() {
            [.., module, "sleep"] => *module == "thread" || self.facts.threads.contains(*module),
            [name] => self.facts.sleeps.contains(*name),
            _ => false,
        };
        // A closure or a helper that sleeps usually plays a slow peer.
        if sleeps && self.is_test && self.waits == 0 && self.closures == 0 {
            self.findings.push(finding(
                SLEEP,
                e.span(),
                "a fixed sleep is too short on a busy runner and wasted time on a fast one; wait for a channel, a flag or \
                 the state itself, or drive a controllable clock"
                    .to_owned(),
            ));
        }
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, e);
        self.pointer(&e.method.to_string(), Some(&e.receiver), e.args.iter(), e.method.span());
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let name = mac.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        let Ok(args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else { return };
        let equal = match name.as_str() {
            "assert_eq" | "debug_assert_eq" | "prop_assert_eq" => args.first().zip(args.get(1)),
            "assert" | "debug_assert" | "prop_assert" => match args.first() {
                Some(Expr::Binary(b)) if matches!(b.op, BinOp::Eq(_)) => Some((&*b.left, &*b.right)),
                _ => None,
            },
            _ => None,
        };
        if let Some((left, right)) = equal {
            self.compared(left, right, mac.span());
            self.compared(right, left, mac.span());
        }
        // The arguments run too. They live only as long as this call, and so does what their own locals are bound to.
        let mut inner = FunctionBody {
            with_jobs: self.with_jobs.clone(),
            locals: self.locals.clone(),
            held: std::mem::take(&mut self.held),
            findings: Vec::new(),
            ..*self
        };
        args.iter().for_each(|arg| inner.visit_expr(arg));
        let FunctionBody { held, findings, .. } = inner;
        self.held = held;
        self.findings.extend(findings);
    }
}

/// Whether a condition only compares the clock, as in `start.elapsed() < WAIT`, or one of the `stepped` counters, as in
/// `n < 5`: a loop that it ends runs for a fixed time or count and waits for nothing.
fn counts(cond: &Expr, stepped: &HashSet<String>) -> bool {
    struct Calls {
        clock: bool,
        others: bool,
    }
    impl<'ast> Visit<'ast> for Calls {
        fn visit_expr_call(&mut self, e: &'ast ExprCall) {
            let now = matches!(&*e.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "now"));
            self.clock |= now;
            self.others |= !now;
        }
        fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
            self.clock |= e.method == "elapsed";
            self.others |= e.method != "elapsed";
        }
        fn visit_macro(&mut self, _: &'ast Macro) {
            self.others = true;
        }
    }
    let Expr::Binary(b) = cond else { return false };
    if !matches!(b.op, BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_) | BinOp::Eq(_) | BinOp::Ne(_)) {
        return false;
    }
    let mut calls = Calls { clock: false, others: false };
    calls.visit_expr(cond);
    !calls.others && (calls.clock || Words::of(cond.to_token_stream()).idents.iter().any(|name| stepped.contains(name)))
}

/// Whether a branch ends in a jump, so nothing after it runs.
fn diverges(block: &Block) -> bool {
    match block.stmts.last() {
        Some(syn::Stmt::Expr(last, _)) => is_jump(last),
        Some(syn::Stmt::Macro(m)) => is_panic(&m.mac),
        _ => false,
    }
}

fn is_jump(expr: &Expr) -> bool {
    match expr {
        Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) => true,
        Expr::Macro(m) => is_panic(&m.mac),
        _ => false,
    }
}

fn is_panic(mac: &Macro) -> bool {
    mac.path.segments.last().is_some_and(|s| s.ident == "panic" || s.ident == "unreachable")
}

/// The locals that a loop body moves by a fixed step, as in `n += 1`.
fn stepped(body: &Block) -> HashSet<String> {
    struct Steps(HashSet<String>);
    impl<'ast> Visit<'ast> for Steps {
        fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
            if matches!(e.op, BinOp::AddAssign(_) | BinOp::SubAssign(_))
                && matches!(&*e.right, Expr::Lit(_))
                && let Expr::Path(p) = &*e.left
                && let Some(name) = p.path.get_ident()
            {
                self.0.insert(name.to_string());
            }
            visit::visit_expr_binary(self, e);
        }
    }
    let mut steps = Steps(HashSet::new());
    steps.visit_block(body);
    steps.0
}

/// Whether a loop body can end its loop on a condition other than its count or the clock: a loop that waits for
/// something does, one that repeats work does not.
fn leaves(body: &Block) -> bool {
    struct Finder {
        stepped: HashSet<String>,
        /// The labels of the loops inside the body around the current node.
        inner: Vec<Option<String>>,
        leaves: bool,
    }
    impl Finder {
        fn inner_loop(&mut self, label: Option<&syn::Label>, body: &Block) {
            self.inner.push(label.map(|label| label.name.ident.to_string()));
            self.visit_block(body);
            self.inner.pop();
        }
    }
    impl<'ast> Visit<'ast> for Finder {
        fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
            self.visit_expr(&e.expr);
            self.inner_loop(e.label.as_ref(), &e.body);
        }
        fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
            self.visit_expr(&e.cond);
            self.inner_loop(e.label.as_ref(), &e.body);
        }
        fn visit_expr_loop(&mut self, e: &'ast syn::ExprLoop) {
            self.inner_loop(e.label.as_ref(), &e.body);
        }
        fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
            if !counts(&e.cond, &self.stepped) {
                visit::visit_expr_if(self, e);
            } else if let Some((_, other)) = &e.else_branch {
                self.visit_expr(other);
            }
        }
        fn visit_expr_break(&mut self, e: &'ast syn::ExprBreak) {
            self.leaves |= match &e.label {
                Some(label) => !self.inner.contains(&Some(label.ident.to_string())),
                None => self.inner.is_empty(),
            };
        }
        fn visit_expr_return(&mut self, _: &'ast syn::ExprReturn) {
            self.leaves = true;
        }
        fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}
    }
    let mut finder = Finder { stepped: stepped(body), inner: Vec::new(), leaves: false };
    finder.visit_block(body);
    finder.leaves
}

impl<'ast> FunctionBody<'_, 'ast> {
    /// Follows `hold(..)` calls on each fixture and reports a click on one while it holds Control.
    fn pointer(&mut self, name: &str, receiver: Option<&Expr>, args: impl Iterator<Item = &'ast Expr>, span: Span) {
        let subject = |expr: &Expr| match peel(chain_root(expr)) {
            root @ (Expr::Path(_) | Expr::Field(_)) => Some(root.to_token_stream().to_string()),
            _ => None,
        };
        let args: Vec<&Expr> = args.collect();
        let control = args.iter().any(|arg| self.holds_control(arg, 4));
        // A chain on a new fixture has no name, and neither has a bare `hold(..)`.
        let mut fixtures: Vec<String> = match receiver {
            Some(receiver) => vec![subject(receiver).unwrap_or_default()],
            None => args.iter().filter_map(|arg| subject(arg)).chain([String::new()]).collect(),
        };
        if name == "hold" {
            // The fixture is the first of the arguments.
            fixtures.truncate(1);
            if control {
                self.held.extend(fixtures);
            } else {
                fixtures.iter().for_each(|fixture| _ = self.held.remove(fixture));
            }
            return;
        }
        let clicks = name.split('_').any(|word| matches!(word, "click" | "clicks")) && !name.contains("secondary") && !name.contains("right");
        if clicks && (control || fixtures.iter().any(|fixture| self.held.contains(fixture))) {
            self.findings.push(finding(
                CONTROL_CLICK,
                span,
                "a Control-click is a secondary click on macOS, so this does not click there; give the fixture a fixed \
                 system, or expect what macOS does"
                    .to_owned(),
            ));
        }
    }

    /// Whether an expression names modifiers that hold Control without Alt or Command. A local stands for what it was
    /// bound to, and a list for any of its items.
    fn holds_control(&self, expr: &Expr, depth: usize) -> bool {
        let Some(depth) = depth.checked_sub(1) else { return false };
        match expr {
            Expr::Path(p) => match p.path.get_ident() {
                Some(name) => self.locals.get(&name.to_string()).is_some_and(|init| self.holds_control(init, depth)),
                None => p.path.segments.last().is_some_and(|s| s.ident == "CTRL"),
            },
            Expr::Array(a) => a.elems.iter().any(|e| self.holds_control(e, depth)),
            Expr::Reference(r) => self.holds_control(&r.expr, depth),
            Expr::Paren(p) => self.holds_control(&p.expr, depth),
            Expr::Binary(b) if matches!(b.op, BinOp::BitOr(_)) => {
                let words = Words::of(b.to_token_stream());
                words.has("CTRL") && !["ALT", "COMMAND", "MAC_CMD"].iter().any(|other| words.has(other))
            }
            Expr::Struct(s) => {
                let set = |name: &str| {
                    s.fields.iter().any(|f| {
                        matches!(&f.member, Member::Named(n) if n == name)
                            && matches!(&f.expr, Expr::Lit(l) if matches!(&l.lit, Lit::Bool(b) if b.value))
                    })
                };
                set("ctrl") && !set("alt") && !set("command") && !set("mac_cmd")
            }
            _ => false,
        }
    }

    /// Reports `Host::builder(..)` when neither this function nor every use of the builder it returns sets jobs.
    fn host(&mut self, call: &ExprCall) {
        let Expr::Path(path) = &*call.func else { return };
        let names: Vec<String> = path.path.segments.iter().map(|s| s.ident.to_string()).collect();
        let start = call.span().start();
        if !self.shows_pictures
            || self.jobs_set_later
            || self.with_jobs.contains(&(start.line, start.column))
            || !matches!(names.as_slice(), [.., ty, new] if ty.ends_with("Host") && new == "builder")
        {
            return;
        }
        self.findings.push(finding(
            THREAD_JOBS,
            call.span(),
            "this host runs its jobs on threads, so a picture can arrive after the fixture stops; add \
             `.jobs(Arc::new(InlineJobs))`"
                .to_owned(),
        ));
    }

    /// The rules about an equality assertion; called once for each order of its operands.
    fn compared(&mut self, left: &Expr, right: &Expr, span: Span) {
        if self.temp_path_text(left) && self.reported_value(right) {
            self.findings.push(finding(
                TEMP_PATH_TEXT,
                span,
                "compares a temporary folder's path as text with the path a program reports, which can be canonical \
                 (`/private/var/..` on macOS, `\\\\?\\` on Windows); canonicalize both sides and compare them as paths"
                    .to_owned(),
            ));
        }
        if let Some(path) = self.committed_file(left, 4)
            && (self.cx.converts)(&path)
            && !self.reads_converted_file(right, &mut HashSet::new())
        {
            self.findings.push(finding(
                COMMITTED_TEXT,
                span,
                format!(
                    "compares the committed file `{0}` with generated text, and a Windows checkout gives the file CRLF line \
                     endings; add `{0} text eol=lf` to .gitattributes",
                    path.to_string_lossy().replace('\\', "/")
                ),
            ));
        }
    }

    /// What a local was bound to, or the expression itself.
    fn resolve<'e>(&self, expr: &'e Expr) -> &'e Expr
    where
        'ast: 'e,
    {
        match expr {
            Expr::Path(p) => p.path.get_ident().and_then(|name| self.locals.get(&name.to_string()).copied()).unwrap_or(expr),
            _ => expr,
        }
    }

    /// Whether an expression is the text of a temporary folder's path, or of a path under one, that nothing
    /// canonicalized.
    fn temp_path_text(&self, expr: &Expr) -> bool {
        let mut at = self.resolve(peel(expr));
        loop {
            at = peel(at);
            match at {
                Expr::MethodCall(m) if matches!(m.method.to_string().as_str(), "display" | "to_string_lossy" | "to_str") => {
                    return self.temp_path(&m.receiver, 6);
                }
                Expr::MethodCall(m)
                    if matches!(
                        m.method.to_string().as_str(),
                        "to_string" | "into_owned" | "to_owned" | "unwrap" | "expect" | "as_ref" | "as_str"
                    ) =>
                {
                    at = &m.receiver;
                }
                _ => return false,
            }
        }
    }

    fn temp_path(&self, expr: &Expr, depth: usize) -> bool {
        let Some(depth) = depth.checked_sub(1) else { return false };
        match peel(expr) {
            Expr::MethodCall(m) => match m.method.to_string().as_str() {
                "path" if m.args.is_empty() => self.temp_dir(&m.receiver, depth),
                "join" | "to_path_buf" | "as_path" | "clone" | "to_owned" => self.temp_path(&m.receiver, depth),
                _ => false,
            },
            Expr::Call(c) => matches!(&*c.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "temp_dir")),
            Expr::Path(p) => p.path.get_ident().and_then(|name| self.locals.get(&name.to_string())).is_some_and(|init| self.temp_path(init, depth)),
            _ => false,
        }
    }

    fn temp_dir(&self, expr: &Expr, depth: usize) -> bool {
        let Some(depth) = depth.checked_sub(1) else { return false };
        match peel(expr) {
            Expr::Field(f) => matches!(&f.member, Member::Named(name) if self.facts.temp_fields.contains(&name.to_string())),
            Expr::Path(p) => p.path.get_ident().and_then(|name| self.locals.get(&name.to_string())).is_some_and(|init| self.temp_dir(init, depth)),
            Expr::MethodCall(m) if matches!(m.method.to_string().as_str(), "unwrap" | "expect") => self.temp_dir(&m.receiver, depth),
            Expr::Try(t) => self.temp_dir(&t.expr, depth),
            Expr::Call(c) => matches!(&*c.func, Expr::Path(p) if is_tempfile(&p.path, &self.facts.from_tempfile)),
            _ => false,
        }
    }

    /// Whether an expression reads an entry of a JSON value by name: `folders["read_folder"]`.
    fn reported_value(&self, expr: &Expr) -> bool {
        let mut at = self.resolve(peel(expr));
        loop {
            at = peel(at);
            match at {
                Expr::Index(i) => return matches!(&*i.index, Expr::Lit(l) if matches!(l.lit, Lit::Str(_))),
                Expr::MethodCall(m) => at = &m.receiver,
                _ => return false,
            }
        }
    }

    /// The path, from the workspace root, of the committed file whose whole text or bytes an expression holds.
    fn committed_file(&self, expr: &Expr, depth: usize) -> Option<PathBuf> {
        let depth = depth.checked_sub(1)?;
        match peel(expr) {
            Expr::Path(p) => self.committed_file(self.locals.get(&p.path.get_ident()?.to_string())?, depth),
            Expr::MethodCall(m)
                if matches!(
                    m.method.to_string().as_str(),
                    "unwrap" | "expect" | "unwrap_or_default" | "as_str" | "as_bytes" | "as_slice" | "to_string" | "to_owned" | "into_bytes"
                ) =>
            {
                self.committed_file(&m.receiver, depth)
            }
            Expr::Macro(m) if m.mac.path.is_ident("include_str") || m.mac.path.is_ident("include_bytes") => match m.mac.parse_body().ok()? {
                Expr::Lit(syn::ExprLit { lit: Lit::Str(path), .. }) => Some(normalize(&self.cx.path.parent()?.join(path.value()))),
                path => self.manifest_path(&path, 6),
            },
            Expr::Call(c) => {
                let Expr::Path(p) = &*c.func else { return None };
                let name = &p.path.segments.last()?.ident;
                let reads = name == "read_to_string" || (name == "read" && p.path.segments.len() > 1);
                reads.then(|| self.manifest_path(c.args.first()?, 6)).flatten()
            }
            _ => None,
        }
    }

    /// Whether an expression holds or is computed from a committed file that a checkout converts too, so both sides
    /// have the checkout's line endings. `seen` holds the locals already followed.
    fn reads_converted_file(&self, expr: &Expr, seen: &mut HashSet<String>) -> bool {
        struct Reads<'r, 'a, 'ast> {
            body: &'r FunctionBody<'a, 'ast>,
            seen: &'r mut HashSet<String>,
            converted: bool,
        }
        impl Reads<'_, '_, '_> {
            fn local(&mut self, name: String) {
                if let Some(init) = self.body.locals.get(&name)
                    && self.seen.insert(name)
                {
                    self.converted |= self.body.reads_converted_file(init, self.seen);
                }
            }
        }
        impl<'e> Visit<'e> for Reads<'_, '_, '_> {
            fn visit_expr(&mut self, expr: &'e Expr) {
                // `text.trim_end().to_owned() + "\n"` ends in LF whatever the checkout gave the file. A
                // `trim_end_matches('\n')` keeps the CR.
                if let Expr::Binary(b) = expr
                    && matches!(b.op, BinOp::Add(_))
                    && b.right.to_token_stream().to_string().contains("\\n")
                    && chain_trims(&b.left)
                {
                    return;
                }
                // `text.replace("\r\n", "\n")` and `text.lines()` no longer have the checkout's line endings.
                if let Expr::MethodCall(m) = expr
                    && (matches!(m.method.to_string().as_str(), "lines" | "split_whitespace")
                        || (m.method.to_string().starts_with("replace") && m.args.to_token_stream().to_string().contains("\\r")))
                {
                    return;
                }
                match self.body.committed_file(expr, 4) {
                    Some(path) => self.converted |= (self.body.cx.converts)(&path),
                    None => visit::visit_expr(self, expr),
                }
            }
            fn visit_expr_path(&mut self, path: &'e syn::ExprPath) {
                if let Some(name) = path.path.get_ident() {
                    self.local(name.to_string());
                }
            }
            // Which file a macro's arguments read is unknown, so it counts as a converted one.
            fn visit_macro(&mut self, mac: &'e Macro) {
                let words = Words::of(mac.tokens.clone());
                self.converted |= words.has("include_str") || words.has("include_bytes");
                words.idents.into_iter().for_each(|name| self.local(name));
            }
        }
        let mut reads = Reads { body: self, seen, converted: false };
        reads.visit_expr(expr);
        reads.converted
    }

    /// The path, from the workspace root, that an expression builds from `CARGO_MANIFEST_DIR` and literals.
    fn manifest_path(&self, expr: &Expr, depth: usize) -> Option<PathBuf> {
        let depth = depth.checked_sub(1)?;
        let crate_dir = crate_of(self.cx.path);
        match peel(expr) {
            Expr::Path(p) => self.manifest_path(self.locals.get(&p.path.get_ident()?.to_string())?, depth),
            Expr::MethodCall(m) if m.method == "join" => {
                let Expr::Lit(syn::ExprLit { lit: Lit::Str(part), .. }) = m.args.first()? else { return None };
                Some(normalize(&self.manifest_path(&m.receiver, depth)?.join(part.value())))
            }
            Expr::Call(c) if c.args.len() == 1 => self.manifest_path(c.args.first()?, depth),
            Expr::Macro(m) if m.mac.path.is_ident("env") => {
                let literal: syn::LitStr = m.mac.parse_body().ok()?;
                (literal.value() == "CARGO_MANIFEST_DIR").then_some(crate_dir)
            }
            Expr::Macro(m) if m.mac.path.is_ident("concat") => {
                let parts = m.mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated).ok()?;
                let mut parts = parts.iter();
                self.manifest_path(parts.next()?, depth)?;
                let mut rest = String::new();
                for part in parts {
                    let Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. }) = part else { return None };
                    rest.push_str(&text.value());
                }
                Some(normalize(&crate_dir.join(rest.trim_start_matches('/'))))
            }
            _ => None,
        }
    }
}

/// How many closures in locals a rule follows into one another. Each one can call the one before it twice, and the calls
/// of a deeper one are not read.
const CLOSURES_DEEP: usize = 4;

/// A local of a function: its name, and how many locals the function had declared up to it. A name that the function does
/// not declare has the number 0.
type LocalId = (String, usize);

/// The locals that the names at one place of a function stand for. Two locals of one name have different numbers, so what a
/// rule notes of one by its [`LocalId`] is never taken for the other: after a block, in a closure, or below a `let` that
/// hides the first one.
#[derive(Default)]
struct Scope {
    /// The number of the local that each name stands for.
    names: HashMap<String, usize>,
    /// How many locals the function has declared so far.
    declared: usize,
}

impl Scope {
    /// The local that `name` stands for.
    fn local(&self, name: &str) -> LocalId {
        (name.to_owned(), self.names.get(name).copied().unwrap_or_default())
    }

    /// Whether the function has a local of the name here.
    fn has(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }

    /// Declares a new local, which `name` stands for from here on.
    fn declare(&mut self, name: &str) -> LocalId {
        self.declared += 1;
        self.names.insert(name.to_owned(), self.declared);
        (name.to_owned(), self.declared)
    }
}

/// A closure in a local, which a rule reads where the function calls it.
struct LocalClosure<T> {
    closure: ExprClosure,
    /// What the names stood for where the closure was made. Those in its body stand for the same locals wherever it runs.
    names: HashMap<String, usize>,
    /// What the locals held where a `move` closure was made, since it has its own copies of them.
    copies: Option<T>,
}

impl<T: Clone> LocalClosure<T> {
    fn new(closure: &ExprClosure, scope: &Scope, locals: &T) -> Rc<Self> {
        Rc::new(Self { closure: closure.clone(), names: scope.names.clone(), copies: closure.capture.is_some().then(|| locals.clone()) })
    }
}

/// Whether a path is that of `std::mem::drop`, in each form that code writes. The function runs nothing of a closure.
fn is_drop(path: &syn::Path, std_mem: &StdMem) -> bool {
    let names: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
    match names.join("::").as_str() {
        "drop" | "std::mem::drop" | "core::mem::drop" => true,
        "mem::drop" => std_mem.is_at(path.span().start()),
        _ => false,
    }
}

/// Where `mem` is the module of the standard library in a file: an import of the block or the module around the code gives
/// it, and nothing there gives the name another module.
#[derive(Default)]
struct StdMem {
    /// The file, and then each module and each block with its code, before those in it.
    scopes: Vec<MemScope>,
    /// The place in `scopes` of the one that is read.
    current: usize,
}

/// What `mem` stands for in the code of one module or block.
struct MemScope {
    from: LineColumn,
    to: LineColumn,
    /// The place of the scope around it.
    around: Option<usize>,
    /// The code of a block also has the names around it, and that of a module does not.
    is_block: bool,
    /// What its imports and modules give the name.
    named: Vec<MemFrom>,
    /// What it takes every name of: the standard library with `use std::*`, and a module with `use super::*`. A name that
    /// `named` gives goes before these.
    globs: Vec<MemFrom>,
}

/// What an import or a module gives the name `mem`.
enum MemFrom {
    Std,
    Other,
    /// What the name stands for in the module at this place, as after `use super::mem`.
    Module(usize),
}

impl StdMem {
    fn of(tree: &syn::File) -> Self {
        let file = MemScope {
            from: LineColumn { line: 0, column: 0 },
            to: LineColumn { line: usize::MAX, column: 0 },
            around: None,
            is_block: false,
            named: Vec::new(),
            globs: Vec::new(),
        };
        let mut mem = Self::default();
        mem.scopes.push(file);
        mem.visit_file(tree);
        mem
    }

    fn is_at(&self, at: LineColumn) -> bool {
        let innermost = self.scopes.iter().rposition(|scope| scope.from <= at && at < scope.to);
        innermost.and_then(|scope| self.is_standard_in(scope)).unwrap_or(false)
    }

    /// Whether the name is the standard module in a scope. `None` where nothing gives it. A scope takes names only from
    /// those before it, so this ends.
    fn is_standard_in(&self, scope: usize) -> Option<bool> {
        let scope = self.scopes.get(scope)?;
        let given_by = |from: &MemFrom| match from {
            MemFrom::Std => Some(true),
            MemFrom::Other => Some(false),
            MemFrom::Module(module) => self.is_standard_in(*module),
        };
        if !scope.named.is_empty() {
            return Some(scope.named.iter().all(|from| given_by(from) == Some(true)));
        }
        let around = scope.around.filter(|_| scope.is_block);
        scope.globs.iter().find_map(given_by).or_else(|| self.is_standard_in(around?))
    }

    /// The module that a scope belongs to, which is the scope itself where it is one.
    fn module_of(&self, mut scope: usize) -> usize {
        while let Some(MemScope { is_block: true, around: Some(around), .. }) = self.scopes.get(scope) {
            scope = *around;
        }
        scope
    }

    /// The module around the current scope that the `self` and `super` at the start of a path lead to, and the rest of the
    /// path. `None` for a path without them, and for one that leads out of the file or to the scope itself.
    fn relative<'p>(&self, path: &'p [&'p str]) -> Option<(usize, &'p [&'p str])> {
        let mut module = self.module_of(self.current);
        let mut rest = path.strip_prefix(&["self"]).unwrap_or(path);
        while let Some(after) = rest.strip_prefix(&["super"]) {
            module = self.module_of(self.scopes.get(module)?.around?);
            rest = after;
        }
        (rest.len() < path.len() && module < self.current).then_some((module, rest))
    }

    /// Reads the code inside a module or a block with `read`.
    fn inside(&mut self, span: Span, is_block: bool, read: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.current, self.scopes.len());
        let (named, globs) = (Vec::new(), Vec::new());
        self.scopes.push(MemScope { from: span.start(), to: span.end(), around: Some(outer), is_block, named, globs });
        read(self);
        self.current = outer;
    }
}

impl<'ast> Visit<'ast> for StdMem {
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        for (path, name) in private_mode::imported(&item.tree, &[]) {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let relative = self.relative(&path);
            let Some(scope) = self.scopes.get_mut(self.current) else { return };
            match relative {
                Some((module, ["*"])) => scope.globs.push(MemFrom::Module(module)),
                None if matches!(path.as_slice(), ["std" | "core", "*"]) => scope.globs.push(MemFrom::Std),
                Some((module, ["mem"])) if name == "mem" => scope.named.push(MemFrom::Module(module)),
                _ if name != "mem" => {}
                _ if matches!(path.as_slice(), ["std" | "core", "mem"]) => scope.named.push(MemFrom::Std),
                // The module of another file, which is not read here: the name nearly always stands for the standard module.
                None if is_mem_of_parent(&path) => scope.named.push(MemFrom::Std),
                _ => scope.named.push(MemFrom::Other),
            }
        }
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if module.ident == "mem"
            && let Some(scope) = self.scopes.get_mut(self.current)
        {
            scope.named.push(MemFrom::Other);
        }
        self.inside(module.span(), false, |mem| visit::visit_item_mod(mem, module));
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.inside(block.span(), true, |mem| visit::visit_block(mem, block));
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        evaluated_macro_args(mac).iter().for_each(|arg| StdMem::visit_expr(self, arg));
    }
}

/// Whether a path is `mem` in a module around, such as `super::mem`.
fn is_mem_of_parent(path: &[&str]) -> bool {
    path.split_last()
        .is_some_and(|(name, around)| *name == "mem" && around.contains(&"super") && around.iter().all(|part| matches!(*part, "self" | "super")))
}

/// `expr` without references, dereferences, parentheses, `json!(..)` around one value, and slicing by `..`.
fn peel(mut expr: &Expr) -> &Expr {
    loop {
        expr = match expr {
            Expr::Reference(e) => &e.expr,
            Expr::Paren(e) => &e.expr,
            Expr::Group(e) => &e.expr,
            Expr::Unary(e) if matches!(e.op, syn::UnOp::Deref(_)) => &e.expr,
            _ => return expr,
        };
    }
}

// --- .gitattributes ---

/// Whether a checkout may change the line endings of the file at `path` below `root`: it is text with line breaks, and
/// no attribute fixes them.
fn may_convert(root: &Path, path: &Path) -> bool {
    !has_fixed_lines(root, path) && File::open(root.join(path)).and_then(has_text_lines).unwrap_or(false)
}

fn has_fixed_lines(root: &Path, path: &Path) -> bool {
    // Git resolves the two attributes apart: a later `text=auto` keeps an earlier `eol=lf`.
    let (mut binary, mut lf) = (false, false);
    // Git reads the `.gitattributes` of the nearest folder last, so it wins.
    let folders: Vec<&Path> = path.ancestors().skip(1).collect();
    for folder in folders.into_iter().rev() {
        let Ok(text) = std::fs::read_to_string(root.join(folder).join(".gitattributes")) else { continue };
        let below = path.strip_prefix(folder).unwrap_or(path).to_string_lossy().replace('\\', "/");
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
            // A pattern with spaces stands in quotes.
            let parts = match line.strip_prefix('"') {
                Some(quoted) => quoted.split_once('"'),
                None => line.split_once(char::is_whitespace),
            };
            let Some((pattern, attributes)) = parts else { continue };
            if !matches_pattern(pattern, &below) {
                continue;
            }
            for attribute in attributes.split_whitespace() {
                match attribute {
                    "-text" | "binary" => binary = true,
                    "text" | "!text" | "text=auto" => binary = false,
                    "eol=lf" => lf = true,
                    "eol=crlf" | "-eol" | "!eol" => lf = false,
                    _ => {}
                }
            }
        }
    }
    binary || lf
}

/// Whether a file has a line break and is text to Git, which looks for a NUL in the first 8,000 bytes. Reads no more
/// than it needs.
fn has_text_lines(file: File) -> std::io::Result<bool> {
    let mut file = BufReader::new(file);
    let mut head = Vec::new();
    file.by_ref().take(8000).read_to_end(&mut head)?;
    if head.contains(&0) {
        return Ok(false);
    }
    if head.contains(&b'\n') {
        return Ok(true);
    }
    loop {
        let part = file.fill_buf()?;
        if part.is_empty() || part.contains(&b'\n') {
            return Ok(!part.is_empty());
        }
        let read = part.len();
        file.consume(read);
    }
}

/// Whether a `.gitattributes` pattern matches a path below its folder. A pattern without a `/` matches the file name.
fn matches_pattern(pattern: &str, path: &str) -> bool {
    if pattern.trim_start_matches('/').contains('/') || pattern.starts_with('/') {
        let pattern: Vec<&str> = pattern.trim_start_matches('/').split('/').collect();
        let path: Vec<&str> = path.split('/').collect();
        return matches_folders(&pattern, &path);
    }
    matches_name(pattern.as_bytes(), path.rsplit('/').next().unwrap_or(path).as_bytes())
}

fn matches_folders(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.split_first(), path.split_first()) {
        (None, None) => true,
        (Some((&"**", [])), Some(_)) => true,
        (Some((&"**", rest)), _) => (0..=path.len()).any(|skip| matches_folders(rest, &path[skip..])),
        (Some((first, rest)), Some((name, path))) => matches_name(first.as_bytes(), name.as_bytes()) && matches_folders(rest, path),
        _ => false,
    }
}

/// Whether a byte is in the class that starts after a `[`, such as `xy]`, `a-z]` or `!0-9]`, and the pattern after the
/// class. `None` when nothing closes it.
fn matches_class(class: &[u8], byte: u8) -> Option<(bool, &[u8])> {
    let negated = matches!(class.first(), Some(b'!' | b'^'));
    let class = &class[usize::from(negated)..];
    // A `]` in the first place is a member.
    let end = class.iter().skip(1).position(|&b| b == b']')? + 1;
    let mut members = &class[..end];
    let mut found = false;
    while let Some((&low, rest)) = members.split_first() {
        members = match rest {
            [b'-', high, rest @ ..] => {
                found |= (low..=*high).contains(&byte);
                rest
            }
            _ => {
                found |= low == byte;
                rest
            }
        };
    }
    Some((found != negated, &class[end + 1..]))
}

fn matches_name(pattern: &[u8], name: &[u8]) -> bool {
    match (pattern.split_first(), name.split_first()) {
        (None, None) => true,
        (Some((b'*', rest)), _) => (0..=name.len()).any(|skip| matches_name(rest, &name[skip..])),
        (Some((b'?', rest)), Some((_, name))) => matches_name(rest, name),
        (Some((b'[', class)), Some((n, name))) => match matches_class(class, *n) {
            Some((matches, rest)) => matches && matches_name(rest, name),
            None => *n == b'[' && matches_name(class, name),
        },
        (Some((p, rest)), Some((n, name))) => p == n && matches_name(rest, name),
        _ => false,
    }
}
