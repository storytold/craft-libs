//! Reads the boxes of a JPEG XL container and selects the ones a decoder is given.
//!
//! jxl-oxide stores every auxiliary box of a container, and unpacks Brotli-compressed boxes (`brob`)
//! and JPEG reconstruction data (`jbrd`) while it is fed, in buffers its `AllocTracker` does not
//! count. It is therefore given only the boxes that pixels are decoded from.

use std::io::Read;
use std::ops::Range;

/// The signature box every JPEG XL container starts with.
pub(crate) const SIGNATURE: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";

/// Most boxes one read leaves out once it has bytes to return. A decoder stops reading at the end of
/// the image, and a long run of small boxes after the codestream must not be walked before that. The
/// smallest box is 8 bytes, so a short read still moves at least 4 KiB through the file.
const SKIPS_PER_READ: usize = 512;

/// One ISOBMFF box located in the file.
struct BoxSpan {
    kind: [u8; 4],
    start: usize,
    header: usize,
    end: usize,
    /// The 32-bit size field: 0 for a box that lasts to the end of the file, 1 for a 64-bit size.
    size: u32,
    /// The size the box declares, header included.
    total: u64,
}

impl BoxSpan {
    /// Whether the declared size is at least the size of the box's own header.
    fn is_sized(&self) -> bool {
        self.total >= self.header as u64
    }

    /// Whether the file ends before the box's declared end.
    fn is_cut_off(&self) -> bool {
        self.total > (self.end - self.start) as u64
    }

    /// The box contents, up to the end of the file for a box that is cut off.
    fn payload<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        bytes.get(self.start + self.header..self.end).unwrap_or(&[])
    }

    /// The header a decoder is given for this box, and its length. A 64-bit size is written as a
    /// 32-bit one when it fits, and as 0 (up to the end of the file) for a box that is cut off.
    ///
    /// jxl-oxide stops with an error when it is fed the first 8 to 15 bytes of a 16-byte header. It
    /// also holds a box size in a `usize`, which cuts a size over 4 GiB short on a 32-bit target, and
    /// then reads the rest of the box as further boxes.
    fn decoder_header(&self) -> ([u8; 16], usize) {
        let short = match self.header {
            8 => Some(self.size),
            _ => u32::try_from(self.total - 8).ok().or(self.is_cut_off().then_some(0)),
        };
        let mut head = [0; 16];
        head[..4].copy_from_slice(&short.unwrap_or(1).to_be_bytes());
        head[4..8].copy_from_slice(&self.kind);
        head[8..].copy_from_slice(&self.total.to_be_bytes());
        (head, if short.is_some() { 8 } else { 16 })
    }
}

/// The box starting at `at`, or `None` when its header is cut off. A box that runs past the end of
/// a truncated file ends at the file's end, and so does a box whose size is nonsense.
fn box_at(bytes: &[u8], at: usize) -> Option<BoxSpan> {
    let head = bytes.get(at..at.checked_add(8)?)?;
    let size = u32::from_be_bytes(head.get(..4)?.try_into().ok()?);
    let kind = head.get(4..8)?.try_into().ok()?;
    let rest = bytes.len() - at;
    let (header, total) = match size {
        0 => (8, rest as u64),
        1 => (16, u64::from_be_bytes(bytes.get(at + 8..at + 16)?.try_into().ok()?)),
        n => (8, u64::from(n)),
    };
    let len = usize::try_from(total).ok().filter(|len| (header..=rest).contains(len)).unwrap_or(rest);
    Some(BoxSpan { kind, start: at, header, end: at + len, size, total })
}

/// The boxes after the signature, in order, up to the first one that cannot be read. One box at a
/// time: a file of eight-byte boxes must not cost three times its size in spans.
struct Boxes<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Boxes<'a> {
    /// The boxes of `bytes`, or `None` when it is not a container.
    fn of(bytes: &'a [u8]) -> Option<Self> {
        bytes.starts_with(SIGNATURE).then_some(Self { bytes, at: SIGNATURE.len() })
    }
}

impl Iterator for Boxes<'_> {
    type Item = BoxSpan;

    fn next(&mut self) -> Option<BoxSpan> {
        let span = box_at(self.bytes, self.at)?;
        self.at = span.end;
        Some(span)
    }
}

/// The type and contents of each complete box in the container. The iterator is empty for a bare
/// codestream.
#[cfg(feature = "decode")]
pub(crate) fn payloads(bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    Boxes::of(bytes).into_iter().flatten().filter(|span| span.is_sized() && !span.is_cut_off()).map(|span| (span.kind, span.payload(bytes)))
}

/// Reads a JPEG XL file with only the signature and codestream boxes. See [`pixel_boxes`].
pub struct PixelBoxes<'a> {
    /// The boxes not read yet, or `None` when `body` is the last of the file.
    boxes: Option<Boxes<'a>>,
    /// The header of the current box, and the part of it not read yet.
    head: [u8; 16],
    head_left: Range<usize>,
    /// The bytes that follow the header.
    body: &'a [u8],
}

/// Reads the JPEG XL file `bytes` with only the signature and codestream boxes (`jxlc`, `jxlp`).
/// Only the bytes the caller reads are copied.
///
/// Use this stream as input to a decoder that accepts a container without `ftyp`, such as
/// jxl-oxide. Do not save the stream as a JPEG XL file.
///
/// All other boxes, including the file type (`ftyp`) and level (`jxll`), are left out so a decoder
/// does not store or unpack them. A 64-bit box size is read as a 32-bit one
/// when it fits. From a box whose size is nonsense, or a header that is cut off, the file is read
/// unchanged, for the decoder to report. A bare codestream is read as it is.
pub fn pixel_boxes(bytes: &[u8]) -> PixelBoxes<'_> {
    let boxes = Boxes::of(bytes);
    let body = if boxes.is_some() { SIGNATURE } else { bytes };
    PixelBoxes { boxes, head: [0; 16], head_left: 0..0, body }
}

impl PixelBoxes<'_> {
    /// Moves to the next box to read, past at most `skips` other boxes, and takes those off `skips`.
    /// `false` at the end of the file, or when `skips` is used up.
    fn advance(&mut self, skips: &mut usize) -> bool {
        let Some(boxes) = &mut self.boxes else { return false };
        let bytes = boxes.bytes;
        while *skips > 0 {
            let Some(span) = boxes.next() else {
                self.body = bytes.get(boxes.at..).unwrap_or(&[]);
                self.boxes = None;
                return !self.body.is_empty();
            };
            if !span.is_sized() {
                self.body = bytes.get(span.start..).unwrap_or(&[]);
                self.boxes = None;
                return true;
            }
            if matches!(&span.kind, b"jxlc" | b"jxlp") {
                let (head, len) = span.decoder_header();
                (self.head, self.head_left) = (head, 0..len);
                self.body = span.payload(bytes);
                return true;
            }
            *skips -= 1;
        }
        false
    }

    /// Continues filling `buf`, leaving a 16-byte header for the next read if it will not fit. With
    /// bytes to return, it passes at most [`SKIPS_PER_READ`] boxes that are left out.
    fn fill(&mut self, buf: &mut [u8], mut filled: usize) -> std::io::Result<usize> {
        let mut skips = SKIPS_PER_READ;
        while filled < buf.len() {
            let left = &mut buf[filled..];
            if !self.head_left.is_empty() {
                if self.head_left.len() == 16 && filled > 0 && left.len() < 16 {
                    break;
                }
                let read = self.head.get(self.head_left.clone()).unwrap_or(&[]).read(left)?;
                self.head_left.start += read;
                filled += read;
            } else if !self.body.is_empty() {
                filled += self.body.read(left)?;
            } else {
                // a read of no bytes means the end of the file, so an empty one goes on to the next box
                let mut unlimited = usize::MAX;
                if !self.advance(if filled == 0 { &mut unlimited } else { &mut skips }) {
                    break;
                }
            }
        }
        Ok(filled)
    }
}

impl Read for PixelBoxes<'_> {
    /// Fills `buf` across boxes. The read is short before a long run of boxes that are left out.
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.fill(buf, 0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A box of type `kind` with a 32-bit size.
    pub(crate) fn plain_box(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [(data.len() as u32 + 8).to_be_bytes().as_slice(), kind, data].concat()
    }

    /// A box of type `kind` that declares `size` bytes in a 64-bit size.
    fn wide_box(kind: &[u8; 4], size: u64, data: &[u8]) -> Vec<u8> {
        [b"\0\0\0\x01".as_slice(), kind, &size.to_be_bytes(), data].concat()
    }

    /// The signature followed by `boxes`.
    pub(crate) fn container(boxes: &[Vec<u8>]) -> Vec<u8> {
        [SIGNATURE, &boxes.concat()].concat()
    }

    /// Everything [`pixel_boxes`] reads of `file`, in reads of at most `step` bytes.
    fn read_by(file: &[u8], step: usize) -> Vec<u8> {
        let mut source = pixel_boxes(file);
        let mut buf = vec![0; step];
        let mut out = Vec::new();
        loop {
            match source.read(&mut buf).unwrap() {
                0 => return out,
                n => out.extend_from_slice(&buf[..n]),
            }
        }
    }

    fn read(file: &[u8]) -> Vec<u8> {
        read_by(file, 4096)
    }

    #[test]
    fn only_the_boxes_pixels_come_from_are_read() {
        let [first, last] = [plain_box(b"jxlp", b"\0\0\0\0one"), plain_box(b"jxlp", b"\x80\0\0\x01two")];
        let other =
            [b"ftyp", b"jxll", b"jbrd", b"brob", b"Exif", b"xml ", b"jumb", b"jxli", b"jhgm", b"free"].map(|kind| plain_box(kind, b"data")).concat();
        let file = container(&[other.clone(), first.clone(), other.clone(), last.clone(), other]);
        let want = container(&[first, last]);
        for step in [1, 7, 4096] {
            assert_eq!(read_by(&file, step), want, "{step} bytes at a time");
        }
    }

    /// A decoder that has the whole image does not read again, so the boxes after it are not walked.
    #[test]
    fn a_read_with_bytes_to_return_ends_in_a_long_run_of_other_boxes() {
        let [first, last] = [plain_box(b"jxlp", b"\0\0\0\0one"), plain_box(b"jxlp", b"\x80\0\0\x01two")];
        let other = plain_box(b"free", b"").repeat(SKIPS_PER_READ + 1);
        let start = container(std::slice::from_ref(&first));
        let file = container(&[first, other.clone(), last.clone(), other]);
        let mut source = pixel_boxes(&file);
        let mut buf = [0; 4096];
        assert_eq!(source.read(&mut buf).unwrap(), start.len());
        assert_eq!(buf[..start.len()], start);
        let walked_to = source.boxes.as_ref().map(|boxes| boxes.at).unwrap();
        assert!(walked_to <= start.len() + SKIPS_PER_READ * 8, "the read walked to byte {walked_to}");
        assert_eq!(source.read(&mut buf).unwrap(), last.len(), "the next read goes on past the rest of the run");
        assert_eq!(buf[..last.len()], last);
        assert_eq!(source.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn a_file_with_nothing_to_leave_out_is_read_as_it_is() {
        let to_the_end = b"\0\0\0\0jxlccodestream".to_vec();
        let file = container(&[to_the_end]);
        assert_eq!(read(&file), file);
        assert_eq!(read(&[0xff, 0x0a, 0x00]), [0xff, 0x0a, 0x00], "a bare codestream has no boxes");
        assert!(read(&[]).is_empty());
    }

    #[test]
    fn a_64_bit_size_is_followed_and_read_as_a_32_bit_one() {
        let file = container(&[wide_box(b"jbrd", 16 + 4, b"data"), wide_box(b"jxlc", 16 + 10, b"codestream")]);
        assert_eq!(read(&file), container(&[plain_box(b"jxlc", b"codestream")]));
        let cut_off = container(&[wide_box(b"jxlc", 16 + 20, b"codestream")]);
        let mut short = plain_box(b"jxlc", b"codestream");
        short[3] += 10;
        assert_eq!(read(&cut_off), container(&[short]), "a box that is cut off still declares what it lacks");
    }

    /// The low 32 bits of the size alone would end the first box before the `jbrd` box inside it.
    #[test]
    fn a_cut_off_box_over_4_gib_lasts_to_the_end_of_the_file() {
        let inside = plain_box(b"jbrd", b"data");
        let code = container(&[wide_box(b"jxlc", (1 << 32) + 16, &inside)]);
        assert_eq!(read(&code), container(&[b"\0\0\0\0jxlc".to_vec(), inside.clone()]));
        let other = container(&[wide_box(b"free", (1 << 32) + 16, &inside)]);
        assert_eq!(read(&other), SIGNATURE);
    }

    #[test]
    fn a_whole_box_over_4_gib_keeps_its_64_bit_size() {
        let total = (1 << 32) + 16;
        let Ok(end) = usize::try_from(total) else { return };
        let (head, len) = BoxSpan { kind: *b"jxlc", start: 0, header: 16, end, size: 1, total }.decoder_header();
        assert_eq!(head[..len], wide_box(b"jxlc", total, b""));
    }

    #[test]
    fn a_64_bit_header_waits_for_the_next_read_if_it_will_not_fit() {
        let head = wide_box(b"jxlc", (1 << 32) + 16, b"").try_into().unwrap();
        let mut source = PixelBoxes { boxes: None, head, head_left: 0..16, body: b"data" };
        let mut buf = [0; 20];
        assert_eq!(source.fill(&mut buf, 12).unwrap(), 12);
        assert_eq!(source.read(&mut buf).unwrap(), 20);
        assert_eq!(buf[..16], head);
        assert_eq!(&buf[16..], b"data");
    }

    #[test]
    fn a_damaged_tail_is_read_as_it_is() {
        let half = b"\0\0\0\x20jxlc half".to_vec();
        for tail in [half, b"\0\0\0".to_vec(), b"\0\0\0\x01jxlc\0\0".to_vec()] {
            let file = container(&[plain_box(b"free", b"data"), tail.clone()]);
            assert_eq!(read(&file), container(&[tail]));
        }
        let short = wide_box(b"free", 15, b"data");
        assert_eq!(read(&container(std::slice::from_ref(&short))), container(&[short]), "a size below the header's own");
    }
}
