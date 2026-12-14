//! `BreadcrumbBar`: how a path splits into crumbs, which crumbs a room shows, the nodes it reports and how a long
//! ancestor elides.

use craft_ui::bars::{Bar, BarKind, BreadcrumbBar, path_crumbs};
use craft_ui::contract::{Entry, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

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
