use super::*;

fn solid_gray(w: u32, h: u32) -> LayerSpec {
    LayerSpec::new("Fill", 0, 0, w, h, PixelData::Solid(Box::new(PixelData::GrayA8(vec![200, 255]))))
}

/// The repeated rows of every solid RLE layer in one build come out of one budget.
#[test]
fn solid_rle_layers_share_one_budget() {
    let (w, h) = (1_000u32, 1_000u32);
    let one_layer = |b: &PsdBuilder| -> u64 {
        let f = b.build().unwrap();
        f.layers()[0].channels.iter().map(|c| c.data.len() as u64).sum()
    };
    for compression in [Compression::Rle, Compression::Raw] {
        let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Grayscale).compression(compression);
        b.push_layer(solid_gray(w, h));
        let per_layer = one_layer(&b);
        assert!(per_layer > 0);
        b.push_layer(solid_gray(w, h));
        // Room for one layer's rows: the second layer is refused.
        assert!(matches!(b.build_within(per_layer).unwrap_err(), PsdError::LimitExceeded(_)), "{compression:?}");
        // Room for both.
        b.build_within(per_layer * 2).unwrap();
    }
}

/// A zero-width solid RLE layer still writes a byte count per row, and pays for it.
#[test]
fn zero_width_solid_layers_pay_for_their_row_counts() {
    let mut b = PsdBuilder::new(1, 1).color_mode(ColorMode::Grayscale);
    b.push_layer(solid_gray(0, 1_000));
    assert!(matches!(b.build_within(10).unwrap_err(), PsdError::LimitExceeded(_)));
    b.build_within(1_000_000).unwrap();
}

/// A PSD layer section has a 32-bit length, so solid rows past it are refused before they are built.
#[test]
fn the_psd_solid_budget_fits_the_layer_section_length() {
    assert!(PsdBuilder::new(1, 1).version(Version::Psd).solid_budget() <= u64::from(u32::MAX));
    assert_eq!(PsdBuilder::new(1, 1).version(Version::Psb).solid_budget(), crate::compression::MAX_DECODED_BYTES);
}

#[test]
fn psd_canvas_dimensions_are_checked_before_building_layers() {
    for (w, h) in [(30_001, 1), (1, 30_001)] {
        let mut b = PsdBuilder::new(w, h).version(Version::Psd).color_mode(ColorMode::Grayscale);
        b.push_layer(LayerSpec::new("Invalid", 0, 0, 1, 1, PixelData::GrayA8(Vec::new())));
        assert!(matches!(b.build().unwrap_err(), PsdError::LimitExceeded(_)));
    }
}

#[test]
fn psd_raw_solid_plane_must_fit_a_32_bit_channel_length() {
    let mut b = PsdBuilder::new(1, 1).version(Version::Psd).color_mode(ColorMode::Grayscale).compression(Compression::Raw);
    b.push_layer(solid_gray(65_536, 65_536));
    assert!(matches!(b.build().unwrap_err(), PsdError::LimitExceeded(_)));
}
