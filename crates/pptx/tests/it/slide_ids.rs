//! Slide ids (`p:sldId/@id`) survive a save: other tools key slides on them.

use std::sync::Arc;

use craft_pptx::{Section, SlideId};

use crate::common::{self, add_slide, deck, export, import, part};

/// The `id` of every `<{tag} id="…">` in `xml`, in document order.
fn ids(xml: &str, tag: &str) -> Vec<u32> {
    let open = format!("<{tag} id=\"");
    xml.split(&open).skip(1).filter_map(|rest| rest.split('"').next()?.parse().ok()).collect()
}

/// A three-slide deck in one section, saved with the slide ids 257, 451 and 410: out of order
/// and with gaps, as a deck has after slides were deleted and moved.
fn reordered_deck() -> Vec<u8> {
    let mut p = deck();
    add_slide(&mut p);
    add_slide(&mut p);
    let slides = p.slides.iter().map(|s| s.id).collect();
    p.sections.push(Section { name: "All".into(), slides });
    let written = export(&p);
    assert_eq!(ids(&part(&written, "ppt/presentation.xml"), "p:sldId"), [256, 257, 258], "the stand-in ids this fixture rewrites");
    common::rewrite(
        &written,
        |name, data| {
            if name != "ppt/presentation.xml" {
                return Some(data.to_vec());
            }
            // Highest first, so no id is rewritten twice; `sldId id=` covers the slide list and
            // the section's list.
            let xml = String::from_utf8(data.to_vec()).unwrap();
            Some(
                xml.replace("sldId id=\"258\"", "sldId id=\"410\"")
                    .replace("sldId id=\"257\"", "sldId id=\"451\"")
                    .replace("sldId id=\"256\"", "sldId id=\"257\"")
                    .into_bytes(),
            )
        },
        &[],
    )
}

#[test]
fn slide_ids_are_written_back_as_read() {
    let saved = export(&import(&reordered_deck()));
    let pres = part(&saved, "ppt/presentation.xml");
    assert_eq!(ids(&pres, "p:sldId"), [257, 451, 410]);
    assert_eq!(ids(&pres, "p14:sldId"), [257, 451, 410], "the section names the slides by the same ids");
}

#[test]
fn added_and_copied_slides_get_unused_ids_above_the_highest() {
    let mut p = import(&reordered_deck());
    let mut copy = (*p.slides[0]).clone();
    copy.id = SlideId(p.alloc_id().unwrap());
    p.slides.insert(1, Arc::new(copy));
    add_slide(&mut p);

    let written = ids(&part(&export(&p), "ppt/presentation.xml"), "p:sldId");
    assert_eq!(written.len(), 5);
    assert_eq!([written[0], written[2], written[3]], [257, 451, 410], "the read slides keep theirs");
    for new in [written[1], written[4]] {
        assert!(new > 451, "a new slide's id {new} is above the deck's highest: {written:?}");
    }
    assert_ne!(written[1], written[4], "{written:?}");
}

#[test]
fn a_slide_read_without_a_valid_id_is_written_with_an_unused_valid_one() {
    let mut p = deck();
    add_slide(&mut p);
    let written = export(&p);
    assert_eq!(ids(&part(&written, "ppt/presentation.xml"), "p:sldId"), [256, 257], "the stand-in ids this fixture rewrites");
    // The second slide's id is removed; it reads as 0, below the valid range.
    let damaged = common::rewrite(
        &written,
        |name, data| {
            if name != "ppt/presentation.xml" {
                return Some(data.to_vec());
            }
            Some(String::from_utf8(data.to_vec()).unwrap().replace("<p:sldId id=\"257\" ", "<p:sldId ").into_bytes())
        },
        &[],
    );

    let ids = ids(&part(&export(&import(&damaged)), "ppt/presentation.xml"), "p:sldId");
    assert_eq!(ids.len(), 2, "both slides are kept: {ids:?}");
    assert!(ids.iter().all(|id| (256..=0x7FFF_FFFF).contains(id)), "every id is in ST_SlideId's range: {ids:?}");
    assert_ne!(ids[0], ids[1], "{ids:?}");
}

#[test]
fn new_slides_after_one_with_the_highest_id_wrap_round_to_free_ones() {
    let mut p = deck();
    add_slide(&mut p);
    let written = export(&p);
    assert_eq!(ids(&part(&written, "ppt/presentation.xml"), "p:sldId"), [256, 257], "the stand-in ids this fixture rewrites");
    // The second slide has the top of ST_SlideId's range, so there is no id above the highest.
    let at_top = common::rewrite(
        &written,
        |name, data| {
            if name != "ppt/presentation.xml" {
                return Some(data.to_vec());
            }
            Some(String::from_utf8(data.to_vec()).unwrap().replace("<p:sldId id=\"257\" ", "<p:sldId id=\"2147483647\" ").into_bytes())
        },
        &[],
    );
    let mut p = import(&at_top);
    for _ in 0..3 {
        add_slide(&mut p);
    }
    let ids = ids(&part(&export(&p), "ppt/presentation.xml"), "p:sldId");
    assert_eq!(&ids[..2], [256, 0x7FFF_FFFF], "the read ids are kept: {ids:?}");
    assert!(ids.iter().all(|id| (256..=0x7FFF_FFFF).contains(id)), "every id is in ST_SlideId's range: {ids:?}");
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), 5, "the new slides get free ids: {ids:?}");
}
