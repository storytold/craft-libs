mod noise;
mod spline;
mod spot_colors;
mod upsampling;

pub use noise::render_noise;
pub use spline::render_spline;
pub use spot_colors::render_spot_color;
pub use upsampling::upsample;

// Craft patch (tracked splines, tracked noise)
/// Records a buffer of `count` items, or returns an error if it exceeds the limit of `tracker`.
fn track<T>(
    tracker: Option<&jxl_grid::AllocTracker>,
    count: usize,
) -> crate::Result<Option<jxl_grid::AllocHandle>> {
    let bytes = count
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(jxl_frame::Error::OutOfMemory)?;
    let handle = tracker
        .map(|tracker| tracker.alloc::<u8>(bytes))
        .transpose()?;
    Ok(handle)
}
