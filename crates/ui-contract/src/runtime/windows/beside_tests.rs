//! Which windows stand beside a modal: the beside window, and the popup windows opened from it.

use super::{MAX_POPUP_DEPTH, PerViewport, Record, beside_modal};
use crate::testing::trial;
use egui::{Context, ViewportId};

fn set(ctx: &Context, viewport: &str, f: impl FnOnce(&mut Record)) -> ViewportId {
    let id = ViewportId::from_hash_of(viewport);
    PerViewport::<Record>::with(ctx, id, f);
    id
}

/// A preview beside the document window's modal, its menu's popup window, and a submenu's under that: all three stand
/// beside the modal from the frame the preview opened in. A lifted layer's window and an unrelated popup do not.
#[trial]
fn a_popup_window_of_a_beside_window_stands_beside_the_same_modal() {
    let ctx = Context::default();
    let document = ViewportId::from_hash_of("document");
    let preview = set(&ctx, "preview", |record| {
        record.owner = Some(document);
        record.beside = Some((7, 9));
    });
    let menu = set(&ctx, "menu", |record| {
        record.owner = Some(preview);
        record.opener = Some(preview);
    });
    let submenu = set(&ctx, "submenu", |record| record.opener = Some(menu));
    for viewport in [preview, menu, submenu] {
        assert_eq!(beside_modal(&ctx, viewport), Some((document, 7)));
    }
    let lifted = set(&ctx, "lifted", |record| {
        record.opener = Some(preview);
        record.lifted = true;
    });
    let unrelated = set(&ctx, "unrelated", |record| record.opener = Some(document));
    assert_eq!(beside_modal(&ctx, lifted), None);
    assert_eq!(beside_modal(&ctx, unrelated), None);
}

/// A loop of openers ends the search instead of running on.
#[trial]
fn an_opener_loop_finds_no_modal() {
    let ctx = Context::default();
    let b = ViewportId::from_hash_of("b");
    let a = set(&ctx, "a", |record| record.opener = Some(b));
    set(&ctx, "b", |record| record.opener = Some(a));
    assert_eq!(beside_modal(&ctx, a), None);
}

/// A popup window `hops` openers below a beside window.
fn popup_below_beside(ctx: &Context, chain: &str, hops: usize) -> ViewportId {
    let document = ViewportId::from_hash_of("document");
    let mut at = set(ctx, &format!("{chain} beside"), |record| {
        record.owner = Some(document);
        record.beside = Some((3, 4));
    });
    for hop in 0..hops {
        let opener = at;
        at = set(ctx, &format!("{chain} popup {hop}"), |record| record.opener = Some(opener));
    }
    at
}

/// The search looks at the window and its openers up to the depth cap: a beside window at the last level it reaches is
/// found, and one a level further up is not.
#[trial]
fn the_opener_search_stops_at_its_depth_cap() {
    let ctx = Context::default();
    let document = ViewportId::from_hash_of("document");
    let deepest = popup_below_beside(&ctx, "reached", MAX_POPUP_DEPTH - 1);
    assert_eq!(beside_modal(&ctx, deepest), Some((document, 3)));
    let beyond = popup_below_beside(&ctx, "beyond", MAX_POPUP_DEPTH);
    assert_eq!(beside_modal(&ctx, beyond), None);
}
