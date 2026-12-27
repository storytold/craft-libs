//! A JPEG file reduced to what its pixels need, for output that holds the file as it is.

/// The JPEG file `bytes` reduced to what its pixels need, so that it can go into a PDF (`/DCTDecode`) as it is. Exif (a
/// photo's position among it), colour profiles, comments, thumbnails and anything after the picture are left out, and the
/// headers that say how the colours are stored are written anew. The picture is not decoded or checked for damage.
///
/// `size` is the width and height the caller decoded, and `most` the most bytes the result may have.
///
/// `None` for a file a PDF reader could show differently from a decoder: other than 8-bit Huffman baseline,
/// extended or progressive, other than grey or YCbCr, not of `size`, or without a Huffman table it uses (Motion
/// JPEG frames leave them out; see [`with_avi1_default_huffman`](crate::with_avi1_default_huffman)); also for one of
/// more than `most` bytes, one without a scan, and one with bytes to spare in a segment that is kept.
pub fn plain_jpeg(bytes: &[u8], size: (u32, u32), most: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len().min(most));
    out.extend_from_slice(bytes.get(..2).filter(|b| *b == [0xff, 0xd8])?);
    let (mut at, mut jfif, mut adobe, mut frame) = (2usize, false, None, None);
    // The Huffman tables defined so far, by class (0 for DC, 1 for AC) and number as in the file.
    let mut tables = std::collections::BTreeSet::new();
    let (mut progressive, mut scanned) = (false, false);
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        if marker == 0xff {
            // A fill byte before the marker.
            at += 1;
            continue;
        }
        if marker == 0xd9 {
            out.extend_from_slice(&[0xff, marker]);
            break;
        }
        let len = usize::from(u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]));
        let end = at.checked_add(2)?.checked_add(len)?;
        let segment = bytes.get(at..end)?;
        let body = segment.get(4..)?;
        at = end;
        match marker {
            0xe0 if body.starts_with(b"JFIF\0") && !jfif => {
                jfif = true;
                // Version 1.1, square pixels, no thumbnail.
                out.extend_from_slice(b"\xff\xe0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
            }
            0xee if body.starts_with(b"Adobe") => {
                let transform = *body.get(11)?;
                if adobe.replace(transform).is_some_and(|before| before != transform) {
                    return None;
                }
                // Version 100 and no flags, then how the colours are stored.
                out.extend_from_slice(b"\xff\xee\0\x0eAdobe\0\x64\0\0\0\0");
                out.push(transform);
            }
            0xe0..=0xef | 0xfe => {}
            0xc0..=0xc2 => {
                let &[8, h1, h0, w1, w0, n, ref parts @ ..] = body else { return None };
                let (parts, spare) = parts.as_chunks::<3>();
                let ids: Vec<u8> = parts.iter().map(|[id, _, _]| *id).collect();
                let same = (u32::from(u16::from_be_bytes([w1, w0])), u32::from(u16::from_be_bytes([h1, h0]))) == size;
                if frame.is_some() || !same || !spare.is_empty() || ids.len() != usize::from(n) {
                    return None;
                }
                frame = Some(ids);
                progressive = marker == 0xc2;
                out.extend_from_slice(segment);
            }
            0xc4 => {
                // Each table: its class and number, how many codes there are of each of 16 lengths, and their values.
                let mut rest = body;
                while let Some((&[id, ref counts @ ..], values)) = rest.split_first_chunk::<17>() {
                    rest = values.get(counts.iter().map(|n| usize::from(*n)).sum()..)?;
                    tables.insert(id);
                }
                if !rest.is_empty() {
                    return None;
                }
                out.extend_from_slice(segment);
            }
            0xdb => {
                // Each quantisation table: its precision and number, and 64 values of one or two bytes.
                let mut rest = body;
                while let Some((&id, values)) = rest.split_first() {
                    let len = match id >> 4 {
                        0 => 64,
                        1 => 128,
                        _ => return None,
                    };
                    rest = values.get(len..)?;
                }
                out.extend_from_slice(segment);
            }
            // The restart interval.
            0xdd if body.len() == 2 => out.extend_from_slice(segment),
            0xda => {
                let (&n, scan) = body.split_first()?;
                let (parts, rest) = scan.split_at_checked(2 * usize::from(n))?;
                let &[first, last, bits] = rest else { return None };
                // A progressive scan holds DC or AC values; one that refines DC values has no codes.
                let dc = !progressive || (first == 0 && bits >> 4 == 0);
                let ac = !progressive || last > 0;
                let known = |[_, t]: &[u8; 2]| (!dc || tables.contains(&(t >> 4))) && (!ac || tables.contains(&(0x10 | (t & 0xf))));
                let ids = frame.as_ref()?;
                if n == 0 || !parts.as_chunks::<2>().0.iter().all(|part| ids.contains(&part[0]) && known(part)) {
                    return None;
                }
                out.extend_from_slice(segment);
                // The scan's data runs to the next marker other than a restart; ff 00 is a data byte.
                let data = bytes.get(at..)?;
                let next = data.windows(2).position(|w| matches!(w, [0xff, m] if !matches!(m, 0 | 0xd0..=0xd7 | 0xff)))?;
                if next > most.saturating_sub(out.len()) {
                    return None;
                }
                out.extend_from_slice(data.get(..next)?);
                at += next;
                scanned = true;
            }
            _ => return None,
        }
    }
    let plain = match (frame?.as_slice(), adobe) {
        ([_], _) => true,
        // Decoders go by names of R, G and B whatever the Adobe header says; a PDF reader may go by the header.
        (ids @ [_, _, _], Some(transform)) => transform == 1 && ids != b"RGB",
        // Some readers go by component names of R, G and B, others by the JFIF header.
        (ids @ [_, _, _], None) => ids == [1, 2, 3] || (jfif && ids != b"RGB"),
        _ => false,
    };
    (plain && scanned && out.len() <= most).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::plain_jpeg;
    use crate::{Limits, adobe_transform, decode, with_avi1_default_huffman};

    const SIZE: (u32, u32) = (227, 149);

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn plain(file: &[u8]) -> Option<Vec<u8>> {
        plain_jpeg(file, SIZE, usize::MAX)
    }

    fn pixels(file: &[u8]) -> crate::Samples {
        let img = decode(file, &Limits::default(), adobe_transform(file)).unwrap();
        assert!(!img.damaged);
        img.samples
    }

    /// `file` with a segment put in after the first two bytes.
    fn with_segment(file: &[u8], marker: u8, data: &[u8]) -> Vec<u8> {
        let len = u16::try_from(data.len() + 2).unwrap().to_be_bytes();
        [&file[..2], &[0xff, marker], &len, data, &file[2..]].concat()
    }

    /// `file` without the segments of `marker` before its first scan.
    fn without_segments(file: &[u8], marker: u8) -> Vec<u8> {
        let (mut out, mut at) = (file[..2].to_vec(), 2);
        while file[at + 1] != 0xda {
            let end = at + 2 + usize::from(u16::from_be_bytes([file[at + 2], file[at + 3]]));
            if file[at + 1] != marker {
                out.extend(&file[at..end]);
            }
            at = end;
        }
        [out, file[at..].to_vec()].concat()
    }

    #[test]
    fn the_same_pixels_without_metadata() {
        for name in ["testorig.jpg", "testorig-huffman-progressive.jpg"] {
            let file = fixture(name);
            let noted = with_segment(&file, 0xee, b"Adobe\0\x64FLAG\x01SECRET after the Adobe fields");
            let noted = with_segment(&noted, 0xe1, b"Exif\0\0SECRET position");
            let noted = [with_segment(&noted, 0xfe, b"SECRET comment"), b"SECRET after the picture".to_vec()].concat();
            let kept = plain(&noted).expect(name);
            for gone in [&b"Exif"[..], b"FLAG", b"SECRET"] {
                assert!(!kept.windows(gone.len()).any(|w| w == gone), "{name}: {gone:?}");
            }
            assert!(pixels(&kept) == pixels(&file), "{name}");
        }
    }

    /// Colours and coding that a PDF reader could take for others.
    #[test]
    fn other_colours_and_processes_are_refused() {
        let file = fixture("testorig.jpg");
        // The same file with its components named R, G and B, in the frame and in the scan.
        let mut named = file.clone();
        let data = |marker: u8| file.windows(2).position(|w| w == [0xff, marker]).unwrap() + 4;
        for (first, step) in [(data(0xc0) + 6, 3), (data(0xda) + 1, 2)] {
            for (i, name) in b"RGB".iter().enumerate() {
                named[first + i * step] = *name;
            }
        }
        assert!(plain(&named).is_none());
        // Also when an Adobe header calls them YCbCr.
        let adobe = |file: &[u8], transform: u8| with_segment(file, 0xee, &[&b"Adobe\0\x64\0\0\0\0"[..], &[transform]].concat());
        assert!(plain(&adobe(&file, 1)).is_some());
        assert!(plain(&adobe(&named, 1)).is_none());
        assert!(plain(&adobe(&file, 0)).is_none(), "RGB by its Adobe header");
        for name in ["testimgari.jpg", "testorig-ari-progressive.jpg", "testorig12.jpg"] {
            assert!(plain(&fixture(name)).is_none(), "{name}");
        }
    }

    /// A frame of Motion JPEG video leaves out the standard Huffman tables. Decoders know them, a PDF reader need not.
    #[test]
    fn a_file_without_its_huffman_tables_is_refused() {
        for name in ["testorig.jpg", "testorig-huffman-progressive.jpg"] {
            assert!(plain(&without_segments(&fixture(name), 0xc4)).is_none(), "{name}");
        }
        let frame = with_segment(&without_segments(&fixture("testorig.jpg"), 0xc4), 0xe0, b"AVI1\0\0\0\0\0\0\0\0\0\0");
        assert!(plain(&frame).is_none());
        assert!(plain(&with_avi1_default_huffman(&frame)).is_some(), "a frame that brings its tables");
    }

    /// Decoders go by the first Adobe header, a PDF reader may go by the last.
    #[test]
    fn adobe_headers_that_disagree_are_refused() {
        let file = fixture("testorig.jpg");
        let adobe = |file: &[u8], transform: u8| with_segment(file, 0xee, &[&b"Adobe\0\x64\0\0\0\0"[..], &[transform]].concat());
        assert!(plain(&adobe(&adobe(&file, 1), 0)).is_none());
        assert!(plain(&adobe(&adobe(&file, 1), 1)).is_some());
    }

    /// Decoders pass over bytes after what a segment defines, so they could carry anything into the output.
    #[test]
    fn segments_with_bytes_to_spare_are_refused() {
        let file = fixture("testorig.jpg");
        assert!(plain(&with_segment(&file, 0xdd, &[0, 0])).is_some());
        assert!(plain(&with_segment(&file, 0xdd, b"\0\0SECRET")).is_none());
        // A quantisation table of a precision that T.81 reserves.
        let table = |precision: u8| with_segment(&file, 0xdb, &[&[precision << 4][..], &[1; 128]].concat());
        assert!(plain(&table(1)).is_some() && plain(&table(2)).is_none());
        for marker in [0xdb, 0xc4, 0xc0] {
            let at = file.windows(2).position(|w| w == [0xff, marker]).unwrap() + 2;
            let len = usize::from(u16::from_be_bytes([file[at], file[at + 1]]));
            let longer = u16::try_from(len + 2).unwrap().to_be_bytes();
            let spare = [&file[..at], &longer, &file[at + 2..at + len], b"NO", &file[at + len..]].concat();
            assert!(plain(&spare).is_none(), "{marker:x}");
        }
    }

    #[test]
    fn a_file_without_a_scan_of_its_frame_is_refused() {
        let file = fixture("testorig.jpg");
        let scan = file.windows(2).position(|w| w == [0xff, 0xda]).unwrap();
        assert!(plain(&[&file[..scan], &[0xff, 0xd9]].concat()).is_none(), "no scan");
        let mut other = file.clone();
        other[scan + 5] = 9;
        assert!(plain(&other).is_none(), "a scan of a component the frame lacks");
        let start = file.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let end = start + 2 + usize::from(u16::from_be_bytes([file[start + 2], file[start + 3]]));
        let late = [&file[..start], &file[end..file.len() - 2], &file[start..end], &[0xff, 0xd9]].concat();
        assert!(plain(&late).is_none(), "a scan before the frame");
    }

    #[test]
    fn size_and_length_limit_are_kept() {
        let file = fixture("testorig.jpg");
        let kept = plain(&file).unwrap();
        assert!(plain_jpeg(&file, SIZE, kept.len()).is_some());
        assert!(plain_jpeg(&file, SIZE, kept.len() - 1).is_none());
        assert!(plain_jpeg(&file, (SIZE.1, SIZE.0), usize::MAX).is_none());
    }
}
