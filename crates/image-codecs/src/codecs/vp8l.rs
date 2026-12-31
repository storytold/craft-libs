//! A clean-room VP8L encoder: the lossless WebP bitstream, implemented from RFC 9649
//! ("WebP Image Format", §3-§5 on the lossless format and §2.7.1.2 on the `ALPH` chunk).
//!
//! What it writes, at one fixed effort:
//!
//! * the subtract-green transform (not for an alpha plane, which lives in green alone);
//! * the predictor transform with the best of 6 of the 14 predictors per 32 × 32 tile
//!   ([`predict`]);
//! * LZ77 backward references from a hash-chain matcher that tries the left and upper
//!   neighbours first and searches the chain less often where nothing repeats, with the 2-D
//!   neighbour distance codes ([`backref`]);
//! * a color cache whose size is picked from a few candidates by estimated coded size, used
//!   only where it saves a noticeable share;
//! * one group of length-limited canonical Huffman codes for the whole image ([`entropy`],
//!   [`huffman`]).
//!
//! It leaves out the cross-color and color-indexing (palette) transforms and meta prefix codes
//! (per-region Huffman codes). The per-tile prediction, the match search and the color cache
//! choice run in parallel on native targets, cut into pieces fixed by the image size alone, so
//! the bytes do not depend on the number of threads. The source is read row by row. The buffers
//! that grow with the whole image are the residual image, the match lists of all pieces (up to
//! one 12-byte reference per 4 pixels) and, with a color cache, the pieces' cache-hit bitmaps
//! (1 bit per pixel).

mod backref;
mod bits;
mod entropy;
mod huffman;
mod predict;

use crate::Format;
use crate::error::CodecError;
use bits::BitWriter;

/// Asked before each fallible allocation of the encoder; tests answer no to reach the error paths.
#[cfg(not(test))]
fn may_allocate() -> bool {
    true
}

#[cfg(test)]
fn may_allocate() -> bool {
    tests::may_allocate()
}

fn alloc_zeroed<T: Copy + Default>(len: usize) -> Result<Vec<T>, CodecError> {
    if !may_allocate() {
        return Err(CodecError::LimitExceeded(format!("cannot allocate {len} elements for the image")));
    }
    crate::options::alloc_zeroed(len)
}

/// The largest width or height a VP8L header can hold (14 bits, plus one).
const MAX_SIDE: u32 = 16384;
const SIGNATURE: u32 = 0x2f;
const TRANSFORM_PREDICTOR: u32 = 0;
const TRANSFORM_SUBTRACT_GREEN: u32 = 2;

/// The pixels to code.
#[derive(Clone, Copy)]
enum Pixels<'a> {
    /// Interleaved 8-bit samples, 1 (gray), 2 (gray, alpha), 3 (RGB) or 4 (RGBA) per pixel,
    /// coded with subtract-green.
    Color { data: &'a [u8], channels: usize },
    /// An alpha plane, carried in green as the `ALPH` chunk wants; the other channels are
    /// constant (opaque black), so they cost nothing.
    Alpha(&'a [u8]),
}

impl Pixels<'_> {
    /// Row `y` as ARGB bytes in memory order (blue, green, red, alpha), subtract-green applied
    /// to color.
    fn argb_row(self, y: usize, w: usize, out: &mut [u8]) {
        let px = out.as_chunks_mut::<4>().0.iter_mut();
        match self {
            Pixels::Alpha(a) => px.zip(&a[y * w..(y + 1) * w]).for_each(|(o, &a)| *o = [0, a, 0, 255]),
            Pixels::Color { data, channels } => {
                let row = &data[y * w * channels..(y + 1) * w * channels];
                match channels {
                    1 => px.zip(row).for_each(|(o, &g)| *o = [0, g, 0, 255]),
                    2 => px.zip(row.as_chunks::<2>().0).for_each(|(o, &[g, a])| *o = [0, g, 0, a]),
                    3 => px
                        .zip(row.as_chunks::<3>().0)
                        .for_each(|(o, &[r, g, b])| *o = subtract_green(u32::from_le_bytes([r, g, b, 255])).to_le_bytes()),
                    _ => px.zip(row.as_chunks::<4>().0).for_each(|(o, &p)| *o = subtract_green(u32::from_le_bytes(p)).to_le_bytes()),
                }
            }
        }
    }
}

/// RGBA bytes read as a little-endian `u32` to blue, green, red, alpha bytes with green
/// subtracted from red and blue, in whole-word arithmetic so a row converts in vector lanes.
#[inline]
fn subtract_green(rgba: u32) -> u32 {
    // Swap red (byte 0) and blue (byte 2).
    let bgra = (rgba & 0xff00_ff00) | ((rgba >> 16) & 0xff) | ((rgba & 0xff) << 16);
    let green = ((rgba >> 8) & 0xff) * 0x0001_0001;
    // A one above each of bytes 0 and 2 absorbs their borrow, so each wraps on its own.
    let diff = ((bgra & 0x00ff_00ff) | 0x0100_0100).wrapping_sub(green) & 0x00ff_00ff;
    diff | (bgra & 0xff00_ff00)
}

/// Choices the encoder normally makes itself; tests pin them to reach every path.
#[derive(Clone, Copy, Default)]
struct Tuning {
    /// One predictor for every tile.
    predictor: Option<u8>,
    /// The color cache size in bits (0: none).
    cache_bits: Option<u32>,
}

fn check_size(w: u32, h: u32) -> Result<(usize, usize), CodecError> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(CodecError::encode(Format::WebP, format!("lossless WebP holds 1 to {MAX_SIDE} pixels per side, not {w}x{h}")));
    }
    Ok((w as usize, h as usize))
}

/// A `VP8L` chunk's payload for `w × h` pixels of 8-bit samples, `channels` (1 to 4) per pixel:
/// gray, gray with alpha, RGB or RGBA. The header's alpha hint is set for layouts with alpha.
pub(crate) fn encode(data: &[u8], channels: usize, w: u32, h: u32) -> Result<Vec<u8>, CodecError> {
    encode_tuned(data, channels, w, h, Tuning::default())
}

fn encode_tuned(data: &[u8], channels: usize, w: u32, h: u32, tuning: Tuning) -> Result<Vec<u8>, CodecError> {
    let (wu, hu) = check_size(w, h)?;
    if !(1..=4).contains(&channels) || data.len() != wu * hu * channels {
        return Err(CodecError::encode(Format::WebP, "pixel data does not match the size"));
    }
    let mut bw = BitWriter::new();
    bw.put(SIGNATURE, 8);
    bw.put(w - 1, 14);
    bw.put(h - 1, 14);
    bw.put(u32::from(channels.is_multiple_of(2)), 1);
    // Version 0.
    bw.put(0, 3);
    bw.put(1, 1);
    bw.put(TRANSFORM_SUBTRACT_GREEN, 2);
    write_predicted(&mut bw, Pixels::Color { data, channels }, wu, hu, tuning)?;
    bw.finish()
}

/// An `ALPH` chunk's lossless bitstream for a `w × h` alpha plane: the VP8L image stream
/// without the VP8L header (the chunk's own header byte is the caller's).
pub(crate) fn encode_alpha(alpha: &[u8], w: u32, h: u32) -> Result<Vec<u8>, CodecError> {
    let (wu, hu) = check_size(w, h)?;
    if alpha.len() != wu * hu {
        return Err(CodecError::encode(Format::WebP, "alpha plane does not match the size"));
    }
    let mut bw = BitWriter::new();
    write_predicted(&mut bw, Pixels::Alpha(alpha), wu, hu, Tuning::default())?;
    bw.finish()
}

/// The predictor transform (with its sub-image of per-tile predictors), the end of the
/// transforms, then the residuals as the main image.
fn write_predicted(bw: &mut BitWriter, src: Pixels<'_>, w: usize, h: usize, tuning: Tuning) -> Result<(), CodecError> {
    let res = predict::residuals(src, w, h, tuning.predictor)?;
    bw.put(1, 1);
    bw.put(TRANSFORM_PREDICTOR, 2);
    bw.put(predict::TILE_BITS - 2, 3);
    entropy::write_image(bw, &res.modes, res.tiles_x, false, None)?;
    bw.put(0, 1);
    entropy::write_image(bw, &res.px, w, true, tuning.cache_bits)
}

/// `f` over pieces of `items` of `chunk` elements, with each piece's index; in parallel on
/// native targets, one after another on wasm32, where this crate has no Rayon.
#[cfg(not(target_arch = "wasm32"))]
fn par_chunks_map<T: Send, R: Send>(items: &mut [T], chunk: usize, f: impl Fn(usize, &mut [T]) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    items.par_chunks_mut(chunk).enumerate().map(|(i, c)| f(i, c)).collect()
}

#[cfg(target_arch = "wasm32")]
fn par_chunks_map<T: Send, R: Send>(items: &mut [T], chunk: usize, f: impl Fn(usize, &mut [T]) -> R + Sync + Send) -> Vec<R> {
    items.chunks_mut(chunk).enumerate().map(|(i, c)| f(i, c)).collect()
}

/// `f` over `items`, each with its index; in parallel on native targets.
#[cfg(not(target_arch = "wasm32"))]
fn par_map_owned<T: Send, R: Send>(items: Vec<T>, f: impl Fn(usize, T) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    items.into_par_iter().enumerate().map(|(i, t)| f(i, t)).collect()
}

#[cfg(target_arch = "wasm32")]
fn par_map_owned<T: Send, R: Send>(items: Vec<T>, f: impl Fn(usize, T) -> R + Sync + Send) -> Vec<R> {
    items.into_iter().enumerate().map(|(i, t)| f(i, t)).collect()
}

/// `f` over `0..n`; in parallel on native targets.
#[cfg(not(target_arch = "wasm32"))]
fn par_map<R: Send>(n: usize, f: impl Fn(usize) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    (0..n).into_par_iter().map(f).collect()
}

#[cfg(target_arch = "wasm32")]
fn par_map<R: Send>(n: usize, f: impl Fn(usize) -> R + Sync + Send) -> Vec<R> {
    (0..n).map(f).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How many more allocations this thread may make before one is refused; `None` refuses
        /// none.
        static ALLOWED: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    }

    pub(super) fn may_allocate() -> bool {
        match ALLOWED.get() {
            None => true,
            Some(left) => {
                ALLOWED.set(left.checked_sub(1));
                left > 0
            }
        }
    }

    /// Wraps a VP8L payload in the simple container and decodes it with `image-webp`, as RGBA
    /// when the header says alpha, else RGB.
    pub(super) fn decode(payload: &[u8]) -> Vec<u8> {
        let mut file = b"RIFF".to_vec();
        file.extend_from_slice(&(payload.len() as u32 + 12 + payload.len() as u32 % 2).to_le_bytes());
        file.extend_from_slice(b"WEBPVP8L");
        file.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        file.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            file.push(0);
        }
        let mut dec = image_webp::WebPDecoder::new(std::io::Cursor::new(&file[..])).expect("header");
        let mut out = vec![0u8; dec.output_buffer_size().expect("size")];
        dec.read_image(&mut out).expect("pixels");
        out
    }

    /// Rough RGBA content: a gradient with xorshift noise and a few repeated blocks, so every
    /// predictor, literals and backward references all occur.
    fn content(w: usize, h: usize) -> Vec<u8> {
        let mut s = 0x9E37_79B9u32;
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                let n = (s & 15) as usize;
                let block = (x / 8 + y / 8) % 3 == 0;
                let v = if block {
                    [(x % 8 * 30) as u8, (y % 8 * 30) as u8, 77, 255]
                } else {
                    [(x * 3 + n) as u8, (y * 2 + n) as u8, (x + y) as u8, (255 - n * 9) as u8]
                };
                out.extend_from_slice(&v);
            }
        }
        out
    }

    /// Each of the 14 predictors, forced on every tile, and each color cache size the encoder
    /// picks from, must decode to the source exactly; sizes cut tiles at both edges.
    #[test]
    fn every_predictor_and_cache_size_decodes_exactly() {
        let (w, h) = (45usize, 37usize);
        let src = content(w, h);
        for mode in 0..14u8 {
            let payload = encode_tuned(&src, 4, w as u32, h as u32, Tuning { predictor: Some(mode), cache_bits: Some(0) }).unwrap();
            assert_eq!(decode(&payload), src, "predictor {mode}");
        }
        for bits in entropy::CACHE_CANDIDATES {
            let payload = encode_tuned(&src, 4, w as u32, h as u32, Tuning { predictor: None, cache_bits: Some(bits) }).unwrap();
            assert_eq!(decode(&payload), src, "cache bits {bits}");
        }
    }

    /// A color cache across match-search pieces: the last piece (the last row) must start from
    /// the cache the decoder has filled by then. Its black pixels predict to residual 0, which
    /// an empty start cache would code as a hit in slot 0, while the decoder's slot 0 still
    /// holds an earlier noise pixel.
    #[test]
    fn the_color_cache_carries_across_pieces() {
        let (w, h) = (1024usize, backref::PIECE / 1024 + 1);
        let mut s = 0x2545_F491u32;
        let mut src = Vec::with_capacity(w * h * 4);
        for i in 0..w * h {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let black = i / w == h - 1 && i % w >= 1;
            src.extend_from_slice(&if black { [0, 0, 0, 255] } else { s.to_le_bytes() });
        }
        let payload = encode_tuned(&src, 4, w as u32, h as u32, Tuning { predictor: Some(0), cache_bits: Some(10) }).unwrap();
        assert!(decode(&payload) == src);
    }

    /// Runs `f` with all of the encoder's work on one thread.
    #[cfg(not(target_arch = "wasm32"))]
    fn on_one_worker(f: impl FnOnce() + Send) {
        rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap().install(f);
    }

    #[cfg(target_arch = "wasm32")]
    fn on_one_worker(f: impl FnOnce() + Send) {
        f();
    }

    /// Refuses each allocation of the encoder in turn, the later ones succeeding: a lossless
    /// export must return `LimitExceeded`, and a lossy one must store its alpha plane raw. One
    /// worker thread, so the parallel pieces see the thread-local refusal.
    #[test]
    fn every_refused_allocation_is_an_error_or_raw_alpha() {
        use crate::{ChannelLayout, EncodeOptions, Image};
        let (w, h) = (96u32, 70u32);
        let mut src = content(w as usize, h as usize);
        // An alpha plane that compresses, so only a refusal leaves it raw.
        for (i, px) in src.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[3] = (i / w as usize) as u8;
        }
        let plane: Vec<u8> = src.iter().skip(3).step_by(4).copied().collect();
        let img = Image::from_u8(w, h, ChannelLayout::Rgba, src).unwrap();
        on_one_worker(|| {
            for lossless in [true, false] {
                let opts = EncodeOptions { webp_lossless: lossless, ..Default::default() };
                for allowed in 0.. {
                    ALLOWED.set(Some(allowed));
                    let result = crate::encode(&img, Format::WebP, &opts);
                    let refused = ALLOWED.replace(None).is_none();
                    if !refused {
                        assert!(allowed > 0, "the encoder reached no refusal point");
                        result.unwrap();
                        break;
                    }
                    if lossless {
                        assert!(matches!(result, Err(CodecError::LimitExceeded(_))), "allocation {allowed}: {result:?}");
                    } else {
                        let file = result.unwrap_or_else(|e| panic!("allocation {allowed}: {e}"));
                        let at = file.windows(4).position(|id| id == b"ALPH").unwrap();
                        assert_eq!(file[at + 8], 0, "allocation {allowed}: raw method");
                        assert!(file[at + 9..at + 9 + plane.len()] == plane[..], "allocation {allowed}: alpha differs");
                    }
                }
            }
        });
    }

    /// The bytes must not depend on the number of threads: the match search is cut into pieces
    /// fixed by the image size (this image needs several), not by the workers.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn output_does_not_depend_on_the_thread_count() {
        let (w, h) = (1030usize, 1024usize);
        let src = content(w, h);
        let run = |threads| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            pool.install(|| encode(&src, 4, w as u32, h as u32).unwrap())
        };
        assert!(run(1) == run(4));
    }
}
