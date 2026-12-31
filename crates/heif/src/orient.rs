//! The container's transformative properties (`clap` crop, `irot` rotation, `imir` mirror),
//! applied to interleaved 16-bit pixels in the order the file associates them.
//!
//! `imir` follows libheif, which writes and reads `axis = 0` as a flip about the horizontal axis
//! (top and bottom exchanged) and `axis = 1` as a left-right flip. heic-rs 0.1.1 names the coded
//! values the other way round (`Mirror::LeftRight` is `axis = 0`), so they are swapped here.

use heic_rs::props::Transform;
use heic_rs::props::simple::{Clap, Mirror, Rotation};

use crate::{Error, Sample, zeroed};

/// Interleaved samples, `ch` per pixel, row-major.
pub struct Pixels<T> {
    pub width: usize,
    pub height: usize,
    pub ch: usize,
    pub data: Vec<T>,
}

impl<T: Sample> Pixels<T> {
    fn remap(&self, width: usize, height: usize, src: impl Fn(usize, usize) -> (usize, usize)) -> Result<Pixels<T>, Error> {
        let ch = self.ch;
        let mut data = zeroed::<T>(width * height * ch)?;
        for (y, row) in data.chunks_exact_mut(width * ch).enumerate() {
            for (x, px) in row.chunks_exact_mut(ch).enumerate() {
                let (sx, sy) = src(x, y);
                let i = (sy * self.width + sx) * ch;
                if let Some(s) = self.data.get(i..i + ch) {
                    px.copy_from_slice(s);
                }
            }
        }
        Ok(Pixels { width, height, ch, data })
    }
}

/// Crops a decoded picture to the size the container declares (`ispe`), dropping the encoder's
/// padding. The visible image is the top-left corner.
///
/// A coded HEVC picture holds whole coding blocks, so a camera writing 1920 × 1080 may code
/// 1920 × 1088 and leave the real size to `ispe`. The SPS conformance window would say so inside
/// the bitstream, but it is optional and Sony's HEIF files omit it: without this, the eight
/// padding rows (video-range black, so a visible dark band on a full-range picture) reach the
/// caller and every size disagrees with [`crate::probe`], which reads `ispe`.
///
/// Grids are already composed at their declared output size, so this is a no-op for them.
pub fn to_declared<T: Sample>(mut img: Pixels<T>, width: usize, height: usize) -> Result<Pixels<T>, Error> {
    if img.width == width && img.height == height {
        return Ok(img);
    }
    if img.width < width || img.height < height {
        return Err(Error::Malformed(format!(
            "the decoded picture is {}x{}, smaller than the {width}x{height} the container declares",
            img.width, img.height
        )));
    }
    let (ch, stride) = (img.ch, img.width * img.ch);
    let kept = width * ch;
    // Only the height shrank, the common 1920 x 1088 -> 1920 x 1080: every kept row is already
    // where it belongs and the truncate is the whole job. Moving them would memmove the picture
    // onto itself.
    if kept != stride {
        // Compact the kept rows in place rather than allocating the picture again: row `y` keeps
        // its first `kept` samples and moves left, so source and destination never cross.
        for y in 0..height {
            let (src, dst) = (y * stride, y * kept);
            img.data.copy_within(src..src + kept, dst);
        }
    }
    img.data.truncate(width * height * ch);
    img.width = width;
    img.height = height;
    Ok(img)
}

/// The rectangle `(left, top, width, height)` a `clap` selects from a `w` × `h` image. Its centre
/// is `((w - 1) / 2 + horizOff, (h - 1) / 2 + vertOff)`; a corner that falls between two pixels
/// is rounded as libheif does: left down, top up. The error is a rectangle that is below one
/// pixel on a side or not inside the image, or a zero denominator.
pub fn crop_rect(w: usize, h: usize, c: Clap) -> Result<(usize, usize, usize, usize), Error> {
    let bad = || Error::Malformed("clap selects an impossible rectangle".into());
    let size = |(n, d): (u32, u32)| (d != 0).then(|| n / d).ok_or_else(bad);
    let (cw, ch) = (size(c.width)? as usize, size(c.height)? as usize);
    if cw == 0 || ch == 0 || cw > w || ch > h {
        return Err(bad());
    }
    // Twice the corner, so the half pixels of odd sizes stay exact.
    let twice = |full: usize, cropped: usize, (n, d): (i32, u32)| -> Result<i64, Error> {
        if d == 0 {
            return Err(bad());
        }
        Ok((full - cropped) as i64 + (2 * i64::from(n)).div_euclid(i64::from(d)))
    };
    let left = twice(w, cw, c.horiz_off)?.div_euclid(2);
    let top = (twice(h, ch, c.vert_off)? + 1).div_euclid(2);
    let left = usize::try_from(left).map_err(|_| bad())?;
    let top = usize::try_from(top).map_err(|_| bad())?;
    // Not `left + cw > w`: the sum can pass a 32-bit `usize`.
    if left > w - cw || top > h - ch {
        return Err(bad());
    }
    Ok((left, top, cw, ch))
}

/// The rectangle of a `w` × `h` image that a `clap` keeps: the one [`crop_rect`] gives, or the
/// whole image when `crop_rect` refuses the box. The size, the chroma upsampling and the pixels
/// all take a crop from here, so they agree. `c` comes from a parsed file, and the parser has
/// already refused a zero denominator.
fn kept_by_clap(w: usize, h: usize, c: Clap) -> (usize, usize, usize, usize) {
    crop_rect(w, h, c).unwrap_or((0, 0, w, h))
}

/// The size of a `w` × `h` image after `transforms`, as [`apply`] returns it.
pub fn displayed_size(w: u32, h: u32, transforms: &[Transform]) -> (u32, u32) {
    let (mut w, mut h) = (w as usize, h as usize);
    for t in transforms {
        match *t {
            Transform::Crop(c) => (_, _, w, h) = kept_by_clap(w, h, c),
            Transform::Rotate(Rotation::Ccw90 | Rotation::Ccw270) => (w, h) = (h, w),
            Transform::Rotate(Rotation::None | Rotation::Ccw180) | Transform::Mirror(_) => {}
        }
    }
    // No transform makes a side longer than the image's longer one, which is a `u32`.
    (w as u32, h as u32)
}

/// Whether a `clap` among `transforms` (applied to a `w` × `h` image) starts at an odd column
/// or row. libheif crops such images after upsampling their chroma bilinearly instead of with
/// its default nearest neighbour; [`crate::ycc`] follows it so the pixels match.
pub fn odd_crop(mut w: usize, mut h: usize, transforms: &[Transform]) -> bool {
    for t in transforms {
        match *t {
            Transform::Crop(c) => {
                let (left, top, cw, ch) = kept_by_clap(w, h, c);
                if left % 2 == 1 || top % 2 == 1 {
                    return true;
                }
                (w, h) = (cw, ch);
            }
            Transform::Rotate(Rotation::Ccw90 | Rotation::Ccw270) => (w, h) = (h, w),
            _ => {}
        }
    }
    false
}

/// Applies `transforms` in order. A `clap` that selects an impossible rectangle crops nothing.
/// The error is [`Error::Limit`], when there is no memory for a transformed copy.
pub fn apply<T: Sample>(mut img: Pixels<T>, transforms: &[Transform]) -> Result<Pixels<T>, Error> {
    for t in transforms {
        let (w, h) = (img.width, img.height);
        img = match *t {
            Transform::Crop(c) => match kept_by_clap(w, h, c) {
                (0, 0, cw, ch) if (cw, ch) == (w, h) => img,
                (left, top, cw, ch) => img.remap(cw, ch, |x, y| (x + left, y + top))?,
            },
            // Counter-clockwise: the right column becomes the top row.
            Transform::Rotate(Rotation::Ccw90) => img.remap(h, w, |x, y| (w - 1 - y, x))?,
            Transform::Rotate(Rotation::Ccw180) => img.remap(w, h, |x, y| (w - 1 - x, h - 1 - y))?,
            Transform::Rotate(Rotation::Ccw270) => img.remap(h, w, |x, y| (y, h - 1 - x))?,
            Transform::Rotate(Rotation::None) => img,
            // `axis = 0` (heic-rs's `LeftRight`): top and bottom exchanged, as libheif reads it.
            Transform::Mirror(Mirror::LeftRight) => img.remap(w, h, |x, y| (x, h - 1 - y))?,
            // `axis = 1`: left and right exchanged.
            Transform::Mirror(Mirror::TopBottom) => img.remap(w, h, |x, y| (w - 1 - x, y))?,
        };
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3×2, one channel: 1 2 3 / 4 5 6.
    fn img() -> Pixels<u16> {
        Pixels { width: 3, height: 2, ch: 1, data: vec![1, 2, 3, 4, 5, 6] }
    }

    fn clap(w: u32, h: u32, ho: i32, vo: i32) -> Clap {
        Clap { width: (w, 1), height: (h, 1), horiz_off: (ho, 1), vert_off: (vo, 1) }
    }

    #[test]
    fn clap_corners_round_like_libheif() {
        // Measured against libheif 1.23 on a 512 × 512 picture.
        assert_eq!(crop_rect(512, 512, clap(301, 201, 0, 0)).unwrap(), (105, 156, 301, 201));
        assert_eq!(crop_rect(512, 512, clap(300, 200, 0, 0)).unwrap(), (106, 156, 300, 200));
        assert_eq!(crop_rect(512, 512, clap(301, 201, 37, -21)).unwrap(), (142, 135, 301, 201));
        assert_eq!(crop_rect(512, 512, clap(301, 201, -3, 5)).unwrap(), (102, 161, 301, 201));
        assert_eq!(crop_rect(512, 512, clap(300, 201, 0, 0)).unwrap(), (106, 156, 300, 201));
        assert_eq!(crop_rect(1500, 1000, clap(1001, 701, 37, -21)).unwrap(), (286, 129, 1001, 701));
        let p = apply(img(), &[Transform::Crop(clap(2, 1, 1, 0))]).unwrap();
        // The half-pixel top rounds down a row.
        assert_eq!((p.width, p.height, p.data), (2, 1, vec![5, 6]));
    }

    #[test]
    fn a_buffer_there_is_no_memory_for_is_an_error() {
        assert!(matches!(zeroed::<u16>(usize::MAX), Err(Error::Limit(_))));
        assert_eq!(zeroed::<[u8; 2]>(2).unwrap(), [[0; 2]; 2]);
    }

    #[test]
    fn impossible_claps_are_errors() {
        for c in [
            clap(0, 1, 0, 0),
            clap(4, 1, 0, 0),
            clap(3, 2, 1, 0),
            clap(3, 2, 0, -1),
            Clap { width: (1, 0), ..clap(1, 1, 0, 0) },
            Clap { horiz_off: (0, 0), ..clap(1, 1, 0, 0) },
        ] {
            assert!(crop_rect(3, 2, c).is_err(), "{c:?}");
        }
        // Two pixels past the edge of the largest image: the sum of corner and size passes 32 bits.
        let (side, longest) = (u32::MAX, u32::MAX as usize);
        assert!(crop_rect(longest, longest, clap(side - 1, side, 2, 0)).is_err());
        assert!(crop_rect(longest, longest, clap(side, side - 1, 0, 2)).is_err());
    }

    /// The numbers a fraction is written with do not change the rectangle.
    #[test]
    fn claps_with_equal_fractions_select_one_rectangle() {
        let lowest = Clap { width: (603, 2), height: (201, 1), horiz_off: (-1, 2), vert_off: (5, 1) };
        let rect = crop_rect(512, 512, lowest).unwrap();
        assert_eq!(rect, (105, 161, 301, 201));
        for c in [
            Clap { width: (1206, 4), ..lowest },
            Clap { height: (603, 3), ..lowest },
            Clap { horiz_off: (-3, 6), ..lowest },
            Clap { vert_off: (10, 2), ..lowest },
        ] {
            assert_eq!(crop_rect(512, 512, c).unwrap(), rect, "{c:?}");
        }
    }

    #[test]
    fn an_impossible_clap_keeps_the_image_for_the_transforms_after_it() {
        let whole = apply(img(), &[Transform::Crop(clap(9, 9, 0, 0))]).unwrap();
        assert_eq!((whole.width, whole.height, whole.data), (3, 2, img().data));
        // The second crop is measured on the whole image after its quarter turn, 2 × 3.
        let t = [Transform::Crop(clap(3, 2, 1, 0)), Transform::Rotate(Rotation::Ccw90), Transform::Crop(clap(2, 1, 0, 1))];
        let turned = apply(img(), &t).unwrap();
        assert_eq!((turned.width, turned.height, turned.data), (2, 1, vec![1, 4]));
        assert_eq!(displayed_size(3, 2, &t), (2, 1));
    }

    #[test]
    fn odd_crops_are_detected_through_rotations() {
        assert!(!odd_crop(512, 512, &[Transform::Crop(clap(300, 200, 0, 0))]));
        assert!(odd_crop(512, 512, &[Transform::Crop(clap(301, 200, 0, 0))]));
        // One that ends outside the image crops nothing, so it does not start at an odd column.
        assert!(!odd_crop(512, 512, &[Transform::Crop(clap(301, 200, 300, 0))]));
        // After a quarter turn the crop applies to a 200 × 300 image.
        let t = [Transform::Crop(clap(300, 200, 0, 0)), Transform::Rotate(Rotation::Ccw90), Transform::Crop(clap(197, 300, 0, 0))];
        assert!(odd_crop(512, 512, &t));
        assert!(!odd_crop(512, 512, &[Transform::Rotate(Rotation::Ccw90)]));
    }
}
