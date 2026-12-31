//! Reads the Exif and XMP boxes of a JPEG XL container, plain or Brotli-compressed (`brob`).
//!
//! jxl-oxide decompresses a `brob` box into a buffer its `AllocTracker` does not count, so a few-KB
//! file can expand into gigabytes before any pixel check runs. The metadata is read here instead,
//! and jxl-oxide is given none of it. Exif and XMP share the caller's byte budget, and Brotli
//! inflation also has its own [`BROB_CAP`] budget. A box that exceeds either budget is skipped.

use std::borrow::Cow;
use std::io::Read;

use crate::container;

/// Most bytes all the compressed metadata boxes of one file may expand to together: real Exif and
/// XMP packets are a few KB to a few hundred KB, and a file of many small boxes that each inflate
/// to just under a per-box cap would otherwise hold N times the cap.
pub(crate) const BROB_CAP: usize = 8 << 20;

/// Most compressed metadata boxes of one file that may fail to inflate. The decoder can fill a
/// window of up to 16 MiB before it reports an error, and [`BROB_CAP`] does not count that output.
const MAX_REFUSED: usize = 8;

/// Whether the Brotli stream header asks for a window of at most 16 MiB. The decoder reserves its
/// whole ring buffer up front, outside the output cap, so a header that declares a large window
/// (RFC 7932 §9.1 and the large-window extension) could ask for a gigabyte from a few bytes.
fn window_is_small(compressed: &[u8]) -> bool {
    let Some(first) = compressed.first() else { return true };
    let wide = first & 1 == 1;
    let long_form = (first >> 1) & 7;
    let short_form = (first >> 4) & 7;
    !(wide && long_form == 0 && short_form == 1)
}

/// Inflates `compressed`. `Err` carries how many bytes were produced before it was refused
/// (broken stream, over `cap`, or a large window), so the caller can charge the work to its budget.
#[expect(clippy::disallowed_methods, reason = "`take` stops the read one byte past `cap`")]
fn inflate_capped(compressed: &[u8], cap: usize) -> Result<Vec<u8>, usize> {
    if !window_is_small(compressed) {
        return Err(0);
    }
    let limit = cap.checked_add(1).ok_or(0_usize)?;
    let mut out = Vec::new();
    // One reservation for all the output: a list that grows past 8 MiB holds a buffer of 8 MiB and one
    // of 16 MiB while it moves, beside the decoder's window.
    out.try_reserve_exact(limit).map_err(|_| 0_usize)?;
    let read = brotli_decompressor::Decompressor::new(compressed, 4096).take(limit as u64).read_to_end(&mut out);
    if read.is_err() || out.len() > cap {
        return Err(out.len());
    }
    // A packet of a few KB does not keep the reservation.
    out.shrink_to_fit();
    Ok(out)
}

/// The TIFF payload at the offset declared by an Exif box.
fn tiff_payload(exif: &[u8]) -> Option<&[u8]> {
    let (offset, payload) = exif.split_first_chunk::<4>()?;
    let offset = usize::try_from(u32::from_be_bytes(*offset)).ok()?;
    payload.get(offset..).filter(|tiff| !tiff.is_empty())
}

/// The contents of the metadata boxes of a container.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Boxed<'a> {
    /// The first Exif box: the offset of the TIFF header, then the payload it counts in.
    exif: Option<Cow<'a, [u8]>>,
    /// The first valid UTF-8 XMP box, or the first damaged one if none is valid.
    xmp: Option<Cow<'a, [u8]>>,
}

impl<'a> Boxed<'a> {
    /// Whether this box can still provide Exif or valid UTF-8 XMP.
    fn wanted(&self, kind: &[u8; 4]) -> bool {
        match kind {
            b"Exif" => self.exif.is_none(),
            b"xml " => self.xmp.is_none(),
            _ => false,
        }
    }

    /// Returns the TIFF-structured Exif data and the XMP packet.
    pub(crate) fn into_payloads(self) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        let exif = self.exif.and_then(|exif| match exif {
            Cow::Borrowed(bytes) => tiff_payload(bytes).map(<[u8]>::to_vec),
            Cow::Owned(mut bytes) => {
                let prefix_len = bytes.len() - tiff_payload(&bytes)?.len();
                drop(bytes.drain(..prefix_len));
                Some(bytes)
            }
        });
        (exif, self.xmp.map(Cow::into_owned))
    }
}

/// Finds the first Exif box with a nonempty payload at its TIFF offset and the first XMP box
/// with valid UTF-8. A broken or oversized box is skipped. If no UTF-8 XMP fits, the first
/// damaged XMP that fit is returned as raw bytes.
/// Retained payloads share `metadata_left`, including any damaged XMP held as a fallback.
/// The `brob` boxes also share an inflation budget of `brotli_left` bytes, and none is inflated
/// after [`MAX_REFUSED`] of them failed.
pub(crate) fn metadata(bytes: &[u8], mut brotli_left: usize, mut metadata_left: usize) -> Boxed<'_> {
    let mut found = Boxed::default();
    let mut refusals_left = MAX_REFUSED;
    let mut damaged_xmp: Option<Cow<'_, [u8]>> = None;
    for (kind, payload) in container::payloads(bytes) {
        let (kind, payload) = if kind == *b"brob" {
            let Some((inner, compressed)) = payload.split_first_chunk::<4>() else { continue };
            let cap = brotli_left.min(metadata_left);
            if cap == 0 || refusals_left == 0 || !found.wanted(inner) {
                continue;
            }
            match inflate_capped(compressed, cap) {
                Ok(inflated) => {
                    brotli_left -= inflated.len();
                    (*inner, Cow::Owned(inflated))
                }
                // Charge the inflation budget for skipped output to bound the work across boxes.
                Err(produced) => {
                    brotli_left = brotli_left.saturating_sub(produced);
                    refusals_left -= 1;
                    continue;
                }
            }
        } else if found.wanted(&kind) && payload.len() <= metadata_left {
            (kind, Cow::Borrowed(payload))
        } else {
            continue;
        };
        let slot = match &kind {
            b"Exif" if tiff_payload(&payload).is_some() => &mut found.exif,
            b"xml " if std::str::from_utf8(&payload).is_ok() => {
                if let Some(damaged) = damaged_xmp.take() {
                    metadata_left += damaged.len();
                }
                &mut found.xmp
            }
            b"xml " if damaged_xmp.is_none() => &mut damaged_xmp,
            _ => continue,
        };
        metadata_left -= payload.len();
        *slot = Some(payload);
    }
    found.xmp = found.xmp.or(damaged_xmp);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container::tests::{container, plain_box};

    const EXIF: &[u8] = b"\0\0\0\0II*\0\x08\0\0\0hello exif";
    /// [`EXIF`] as Brotli.
    const EXIF_BR: [u8; 26] = [
        0x8f, 0x0a, 0x80, 0x00, 0x00, 0x00, 0x00, 0x49, 0x49, 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, 0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x20, 0x65, 0x78,
        0x69, 0x66, 0x03,
    ];
    /// 64 MiB of `a` as Brotli: 54 bytes.
    const BOMB_BR: [u8; 54] = [
        0xcf, 0xff, 0xff, 0x7f, 0xf8, 0x25, 0xc2, 0xe2, 0xb1, 0x40, 0x20, 0xf7, 0xfe, 0x9f, 0xff, 0xff, 0xff, 0xf0, 0x4b, 0x00, 0xc4, 0x61, 0x01,
        0x80, 0xee, 0xfd, 0x3f, 0xff, 0xff, 0xff, 0xe1, 0x97, 0x00, 0x88, 0xc3, 0x22, 0x00, 0xdd, 0xfb, 0x7f, 0xfe, 0xff, 0xff, 0xc3, 0x2f, 0x01,
        0x10, 0x87, 0x05, 0x00, 0xba, 0xf7, 0xff, 0x03,
    ];

    fn brob_of(inner: &[u8; 4], compressed: &[u8]) -> Vec<u8> {
        plain_box(b"brob", &[inner.as_slice(), compressed].concat())
    }

    fn boxed<'a>(exif: Option<&'a [u8]>, xmp: Option<&'a [u8]>) -> Boxed<'a> {
        Boxed { exif: exif.map(Cow::Borrowed), xmp: xmp.map(Cow::Borrowed) }
    }

    #[test]
    fn a_bomb_passes_the_cap_and_a_real_packet_does_not() {
        assert_eq!(inflate_capped(&EXIF_BR, BROB_CAP).as_deref(), Ok(EXIF));
        assert!(inflate_capped(&BOMB_BR, BROB_CAP).is_err());
        assert!(inflate_capped(&BOMB_BR[..20], BROB_CAP).is_err(), "a cut stream is not a result");
    }

    #[test]
    fn a_packet_does_not_keep_the_memory_reserved_for_the_cap() {
        let packet = inflate_capped(&EXIF_BR, BROB_CAP).unwrap();
        assert_eq!(packet, EXIF);
        assert!(packet.capacity() < 1 << 10, "{} bytes are held for {}", packet.capacity(), packet.len());
    }

    #[test]
    fn plain_and_compressed_boxes_are_read() {
        let code = plain_box(b"jxlc", b"codestream");
        let file = container(&[brob_of(b"Exif", &EXIF_BR), code.clone(), plain_box(b"xml ", b"<x/>")]);
        assert_eq!(metadata(&file, BROB_CAP, usize::MAX), boxed(Some(EXIF), Some(b"<x/>")));
        let nested = [brob_of(b"brob", &EXIF_BR), brob_of(b"jbrd", &EXIF_BR), plain_box(b"brob", b""), code];
        assert_eq!(metadata(&container(&nested), BROB_CAP, usize::MAX), Boxed::default());
        assert_eq!(metadata(&[0xff, 0x0a, 0x00], BROB_CAP, usize::MAX), Boxed::default(), "a bare codestream has no boxes");
    }

    #[test]
    fn the_first_box_of_each_type_is_read() {
        let plain = b"\0\0\0\0plain";
        let [exif, xmp] = [plain_box(b"Exif", plain), plain_box(b"xml ", b"<x/>")];
        let file = container(&[plain_box(b"Exif", b"\0\0\0"), exif.clone(), brob_of(b"Exif", &EXIF_BR), xmp, plain_box(b"xml ", b"<y/>")]);
        assert_eq!(metadata(&file, BROB_CAP, plain.len() + 4), boxed(Some(plain), Some(b"<x/>")));
        let file = container(&[brob_of(b"Exif", &EXIF_BR[..10]), brob_of(b"Exif", &EXIF_BR), exif]);
        assert_eq!(metadata(&file, BROB_CAP, usize::MAX), boxed(Some(EXIF), None), "a broken box leaves its place to the next one");

        let mut invalid_offset = EXIF_BR;
        invalid_offset[6] = 255;
        let file = container(&[brob_of(b"Exif", &invalid_offset), brob_of(b"Exif", &EXIF_BR)]);
        assert_eq!(metadata(&file, EXIF.len() * 2, EXIF.len()), boxed(Some(EXIF), None));
        assert_eq!(metadata(&file, EXIF.len(), EXIF.len()), Boxed::default());
    }

    #[test]
    fn the_boxes_of_one_file_share_one_budget() {
        let file = container(&[brob_of(b"Exif", &EXIF_BR), brob_of(b"xml ", &EXIF_BR)]);
        assert_eq!(metadata(&file, EXIF.len() * 2, usize::MAX), boxed(Some(EXIF), Some(EXIF)));
        assert_eq!(metadata(&file, EXIF.len() * 2 - 1, usize::MAX), boxed(Some(EXIF), None), "the box past the budget is skipped");
    }

    #[test]
    fn valid_xmp_replaces_a_damaged_box_within_both_budgets() {
        let damaged = b"<a\xff/>";
        let valid = b"<b/>";
        // The packets above in uncompressed Brotli meta-blocks.
        let damaged_br = b"\x40\x00\x10<a\xff/>\x03";
        let valid_br = b"\x30\x00\x10<b/>\x03";
        let total = damaged.len() + valid.len();
        let file = container(&[plain_box(b"xml ", damaged), brob_of(b"xml ", valid_br), plain_box(b"xml ", b"<z/>")]);
        assert_eq!(metadata(&file, valid.len(), total).xmp.as_deref(), Some(valid.as_slice()));
        assert_eq!(metadata(&file, valid.len(), total - 1).xmp.as_deref(), Some(damaged.as_slice()));

        let file = container(&[brob_of(b"xml ", damaged_br), brob_of(b"xml ", valid_br), plain_box(b"xml ", b"<b\xff/>")]);
        assert_eq!(metadata(&file, total, usize::MAX).xmp.as_deref(), Some(valid.as_slice()));
        assert_eq!(metadata(&file, total - 1, usize::MAX).xmp.as_deref(), Some(damaged.as_slice()));

        // The replaced packet no longer counts, so the Exif box fits.
        let file = container(&[plain_box(b"xml ", damaged), plain_box(b"xml ", valid), plain_box(b"Exif", EXIF)]);
        assert_eq!(metadata(&file, 0, valid.len() + EXIF.len()), boxed(Some(EXIF), Some(valid)));
    }

    #[test]
    fn no_box_is_inflated_after_too_many_failed() {
        let mut boxes = vec![brob_of(b"Exif", &EXIF_BR[..10]); MAX_REFUSED - 1];
        boxes.push(brob_of(b"Exif", &EXIF_BR));
        assert_eq!(metadata(&container(&boxes), BROB_CAP, usize::MAX), boxed(Some(EXIF), None));
        boxes.insert(0, brob_of(b"Exif", &EXIF_BR[..10]));
        boxes.push(plain_box(b"xml ", b"<x/>"));
        assert_eq!(metadata(&container(&boxes), BROB_CAP, usize::MAX), boxed(None, Some(b"<x/>")), "a plain box is still read");
    }

    #[test]
    fn plain_and_inflated_payloads_share_the_caller_budget() {
        for exif in [plain_box(b"Exif", EXIF), brob_of(b"Exif", &EXIF_BR)] {
            let file = container(&[exif, plain_box(b"xml ", b"<big/>"), plain_box(b"xml ", b"<x/>")]);
            assert_eq!(metadata(&file, BROB_CAP, EXIF.len() + 4), boxed(Some(EXIF), Some(b"<x/>")));
        }

        let small = b"\0\0\0\0small";
        let file = container(&[plain_box(b"xml ", b"<x/>"), brob_of(b"Exif", &EXIF_BR), plain_box(b"Exif", small)]);
        assert_eq!(metadata(&file, BROB_CAP, EXIF.len()), boxed(Some(small), Some(b"<x/>")));
    }

    #[test]
    fn an_over_cap_box_uses_up_the_budget_of_the_boxes_after_it() {
        let file = container(&[brob_of(b"xml ", &BOMB_BR), brob_of(b"Exif", &EXIF_BR)]);
        assert_eq!(metadata(&file, 64, usize::MAX), Boxed::default(), "the later packet is skipped too");
    }

    #[test]
    fn exif_starts_at_its_tiff_header() {
        let tiff = |exif| Boxed { exif: Some(exif), xmp: None }.into_payloads().0;
        let padded = b"\0\0\0\x06Exif\0\0II*";
        for exif in [Cow::Borrowed(&b"\0\0\0\0II*"[..]), Cow::Borrowed(&padded[..]), Cow::Owned(padded.to_vec())] {
            assert_eq!(tiff(exif).as_deref(), Some(&b"II*"[..]));
        }
        for bad in [&b"\0\0\0"[..], b"\0\0\0\0", b"\0\0\0\x03II*", b"\xff\xff\xff\xffII*"] {
            assert_eq!(tiff(Cow::Borrowed(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn a_stream_that_declares_a_large_window_is_refused_before_decoding() {
        // WBITS bits 1, 000, 001: the large-window marker.
        assert_eq!(inflate_capped(&[0x11, 0, 0, 0], BROB_CAP), Err(0));
        assert!(window_is_small(&EXIF_BR) && window_is_small(&BOMB_BR) && window_is_small(&[]));
    }
}
