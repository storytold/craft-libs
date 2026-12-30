# craft-dwg

A byte-level bridge between DWG and DXF. It does not expose `acadrust` types: callers pass bytes,
choose limits, and receive converted bytes plus notes about data the conversion could not preserve.
Application document mapping remains with the caller.

`decode_to` reads a large DWG from a `Read + Seek + Send` source and writes ASCII DXF to the
caller's writer as the worker makes it. A callback receives progress and can cancel the read.
Write the DXF to a temporary file and read it with
`craft_dxf::parts::PartReader`, which returns the tables and objects first, then the blocks and the
entities in batches:

```rust,ignore
use std::{fs::File, ops::ControlFlow};
use craft_dwg::StreamLimits;
use craft_dxf::parts::{PartOptions, PartReader};

// Use a fresh path in a temporary directory. Remove the file after import.
let mut dxf = File::options().read(true).write(true).create_new(true).open("plan.tmp.dxf")?;
let on = |_| ControlFlow::Continue(());
let notes = craft_dwg::decode_to(File::open("plan.dwg")?, StreamLimits::default(), &mut dxf, on)?;
let mut parts = PartReader::open(dxf, PartOptions::default(), |_| ControlFlow::Continue(()))?;
while let Some(part) = parts.next_part()? {
    // Import this part, then free it.
}
```

The worker holds the DWG while it reads it, and the drawing `acadrust` builds from it until the DXF
is written. `StreamLimits` rejects DWG inputs over 512 MiB and stops the DXF at 8 GiB by default.
One section of a DWG, such as its objects, may unpack to 1 GiB. With a `max_dwg_bytes` over 512 MiB
it may unpack to twice `max_dwg_bytes`, in `StreamLimits` and in `Limits`. A 32-bit build holds a
section to less than 2 GiB.

The rest of this section is about `decode` and `encode_*`, which hold the whole DXF. Their default
limits reject DWG inputs over 512 MiB and stop DXF output over 1 GiB. `Limits` holds
those two byte limits and is fixed: the entry points that take a `Limits` treat it as a fixed limit.
`LimitOptions` holds the same byte limits with what is known of the machine's free memory, and the
`_options` entry points take it. `LimitOptions::for_machine` (opening) and `LimitOptions::for_saving`
(saving a drawing the process holds) budget 16 bytes of memory per byte of DXF, from 1 GiB of DXF
up to 8 GiB for opening and from 1 GiB with no cap for saving (a 32-bit build keeps 1 GiB for both).
Opening counts only free memory. Saving also counts the memory the process holds, on Linux without the
files it has mapped, because `MemAvailable` counts those already; the room its cgroup leaves does not
count them, so they are added to that. The free memory is
`MemAvailable` bounded by the process's cgroup v2 group on Linux, and the figure of
[`craft-memory`](../memory/README.md) on macOS (the memory that Activity Monitor does not count as
used) and Windows (the available physical memory, and no more than the process can commit). On other systems the limit stays at 1 GiB. The
`CADCRAFT_MEMORY_GB` variable sets both budgets on every system, and a budget under 16 GiB gives the
1 GiB limit. On Linux the group is found in the cgroup2 hierarchy mounted in `/proc/self/mountinfo` (its mount root and mount
point, with the escapes undone; of several mounts that hold it, the one with the shortest root), and
its limits are read up to that mount point. A process whose cgroup membership can't be read, whose
cgroup v2 group no mount holds, or one of whose group limits can't be read has its free memory
unknown, not the host's `MemAvailable` alone. A `memory.max` that is there but can't be read is
unknown too, also at the top of the mount, which inside a cgroup namespace is a group with a limit
of its own. Only a missing `memory.max` means no limit: at the root group, and below it where the
group's `cgroup.controllers` doesn't list the memory controller.
A group's room is its `memory.max` less its `memory.current`: the file cache is counted as used and
is not credited back. Where a limit below the cap follows the memory, an exceeded limit says what
was known of the free memory (read, set, or not read on this system) rather than that the file is
damaged. That note is left out at the 8 GiB cap of opening and in every 32-bit build (which keeps the 1 GiB
default): opening a DWG then reports that the file is probably damaged, and saving reports only the
size of the DXF. The options also give a DXF group-code budget, `LimitOptions::max_tags`, for
`craft_dxf::parse_with_limit`. A valid `CADCRAFT_MAX_DXF_TAGS` sets it, higher or lower than the
default, and then it is a real cap. Without one, the budget is the reader's default
(`craft_dxf::MAX_TAGS`) up to the default 1 GiB of DXF, and above that it grows in proportion to the
byte limit (about 240 million tags at 2.4 GiB, about 800 million at the 8 GiB cap). The byte limit and
the budget are independent ceilings. `craft_dxf::parse` keeps its default budget. A DXF with more group
codes than the budget is not converted to DWG. The bridge
also catches panics from the dependency and validates its conversion diagnostics. Because a small
hostile file can declare very large internal sections, size checks alone cannot prevent an
allocation failure inside the decoder. On native applications, call `use_own_worker()` during
startup and call `serve_if_asked()` before normal argument handling. Subsequent `decode` and
`encode_*` calls, and `decode_to`, then run in a child process; a crash or stack overflow
is contained to that child. The child is stopped after 30 minutes for each 512 MiB of DWG it reads or
each 8 GiB of DXF it writes as DWG, a started one counted whole. A written DWG of more than 2 GiB is an
error, because a DWG holds its own positions as signed 32-bit numbers. A request goes to the child in
parts of at most 8 GiB, as many as the input takes, and the child holds all of it. The error identifies
an allocation failure when the worker reports one. If the system stops the worker with SIGKILL, the
error says memory may have run out. The worker has no operating-system memory limit yet. Without a
configured worker, conversions are refused rather than run in the current process: call
`allow_in_process()` only for input that is known to be trusted (tests, or bytes this process
produced itself). Conversions, once a worker is configured but cannot start, also fail closed.

The bridge is not built for `wasm32` or FreeBSD/aarch64. Those targets retain the public API and
return a clear unsupported-build error. The `acadrust` 0.6.9 dependency comes unmodified from the
[storytold/acadrust fork](https://github.com/storytold/acadrust/tree/468b9d8e317755209020d5d3f2f1c8a76210c47f)
at commit `468b9d8e317755209020d5d3f2f1c8a76210c47f`, under MPL-2.0; its license and third-party notices are in `licenses/dwg/` at the workspace root.
