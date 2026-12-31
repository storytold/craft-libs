//! `BreadcrumbBar`: how a path splits into crumbs, which crumbs a room shows, the nodes it reports and how a long
//! ancestor elides.

use craft_behavior::{Mixed, PartKey};
use craft_ui::bars::{Bar, BarKind, BreadcrumbBar, path_crumbs};
use craft_ui::contract::{Entry, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Vec2};
use std::cell::Cell;
use std::rc::Rc;

fn pairs(path: &str) -> Vec<(String, String)> {
    path_crumbs(path).iter().map(|crumb| (crumb.label().as_str().to_owned(), crumb.value().cloned().unwrap_or_default())).collect()
}

fn expected(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(label, key)| ((*label).to_owned(), (*key).to_owned())).collect()
}

/// Each crumb's value is the path up to it in the path's own spelling; empty parts are skipped.
#[trial]
fn path_crumbs_keep_the_spelling_of_the_path() {
    assert_eq!(pairs("/a/b"), expected(&[("a", "/a"), ("b", "/a/b")]));
    assert_eq!(pairs("a//b/"), expected(&[("a", "a"), ("b", "a//b")]), "empty parts are skipped, the spelling kept");
    assert_eq!(pairs("C:\\x"), expected(&[("C:", "C:\\"), ("x", "C:\\x")]), "a bare drive gets its separator back");
    assert_eq!(pairs("C:/x"), expected(&[("C:", "C:/"), ("x", "C:/x")]));
    assert_eq!(pairs("\\\\server\\share\\x"), expected(&[("server", "\\\\server"), ("share", "\\\\server\\share"), ("x", "\\\\server\\share\\x")]));
    assert!(pairs("").is_empty() && pairs("/").is_empty());
}

/// A fixture showing a bar with level menus over `names`, with the id `id`, in a room `width` wide. The first
/// level's menu holds "Elsewhere" (10) and the checked "Here" (11), the middle levels have none, and the last crumb's
/// trailing menu holds "Inside" (30). Every pick the bar reports lands in `picked`.
fn level_bar(names: &'static [&'static str], width: f32, id: Id, picked: &Rc<Cell<Option<u8>>>) -> Fixture {
    let held = Rc::clone(picked);
    let mut fixture = Fixture::new(move |ui| {
        let crumbs: Vec<Entry<u8>> = names.iter().zip(0u8..).map(|(name, at)| Entry::new(at, *name)).collect();
        let menus: Vec<Vec<Entry<u8>>> = (0..names.len())
            .map(|at| match at {
                0 => vec![Entry::new(10, "Elsewhere"), Entry::new(11, "Here").checked(true)],
                at if at + 1 == names.len() => vec![Entry::new(30, "Inside")],
                _ => Vec::new(),
            })
            .collect();
        if let Some(pick) = BreadcrumbBar::with_menus("Path", &crumbs, &menus).id(id).show(ui).picked {
            held.set(Some(pick));
        }
    });
    fixture.room(Vec2::new(width, 120.0)).settle();
    fixture
}

fn level(at: u64) -> craft_behavior::PartRef {
    PartKey::new("level").at(at)
}

/// With level menus the crumbs are labels that report nothing; a level button opens its level's menu, whose checked
/// entry shows checked and whose pick the bar reports. The last crumb's trailing menu follows it, a level with no menu
/// has no button, and the crumbs the ellipsis hides take their menus with them.
#[trial]
fn level_menus_open_from_the_separators_and_report_the_pick() {
    let id = Id::unique("breadcrumb levels");
    let picked = Rc::new(Cell::new(None::<u8>));
    let mut fixture = level_bar(&["photos", "2026", "trip"], 800.0, id, &picked);
    let photos = fixture.by_label("photos").expect("the root crumb");
    assert_eq!(fixture.tree().role_of(photos.node), Some(Role::LABEL), "a crumb of a bar with level menus is a label");
    fixture.click(&photos).settle();
    assert_eq!(picked.get(), None, "a crumb reports nothing");

    let first = fixture.part(id, level(0)).expect("the first level has a button");
    assert!(fixture.part(id, level(1)).is_none(), "a level with no menu has no button");
    let trailing = fixture.part(id, level(2)).expect("the last crumb's level has a trailing button");
    let trip = fixture.by_label("trip").expect("the last crumb").rect;
    assert!(first.rect.left() >= photos.rect.right() - 0.5, "a level button follows its crumb");
    assert!(trailing.rect.left() >= trip.right() - 0.5, "the trailing button follows the last crumb");
    let named = |node, crumb: &str| fixture.tree().name_of(node).is_some_and(|name| name.contains(crumb));
    assert!(named(first.node, "photos") && named(trailing.node, "trip"), "each level button is named after its crumb");

    fixture.click(&first).settle();
    let here = fixture.by_label("Here").expect("the level's menu opens");
    let elsewhere = fixture.by_label("Elsewhere").expect("the level's menu lists its entries");
    assert_eq!(fixture.tree().toggled_of(here.node), Some(Mixed::Same(true)), "a checked entry shows checked");
    assert_ne!(fixture.tree().toggled_of(elsewhere.node), Some(Mixed::Same(true)), "an unchecked one does not");
    fixture.click(&elsewhere).settle();
    assert_eq!(picked.get(), Some(10), "a pick in a level's menu reports in `picked`");

    // Five crumbs in a room the bar of links already hides crumbs in (the hidden-crumbs story's).
    const DEEP: [&str; 5] = ["photos", "2026", "trip", "day-one", "selects"];
    let narrow_id = Id::unique("narrow levels");
    let narrow = level_bar(&DEEP, 160.0, narrow_id, &picked);
    let part = |part: craft_behavior::PartRef| narrow.part(narrow_id, part);
    assert!(part(PartKey::new("hidden").into()).is_some(), "premise: the narrow room hides crumbs behind the ellipsis");
    assert!(narrow.by_label("photos").is_none(), "premise: the root crumb is among them");
    assert!(part(level(0)).is_none(), "a hidden crumb's level menu hides with it");
    assert!(part(level(DEEP.len() as u64 - 1)).is_some(), "the trailing button stays");
}

/// What a tool bar `width` wide paints for a breadcrumb over `crumbs`: each crumb's painted run, and whether it was cut.
fn painted(crumbs: &[&str], width: f32) -> Vec<(String, bool)> {
    let entries: Vec<Entry<usize>> = crumbs.iter().enumerate().map(|(at, crumb)| Entry::new(at, (*crumb).to_owned())).collect();
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Header", BarKind::Tool).show(ui, |ui, _| {
            BreadcrumbBar::new("Path", &entries).show(ui);
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    fixture.texts().iter().filter(|run| crumbs.contains(&run.text.as_str())).map(|run| (run.text.clone(), run.elided)).collect()
}

/// A crumb is measured with the face it paints with: a current crumb in strong text with an en dash in it, given room
/// to spare, paints whole, as does the plain ancestor before it.
#[trial]
fn a_crumb_with_room_to_spare_paints_whole() {
    let crumbs = ["Bins", "FilmCraft \u{2013} Demo Project.fcproj"];
    for shown in [&crumbs[..], &crumbs[1..]] {
        let runs = painted(shown, 900.0);
        assert_eq!(runs.len(), shown.len(), "every crumb paints: {runs:?}");
        assert!(runs.iter().all(|(_, cut)| !cut), "a crumb with room to spare is cut: {runs:?}");
    }
}

/// A cut crumb is its own part's text: it does not become the bar's description or tooltip.
#[trial]
fn a_cut_crumb_does_not_describe_the_bar() {
    let id = Id::unique("breadcrumb cut");
    let fixture = level_bar(&["photos", "a folder whose name is longer than the room any bar gives one crumb", "trip"], 800.0, id, &Rc::default());
    assert!(fixture.texts().iter().any(|text| text.elided), "a crumb is cut: {:?}", fixture.texts());
    let bar = fixture.node_of(id).expect("the bar's node");
    assert_eq!(fixture.tree().description_of(bar.node), None);
}
