//! Every frame of a WebP file, composited, with bounded memory (feature `frames`, through the
//! `image` crate's decoder). Each frame is a full RGBA8 picture of the canvas with its duration;
//! a still is one frame. The apps apply their own rules for short durations and for what a stop
//! means.
//!
//! The file is hostile: the canvas must fit [`FrameLimits::max_canvas_bytes`] before anything is
//! decoded; decoding then stops at [`FrameLimits::max_frames`] frames or [`FrameLimits::max_bytes`]
//! of kept pictures, or at the first damaged frame after the first, and [`Animation::stop`] says
//! which.
//!
//! shortcut: the limit and result types mirror `craft_gif::frames` rather than sharing one crate
//! (one crate per format); unify them if a third animated format needs the same loop.

use std::io::Cursor;

use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, ImageDecoder};

/// Caps on a frame decode. `#[non_exhaustive]`: start from [`FrameLimits::default`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameLimits {
    /// Most frames kept. Default 100,000.
    pub max_frames: usize,
    /// Most bytes of kept pictures (4 bytes a pixel each). Default 1 GiB.
    pub max_bytes: u64,
    /// Largest canvas (logical screen) in bytes at 4 bytes a pixel. Default 512 MiB. This is a
    /// pre-decode canvas check; image 0.25.10's WebP decoder does not enforce its working-buffer
    /// allocations through the `ImageDecoder::set_limits` hook.
    pub max_canvas_bytes: u64,
    /// Merge a frame identical to the one before into it (its delay added). Default off.
    pub merge_identical: bool,
}

impl Default for FrameLimits {
    fn default() -> Self {
        FrameLimits { max_frames: 100_000, max_bytes: 1 << 30, max_canvas_bytes: 512 << 20, merge_identical: false }
    }
}

/// One composited frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimFrame {
    /// Straight-alpha RGBA8 of the whole canvas, top row first.
    pub rgba: Vec<u8>,
    /// On-screen time in milliseconds as stored (0 for a still). With merging, the sum of the
    /// merged frames' delays.
    pub delay_ms: u32,
}

/// Why decoding stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Every frame was decoded.
    End,
    /// [`FrameLimits::max_frames`] frames were kept and more followed.
    FrameLimit,
    /// The next frame would have passed [`FrameLimits::max_bytes`].
    ByteLimit,
    /// A frame after the first could not be decoded (the message says why).
    Damaged(String),
}

/// A decoded animation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Animation {
    pub width: u32,
    pub height: u32,
    /// At least one frame.
    pub frames: Vec<AnimFrame>,
    pub stop: Stop,
}

/// Why nothing could be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// Not a WebP file, or the first frame does not decode.
    Malformed(String),
    /// A configured frame, retained-byte, or canvas budget cannot fit the first frame.
    LimitExceeded(String),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::Malformed(m) => write!(f, "WebP: {m}"),
            FrameError::LimitExceeded(m) => write!(f, "WebP exceeds a limit: {m}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Decodes the frames of a WebP file: every frame of an animation, composited, or the picture of
/// a still as one frame.
pub fn read_frames(bytes: &[u8], limits: &FrameLimits) -> Result<Animation, FrameError> {
    if limits.max_frames == 0 {
        return Err(FrameError::LimitExceeded("the frame limit is zero".into()));
    }
    let info = crate::scan(bytes, 0).ok_or_else(|| FrameError::Malformed("not a WebP file".into()))?;
    let canvas = u64::from(info.width) * u64::from(info.height) * 4;
    if canvas > limits.max_canvas_bytes {
        return Err(FrameError::LimitExceeded(format!("a {}x{} canvas is over {} bytes", info.width, info.height, limits.max_canvas_bytes)));
    }
    let malformed = |e: image::ImageError| FrameError::Malformed(e.to_string());
    let decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(malformed)?;
    let (width, height) = decoder.dimensions();
    // The scanner and decoder can interpret conflicting headers differently. Validate the
    // decoder's canvas before it is allowed to allocate a frame or working buffer.
    let decoder_canvas = u64::from(width) * u64::from(height) * 4;
    if decoder_canvas > limits.max_canvas_bytes {
        return Err(FrameError::LimitExceeded(format!("a {width}x{height} canvas is over {} bytes", limits.max_canvas_bytes)));
    }
    if (width, height) != (info.width, info.height) {
        return Err(FrameError::Malformed("conflicting canvas dimensions".into()));
    }
    if canvas > limits.max_bytes {
        return Err(FrameError::LimitExceeded(format!("the first frame needs {canvas} retained bytes but the limit is {}", limits.max_bytes)));
    }
    if !decoder.has_animation() {
        let mut rgba = vec![0u8; usize::try_from(canvas).map_err(|_| FrameError::LimitExceeded("canvas".into()))?];
        let alpha = decoder.color_type().has_alpha();
        if alpha {
            decoder.read_image(&mut rgba).map_err(malformed)?;
        } else {
            let mut rgb = vec![0u8; rgba.len() / 4 * 3];
            decoder.read_image(&mut rgb).map_err(malformed)?;
            for (d, s) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(rgb.as_chunks::<3>().0) {
                *d = [s[0], s[1], s[2], 255];
            }
        }
        return Ok(Animation { width, height, frames: vec![AnimFrame { rgba, delay_ms: 0 }], stop: Stop::End });
    }
    collect(width, height, decoder.into_frames(), crate::first_inconsistent_frame(bytes), limits)
}

const INCONSISTENT_FRAME: &str = "an animation frame's picture is not the size its frame header gives";

/// Keeps the frames `frames` yields under `limits`, taking frame `inconsistent` as damaged without decoding it.
fn collect(
    width: u32,
    height: u32,
    mut frames: image::Frames<'_>,
    inconsistent: Option<usize>,
    limits: &FrameLimits,
) -> Result<Animation, FrameError> {
    let frame_bytes = u64::from(width) * u64::from(height) * 4;
    let mut out: Vec<AnimFrame> = Vec::new();
    let mut stop = Stop::End;
    for i in 0usize.. {
        let next =
            if inconsistent == Some(i) { Some(Err(INCONSISTENT_FRAME.to_owned())) } else { frames.next().map(|f| f.map_err(|e| e.to_string())) };
        let frame = match next {
            None => break,
            Some(Ok(f)) => f,
            Some(Err(e)) if out.is_empty() => return Err(FrameError::Malformed(e)),
            Some(Err(e)) => {
                stop = Stop::Damaged(e);
                break;
            }
        };
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay_ms = numer.checked_div(denom).unwrap_or(0);
        let rgba = frame.into_buffer().into_raw();
        if limits.merge_identical
            && let Some(last) = out.last_mut()
            && last.rgba == rgba
        {
            last.delay_ms = last.delay_ms.saturating_add(delay_ms);
            continue;
        }
        if out.len() >= limits.max_frames {
            stop = Stop::FrameLimit;
            break;
        }
        if frame_bytes.saturating_mul(out.len() as u64 + 1) > limits.max_bytes {
            stop = Stop::ByteLimit;
            break;
        }
        out.push(AnimFrame { rgba, delay_ms });
    }
    if out.is_empty() {
        return Err(FrameError::Malformed("no frame".into()));
    }
    Ok(Animation { width, height, frames: out, stop })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use image::{ExtendedColorType, ImageEncoder, codecs::webp::WebPEncoder};

    fn vp8l(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut file = Vec::new();
        WebPEncoder::new_lossless(&mut file).write_image(&rgba.repeat((w * h) as usize), w, h, ExtendedColorType::Rgba8).unwrap();
        let at = file.windows(4).position(|c| c == b"VP8L").unwrap();
        let size = u32::from_le_bytes(file[at + 4..at + 8].try_into().unwrap()) as usize;
        file[at + 8..at + 8 + size].to_vec()
    }

    fn chunk(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = fourcc.to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    /// An animation of solid 3 × 2 lossless frames: (red level, duration in ms).
    fn anim(frames: &[(u8, u32)]) -> Vec<u8> {
        let u24 = |v: u32| [v as u8, (v >> 8) as u8, (v >> 16) as u8];
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &[0x12, 0, 0, 0, 2, 0, 0, 1, 0, 0]));
        body.extend(chunk(b"ANIM", &[0; 6]));
        for &(r, ms) in frames {
            let mut anmf = vec![0; 6];
            anmf.extend(u24(2));
            anmf.extend(u24(1));
            anmf.extend(u24(ms));
            anmf.push(0x02);
            anmf.extend(chunk(b"VP8L", &vp8l(3, 2, [r, 0, 0, 255])));
            body.extend(chunk(b"ANMF", &anmf));
        }
        let mut out = b"RIFF".to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    fn reds(a: &Animation) -> Vec<(u8, u32)> {
        a.frames.iter().map(|f| (f.rgba[0], f.delay_ms)).collect()
    }

    #[test]
    fn every_frame_with_its_duration() {
        let a = read_frames(&anim(&[(10, 50), (200, 100), (10, 0)]), &FrameLimits::default()).unwrap();
        assert_eq!((a.width, a.height, a.stop.clone()), (3, 2, Stop::End));
        assert_eq!(reds(&a), [(10, 50), (200, 100), (10, 0)]);
    }

    #[test]
    fn a_still_is_one_frame() {
        let mut file = Vec::new();
        WebPEncoder::new_lossless(&mut file).write_image(&[1, 2, 3, 255].repeat(6), 3, 2, ExtendedColorType::Rgba8).unwrap();
        let limits = FrameLimits { max_frames: 1, max_bytes: 3 * 2 * 4, ..FrameLimits::default() };
        let a = read_frames(&file, &limits).unwrap();
        assert_eq!((a.frames.len(), a.frames[0].delay_ms, &a.frames[0].rgba[..4]), (1, 0, &[1, 2, 3, 255][..]));
        let mut rgb = Vec::new();
        WebPEncoder::new_lossless(&mut rgb).write_image(&[9, 8, 7].repeat(6), 3, 2, ExtendedColorType::Rgb8).unwrap();
        assert_eq!(&read_frames(&rgb, &FrameLimits::default()).unwrap().frames[0].rgba[..8], &[9, 8, 7, 255, 9, 8, 7, 255]);
    }

    #[test]
    fn initial_frame_budgets_apply_to_still_and_animated_webp() {
        let mut still = Vec::new();
        WebPEncoder::new_lossless(&mut still).write_image(&[10, 0, 0].repeat(6), 3, 2, ExtendedColorType::Rgb8).unwrap();
        let animation = anim(&[(10, 50), (200, 100)]);
        let first_frame_bytes = 3 * 2 * 4;
        let refusing_limits =
            [FrameLimits { max_frames: 0, ..FrameLimits::default() }, FrameLimits { max_bytes: first_frame_bytes - 1, ..FrameLimits::default() }];
        let refused =
            [&still, &animation].map(|bytes| refusing_limits.map(|limits| matches!(read_frames(bytes, &limits), Err(FrameError::LimitExceeded(_)))));
        assert_eq!(refused, [[true, true], [true, true]], "both budgets must report limit errors for still and animated WebP");

        let limits = FrameLimits { max_bytes: first_frame_bytes, ..FrameLimits::default() };
        for (bytes, expected_delay, stop) in [(&still, 0, Stop::End), (&animation, 50, Stop::ByteLimit)] {
            let decoded = read_frames(bytes, &limits).unwrap();
            assert_eq!(reds(&decoded), [(10, expected_delay)]);
            assert_eq!(decoded.stop, stop);
        }
    }

    #[test]
    fn identical_frames_merge_when_asked() {
        let bytes = anim(&[(10, 50), (10, 70), (200, 10), (200, 10), (10, 20)]);
        let merged = read_frames(&bytes, &FrameLimits { merge_identical: true, ..FrameLimits::default() }).unwrap();
        assert_eq!(reds(&merged), [(10, 120), (200, 20), (10, 20)]);
    }

    #[test]
    fn limits_stop_and_say_why() {
        let bytes = anim(&[(1, 10), (2, 10), (3, 10)]);
        let a = read_frames(&bytes, &FrameLimits { max_frames: 2, ..FrameLimits::default() }).unwrap();
        assert_eq!((a.frames.len(), a.stop), (2, Stop::FrameLimit));
        let a = read_frames(&bytes, &FrameLimits { max_bytes: 48, ..FrameLimits::default() }).unwrap();
        assert_eq!((a.frames.len(), a.stop), (2, Stop::ByteLimit));
        assert!(matches!(read_frames(&bytes, &FrameLimits { max_canvas_bytes: 23, ..FrameLimits::default() }), Err(FrameError::LimitExceeded(_))));
        assert!(read_frames(&bytes, &FrameLimits { max_canvas_bytes: 24, ..FrameLimits::default() }).is_ok());
    }

    #[test]
    fn conflicting_canvas_is_rejected_before_frame_decode() {
        let mut bytes = anim(&[(1, 10), (2, 10)]);
        // The decoder uses the first VP8X, while the scanner sees the last one.
        // A tiny limit makes this an ordering test without allocating a huge frame.
        let second = chunk(b"VP8X", &[0x12, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        bytes.splice(30..30, second);
        let size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        assert!(matches!(read_frames(&bytes, &FrameLimits { max_canvas_bytes: 4, ..FrameLimits::default() }), Err(FrameError::LimitExceeded(_))));
        assert!(
            matches!(read_frames(&bytes, &FrameLimits::default()), Err(FrameError::Malformed(message)) if message.contains("conflicting canvas"))
        );
    }

    /// `anim`'s 3 x 2 canvas with one more frame: an `ALPH` chunk of opaque raw alpha, then `picture` under `fourcc`.
    fn with_alpha_frame(mut file: Vec<u8>, fourcc: &[u8; 4], picture: &[u8]) -> Vec<u8> {
        let mut anmf = vec![0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 0, 0, 10, 0, 0, 0x02];
        anmf.extend(chunk(b"ALPH", &[0, 255, 255, 255, 255, 255, 255]));
        anmf.extend(chunk(fourcc, picture));
        file.extend(chunk(b"ANMF", &anmf));
        let size = (file.len() - 8) as u32;
        file[4..8].copy_from_slice(&size.to_le_bytes());
        file
    }

    /// A frame with alpha whose picture is not the size of its header panicked in the decoder. It is refused like any
    /// other damaged frame.
    #[test]
    fn a_frame_with_alpha_that_is_not_its_headers_size_is_refused() {
        // A VP8 key frame header (RFC 6386 9.1) for a picture of w x h, then partition bytes.
        let key = |w: u8, h: u8| [&[0x10, 0x02, 0x00, 0x9D, 0x01, 0x2A, w, 0, h, 0][..], &[0; 64][..]].concat();
        let mut inter = key(3, 2);
        inter[0] |= 1;
        assert_eq!(read_frames(&with_alpha_frame(anim(&[(1, 10)]), b"VP8 ", &key(3, 2)), &FrameLimits::default()).unwrap().stop, Stop::End);
        for (what, fourcc, picture) in [("larger", b"VP8 ", key(40, 30)), ("renamed", b"ABCD", key(40, 30)), ("not a key frame", b"VP8 ", inter)] {
            let later = read_frames(&with_alpha_frame(anim(&[(1, 10)]), fourcc, &picture), &FrameLimits::default()).unwrap();
            assert_eq!(reds(&later), [(1, 10)], "{what}: the frame before it is kept");
            assert!(matches!(later.stop, Stop::Damaged(_)), "{what}: {:?}", later.stop);
            let first = read_frames(&with_alpha_frame(anim(&[]), fourcc, &picture), &FrameLimits::default());
            assert!(matches!(first, Err(FrameError::Malformed(_))), "{what}: {first:?}");
        }
    }

    #[test]
    fn damage_and_hostile_input() {
        let bytes = anim(&[(1, 10), (2, 10), (3, 10)]);
        // The third frame's picture cut short: the two before it are kept.
        let a = read_frames(&bytes[..bytes.len() - 4], &FrameLimits::default());
        let a = a.unwrap();
        assert_eq!(reds(&a), [(1, 10), (2, 10)]);
        assert!(matches!(a.stop, Stop::Damaged(_)), "{:?}", a.stop);
        for n in 0..bytes.len() {
            let _ = read_frames(&bytes[..n], &FrameLimits::default());
        }
        assert!(matches!(read_frames(b"RIFF\0\0\0\0WAVE", &FrameLimits::default()), Err(FrameError::Malformed(_))));
        // A huge canvas declared over a few bytes is refused before decoding.
        let mut big = bytes.clone();
        big[24..27].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
        big[27..30].copy_from_slice(&[0xFF, 0xFF, 0x0F]);
        assert!(matches!(read_frames(&big, &FrameLimits::default()), Err(FrameError::LimitExceeded(_))));
    }
}
