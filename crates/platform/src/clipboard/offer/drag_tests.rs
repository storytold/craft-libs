//! What a drag offers against what a clipboard write of the same parts puts on the macOS pasteboard.

use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use super::pasteboard::{Item, plan_items};
use super::tests::{TEST_FRAGMENT, decode, files_in, pixels, png};
use super::{Decode, Plan};
use crate::clipboard::pasteboard_drag::PasteboardDrag;
use crate::clipboard::types::{ClipCopy, ClipboardLimits, CopyPart, EPS, Flavor, HTML, MATHML, PDF, PNG, RTF, SVG, TEXT, URI_LIST};
use crate::drag_out::DragPart;

/// The MIME types of the parts made so far, in the order they were made.
type Made = Arc<Mutex<Vec<String>>>;

/// A drag of `flavors`, each made only when it is asked for, and the record of those made.
fn drag_of(flavors: &[Flavor], decode: Option<Decode>) -> (PasteboardDrag, Made) {
    let made = Made::default();
    let parts = flavors.iter().cloned().map(|flavor| {
        let made = made.clone();
        CopyPart::later(flavor.mime.clone(), move || {
            made.lock().unwrap_or_else(PoisonError::into_inner).push(flavor.mime.to_string());
            Some(flavor.data.clone())
        })
    });
    (PasteboardDrag::new(DragPart::all(ClipCopy::new(parts)), decode), made)
}

/// The types and data a clipboard write of `flavors` sets.
fn written(flavors: &[Flavor], decode: Option<Decode>) -> Vec<(String, Vec<u8>)> {
    let plan = Plan::new(flavors, decode.as_ref());
    let bytes = |item: Item<'_>| match item {
        Item::String(text) => text.into_owned().into_bytes(),
        Item::Data(data) => data.into_owned(),
    };
    plan_items(&plan).into_iter().map(|(_, name, item)| (name.to_owned(), bytes(item))).collect()
}

fn decoder(reads: bool) -> Option<Decode> {
    reads.then(|| Box::new(decode) as Decode)
}

// Each format goes under the name and with the bytes a Copy gives it, in the same order, a type nothing can offer (EPS)
// and an unregistered one left out by both.
#[test]
fn a_drag_offers_what_a_copy_writes() {
    let flavors = [
        TEST_FRAGMENT.flavor(b"fragment".to_vec()),
        Flavor::new(SVG, b"<svg/>".to_vec()),
        Flavor::new(PDF, b"%PDF".to_vec()),
        Flavor::new(EPS, b"%!PS".to_vec()),
        Flavor::new(PNG, png()),
        Flavor::new(HTML, "<b>é</b>".as_bytes().to_vec()),
        Flavor::new(RTF, b"{\\rtf1 x}".to_vec()),
        Flavor::new(MATHML, b"<math/>".to_vec()),
        Flavor::new("application/x-test-unregistered", b"p".to_vec()),
        Flavor::text("é"),
    ];
    for reads in [true, false] {
        let (drag, _) = drag_of(&flavors, decoder(reads));
        let offered: Vec<_> = drag.types().into_iter().map(|name| (name.clone(), drag.data(&name).expect("data"))).collect();
        assert_eq!(offered, written(&flavors, decoder(reads)), "with a decoder: {reads}");
    }
}

// Two parts can give one type: the drag picks the one a Copy picks, when the first is empty, is a PNG the decoder can't
// read, or comes after pixels.
#[test]
fn a_type_with_several_sources_takes_the_one_a_copy_takes() {
    let broken = || Flavor::new(PNG, b"broken".to_vec());
    let cases = [
        vec![Flavor::new(SVG, Vec::new()), Flavor::new(SVG, b"<svg/>".to_vec())],
        vec![Flavor::text("first"), Flavor::text("second")],
        vec![broken(), Flavor::text("x"), Flavor::rgba8(&pixels())],
        vec![Flavor::rgba8(&pixels()), broken()],
        vec![broken(), Flavor::new(PNG, png())],
        vec![Flavor::new(PNG, png()), Flavor::rgba8(&pixels())],
    ];
    for flavors in cases {
        for reads in [true, false] {
            let (drag, _) = drag_of(&flavors, decoder(reads));
            let written = written(&flavors, decoder(reads));
            let types = drag.types();
            assert!(written.iter().all(|(name, _)| types.contains(name)));
            let given: Vec<_> = written.iter().map(|(name, _)| (name.clone(), drag.data(name).unwrap_or_default())).collect();
            assert_eq!(given, written, "{flavors:?}, with a decoder: {reads}");
            for name in drag.types() {
                assert!(drag.data(&name).is_none() || written.iter().any(|(held, _)| *held == name), "{name} is not in the copy");
            }
        }
    }
}

#[test]
fn a_renderer_can_read_another_type_from_the_same_offer() {
    let reach = Arc::new(OnceLock::<Weak<PasteboardDrag>>::new());
    let parts = [
        CopyPart::later(SVG, {
            let reach = reach.clone();
            move || {
                let offer = reach.get()?.upgrade()?;
                if !offer.decoder_is_unlocked() {
                    return None;
                }
                offer.data("public.utf8-plain-text")
            }
        }),
        Flavor::text("x").into(),
    ];
    let drag = Arc::new(PasteboardDrag::new(DragPart::all(ClipCopy::new(parts)), decoder(true)));
    assert!(reach.set(Arc::downgrade(&drag)).is_ok());
    assert_eq!(drag.data("public.svg-image").as_deref(), Some(&b"x"[..]));
    assert_eq!(drag.data("public.utf8-plain-text").as_deref(), Some(&b"x"[..]));
}

// Nothing is made to list the types. A request makes its own part and no other, and a second request, or one for the
// part's other type, uses what was made.
#[test]
fn a_part_is_made_when_its_type_is_asked_for_and_once() {
    let flavors = [Flavor::new(SVG, b"<svg/>".to_vec()), Flavor::new(PNG, png()), Flavor::text("x")];
    let (drag, made) = drag_of(&flavors, decoder(true));
    assert!(drag.types().contains(&"public.tiff".to_owned()));
    assert!(drag.files().is_none());
    assert!(made.lock().unwrap().is_empty(), "listing the types makes nothing");
    for name in ["public.png", "public.tiff", "public.png"] {
        assert!(drag.data(name).is_some(), "{name}");
    }
    assert_eq!(*made.lock().unwrap(), [PNG]);
    assert!(drag.data("public.html").is_none());
    assert_eq!(*made.lock().unwrap(), [PNG], "a type not on offer makes nothing");

    // Pixels before a PNG matter to it only when a decoder could refuse it.
    let (drag, made) = drag_of(&[Flavor::rgba8(&pixels()), Flavor::new(PNG, png())], None);
    assert!(drag.data("public.png").is_some());
    assert_eq!(*made.lock().unwrap(), [PNG]);
}

/// The PNGs a decoder was given, in order.
type Decoded = Arc<Mutex<Vec<Vec<u8>>>>;

/// The tests' decoder, and the record of what it was given.
fn recorded_decoder() -> (Option<Decode>, Decoded) {
    let decoded = Decoded::default();
    let record = decoded.clone();
    let read: Decode = Box::new(move |bytes| {
        record.lock().unwrap_or_else(PoisonError::into_inner).push(bytes.to_vec());
        decode(bytes)
    });
    (Some(read), decoded)
}

// A receiver asks for the PNG and the TIFF one after the other, in either order. A PNG the decoder can't read is
// remembered too while the parts after it are tried.
#[test]
fn each_png_is_decoded_once_for_all_types() {
    let given = |data: &[u8]| Flavor::new(PNG, data.to_vec());
    for flavors in [vec![given(&png())], vec![given(b"broken"), given(b"cut"), given(&png())]] {
        let written = written(&flavors, decoder(true));
        let copied = |name: &str| written.iter().find(|(held, _)| held == name).map(|(_, data)| data.clone());
        for names in [["public.png", "public.tiff"], ["public.tiff", "public.png"]] {
            let (decode, decoded) = recorded_decoder();
            let (drag, _) = drag_of(&flavors, decode);
            for name in names {
                assert_eq!(drag.data(name), copied(name), "{name} of {names:?}");
            }
            let all: Vec<_> = flavors.iter().map(|flavor| flavor.data.clone()).collect();
            assert_eq!(*decoded.lock().unwrap(), all, "{names:?}");
        }
    }
}

// After the drag the system can hold the offer for long, so it holds no pixels then: the TIFF is made from the PNG again.
#[test]
fn released_pixels_are_made_again_for_a_late_request() {
    let flavors = [Flavor::new(PNG, png())];
    let written = written(&flavors, decoder(true));
    let (decode, decoded) = recorded_decoder();
    let (drag, _) = drag_of(&flavors, decode);
    assert_eq!(drag.data("public.png"), Some(png()));
    drag.release_pixels();
    assert_eq!(drag.data("public.png"), Some(png()));
    assert_eq!(decoded.lock().unwrap().len(), 1, "that the PNG can be read is still known");
    let tiff = written.iter().find(|(name, _)| name == "public.tiff").map(|(_, data)| data.clone());
    assert!(tiff.is_some());
    assert_eq!(drag.data("public.tiff"), tiff);
    assert_eq!(decoded.lock().unwrap().len(), 2);
}

// The drag can end on the UI thread while another thread reads a PNG. The end does not wait for the decoder, and the
// pixels that come out of it later are not kept.
#[test]
fn a_drag_can_end_while_a_png_is_decoded() {
    let reach = Arc::new(OnceLock::<Weak<PasteboardDrag>>::new());
    let could_end = Arc::new(Mutex::new(Vec::new()));
    let ending: Decode = {
        let (reach, could_end) = (reach.clone(), could_end.clone());
        Box::new(move |bytes| {
            let drag = reach.get()?.upgrade()?;
            let can = drag.can_release_pixels();
            could_end.lock().unwrap().push(can);
            if can {
                drag.release_pixels();
            }
            decode(bytes)
        })
    };
    let (drag, _) = drag_of(&[Flavor::new(PNG, png())], Some(ending));
    let drag = Arc::new(drag);
    assert!(reach.set(Arc::downgrade(&drag)).is_ok());
    assert_eq!(drag.data("public.png"), Some(png()));
    assert_eq!(*could_end.lock().unwrap(), [true]);
    assert!(drag.data("public.tiff").is_some());
    assert_eq!(*could_end.lock().unwrap(), [true, true], "the TIFF reads the PNG again");
}

// A part that makes nothing, panics, or makes an app type over its limit answers with no data and leaves the others.
#[test]
fn a_part_that_fails_gives_no_data() {
    let over = usize::try_from(ClipboardLimits::DEFAULT.app_bytes).unwrap() + 1;
    TEST_FRAGMENT.register();
    let made = Made::default();
    let record = |mime: &'static str, render: fn() -> Option<Vec<u8>>| {
        let made = made.clone();
        CopyPart::later(mime, move || {
            made.lock().unwrap().push(mime.to_owned());
            render()
        })
    };
    let parts = [
        record(SVG, || None),
        record(PDF, || panic!("no PDF")),
        CopyPart::later(TEST_FRAGMENT.mime, {
            let made = made.clone();
            move || {
                made.lock().unwrap().push(TEST_FRAGMENT.mime.to_owned());
                Some(vec![0; over])
            }
        }),
        Flavor::text("x").into(),
    ];
    let drag = PasteboardDrag::new(DragPart::all(ClipCopy::new(parts)), None);
    for _ in 0..2 {
        for name in ["public.svg-image", "com.adobe.pdf", TEST_FRAGMENT.macos] {
            assert_eq!(drag.data(name), None, "{name}");
        }
    }
    assert_eq!(*made.lock().unwrap(), [SVG, PDF, TEST_FRAGMENT.mime]);
    assert_eq!(drag.data("public.utf8-plain-text").as_deref(), Some(&b"x"[..]));
}

// Bytes the app has already are known to be empty, so their type is not offered; empty text is, as in a Copy.
#[test]
fn an_empty_ready_part_is_not_offered() {
    TEST_FRAGMENT.register();
    let over = usize::try_from(ClipboardLimits::DEFAULT.app_bytes).unwrap() + 1;
    let parts = [Flavor::new(SVG, Vec::new()).into(), TEST_FRAGMENT.flavor(vec![0; over]).into(), Flavor::new(TEXT, Vec::new()).into()];
    let drag = PasteboardDrag::new(DragPart::all(ClipCopy::new(parts)), None);
    assert_eq!(drag.types(), ["public.utf8-plain-text"]);
    assert_eq!(drag.data("public.utf8-plain-text"), Some(Vec::new()));
}

#[test]
fn a_malformed_ready_image_is_left_out_of_the_pasteboard_offer() {
    let mut cut = Flavor::rgba8(&pixels());
    cut.data.truncate(8);
    let flavors = [cut, Flavor::text("x"), Flavor::rgba8(&pixels())];
    for flavors in [&flavors[..2], &flavors[..]] {
        let drag = PasteboardDrag::new(DragPart::all(ClipCopy::new(flavors.iter().cloned().map(CopyPart::from))), None);
        let offered: Vec<_> = drag.types().into_iter().map(|name| (name.clone(), drag.data(&name).expect("data"))).collect();
        assert_eq!(offered, written(flavors, None));
        if flavors.len() == 2 {
            assert_eq!(drag.data("public.tiff"), None);
        }
    }
}

#[test]
fn a_ready_bitmap_needs_exactly_its_declared_pixels() {
    let valid = Flavor::rgba8(&pixels());
    let mut long = valid.clone();
    long.data.push(0);
    let mut zero = valid.clone();
    zero.data[..4].fill(0);
    let mut overflow = valid.clone();
    overflow.data[..8].fill(255);
    let short = Flavor::new(crate::clipboard::RGBA8, vec![0; 7]);
    for flavor in [long, zero, overflow, short] {
        let drag = PasteboardDrag::new(DragPart::all(ClipCopy::new([flavor.into()])), None);
        assert!(drag.types().is_empty());
    }
    let drag = PasteboardDrag::new(DragPart::all(ClipCopy::new([valid.into()])), None);
    assert!(drag.types().contains(&"public.tiff".to_owned()));
}

// The files of a file list are read when the drag starts, before the types only when the list comes first; a list that
// names no existing file gives none.
#[test]
fn files_keep_their_place_among_the_types() {
    let (dir, paths, resolved) = files_in(&["a b.svg", "é.pdf"]);
    let list = Flavor::files(&paths);
    let (drag, made) = drag_of(&[list.clone(), Flavor::text("x")], None);
    for _ in 0..2 {
        assert_eq!(drag.files(), Some((resolved.clone(), true)));
    }
    assert_eq!(*made.lock().unwrap(), [URI_LIST]);
    let (drag, _) = drag_of(&[Flavor::text("x"), list.clone()], None);
    assert_eq!(drag.files(), Some((resolved.clone(), false)));
    let (drag, _) = drag_of(&[Flavor::files(&[dir.path().join("gone.svg")]), list], None);
    assert_eq!((drag.files(), drag.types()), (Some((resolved, true)), Vec::new()));
    let (drag, _) = drag_of(&[Flavor::files(&[dir.path().join("gone.svg")]), Flavor::text("x")], None);
    assert_eq!(drag.files(), None);
    // The tests run in the crate's folder.
    let relative = std::path::PathBuf::from("Cargo.toml");
    let (drag, _) = drag_of(&[Flavor::files(std::slice::from_ref(&relative))], None);
    assert_eq!(drag.files(), Some((vec![std::path::absolute(relative).unwrap()], true)), "a relative path is offered as its absolute one");
}
