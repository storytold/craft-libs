//! Measure cold, reused, retired and reopened device work with host output verification.
//! Pass --checkpoint to let a monitor sample the process after each printed phase (one input line per phase).
#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use craft_gpu::WorkerKind;
    use craft_gpu_wgpu::{
        WgpuContext,
        filters::{Route, evaluate},
    };
    use craft_texture::{
        Image, Kind, Limits,
        filters::{FilterPlan, GrayFilter, NormalOutput, Precision},
    };
    use std::{
        env,
        io::{self, Write},
        time::Instant,
    };
    let args: Vec<_> = env::args().skip(1).collect();
    let side =
        args.iter().find(|arg| !matches!(arg.as_str(), "--checkpoint" | "--height-only")).map(String::as_str).unwrap_or("512").parse::<u32>()?;
    let checkpoint = |stage: &str| -> io::Result<()> {
        println!("phase {stage}");
        io::stdout().flush()?;
        if args.iter().any(|s| s == "--checkpoint") {
            io::stdin().read_line(&mut String::new())?;
        }
        Ok(())
    };
    let limits = Limits::default();
    let len = limits.check(side, side, Kind::Gray)?;
    let input = |seed: u16| Image::from_unorm16(side, side, Kind::Gray, (0..len).map(|i| (i as u16).wrapping_mul(seed)).collect(), &limits);
    let a = input(1571)?;
    let b = input(9041)?;
    let mut filters = Vec::new();
    for step in [[-0.13, 0.0], [0.014, 0.014], [0.0, 0.031], [0.07, -0.07]] {
        filters.push(GrayFilter::Warp { source: 0, map: 1, uv_step: step, repeat: [true; 2], precision: Precision::U16 });
    }
    let mut last = 1;
    for fg in 2..6 {
        filters.push(GrayFilter::Blend { foreground: fg, background: last, opacity: 0.25, precision: Precision::U8 });
        last = filters.len() + 1;
    }
    let plan = FilterPlan::new(2, &filters, last).ok_or("invalid filter group")?;
    let normal = (!args.iter().any(|arg| arg == "--height-only")).then_some(NormalOutput {
        strength: 4.0,
        repeat: [true; 2],
        green_down: true,
        height_in_alpha: true,
        precision: Precision::U8,
    });
    let start = Instant::now();
    let (reference, _) = evaluate(&plan, &[&a, &b], None, normal, &limits, &|| false)?.ok_or("CPU declined")?;
    println!("CPU {:.3} ms", start.elapsed().as_secs_f64() * 1e3);
    checkpoint("before-open")?;
    for cycle in 0..2 {
        let start = Instant::now();
        let ctx = WgpuContext::new(WorkerKind::Main);
        let mut worker = ctx.gray_filters(128 << 20, 512 << 20).ok_or("no compatible device")?;
        let adapter = worker.adapter_info();
        println!("{:?} / {} / {:?} open {:.3} ms", adapter.backend, adapter.name, adapter.device_type, start.elapsed().as_secs_f64() * 1e3);
        for name in ["cold", "reuse"] {
            let start = Instant::now();
            let (image, Route::Device(work)) = evaluate(&plan, &[&a, &b], Some(&mut worker), normal, &limits, &|| false)?.ok_or("canceled")? else {
                return Err("CPU fallback".into());
            };
            let elapsed = start.elapsed();
            if let Some((i, _)) = image.data().iter().zip(reference.data()).enumerate().find(|(_, (a, b))| a != b) {
                return Err(format!("channel {i} differs").into());
            }
            println!("cycle {cycle} {name} {:.3} ms, {work:?}", elapsed.as_secs_f64() * 1e3);
            checkpoint(name)?;
        }
        drop(worker);
        drop(ctx);
        checkpoint("closed")?;
    }
    Ok(())
}
#[cfg(target_arch = "wasm32")]
fn main() {}
