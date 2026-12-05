//! The Core Graphics display calls that need `unsafe`: listing the active displays, and reading an image's pixels
//! without copying them a second time.

use objc2_core_graphics::{CGDataProvider, CGDirectDisplayID, CGError, CGGetActiveDisplayList, CGImage};

/// The largest `max` that [`active_displays`] accepts.
pub const MAX_DISPLAYS: usize = 1024;

/// The IDs of the active displays, at most `max` of them, or `None` when `max` is above [`MAX_DISPLAYS`] or Core
/// Graphics reports an error.
pub fn active_displays(max: usize) -> Option<Vec<CGDirectDisplayID>> {
    if max > MAX_DISPLAYS {
        return None;
    }
    let capacity = u32::try_from(max).ok()?;
    let mut ids: Vec<CGDirectDisplayID> = vec![0; max];
    let mut count = 0u32;
    // SAFETY: `ids` holds `capacity` writable IDs and `count` is a writable `u32`. Core Graphics writes at most
    // `capacity` IDs and the number it wrote.
    let result = unsafe { CGGetActiveDisplayList(capacity, ids.as_mut_ptr(), &mut count) };
    if result != CGError::Success {
        return None;
    }
    ids.truncate(usize::try_from(count).ok()?.min(max));
    Some(ids)
}

/// Calls `read` with the bytes of `image`'s pixels, or returns `None` when the image has no data provider or the
/// provider gives no data.
pub fn with_image_bytes<R>(image: &CGImage, read: impl FnOnce(&[u8]) -> R) -> Option<R> {
    let data = CGDataProvider::data(CGImage::data_provider(Some(image)).as_deref())?;
    // SAFETY: `CGDataProviderCopyData` returns a new immutable `CFData` that this function holds until `read`
    // returns, so nothing changes its bytes while the slice is borrowed.
    Some(read(unsafe { data.as_bytes_unchecked() }))
}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::CFData;
    use objc2_core_graphics::{CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGImageAlphaInfo, CGMainDisplayID};

    use super::*;

    /// The list holds the main display and no more IDs than asked for; a `max` above the limit is refused.
    #[test]
    fn active_displays_lists_the_main_display_within_max() {
        let all = active_displays(MAX_DISPLAYS).unwrap_or_default();
        assert!(all.contains(&CGMainDisplayID()), "{all:?}");
        // 0 is `kCGNullDirectDisplay`: an ID Core Graphics did not write.
        assert!(!all.contains(&0), "{all:?}");
        assert_eq!(active_displays(0), Some(Vec::new()));
        assert_eq!(active_displays(1).map(|ids| ids.len()), Some(1));
        assert_eq!(active_displays(MAX_DISPLAYS + 1), None);
        assert_eq!(active_displays(usize::MAX), None);
    }

    /// The bytes passed on are the image's own pixel rows, row padding included.
    #[test]
    fn image_bytes_are_the_pixels_of_the_image() {
        let pixels: Vec<u8> = (0u8..24).collect();
        let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(&pixels))).unwrap_or_else(|| panic!("no provider"));
        let space = CGColorSpace::new_device_rgb().unwrap_or_else(|| panic!("no color space"));
        // SAFETY: two rows of two RGBA pixels with 4 bytes of padding (12 bytes a row), 24 bytes in the provider, and a
        // null decode array.
        let image = unsafe {
            CGImage::new(
                2,
                2,
                8,
                32,
                12,
                Some(&space),
                CGBitmapInfo(CGImageAlphaInfo::PremultipliedLast.0),
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
        .unwrap_or_else(|| panic!("no image"));
        assert_eq!(with_image_bytes(&image, <[u8]>::to_vec), Some(pixels));
    }
}
