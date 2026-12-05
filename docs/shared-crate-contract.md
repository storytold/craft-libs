# Shared crate behaviour

Read the crate documentation at the dependency revision your app pins. These are the
responsibilities that stay with the app.

- [Atomic files](../crates/atomic/README.md): choose private creation permissions for sensitive
  files. Use `write_new` for exclusive creation and account for its copy fallback, which can
  expose a file while it is still being written. Call `craft_atomic::sweep_temp_files` to remove
  orphaned staging files after an interruption.
- [Settings](../crates/settings/README.md#concurrency-contract): processes saving to the same file
  take turns through an advisory lock. Each save re-reads the file and merges its changes by key
  path according to `Settings::merge_rule`. A timeout or failure to open the lock logs a warning
  and the save proceeds. The app coordinates changes spanning different files and uses the load
  report to explain recovery or read-only status.
- [Platform source guards](../crates/testkit/README.md): source matches give file locations for
  known regressions. The app still verifies behaviour at runtime, such as whether Quit prompts
  before closing with unsaved changes or whether a shader compiles on supported devices.
