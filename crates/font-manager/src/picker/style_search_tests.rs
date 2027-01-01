//! Search results in the font picker, using the repository's existing bundled test faces.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::EditEvent;
use craft_font_catalog::{Catalog, Limits, Os, Source};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Key, Modifiers};

use super::FontPicker;
use crate::FontEnv;

#[derive(Default)]
struct Edits {
    picks: Vec<(String, Option<String>)>,
    family: Vec<EditEvent<String>>,
}

fn picker() -> (Fixture, Rc<RefCell<Edits>>) {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in [
        include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf").as_slice(),
        include_bytes!("../../../ui-contract/fonts/inter/Inter-SemiBold.ttf").as_slice(),
        epaint_default_fonts::HACK_REGULAR,
    ] {
        assert!(catalog.add_bytes(bytes.to_vec(), Source::Bundled, &Limits::default()).is_ok(), "bundled face");
    }
    catalog.rescan();
    let mut family = String::new();
    let edits = Rc::new(RefCell::new(Edits::default()));
    let seen = Rc::clone(&edits);
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).search_styles(true).show(ui);
        let mut seen = seen.borrow_mut();
        seen.family.extend(out.edit.events);
        if let Some(family) = out.picked {
            seen.picks.push((family, out.picked_style));
        }
    });
    fx.in_room(Room::Window).settle();
    (fx, edits)
}

fn query(text: &str) -> (Fixture, Rc<RefCell<Edits>>) {
    let (mut fx, edits) = picker();
    fx.key(Key::Tab, Modifiers::NONE).type_text(text).settle();
    (fx, edits)
}

#[trial]
fn search_flattens_matching_faces_and_keeps_each_family_together() {
    let (fx, _) = query("e");
    let (hack, regular, semibold) = (fx.by_label("Hack Regular"), fx.by_label("Inter Regular"), fx.by_label("Inter SemiBold"));
    assert!(hack.is_some(), "a style-only substring match");
    assert!(regular.is_some(), "the first matching Inter style");
    assert!(semibold.is_some(), "the second matching Inter style");
    let (Some(hack), Some(regular), Some(semibold)) = (hack, regular, semibold) else { return };
    assert!(
        (hack.rect.top() < regular.rect.top() && hack.rect.top() < semibold.rect.top())
            || (hack.rect.top() > regular.rect.top() && hack.rect.top() > semibold.rect.top()),
        "the two styles from Inter are adjacent"
    );
    assert!(fx.by_role(Role::LIST_BOX_OPTION).iter().any(|row| row.node == regular.node));
    assert!(fx.by_label("Expand Inter").is_none(), "a style result has no disclosure");

    let (fx, _) = query("La ReG");
    assert!(fx.by_label("Hack Regular").is_some());
    assert!(fx.by_label("Inter Regular").is_some());
    assert!(fx.by_label("Inter SemiBold").is_none(), "every query word must match the same face");
}

#[trial]
fn enter_and_click_each_pick_one_exact_matching_style() {
    for (text, keyboard) in [("Inter", false), ("bOlD tEr", true)] {
        let (mut fx, edits) = query(text);
        let semibold = fx.by_label("Inter SemiBold");
        assert!(semibold.is_some(), "matches words across the style and family names");
        let Some(semibold) = semibold else { return };
        assert_eq!(fx.by_label("Inter Regular").is_some(), text == "Inter", "only the family query matches both styles");
        assert!(edits.borrow().picks.is_empty(), "typing alone commits nothing");
        if keyboard {
            fx.key(Key::Enter, Modifiers::NONE);
        } else {
            fx.click(&semibold);
        }
        fx.settle();
        let edits = edits.borrow();
        assert_eq!(edits.picks, [("Inter".into(), Some("SemiBold".into()))]);
        assert!(matches!(&edits.family[..], [EditEvent::Set { after, .. }] if after == "Inter"), "one family change accompanies the exact style");
        assert!(fx.by_label("Inter SemiBold").is_none(), "choosing the face closes the results");
    }
}

/// Enter on a query that is a family's whole name commits the typed name: the family alone, no style, as a name
/// typed without the list does. A partial query's Enter still picks the lead face.
#[trial]
fn enter_on_a_whole_family_name_picks_the_family_alone() {
    let (mut fx, edits) = query("inter");
    assert!(fx.by_label("Inter Regular").is_some(), "the search lists the faces");
    fx.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(edits.borrow().picks, [("Inter".into(), None)]);

    let (mut fx, edits) = query("inte");
    fx.key(Key::Enter, Modifiers::NONE).settle();
    let picks = &edits.borrow().picks;
    assert!(matches!(&picks[..], [(family, Some(_))] if family == "Inter"), "a partial name picks the lead face: {picks:?}");
}
