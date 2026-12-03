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

use craft_color::normalize_y;

use crate::frame::{Frame, FrameError};

/// The Sobel gradient magnitude above which a sample is on an edge, for sensitivity `s`
/// (0..=100, higher marks softer edges; larger values count as 100): 1.0 at 0 (a hard step of a
/// quarter of the range), 0.05 at 100 (faint texture), geometric in between.
pub fn threshold(s: u8) -> f32 {
    0.05_f32.powf(f32::from(s.min(100)) / 100.0)
}

/// A frame's luma and a threshold, ready to answer [`Peaking::is_edge`].
#[derive(Clone, Debug, Default)]
pub struct Peaking {
    width: usize,
    height: usize,
    luma: Vec<f32>,
    threshold2: f32,
}

impl Peaking {
    /// Reads `frame`'s luma and the threshold for `sensitivity`. An invalid frame
    /// ([`Frame::validate`]) leaves no samples, so nothing is an edge.
    pub fn fill(&mut self, frame: &Frame<'_>, sensitivity: u8) -> Result<(), FrameError> {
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
        self.luma.reserve(n);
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
