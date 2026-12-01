//! The command palette in an embedded shell, whose region a modal layer may fill.

use craft_ui::contract::{Bind, Role};
use craft_ui::menu::search::{HelpEntry, SearchIndex, SearchWords, Synonyms};
use craft_ui::patterns::panels::CommandPalette;
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::env::{Env, WindowKey};
use craft_ui::shell::AppShell;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The names of the listed rows.
fn names(fixture: &Fixture) -> Vec<String> {
    let tree = fixture.tree();
    fixture.by_role(Role::LIST_BOX_OPTION).iter().map(|row| tree.name_of(row.node).unwrap_or_default().to_owned()).collect()
}

/// A query that lists more rows than fit below the box's top leaves the top where it was: the box stops above the
/// region's bottom and its list scrolls. Guards against a box as tall as the whole region, which the keep rule pushed
/// up past its top and which dropped back down as the rows went.
#[trial]
fn in_an_embedded_shell_a_long_list_leaves_the_palettes_top_in_place() {
    let entries: Vec<HelpEntry> =
        (0..60).map(|n| HelpEntry::new(CommandRef::new(format!("paletteTrial.item{n:02}")), format!("Item {n:02}"))).collect();
    let open = Rc::new(Cell::new(true));
    let region = Rc::new(Cell::new(Rect::NOTHING));
    let (shown_open, shown_region) = (open.clone(), region.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut is_open = shown_open.get();
        let out = AppShell::embedded(WindowKey::new("palette-region"))
            .body(|ui, _, _| {
                let env = Env::of(ui);
                let view = env.view();
                let index = SearchIndex::new(&view, &entries, &Synonyms::of(&view.words::<SearchWords>()));
                CommandPalette::new("Commands", &entries, &index, Bind::bound(&mut is_open)).show(ui);
            })
            .show(ui, &mut ());
        shown_open.set(is_open);
        shown_region.set(out.response.rect);
    });
    fixture.room(Vec2::new(1400.0, 500.0)).settle();
    let frame = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("the palette's box shows").rect;
    let opened = frame(&fixture);
    let room = region.get();
    assert!(
        (opened.top() - (room.top() + room.height() * 0.15)).abs() <= 1.0,
        "the box's top is 15% of the region's height down: {opened:?} in {room:?}"
    );

    fixture.type_text("item").settle();
    let long = frame(&fixture);
    assert!(names(&fixture).len() > 1, "the query lists many rows: {:?}", names(&fixture));
    assert!(long.bottom() <= room.bottom() + 0.5, "the long box stays inside the region: {long:?} in {room:?}");
    assert!((long.top() - opened.top()).abs() <= 0.5, "a long list leaves the box's top in place: {long:?} against {opened:?}");

    fixture.type_text(" 07").settle();
    assert_eq!(names(&fixture), ["Item 07"], "the query lists one row");
    let short = frame(&fixture);
    assert!(short.height() < long.height() - 1.0, "one row makes a shorter box: {short:?} against {long:?}");
    assert!((short.top() - opened.top()).abs() <= 0.5, "the box's top stays put: {short:?} against {opened:?}");
}
