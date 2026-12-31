# craft-memory

`craft-memory` reads these figures in bytes, on Linux, macOS and Windows:

- `available()`: the physical memory that a program can still take.
- `held()`: the physical memory that this process holds.
- `held_by(id)`: the physical memory that the process `id` holds, by the same measure.
- `held_beyond_available()`: the part of `held()` to add to `available()` for the memory that this
  process could have in all.
- `installed()`: the physical memory of the computer.

All return `None` on other systems, the web among them, and when the system gives no reading.

| System | `available()` | `held()` | `held_beyond_available()` |
| --- | --- | --- | --- |
| Linux | `MemAvailable` in `/proc/meminfo` | `VmRSS` in `/proc/self/status` | `RssAnon` and `RssShmem` in the same file: `MemAvailable` counts the mapped files already |
| macOS | The installed memory less the "Memory Used" of Activity Monitor | The resident size | The resident size, so the sum counts mapped files twice |
| Windows | The smaller of `ullAvailPhys` and `ullAvailPageFile` of `GlobalMemoryStatusEx` | The working set | The working set |

`available()` does not apply the limits of a cgroup or a job object. `craft-dwg` applies the
cgroup v2 limits itself. The crate does not depend on other workspace crates, so a file-format crate
can use it.
