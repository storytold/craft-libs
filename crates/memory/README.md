# craft-memory

`craft-memory` reads two figures in bytes, on Linux, macOS and Windows:

- `available()`: the physical memory that a program can still take.
- `held()`: the physical memory that this process holds.

Both return `None` on other systems, the web among them, and when the system gives no reading.

| System | `available()` | `held()` |
| --- | --- | --- |
| Linux | `MemAvailable` in `/proc/meminfo` | `VmRSS` in `/proc/self/status` |
| macOS | The installed memory less the "Memory Used" of Activity Monitor | The resident size |
| Windows | The smaller of `ullAvailPhys` and `ullAvailPageFile` of `GlobalMemoryStatusEx` | The working set |

`available()` does not apply the limits of a cgroup or a job object. `craft-dwg` applies the
cgroup v2 limits itself. The crate does not depend on other workspace crates, so a file-format crate
can use it.
