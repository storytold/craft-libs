//! The arrow keys in the font picker's style search, and which face Enter then picks.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::EditEvent;
use craft_font_catalog::{Catalog, Limits, Os, Source};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Event, Key, Modifiers};

use super::{FontPick, FontPicker};
use crate::FontEnv;

const FACES: [(&str, &str); 3] = [("Hack", "Regular"), ("Inter", "Regular"), ("Inter", "SemiBold")];

#[derive(Default)]
struct Seen {
    picks: Vec<(String, Option<String>)>,
    /// How each of `picks` was made.
    picked_by: Vec<Option<FontPick>>,
    edits: Vec<EditEvent<String>>,
}

/// The picker, with its field focused and nothing typed. `search_styles`: the picker searches the faces' styles too;
/// `more`: faces added to the three of `FACES`.
fn focused(search_styles: bool, more: &[&[u8]]) -> (Fixture, Rc<RefCell<Seen>>) {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    for bytes in [
        include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf").as_slice(),
        include_bytes!("../../../ui-contract/fonts/inter/Inter-SemiBold.ttf").as_slice(),
        epaint_default_fonts::HACK_REGULAR,
    ]
    .into_iter()
    .chain(more.iter().copied())
    {
        assert!(catalog.add_bytes(bytes.to_vec(), Source::Bundled, &Limits::default()).is_ok(), "bundled face");
    }
    catalog.rescan();
    let mut family = String::new();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = Rc::clone(&seen);
    let mut fx = Fixture::new(move |ui| {
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).search_styles(search_styles).show(ui);
        let mut seen = shown.borrow_mut();
        seen.edits.extend(out.edit.events);
        if let Some(family) = out.picked {
            seen.picks.push((family, out.picked_style));
            seen.picked_by.push(out.picked_by);
        }
    });
    fx.in_room(Room::Window).settle();
    fx.key(Key::Tab, Modifiers::NONE);
    (fx, seen)
}

/// The picker with `text` typed in its field.
fn search(text: &str) -> (Fixture, Rc<RefCell<Seen>>) {
    let (mut fx, seen) = focused(true, &[]);
    fx.type_text(text).settle();
    (fx, seen)
}

/// The listed faces from the top down, as picks.
fn listed(fx: &Fixture) -> Vec<(String, Option<String>)> {
    let mut rows: Vec<_> = FACES
        .iter()
        .filter_map(|(family, style)| {
            fx.by_label(&format!("{family} {style}")).map(|row| (row.rect.top(), (family.to_string(), Some(style.to_string()))))
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, pick)| pick).collect()
}

fn press(fx: &mut Fixture, keys: &[Key]) {
    for key in keys {
        fx.key(*key, Modifiers::NONE).settle();
    }
}

#[trial]
fn each_down_and_enter_pick_the_listed_row_it_reached() {
    // A family's whole name, part of one, and a query that several families match.
    for text in ["inter", "inte", "e"] {
        for downs in 1..=2 {
            let (mut fx, seen) = search(text);
            let rows = listed(&fx);
            assert!(rows.len() >= 2, "{text} lists several faces");
            press(&mut fx, &vec![Key::ArrowDown; downs]);
            assert!(seen.borrow().picks.is_empty(), "the arrows pick nothing");
            press(&mut fx, &[Key::Enter]);
            let seen = seen.borrow();
            assert_eq!(seen.picks, [rows[downs - 1].clone()], "{text}, Down {downs} times");
            assert_eq!(seen.edits.len(), 1, "one family change comes with the style: {:?}", seen.edits);
        }
    }
}

#[trial]
fn an_arrow_that_cannot_move_still_makes_enter_pick_the_row() {
    let (mut fx, seen) = search("hack");
    assert_eq!(listed(&fx).len(), 1);
    press(&mut fx, &[Key::ArrowDown, Key::Enter]);
    assert_eq!(seen.borrow().picks, [("Hack".into(), Some("Regular".into()))], "Down on the only row");

    let (mut fx, seen) = search("inter");
    let rows = listed(&fx);
    press(&mut fx, &[Key::ArrowUp, Key::Enter]);
    assert_eq!(seen.borrow().picks, [rows[0].clone()], "Up on the first row");
}

/// Typing on lists new results: the search starts over, and the whole name with no arrow key after it commits the name.
#[trial]
fn typing_after_an_arrow_starts_the_search_over() {
    let (mut fx, seen) = search("inte");
    press(&mut fx, &[Key::ArrowDown, Key::ArrowDown]);
    fx.type_text("r").settle();
    let rows = listed(&fx);
    press(&mut fx, &[Key::Enter]);
    assert_eq!(seen.borrow().picks, [("Inter".into(), None)]);
    assert_eq!(seen.borrow().picked_by, [Some(FontPick::Typed)]);

    let (mut fx, seen) = search("inte");
    press(&mut fx, &[Key::ArrowDown, Key::ArrowDown]);
    fx.type_text("r").settle();
    press(&mut fx, &[Key::ArrowDown, Key::Enter]);
    assert_eq!(seen.borrow().picks, [rows[0].clone()], "the first Down after typing selects the first result again");
    assert_eq!(seen.borrow().picked_by, [Some(FontPick::Row)]);
}

/// A typo that finds nothing and is taken back leaves the highlight where the arrows put it.
#[trial]
fn a_corrected_typo_keeps_the_row_the_arrows_reached() {
    for after in [vec![Key::Enter], vec![Key::ArrowDown, Key::Enter]] {
        let (mut fx, seen) = search("inter");
        let rows = listed(&fx);
        press(&mut fx, &[Key::ArrowDown, Key::ArrowDown]);
        fx.type_text("x").settle();
        assert!(listed(&fx).is_empty(), "the typo finds nothing");
        press(&mut fx, &[Key::Backspace]);
        assert_eq!(listed(&fx), rows, "the results are back");
        press(&mut fx, &after);
        assert_eq!(seen.borrow().picks, [rows[1].clone()], "{after:?}");
    }
}

#[trial]
fn down_goes_on_from_the_row_the_pointer_reached() {
    let (mut fx, seen) = search("e");
    let rows = listed(&fx);
    assert_eq!(rows.len(), 3);
    let label = format!("{} {}", rows[1].0, rows[1].1.as_deref().unwrap_or_default());
    let second = fx.by_label(&label).map(|row| row.center());
    assert!(second.is_some(), "the second row is listed");
    fx.frame(second.map(Event::PointerMoved).into_iter().collect());
    fx.settle();
    press(&mut fx, &[Key::ArrowDown, Key::Enter]);
    assert_eq!(seen.borrow().picks, [rows[2].clone()]);
}

/// Page keys move the highlight, but Enter on a family's whole name still commits the name until an arrow key is used.
#[trial]
fn a_page_key_alone_leaves_enter_on_the_typed_family() {
    let (mut fx, seen) = search("inter");
    press(&mut fx, &[Key::PageDown, Key::Enter]);
    assert_eq!(seen.borrow().picks, [("Inter".into(), None)]);

    let (mut fx, seen) = search("inter");
    let rows = listed(&fx);
    press(&mut fx, &[Key::PageDown, Key::ArrowUp, Key::Enter]);
    assert_eq!(seen.borrow().picks, [rows[0].clone()], "Up goes on from the row the Page key reached");
}

/// A slow pass can hold several keys: they count as they do one by one.
#[trial]
fn keys_in_one_pass_count_as_they_do_one_by_one() {
    for keys in [[Key::PageDown, Key::ArrowUp], [Key::ArrowDown, Key::PageDown], [Key::ArrowDown, Key::ArrowDown]] {
        let (mut one_by_one, expected) = search("inter");
        press(&mut one_by_one, &keys);
        press(&mut one_by_one, &[Key::Enter]);

        let (mut fx, seen) = search("inter");
        let pressed = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        fx.frame(keys.map(pressed).to_vec());
        fx.settle();
        press(&mut fx, &[Key::Enter]);
        assert!(seen.borrow().picks.iter().any(|(_, style)| style.is_some()), "{keys:?} picks a style");
        assert_eq!(seen.borrow().picks, expected.borrow().picks, "{keys:?}");
    }
}

/// What Enter picks after `text` is typed into an open list that shows the results of `first`, and the `keys` follow: in one pass with the text, or one by one after it.
fn picked_after(search_styles: bool, (first, text): (&str, &str), keys: &[Key], in_one_pass: bool) -> Vec<(String, Option<String>)> {
    let (mut fx, seen) = focused(search_styles, &[epaint_default_fonts::UBUNTU_LIGHT]);
    fx.type_text(first).settle();
    if in_one_pass {
        let pressed = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let events = std::iter::once(Event::Text(text.to_owned())).chain(keys.iter().map(|key| pressed(*key)));
        fx.frame(events.collect());
        fx.settle();
    } else {
        fx.type_text(text).settle();
        press(&mut fx, keys);
    }
    press(&mut fx, &[Key::Enter]);
    seen.borrow().picks.clone()
}

/// A slow pass can hold the typed text and keys that move the highlight: the first result shown does not take the
/// highlight back from the row they reached, so Enter picks that row, as it does when the keys come one by one.
#[trial]
fn keys_in_the_pass_of_the_typing_are_not_undone() {
    // "n" lists Inter and Ubuntu, and so does "nt".
    let typed = ("n", "t");
    let (down, up, page_down) = (Key::ArrowDown, Key::ArrowUp, Key::PageDown);
    // One Down is enough without style search; with it the first Down only enters the results.
    let cases =
        [(false, vec![down]), (false, vec![down, down]), (true, vec![down, down]), (true, vec![down, down, down]), (true, vec![page_down, up])];
    for (search_styles, keys) in cases {
        let one_by_one = picked_after(search_styles, typed, &keys, false);
        let label = format!("styles {search_styles}, {keys:?}");
        assert_eq!(one_by_one.len(), 1, "{label}: one pick");
        assert_ne!(one_by_one, picked_after(search_styles, typed, &[], false), "{label}: the keys moved on from the first row");
        assert_eq!(picked_after(search_styles, typed, &keys, true), one_by_one, "{label}");
    }
}

#[trial]
fn escape_after_an_arrow_picks_nothing() {
    let (mut fx, seen) = search("inter");
    press(&mut fx, &[Key::ArrowDown, Key::ArrowDown, Key::Escape]);
    assert!(listed(&fx).is_empty(), "the list closed");
    assert!(seen.borrow().picks.is_empty() && seen.borrow().edits.is_empty());
}
