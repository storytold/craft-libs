# Windows graph interaction and resident filter measurements

The published draft was `7a3c7e5efbd698c90a26c8afe07d96c5b340d809`. The revised graph widget and filter examples were built from `c0225a3f830f614003c29210f1183a3dad5f27a3`. The tests ran on Windows 11 Home build 26300, Rust 1.100.0 MSVC, Xeon E5-2697 v4 with 8 visible cores and 16 logical processors, 32 GiB RAM, and an 8 GiB GTX 1080 with NVIDIA driver 582.78. Windows used the Balanced power plan. The graph workload ran on one UI thread. Other builds and material replays ran on the host during these samples.

The remote draft head at the start of the resumed review was `2e3e68933eba59964fb75a6dd886c7d7df71ff2e`. The earlier graph and filter checks used `5d62215609bf3b4da83e6154cb95f99f14070788`. The comparison column marked “published” uses the pre-Windows handoff.

## Inspecting a settled editor window

The overview fixture displayed 800 nodes with 24 ports each. Its ordinary window-host inspection API exposed 20,807 reported nodes. Each read requested the same settled frame and checked 64 names distributed across the tree. The observer sampled 31 batches after four warmups on a single calling thread. Other native builds were active during both inspection runs. The before source was `2fd088783c2ff7cceef80b9e5ae15361edfeac5b`, binary SHA-256 `eb517b374eaeb0978a6043786bb32e551fd44c6970c6f098a0a7e519741cdbda`. The revised source was `35a832ca23f0b954ebf14c5ec97bef1b26c118b0`, binary SHA-256 `297c98d5688ca8eff6b285110886cf2f8bde0e146004f203d16bd9b8ebade318`.

| Reading the last completed frame | Before median / p95, µs | Revised median / p95, µs |
| --- | ---: | ---: |
| Acquire the window’s access tree | 18,669.400 / 27,802.400 | 0.200 / 0.300 |
| Read 64 distributed node names | 2,331.900 / 4,271.100 | 3.700 / 15.200 |

The accessibility suite passed 113 debug checks and 113 release checks at `95fe3542506bbec68993b4a5a1e92b96cb0b17fd`. Scoped Clippy and formatting also passed.

The window now shares one immutable snapshot per viewport and frame. Readers build the row index and hidden-descendant set on demand. A reader can retain an older frame while the next frame publishes new labels. The platform continues receiving its clipped bounds. These timings measure automation and inspection on the last frame. The gesture tables below retain their own revisions, rendering work and frame times.

```powershell
cargo build --locked --release -p craft-ui-widgets --features testing --example graph_view
& target/release/examples/graph_view.exe 800 24 0.06 wired inspect access
cargo test --locked -p craft-ui-contract --features testing --test it 'access::' -- --test-threads=1
cargo test --locked --release -p craft-ui-contract --features testing --test it 'access::' -- --test-threads=1
```

## Graph interaction

The graph has 800 nodes with 24 ports each. A connected graph has 799 edges. The viewport is 400 × 300 points. At scale 0.06 the whole graph fits. The table shows two 24-frame runs per build in published, revised, revised, published order. Each timing is the average of the two per-run medians or p95s. The four-argument example measures fixture frames before CPU tessellation.

| Scale and wiring | Published median / p95, ms | Revised median / p95, ms | Port positions queried in 24 frames, published → revised |
| --- | ---: | ---: | ---: |
| 1, connected | 10.16 / 12.45 | 10.06 / 12.79 | 20,784 → 13,872 |
| 1, disconnected | 5.89 / 7.34 | 5.73 / 7.29 | 20,736 → 13,824 |
| 0.06, connected | 398.58 / 428.68 | 406.68 / 418.35 | 1,382,448 → 921,648 |
| 0.06, disconnected | 413.61 / 518.77 | 458.59 / 527.41 | 1,382,400 → 921,600 |

Ordinary node movement previously allocated a list of every port's drop geometry for every visible card. The widget now resolves positions on a wire hit test. Overview movement eliminates 460,800 position queries in 24 frames. The connected overview median regressed by 8.10 ms and its p95 fell by 10.33 ms in this comparison. The disconnected overview regressed on both measures. These samples do not establish faster overview dragging.

The five-argument example also records paint and tessellates the resulting shapes. Each workload ran with and without AccessKit. A connected overview move with accessibility enabled took 558.82 ms median and 645.03 ms p95. Host row layout took 0.052 / 0.099 ms and CPU tessellation 65.001 / 79.528 ms. With accessibility disabled the total was 242.00 / 282.44 ms. Wired versus unwired covers wire hit geometry, decoration and paint together. Pointer hit targets and keyboard-accessible ports are still present. The fixture measures model updates during drag, pan, zoom, selection and deletion. The deletion workload removes a row and edges, then redraws. [40 frame workloads with phase timings](../crates/ui-widgets/docs/windows-graph-samples.csv)

The final instrumented fixture also times graph geometry, wire hit shapes, node and wire painting, and port accessibility declarations. A connected overview move exposed 20,808 AccessKit nodes with zero hidden parents. The native fixture can skip building its hidden-descendant lookup in that case. These are fixture frame times, including CPU tessellation. Production editors supply their own node content, input handling and presentation. [40 workloads with separate frame phases](../crates/ui-widgets/docs/windows-graph-phases.csv)

| Connected graph movement, AccessKit enabled | Normal zoom, median / p95 ms | Overview, median / p95 ms |
| --- | ---: | ---: |
| Complete frame | 9.04 / 12.14 | 420.52 / 468.44 |
| Host layout | 0.017 / 0.049 | 0.057 / 0.083 |
| Graph geometry sync | 0.004 / 0.023 | 0.026 / 0.060 |
| Wire hit geometry | 0.550 / 0.740 | 0.764 / 0.968 |
| Wire painting | 0.527 / 0.838 | 0.792 / 1.043 |
| Node painting | 0.187 / 0.231 | 19.009 / 23.468 |
| Declaring accessible ports | 0.127 / 0.175 | 9.842 / 12.974 |
| CPU tessellation | 1.420 / 2.150 | 50.279 / 57.270 |

The same connected overview workload with AccessKit disabled took 146.68 / 259.99 ms. The complete-frame difference includes downstream tree construction and fixture processing. The port-declaration timer measures only the declarations. The disconnected overview took 389.74 / 497.61 ms with accessibility enabled. Removing all wires still leaves every node and port visible. Layout and wire painting alone cannot account for the overview cost.

A second published, revised, revised, published run compared the four-argument executable at `5d62215609bf3b4da83e6154cb95f99f14070788` with the same frozen published executable. Absolute times varied between the two runs under concurrent native builds. The connected overview p95 fell by about 19 ms, while the disconnected overview p95 increased by about 12 ms.

| Scale and wiring | Published median / p95, ms | Final median / p95, ms |
| --- | ---: | ---: |
| 1, connected | 7.53 / 9.31 | 7.19 / 8.36 |
| 1, disconnected | 4.04 / 5.08 | 3.92 / 5.45 |
| 0.06, connected | 293.46 / 338.28 | 289.06 / 318.89 |
| 0.06, disconnected | 321.83 / 382.99 | 314.66 / 395.21 |

## Physical GPU and Windows file sharing

The 512² group compared every stored float with the CPU result on both backends. Each cycle opened a device, uploaded two 1 MiB planes, evaluated the group twice, then dropped its context. The warm evaluation reused both input planes and uploaded zero bytes. Scratch was 3 MiB. The final Normal pass corrected 516 ambiguous pixels against the CPU.

| Backend and final output | Warm cycle 2 | Dispatches | Final readbacks | Readback bytes |
| --- | ---: | ---: | ---: | ---: |
| DX12 height | 3.589 ms | 8 | 1 | 1,048,576 |
| DX12 Normal | 7.856 ms | 9 | 1 | 4,194,304 |
| Vulkan height | 2.217 ms | 8 | 1 | 1,048,576 |
| Vulkan Normal | 4.915 ms | 9 | 1 | 4,194,304 |

In a second comparison, each frozen executable ran the same input through two open, reuse and close cycles. Both verified every stored channel against the CPU. The published filter probe included the example's height option and had SHA-256 `25c4f076d670d94a0a1410d7ff4629374f560d8ad39d832830f97b82bcdd0a1d`. The revised probe had SHA-256 `fc2b29b62253358d2f8247291727dd286bbba744b4765f20e9780c63f3c92ea2`. The number of kernels, input reuse and final readbacks matched the first comparison. Cross-process and backend timings varied with load.

| Resident output | Published first device open / warm cycle 2, ms | Revised first device open / warm cycle 2, ms |
| --- | ---: | ---: |
| DX12 height | 1,174.836 / 13.127 | 1,351.276 / 13.064 |
| DX12 Normal | 1,522.914 / 24.993 | 1,846.886 / 17.713 |
| Vulkan height | 640.711 / 4.630 | 590.721 / 3.563 |
| Vulkan Normal | 981.531 / 5.032 | 837.369 / 6.395 |

WDDM process counters during Normal evaluation showed 179,460 KiB dedicated and 159,280 KiB shared on DX12. Both returned to zero after each close. Vulkan reported approximately 202,256 KiB dedicated and 79,148 KiB shared, then 1,092 KiB dedicated and 7,184 KiB shared after each close. A second two-cycle replay distinguished absent process rows from measured zero values. Neither backend had a row before opening the device. Both DX12 closes had a row reporting zero bytes. WDDM includes driver allocations. A shared example's final Normal dispatch supplies evidence for this crate. MaterialCraft's production dependency and its caller determine which operations the application executes.

A Windows file reader can allow other data writers while denying delete sharing. The atomic writer's new regression stages a replacement under that condition, verifies that the old bytes survive and the temporary file is cleaned, closes the reader, then retries successfully. Both debug and release passed all 59 atomic tests and both doctests.

The U16 Switch shader now preserves the CPU's rounding of the foreground product before adding the weighted background. A separate physical-device regression exercises fractional opacity across every U16 input value. The 512² height and Normal numbers above were measured with the original exactly representable blend weight. MaterialCraft tested the fractional case in complete exported material maps.

On the final shared code all 2,180 widget integration tests passed in each of Windows debug and release. The 72 GPU library tests passed with a physical adapter required on both DX12 and Vulkan. The separate fractional U16 regression passed on DX12 with inbox FXC, DX12 with SDK DXC, and Vulkan. The debug-only formatting of an egui ID had previously made the raw-widget bypass regression fail in a release build. The test now compares the actual widget ID, retaining its checks on the reported widget and accessible node.

The Windows debug GPU run included the fractional regression and passed all 73 library tests.

The earlier `2e3e68933eba59964fb75a6dd886c7d7df71ff2e` snapshot declared the GPU test module twice with `gray-filters` enabled. The correction at `bee2826e298a6851aafd4d8b2581511183fd3f30` puts the fractional regression in the existing module. Clippy also caught a graph timing API newer than the workspace's Rust 1.95 minimum. The final implementation uses the compatible thread-local operations. The final widget, UI contract, GPU filters and atomic changes passed their scoped Clippy checks.

All 1,093 shared UI contract integration tests and 39 doctests passed in release. In debug the test for drawing 16 nested containers on a 512 KiB thread stack aborted with `STATUS_STACK_OVERFLOW`. The single-test run reproduced the same abort on the published `7a3c7e5efbd698c90a26c8afe07d96c5b340d809`, revised `5d62215609bf3b4da83e6154cb95f99f14070788` and main `0a5d368d56f57b485613d34378ce6ef4e302187c` builds. Running all 1,093 revised debug cases in groups identified this one failure and 1,092 passes. [Nested-container test on the tested main revision](https://github.com/storytold/craft-libs/blob/0a5d368d56f57b485613d34378ce6ef4e302187c/crates/ui-contract/tests/it/body/nesting.rs)

Running all workspace packages in a single formatter invocation exceeded the Windows process command-line limit. Checking the 260 workspace members in batches passed. Per-package checks reproduce the same source coverage.

## Remaining upstream work

The connected overview spends 420.52 ms per median fixture frame with accessibility enabled and 146.68 ms with it disabled. Trace the cost of constructing and delivering an unchanged accessible port subtree on a drag frame while preserving the focusable ports. The 50.28 ms median CPU tessellation accounts for a separate part of that workload. Repeat the wired and unwired p95 measurements through a material editor after any shared change.

The resident group already returns an exact height or Normal plane in a single readback. An application that adopts the Normal path should measure an ordinary caller's eligibility, device startup, transfers, whole-material Normal pixels and document close on both Windows backends.

## Reproduce in PowerShell

```powershell
cargo build --locked --release -p craft-ui-widgets --features testing --example graph_view
foreach ($zoom in '1', '0.06') {
    foreach ($links in 'wired', 'unwired') {
        & target/release/examples/graph_view.exe 800 24 $zoom $links
        foreach ($motion in 'move', 'pan', 'zoom', 'select', 'delete') {
            foreach ($access in 'access', 'no-access') {
                & target/release/examples/graph_view.exe 800 24 $zoom $links $motion $access
            }
        }
    }
}
cargo build --locked --release -p craft-gpu-wgpu --features gray-filters,native-dx12,native-vulkan --example gray_filters
foreach ($backend in 'dx12', 'vulkan') {
    $env:WGPU_BACKEND = $backend
    & target/release/examples/gray_filters.exe 512 --height-only
    & target/release/examples/gray_filters.exe 512
    $env:CRAFT_REQUIRE_FILTER_GPU = '1'
    cargo test --locked --release -p craft-gpu-wgpu --features gray-filters,native-dx12,native-vulkan
    cargo test --locked --release -p craft-gpu-wgpu --features gray-filters,native-dx12,native-vulkan fractional_switch_weights_match_every_u16_channel -- --ignored --nocapture
}
cargo test --locked -p craft-atomic
cargo test --locked --release -p craft-atomic
cargo test --locked --no-fail-fast -p craft-ui-contract -p craft-ui-widgets --features testing --test it
cargo test --locked --release -p craft-ui-contract -p craft-ui-widgets --features testing --test it
cargo test --locked -p craft-ui-contract --test it body::nesting::sixteen_nested_containers_show_on_a_512_kib_stack -- --exact --test-threads=1
cargo clippy --locked -p craft-ui-contract -p craft-ui-widgets --features testing --all-targets -- -D warnings
cargo clippy --locked -p craft-gpu-wgpu --features gray-filters,native-dx12,native-vulkan --all-targets -- -D warnings
cargo clippy --locked -p craft-atomic --all-targets -- -D warnings
$members = (cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).packages
foreach ($member in $members) {
    cargo fmt -p $member.name -- --check
    if ($LASTEXITCODE -ne 0) { throw "Formatting failed for $($member.name)" }
}
```

For per-process WDDM checkpoints run `gray_filters.exe 512 --checkpoint` and query `Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory` in `root/cimv2` for the example's PID at each printed phase. Compare `DedicatedUsage` and `SharedUsage` after reuse and after close.

For the compiler comparison, set `$env:WGPU_BACKEND = 'dx12'` and rerun the fractional Switch regression with `$env:WGPU_DX12_COMPILER = 'fxc'` and then `'dxc'`. The latter run used the x64 Windows SDK directory containing `dxcompiler.dll` on the process search path.
