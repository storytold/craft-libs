//! The offer's format boundary: the CF_HTML header, the flavours added beside arboard's and the
//! padding after a block read back.

use super::wrap_cf_html;

fn field(data: &[u8], name: &str) -> usize {
    let at = data.windows(name.len()).position(|window| window == name.as_bytes()).expect("field") + name.len();
    std::str::from_utf8(&data[at..at + 10]).expect("offset digits").parse().expect("offset")
}

#[test]
fn cf_html_offsets_delimit_the_fragment_bytes() {
    let fragment = "<p>Olá, 世界 — café</p>";
    let data = wrap_cf_html(fragment);

    let start_html = field(&data, "StartHTML:");
    let end_html = field(&data, "EndHTML:");
    let start_fragment = field(&data, "StartFragment:");
    let end_fragment = field(&data, "EndFragment:");

    assert!(start_html < start_fragment, "HTML starts before its fragment");
    assert!(start_fragment < end_fragment, "fragment has a positive length");
    assert!(end_fragment < end_html, "fragment ends inside the document");
    assert_eq!(&data[start_html..start_html + "<html>".len()], b"<html>");
    assert_eq!(&data[start_fragment..end_fragment], fragment.as_bytes());
    assert_eq!(end_fragment - start_fragment, fragment.len(), "offsets count UTF-8 bytes");
    assert_eq!(&data[end_html..], b"\0", "EndHTML excludes the trailing NUL");
    assert_eq!(end_html, data.len() - 1);
}

/// Ported from WordCraft (#7317). When multiple RTF targets are offered, text/rtf is preferred over application/rtf and text/richtext.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn rtf_target_prefers_text_rtf() {
    use super::unix::rtf_target;
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(rtf_target(&names(&["TARGETS", "text/richtext", "application/rtf", "text/rtf"])), Some("text/rtf"));
    assert_eq!(rtf_target(&names(&["text/richtext", "UTF8_STRING"])), Some("text/richtext"));
    assert_eq!(rtf_target(&names(&["text/html", "text/rtf;charset=x"])), None);
    assert_eq!(rtf_target(&[]), None);
}

// Copied files reach the system clipboard as a file list holding the same paths, spaces and
// non-ASCII names included; a URI that names no local file is never written as one, and a list
// with no file in it leaves the write to the next flavour.
#[test]
fn a_file_list_is_written_as_files() {
    use super::{Plan, Primary};
    use crate::clipboard::types::{Flavor, URI_LIST};

    let paths = vec![std::env::temp_dir().join("a b#1.pdf"), std::env::temp_dir().join("café 100%.png")];
    let flavors = [Flavor::files(&paths), Flavor::text("names")];
    let plan = Plan::new(&flavors, None);
    assert_eq!(plan.primary(), Some(Primary::Files));
    assert_eq!(plan.files.as_ref().map(|files| (files.index, files.paths.clone())), Some((0, paths.clone())));

    let mut mixed = b"# copied\r\nhttps://example.com/a.pdf\r\n".to_vec();
    mixed.extend(Flavor::files(&paths[..1]).data);
    let flavors = [Flavor::new(URI_LIST, mixed)];
    let plan = Plan::new(&flavors, None);
    assert_eq!(plan.primary(), Some(Primary::Files));
    assert_eq!(plan.files.as_ref().map(|files| files.paths.clone()), Some(paths[..1].to_vec()));

    let flavors = [Flavor::new(URI_LIST, b"https://example.com/a.pdf\r\n".to_vec()), Flavor::text("names")];
    let plan = Plan::new(&flavors, None);
    assert!(plan.files.is_none());
    assert_eq!(plan.primary(), Some(Primary::Rich));
    assert_eq!(plan.text.as_ref().map(|text| text.index), Some(1));

    // Text put first stays the write's shape even with files beside it.
    let flavors = [Flavor::text("names"), Flavor::files(&paths)];
    assert_eq!(Plan::new(&flavors, None).primary(), Some(Primary::Rich));
}

// A copy's SVG and PDF go beside its bitmap or text with their own bytes, and never decide the
// shape of the write: a copy of only SVG and PDF has nothing for arboard to write.
#[test]
fn svg_and_pdf_go_beside_the_bitmap_or_text() {
    use super::{Plan, Primary};
    use crate::clipboard::types::{Flavor, PDF, SVG};

    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec();
    let pdf = b"%PDF-1.7\n".to_vec();
    let flavors = [Flavor::new(SVG, svg.clone()), Flavor::new(PDF, pdf.clone()), Flavor::text("x")];
    let plan = Plan::new(&flavors, None);
    assert_eq!(plan.primary(), Some(Primary::Rich));
    assert_eq!(plan.text.as_ref().map(|text| text.index), Some(2));
    let encoded: Vec<(&str, &[u8])> = plan.encoded.iter().map(|encoded| (encoded.mime, encoded.data)).collect();
    assert_eq!(encoded, vec![(SVG, svg.as_slice()), (PDF, pdf.as_slice())]);

    // The PDF given first still follows the SVG, and only the first of each type is taken.
    let flavors = [Flavor::new(PDF, pdf.clone()), Flavor::new(SVG, svg.clone()), Flavor::new(SVG, b"<svg/>".to_vec())];
    let plan = Plan::new(&flavors, None);
    assert_eq!(plan.primary(), None);
    let encoded: Vec<(&str, &[u8])> = plan.encoded.iter().map(|encoded| (encoded.mime, encoded.data)).collect();
    assert_eq!(encoded, vec![(SVG, svg.as_slice()), (PDF, pdf.as_slice())]);
}

// A clipboard block read back can be longer than what was written: the PNG ends at its IEND chunk
// and the SVG at its last byte that is not NUL, so what this process wrote reads back unchanged.
#[test]
fn padding_after_a_png_or_svg_is_dropped() {
    use super::trim_padding;
    use crate::clipboard::types::{PNG, SVG, TEXT};

    let chunk = |kind: &[u8], data: &[u8]| {
        let mut out = u32::try_from(data.len()).expect("chunk length").to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[1, 2, 3, 4]);
        out
    };
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(chunk(b"IHDR", &[0; 13]));
    png.extend(chunk(b"IDAT", &[0, 0, 0, 0]));
    png.extend(chunk(b"IEND", &[]));
    let mut padded = png.clone();
    padded.extend_from_slice(&[0; 7]);
    assert_eq!(trim_padding(PNG, padded), png);
    assert_eq!(trim_padding(PNG, png.clone()), png, "a PNG with no padding is kept");

    // A PNG whose chunks run past the bytes, or that is not a PNG, is kept whole.
    let cut = png[..png.len() - 6].to_vec();
    assert_eq!(trim_padding(PNG, cut.clone()), cut);
    assert_eq!(trim_padding(PNG, vec![0; 16]), vec![0; 16]);

    assert_eq!(trim_padding(SVG, b"<svg/>\0\0\0".to_vec()), b"<svg/>".to_vec());
    assert_eq!(trim_padding(SVG, b"\0\0".to_vec()), Vec::<u8>::new());
    // UTF-16LE markup keeps the NUL byte of its last character.
    let utf16: Vec<u8> = "<svg/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(trim_padding(SVG, utf16.clone()), utf16);
    let mut padded = utf16.clone();
    padded.extend_from_slice(&[0; 5]);
    assert_eq!(trim_padding(SVG, padded), utf16);
    let mut bom = vec![0xff, 0xfe];
    bom.extend_from_slice(&utf16);
    let mut padded = bom.clone();
    padded.extend_from_slice(&[0; 4]);
    assert_eq!(trim_padding(SVG, padded), bom);
    assert_eq!(trim_padding(TEXT, b"a\0".to_vec()), b"a\0".to_vec(), "other types are kept");
}

// A padded block read over the caller's limit answers that limit, not the padded one the read was given; the padding
// is dropped before the limit applies.
#[test]
fn a_padded_read_over_the_limit_names_the_callers_limit() {
    use super::read_padded;
    use crate::clipboard::types::{ClipboardError, SVG};

    let too_large = read_padded(SVG, 100, |padded| Err(ClipboardError::TooLarge { limit: padded }));
    assert!(matches!(too_large, Err(ClipboardError::TooLarge { limit: 100 })), "{too_large:?}");
    let over = read_padded(SVG, 3, |_| Ok(Some(b"<svg/>".to_vec())));
    assert!(matches!(over, Err(ClipboardError::TooLarge { limit: 3 })), "{over:?}");
    let padded = read_padded(SVG, 6, |_| Ok(Some(b"<svg/>\0\0".to_vec())));
    assert_eq!(padded.unwrap(), Some(b"<svg/>".to_vec()));
    assert!(matches!(read_padded(SVG, 6, |_| Err(ClipboardError::Busy)), Err(ClipboardError::Busy)));
}

// A read whose clipboard sequence changed on every attempt and found nothing is Busy, not an empty
// read; a value the third attempt read is kept, and a stable attempt's result is returned as read.
#[test]
fn a_read_changed_on_every_attempt_is_busy() {
    use super::read_stable;
    use crate::clipboard::types::ClipboardError;

    let mut calls = 0;
    let changed = read_stable(|| {
        calls += 1;
        (Ok::<_, ClipboardError>(None::<u8>), true)
    });
    assert!(matches!(changed, Err(ClipboardError::Busy)), "{changed:?}");
    assert_eq!(calls, 3);
    let mut calls = 0;
    let stable = read_stable(|| {
        calls += 1;
        (Ok(Some(calls)), calls < 2)
    });
    assert_eq!(stable.unwrap(), Some(2));
    let mut calls = 0;
    let rendered = read_stable(|| {
        calls += 1;
        (Ok(Some(calls)), true)
    });
    assert_eq!(rendered.unwrap(), Some(3));
}

// SVG, PDF and the encoded PNG on offer are found by their MIME types on Linux and the BSDs, as
// a read takes them.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn svg_and_pdf_are_found_on_offer() {
    use super::unix::offered_has;
    use crate::clipboard::types::{PDF, PNG, SVG};
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let offered = names(&["TARGETS", "image/svg+xml", "UTF8_STRING"]);
    assert!(offered_has(&offered, SVG, false));
    assert!(!offered_has(&offered, PDF, false));
    assert!(!offered_has(&offered, PNG, false));
    assert!(offered_has(&names(&["application/pdf"]), PDF, false));
    assert!(offered_has(&names(&["image/png"]), PNG, false));
}

// EMF and EPS on offer are found by their MIME types on Linux and the BSDs, as the read that takes them finds them, so
// a deferred read picks them.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn emf_and_eps_are_found_on_offer() {
    use super::unix::offered_has;
    use crate::clipboard::types::{EMF, EPS};
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let offered = names(&["TARGETS", "Application/PostScript", "UTF8_STRING"]);
    assert!(offered_has(&offered, EPS, false));
    assert!(!offered_has(&offered, EMF, false));
    assert!(offered_has(&names(&["image/emf"]), EMF, false));
}

// Files copied in GNOME Files, offered under its own type alone, count as copied files.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_gnome_file_list_alone_is_found_as_copied_files() {
    use super::unix::offered_has;
    use crate::clipboard::types::{GNOME_COPIED_FILES, TEXT, URI_LIST};
    let offered = ["TARGETS".to_string(), "X-Special/GNOME-Copied-Files".to_string()];
    assert!(offered_has(&offered, URI_LIST, false));
    assert!(!offered_has(&offered, GNOME_COPIED_FILES, false));
    assert!(!offered_has(&offered, TEXT, false));
    assert!(!offered_has(&["application/x-kde-cutselection".to_string()], URI_LIST, false));
}

// On X11 a file list past the targets read is still requested and counts as held when the owner's
// reply was cut; a whole reply that does not name it, even one of exactly 128 names, is not.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn an_x11_file_list_past_the_targets_read_is_still_requested() {
    use super::unix::{x11_file_list_target, x11_may_hold_file_list};
    use crate::clipboard::types::URI_LIST;
    let full: Vec<String> = (0..128).map(|i| format!("application/x-type-{i}")).collect();
    assert_eq!(x11_file_list_target(&full, true, URI_LIST), Some(URI_LIST));
    assert_eq!(x11_file_list_target(&full[..120], true, URI_LIST), Some(URI_LIST));
    assert_eq!(x11_file_list_target(&full, false, URI_LIST), None);
    assert!(x11_may_hold_file_list(&full, true));
    assert!(!x11_may_hold_file_list(&full, false));
    let listed = ["TARGETS".to_string(), "Text/URI-List".to_string()];
    assert_eq!(x11_file_list_target(&listed, false, URI_LIST), Some("Text/URI-List"));
    assert!(x11_may_hold_file_list(&["x-special/gnome-copied-files".to_string()], false));
}

// A Wayland offer keeps the file-list types it lists past the first 128 types, and a long offer
// that lists none gains none.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_file_list_past_the_types_kept_is_still_found() {
    use super::unix::{limit_types, offered_has, offered_name};
    use crate::clipboard::types::URI_LIST;
    let mut long: Vec<String> = (0..200).map(|i| format!("application/x-type-{i}")).collect();
    long[150] = "Text/URI-List".to_string();
    long[190] = "x-special/gnome-copied-files".to_string();
    let kept = limit_types(long);
    assert_eq!(kept.len(), 130);
    assert_eq!(offered_name(&kept, URI_LIST), Some("Text/URI-List"));
    assert_eq!(offered_name(&kept, "x-special/gnome-copied-files"), Some("x-special/gnome-copied-files"));
    let none = limit_types((0..200).map(|i| format!("application/x-type-{i}")).collect());
    assert_eq!(none.len(), 128);
    assert!(!offered_has(&none, URI_LIST, false));
}

// A read finds the name an offer lists in any letter case, as discovery does, and reads it by the source's spelling.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_read_finds_the_offered_spelling_of_a_type() {
    use super::unix::{offered_has, offered_name};
    use crate::clipboard::types::{PDF, PNG, SVG};
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let offered = names(&["TARGETS", "IMAGE/SVG+XML", "Image/PNG"]);
    for mime in [SVG, PNG] {
        assert!(offered_has(&offered, mime, false));
    }
    assert_eq!(offered_name(&offered, SVG), Some("IMAGE/SVG+XML"));
    assert_eq!(offered_name(&offered, PNG), Some("Image/PNG"));
    assert_eq!(offered_name(&offered, PDF), None);
}

// A Wayland copy of a bitmap given as pixels only still offers its SVG and PDF: the pixels go on
// offer as a whole PNG, beside the SVG, the PDF and the owner marker. A PNG the caller gave is
// offered as given.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_bitmap_from_pixels_keeps_its_svg_and_pdf() {
    use super::Plan;
    use super::unix::wayland_offer;
    use crate::clipboard::types::{ClipboardImage, Flavor, PDF, PNG, SVG};

    let image = ClipboardImage { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 128] };
    let svg = Flavor::new(SVG, b"<svg/>".to_vec());
    let pdf = Flavor::new(PDF, b"%PDF-1.7".to_vec());
    let flavors = [Flavor::rgba8(&image), svg.clone(), pdf.clone()];
    let (first, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!(first, 0);
    let mimes: Vec<&str> = offer.iter().map(|&(mime, _)| mime).collect();
    assert_eq!(&mimes[..3], [PNG, SVG, PDF]);
    assert_eq!(offer.last().map(|(_, data)| data.as_slice()), Some(&b"owner"[..]));
    let png = &offer[0].1;
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(super::png_end(png), Some(png.len()), "the PNG is whole, through IEND");

    let flavors = [Flavor::rgba8(&image), Flavor::new(PNG, b"given".to_vec()), svg, pdf];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!(offer[0], (PNG, b"given".to_vec()));
}

// An X11 transfer sent in pieces (INCR) is read until its empty piece, and a piece that would take
// the bytes past the cap, counting what is left of it unread, ends the read as too large.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn pieces_add_up_to_the_cap() {
    use super::unix::{Piece, add_piece};
    let mut out = Vec::new();
    assert_eq!(add_piece(&mut out, b"<svg>", 0, 11), Piece::More);
    assert_eq!(add_piece(&mut out, b"</svg>", 0, 11), Piece::More);
    assert_eq!(add_piece(&mut out, b"", 0, 11), Piece::Done);
    assert_eq!(out, b"<svg></svg>");
    assert_eq!(add_piece(&mut out, b"x", 0, 11), Piece::TooLarge);
    let mut out = Vec::new();
    assert_eq!(add_piece(&mut out, b"abcd", 1, 4), Piece::TooLarge);
    assert!(out.is_empty());
}

// Synchronous X11 INCR reads cap the total transfer wait at a short duration so a slow but steady
// owner cannot stall the UI thread for 30 s, while deferred (`try_read_later`) offers keep the full
// 30 s budget.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn synchronous_incr_wait_is_capped_shorter_than_deferred() {
    use std::time::Duration;
    let mut state = super::unix::State::new();
    assert_eq!(state.pieces_wait(), Duration::from_secs(2));
    state.set_deferred(true);
    assert_eq!(state.pieces_wait(), Duration::from_secs(30));
    state.set_deferred(false);
    assert_eq!(state.pieces_wait(), Duration::from_secs(2));
}

// Lookups that share one list of the formats on offer ask the platform for it once, so a deferred
// paste's checks ask an X11 owner for its targets once. A type the platform looks up by its own
// format (PNG on Windows and macOS) takes that answer, even where the list names a bitmap
// `image/png`.
#[test]
fn lookups_list_the_offer_once_and_take_the_platforms_own_answer() {
    use super::held;
    use crate::clipboard::types::{BITMAP, PDF, PNG, SVG, TEXT};

    let mut listed = 0;
    let mut offered = None;
    let mut lookup = |mime: &str, encoded: Option<bool>| {
        held(mime, encoded, &mut offered, || {
            listed += 1;
            vec!["image/png".to_owned(), "image/svg+xml".to_owned()]
        })
    };
    let found: Vec<bool> = [PDF, SVG, BITMAP, TEXT].into_iter().map(|mime| lookup(mime, None)).collect();
    assert_eq!(found, [false, true, true, false]);
    assert!(!lookup(PNG, Some(false)));
    assert!(lookup(PDF, Some(true)));
    assert_eq!(listed, 1);
}

// EPS is read on every platform, so EPS listed among the formats on offer counts as available, and EPS not listed
// does not.
#[test]
fn eps_on_offer_is_available_on_every_platform() {
    use super::held;
    use crate::clipboard::types::EPS;

    let mut offered = None;
    assert!(held(EPS, None, &mut offered, || vec!["application/postscript".to_owned()]));
    let mut offered = None;
    assert!(!held(EPS, None, &mut offered, || vec!["text/plain".to_owned()]));
}

// A Wayland offer serves the copy's text under every plain-text name, never its HTML or SVG
// markup, and a picture with SVG but no text offers no plain text at all.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_offer_serves_plain_text_from_the_text_only() {
    use super::Plan;
    use super::unix::wayland_offer;
    use crate::clipboard::types::{ClipboardImage, Flavor, HTML, SVG};

    let plain_names = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
    let served = |offer: &[(&str, Vec<u8>)], name: &str| offer.iter().find(|&&(mime, _)| mime == name).map(|(_, data)| data.clone());
    let image = ClipboardImage { width: 1, height: 1, rgba: vec![0, 0, 0, 255] };
    let svg = Flavor::new(SVG, b"<svg/>".to_vec());

    let flavors = [Flavor::rgba8(&image), Flavor::new(HTML, b"<b>hi</b>".to_vec()), Flavor::text("hi"), svg.clone()];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    for name in plain_names {
        assert_eq!(served(&offer, name).as_deref(), Some(&b"hi"[..]), "{name}");
    }

    let flavors = [Flavor::rgba8(&image), svg];
    let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    for name in plain_names {
        assert_eq!(served(&offer, name), None, "{name}");
    }
}

// A Wayland picture copy with RTF or MathML but no text or HTML does not offer RTF or MathML and
// must not serve their raw markup under the plain-text names, while a non-picture copy with RTF
// or MathML still falls back to it.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_picture_with_rtf_or_mathml_offers_no_plain_text() {
    use super::Plan;
    use super::unix::wayland_offer;
    use crate::clipboard::types::{ClipboardImage, Flavor, MATHML, RTF};

    let plain_names = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
    let served = |offer: &[(&str, Vec<u8>)], name: &str| offer.iter().find(|&&(mime, _)| mime == name).map(|(_, data)| data.clone());
    let image = ClipboardImage { width: 1, height: 1, rgba: vec![0, 0, 0, 255] };
    let rtf = Flavor::new(RTF, b"{\\rtf1 hi}".to_vec());
    let mathml = Flavor::new(MATHML, b"<math><mi>x</mi></math>".to_vec());

    for extra in [rtf.clone(), mathml.clone()] {
        let flavors = [Flavor::rgba8(&image), extra];
        let (_, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
        assert_eq!(served(&offer, RTF), None);
        assert_eq!(served(&offer, MATHML), None);
        for name in plain_names {
            assert_eq!(served(&offer, name), None, "{name}");
        }
    }

    let rtf_only = [rtf];
    let (_, offer) = wayland_offer(&Plan::new(&rtf_only, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!(served(&offer, RTF).as_deref(), Some(&b"{\\rtf1 hi}"[..]));
    for name in plain_names {
        assert_eq!(served(&offer, name).as_deref(), Some(&b"{\\rtf1 hi}"[..]), "{name}");
    }
}

/// Ported from WordCraft (#7317). An X11 property read is taken only when it came whole and within the cap: over the
/// cap, or with bytes still left to read, it is refused rather than pasted truncated.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn property_reads_must_be_whole_and_capped() {
    use super::unix::complete;
    assert!(complete(10, 0, 10));
    assert!(!complete(11, 0, 10), "over the cap");
    assert!(!complete(8, 4, 10), "more left to read");
    assert!(complete(0, 0, 0));
}

/// Ported from VectorCraft. The enhanced metafile the Windows clipboard holds is copied whole, into a buffer of the
/// size it gives; one of no records or of more than the limit is not copied, and a failed copy gives nothing.
#[test]
fn an_enhanced_metafile_is_copied_within_the_limit() {
    use super::enhmetafile_bits;
    let records: Vec<u8> = (0..40).collect();
    let read = |records: &[u8], fails: bool, limit: usize| {
        let mut copies = 0;
        let got = enhmetafile_bits(
            |buffer| match buffer {
                None => records.len() as u32,
                Some(_) if fails => 0,
                Some(buffer) => {
                    copies += 1;
                    assert_eq!(buffer.len(), records.len());
                    buffer.copy_from_slice(records);
                    records.len() as u32
                }
            },
            limit,
        );
        (got, copies)
    };
    assert_eq!(read(&records, false, 40), (Some(records.clone()), 1));
    assert_eq!(read(&records, false, 39), (None, 0));
    assert_eq!(read(&[], false, 40), (None, 0));
    assert_eq!(read(&records, true, 40), (None, 0));
}

/// An enhanced metafile whose handle cannot be retrieved is passed over, so a read that asks for text or a bitmap
/// after it still finds them; one over the limit is `TooLarge`.
#[test]
fn an_enhanced_metafile_that_cannot_be_retrieved_is_passed_over() {
    use super::read_enhmetafile_with;
    use crate::clipboard::types::ClipboardError;
    let records: Vec<u8> = (0..40).collect();
    let read = |held: Option<&[u8]>, limit: u64| {
        read_enhmetafile_with(
            |buffer| {
                let records = held?;
                if let Some(buffer) = buffer {
                    buffer.copy_from_slice(records);
                }
                Some(records.len() as u32)
            },
            limit,
        )
    };
    assert!(matches!(read(None, 40), Ok(None)));
    assert!(matches!(read(Some(&records), 39), Err(ClipboardError::TooLarge { limit: 39 })));
    assert_eq!(read(Some(&records), 40).ok().flatten(), Some(records.clone()));
}

/// Ported from VectorCraft. Clipboard data is copied only when the size the clipboard gives is from 1 byte to the
/// limit, and the copy is not asked for otherwise.
#[test]
fn clipboard_data_is_copied_only_when_its_size_fits() {
    use super::copy_within;
    let copy = |size: Option<usize>, got: usize| {
        let mut asked = false;
        let data = copy_within(size, 8, || {
            asked = true;
            Some(vec![1; got])
        });
        (data.map(|d| d.len()), asked)
    };
    assert_eq!(copy(Some(8), 8), (Some(8), true));
    assert_eq!(copy(Some(1), 1), (Some(1), true));
    for size in [None, Some(0), Some(9), Some(usize::MAX)] {
        assert_eq!(copy(size, 1), (None, false), "{size:?}");
    }
    // Data that comes to more than the limit after all is refused.
    assert_eq!(copy(Some(8), 9), (None, true));
}

/// Ported from VectorCraft. Text is bounded before the block is copied: two bytes of UTF-16 are at least one of UTF-8,
/// so only the start of the block that could hold `limit` bytes is copied. What is read is measured as UTF-8 up to its
/// first NUL, so padding after the text doesn't count against the limit.
#[test]
fn text_is_bounded_by_what_its_utf8_could_come_to() {
    use super::{utf16_prefix, utf16_text};
    let read = |block: &[u8], limit: u64| {
        let prefix = &block[..utf16_prefix(block.len(), limit)];
        utf16_text(prefix, block.len(), limit).ok()
    };
    for text in ["", "a", "\u{20ac}\u{20ac}\u{20ac}", "\u{1f600}", "a\u{20ac}\u{1f600}\u{ffff}"] {
        let block: Vec<u8> = text.encode_utf16().chain([0; 3]).flat_map(u16::to_le_bytes).collect();
        assert_eq!(read(&block, text.len() as u64).as_deref(), Some(text), "{text:?}");
        if !text.is_empty() {
            assert_eq!(read(&block, text.len() as u64 - 1), None, "{text:?}");
        }
    }
    // `hello` fits five bytes, however much padding its block carries, and only twelve bytes are copied.
    let hello: Vec<u8> = "hello".encode_utf16().chain([0; 4096]).flat_map(u16::to_le_bytes).collect();
    assert_eq!(read(&hello, 5).as_deref(), Some("hello"));
    assert_eq!(utf16_prefix(hello.len(), 5), 12);
    // Text that runs past the copied start is refused, and a block that ends without a NUL is read whole.
    let long: Vec<u8> = "abcdefgh".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(read(&long, 5), None);
    assert_eq!(read(&long, 8).as_deref(), Some("abcdefgh"));
    assert_eq!(utf16_prefix(usize::MAX, u64::MAX), usize::MAX);
}

/// Padding after EPS in a clipboard block is dropped: PostScript text ends at its last byte that is not NUL, and a
/// DOS EPS binary file at the last part its header places.
#[test]
fn padding_after_eps_is_dropped() {
    use super::{DOS_EPS, trim_padding};
    use crate::clipboard::types::EPS;
    let text = b"%!PS-Adobe-3.0 EPSF-3.0\n%%EOF\n".to_vec();
    let padded = [text.as_slice(), &[0; 16]].concat();
    assert_eq!(trim_padding(EPS, padded), text);
    // A header placing PostScript at 30..40 and a TIFF preview at 40..50, then padding.
    let mut dos = DOS_EPS.to_vec();
    for field in [30u32, 10, 0, 0, 40, 10] {
        dos.extend(field.to_le_bytes());
    }
    dos.extend([0xff, 0xff]);
    dos.extend([b'%'; 10]);
    dos.extend([0; 10]);
    let whole = dos.clone();
    dos.extend([0; 32]);
    assert_eq!(trim_padding(EPS, dos), whole);
    // A part that ends past the block, an empty PostScript part, a part inside the header or a header cut short
    // keeps the block whole.
    for (at, value) in [(24, 1000u32), (8, 0), (4, 2)] {
        let mut broken = [whole.as_slice(), &[0; 8]].concat();
        broken[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(trim_padding(EPS, broken.clone()), broken, "{at}");
    }
    assert_eq!(trim_padding(EPS, whole[..28].to_vec()), whole[..28].to_vec());
}

/// A Windows file list (CF_HDROP) of `names`: a DROPFILES header, the names in UTF-16 or one byte a character, each
/// ended by a NUL, and one more NUL.
fn drop_files(names: &[&str], wide: bool) -> Vec<u8> {
    let mut block = vec![];
    block.extend(20u32.to_le_bytes());
    block.extend([0u8; 12]);
    block.extend(u32::from(wide).to_le_bytes());
    for name in names.iter().copied().chain([""]) {
        for unit in name.encode_utf16().chain([0]) {
            if wide {
                block.extend(unit.to_le_bytes());
            } else {
                block.push(unit as u8);
            }
        }
    }
    block
}

/// Ported from VectorCraft. A Windows file list is counted in its block before its names are read.
#[test]
fn a_windows_file_list_is_counted_before_its_names_are_read() {
    use super::drop_files_within;
    const MAX: usize = 1024;
    let names = |n: usize| (0..n).map(|i| format!("C:\\art\\{i}.svg")).collect::<Vec<_>>();
    for wide in [true, false] {
        let list = |n: usize| drop_files(&names(n).iter().map(String::as_str).collect::<Vec<_>>(), wide);
        assert_eq!(drop_files_within(&list(MAX), MAX), Some(true), "{wide}");
        assert_eq!(drop_files_within(&list(MAX + 1), MAX), Some(false), "{wide}");
        assert_eq!(drop_files_within(&list(0), MAX), Some(true), "{wide}");
        // Names past the list's closing NUL are not counted.
        let mut ended = list(2);
        ended.extend(list(MAX + 1).get(20..).expect("names"));
        assert_eq!(drop_files_within(&ended, 2), Some(true), "{wide}");
        // A list cut short counts the names it holds, and is not a whole list while they fit.
        assert_eq!(drop_files_within(&list(3)[..list(3).len() - 4], 2), Some(false), "{wide}");
        assert_eq!(drop_files_within(&list(3)[..list(3).len() - 4], MAX), None, "{wide}");
    }
    // A header cut short, or names that would start inside the header or past the block's end.
    assert_eq!(drop_files_within(&drop_files(&["a"], true)[..19], MAX), None);
    let mut past = drop_files(&["a"], true);
    past[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(drop_files_within(&past, MAX), None);
    let mut inside = drop_files(&["a"], true);
    inside[0..4].copy_from_slice(&4u32.to_le_bytes());
    assert_eq!(drop_files_within(&inside, MAX), None);
    let mut at_end = drop_files(&["a"], true);
    let end = u32::try_from(at_end.len()).expect("size");
    at_end[0..4].copy_from_slice(&end.to_le_bytes());
    assert_eq!(drop_files_within(&at_end, MAX), None);
    // A list whose last name ends with one NUL and the block with it has no closing NUL.
    for wide in [true, false] {
        let whole = drop_files(&["a", "b"], wide);
        let unit = if wide { 2 } else { 1 };
        assert_eq!(drop_files_within(&whole[..whole.len() - unit], MAX), None, "{wide}");
        assert_eq!(drop_files_within(&whole, MAX), Some(true), "{wide}");
    }
}

// On macOS, EPS another app copied is read from the system's EPS type, and that type is listed as
// EPS among the formats on offer.
#[test]
fn macos_reads_eps_under_its_pasteboard_type() {
    use super::pasteboard::{mime, pasteboard_type};
    use crate::clipboard::types::{EPS, PDF, SVG};
    assert_eq!(pasteboard_type(EPS), Some("com.adobe.encapsulated-postscript"));
    assert_eq!(mime("com.adobe.encapsulated-postscript"), Some(EPS));
    assert_eq!(pasteboard_type(PDF), Some("com.adobe.pdf"));
    assert_eq!(pasteboard_type(SVG), Some("public.svg-image"));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn portal_key_validation_and_wayland_file_offer_and_limits() {
    use super::Plan;
    use super::unix::{build_wayland_offer, limit_types, offered_has, offered_name, parse_portal_key, wayland_offer};
    use crate::clipboard::types::{Flavor, GNOME_COPIED_FILES, PORTAL_FILE_TRANSFER, URI_LIST};

    assert_eq!(parse_portal_key(b"  42  ").as_deref(), Some("42"));
    assert_eq!(parse_portal_key(b""), None);
    assert_eq!(parse_portal_key(b"   \n "), None);
    assert_eq!(parse_portal_key(b"bad\0key"), None);
    assert_eq!(parse_portal_key(b"bad\x07key"), None);
    assert_eq!(parse_portal_key(&vec![b'a'; 513]), None);

    let paths = vec![std::path::PathBuf::from("/tmp/example file.txt")];
    let flavors = [Flavor::files(&paths)];
    let plan = Plan::new(&flavors, None);
    assert!(wayland_offer(&plan, b"owner").unwrap().is_none(), "data-control leaves file lists to arboard");
    let (first, offer) = build_wayland_offer(&plan, b"owner", true).unwrap().expect("wl_data_device includes file lists");
    assert_eq!(first, 0);
    assert!(offer.iter().any(|(mime, data)| *mime == URI_LIST && data == b"file:///tmp/example%20file.txt\r\n"));
    assert!(offer.iter().any(|(mime, data)| *mime == GNOME_COPIED_FILES && data == b"copy\nfile:///tmp/example%20file.txt\r\n"));
    assert!(offer.iter().any(|(mime, data)| *mime == "application/x-craft-clipboard-owner" && data == b"owner"));

    let mut long: Vec<String> = (0..200).map(|i| format!("application/x-type-{i}")).collect();
    long[150] = PORTAL_FILE_TRANSFER.to_string();
    long[180] = "application/x-craft-clipboard-owner".to_string();
    let kept = limit_types(long);
    assert!(offered_has(&kept, URI_LIST, true));
    assert_eq!(offered_name(&kept, PORTAL_FILE_TRANSFER), Some(PORTAL_FILE_TRANSFER));
    assert_eq!(offered_name(&kept, "application/x-craft-clipboard-owner"), Some("application/x-craft-clipboard-owner"));
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_html_bom_and_image_decoding_respect_limits() {
    use super::unix::{decode_html_bytes, decode_image_bytes};
    use crate::clipboard::types::ClipboardError;

    assert_eq!(decode_html_bytes(b"<b>hi</b>\0".to_vec()), "<b>hi</b>");
    let mut le = vec![0xFF, 0xFE];
    le.extend("<b>hi</b>\0".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(decode_html_bytes(le), "<b>hi</b>");
    let mut be = vec![0xFE, 0xFF];
    be.extend("<b>hi</b>".encode_utf16().flat_map(u16::to_be_bytes));
    assert_eq!(decode_html_bytes(be), "<b>hi</b>");

    let mut png = Vec::new();
    craft_png::write_8bit(&mut png, 2, 2, craft_png::Layout::Rgba, &[255; 16]).unwrap();
    let img = decode_image_bytes(&png, image::ImageFormat::Png, 64).unwrap();
    assert_eq!((img.width, img.height, img.rgba.len()), (2, 2, 16));
    assert_eq!(decode_image_bytes(&png, image::ImageFormat::Png, 8), Err(ClipboardError::TooLarge { limit: 8 }));
    assert_eq!(decode_image_bytes(b"not a png", image::ImageFormat::Png, 64), Err(ClipboardError::Undecodable));

    let existing = std::env::temp_dir();
    let missing = existing.join("craft-clipboard-nonexistent-path-for-test");
    assert!(!crate::clipboard::backend::all_paths_exist(&[]));
    assert!(crate::clipboard::backend::all_paths_exist(std::slice::from_ref(&existing)));
    assert!(!crate::clipboard::backend::all_paths_exist(&[existing, missing.clone()]));

    // Grayscale PNG whose decoded 1-bpp buffer is under limit (64 KiB < 100 KiB), but whose
    // prospective RGBA8 conversion (256 KiB) exceeds limit, must be rejected before conversion.
    let mut gray_png = Vec::new();
    craft_png::write_8bit(&mut gray_png, 256, 256, craft_png::Layout::Gray, &vec![128; 256 * 256]).unwrap();
    assert_eq!(decode_image_bytes(&gray_png, image::ImageFormat::Png, 100 * 1024), Err(ClipboardError::TooLarge { limit: 100 * 1024 }));
    let decoded_gray = decode_image_bytes(&gray_png, image::ImageFormat::Png, 256 * 1024).unwrap();
    assert_eq!((decoded_gray.width, decoded_gray.height, decoded_gray.rgba.len()), (256, 256, 256 * 1024));

    // HTML alias and BMP image predicates agree with native Wayland readers, while X11/data-control and PNG stay PNG-only.
    use super::unix::{limit_types, offered_has};
    use crate::clipboard::types::{BITMAP, GNOME_COPIED_FILES, HTML, PNG, PORTAL_FILE_TRANSFER, RGBA8};
    assert!(offered_has(&["text/html;charset=utf-8".to_owned()], HTML, false));
    assert!(offered_has(&["text/html;charset=utf-8".to_owned()], HTML, true));
    assert!(offered_has(&["image/bmp".to_owned()], BITMAP, true));
    assert!(offered_has(&["IMAGE/X-BMP".to_owned()], RGBA8, true));
    assert!(!offered_has(&["image/bmp".to_owned()], BITMAP, false));
    assert!(!offered_has(&["IMAGE/X-BMP".to_owned()], RGBA8, false));
    assert!(offered_has(&["image/png".to_owned()], BITMAP, false));
    assert!(!offered_has(&["image/bmp".to_owned()], PNG, true));

    // Repeated case-variants of one reserved MIME type do not crowd out other reserved types.
    let mut crowded: Vec<String> = (0..128).map(|i| format!("application/x-type-{i}")).collect();
    crowded.extend([
        "Text/URI-List".to_owned(),
        "TEXT/URI-LIST".to_owned(),
        "text/uri-list".to_owned(),
        "text/Uri-List".to_owned(),
        "x-special/gnome-copied-files".to_owned(),
        PORTAL_FILE_TRANSFER.to_owned(),
        "application/x-craft-clipboard-owner".to_owned(),
    ]);
    let kept = limit_types(crowded);
    assert_eq!(kept.len(), 132);
    assert!(kept.iter().any(|m| m == "Text/URI-List"));
    assert!(kept.iter().any(|m| m == GNOME_COPIED_FILES));
    assert!(kept.iter().any(|m| m == PORTAL_FILE_TRANSFER));
    assert!(kept.iter().any(|m| m == "application/x-craft-clipboard-owner"));

    // Portal errors fall back to a non-empty parsed URI list, and propagate when no fallback exists.
    use crate::clipboard::backend::resolve_portal_or_fallback;
    let uri_paths = vec![missing];
    let portal_paths = vec![std::env::temp_dir()];
    assert_eq!(resolve_portal_or_fallback(Ok(Some(portal_paths.clone())), Some(uri_paths.clone())), Ok(Some(portal_paths)));
    assert_eq!(resolve_portal_or_fallback(Err(ClipboardError::Other("portal down".to_owned())), Some(uri_paths.clone())), Ok(Some(uri_paths)));
    assert_eq!(
        resolve_portal_or_fallback(Err(ClipboardError::Other("portal down".to_owned())), Some(Vec::new())),
        Err(ClipboardError::Other("portal down".to_owned()))
    );
    assert_eq!(
        resolve_portal_or_fallback(Err(ClipboardError::Other("portal down".to_owned())), None),
        Err(ClipboardError::Other("portal down".to_owned()))
    );
}

const FRAGMENT: &str = "application/x-wordcraft-fragment";

// An app's own type rides in the write beside the text or bitmap that decides its shape, and never decides it itself.
#[test]
fn a_custom_flavour_is_planned_beside_the_text_and_never_alone() {
    use super::{Plan, Primary};
    use crate::clipboard::types::Flavor;

    let flavors = [
        Flavor::text("hi"),
        Flavor::new(FRAGMENT, b"{}".to_vec()),
        Flavor::new(FRAGMENT, b"second".to_vec()),
        Flavor::new(FRAGMENT.to_uppercase(), b"x".to_vec()),
    ];
    let plan = Plan::new(&flavors, None);
    assert_eq!(plan.primary(), Some(Primary::Rich));
    let custom: Vec<(&str, &[u8])> = plan.custom.iter().map(|custom| (custom.mime, custom.data)).collect();
    assert_eq!(custom, vec![(FRAGMENT, &b"{}"[..])], "the first of each type is taken");

    let flavors = [Flavor::new(FRAGMENT, b"{}".to_vec())];
    assert_eq!(Plan::new(&flavors, None).primary(), None, "custom flavours alone are no write");
    let flavors = [Flavor::text("hi"), Flavor::new(FRAGMENT, Vec::new())];
    assert!(Plan::new(&flavors, None).custom.is_empty(), "an empty flavour is not offered");
}

// A Wayland copy offers the app's own type under its own name beside the text, ahead of the owner marker.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_wayland_offer_carries_the_custom_flavour_beside_the_text() {
    use super::Plan;
    use super::unix::wayland_offer;
    use crate::clipboard::types::{Flavor, HTML};

    let flavors = [Flavor::new(HTML, b"<b>hi</b>".to_vec()), Flavor::text("hi"), Flavor::new(FRAGMENT, b"{\"a\":1}".to_vec())];
    let (first, offer) = wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").expect("a Wayland offer");
    assert_eq!(first, 0);
    let served = |name: &str| offer.iter().find(|&&(mime, _)| mime == name).map(|(_, data)| data.clone());
    assert_eq!(served(FRAGMENT).as_deref(), Some(&b"{\"a\":1}"[..]));
    assert_eq!(served("text/plain").as_deref(), Some(&b"hi"[..]), "the text is kept");
    assert_eq!(offer.last().map(|(mime, _)| *mime), Some("application/x-craft-clipboard-owner"));

    let flavors = [Flavor::new(FRAGMENT, b"{}".to_vec())];
    assert!(wayland_offer(&Plan::new(&flavors, None), b"owner").expect("offer").is_none(), "custom alone is no offer");
}

// An app's own type on offer is found under its own name, in any letter case, and no other type is taken for it.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_custom_type_is_found_on_offer_by_its_name() {
    use super::unix::offered_has;
    let offered = vec!["text/plain".to_owned(), "Application/X-WordCraft-Fragment".to_owned()];
    assert!(offered_has(&offered, FRAGMENT, false));
    assert!(!offered_has(&["text/plain".to_owned()], FRAGMENT, false));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn encoded_and_rtf_reads_list_the_offer_once() {
    use super::unix::{Offered, offered_name, read_offered_with, rtf_target};
    use crate::clipboard::types::{PDF, PNG, SVG};

    let mut listed = 0usize;
    let mut read_targets = Vec::new();
    let mut offered = None;
    let mut state = ();

    macro_rules! read_with {
        ($pick:expr) => {
            read_offered_with(
                &mut state,
                &mut offered,
                |_| {
                    listed += 1;
                    Offered { formats: vec!["TARGETS".to_owned(), "Image/PNG".to_owned()], data_device: false, wayland: false }
                },
                $pick,
                |_, wayland, target| {
                    assert!(!wayland);
                    read_targets.push(target.to_owned());
                    Ok((target == "Image/PNG").then(|| b"png".to_vec()))
                },
            )
        };
    }

    assert_eq!(read_with!(|formats| offered_name(formats, SVG).map(str::to_owned)).unwrap(), None);
    assert_eq!(read_with!(|formats| offered_name(formats, PDF).map(str::to_owned)).unwrap(), None);
    assert_eq!(read_with!(|formats| rtf_target(formats).map(str::to_owned)).unwrap(), None);
    assert_eq!(read_with!(|formats| offered_name(formats, PNG).map(str::to_owned)).unwrap(), Some(b"png".to_vec()));
    assert_eq!(listed, 1);
    assert_eq!(read_targets, vec!["Image/PNG"]);
}

// The cached offer of a read keeps a Wayland offer whole, so an app's own type past the first 128 is still found,
// where the capped list a plain `formats` call gives would lose it.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_custom_type_past_the_first_128_offered_is_found() {
    use super::unix::{Offered, limit_types, offered_name, read_offered_with};

    let mut types: Vec<String> = (0..200).map(|index| format!("application/x-filler-{index}")).collect();
    types[150] = FRAGMENT.to_owned();
    assert!(offered_name(&limit_types(types.clone()), FRAGMENT).is_none(), "the capped list misses it");

    let mut offered = None;
    let mut state = ();
    let read = read_offered_with(
        &mut state,
        &mut offered,
        |_| Offered { formats: types.clone(), data_device: false, wayland: true },
        |formats| offered_name(formats, FRAGMENT).map(str::to_owned),
        |_, wayland, target| {
            assert!(wayland);
            Ok((target == FRAGMENT).then(|| b"{}".to_vec()))
        },
    );
    assert_eq!(read.unwrap(), Some(b"{}".to_vec()));
}
