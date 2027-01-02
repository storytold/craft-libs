//! `HostedPresetManager` views: the gear menu at the top right of the list offers each kind's views in order with the
//! shown one checked, each kind keeps its own view, the views draw the list as columns, one column or a grid, and the
//! dialog's fields report and set the view per kind. The host's menu at the top right of the list lists its entries in
//! groups and reports a pick by the entry's value; without entries there is no menu button.

use craft_behavior::{IconId, Mixed};
use craft_ui::contract::{Bind, Entry, PopupKind, Role};
use craft_ui::dialog::{DialogHost, DialogId, StackDialog};
use craft_ui::patterns::presets::{HostedPresetManager, PresetManager, PresetManagerView, PresetRow, PresetSource};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TOOLS: u32 = 1;
const CONTOURS: u32 = 2;
const GEAR: &str = "Preset Manager options";
const TOOL_VIEWS: [PresetManagerView; 3] = [PresetManagerView::TextOnly, PresetManagerView::SmallList, PresetManagerView::LargeList];
const CONTOUR_VIEWS: [PresetManagerView; 5] = [
    PresetManagerView::TextOnly,
    PresetManagerView::SmallThumbnail,
    PresetManagerView::LargeThumbnail,
    PresetManagerView::SmallList,
    PresetManagerView::LargeList,
];

/// A manager over Tools and Contours, opening on `kind` with `count` presets named "Preset 1"…, Tools on Small List and
/// Contours on Small Thumbnail.
fn manager(kind: u32, count: usize) -> HostedPresetManager<u32> {
    let kinds = vec![Entry::new(TOOLS, "Tools"), Entry::new(CONTOURS, "Contours")];
    let mut manager = HostedPresetManager::new("Preset Manager", kinds, kind);
    manager.views(TOOLS, TOOL_VIEWS.to_vec(), PresetManagerView::SmallList);
    manager.views(CONTOURS, CONTOUR_VIEWS.to_vec(), PresetManagerView::SmallThumbnail);
    manager.rows((0..count).map(|at| PresetRow::item(at, format!("Preset {}", at + 1), 0)).collect());
    manager
}

/// The manager open in a dialog host, in a room of `room`.
fn shown(manager: HostedPresetManager<u32>, room: egui::Vec2) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(manager);
    let running = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| running.borrow_mut().run(ui));
    fixture.room(room).idle(10);
    (fixture, host)
}

fn fields(host: &Rc<RefCell<DialogHost>>) -> serde_json::Value {
    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().and_then(|dialog| dialog.json_fields()).expect("the manager is open")
}

fn center(fixture: &Fixture, label: &str) -> egui::Pos2 {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).center()
}

#[trial]
fn the_gear_at_the_top_right_lists_the_kinds_views_in_order_with_the_shown_one_checked() {
    let (mut fixture, host) = shown(manager(TOOLS, 3), vec2(900.0, 700.0));
    let gear = fixture.by_label(GEAR).expect("the gear button");
    let first = center(&fixture, "Preset 1");
    let frame = fixture.by_role(Role::DIALOG).first().expect("the manager is open").rect;
    assert!(gear.center().y < first.y && gear.center().x > frame.center().x && gear.center().x > first.x, "the gear sits above the list, at its end");
    fixture.click(&gear).idle(4);
    let names = ["Text Only", "Small List", "Large List"];
    let rows: Vec<_> = names.iter().map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("{name} in the menu"))).collect();
    assert!(rows.windows(2).all(|pair| pair[0].center().y < pair[1].center().y), "the views follow the reference order");
    assert!(fixture.by_label("Small Thumbnail").is_none(), "Tools offers no thumbnail views");
    for (name, row) in names.iter().zip(&rows) {
        let checked = fixture.tree().toggled_of(row.node) == Some(Mixed::Same(true));
        assert_eq!(checked, *name == "Small List", "{name}: only the shown view is checked");
    }
    fixture.click(&rows[2]).idle(4);
    assert_eq!(fields(&host)["view"], serde_json::json!("large_list"), "the pick shows Large List");
}

#[trial]
fn each_kind_keeps_its_own_view() {
    let mut manager = manager(TOOLS, 3);
    let cx = egui::Context::default();
    manager.set_json_field(&cx, "view", serde_json::json!("large_list")).expect("Tools offers Large List");
    manager.set_json_field(&cx, "kind", serde_json::json!(CONTOURS)).expect("Contours is a kind");
    assert_eq!(manager.view(&CONTOURS), Some(PresetManagerView::SmallThumbnail), "Contours keeps its default");
    manager.set_json_field(&cx, "view", serde_json::json!("text_only")).expect("Contours offers Text Only");
    assert_eq!(manager.view(&TOOLS), Some(PresetManagerView::LargeList), "Tools keeps the view set for it");
    let reported = manager.json_fields().expect("the fields");
    assert_eq!(reported["view"], serde_json::json!("text_only"), "the picked kind's view");
    let views = reported["views"].as_array().expect("a view per kind");
    assert_eq!(views.len(), 2, "{views:?}");
}

#[trial]
fn a_view_the_kind_does_not_offer_is_refused_and_changes_nothing() {
    let mut manager = manager(TOOLS, 3);
    let cx = egui::Context::default();
    let refused = manager.set_json_field(&cx, "view", serde_json::json!("small_thumbnail"));
    assert!(refused.is_err(), "Tools has no thumbnail view");
    assert!(manager.set_json_field(&cx, "view", serde_json::json!("sideways")).is_err(), "no such view");
    assert_eq!(manager.view(&TOOLS), Some(PresetManagerView::SmallList));
}

#[trial]
fn small_list_fills_columns_top_to_bottom_and_large_list_keeps_one_column() {
    let (fixture, _) = shown(manager(TOOLS, 30), vec2(900.0, 700.0));
    let (one, two) = (center(&fixture, "Preset 1"), center(&fixture, "Preset 2"));
    assert!(two.y > one.y && (two.x - one.x).abs() < 1.0, "the second preset is under the first");
    let later = (3..=30).filter_map(|at| fixture.by_label(&format!("Preset {at}"))).find(|row| row.center().x > one.x + 1.0);
    assert!(later.is_some(), "a later preset starts the next column to the right");
    let small_gap = two.y - one.y;

    let mut large = manager(TOOLS, 30);
    large.views(TOOLS, TOOL_VIEWS.to_vec(), PresetManagerView::LargeList);
    let (fixture, _) = shown(large, vec2(900.0, 700.0));
    let (one, two) = (center(&fixture, "Preset 1"), center(&fixture, "Preset 2"));
    assert!(two.y > one.y && (two.x - one.x).abs() < 1.0, "Large List is one column");
    let shown_rows = (1..=30).filter_map(|at| fixture.by_label(&format!("Preset {at}")));
    assert!(shown_rows.into_iter().all(|row| (row.center().x - one.x).abs() < 1.0), "no Large List row stands in a second column");
    assert!(two.y - one.y > small_gap, "Large List rows are taller than Small List rows");
}

/// The presets on the first preset's line (`across`) or in its column.
fn beside_the_first(fixture: &Fixture, across: bool) -> usize {
    let first = center(fixture, "Preset 1");
    let lined = |at: egui::Pos2| if across { (at.y - first.y).abs() < 1.0 } else { (at.x - first.x).abs() < 1.0 };
    (1..=30).filter_map(|at| fixture.by_label(&format!("Preset {at}"))).filter(|preset| lined(preset.center())).count()
}

fn dialog(fixture: &Fixture) -> egui::Rect {
    fixture.by_role(Role::DIALOG).first().expect("the manager is open").rect
}

#[trial]
fn the_thumbnail_views_wrap_in_rows_that_reflow_when_the_dialog_widens() {
    let (mut fixture, _) = shown(manager(CONTOURS, 30), vec2(1400.0, 900.0));
    let narrow = beside_the_first(&fixture, true);
    assert!(narrow > 1 && narrow < 30, "the thumbnails stand side by side and wrap: {narrow} on the first row");
    let before = dialog(&fixture);
    fixture.drag_at(egui::pos2(before.right() - 1.0, before.center().y), vec2(300.0, 0.0)).idle(4);
    assert!(dialog(&fixture).width() > before.width(), "the edge resizes the dialog");
    assert!(beside_the_first(&fixture, true) > narrow, "a wider dialog holds more thumbnails per row");
}

#[trial]
fn small_list_holds_more_rows_per_column_when_the_dialog_grows_taller() {
    let (mut fixture, _) = shown(manager(TOOLS, 30), vec2(1400.0, 900.0));
    let short = beside_the_first(&fixture, false);
    assert!(short < 30, "the presets wrap into a second column: {short} in the first");
    let before = dialog(&fixture);
    fixture.drag_at(egui::pos2(before.center().x, before.bottom() - 1.0), vec2(0.0, 200.0)).idle(4);
    assert!(dialog(&fixture).height() > before.height(), "the edge resizes the dialog");
    assert!(beside_the_first(&fixture, false) > short, "a taller dialog holds more rows per column");
}

#[trial]
fn a_kind_without_views_has_no_gear() {
    let kinds = vec![Entry::new(TOOLS, "Tools")];
    let mut plain = HostedPresetManager::new("Preset Manager", kinds, TOOLS);
    plain.names(vec!["Preset 1".to_owned()]);
    let (fixture, _) = shown(plain, vec2(900.0, 700.0));
    assert!(fixture.by_label(GEAR).is_none(), "no views, no gear");
    assert!(fixture.by_label("Preset 1").is_some(), "the names still list");
}

/// The shapes a frame paints inside the "Preset 1" row.
fn shapes_in_the_first_row(fixture: &mut Fixture) -> usize {
    let row = fixture.by_label("Preset 1").expect("Preset 1 is shown").rect;
    fixture.frame_shapes().iter().filter(|shape| row.contains_rect(shape.visual_bounding_rect())).count()
}

#[trial]
fn a_rows_icon_is_drawn_in_the_list_views() {
    for view in [PresetManagerView::SmallList, PresetManagerView::LargeList] {
        let rows = |icon: bool| {
            let mut manager = manager(TOOLS, 3);
            manager.views(TOOLS, TOOL_VIEWS.to_vec(), view);
            let row = |at: usize| PresetRow::item(at, format!("Preset {}", at + 1), 0);
            manager.rows((0..3).map(|at| if icon { row(at).icon(IconId::new("settings")) } else { row(at) }).collect());
            shown(manager, vec2(900.0, 700.0)).0
        };
        let (plain, iconed) = (shapes_in_the_first_row(&mut rows(false)), shapes_in_the_first_row(&mut rows(true)));
        assert!(iconed > plain, "{view:?}: the row paints its icon ({iconed} shapes with it, {plain} without)");
    }
}

#[trial]
fn a_manager_showing_a_view_has_no_thumbnail_size_slider() {
    for (kind, view) in [(TOOLS, PresetManagerView::TextOnly), (TOOLS, PresetManagerView::LargeList), (CONTOURS, PresetManagerView::LargeThumbnail)] {
        let mut manager = manager(kind, 3);
        manager.views(kind, CONTOUR_VIEWS.to_vec(), view);
        let (fixture, _) = shown(manager, vec2(900.0, 700.0));
        assert!(fixture.by_role(Role::SLIDER).is_empty(), "{view:?} fixes the size, so no slider is offered");
    }
}

#[trial]
fn a_taken_view_names_the_kind_it_was_picked_for() {
    let mut manager = manager(TOOLS, 3);
    let cx = egui::Context::default();
    manager.set_json_field(&cx, "view", serde_json::json!("large_list")).expect("Tools offers Large List");
    manager.set_json_field(&cx, "kind", serde_json::json!(CONTOURS)).expect("Contours is a kind");
    manager.set_json_field(&cx, "view", serde_json::json!("text_only")).expect("Contours offers Text Only");
    let taken = manager.take();
    assert_eq!(taken.kind, Some(CONTOURS));
    assert_eq!(taken.views, [(TOOLS, PresetManagerView::LargeList), (CONTOURS, PresetManagerView::TextOnly)], "each pick with its own kind");
    assert!(manager.take().views.is_empty(), "a take empties the queue");
}

#[trial]
fn a_gear_pick_is_taken_with_the_shown_kind() {
    let (mut fixture, host) = shown(manager(TOOLS, 3), vec2(900.0, 700.0));
    let gear = fixture.by_label(GEAR).expect("the gear button");
    fixture.click(&gear).idle(4);
    let large = fixture.by_label("Large List").expect("Large List in the menu");
    fixture.click(&large).idle(4);
    let taken = host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").take();
    assert_eq!(taken.views, [(TOOLS, PresetManagerView::LargeList)]);
}

#[trial]
fn a_refused_batch_of_fields_changes_no_kinds_view_and_queues_nothing() {
    let mut manager = manager(TOOLS, 3);
    let cx = egui::Context::default();
    let batch = [
        ("kind".to_owned(), serde_json::json!(CONTOURS)),
        ("view".to_owned(), serde_json::json!("text_only")),
        ("view".to_owned(), serde_json::json!("sideways")),
    ];
    assert!(manager.set_json_fields(&cx, &batch).is_err(), "the last field is refused");
    assert_eq!(*manager.kind(), TOOLS, "the kind is put back");
    assert_eq!(manager.view(&CONTOURS), Some(PresetManagerView::SmallThumbnail), "the other kind's view is put back");
    assert_eq!(manager.view(&TOOLS), Some(PresetManagerView::SmallList));
    let taken = manager.take();
    assert!(taken.kind.is_none() && taken.views.is_empty(), "nothing of the refused batch is queued: {taken:?}");

    let batch = [("kind".to_owned(), serde_json::json!(CONTOURS)), ("view".to_owned(), serde_json::json!("text_only"))];
    manager.set_json_fields(&cx, &batch).expect("both fields are accepted");
    assert_eq!(manager.view(&CONTOURS), Some(PresetManagerView::TextOnly));
}

#[trial]
fn a_kind_without_views_stays_resizable_beside_a_kind_with_views() {
    let kinds = vec![Entry::new(TOOLS, "Tools"), Entry::new(CONTOURS, "Contours")];
    let mut mixed = HostedPresetManager::new("Preset Manager", kinds, CONTOURS);
    mixed.views(TOOLS, TOOL_VIEWS.to_vec(), PresetManagerView::SmallList);
    mixed.names((1..=30).map(|at| format!("Preset {at}")).collect());
    let (mut fixture, host) = shown(mixed, vec2(1400.0, 900.0));
    assert!(fixture.by_label(GEAR).is_none(), "Contours has no views here");
    let before = dialog(&fixture);
    fixture.drag_at(egui::pos2(before.right() - 1.0, before.center().y), vec2(200.0, 0.0)).idle(4);
    let resized = dialog(&fixture);
    assert!(resized.width() > before.width(), "the edge resizes the dialog on the kind without views");
    let cx = fixture.ctx().clone();
    host.borrow_mut()
        .get_mut::<HostedPresetManager<u32>>()
        .expect("the manager is open")
        .set_json_field(&cx, "kind", serde_json::json!(TOOLS))
        .expect("Tools");
    fixture.idle(4);
    assert!((dialog(&fixture).width() - resized.width()).abs() < 1.0, "the dialog keeps its size when the kind changes");
}

#[trial]
fn a_gear_pick_under_a_kept_kind_names_the_kind_the_select_shows() {
    let taken = Rc::new(RefCell::new(Vec::new()));
    let picks = Rc::clone(&taken);
    let mut fixture = Fixture::new(move |ui| {
        let kinds = [Entry::new(TOOLS, "Tools"), Entry::new(CONTOURS, "Contours")];
        let rows = [PresetRow::item(0usize, "Preset 1", 0)];
        let source = PresetSource::listed(rows.as_slice());
        // The kind lives in the select's memory: the manager's binding holds no value to read.
        let out = PresetManager::new("Preset Manager", &kinds, Bind::kept().reset(CONTOURS), &source)
            .views(CONTOUR_VIEWS.to_vec(), PresetManagerView::SmallList)
            .show(ui);
        picks.borrow_mut().extend(out.taken.views);
    });
    fixture.room(vec2(900.0, 700.0)).idle(10);
    let gear = fixture.by_label(GEAR).expect("the gear button");
    fixture.click(&gear).idle(4);
    let large = fixture.by_label("Large List").expect("Large List in the menu");
    fixture.click(&large).idle(4);
    assert_eq!(*taken.borrow(), [(CONTOURS, PresetManagerView::LargeList)], "the pick is for the kind the select shows, not the first kind");
}

#[trial]
fn each_kept_kind_keeps_its_own_list_state() {
    let mut fixture = Fixture::new(move |ui| {
        let kinds = [Entry::new(TOOLS, "Tools"), Entry::new(CONTOURS, "Contours")];
        let rows = [PresetRow::item(0usize, "Preset 1", 0)];
        let source = PresetSource::listed(rows.as_slice());
        // The kind and the selection both live in the dialog's memory.
        let _ = PresetManager::new("Preset Manager", &kinds, Bind::kept().reset(TOOLS), &source).selection(Bind::kept()).show(ui);
    });
    fixture.room(vec2(900.0, 700.0)).idle(10);
    let row = fixture.by_label("Preset 1").expect("the preset row");
    fixture.click(&row).idle(4);
    let row = fixture.by_label("Preset 1").expect("the preset row");
    assert_eq!(fixture.tree().selected_of(row.node), Some(true), "the click selects the row");

    let select = fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Preset Type"))
        .expect("the kind select");
    fixture.click(&select).idle(4);
    let contours = fixture.by_label("Contours").expect("Contours in the list of kinds");
    fixture.click(&contours).idle(4);
    let row = fixture.by_label("Preset 1").expect("the preset row");
    assert_ne!(fixture.tree().selected_of(row.node), Some(true), "the other kind's list has its own selection");
}

/// The pass that picks another kept kind still shows the rows of the kind it replaced, so it must not sort the new
/// kind's kept state against them: a group closed under a kind is still closed when the user comes back to it.
#[trial]
fn a_kept_kinds_closed_group_stays_closed_after_a_visit_to_another_kind() {
    let shown_kind = Rc::new(Cell::new(CONTOURS));
    let host_kind = shown_kind.clone();
    let mut fixture = Fixture::new(move |ui| {
        let kinds = [Entry::new(TOOLS, "Tools"), Entry::new(CONTOURS, "Contours")];
        // The host supplies the rows of the kind it last read from `taken.kind`.
        let rows = if host_kind.get() == CONTOURS {
            vec![PresetRow::group(10usize, "Group", 0), PresetRow::item(1, "Inside", 1)]
        } else {
            vec![PresetRow::item(0, "Preset 1", 0)]
        };
        let source = PresetSource::listed(rows.as_slice());
        let out = PresetManager::new("Preset Manager", &kinds, Bind::kept().reset(CONTOURS), &source).show(ui);
        if let Some(kind) = out.taken.kind {
            host_kind.set(kind);
        }
    });
    fixture.room(vec2(900.0, 700.0)).idle(10);
    assert!(fixture.by_label("Inside").is_some(), "the group starts open");
    let group = fixture.by_label("Group").expect("the group header");
    fixture.click(&group).idle(4).key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(fixture.by_label("Inside").is_none(), "Enter closes the picked group");

    for (kind, label) in [(TOOLS, "Tools"), (CONTOURS, "Contours")] {
        let select = fixture
            .by_role(Role::COMBO_BOX)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Preset Type"))
            .expect("the kind select");
        fixture.click(&select).idle(4);
        let entry = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label));
        fixture.click(&entry.expect("the kind in the list of kinds")).idle(4);
        assert_eq!(shown_kind.get(), kind, "the host reads the picked kind");
    }
    assert!(fixture.by_label("Group").is_some(), "the first kind's rows are back");
    assert!(fixture.by_label("Inside").is_none(), "its group is still closed");

    // By keyboard the list previews the kind an arrow key leads to, and Enter commits it in a later pass.
    for (kind, arrow) in [(TOOLS, Key::ArrowUp), (CONTOURS, Key::ArrowDown)] {
        let select = fixture
            .by_role(Role::COMBO_BOX)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Preset Type"))
            .expect("the kind select");
        fixture.click(&select).idle(4).key(arrow, Modifiers::NONE).idle(4).key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(shown_kind.get(), kind, "the host reads the kind picked by keyboard");
    }
    assert!(fixture.by_label("Group").is_some(), "the first kind's rows are back after the keyboard round trip");
    assert!(fixture.by_label("Inside").is_none(), "its group is still closed after the keyboard round trip");
}

const RESET: usize = 0;
const REPLACE: usize = 1;
const SET: usize = 2;

/// A manager over two kinds with the names of the first, and `menu` as its host menu, shown in a fixture.
fn open(menu: Vec<Entry<usize>>) -> (Rc<RefCell<DialogHost>>, Fixture, DialogId) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut manager = HostedPresetManager::new("Preset Manager", vec![Entry::new(0u32, "Contours"), Entry::new(1u32, "Tools")], 1u32);
    manager.names(vec!["Crop 4 x 6".to_string(), "Crop 5 x 7".to_string()]);
    manager.menu(menu);
    let id = host.borrow_mut().open(manager);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(900.0, 700.0)).idle(6);
    (host, fixture, id)
}

/// The menu values the manager took since the last call.
fn picks(host: &Rc<RefCell<DialogHost>>) -> Vec<usize> {
    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").take().menu
}

fn tools_menu() -> Vec<Entry<usize>> {
    vec![
        Entry::new(RESET, "Reset Tool Presets…"),
        Entry::new(REPLACE, "Replace Tool Presets…"),
        Entry::separator(),
        Entry::new(SET, "Crop and Marquee"),
    ]
}

#[trial]
fn a_manager_without_menu_entries_shows_no_menu_button() {
    let (_host, fixture, _) = open(Vec::new());
    assert!(fixture.by_label("Preset Type").is_some(), "the manager is shown");
    assert!(fixture.by_label("Preset menu").is_none(), "no menu button without entries");
}

#[trial]
fn the_menu_lists_the_hosts_groups_and_reports_the_picked_entry() {
    let (host, mut fixture, _) = open(tools_menu());
    let opener = fixture.by_label("Preset menu").expect("the menu button");
    assert_eq!(fixture.tree().has_popup_of(opener.node), Some(PopupKind::Menu), "the button announces its menu");
    assert!(fixture.by_label("Crop and Marquee").is_none(), "the entries are in the menu");
    let kinds = fixture.by_label("Preset Type").expect("the kind select");
    let first = fixture.by_label("Crop 4 x 6").expect("the first preset");
    assert!(opener.rect.top() >= kinds.rect.bottom() && opener.rect.bottom() <= first.rect.top(), "the button sits between the select and the list");
    assert!(opener.rect.left() > first.rect.center().x, "the button is at the list's reading end");
    fixture.click(&opener).idle(3);
    let reset = fixture.by_label("Reset Tool Presets…").expect("Reset row");
    let replace = fixture.by_label("Replace Tool Presets…").expect("Replace row");
    let set = fixture.by_label("Crop and Marquee").expect("set row");
    assert!(reset.rect.top() < replace.rect.top() && replace.rect.top() < set.rect.top(), "the rows keep the host's order");
    let in_group = replace.rect.top() - reset.rect.bottom();
    let between_groups = set.rect.top() - replace.rect.bottom();
    assert!(between_groups > in_group, "a separator stands between the groups ({between_groups} vs {in_group})");
    assert!(picks(&host).is_empty(), "opening the menu picks nothing");
    fixture.click(&set).idle(3);
    assert_eq!(picks(&host), vec![SET], "the pick is reported by the entry's value");
    assert!(fixture.by_label("Crop and Marquee").is_none(), "the menu closes after the pick");
    assert!(fixture.by_label("Preset Type").is_some(), "the manager stays open");
}

#[trial]
fn automation_picks_an_enabled_menu_entry_and_refuses_others() {
    let mut menu = tools_menu();
    menu.push(Entry::new(7, "Disabled set").enabled(false));
    let (host, fixture, id) = open(menu);
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "menu", json!(RESET)).expect("Reset is an enabled entry");
    assert_eq!(picks(&host), vec![RESET]);
    assert!(host.borrow_mut().set_json_field(&ctx, id, "menu", json!(7)).is_err(), "a disabled entry is refused");
    assert!(host.borrow_mut().set_json_field(&ctx, id, "menu", json!(42)).is_err(), "a value no entry has is refused");
    assert!(picks(&host).is_empty(), "a refused pick queues nothing");
}

#[trial]
fn a_refused_batch_queues_none_of_its_menu_picks() {
    let (host, fixture, id) = open(tools_menu());
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "menu", json!(REPLACE)).expect("Replace is an enabled entry");
    let batch = [("menu".to_string(), json!(RESET)), ("kind".to_string(), json!(0)), ("kind".to_string(), json!(99))];
    assert!(host.borrow_mut().set_json_fields(&ctx, id, &batch).is_err(), "no kind 99");
    let mut host = host.borrow_mut();
    let manager = host.get_mut::<HostedPresetManager<u32>>().expect("the manager is open");
    assert_eq!(*manager.kind(), 1, "the kind is as before");
    let taken = manager.take();
    assert_eq!(taken.menu, vec![REPLACE], "the pick made before the batch stays; the batch's pick is gone");
    assert_eq!(taken.kind, None, "the refused batch reports no kind pick");
}
