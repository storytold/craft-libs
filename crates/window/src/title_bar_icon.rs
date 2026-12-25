//! Cross-platform configuration for a window's title-bar application icon and platform-independent
//! pixel validation, DPI-aware resizing, and RGBA-to-BGRA conversion helpers.

/// Maximum supported width or height (in pixels) for a custom title-bar icon.
pub const MAX_ICON_DIMENSION: u32 = 4096;

/// Caller-supplied straight-alpha RGBA pixel data for a custom title-bar icon.
///
/// Pixels are stored in row-major, top-down order with four bytes per pixel (`[R, G, B, A]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RgbaIcon<'a> {
    rgba: &'a [u8],
    width: u32,
    height: u32,
}

impl<'a> RgbaIcon<'a> {
    /// Creates a validated [`RgbaIcon`] from packed straight-alpha RGBA bytes and dimensions.
    ///
    /// Returns `None` if `width` or `height` is zero, exceeds [`MAX_ICON_DIMENSION`], or does not
    /// match `rgba.len() == width * height * 4`.
    pub fn new(rgba: &'a [u8], width: u32, height: u32) -> Option<Self> {
        let expected = expected_rgba_len(width, height)?;
        (rgba.len() == expected).then_some(Self { rgba, width, height })
    }

    /// The packed straight-alpha RGBA pixel bytes (`width * height * 4` bytes, top-down).
    pub const fn rgba(&self) -> &'a [u8] {
        self.rgba
    }

    /// Icon width in physical pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Icon height in physical pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Converts this icon's straight-alpha RGBA pixels into top-down straight-alpha BGRA bytes
    /// (`[B, G, R, A]`), suitable for a Windows top-down DIB (`biHeight < 0`).
    pub fn to_top_down_bgra(&self) -> Vec<u8> {
        rgba_to_top_down_bgra(self.rgba).unwrap_or_default()
    }

    /// Resamples this icon to `(target_width, target_height)` using premultiplied-alpha area
    /// averaging and returns top-down straight-alpha BGRA bytes (`[B, G, R, A]`).
    ///
    /// Returns `None` if either target dimension is zero or exceeds [`MAX_ICON_DIMENSION`].
    pub fn resize_to_top_down_bgra(&self, target_width: u32, target_height: u32) -> Option<Vec<u8>> {
        let out_len = expected_rgba_len(target_width, target_height)?;
        if self.width == target_width && self.height == target_height {
            return rgba_to_top_down_bgra(self.rgba);
        }
        let src_w = self.width as usize;
        let src_h = self.height as usize;
        let dst_w = target_width as usize;
        let dst_h = target_height as usize;
        let scale_x = src_w as f64 / dst_w as f64;
        let scale_y = src_h as f64 / dst_h as f64;

        let mut out = vec![0u8; out_len];
        for dy in 0..dst_h {
            let sy0 = dy as f64 * scale_y;
            let sy1 = (dy + 1) as f64 * scale_y;
            let iy0 = (sy0.floor() as usize).min(src_h - 1);
            let iy1 = ((sy1.ceil() as usize).saturating_sub(1)).clamp(iy0, src_h - 1);

            for dx in 0..dst_w {
                let sx0 = dx as f64 * scale_x;
                let sx1 = (dx + 1) as f64 * scale_x;
                let ix0 = (sx0.floor() as usize).min(src_w - 1);
                let ix1 = ((sx1.ceil() as usize).saturating_sub(1)).clamp(ix0, src_w - 1);

                let mut weight_sum = 0.0f64;
                let mut alpha_sum = 0.0f64;
                let mut r_pre = 0.0f64;
                let mut g_pre = 0.0f64;
                let mut b_pre = 0.0f64;

                for sy in iy0..=iy1 {
                    let wy = (sy1.min((sy + 1) as f64) - sy0.max(sy as f64)).max(0.0);
                    if wy <= 0.0 {
                        continue;
                    }
                    let row = sy * src_w;
                    for sx in ix0..=ix1 {
                        let wx = (sx1.min((sx + 1) as f64) - sx0.max(sx as f64)).max(0.0);
                        let w = wx * wy;
                        if w <= 0.0 {
                            continue;
                        }
                        let base = (row + sx) * 4;
                        let r = f64::from(self.rgba[base]);
                        let g = f64::from(self.rgba[base + 1]);
                        let b = f64::from(self.rgba[base + 2]);
                        let a = f64::from(self.rgba[base + 3]);
                        weight_sum += w;
                        alpha_sum += w * a;
                        let wa = w * a;
                        r_pre += wa * r;
                        g_pre += wa * g;
                        b_pre += wa * b;
                    }
                }

                let dst_base = (dy * dst_w + dx) * 4;
                if weight_sum > 0.0 {
                    let a_out = (alpha_sum / weight_sum).round().clamp(0.0, 255.0) as u8;
                    if alpha_sum > 0.0 && a_out > 0 {
                        let r_out = (r_pre / alpha_sum).round().clamp(0.0, 255.0) as u8;
                        let g_out = (g_pre / alpha_sum).round().clamp(0.0, 255.0) as u8;
                        let b_out = (b_pre / alpha_sum).round().clamp(0.0, 255.0) as u8;
                        out[dst_base] = b_out;
                        out[dst_base + 1] = g_out;
                        out[dst_base + 2] = r_out;
                        out[dst_base + 3] = a_out;
                    }
                }
            }
        }
        Some(out)
    }
}

/// Desired appearance of the application icon in a window's title bar.
///
/// Where supported by the host platform, this governs only the window's title-bar caption icon
/// while leaving taskbar, dock, and application-switcher icons in full color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TitleBarIcon<'a> {
    /// Display the standard embedded application icon in the window title bar.
    #[default]
    Default,
    /// Display a caller-supplied straight-alpha RGBA icon in the window title bar.
    Custom(RgbaIcon<'a>),
}

/// Validates icon dimensions and returns the exact byte length (`width * height * 4`).
pub(crate) fn expected_rgba_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_ICON_DIMENSION || height > MAX_ICON_DIMENSION {
        return None;
    }
    usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?.checked_mul(4)
}

/// Converts packed top-down straight-alpha RGBA bytes (`[R, G, B, A]`) into top-down straight-alpha
/// BGRA bytes (`[B, G, R, A]`) for a Windows top-down DIB (`biHeight < 0`).
///
/// Returns `None` if `rgba.len()` is not a multiple of 4.
pub fn rgba_to_top_down_bgra(rgba: &[u8]) -> Option<Vec<u8>> {
    let (pixels, remainder) = rgba.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let mut bgra = Vec::with_capacity(rgba.len());
    for &[r, g, b, a] in pixels {
        bgra.extend_from_slice(&[b, g, r, a]);
    }
    Some(bgra)
}

/// Scales a base small-icon metric `base_px` measured at `base_dpi` to `target_dpi`, rounding to
/// the nearest pixel and clamping to `1..=512`.
///
/// Used as a DPI-aware fallback on systems without `GetSystemMetricsForDpi`.
#[cfg(any(windows, test))]
pub(crate) fn scale_icon_metric(base_px: u32, base_dpi: u32, target_dpi: u32) -> u32 {
    if base_px == 0 || base_dpi == 0 || target_dpi == 0 {
        return 16;
    }
    let scaled = (u64::from(base_px) * u64::from(target_dpi) + u64::from(base_dpi) / 2) / u64::from(base_dpi);
    scaled.clamp(1, 512) as u32
}

/// Returns a WORD-aligned 1-bpp monochrome AND-mask buffer for a `width × height` top-down BGRA
/// icon, setting bit `1` (transparent) for every pixel with `alpha == 0` and `0` (opaque)
/// otherwise so transparency is preserved even if Windows falls back to the legacy AND mask.
#[cfg(any(windows, test))]
pub(crate) fn monochrome_mask_bytes(bgra: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let expected = expected_rgba_len(width, height)?;
    if bgra.len() != expected {
        return None;
    }
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    let row_bytes = w.div_ceil(16).checked_mul(2)?;
    let total = row_bytes.checked_mul(h)?;
    let mut mask = vec![0u8; total];
    for y in 0..h {
        let mask_row = y * row_bytes;
        let px_row = y * w;
        for x in 0..w {
            if bgra[(px_row + x) * 4 + 3] == 0 {
                mask[mask_row + (x >> 3)] |= 0x80u8 >> (x & 7);
            }
        }
    }
    Some(mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_icon_validates_dimensions_and_buffer_length() {
        let valid = [153u8, 0, 0, 255];
        let icon = RgbaIcon::new(&valid, 1, 1).expect("1x1 RGBA icon is valid");
        assert_eq!((icon.width(), icon.height()), (1, 1));
        assert_eq!(icon.rgba(), &valid);

        assert!(RgbaIcon::new(&[], 0, 1).is_none(), "zero width rejected");
        assert!(RgbaIcon::new(&[], 1, 0).is_none(), "zero height rejected");
        assert!(RgbaIcon::new(&valid[..3], 1, 1).is_none(), "short buffer rejected");
        assert!(RgbaIcon::new(&[0u8; 8], 1, 1).is_none(), "oversized buffer rejected");
        assert!(RgbaIcon::new(&valid, MAX_ICON_DIMENSION + 1, 1).is_none(), "dimension above cap rejected");
        assert!(RgbaIcon::new(&valid, u32::MAX, u32::MAX).is_none(), "overflowing dimensions rejected");
    }

    #[test]
    fn title_bar_icon_defaults_to_default_and_distinguishes_custom() {
        assert_eq!(TitleBarIcon::default(), TitleBarIcon::Default);
        let px = [153u8, 0, 0, 255];
        let icon = RgbaIcon::new(&px, 1, 1).unwrap();
        let custom = TitleBarIcon::Custom(icon);
        assert_ne!(custom, TitleBarIcon::Default);
    }

    #[test]
    fn rgba_to_bgra_swaps_red_and_blue_channels_and_preserves_green_and_alpha() {
        let rgba = [
            153, 0, 0, 255, // crimson: must stay red in BGRA ([0, 0, 153, 255]), never blue
            10, 20, 30, 128, // arbitrary translucent pixel
        ];
        let bgra = rgba_to_top_down_bgra(&rgba).expect("multiple of 4 bytes");
        assert_eq!(bgra, vec![0, 0, 153, 255, 30, 20, 10, 128]);
        assert!(rgba_to_top_down_bgra(&[1, 2, 3]).is_none(), "non-multiple-of-4 rejected");
    }

    #[test]
    fn resize_to_top_down_bgra_preserves_top_down_order_crimson_channel_and_alpha() {
        // 4x2 image: top row solid crimson (153, 0, 0, 255), bottom row transparent (0, 0, 0, 0).
        let mut rgba = Vec::with_capacity(4 * 2 * 4);
        for _ in 0..4 {
            rgba.extend_from_slice(&[153, 0, 0, 255]);
        }
        for _ in 0..4 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        }
        let icon = RgbaIcon::new(&rgba, 4, 2).unwrap();
        // Downsample to 2x2: top row must remain crimson (B=0, G=0, R=153, A=255), bottom transparent.
        let bgra = icon.resize_to_top_down_bgra(2, 2).expect("valid downsample");
        assert_eq!(bgra.len(), 2 * 2 * 4);
        assert_eq!(&bgra[0..4], &[0, 0, 153, 255], "top-left stays crimson in BGRA");
        assert_eq!(&bgra[4..8], &[0, 0, 153, 255], "top-right stays crimson in BGRA");
        assert_eq!(&bgra[8..12], &[0, 0, 0, 0], "bottom-left stays transparent");
        assert_eq!(&bgra[12..16], &[0, 0, 0, 0], "bottom-right stays transparent");

        // Downsample 4x2 to 1x1: premultiplied average should keep R=153, G=0, B=0 and A≈128.
        let single = icon.resize_to_top_down_bgra(1, 1).expect("1x1 downsample");
        assert_eq!(single[0], 0, "no blue bleed");
        assert_eq!(single[1], 0, "no green bleed");
        assert_eq!(single[2], 153, "unpremultiplied red stays 153");
        assert!((127..=128).contains(&single[3]), "alpha averages to ~50%: got {}", single[3]);

        assert!(icon.resize_to_top_down_bgra(0, 16).is_none());
        assert!(icon.resize_to_top_down_bgra(16, 0).is_none());
        assert!(icon.resize_to_top_down_bgra(MAX_ICON_DIMENSION + 1, 16).is_none());
    }

    #[test]
    fn scale_icon_metric_tracks_dpi_scaling_without_sticking_to_16px() {
        assert_eq!(scale_icon_metric(16, 96, 96), 16);
        assert_eq!(scale_icon_metric(16, 96, 120), 20);
        assert_eq!(scale_icon_metric(16, 96, 144), 24);
        assert_eq!(scale_icon_metric(16, 96, 192), 32);
        assert_eq!(scale_icon_metric(16, 96, 288), 48);
        assert!(scale_icon_metric(16, 96, 192) > scale_icon_metric(16, 96, 96));
    }

    #[test]
    fn monochrome_mask_bytes_aligns_rows_and_marks_transparent_pixels() {
        let opaque_16 = vec![255u8; 16 * 16 * 4];
        assert_eq!(monochrome_mask_bytes(&opaque_16, 16, 16).map(|v| v.len()), Some(32));
        assert!(monochrome_mask_bytes(&opaque_16, 16, 16).unwrap().iter().all(|&b| b == 0));

        let opaque_20 = vec![255u8; 20 * 20 * 4];
        assert_eq!(monochrome_mask_bytes(&opaque_20, 20, 20).map(|v| v.len()), Some(80));
        let opaque_24 = vec![255u8; 24 * 24 * 4];
        assert_eq!(monochrome_mask_bytes(&opaque_24, 24, 24).map(|v| v.len()), Some(96));
        let opaque_32 = vec![255u8; 32 * 32 * 4];
        assert_eq!(monochrome_mask_bytes(&opaque_32, 32, 32).map(|v| v.len()), Some(128));

        // 2x2 image: (0,0) transparent, (1,0) opaque, (0,1) opaque, (1,1) transparent.
        let mixed = [0, 0, 0, 0, 0, 0, 153, 255, 0, 0, 153, 255, 0, 0, 0, 0];
        let mask = monochrome_mask_bytes(&mixed, 2, 2).expect("valid 2x2 mask");
        assert_eq!(mask, vec![0b1000_0000, 0, 0b0100_0000, 0], "MSB-first AND-mask bits match alpha == 0");

        assert!(monochrome_mask_bytes(&[], 0, 16).is_none());
        assert!(monochrome_mask_bytes(&[0u8; 4], 2, 2).is_none(), "mismatched buffer length rejected");
    }
}
