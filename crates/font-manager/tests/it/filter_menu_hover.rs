//! The live preview of an open font list: a family previews only under the pointer or where the keys lead, whatever a filter
//! menu covers and whichever families leave the list.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Preview;
use craft_font_manager::picker::{FilterLayout, FontFilters, FontPicker, FontPickerSettings, FontScript};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Event, Key, Modifiers, Pos2, Rect};

use super::picker::{catalog_of, open};

/// The picker's settings, and what it reported over the passes.
#[derive(Default)]
struct Seen {
    settings: FontPickerSettings,
    /// The family the open list previews, as the last pass reported it.
    preview: Option<String>,
    /// Every change of the preview that a pass reported, in order: the family it shows, or `None` where it ended.
    changes: Vec<Option<String>>,
    /// Every family that a pass reported as rested, in order.
    rested: Vec<String>,
}

/// An open picker over Hack, its family, and 12 served families, with the Script menu in its toolbar.
fn rig(settings: FontPickerSettings, mut filters: FontFilters) -> (Fixture, Rc<RefCell<Seen>>) {
    let catalog = catalog_of(&[epaint_default_fonts::HACK_REGULAR]);
    let served: Vec<String> = (1..=12).map(|n| format!("Served {n:02}")).collect();
    let seen = Rc::new(RefCell::new(Seen { settings, ..Seen::default() }));
    let reported = Rc::clone(&seen);
    let mut family = "Hack".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let mut seen = reported.borrow_mut();
        let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
            .settings(Bind::bound(&mut seen.settings))
            .filters(Bind::bound(&mut filters))
            .filter_layout(FilterLayout::Toolbar)
            .served(&served)
            .scripts(&FontScript::ALL)
            .show(ui);
        seen.rested.extend(out.rested);
        let change = match out.preview {
            Preview::Shows(family) => Some(family),
            Preview::Ended => None,
            _ => return,
        };
        seen.changes.push(change.clone());
        seen.preview = change;
    });
    fx.in_room(Room::Window);
    fx.settle();
    open(&mut fx);
    (fx, seen)
}

/// The families the open list shows, with their rows.
fn families(fx: &Fixture) -> Vec<(String, Rect)> {
    fx.by_role(Role::TREE_ITEM).iter().filter_map(|row| Some((fx.tree().name_of(row.node)?.to_owned(), row.rect))).collect()
}

/// Opens the Script menu and returns the place of its options.
fn open_script_menu(fx: &mut Fixture) -> Rect {
    let before = fx.by_role(Role::LIST_BOX_OPTION).len();
    let select = fx.by_label("Script").expect("the Script menu's button");
    fx.click(&select).settle();
    let options = fx.by_role(Role::LIST_BOX_OPTION);
    assert!(options.len() > before, "the Script menu is open");
    let thai = fx.by_label("Thai").expect("the Thai option").rect;
    options.iter().map(|option| option.rect).filter(|rect| rect.x_range() == thai.x_range()).fold(Rect::NOTHING, Rect::union)
}

/// While the Script menu is open over the rows, the pointer on its options previews none of the families under them. The
/// row under the pointer previews once the menu has closed.
#[trial]
fn the_pointer_on_an_open_filter_menu_previews_no_family_under_it() {
    let (mut fx, seen) = rig(FontPickerSettings::default(), FontFilters::default());
    let list = families(&fx);
    let menu = open_script_menu(&mut fx);
    let covered: Vec<(&str, Pos2)> =
        list.iter().map(|(name, row)| (name.as_str(), Pos2::new(menu.center().x, row.center().y))).filter(|(_, at)| menu.contains(*at)).collect();
    assert!(covered.len() > 1, "the menu lies over several families: {list:?} under {menu:?}");
    for (family, at) in &covered {
        fx.frame(vec![moved(*at)]);
        fx.settle();
        assert!(seen.borrow().changes.is_empty(), "the pointer is on the menu, over {family}: {:?}", seen.borrow().changes);
    }
    fx.key(Key::Escape, Modifiers::NONE).settle();
    let (family, _) = covered.last().expect("a covered family");
    assert_eq!(seen.borrow().preview.as_deref(), Some(*family), "the menu closed, so the row under the pointer previews");
}

/// The preview went from "Served 01" to "Served 02", the family now under the pointer, in one pass. It is the pointer's: it
/// ends when the pointer leaves the rows, and no family that the pointer left before the delay is reported as rested.
fn assert_handed_over(fx: &mut Fixture, seen: &RefCell<Seen>) {
    let handed = ["Served 01", "Served 02"].map(|family| Some(family.to_owned()));
    assert_eq!(seen.borrow().changes, handed, "the family now under the pointer previews, with no end between the two previews");
    fx.frame(vec![Event::PointerGone]);
    fx.settle();
    assert_eq!(seen.borrow().preview, None, "the pointer left the rows, and no key led a family");
    fx.advance(DELAY).settle();
    assert_eq!(seen.borrow().rested, Vec::<String>::new(), "the pointer left both families before the delay");
}

/// A family whose star is taken off leaves the favorites with its preview, and the family that moves up under the pointer
/// previews.
#[trial]
fn a_family_that_leaves_the_favorites_hands_its_preview_to_the_pointer() {
    let mut settings = FontPickerSettings::default();
    settings.favorites = ["Served 01", "Served 02", "Served 03"].map(str::to_owned).to_vec();
    let mut filters = FontFilters::default();
    filters.favorites = true;
    let (mut fx, seen) = rig(settings, filters);
    let listed = |fx: &Fixture| families(fx).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert_eq!(listed(&fx), ["Served 01", "Served 02", "Served 03"], "the list shows the favorites");
    let star = fx.by_label("Favorite Served 01").expect("the family's star");
    fx.frame(vec![moved(star.center())]);
    fx.settle();
    assert_eq!(seen.borrow().preview.as_deref(), Some("Served 01"), "the family under the pointer previews");
    fx.click(&star).settle();
    assert_eq!(listed(&fx), ["Served 02", "Served 03"], "the family left the favorites");
    assert_handed_over(&mut fx, &seen);
}

/// A family that the app takes out of the recent families stays in the list among all families. The preview that the
/// pointer proposed on its recent row goes to the family that takes the place of that row.
#[trial]
fn a_recent_row_that_leaves_hands_its_preview_to_the_pointer() {
    let mut settings = FontPickerSettings::default();
    settings.recent = ["Served 01", "Served 02"].map(str::to_owned).to_vec();
    let (mut fx, seen) = rig(settings, FontFilters::default());
    let rows_of = |fx: &Fixture, family: &str| families(fx).into_iter().filter(|(name, _)| name == family).map(|(_, row)| row).collect::<Vec<_>>();
    let rows = rows_of(&fx, "Served 01");
    assert_eq!(rows.len(), 2, "the list shows the family as a recent one and among all families");
    fx.frame(vec![moved(rows[0].center())]);
    fx.settle();
    seen.borrow_mut().settings.recent.remove(0);
    fx.settle();
    assert_eq!(rows_of(&fx, "Served 01").len(), 1, "the family left the recent rows only");
    assert_handed_over(&mut fx, &seen);
}

/// A search lists no recent rows. The preview that the pointer proposed on a recent row goes to the result that stands
/// under the pointer, also when the results show the recent family further down. That result is not the first one, and a
/// pointer that stays still on it for the delay reports it as rested, once. The time on the recent row does not count.
#[trial]
fn a_search_hands_the_preview_of_a_recent_row_to_the_result_under_the_pointer() {
    let mut settings = FontPickerSettings::default();
    settings.recent = ["Served 05", "Served 06"].map(str::to_owned).to_vec();
    let (mut fx, seen) = rig(settings, FontFilters::default());
    let (_, recent) = families(&fx).into_iter().find(|(name, _)| name == "Served 06").expect("the family's recent row");
    let at = recent.center();
    fx.frame(vec![moved(at)]);
    fx.settle();
    assert_eq!(seen.borrow().preview.as_deref(), Some("Served 06"), "the family under the pointer previews");
    fx.advance(DELAY / 2.0);
    fx.key(Key::A, Modifiers::COMMAND).type_text("served").settle();
    let results = families(&fx);
    assert_eq!(results.iter().filter(|(name, _)| name == "Served 06").count(), 1, "the results show the family once: {results:?}");
    let (under, _) = results.iter().find(|(_, row)| row.contains(at)).expect("a result under the pointer");
    assert_ne!(under, "Served 06", "another family stands under the pointer");
    assert_eq!(seen.borrow().preview.as_ref(), Some(under), "the result under the pointer previews");
    assert_ne!(Some(under), results.first().map(|(name, _)| name), "the first result, where the list's lead is, lies elsewhere");
    fx.advance(DELAY / 4.0).settle();
    assert_eq!(seen.borrow().rested, Vec::<String>::new(), "the wait began again with the result");
    let wake = fx.repaint_delay().expect("the list asks for a pass while the wait runs").as_secs_f64();
    assert!(wake <= DELAY * 0.75, "the list wakes by the end of the wait, with no input: {wake}");
    for _ in 0..2 {
        fx.advance(DELAY).settle();
        assert_eq!(seen.borrow().rested, [under.as_str()], "the still pointer rested on the result, which is reported once");
    }
}

/// A press that began in the search field keeps the pointer while it is held, so a family that it moves over does not count
/// as rested on. The wait begins when the button is up.
#[trial]
fn a_press_held_from_the_field_rests_on_no_family() {
    let (mut fx, seen) = rig(FontPickerSettings::default(), FontFilters::default());
    let field = fx.by_label("Font family").expect("the search field").rect.center();
    fx.frame(vec![moved(field)]);
    fx.frame(vec![press(field)]);
    let (_, row) = families(&fx).into_iter().find(|(name, _)| name == "Served 03").expect("the list stays open under the press");
    fx.frame(vec![moved(row.center())]);
    fx.settle();
    for _ in 0..2 {
        fx.advance(DELAY).settle();
        assert_eq!(seen.borrow().rested, Vec::<String>::new(), "the field holds the pointer");
    }
    assert_eq!(seen.borrow().preview.as_deref(), Some("Served 03"), "the pointer is over the family");
    fx.frame(vec![release(row.center())]);
    fx.settle();
    assert_eq!(seen.borrow().rested, Vec::<String>::new(), "the wait has only begun");
    fx.advance(DELAY).settle();
    assert_eq!(seen.borrow().rested, ["Served 03"], "the pointer rested on the family after the release");
}
