use super::*;
use craft_gpu::WorkerKind;
use craft_texture::filters::Precision;

#[test]
#[ignore = "compares shader arithmetic on a physical compute device"]
fn fractional_switch_weights_match_every_u16_channel() {
    let limits = Limits::default();
    let plane = |stride: u16| Image::from_unorm16(256, 256, Kind::Gray, (0..=u16::MAX).map(|i| i.wrapping_mul(stride)).collect(), &limits).unwrap();
    let fg = plane(1571);
    let bg = plane(9041);
    let inputs = [&fg, &bg];
    let ctx = WgpuContext::new(WorkerKind::Main);
    let mut worker = ctx.gray_filters(8 << 20, 16 << 20).unwrap();
    for opacity in [0.1, 0.2713, 0.8] {
        let step = GrayFilter::Blend { foreground: 0, background: 1, opacity, precision: Precision::U16 };
        let plan = FilterPlan::new(2, &[step], 2).unwrap();
        let (cpu, _) = evaluate(&plan, &inputs, None, None, &limits, &|| false).unwrap().unwrap();
        let (gpu, route) = evaluate(&plan, &inputs, Some(&mut worker), None, &limits, &|| false).unwrap().unwrap();
        assert!(matches!(route, Route::Device(work) if work.dispatches == 1 && work.readbacks == 1));
        let different = gpu.data().iter().zip(cpu.data()).position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(different, None, "stored result with opacity {opacity}");
    }
}
