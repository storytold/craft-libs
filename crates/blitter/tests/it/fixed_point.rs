use craft_blitter::{BlendMode, BlitOptions, blit_rgba8, blit_rgba16};

#[test]
fn blit_rgba8_exclusion_matches_exact_rounding_for_all_65536_opaque_pairs() {
    let mut dst = Vec::with_capacity(65536 * 4);
    let mut src = Vec::with_capacity(65536 * 4);
    for cb in 0..=255u8 {
        for cs in 0..=255u8 {
            dst.extend_from_slice(&[cb, cb, cb, 255]);
            src.extend_from_slice(&[cs, cs, cs, 255]);
        }
    }

    blit_rgba8(&mut dst, &src, BlitOptions::new(BlendMode::Exclusion, 1.0));

    // Explicit regression case from PR #220 review: (152, 242) -> 105 (not 106).
    let idx_152_242 = (152 * 256 + 242) * 4;
    assert_eq!(dst[idx_152_242], 105);

    for cb in 0..=255u8 {
        for cs in 0..=255u8 {
            let idx = (usize::from(cb) * 256 + usize::from(cs)) * 4;
            let want = ((u32::from(cb) + u32::from(cs)) - (2 * u32::from(cb) * u32::from(cs) + 127) / 255) as u8;
            assert_eq!(dst[idx], want, "blit_rgba8 Exclusion mismatch at ({cb}, {cs})");
            assert_eq!(dst[idx + 3], 255);
        }
    }
}

#[test]
fn blit_rgba16_exclusion_matches_exact_rounding() {
    // Explicit regression case from PR #220 review: (50987, 51407) -> 22403 (not 22404).
    let mut dst = [50987u16, 0, 65535, 65535, 32768, 12345, 65534, 65535];
    let src = [51407u16, 0, 65535, 65535, 32768, 54321, 1, 65535];
    blit_rgba16(&mut dst, &src, BlitOptions::new(BlendMode::Exclusion, 1.0));

    assert_eq!(dst[0], 22403);
    assert_eq!(dst[1], 0);
    assert_eq!(dst[2], 0);
    assert_eq!(dst[3], 65535);

    let pairs = [(32768u16, 32768u16, 4), (12345, 54321, 5), (65534, 1, 6)];
    for (cb, cs, idx) in pairs {
        let want = ((u64::from(cb) + u64::from(cs)) - (2 * u64::from(cb) * u64::from(cs) + 32767) / 65535) as u16;
        assert_eq!(dst[idx], want, "blit_rgba16 Exclusion mismatch at ({cb}, {cs})");
    }
}
