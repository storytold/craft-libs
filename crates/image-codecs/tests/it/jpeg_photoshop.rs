//! The JPEG encoder writes `Metadata::photoshop_resources` as an APP13 `Photoshop 3.0` segment,
//! in the exact shape its own decoder reads (marker 0xED, the identifier, then the `8BIM`
//! resource blocks verbatim). A block too large for one segment is split over consecutive
//! APP13 segments, each carrying the identifier again, not in Photoshop's own continuation
//! format, whose follow-up segments repeat neither the identifier nor `8BIM` (exiv2 bug #533);
//! `scan_metadata` joins both shapes back. A block past the 16 MiB
//! bound `scan_metadata` reads is left out whole, like metadata too large for its EXIF/XMP
//! segment. No resources means no segment. With `embed_metadata: false` only the Color Sampler
//! resources (1073, 1038) are written, not IPTC, thumbnails or EXIF/XMP copies. A saved
//! ResolutionInfo (1005) is rewritten to `meta.dpi` (or dropped without one), so it cannot
//! override the image's resolution on the way back in.

use crate::common;
use common::*;
use craft_image_codecs::*;

/// One Photoshop image resource as its own bytes: `8BIM`, big-endian id, empty Pascal name
/// (padded to an even length), big-endian data size, and the data (padded to an even length).
fn resource(id: u16, data: &[u8]) -> Vec<u8> {
    let mut r = b"8BIM".to_vec();
    r.extend_from_slice(&id.to_be_bytes());
    r.extend_from_slice(&[0, 0]); // "" name, one length byte padded to even
    r.extend_from_slice(&(data.len() as u32).to_be_bytes());
    r.extend_from_slice(data);
    if data.len() % 2 == 1 {
        r.push(0);
    }
    r
}

/// A Color Samplers (1073) shaped block: one point per entry, each 16.16 fixed pixels.
fn samplers(entries: &[(i16, i16)]) -> Vec<u8> {
    let mut points = Vec::new();
    for &(x, y) in entries {
        points.extend_from_slice(&(i32::from(x) << 16).to_be_bytes());
        points.extend_from_slice(&(i32::from(y) << 16).to_be_bytes());
    }
    resource(1073, &points)
}

/// Every APP13 payload in the file, walking the marker segments up to the first SOS.
fn app13_payloads(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 2;
    while i + 4 <= bytes.len() && bytes[i] == 0xFF {
        let marker = bytes[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if len < 2 || i + 2 + len > bytes.len() {
            break;
        }
        if marker == 0xED {
            out.push(&bytes[i + 4..i + 2 + len]);
        }
        i += 2 + len;
    }
    out
}

#[test]
fn photoshop_resources_round_trip_through_jpeg() {
    for layout in [ChannelLayout::Rgb, ChannelLayout::Gray] {
        let mut img = synth(9, 7, layout, SampleType::U8, 5, 0.3);
        let resources = [samplers(&[(199, 149), (12, 34)]), resource(1039, b"\x00\x01")].concat();
        img.meta.photoshop_resources = Some(resources.clone());
        let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let back = decode(&bytes).unwrap();
        assert_eq!(back.meta.photoshop_resources.as_deref(), Some(resources.as_slice()), "{layout:?}");
        // Read from the marker segments alone, without decoding the image.
        assert_eq!(jpeg_photoshop_resources(&bytes).unwrap(), Some(resources.clone()), "{layout:?}");
    }
}

#[test]
fn empty_resources_write_no_app13_segment() {
    for resources in [None, Some(Vec::new())] {
        let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
        img.meta.photoshop_resources = resources;
        let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        assert!(app13_payloads(&bytes).is_empty());
        assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources, None);
    }
}

#[test]
fn app13_uses_the_photoshop_identifier() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    img.meta.photoshop_resources = Some(samplers(&[(7, 9)]));
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let payloads = app13_payloads(&bytes);
    assert_eq!(payloads.len(), 1);
    assert!(payloads[0].starts_with(b"Photoshop 3.0\0"));
}

#[test]
fn a_large_block_splits_over_app13_segments_matching_scan_metadata() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    // 150000 bytes: over two full 65519-byte chunks, so three segments.
    let resources = resource(1073, &vec![0x5A; 150_000]);
    img.meta.photoshop_resources = Some(resources.clone());
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let payloads = app13_payloads(&bytes);
    assert_eq!(payloads.len(), 3);
    for p in &payloads {
        assert!(p.starts_with(b"Photoshop 3.0\0"));
        assert!(p.len() <= 65533);
    }
    let back = decode(&bytes).unwrap();
    assert_eq!(back.meta.photoshop_resources.as_deref(), Some(resources.as_slice()));
}

/// The Color Sampler resources are document content: the JPEG encoder keeps them when
/// `embed_metadata` is off, and the decoder reads them back.
#[test]
fn resources_survive_embed_metadata_off() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let resources = samplers(&[(199, 149)]);
    img.meta.photoshop_resources = Some(resources.clone());
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions { embed_metadata: false, ..Default::default() }).unwrap();
    assert_eq!(app13_payloads(&bytes).len(), 1);
    assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources.as_deref(), Some(resources.as_slice()));
}

/// The block also carries IPTC, thumbnails, EXIF/XMP copies and ResolutionInfo: with
/// `embed_metadata` off those are left out and only the sampler resources are written.
#[test]
fn metadata_resources_are_left_out_when_embed_metadata_is_off() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let sampler = samplers(&[(199, 149)]);
    img.meta.photoshop_resources = Some([resource(1028, b"IPTC"), sampler.clone(), resource(1036, b"thumb"), resolution_info(300.0)].concat());
    img.meta.dpi = Some((72.0, 72.0));
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions { embed_metadata: false, ..Default::default() }).unwrap();
    let back = decode(&bytes).unwrap();
    assert_eq!(back.meta.photoshop_resources.as_deref(), Some(sampler.as_slice()));
    // The resolution is still written, from `meta.dpi` (#10105).
    assert_eq!(back.meta.dpi, Some((72.0, 72.0)));

    // Nothing but metadata resources: no APP13 segment at all.
    img.meta.photoshop_resources = Some([resource(1028, b"IPTC"), resolution_info(300.0)].concat());
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions { embed_metadata: false, ..Default::default() }).unwrap();
    assert!(app13_payloads(&bytes).is_empty());
    assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources, None);
}

/// The ids Photoshop's image resource table assigns: 1038 is the old-format Color Samplers
/// resource (superseded by 1073), 1041 the one-byte "ICC Untagged Profile" flag and 1054 the
/// URL List. With `embed_metadata` off both sampler formats are kept and the URL List and the
/// profile flag are left out; with it on, all four are written.
#[test]
fn both_sampler_formats_are_kept_and_url_list_dropped_when_embed_metadata_is_off() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let old_samplers = resource(1038, &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0x20, 0, 0, 0, 0]);
    let untagged = resource(1041, &[1]);
    let url_list = resource(1054, &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 1, 0, b'u']);
    let new_samplers = samplers(&[(3, 4)]);
    let all = [old_samplers.clone(), untagged, url_list, new_samplers.clone()].concat();
    img.meta.photoshop_resources = Some(all.clone());

    let bytes = encode(&img, Format::Jpeg, &EncodeOptions { embed_metadata: false, ..Default::default() }).unwrap();
    let kept = [old_samplers, new_samplers].concat();
    assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources.as_deref(), Some(kept.as_slice()));

    let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources.as_deref(), Some(all.as_slice()));
}

/// The source file's Photoshop thumbnails (1033, 1036) and its EXIF copy (1058, which can hold
/// its own thumbnail) show the image as it was before an edit, so they are never written, with
/// `embed_metadata` on or off; the sampler and IPTC resources stay (IPTC only when embedding).
#[test]
fn stale_picture_resources_are_dropped() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let sampler = samplers(&[(3, 4)]);
    let iptc = resource(1028, b"IPTC");
    let marker = b"STALE-THUMBNAIL-BYTES";
    img.meta.photoshop_resources =
        Some([resource(1033, marker), iptc.clone(), resource(1036, marker), sampler.clone(), resource(1058, marker)].concat());

    let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    assert!(!bytes.windows(marker.len()).any(|w| w == marker));
    let want = [iptc, sampler.clone()].concat();
    assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources.as_deref(), Some(want.as_slice()));

    let bytes = encode(&img, Format::Jpeg, &EncodeOptions { embed_metadata: false, ..Default::default() }).unwrap();
    assert!(!bytes.windows(marker.len()).any(|w| w == marker));
    assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources.as_deref(), Some(sampler.as_slice()));
}

/// A thumbnail or EXIF-copy resource cut short at the end of the block (its declared size runs
/// past the data) is dropped too: what is left of it still holds part of the old picture.
#[test]
fn cut_short_stale_picture_resource_is_dropped() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let iptc = resource(1028, b"IPTC");
    let marker = b"STALE-THUMBNAIL-BYTES";
    for id in [1033, 1036, 1058] {
        let mut cut = resource(id, marker);
        cut.truncate(cut.len() - 8);
        img.meta.photoshop_resources = Some([iptc.clone(), cut].concat());
        let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        assert!(!bytes.windows(8).any(|w| w == &marker[..8]), "resource {id}");
        assert_eq!(decode(&bytes).unwrap().meta.photoshop_resources.as_deref(), Some(iptc.as_slice()));
    }
}

/// A ResolutionInfo (1005) resource at `ppi` both ways, in pixels per inch.
fn resolution_info(ppi: f32) -> Vec<u8> {
    resolution_info_with_units(ppi, 1)
}

/// A ResolutionInfo (1005) resource: hRes/vRes are 16.16 pixels per inch whatever `unit`
/// (1 = show as pixels per inch, 2 = show as pixels per cm) says; the unit is display only.
fn resolution_info_with_units(ppi: f32, unit: u8) -> Vec<u8> {
    let fixed = ((ppi * 65536.0) as u32).to_be_bytes();
    let mut data = Vec::new();
    for _ in 0..2 {
        data.extend_from_slice(&fixed);
        data.extend_from_slice(&[0, unit, 0, 1]); // display unit; width/height unit: inches
    }
    resource(1005, &data)
}

/// A ResolutionInfo whose display unit is pixels per cm still stores pixels per inch: the
/// rewrite puts `meta.dpi` in as ppi, keeps the unit bytes, and the file reads back at
/// `meta.dpi` (not 2.54 times it), with or without other resources around it.
#[test]
fn resolution_info_with_cm_display_units_is_rewritten_in_pixels_per_inch() {
    for others in [Vec::new(), samplers(&[(1, 2)])] {
        let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
        // A file saved at 300 ppi, shown in Photoshop as 118.11 pixels/cm.
        img.meta.photoshop_resources = Some([others.clone(), resolution_info_with_units(300.0, 2)].concat());
        img.meta.dpi = Some((150.0, 150.0));
        let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let back = decode(&bytes).unwrap();
        assert_eq!(back.meta.dpi, Some((150.0, 150.0)));
        let want = [others, resolution_info_with_units(150.0, 2)].concat();
        assert_eq!(back.meta.photoshop_resources.as_deref(), Some(want.as_slice()));
    }
}

/// A stale ResolutionInfo (1005) must not override the image's own DPI on the way back in:
/// it is rewritten to `meta.dpi`, and the other resources stay byte for byte.
#[test]
fn stale_resolution_info_is_rewritten_to_the_image_dpi() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let (before, after) = (samplers(&[(1, 2)]), resource(1039, b"\x00\x01\x02"));
    img.meta.photoshop_resources = Some([before.clone(), resolution_info(300.0), after.clone()].concat());
    img.meta.dpi = Some((72.0, 96.0));
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let back = decode(&bytes).unwrap();
    assert_eq!(back.meta.dpi, Some((72.0, 96.0)));
    let got = back.meta.photoshop_resources.unwrap();
    assert!(got.starts_with(&before) && got.ends_with(&after));
    assert_eq!(got.len(), before.len() + resolution_info(300.0).len() + after.len());
}

/// With no DPI on the image, a saved 1005 is dropped rather than bringing its resolution back.
#[test]
fn resolution_info_is_dropped_when_the_image_has_no_dpi() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let other = samplers(&[(1, 2)]);
    img.meta.photoshop_resources = Some([resolution_info(300.0), other.clone()].concat());
    img.meta.dpi = None;
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let back = decode(&bytes).unwrap();
    assert_eq!(back.meta.dpi, None);
    assert_eq!(back.meta.photoshop_resources.as_deref(), Some(other.as_slice()));
}

/// The resources are opaque bytes: a block that itself contains marker-shaped bytes must
/// survive intact, and must not be mistaken for the file's own structure on the way back in.
#[test]
fn marker_shaped_resource_data_survives() {
    let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let hostile = [0xFFu8, 0xD9, 0x00, 0xFF, 0xDA, 0x41, 0xFF, 0x00].repeat(300);
    let resources = resource(1073, &hostile);
    img.meta.photoshop_resources = Some(resources.clone());
    let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let back = decode(&bytes).unwrap();
    assert_eq!(back.meta.photoshop_resources.as_deref(), Some(resources.as_slice()));
}

/// The split boundary pinned exactly at `PHOTOSHOP_APP13_CHUNK` (65519, what one segment holds
/// after the identifier): a block of exactly 65519 resource bytes stays in one segment, one
/// byte more splits into a full segment plus a 1-byte segment; both sizes decode back intact.
/// (The test keeps its old name, from when the chunk was 2048 bytes.)
#[test]
fn app13_split_boundary_is_exactly_2048_resource_bytes() {
    for (total, segments) in [(65519usize, 1usize), (65520, 2)] {
        let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
        let mut resources = resource(1073, &vec![0x5A; total - 12]);
        if resources.len() != total {
            resources.pop(); // `resource` pads an odd body to even; drop the pad for the odd total
        }
        assert_eq!(resources.len(), total);
        img.meta.photoshop_resources = Some(resources.clone());
        let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let payloads = app13_payloads(&bytes);
        assert_eq!(payloads.len(), segments, "{total} resource bytes");
        for p in &payloads {
            assert!(p.starts_with(b"Photoshop 3.0\0"), "{total} resource bytes");
        }
        assert_eq!(payloads[0].len(), 14 + total.min(65519), "{total} resource bytes");
        if segments == 2 {
            assert_eq!(payloads[1].len(), 14 + 1, "{total} resource bytes");
        }
        let back = decode(&bytes).unwrap();
        assert_eq!(back.meta.photoshop_resources.as_deref(), Some(resources.as_slice()), "{total} resource bytes");
    }
}

/// The decoder side without our encoder's APP13 code: one resource block spread by hand over
/// two APP13 segments, each carrying its own identifier, split at an odd offset no chunk of
/// our encoder would produce. The segments are spliced into an ordinary encoded JPEG whose
/// image itself carries no resources; `scan_metadata` must still rejoin the block verbatim.
#[test]
fn hand_formed_split_app13_segments_decode_back_joined() {
    let img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let base = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let resources = [samplers(&[(5, 6)]), resource(1039, &vec![0x21; 400])].concat();
    let app13 = |part: &[u8]| -> Vec<u8> {
        let payload = [b"Photoshop 3.0\0".as_slice(), part].concat();
        let mut s = vec![0xFF, 0xED];
        s.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        s.extend_from_slice(&payload);
        s
    };
    let split = 137; // odd, and far from the encoder's chunk size
    let mut i = 2;
    while (0xE0..=0xEF).contains(&base[i + 1]) {
        i += 2 + u16::from_be_bytes([base[i + 2], base[i + 3]]) as usize;
    }
    let mut bytes = base[..i].to_vec();
    bytes.extend_from_slice(&app13(&resources[..split]));
    bytes.extend_from_slice(&app13(&resources[split..]));
    bytes.extend_from_slice(&base[i..]);
    let payloads = app13_payloads(&bytes);
    assert_eq!(payloads.len(), 2);
    assert_eq!(payloads[0].len(), 14 + split);
    assert_eq!(payloads[1].len(), 14 + (resources.len() - split));
    let back = decode(&bytes).unwrap();
    assert_eq!(back.meta.photoshop_resources.as_deref(), Some(resources.as_slice()));
}

/// An ordinary encoded JPEG with `payloads` spliced in as APP13 segments, in order, after its
/// own APPn segments.
fn with_app13(payloads: &[&[u8]]) -> Vec<u8> {
    let img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
    let base = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let mut i = 2;
    while (0xE0..=0xEF).contains(&base[i + 1]) {
        i += 2 + u16::from_be_bytes([base[i + 2], base[i + 3]]) as usize;
    }
    let mut bytes = base[..i].to_vec();
    for p in payloads {
        bytes.extend_from_slice(&[0xFF, 0xED]);
        bytes.extend_from_slice(&((p.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(p);
    }
    bytes.extend_from_slice(&base[i..]);
    bytes
}

/// A block continued the other way: the APP13 segments after the first carry only the rest of
/// the block, with no identifier. They are joined back, split inside a block's header, inside
/// its data, and between its data and its padding byte.
#[test]
fn app13_continued_without_the_identifier_decodes_back_joined() {
    let resources = [samplers(&[(5, 6)]), resource(1039, &vec![0x21; 401]), resource(1037, b"\x00\x1E")].concat();
    for (a, b) in [(16, 9), (40, 380), (16, 405)] {
        let (first, rest) = resources.split_at(12 + a);
        let (second, third) = rest.split_at(b);
        let head = [b"Photoshop 3.0\0".as_slice(), first].concat();
        let bytes = with_app13(&[&head, second, third]);
        assert_eq!(app13_payloads(&bytes).len(), 3, "split at {a}, {b}");
        let back = decode(&bytes).unwrap();
        assert_eq!(back.meta.photoshop_resources.as_deref(), Some(resources.as_slice()), "split at {a}, {b}");
        assert_eq!(jpeg_photoshop_resources(&bytes).unwrap().as_deref(), Some(resources.as_slice()), "split at {a}, {b}");
    }
}

/// An APP13 segment without the identifier after resources that end on a whole block is some
/// other writer's segment, not a continuation: it is left out.
#[test]
fn app13_without_the_identifier_after_whole_blocks_is_not_joined() {
    let resources = samplers(&[(5, 6)]);
    let head = [b"Photoshop 3.0\0".as_slice(), &resources].concat();
    let bytes = with_app13(&[&head, b"Adobe_CM\0\x01"]);
    let back = decode(&bytes).unwrap();
    assert_eq!(back.meta.photoshop_resources.as_deref(), Some(resources.as_slice()));
}

/// `scan_metadata` stops collecting APP13 payloads at 16 MiB (jpeg.rs `1 << 24`), so a larger
/// block would be read back silently truncated. Such a block is left out whole, the way
/// metadata too large for its one EXIF/XMP segment is left out; the bound itself is written
/// and comes back exact.
#[test]
fn resources_past_the_scanner_bound_are_left_out_whole() {
    for (len, written) in [(1usize << 24, true), ((1usize << 24) + 1, false)] {
        let mut img = synth(9, 7, ChannelLayout::Rgb, SampleType::U8, 5, 0.3);
        let mut resources = resource(1073, &vec![0x5A; len - 12]);
        if resources.len() != len {
            resources.pop(); // reach the odd length exactly, past `resource`'s even padding
        }
        assert_eq!(resources.len(), len);
        img.meta.photoshop_resources = Some(resources.clone());
        let bytes = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        assert_eq!(!app13_payloads(&bytes).is_empty(), written, "{len} resource bytes");
        let back = decode(&bytes).unwrap();
        let want = if written { Some(resources.as_slice()) } else { None };
        assert_eq!(back.meta.photoshop_resources.as_deref(), want, "{len} resource bytes");
    }
}

#[test]
fn photoshop_resources_past_the_bound_are_refused_not_cut_short() {
    // Marker segments only: SOI, full APP13 segments, EOI. The reader stops joining at 16 MiB.
    let payload = [b"Photoshop 3.0\0".as_slice(), &[0x5A; 65519]].concat();
    let segment = [&[0xFF, 0xED][..], &((payload.len() + 2) as u16).to_be_bytes(), &payload].concat();
    let file = |count: usize| [vec![0xFF, 0xD8], segment.repeat(count), vec![0xFF, 0xD9]].concat();
    assert!(jpeg_photoshop_resources(&file(2)).unwrap().is_some());
    let past = (1 << 24) / 65519 + 2;
    assert!(matches!(jpeg_photoshop_resources(&file(past)), Err(CodecError::LimitExceeded(_))));
}
