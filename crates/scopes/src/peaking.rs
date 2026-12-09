//! Focus peaking: which samples of a frame sit on a sharp edge, for a UI that paints them over the
//! picture. The edge measure is a 3 × 3 Sobel gradient of the display-encoded luma (0..1), with the
//! frame's edge repeated outward, against [`threshold`] for a sensitivity of 0..=100.
//!
//! Luma is Y' = 0.2126 R' + 0.7152 G' + 0.0722 B' (BT.709 weights) for an RGBA8 frame, and the Y'
//! plane, normalized with the frame's range, for an NV12 frame. Every sample is used (no
//! decimation), so a crop of a frame marks the same samples as the whole frame away from the
//! crop's own border.
//!
//! [`Peaking::fill`] keeps its luma buffer between frames: after the first frame of a size it does
//! not allocate. [`Peaking::is_edge`] only reads, so a caller may test rows in parallel.
//!
//! The luma buffer is one `f32` per sample, so a frame costs 4 bytes per sample on top of the
//! frame itself. [`Peaking::fill`] refuses a frame of more than [`Peaking::max_samples`] samples
//! ([`MAX_SAMPLES`] by default, 512 MiB of luma) and reports a failed allocation as an error
//! instead of aborting.

use std::fmt;

use craft_color::normalize_y;

use crate::frame::{Frame, FrameError};

/// The most samples [`Peaking`] reads from one frame by default: 2^27 (a 16384 × 8192 frame),
/// 512 MiB of luma.
pub const MAX_SAMPLES: usize = 1 << 27;

/// Why [`Peaking::fill`] refused a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeakingError {
    /// The frame's planes don't hold it ([`Frame::validate`]).
    Frame(FrameError),
    /// The frame has more samples than [`Peaking::max_samples`].
    TooManySamples {
        /// Width × height of the frame.
        samples: usize,
        /// The limit it passed.
        max: usize,
    },
    /// The luma buffer could not be allocated.
    OutOfMemory {
        /// Bytes asked for.
        bytes: usize,
    },
}

impl fmt::Display for PeakingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PeakingError::Frame(e) => e.fmt(f),
            PeakingError::TooManySamples { samples, max } => write!(f, "focus peaking reads at most {max} samples; the frame has {samples}"),
            PeakingError::OutOfMemory { bytes } => write!(f, "no memory for focus peaking's {bytes}-byte luma buffer"),
        }
    }
}

impl std::error::Error for PeakingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PeakingError::Frame(e) => Some(e),
            _ => None,
        }
    }
}

impl From<FrameError> for PeakingError {
    fn from(e: FrameError) -> Self {
        PeakingError::Frame(e)
    }
}

/// The Sobel gradient magnitude above which a sample is on an edge, for sensitivity `s`
/// (0..=100, higher marks softer edges; larger values count as 100): 1.0 at 0 (a hard step of a
/// quarter of the range), 0.05 at 100 (faint texture), geometric in between.
pub fn threshold(s: u8) -> f32 {
    0.05_f32.powf(f32::from(s.min(100)) / 100.0)
}

/// A frame's luma and a threshold, ready to answer [`Peaking::is_edge`].
#[derive(Clone, Debug)]
pub struct Peaking {
    width: usize,
    height: usize,
    luma: Vec<f32>,
    threshold2: f32,
    max_samples: usize,
}

impl Default for Peaking {
    fn default() -> Self {
        Peaking::with_max_samples(MAX_SAMPLES)
    }
}

impl Peaking {
    /// An empty reader that refuses frames of more than `max_samples` samples.
    pub fn with_max_samples(max_samples: usize) -> Self {
        Peaking { width: 0, height: 0, luma: Vec::new(), threshold2: 0.0, max_samples }
    }

    /// The most samples (width × height) [`Peaking::fill`] accepts.
    pub fn max_samples(&self) -> usize {
        self.max_samples
    }

    /// Reads `frame`'s luma and the threshold for `sensitivity`. A refused frame (invalid, over
    /// [`Peaking::max_samples`], or no memory for its luma) leaves no samples, so nothing is an
    /// edge.
    pub fn fill(&mut self, frame: &Frame<'_>, sensitivity: u8) -> Result<(), PeakingError> {
        self.width = 0;
        self.height = 0;
        self.luma.clear();
        let t = threshold(sensitivity);
        self.threshold2 = t * t;
        frame.validate()?;
        let (w, h) = (frame.width(), frame.height());
        if w == 0 || h == 0 {
            return Ok(());
        }
        let n = w.checked_mul(h).ok_or(FrameError::TooLarge)?;
        if n > self.max_samples {
            return Err(PeakingError::TooManySamples { samples: n, max: self.max_samples });
        }
        self.luma.try_reserve_exact(n).map_err(|_| PeakingError::OutOfMemory { bytes: n.saturating_mul(size_of::<f32>()) })?;
        match *frame {
            Frame::Rgba8 { stride, data, .. } => {
                for y in 0..h {
                    let row = &data[y * stride..y * stride + w * 4];
                    let (px, _) = row.as_chunks::<4>();
                    self.luma.extend(px.iter().map(|p| (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) / 255.0));
                }
            }
            Frame::Nv12 { y: plane, y_stride, range, .. } => {
                let lut: [f32; 256] = std::array::from_fn(|i| normalize_y(i as u32, 8, range).unwrap_or(0.0));
                for y in 0..h {
                    self.luma.extend(plane[y * y_stride..y * y_stride + w].iter().map(|&v| lut[usize::from(v)]));
                }
            }
        }
        self.width = w;
        self.height = h;
        Ok(())
    }

    /// Width of the last filled frame in samples (0 when it had none).
    pub fn width(&self) -> usize {
        self.width
    }

    /// Height of the last filled frame in samples (0 when it had none).
    pub fn height(&self) -> usize {
        self.height
    }

    /// Whether the sample at `x`, `y` is on an edge: its Sobel gradient magnitude passes the
    /// threshold. False outside the frame.
    pub fn is_edge(&self, x: usize, y: usize) -> bool {
        let (w, h) = (self.width, self.height);
        if x >= w || y >= h {
            return false;
        }
        let at = |x: usize, y: usize| self.luma[y * w + x];
        let (xa, xb) = (x.saturating_sub(1), (x + 1).min(w - 1));
        let (ya, yb) = (y.saturating_sub(1), (y + 1).min(h - 1));
        let gx = (at(xb, ya) + 2.0 * at(xb, y) + at(xb, yb)) - (at(xa, ya) + 2.0 * at(xa, y) + at(xa, yb));
        let gy = (at(xa, yb) + 2.0 * at(x, yb) + at(xb, yb)) - (at(xa, ya) + 2.0 * at(x, ya) + at(xb, ya));
        gx * gx + gy * gy > self.threshold2
    }
}
