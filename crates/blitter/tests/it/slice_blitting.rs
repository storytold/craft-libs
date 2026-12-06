use craft_blitter::{AlphaMode, BlendMode, BlitOptions, CompositeOp, blit_rgba8, blit_rgba16, blit_rgba32f, composite};

#[test]
fn blit_options_defaults_and_builders() {
    let def = BlitOptions::default();
    assert_eq!(def.mode, BlendMode::Normal);
    assert_eq!(def.opacity, 1.0);
    assert_eq!(def.alpha_mode, AlphaMode::Straight);
    assert_eq!(def.op, CompositeOp::SourceOver);
    assert!(!def.hdr);

    let custom = BlitOptions::new(BlendMode::Multiply, 0.5).with_alpha_mode(AlphaMode::Premultiplied).with_op(CompositeOp::SourceAtop).with_hdr(true);
    assert_eq!(custom.mode, BlendMode::Multiply);
    assert_eq!(custom.opacity, 0.5);
    assert_eq!(custom.alpha_mode, AlphaMode::Premultiplied);
    assert_eq!(custom.op, CompositeOp::SourceAtop);
    assert!(custom.hdr);
}

#[test]
fn source_atop_preserves_backdrop_alpha_across_depths() {
    let atop_normal = BlitOptions::new(BlendMode::Normal, 1.0).with_op(CompositeOp::SourceAtop);

    // Straight RGBA8: transparent pixel stays transparent; translucent keeps alpha = 128.
    let mut dst8 = [0u8, 0, 0, 0, 50, 50, 50, 128, 100, 100, 100, 255];
    let src8 = [200u8, 200, 200, 255, 200, 200, 200, 255, 200, 200, 200, 255];
    blit_rgba8(&mut dst8, &src8, atop_normal);
    assert_eq!(&dst8[0..4], &[0, 0, 0, 0]);
    assert_eq!(&dst8[4..8], &[200, 200, 200, 128]);
    assert_eq!(&dst8[8..12], &[200, 200, 200, 255]);

    // Straight RGBA16:
    let mut dst16 = [0u16, 0, 0, 0, 10000, 10000, 10000, 32768, 20000, 20000, 20000, 65535];
    let src16 = [50000u16, 50000, 50000, 65535, 50000, 50000, 50000, 65535, 50000, 50000, 50000, 65535];
    blit_rgba16(&mut dst16, &src16, atop_normal);
    assert_eq!(&dst16[0..4], &[0, 0, 0, 0]);
    assert_eq!(&dst16[4..8], &[50000, 50000, 50000, 32768]);
    assert_eq!(&dst16[8..12], &[50000, 50000, 50000, 65535]);

    // Straight RGBA32F (`Co = (1 - as) * Cb + as * B(Cb, Cs)`, `ao = ab`):
    let atop_mul = BlitOptions::new(BlendMode::Multiply, 1.0).with_op(CompositeOp::SourceAtop);
    let mut dst32 = [[0.0f32, 0.0, 0.0, 0.0], [0.2, 0.4, 0.6, 0.5]];
    let src32 = [[1.0f32, 1.0, 1.0, 1.0], [0.5, 0.5, 0.5, 0.5]];
    blit_rgba32f(&mut dst32, &src32, atop_mul);
    assert_eq!(dst32[0], [0.0, 0.0, 0.0, 0.0]);
    let want = composite([0.2, 0.4, 0.6, 0.5], [0.5, 0.5, 0.5, 0.5], atop_mul);
    for c in 0..4 {
        assert!((dst32[1][c] - want[c]).abs() < 1e-6);
    }
    assert_eq!(dst32[1][3], 0.5);
}

#[test]
fn premultiplied_source_over_and_source_atop_maintain_associated_alpha_invariant() {
    let premul = BlitOptions::new(BlendMode::Normal, 1.0).with_alpha_mode(AlphaMode::Premultiplied);

    // SourceOver Normal:
    let mut dst8 = [50u8, 50, 50, 128];
    blit_rgba8(&mut dst8, &[100, 100, 100, 200], premul);
    assert!(dst8[0] <= dst8[3]);

    let mut dst16 = [10000u16, 10000, 10000, 32768];
    blit_rgba16(&mut dst16, &[20000, 20000, 20000, 50000], premul);
    assert!(dst16[0] <= dst16[3]);

    let mut dst32 = [[0.2f32, 0.2, 0.2, 0.5]];
    blit_rgba32f(&mut dst32, &[[0.4, 0.4, 0.4, 0.8]], premul);
    assert!((dst32[0][0] - 0.44).abs() < 1e-6);
    assert!((dst32[0][3] - 0.9).abs() < 1e-6);

    // Premultiplied SourceAtop Normal (`Dca' = Sca * Da + Dca * (1 - Sa)`, `Da' = Da`):
    let premul_atop = premul.with_op(CompositeOp::SourceAtop);
    let mut atop32 = [[0.0f32, 0.0, 0.0, 0.5]];
    blit_rgba32f(&mut atop32, &[[1.0, 1.0, 1.0, 1.0]], premul_atop);
    for c in 0..4 {
        assert!((atop32[0][c] - 0.5).abs() < 1e-6, "{atop32:?}");
    }
    assert_eq!(composite([0.0, 0.0, 0.0, 0.5], [1.0, 1.0, 1.0, 1.0], premul_atop), atop32[0]);

    let mut atop8 = [0u8, 0, 0, 128];
    blit_rgba8(&mut atop8, &[255, 255, 255, 255], premul_atop);
    assert_eq!(atop8, [128, 128, 128, 128]);

    let mut atop16 = [0u16, 0, 0, 32768];
    blit_rgba16(&mut atop16, &[65535, 65535, 65535, 65535], premul_atop);
    assert_eq!(atop16, [32768, 32768, 32768, 32768]);

    // Premultiplied Multiply SourceOver:
    let premul_mul = BlitOptions::new(BlendMode::Multiply, 1.0).with_alpha_mode(AlphaMode::Premultiplied);
    let mut mul8 = [128u8, 128, 128, 128];
    blit_rgba8(&mut mul8, &[64, 64, 64, 128], premul_mul);
    assert!(mul8[0] <= mul8[3]);
    assert_eq!(mul8[3], 192);
}

#[test]
fn mismatched_slices_and_nan_inputs_do_not_panic_or_corrupt_backdrop() {
    let normal = BlitOptions::default();

    // Unaligned & mismatched byte lengths: 10 pixels dst + 2 trailing bytes, 6 pixels src + 3 bytes.
    let mut dst = vec![7u8; 42];
    let src = vec![250u8; 27];
    blit_rgba8(&mut dst, &src, normal);
    assert!(dst[..24].iter().all(|&b| b == 250));
    assert!(dst[24..].iter().all(|&b| b == 7));

    // Empty slices:
    blit_rgba8(&mut [], &[1, 2, 3, 4], normal);
    blit_rgba16(&mut [], &[1, 2, 3, 4], normal);
    blit_rgba32f(&mut [], &[[1.0; 4]], normal);

    // NaN opacity is a no-op across all depths and single-pixel composite():
    let nan_opts = BlitOptions::new(BlendMode::Normal, f32::NAN);
    let mut d8 = [10u8, 20, 30, 255];
    blit_rgba8(&mut d8, &[200, 200, 200, 255], nan_opts);
    assert_eq!(d8, [10, 20, 30, 255]);

    let mut d16 = [100u16, 200, 300, 65535];
    blit_rgba16(&mut d16, &[5000, 5000, 5000, 65535], nan_opts);
    assert_eq!(d16, [100, 200, 300, 65535]);

    let mut d32 = [[0.25f32, 0.5, 0.75, 1.0]];
    blit_rgba32f(&mut d32, &[[0.9, 0.9, 0.9, 1.0]], nan_opts);
    assert_eq!(d32[0], [0.25, 0.5, 0.75, 1.0]);

    let bg = [0.3f32, 0.4, 0.5, 1.0];
    assert_eq!(composite(bg, [0.9, 0.9, 0.9, 1.0], nan_opts), bg);
    assert_eq!(composite(bg, [0.9, 0.9, 0.9, f32::NAN], BlitOptions::new(BlendMode::Multiply, 1.0)), bg);
}
