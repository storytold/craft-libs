# Windows graph interaction and resident filter measurements

The published draft was `7a3c7e5efbd698c90a26c8afe07d96c5b340d809`. The revised graph widget and filter examples were built from `c0225a3f830f614003c29210f1183a3dad5f27a3`. The tests ran on Windows 11 Home build 26300, Rust 1.100.0 MSVC, Xeon E5-2697 v4 with 8 visible cores and 16 logical processors, 32 GiB RAM, and an 8 GiB GTX 1080 with NVIDIA driver 582.78. Windows used the Balanced power plan. The graph workload ran on one UI thread. Other builds and material replays ran on the host during these samples.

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

## Physical GPU and Windows file sharing

The 512² group compared every stored float with the CPU result on both backends. Each cycle opened a device, uploaded two 1 MiB planes, evaluated the group twice, then dropped its context. The warm evaluation reused both input planes and uploaded zero bytes. Scratch was 3 MiB. The final Normal pass corrected 516 ambiguous pixels against the CPU.

| Backend and final output | Warm cycle 2 | Dispatches | Final readbacks | Readback bytes |
| --- | ---: | ---: | ---: | ---: |
| DX12 height | 3.589 ms | 8 | 1 | 1,048,576 |
| DX12 Normal | 7.856 ms | 9 | 1 | 4,194,304 |
| Vulkan height | 2.217 ms | 8 | 1 | 1,048,576 |
| Vulkan Normal | 4.915 ms | 9 | 1 | 4,194,304 |

WDDM process counters during Normal evaluation showed 179,460 KiB dedicated and 159,280 KiB shared on DX12. Both returned to zero after each close. Vulkan reported approximately 202,256 KiB dedicated and 79,148 KiB shared, then 1,092 KiB dedicated and 7,184 KiB shared after each close. WDDM includes driver allocations. A shared example's final Normal dispatch supplies evidence for this crate. MaterialCraft's production dependency and its caller determine which operations the application executes.

A Windows file reader can allow other data writers while denying delete sharing. The atomic writer's new regression stages a replacement under that condition, verifies that the old bytes survive and the temporary file is cleaned, closes the reader, then retries successfully. Both debug and release passed all 59 atomic tests and both doctests.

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
}
cargo test --locked -p craft-atomic
cargo test --locked --release -p craft-atomic
```

For per-process WDDM checkpoints run `gray_filters.exe 512 --checkpoint` and query `Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory` in `root/cimv2` for the example's PID at each printed phase. Compare `DedicatedUsage` and `SharedUsage` after reuse and after close.
