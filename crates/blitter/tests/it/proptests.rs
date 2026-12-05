use craft_blitter::{AlphaMode, BlendMode, BlitOptions, CompositeOp, blit_rgba8, blit_rgba16, blit_rgba32f};
use proptest::array::uniform4;
use proptest::collection::vec;
use proptest::prelude::{Just, ProptestConfig, Strategy, any, prop_assert_eq, prop_oneof, proptest};
use proptest::sample::select;

fn arb_blend_mode() -> impl Strategy<Value = BlendMode> {
    select(&BlendMode::ALL[..])
}

fn arb_alpha_mode() -> impl Strategy<Value = AlphaMode> {
    prop_oneof![Just(AlphaMode::Straight), Just(AlphaMode::Premultiplied)]
}

fn arb_composite_op() -> impl Strategy<Value = CompositeOp> {
    prop_oneof![Just(CompositeOp::SourceOver), Just(CompositeOp::SourceAtop)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_never_panics_on_arbitrary_rgba8_slices(
        mut dst in vec(any::<u8>(), 0..96),
        src in vec(any::<u8>(), 0..96),
        mode in arb_blend_mode(),
        opacity in any::<f32>(),
        alpha in arb_alpha_mode(),
        op in arb_composite_op(),
    ) {
        blit_rgba8(&mut dst, &src, BlitOptions::new(mode, opacity).with_alpha_mode(alpha).with_op(op));
    }

    #[test]
    fn prop_never_panics_on_arbitrary_rgba16_slices(
        mut dst in vec(any::<u16>(), 0..96),
        src in vec(any::<u16>(), 0..96),
        mode in arb_blend_mode(),
        opacity in any::<f32>(),
        alpha in arb_alpha_mode(),
        op in arb_composite_op(),
    ) {
        blit_rgba16(&mut dst, &src, BlitOptions::new(mode, opacity).with_alpha_mode(alpha).with_op(op));
    }

    #[test]
    fn prop_never_panics_on_arbitrary_rgba32f_slices(
        mut dst in vec(uniform4(any::<f32>()), 0..24),
        src in vec(uniform4(any::<f32>()), 0..24),
        mode in arb_blend_mode(),
        opacity in any::<f32>(),
        hdr in any::<bool>(),
        alpha in arb_alpha_mode(),
        op in arb_composite_op(),
    ) {
        blit_rgba32f(&mut dst, &src, BlitOptions::new(mode, opacity).with_alpha_mode(alpha).with_op(op).with_hdr(hdr));
    }

    #[test]
    fn prop_non_positive_opacity_is_noop(
        mut dst8 in vec(any::<u8>(), 0..48),
        src8 in vec(any::<u8>(), 0..48),
        mut dst32 in vec(uniform4(any::<f32>()), 0..12),
        src32 in vec(uniform4(any::<f32>()), 0..12),
        mode in arb_blend_mode(),
        alpha in arb_alpha_mode(),
        op in arb_composite_op(),
        hdr in any::<bool>(),
    ) {
        let opts = BlitOptions::new(mode, 0.0).with_alpha_mode(alpha).with_op(op).with_hdr(hdr);
        let orig8 = dst8.clone();
        blit_rgba8(&mut dst8, &src8, opts);
        prop_assert_eq!(dst8, orig8);

        let orig32 = dst32.clone();
        blit_rgba32f(&mut dst32, &src32, opts);
        for (a, b) in dst32.iter().zip(&orig32) {
            for c in 0..4 {
                prop_assert_eq!(a[c].to_bits(), b[c].to_bits());
            }
        }
    }
}
