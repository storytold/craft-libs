//! Every frame of an animated GIF. [`crate::decode`] keeps the first frame only; this walks the
//! whole animation for callers that can hold it (video layers).
//!
//! The `image` crate composites each frame onto the logical screen and applies the disposal
//! methods, so every returned frame is a full, self-contained picture.

use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, ImageDecoder};

use crate::Format;
use crate::error::CodecError;
use crate::image::{ChannelLayout, DecodeWarning, Image};
use crate::options::DecodeOptions;

/// Most frames one GIF (or animated WebP) may yield. Frames are held in memory, and a tiny
/// canvas could otherwise ask for millions of them while staying inside the byte budget.
pub const MAX_GIF_FRAMES: usize = 100_000;

/// One composited frame of an animation and how long it stays on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationFrame {
    pub image: Image,
    /// On-screen time in milliseconds. GIF counts in hundredths of a second, so there this is a
    /// multiple of 10 (0 when the file gives none); WebP counts in milliseconds.
    pub delay_ms: u32,
}

/// Decodes every frame of a GIF, each as a full RGBA8 image of the logical screen size.
///
/// The first frame must decode. If a later frame is damaged the frames before it are returned
/// and the first one carries [`DecodeWarning::Truncated`]. Dimensions, the frame count
/// ([`MAX_GIF_FRAMES`]) and the total decoded bytes are checked against `opts.limits` before
/// each frame is kept.
pub fn decode(bytes: &[u8], opts: &DecodeOptions) -> Result<Vec<AnimationFrame>, CodecError> {
    let limits = &opts.limits;
    let mut out: Vec<AnimationFrame> = Vec::new();
    let mut kept = 0u64;
    let damaged = for_each_frame(bytes, opts, |frame| {
        // Every frame is held until the end, so the whole animation counts against the budget.
        kept = kept.saturating_add(frame.image.data().len() as u64);
        if kept > limits.max_alloc {
            return Err(CodecError::LimitExceeded(format!("{} frames exceed max_alloc {}", out.len() + 1, limits.max_alloc)));
        }
        out.push(frame);
        Ok(())
    })?;
    if damaged && let Some(first) = out.first_mut() {
        first.image.warnings.push(DecodeWarning::Truncated { format: Format::Gif });
    }
    Ok(out)
}

/// Hands each frame of a GIF to `each` as it is composited, keeping none: a caller that consumes
/// frames one at a time (a video layer's cache, a thumbnail pass) holds one frame, not the whole
/// animation. The frame count ([`MAX_GIF_FRAMES`]) and the dimensions are checked as in [`decode`];
/// the byte budget bounds one frame, as nothing is retained here. The first frame must decode; the
/// result is `true` when a later frame was damaged and the walk stopped before it. An error from
/// `each` ends the walk and is returned.
pub fn for_each_frame(
    bytes: &[u8],
    opts: &DecodeOptions,
    mut each: impl FnMut(AnimationFrame) -> Result<(), CodecError>,
) -> Result<bool, CodecError> {
    let limits = &opts.limits;
    let map = |e: image::ImageError| match e {
        image::ImageError::Limits(l) => CodecError::LimitExceeded(l.to_string()),
        image::ImageError::Unsupported(u) => CodecError::unsupported(Format::Gif, u.to_string()),
        e => CodecError::malformed(Format::Gif, e),
    };
    let mut decoder = GifDecoder::new(Cursor::new(bytes)).map_err(map)?;
    let mut il = image::Limits::default();
    il.max_image_width = Some(limits.max_width);
    il.max_image_height = Some(limits.max_height);
    il.max_alloc = Some(limits.max_alloc);
    decoder.set_limits(il).map_err(map)?;
    let (w, h) = decoder.dimensions();
    limits.check_bytes(w, h, 4)?;
    // The backend initializes the whole logical screen before it reads the first frame, so the
    // same file-size plausibility as the first-frame decode applies before iterating (#8597).
    super::via_image::gif_plausible(bytes, w, h, 4)?;

    for (count, frame) in decoder.into_frames().enumerate() {
        let frame = match frame {
            Ok(f) => f,
            Err(e) if count == 0 => return Err(map(e)),
            Err(_) => return Ok(true),
        };
        if count >= MAX_GIF_FRAMES {
            return Err(CodecError::LimitExceeded(format!("more than {MAX_GIF_FRAMES} frames")));
        }
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay_ms = numer.checked_div(denom).unwrap_or(0);
        let rgba = frame.into_buffer();
        each(AnimationFrame { image: Image::from_u8(w, h, ChannelLayout::Rgba, rgba.into_raw())?, delay_ms })?;
    }
    Ok(false)
}
