//! `PresetBrowser::drop_zone`: a preset dragged from the browser and released over the zone reports `DropAt`.

use craft_behavior::{Selection, SelectionChange, SelectionModel};
use craft_ui::contract::{Bind, DropAt, DropPlace, DropZone, ListDrag, OpenChange, SelectMode};
use craft_ui::list::ThumbAspect;
use craft_ui::patterns::presets::{
    DefaultOpen, PresetBrowser, PresetDrop, PresetEvent, PresetFns, PresetListStyle, PresetRow, PresetSource, PresetState, PresetView,
};
use craft_ui::primitives::FacePaint;
use craft_ui::runtime::drag;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, Sense, UiBuilder, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const GROUP: u32 = 100;
const ALPHA: u32 = 1;
const BROWSER: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(200.0, 300.0) };
const ZONE: Rect = Rect { min: Pos2::new(260.0, 20.0), max: Pos2::new(460.0, 280.0) };
/// An area over the zone's lower part: a release there is not over the zone.
const COVER: Rect = Rect { min: Pos2::new(260.0, 200.0), max: Pos2::new(460.0, 280.0) };

/// An all-group disclosure has the same stored toggles as changing every group individually,
/// including a first group that is not the first row, and leaves unrelated keys until pruning.
#[trial]
fn all_group_disclosure_respects_each_default() {
    let rows = [PresetRow::item(1, "Loose", 0), PresetRow::group(10, "First", 0), PresetRow::item(2, "A", 1), PresetRow::group(20, "Second", 0)];
    for default in [DefaultOpen::All, DefaultOpen::First, DefaultOpen::None] {
        for open in [false, true] {
            let mut all = PresetState::new();
            all.toggled.extend([10, 99]);
            let mut individual = all.clone();
            all.apply_open(&rows, &OpenChange { key: 10, open, all: true }, default);
            for at in [1, 3] {
                individual.set_open(&rows, at, default, open);
            }
            assert_eq!(all, individual);
            assert_eq!(all.is_open(&rows, 1, default), open);
            assert_eq!(all.is_open(&rows, 3, default), open);
            assert!(all.toggled.contains(&99));
            all.retain_groups(&rows);
            assert!(!all.toggled.contains(&99));
        }
    }
    let mut empty = PresetState::new();
    empty.retain_groups(&rows);
    assert!(empty.toggled.is_empty());
}

/// The browser in the left column, a list of one group holding Alpha and Beta, with the zone to its right.
fn rig() -> (Fixture, Rc<RefCell<Vec<PresetEvent<u32>>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1), PresetRow::item(2, "Beta", 1)]),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let zone = DropZone::new(ui.layer_id(), ZONE);
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(PresetView::List).drop_zone(zone).show(ui);
            seen.borrow_mut().extend(out.events);
        });
        egui::Area::new(Id::unique("cover")).fixed_pos(COVER.min).show(ui.ctx(), |ui| ui.allocate_exact_size(COVER.size(), Sense::click()));
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    (fixture, events)
}

#[trial]
fn a_preset_released_over_the_zone_reports_drop_at_and_nothing_else_does() {
    // (row grabbed, release point, the drop reported)
    type Case = (&'static str, Pos2, Option<(u32, Pos2)>);
    let cases: [Case; 4] = [
        ("Alpha", pos2(360.0, 100.0), Some((ALPHA, pos2(360.0, 100.0)))),
        ("Alpha", pos2(360.0, 240.0), None),
        ("Alpha", pos2(230.0, 100.0), None),
        ("Group", pos2(360.0, 100.0), None),
    ];
    for (row, at, expected) in cases {
        let (mut fixture, events) = rig();
        let from = fixture.by_label(row).expect("the row is shown").center();
        let mut marked = false;
        fixture.drag_at_pausing(from, at - from, |fixture| marked = drag::mark(fixture.ctx()).is_some());
        let drops: Vec<(u32, Pos2)> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                PresetEvent::DropAt { key, at, .. } => Some((*key, *at)),
                _ => None,
            })
            .collect();
        assert_eq!(drops, expected.into_iter().collect::<Vec<_>>(), "{row} released at {at:?}");
        assert_eq!(marked, expected.is_some(), "{row} over {at:?} shows the zone's mark only where it drops");
    }
}

#[trial]
fn list_style_changes_row_size_and_text_only_does_not_paint_thumbnails() {
    let style = Rc::new(Cell::new(PresetListStyle::Zoom));
    let style_in_view = Rc::clone(&style);
    let paints = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&paints);
    let thumbnail = FacePaint::new(17, move |_, _| {
        counted.fetch_add(1, Ordering::Relaxed);
    });
    let rows = PresetSource::new(
        thumbnail,
        PresetFns::new(|thumbnail, _| {
            vec![PresetRow::item(ALPHA, "Alpha", 0).preview_face(ThumbAspect::SQUARE, thumbnail.clone()), PresetRow::item(2, "Beta", 0)]
        }),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PresetBrowser::new("Presets", Bind::bound(&mut state), &rows).view_lock(PresetView::List).list_style(style_in_view.get()).show(ui);
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let step = |fixture: &Fixture| {
        let from = fixture.by_label("Alpha").expect("Alpha row").center();
        let to = fixture.by_label("Beta").expect("Beta row").center();
        to.y - from.y
    };
    let original = step(&fixture);
    assert!(paints.swap(0, Ordering::Relaxed) > 0, "the default list paints the preview");
    let mut resize = |choice| {
        style.set(choice);
        fixture.frame(Vec::new()).settle();
        step(&fixture)
    };
    let text = resize(PresetListStyle::TextOnly);
    assert_eq!(paints.load(Ordering::Relaxed), 0, "Text Only paints no preview");
    let small = resize(PresetListStyle::ThumbnailRows(24));
    let large = resize(PresetListStyle::ThumbnailRows(34));
    assert!(text < small && small < large, "{text} < {small} < {large}");
    assert_eq!(resize(PresetListStyle::Zoom), original);
}

/// Find matches a row's `search_name` beside its label: in both views, a preset shown as "Rot" with the search name
/// "Red" is found by either name, and a preset without a search name is still found by its label.
#[trial]
fn find_matches_a_preset_by_its_search_name_or_its_label() {
    // (query, the presets shown, the presets hidden)
    type Case = (&'static str, &'static [&'static str], &'static [&'static str]);
    let cases: [Case; 3] = [("Red", &["Rot"], &["Blau"]), ("Rot", &["Rot"], &["Blau"]), ("Blau", &["Blau"], &["Rot"])];
    for view in [PresetView::List, PresetView::Grid] {
        for (query, shown, hidden) in cases {
            let rows = PresetSource::new(
                (),
                PresetFns::new(|_, _| {
                    let mut red = PresetRow::item(ALPHA, "Rot", 1);
                    red.search_name = Some(String::from("Red"));
                    vec![PresetRow::group(GROUP, "Group", 0), red, PresetRow::item(2, "Blau", 1)]
                }),
            );
            let mut state = PresetState::<u32>::new();
            state.filter = String::from(query);
            let mut fixture = Fixture::new(move |ui| {
                ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                    let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(view).show(ui);
                });
            });
            fixture.room(vec2(480.0, 320.0)).settle();
            for name in shown {
                assert!(fixture.by_label(name).is_some(), "{view:?}: Find \"{query}\" shows {name}");
            }
            for name in hidden {
                assert!(fixture.by_label(name).is_none(), "{view:?}: Find \"{query}\" hides {name}");
            }
        }
    }
}

/// Find matches a row's `keywords` beside its label: in both views, a preset shown as "Rot" with the keyword
/// "Red" is found by either name, and a preset without keywords is still found by its label.
#[trial]
fn find_matches_a_preset_by_its_keywords_or_its_label() {
    // (query, the presets shown, the presets hidden)
    type Case = (&'static str, &'static [&'static str], &'static [&'static str]);
    let cases: [Case; 3] = [("Red", &["Rot"], &["Blau"]), ("Rot", &["Rot"], &["Blau"]), ("Blau", &["Blau"], &["Rot"])];
    for view in [PresetView::List, PresetView::Grid] {
        for (query, shown, hidden) in cases {
            let rows = PresetSource::new(
                (),
                PresetFns::new(|_, _| {
                    let mut red = PresetRow::item(ALPHA, "Rot", 1);
                    red.keywords = vec![String::from("Red")];
                    vec![PresetRow::group(GROUP, "Group", 0), red, PresetRow::item(2, "Blau", 1)]
                }),
            );
            let mut state = PresetState::<u32>::new();
            state.filter = String::from(query);
            let mut fixture = Fixture::new(move |ui| {
                ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                    let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(view).show(ui);
                });
            });
            fixture.room(vec2(480.0, 320.0)).settle();
            for name in shown {
                assert!(fixture.by_label(name).is_some(), "{view:?}: Find \"{query}\" shows {name}");
            }
            for name in hidden {
                assert!(fixture.by_label(name).is_none(), "{view:?}: Find \"{query}\" hides {name}");
            }
        }
    }
}

/// A browser over `presets` presets in a room as narrow as a docked panel and 300 high, with a footer and
/// `room_height` set when given, and where its New Group button and its last preset are.
fn footer_rig(presets: u32, room_height: Option<f32>) -> (Rect, Option<Rect>) {
    const ROOM: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(250.0, 300.0) };
    let rows = PresetSource::new(
        presets,
        PresetFns::new(|presets: &u32, _| {
            let mut rows = vec![PresetRow::group(GROUP, "Group", 0)];
            rows.extend((1..=*presets).map(|key| PresetRow::item(key, format!("Preset {key}"), 1)));
            rows
        }),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(ROOM), |ui| {
            let mut browser = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .footer(craft_ui::patterns::presets::PresetFooterOptions::new().new_group(true));
            if let Some(height) = room_height {
                browser = browser.room_height(height);
            }
            let _ = browser.show(ui);
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let new_group = fixture.by_label("New Group").expect("the footer's New Group button shows").rect;
    let delete = fixture.by_label("Delete").expect("the footer's Delete button shows").rect;
    assert!(delete.right() <= ROOM.right(), "the footer's actions fit the panel's width: {delete:?}");
    let last = fixture.by_label(&format!("Preset {presets}")).map(|target| target.rect);
    (new_group, last)
}

#[trial]
fn the_footer_stays_in_the_room_and_a_room_height_sizes_the_browser_to_its_presets() {
    let (footer, _) = footer_rig(40, None);
    assert!(footer.bottom() <= 300.0, "a long library scrolls above the footer: {footer:?}");
    let (footer, last) = footer_rig(2, Some(200.0));
    let last = last.expect("both presets show");
    assert!(footer.top() >= last.bottom() && footer.top() - last.bottom() < 40.0, "the footer follows two presets: {footer:?} {last:?}");
    let (footer, _) = footer_rig(40, Some(200.0));
    assert!(footer.bottom() <= 240.0, "a long library scrolls within the room height: {footer:?}");
}

/// PhotoCraft's Tool Presets panel docked short (photocraft#26190): an empty browser whose message wraps taller than the
/// room above its footer clips the message there instead of painting it over the footer.
#[trial]
fn an_empty_message_taller_than_the_body_stays_above_the_footer() {
    const ROOM: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(250.0, 56.0) };
    const MESSAGE: &str = "No presets are defined for the current tool in this short panel.";
    let rows = PresetSource::new((), PresetFns::new(|_, _| Vec::<PresetRow<u32>>::new()));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(ROOM), |ui| {
            let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .empty(MESSAGE)
                .footer(craft_ui::patterns::presets::PresetFooterOptions::new().new_group(true))
                .show(ui);
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let footer = fixture.by_label("New Group").expect("the footer's New Group button shows").rect;
    let message: Vec<_> = fixture.texts().iter().filter(|run| MESSAGE.contains(run.text.trim()) && !run.text.trim().is_empty()).collect();
    assert!(!message.is_empty(), "the message is painted");
    for run in message {
        let shown = run.rect.intersect(run.clip);
        assert!(shown.bottom() <= footer.top() + 0.5, "the message's painted part stays above the footer: {run:?} {footer:?}");
    }
}

/// Where the footer of a browser sized to its presets (`room_height`) stands, over twelve presets capped at ten rows,
/// searched for `query`, with `min_rows` set when given.
fn kept_rig(query: &str, min_rows: Option<u16>) -> Rect {
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| {
            let mut rows = vec![PresetRow::group(GROUP, "Group", 0)];
            rows.extend((1..=12).map(|key| PresetRow::item(key, format!("Preset {key:02}"), 1)));
            rows
        }),
    );
    let mut state = PresetState::<u32>::new();
    state.filter = String::from(query);
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(250.0, 600.0))), |ui| {
            let mut browser = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .room_height(600.0)
                .max_rows(10)
                .footer(craft_ui::patterns::presets::PresetFooterOptions::new().new_group(true));
            if let Some(rows) = min_rows {
                browser = browser.min_rows(rows);
            }
            let _ = browser.show(ui);
        });
    });
    fixture.room(vec2(480.0, 640.0)).settle();
    fixture.by_label("New Group").expect("the footer's New Group button shows").rect
}

/// FilmCraft's Preset Manager: a search that leaves one preset keeps the list's height under `min_rows`, so
/// the dialog around it keeps its size; without it the list takes its rows' height.
#[trial]
fn min_rows_keeps_the_lists_height_as_a_search_hides_presets() {
    let (all, one) = (kept_rig("", Some(10)), kept_rig("Preset 02", Some(10)));
    assert!((all.top() - one.top()).abs() < 0.5, "the footer stays where it stood: {all:?} then {one:?}");
    let (all, one) = (kept_rig("", None), kept_rig("Preset 02", None));
    assert!(one.top() < all.top() - 20.0, "without min_rows the list shrinks to its rows: {all:?} then {one:?}");
}

type Events = Rc<RefCell<Vec<PresetEvent<u32>>>>;

/// Presets 1 to 4 in `view` under `SelectMode::Multi`, the selection kept by the test and given with `Bind::given`.
fn multi_rig(view: PresetView) -> (Fixture, Rc<RefCell<Selection<u32>>>, Events) {
    let selection = Rc::new(RefCell::new(Selection::<u32>::default()));
    let events: Events = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (selection.clone(), events.clone());
    let rows = PresetSource::new((), PresetFns::new(|_, _| (1..=4).map(|key| PresetRow::item(key, format!("Preset {key}"), 0)).collect()));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let given = held.borrow().clone();
            let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(view)
                .select(SelectMode::Multi)
                .selection(Bind::given(given))
                .show(ui);
            for event in out.events {
                if let PresetEvent::Selection(change) = &event {
                    held.borrow_mut().apply(change.clone());
                }
                seen.borrow_mut().push(event);
            }
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    (fixture, selection, events)
}

/// A primary click on preset `key` with `mods` held.
fn click_preset(fixture: &mut Fixture, key: u32, mods: Modifiers) {
    let row = fixture.by_label(&format!("Preset {key}")).expect("the preset is shown");
    fixture.hold(mods).click(&row);
    fixture.hold(Modifiers::NONE);
    fixture.idle(2);
}

/// A secondary press and release on preset `key`.
fn secondary_click_preset(fixture: &mut Fixture, key: u32) {
    button_click_preset(fixture, key, PointerButton::Secondary);
}

/// A press and release of `pressed_button` on preset `key`.
fn button_click_preset(fixture: &mut Fixture, key: u32, pressed_button: PointerButton) {
    let at = fixture.by_label(&format!("Preset {key}")).expect("the preset is shown").center();
    let button = |pressed| Event::PointerButton { pos: at, button: pressed_button, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![Event::PointerMoved(at)]);
    fixture.frame(vec![button(true)]);
    fixture.frame(vec![button(false)]);
    fixture.idle(2);
}

/// A middle press on a preset is no pick: it reports no `Select`, as a primary click does, in either view.
#[trial]
fn a_middle_press_on_a_preset_is_no_pick() {
    for view in [PresetView::List, PresetView::Grid] {
        let (mut fixture, _, events) = multi_rig(view);
        let selects = || events.borrow().iter().filter(|event| matches!(event, PresetEvent::Select { .. })).count();
        button_click_preset(&mut fixture, 2, PointerButton::Middle);
        assert_eq!(selects(), 0, "a middle press is no pick in {view:?}: {:?}", events.borrow());
        fixture.advance(1.0);
        click_preset(&mut fixture, 3, Modifiers::NONE);
        assert!(selects() > 0, "a primary click is a pick in {view:?}");
    }
}

#[trial]
fn multi_selection_ranges_toggles_and_reports_select_for_each_plain_pick() {
    for view in [PresetView::List, PresetView::Grid] {
        let (mut fixture, selection, events) = multi_rig(view);
        let items = || {
            let mut items = selection.borrow().items.clone();
            items.sort_unstable();
            items
        };
        let selects = || events.borrow().iter().filter(|event| matches!(event, PresetEvent::Select { .. })).count();

        click_preset(&mut fixture, 1, Modifiers::NONE);
        assert_eq!((items(), selects()), (vec![1], 1), "a plain click selects and reports Select in {view:?}");
        fixture.advance(1.0);
        click_preset(&mut fixture, 1, Modifiers::ALT);
        assert_eq!((items(), selects()), (vec![1], 2), "a click on the sole selected preset picks it again in {view:?}");
        assert!(
            events.borrow().iter().any(|event| matches!(event, PresetEvent::Select { key: 1, mods, .. } if mods.alt)),
            "the pick carries its modifiers in {view:?}: {:?}",
            events.borrow()
        );

        events.borrow_mut().clear();
        click_preset(&mut fixture, 3, Modifiers::SHIFT);
        assert_eq!((items(), selects()), (vec![1, 2, 3], 0), "Shift extends from the anchor and reports no Select in {view:?}");

        click_preset(&mut fixture, 2, Modifiers::COMMAND);
        assert_eq!((items(), selects()), (vec![1, 3], 0), "Cmd/Ctrl toggles and reports no Select in {view:?}");

        let before = items();
        fixture.chord(craft_behavior::keys::COLLECTION_TOGGLE_CHORD);
        fixture.idle(2);
        assert_ne!(items(), before, "Ctrl+Space toggles the lead in {view:?}");
        assert_eq!(selects(), 0, "Ctrl+Space is no pick in {view:?}");

        click_preset(&mut fixture, 4, Modifiers::NONE);
        events.borrow_mut().clear();
        secondary_click_preset(&mut fixture, 2);
        assert!(
            events.borrow().contains(&PresetEvent::Selection(SelectionChange::Set(vec![2]))),
            "a secondary press on an unselected preset selects it first in {view:?}: {:?}",
            events.borrow()
        );
        assert_eq!(selects(), 0, "a secondary press is no pick in {view:?}");

        // The secondary press opened the row menu over the rows: Escape closes it before the next pick.
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.idle(2);
        click_preset(&mut fixture, 3, Modifiers::COMMAND);
        events.borrow_mut().clear();
        secondary_click_preset(&mut fixture, 3);
        assert_eq!(items(), vec![2, 3], "a secondary press on a selected preset leaves the selection whole in {view:?}");
    }
}

#[trial]
fn titled_groups_join_modifier_selection_only_when_enabled() {
    for view in [PresetView::List, PresetView::Grid] {
        for enabled in [false, true] {
            let rows = PresetSource::new(
                (),
                PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1), PresetRow::item(2, "Beta", 1)]),
            );
            let mut state = PresetState::new();
            let selection = Rc::new(RefCell::new(Selection::default()));
            let events = Rc::new(RefCell::new(Vec::new()));
            let (held, seen) = (selection.clone(), events.clone());
            let mut fixture = Fixture::new(move |ui| {
                let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                    .view_lock(view)
                    .select(SelectMode::Multi)
                    .select_groups(enabled)
                    .selection(Bind::bound(&mut *held.borrow_mut()))
                    .show(ui);
                seen.borrow_mut().extend(out.events);
            });
            fixture.room(vec2(480.0, 320.0)).settle();
            let alpha = fixture.by_label("Alpha").expect("the first preset is shown");
            fixture.click(&alpha).settle();
            assert_eq!(selection.borrow().items, [ALPHA]);
            events.borrow_mut().clear();
            let group = fixture.by_label("Group").expect("the group header is shown");
            fixture.hold(Modifiers::COMMAND).click(&group).hold(Modifiers::NONE).settle();
            let expected = if enabled { vec![ALPHA, GROUP] } else { vec![ALPHA] };
            assert_eq!(selection.borrow().items, expected, "{view:?}, group selection enabled: {enabled}");
            assert!(!events.borrow().iter().any(|event| matches!(event, PresetEvent::Select { .. })));
            if enabled {
                assert_eq!(fixture.tree().selected_of(group.node), Some(true));
                assert!(fixture.by_label("Beta").is_some(), "the group remains open in {view:?}");
                fixture.advance(1.0);
                fixture.hold(Modifiers::COMMAND).click(&group).hold(Modifiers::NONE).settle();
                assert_eq!(selection.borrow().items, [ALPHA], "Cmd/Ctrl toggles the group off in {view:?}");
                fixture.access(AccessActionKind::Click, &group).settle();
                assert_eq!(selection.borrow().items, [GROUP], "accessibility Click selects the group in {view:?}");
                let beta = fixture.by_label("Beta").expect("accessibility Click keeps the group open");
                fixture.hold(Modifiers::SHIFT).click(&beta).hold(Modifiers::NONE).settle();
                assert_eq!(selection.borrow().items, [GROUP, ALPHA, 2], "Shift range includes the group in {view:?}");
                fixture.access(AccessActionKind::Click, &group).settle();
                fixture.key(Key::Enter, Modifiers::NONE).settle();
                assert!(fixture.by_label("Beta").is_none(), "Enter closes the selected group in {view:?}");
            }
        }
    }
}

#[trial]
fn a_payload_dropped_onto_a_preset_reports_dropped_and_wins_over_an_enclosing_drop_action() {
    // (view, row grabbed, row released over, the preset reported)
    let cases: [(PresetView, &str, &str, Option<u32>); 3] = [
        (PresetView::List, "Preset 1", "Preset 2", Some(2)),
        (PresetView::List, "Preset 1", "Group", None),
        (PresetView::Grid, "Preset 1", "Preset 2", Some(2)),
    ];
    for (view, grabbed, over, expected) in cases {
        let events: Events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let rows = PresetSource::new(
            (),
            PresetFns::new(|_, _| {
                vec![
                    PresetRow::item(1, "Preset 1", 0),
                    PresetRow::item(2, "Preset 2", 0),
                    PresetRow::group(GROUP, "Group", 0),
                    PresetRow::item(3, "Preset 3", 1),
                ]
            }),
        );
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                    .view_lock(view)
                    .drags(true)
                    .takes_drop(PresetDrop::new::<ListDrag<u32>>(DropPlace::Onto, |drag, at| matches!(at, DropAt::Onto(key) if *key != drag.grabbed)))
                    .show(ui);
                seen.borrow_mut().extend(out.events);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let from = fixture.by_label(grabbed).expect("the grabbed row is shown").center();
        let to = fixture.by_label(over).expect("the row released over is shown").center();
        fixture.hold(Modifiers::ALT).drag_at(from, to - from);
        fixture.hold(Modifiers::NONE);
        let dropped: Vec<(DropAt<u32>, bool)> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                PresetEvent::Dropped { at, mods, .. } => Some((at.clone(), mods.alt)),
                _ => None,
            })
            .collect();
        let expected: Vec<(DropAt<u32>, bool)> = expected.into_iter().map(|key| (DropAt::Onto(key), true)).collect();
        assert_eq!(dropped, expected, "{grabbed} released over {over} in {view:?}");
    }
}

/// Art dragged from another list (a layer row) onto the browser, in each view: released on a preset it reports
/// `Dropped` onto that preset, and released on the notice of an empty browser the drop slot around it takes it.
#[trial]
fn a_payload_from_another_list_drops_on_a_preset_or_on_an_empty_browser_in_each_view() {
    use craft_ui::contract::{ShowCollection as _, ShowContainer as _};
    use craft_ui::list::{List, ListRow};
    use craft_ui::sections::DropAction;
    #[derive(Clone, Debug, PartialEq)]
    struct Art(u32);
    const LAYERS: Rect = Rect { min: Pos2::new(260.0, 0.0), max: Pos2::new(460.0, 120.0) };
    for view in [PresetView::List, PresetView::Grid] {
        for filled in [true, false] {
            let events: Events = Rc::new(RefCell::new(Vec::new()));
            let slot = Rc::new(RefCell::new(None::<Art>));
            let (seen, taken) = (events.clone(), slot.clone());
            let rows = PresetSource::new(
                filled,
                PresetFns::new(
                    |filled: &bool, _| if *filled { vec![PresetRow::item(1, "Leaf", 0), PresetRow::item(2, "Dot", 0)] } else { Vec::new() },
                ),
            );
            let mut state = PresetState::<u32>::new();
            let mut fixture = Fixture::new(move |ui| {
                ui.scope_builder(UiBuilder::new().max_rect(LAYERS), |ui| {
                    let keys = [7_u32];
                    let source = craft_behavior::keyed(&keys, |key: &u32| *key);
                    List::<u32>::new("Layers")
                        .drag_payload(|drag: &ListDrag<u32>| Some(Art(drag.grabbed)))
                        .show_items(ui, &source, &mut |_, _| ListRow::new("Art"));
                });
                ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                    let out = DropAction::<Art>::new(|_| true).show(ui, |ui, _| {
                        let out = PresetBrowser::new("Symbols", Bind::bound(&mut state), &rows)
                            .view_lock(view)
                            .takes_drop(PresetDrop::new::<Art>(DropPlace::Onto, |_, _| true))
                            .empty("No symbols")
                            .show(ui);
                        seen.borrow_mut().extend(out.events);
                    });
                    if let Some(art) = out.output.dropped {
                        *taken.borrow_mut() = Some(art);
                    }
                });
            });
            fixture.room(vec2(480.0, 320.0)).settle();
            let from = fixture.by_label("Art").expect("the layer row").center();
            let to = fixture.by_label(if filled { "Dot" } else { "No symbols" }).expect("the preset or the notice").center();
            fixture.drag_at(from, to - from);
            let onto: Vec<DropAt<u32>> = events
                .borrow()
                .iter()
                .filter_map(|event| match event {
                    PresetEvent::Dropped { at, .. } => Some(at.clone()),
                    _ => None,
                })
                .collect();
            if filled {
                assert_eq!(onto, vec![DropAt::Onto(2)], "{view:?}: the drop on a preset is the browser's");
            } else {
                assert_eq!(*slot.borrow(), Some(Art(7)), "{view:?}: the slot around an empty browser takes the drop");
            }
        }
    }
}

/// Delete and Backspace on the selected preset report the same `Delete` the row menu and the footer give, in both views.
#[trial]
fn delete_and_backspace_on_a_selected_preset_report_delete() {
    for view in [PresetView::List, PresetView::Grid] {
        for key in [Key::Delete, Key::Backspace] {
            let events = Rc::new(RefCell::new(Vec::new()));
            let seen = events.clone();
            let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(2, "Beta", 0)]));
            let mut state = PresetState::<u32>::new();
            let mut fixture = Fixture::new(move |ui| {
                ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                    let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(view).show(ui);
                    seen.borrow_mut().extend(out.events);
                });
            });
            fixture.room(vec2(480.0, 320.0)).settle();
            let row = fixture.by_label("Beta").expect("the browser shows Beta");
            fixture.click(&row);
            fixture.idle(2);
            events.borrow_mut().clear();
            fixture.key(key, Modifiers::NONE);
            fixture.idle(2);
            let deletes: Vec<_> = events.borrow().iter().filter(|event| matches!(event, PresetEvent::Delete(_))).cloned().collect();
            assert_eq!(deletes, vec![PresetEvent::Delete(2)], "{key:?} in {view:?} deletes the selected preset");
        }
    }
}

/// What a host's view of the browser reads: its rows and its state, which the host's revision stands for.
#[derive(craft_ui::contract::MemoProps)]
struct Host<'a> {
    revision: u64,
    #[memo_props(covered_by = "revision", reason = "the rows are fixed in this trial")]
    rows: &'a PresetSource<'a, u32>,
    #[memo_props(covered_by = "revision", reason = "nothing writes the state in this trial")]
    state: &'a mut PresetState<u32>,
    #[memo_props(hash = "a fieldless enum")]
    view: PresetView,
}

fn host(props: &mut Host<'_>, ui: &mut egui::Ui) {
    let _ = PresetBrowser::new("Patterns", Bind::bound(props.state), props.rows).view_lock(props.view).show(ui);
}

/// The browser reads the pointer and the modifiers only for its rows' own events, and its tile grid reads the
/// modifiers, not the pointer frame: a pointer move beside it replays its view in both views (#2812). Before, every
/// pointer move in the window ran it.
#[trial]
fn a_pointer_move_beside_the_browser_replays_it() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs, pointer};
    for view in [PresetView::List, PresetView::Grid] {
        let rows = PresetSource::new(
            (),
            PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1), PresetRow::item(2, "Beta", 1)]),
        );
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                MemoView::new("browser", Host { revision: 0, rows: &rows, state: &mut state, view }, host).show(ui);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle().idle(2);
        let runs = |fixture: &Fixture| {
            let runs = last_frame_memo_runs(fixture.ctx());
            let count = |wanted: MemoRun| runs.iter().filter(|(name, _, run)| name.contains("Host") && *run == wanted).count();
            (count(MemoRun::Ran), count(MemoRun::Replayed))
        };
        // The pointer enters the window beside the browser; in an app it is already there.
        fixture.frame(vec![pointer::moved(pos2(360.0, 90.0))]);
        for step in 0..3 {
            fixture.frame(vec![pointer::moved(pos2(360.0, 100.0 + step as f32 * 10.0))]);
            assert_eq!(runs(&fixture), (0, 1), "{view:?}: pointer move {step} beside the browser replays its view");
        }
    }
}

/// A browser with the host's closures (a row menu body, a drop rule and a drag payload) keys its presets view by the
/// version the host gives for them: at rest the view replays in every pass, a new version runs it once, and the frame
/// after replays again. Without a version the view runs in every pass.
#[trial]
fn a_browser_with_host_closures_replays_while_their_version_holds() {
    use craft_ui::contract::Show as _;
    use craft_ui::menu::MenuItem;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    for versioned in [true, false] {
        let rows = PresetSource::new(
            (),
            PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1), PresetRow::item(2, "Beta", 1)]),
        );
        let mut state = PresetState::<u32>::new();
        let version = Rc::new(Cell::new(1_u64));
        let shown = Rc::clone(&version);
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let browser = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                    .view_lock(PresetView::List)
                    .row_body(|ui: &mut egui::Ui, _: &u32| {
                        let _ = MenuItem::new("Options…").show(ui);
                    })
                    .takes_drop(PresetDrop::new::<u8>(DropPlace::Onto, |_, _| true))
                    .drag_payload(|_: &ListDrag<u32>| Some(0_u8));
                let browser = if versioned { browser.host_version(shown.get()) } else { browser };
                let _ = browser.show(ui);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle().idle(2);
        let ran = |fixture: &Fixture| {
            last_frame_memo_runs(fixture.ctx()).iter().filter(|(name, _, run)| name.contains("ListProps") && *run == MemoRun::Ran).count()
        };
        fixture.frame(Vec::new());
        if !versioned {
            assert!(ran(&fixture) > 0, "without a version the presets view runs in an idle pass");
            continue;
        }
        assert_eq!(ran(&fixture), 0, "the presets view replays while the host's version holds");
        version.set(2);
        fixture.frame(Vec::new());
        assert!(ran(&fixture) > 0, "a new version runs the presets view");
        fixture.idle(2).frame(Vec::new());
        assert_eq!(ran(&fixture), 0, "and the view replays again under the new version");
    }
}

/// A preset dropped in the left half of another tile of the grid lands before that tile, in a grid with group headers
/// as in one without: the reorder's place counts the rows as the host's rows are.
#[trial]
fn a_grid_drop_in_the_left_half_of_a_tile_lands_before_it_under_a_group_header() {
    use craft_ui::patterns::presets::PresetReorder;
    for grouped in [false, true] {
        let events: Events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let rows = PresetSource::new(
            grouped,
            PresetFns::new(|grouped: &bool, _| {
                let mut rows = if *grouped { vec![PresetRow::group(GROUP, "Group", 0)] } else { Vec::new() };
                rows.extend((1..=3).map(|key| PresetRow::item(key, format!("Preset {key}"), usize::from(*grouped))));
                rows
            }),
        );
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                    .view_lock(PresetView::Grid)
                    .reorder(PresetReorder::items())
                    .show(ui);
                seen.borrow_mut().extend(out.events);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let first = fixture.by_label("Preset 1").expect("the first preset");
        let from = fixture.by_label("Preset 3").expect("the last preset").center();
        let to = first.center() - vec2(first.rect.width() / 4.0, 0.0);
        fixture.drag_at(from, to - from).settle();
        let places: Vec<usize> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                PresetEvent::Reorder(edit) => edit.value().map(|mv| mv.to),
                _ => None,
            })
            .collect();
        assert_eq!(places, [usize::from(grouped)], "Preset 3 takes Preset 1's row (grouped: {grouped})");
    }
}

/// Shift+F10 on a row of a `PresetRowMenu::Host` browser opens the host's body for that row's key alone; a text field
/// in the body takes the letters typed into it, which no menu mnemonic takes, and Escape closes the menu with the
/// focus back on the row.
#[trial]
fn a_host_menu_body_runs_for_the_row_it_was_asked_on_and_focus_returns_to_it() {
    use craft_ui::contract::Show as _;
    use craft_ui::patterns::presets::PresetRowMenu;
    use craft_ui::testing::access::focused_key;
    use craft_ui::text::TextField;
    let asked = Rc::new(Cell::new(None::<u32>));
    let note = Rc::new(RefCell::new(String::new()));
    let (seen, typed) = (asked.clone(), note.clone());
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(2, "Beta", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .row_menu(PresetRowMenu::Host)
                .row_body(|ui: &mut egui::Ui, key: &u32| {
                    seen.set(Some(*key));
                    let mut text = typed.borrow().clone();
                    let _ = TextField::new("Note", Bind::bound(&mut text)).show(ui);
                    *typed.borrow_mut() = text;
                })
                .show(ui);
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let beta = fixture.by_label("Beta").expect("the second preset");
    fixture.click(&beta);
    fixture.idle(2);
    assert_eq!(asked.get(), None, "the body runs only while its menu is open");
    fixture.key(Key::F10, Modifiers::SHIFT);
    fixture.idle(3);
    assert_eq!(asked.get(), Some(2), "Shift+F10 opens the body for the focused row");
    let field = fixture.by_label("Note").expect("the body's field shows in the menu");
    fixture.click(&field);
    fixture.idle(2);
    fixture.type_text("ab");
    fixture.idle(2);
    assert_eq!(*note.borrow(), "ab", "the body's field takes the typed letters");
    // The first Escape is the field's: it restores the text its typing run started from.
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(*note.borrow(), "", "Escape cancels the typing run");
    assert!(fixture.by_label("Note").is_some(), "and leaves the menu open");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(fixture.by_label("Note").is_none(), "Escape closes the menu");
    let beta = fixture.by_label("Beta").expect("the second preset");
    assert_eq!(focused_key(fixture.tree()), beta.node, "the focus returns to the row the menu was asked on");
}

/// The body after the presets is part of their scroll, in both views: it starts past the room of a long library, Tab
/// reaches its button after the presets, and the scroll that shows the button shows the last preset above it.
#[trial]
fn the_after_body_scrolls_with_the_presets_and_its_stops_follow_them() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::testing::access::focused_key;
    for view in [PresetView::List, PresetView::Grid] {
        let rows = PresetSource::new((), PresetFns::new(|_, _| (1..=60).map(|key| PresetRow::item(key, format!("Preset {key}"), 0)).collect()));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                    .view_lock(view)
                    .after(|ui: &mut egui::Ui| {
                        Button::new("My Presets").show(ui);
                    })
                    .show(ui);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let before = fixture.by_label("My Presets").map(|button| button.rect);
        assert!(before.is_none_or(|rect| rect.top() >= BROWSER.bottom()), "{view:?}: the body starts past the room: {before:?}");

        let first = fixture.by_label("Preset 1").expect("the first preset");
        fixture.click(&first).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let button = fixture.by_label("My Presets").expect("the body's button");
        assert_eq!(focused_key(fixture.tree()), button.node, "{view:?}: Tab goes from the presets to the body");
        assert!(BROWSER.contains_rect(button.rect), "{view:?}: the focus scrolls the body into view: {:?}", button.rect);
        let last = fixture.by_label("Preset 60").expect("the last preset scrolled in with the body").rect;
        assert!(last.bottom() <= button.rect.top() + 0.5, "{view:?}: the body follows the last preset: {last:?} {:?}", button.rect);
    }
}

/// Secondary-clicks the row labeled `label` and returns the names of the menu items of the menu it opened, or `None`
/// when no menu opened. The menu is closed again before returning.
fn row_menu_items(fixture: &mut Fixture, label: &str) -> Option<Vec<String>> {
    use craft_ui::contract::Role;
    let at = fixture.by_label(label).expect("the preset").center();
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![Event::PointerMoved(at)]);
    fixture.frame(vec![button(true)]);
    fixture.frame(vec![button(false)]);
    fixture.idle(2);
    if fixture.by_role(Role::MENU).is_empty() {
        return None;
    }
    let tree = fixture.tree();
    let names = fixture.by_role(Role::MENU_ITEM).iter().filter_map(|row| tree.name_of(row.node).map(str::to_owned)).collect();
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty(), "{label}: Escape closes the row menu");
    Some(names)
}

/// A `PresetRowMenu::Host` row menu opens only for a row the host gives a menu item for: a secondary click on a row
/// whose host rows are empty, or only separators and headings, opens no menu, and a row with an item, enabled or not,
/// still opens one. Without `row_items` a host-only menu never opens.
#[trial]
fn host_row_menu_opens_only_for_a_row_with_a_host_item() {
    use craft_ui::contract::Entry;
    use craft_ui::patterns::presets::PresetRowMenu;
    for with_items in [true, false] {
        let rows = PresetSource::new(
            (),
            PresetFns::new(|_, _| {
                vec![
                    PresetRow::item(ALPHA, "Alpha", 0),
                    PresetRow::item(2, "Beta", 0),
                    PresetRow::item(3, "Gamma", 0),
                    PresetRow::item(4, "Delta", 0),
                ]
            }),
        );
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let browser =
                    PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(PresetView::List).row_menu(PresetRowMenu::Host);
                let browser = if with_items {
                    browser.row_items(|key: &u32| match key {
                        2 => vec![Entry::separator(), Entry::heading("Section")],
                        3 => vec![Entry::heading("Section"), Entry::new(String::from("options"), "Options…")],
                        4 => vec![Entry::new(String::from("locked"), "Locked").enabled(false)],
                        _ => Vec::new(),
                    })
                } else {
                    browser
                };
                let _ = browser.show(ui);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        if !with_items {
            for label in ["Alpha", "Gamma"] {
                assert_eq!(row_menu_items(&mut fixture, label), None, "{label}: a host-only menu without row items opens no menu");
            }
            continue;
        }
        assert_eq!(row_menu_items(&mut fixture, "Alpha"), None, "a row with no host rows opens no menu");
        assert_eq!(row_menu_items(&mut fixture, "Beta"), None, "a row with only a separator and a heading opens no menu");
        assert_eq!(row_menu_items(&mut fixture, "Gamma"), Some(vec![String::from("Options…")]), "a row with a host item opens its menu");
        assert!(fixture.by_label("Section").is_none(), "the closed menu leaves no heading behind");
        let gamma = fixture.by_label("Gamma").expect("the preset").center();
        let button = |pressed| Event::PointerButton { pos: gamma, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        fixture.frame(vec![Event::PointerMoved(gamma)]).frame(vec![button(true)]).frame(vec![button(false)]).idle(2);
        let heading = fixture.by_label("Section").expect("a host heading shows in the menu");
        let options = fixture.by_label("Options…").expect("the host item");
        assert!(heading.rect.bottom() <= options.rect.top(), "the heading sits above the item it heads");
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);
        assert_eq!(row_menu_items(&mut fixture, "Delta"), Some(vec![String::from("Locked")]), "a disabled host item still opens the menu");
    }
}

/// The standard row menu adds the host's rows only when one of them is an item: a row whose host rows are only
/// separators shows the same menu as a row with no host rows, without a divider left hanging under Delete, and a row
/// with a host item shows the standard items followed by it.
#[trial]
fn standard_row_menu_leaves_out_host_rows_without_an_item() {
    use craft_ui::contract::{Entry, Role};
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(2, "Beta", 0), PresetRow::item(3, "Gamma", 0)]),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .row_items(|key: &u32| match key {
                    2 => vec![Entry::separator(), Entry::separator()],
                    3 => vec![Entry::new(String::from("options"), "Options…")],
                    _ => Vec::new(),
                })
                .show(ui);
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let menu_height = |fixture: &mut Fixture, label: &str| {
        let at = fixture.by_label(label).expect("the preset").center();
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        fixture.frame(vec![Event::PointerMoved(at)]);
        fixture.frame(vec![button(true)]);
        fixture.frame(vec![button(false)]);
        fixture.idle(2);
        let height = fixture.by_role(Role::MENU).first().expect("the standard row menu opens").rect.height();
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);
        height
    };
    let bare = row_menu_items(&mut fixture, "Alpha").expect("the standard row menu opens");
    assert!(!bare.is_empty(), "the standard row menu has its own items");
    assert_eq!(row_menu_items(&mut fixture, "Beta"), Some(bare.clone()), "separators alone add no item");
    let mut with_item = bare.clone();
    with_item.push(String::from("Options…"));
    assert_eq!(row_menu_items(&mut fixture, "Gamma"), Some(with_item), "a host item follows the standard items");
    let bare_height = menu_height(&mut fixture, "Alpha");
    assert_eq!(menu_height(&mut fixture, "Beta"), bare_height, "host rows with no item draw no divider in the standard menu");
    assert!(menu_height(&mut fixture, "Gamma") > bare_height, "a host item adds its divider and row to the standard menu");
}

/// A mark press edits only the mark, including when its frame runs a second pass.
#[trial]
fn a_press_on_a_mark_reports_it_and_picks_nothing() {
    use craft_behavior::IconId;
    use craft_ui::patterns::presets::PresetMark;
    use std::cell::Cell;

    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let selection = Rc::new(RefCell::new(Selection::single(2_u32)));
    let held = selection.clone();
    let repeat = Rc::new(Cell::new(false));
    let rerun = repeat.clone();
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| {
            vec![PresetRow::item(ALPHA, "Alpha", 0).mark(false).automation_key("k"), PresetRow::item(2, "Beta", 0).automation_key("unmarked")]
        }),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
            .view_lock(PresetView::List)
            .selection(Bind::bound(&mut *held.borrow_mut()))
            .mark(PresetMark::new(IconId::new("star_filled"), IconId::new("star"), "Favourite {row}"))
            .show(ui);
        seen.borrow_mut().extend(out.events);
        if rerun.replace(false) {
            ui.ctx().request_discard("repeat the mark press pass");
        }
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let tree = fixture.tree();
    let nodes = tree.find_key("k.mark");
    assert_eq!(nodes.len(), 1, "the mark is keyed under its row");
    assert!(tree.find_key("unmarked.mark").is_empty(), "a row without a mark has no cell");
    let mark = fixture.target(nodes[0]).expect("the mark has bounds");
    events.borrow_mut().clear();
    let pos = mark.center();
    fixture.frame(vec![Event::PointerMoved(pos)]);
    repeat.set(true);
    fixture.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    fixture.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    assert_eq!(events.borrow().iter().filter(|event| matches!(event, PresetEvent::Mark { target: ALPHA, on: true, .. })).count(), 1);
    assert!(
        !events.borrow().iter().any(|event| matches!(event, PresetEvent::Select { .. } | PresetEvent::Activate { .. } | PresetEvent::Selection(_)))
    );
    assert_eq!(*selection.borrow(), Selection::single(2));
    let beta = fixture.by_label("Beta").expect("the unmarked row");
    events.borrow_mut().clear();
    fixture.click_at(pos2(mark.center().x, beta.center().y));
    assert!(!events.borrow().iter().any(|event| matches!(event, PresetEvent::Mark { .. })));
}

/// A keyed row keeps its key in the grid view as in the list view: one node under it, at its own tile.
#[trial]
fn a_keyed_row_keys_its_tile_in_either_view() {
    for view in [PresetView::List, PresetView::Grid] {
        let rows = PresetSource::new(
            (),
            PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0).automation_key("presets.alpha"), PresetRow::item(2, "Beta", 0)]),
        );
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            let _ = PresetBrowser::new("Presets", Bind::bound(&mut state), &rows).view_lock(view).show(ui);
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let tree = fixture.tree();
        let nodes = tree.find_key("presets.alpha");
        assert_eq!(nodes.len(), 1, "{view:?}: the row's key names one node");
        let (keyed, alpha, beta) = (tree.bounds_of(nodes[0]), fixture.by_label("Alpha"), fixture.by_label("Beta"));
        let (keyed, alpha, beta) = (keyed.expect("the keyed node has bounds"), alpha.expect("Alpha").rect, beta.expect("Beta").rect);
        assert!(keyed.contains(alpha.center()) && !keyed.contains(beta.center()), "{view:?}: the key is on Alpha's tile, not Beta's");
    }
}

/// The toolbar's search field takes the host's whole key.
#[trial]
fn the_search_field_takes_the_hosts_key() {
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(2, "Beta", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PresetBrowser::new("Presets", Bind::bound(&mut state), &rows).toolbar(true).search_key("presets.search").show(ui);
    });
    fixture.room(vec2(300.0, 300.0)).settle();
    assert_eq!(fixture.tree().find_key("presets.search").len(), 1, "the field is keyed with the host's key alone");
}

/// The host's rows of a `PresetRowMenu::Host` row menu are plain menu items, and a checked one a check box: a screen
/// reader hears no unchecked check box on a command row.
#[trial]
fn host_row_menu_rows_are_menu_items_and_only_a_checked_row_a_check_box() {
    use craft_ui::contract::{Entry, Role};
    use craft_ui::patterns::presets::PresetRowMenu;
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .row_menu(PresetRowMenu::Host)
                .row_items(|_| vec![Entry::new(String::from("options"), "Options…"), Entry::new(String::from("lock"), "Locked").checked(true)])
                .show(ui);
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let alpha = fixture.by_label("Alpha").expect("the preset").center();
    let button = |pressed| Event::PointerButton { pos: alpha, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![Event::PointerMoved(alpha)]);
    fixture.frame(vec![button(true)]);
    fixture.frame(vec![button(false)]);
    fixture.idle(2);
    let tree = fixture.tree();
    let names = |role| fixture.by_role(role).iter().filter_map(|row| tree.name_of(row.node).map(str::to_owned)).collect::<Vec<_>>();
    assert_eq!(names(Role::MENU_ITEM), ["Options…"], "a plain host row is a menu item");
    assert_eq!(names(Role::MENU_ITEM_CHECK_BOX), ["Locked"], "a checked host row is a check box");
}

/// Host tools can share the header's reading start without changing the default order or view actions.
#[trial]
fn host_toolbar_tools_can_lead_the_view_controls_without_changing_the_default() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;

    for at_start in [false, true] {
        let state = Rc::new(RefCell::new(PresetState::<u32>::new()));
        let shown = Rc::clone(&state);
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0)]));
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let _ = PresetBrowser::new("Swatches", Bind::bound(&mut *shown.borrow_mut()), &rows)
                    .toolbar(true)
                    .search(false)
                    .tools_at_start(at_start)
                    .tools(|ui: &mut egui::Ui| {
                        Button::new("Host Tool").show(ui);
                    })
                    .show(ui);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let host = fixture.by_label("Host Tool").expect("host control").center();
        let grid = fixture.by_label("Grid View").expect("grid action").center();
        let list = fixture.by_label("List View").expect("list action").center();
        assert!((host.y - grid.y).abs() < 1.0, "both groups share the toolbar row");
        assert_eq!(host.x < grid.x, at_start, "the default stays trailing; the opt-in leads");
        assert!(grid.x < list.x, "the view choices retain their order");
        let target = fixture.by_label("List View").expect("list action");
        fixture.click(&target).settle();
        assert_eq!(state.borrow().view, PresetView::List);
        let target = fixture.by_label("Grid View").expect("grid action");
        fixture.click(&target).settle();
        assert_eq!(state.borrow().view, PresetView::Grid);
    }
}

/// With the host's tools at the start, the search field stands between them and the view buttons and gives up its width
/// first: in a narrow dock column the tools and both view buttons stay whole, and the field still filters.
#[trial]
fn leading_tools_and_view_buttons_stay_in_view_beside_the_search_field() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;

    let mut fields = Vec::new();
    for width in [480.0, 220.0] {
        let room = vec2(width, 320.0);
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(2, "Beta", 0)]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            let _ = PresetBrowser::new("Swatches", Bind::bound(&mut state), &rows)
                .toolbar(true)
                .tools_at_start(true)
                .tools(|ui: &mut egui::Ui| {
                    Button::new("Tool").show(ui);
                })
                .show(ui);
        });
        fixture.room(room).settle();
        let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows at {width}")).rect;
        let (tool, field, grid, list) = (rect("Tool"), rect("Search"), rect("Grid View"), rect("List View"));
        assert!(
            tool.right() <= field.left() && field.right() <= grid.left() && grid.right() <= list.left(),
            "at {width}: {tool:?} {field:?} {grid:?} {list:?}"
        );
        assert!(tool.left() >= 0.0 && list.right() <= width, "at {width}: {tool:?} and {list:?} are whole");
        fields.push(field.width());
        let target = fixture.by_label("Search").expect("the search field");
        fixture.click(&target).type_text("Bet").settle();
        assert!(fixture.by_label("Alpha").is_none(), "at {width}: the field filters");
        assert!(fixture.by_label("Beta").is_some(), "at {width}: the match stays");
    }
    assert!(fields[1] < fields[0], "the narrow browser shortens the field: {fields:?}");
}

/// The list of `look` over one group holding Alpha and Beta, with the browser's events.
fn look_rig(look: PresetListStyle) -> (Fixture, Rc<RefCell<Vec<PresetEvent<u32>>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1), PresetRow::item(2, "Beta", 1)]),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let out = PresetBrowser::new("Presets", Bind::bound(&mut state), &rows).view_lock(PresetView::List).list_style(look).show(ui);
            seen.borrow_mut().extend(out.events);
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    (fixture, events)
}

/// Where `text` is painted.
fn painted(fixture: &Fixture, text: &str) -> Rect {
    let run = fixture.texts().iter().find(|run| run.text == text);
    run.map(|run| run.rect).unwrap_or_else(|| panic!("{text} is painted"))
}

/// `PresetListStyle::Names` (an export preset menu): a preset's name stands nearer the row's start than beside a
/// thumbnail, at its group title's start, the group's title is smaller than the names under it, and a press on the title neither closes the group
/// nor reports an open change.
#[trial]
fn a_names_list_leaves_no_thumbnail_room_and_its_group_titles_stay_open() {
    let (thumbs, _) = look_rig(PresetListStyle::Zoom);
    let (mut names, events) = look_rig(PresetListStyle::Names);
    let (beside, alone) = (painted(&thumbs, "Alpha"), painted(&names, "Alpha"));
    assert!(alone.left() < beside.left(), "Alpha {alone:?} starts before Alpha beside a thumbnail {beside:?}");
    let title = painted(&names, "Group");
    assert!(title.height() < alone.height(), "the group's title {title:?} is smaller than a name {alone:?}");
    assert!((alone.left() - title.left()).abs() <= 1.0, "Alpha {alone:?} starts where its group's title {title:?} does: no thumbnail room");
    let head = names.by_label("Group").expect("the group's title is in the tree");
    names.click(&head).settle();
    assert!(names.by_label("Alpha").is_some(), "the group stays open");
    let opened = events.borrow().iter().any(|event| matches!(event, PresetEvent::Open(_)));
    assert!(!opened, "a press on the title reports no open change");
}

/// Empty names require the browser opt-in, and neither whitespace-only edits nor groups gain that capability.
#[trial]
fn empty_inline_names_are_opt_in_for_preset_items_only() {
    for view in [PresetView::List, PresetView::Grid] {
        for allow in [false, true] {
            for (key, typed) in [(ALPHA, ""), (ALPHA, "   "), (ALPHA, "  Renamed  "), (GROUP, "")] {
                if key == GROUP && view == PresetView::Grid {
                    continue; // Grid group headers do not offer inline rename.
                }
                let events = Rc::new(RefCell::new(Vec::new()));
                let seen = events.clone();
                let source =
                    PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1)]));
                let mut state = PresetState::<u32>::new();
                let browser = Id::unique("empty-inline-rename");
                let mut fixture = Fixture::new(move |ui| {
                    let out = PresetBrowser::new("Presets", Bind::bound(&mut state), &source)
                        .browser_id(browser)
                        .view_lock(view)
                        .allow_empty_inline_rename(allow)
                        .show(ui);
                    seen.borrow_mut().extend(out.events);
                });
                fixture.settle();
                PresetBrowser::request_rename(fixture.ctx(), browser, &key);
                fixture.settle().key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).type_text(typed);
                fixture.key(Key::Enter, Modifiers::NONE).settle();
                let names: Vec<String> = events
                    .borrow()
                    .iter()
                    .filter_map(|event| match event {
                        PresetEvent::Rename { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                let expected = if key == ALPHA && typed == "  Renamed  " {
                    vec!["Renamed".to_owned()]
                } else if key == ALPHA && allow && typed.is_empty() {
                    vec![String::new()]
                } else {
                    Vec::new()
                };
                assert_eq!(names, expected, "view={view:?}, allow={allow}, group={}, typed={typed:?}", key == GROUP);
            }
        }
    }
}

/// What a browser over one preset shows when `query` matches nothing, with `no_match` set when given.
fn no_match_text(no_match: Option<&'static str>) -> bool {
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0)]));
    let mut state = PresetState::<u32>::new();
    state.filter = String::from("zzz");
    let mut fixture = Fixture::new(move |ui| {
        let mut browser = PresetBrowser::new("Templates", Bind::bound(&mut state), &rows).view_lock(PresetView::List);
        if let Some(text) = no_match {
            browser = browser.no_match(text);
        }
        let _ = browser.show(ui);
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    let wanted = no_match.unwrap_or("No presets match");
    fixture.texts().iter().any(|run| run.text == wanted)
}

/// A search that matches nothing names what the browser holds when the host says (`no_match`: "No templates match."),
/// else the default words.
#[trial]
fn a_search_that_matches_nothing_shows_the_hosts_words() {
    assert!(no_match_text(None), "the default words show");
    assert!(no_match_text(Some("No templates match.")), "the host's words show");
}

/// With `delete_keys(false)` Delete and Backspace on the selected preset report nothing, in both views: the keys are
/// the app's, as in a panel whose presets are deleted only through its menu and buttons.
#[trial]
fn delete_keys_off_leaves_delete_and_backspace_to_the_app() {
    for view in [PresetView::List, PresetView::Grid] {
        for key in [Key::Delete, Key::Backspace] {
            let events = Rc::new(RefCell::new(Vec::new()));
            let seen = events.clone();
            let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(2, "Beta", 0)]));
            let mut state = PresetState::<u32>::new();
            let mut fixture = Fixture::new(move |ui| {
                ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                    let out = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(view).delete_keys(false).show(ui);
                    seen.borrow_mut().extend(out.events);
                });
            });
            fixture.room(vec2(480.0, 320.0)).settle();
            let row = fixture.by_label("Beta").expect("the browser shows Beta");
            fixture.click(&row);
            fixture.idle(2);
            events.borrow_mut().clear();
            fixture.key(key, Modifiers::NONE);
            fixture.idle(2);
            let deletes = events.borrow().iter().filter(|event| matches!(event, PresetEvent::Delete(_))).count();
            assert_eq!(deletes, 0, "{key:?} in {view:?} deletes nothing");
        }
    }
}

/// The list of a group holding Alpha, with `label_double_click_rename` as given; the events it reported.
fn label_rig(on: bool) -> (Fixture, Rc<RefCell<Vec<PresetEvent<u32>>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1)]));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let out =
                PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(PresetView::List).label_double_click_rename(on).show(ui);
            seen.borrow_mut().extend(out.events);
        });
    });
    fixture.room(vec2(480.0, 320.0)).record_paint().settle();
    (fixture, events)
}

/// A double click on the name of a preset or a group opens its rename field: Enter reports the typed name, Escape
/// reports nothing, and neither applies the preset nor closes the group. Off, the double click applies as before.
#[trial]
fn a_double_click_on_a_name_renames_it_in_place_when_opted_in() {
    for (key, name) in [(ALPHA, "Alpha"), (GROUP, "Group")] {
        for commit in [true, false] {
            let (mut fixture, events) = label_rig(true);
            let at = painted(&fixture, name).center();
            fixture.click_at(at).click_at(at).settle();
            fixture.type_text("Renamed").key(if commit { Key::Enter } else { Key::Escape }, Modifiers::NONE).settle();
            let events = events.borrow();
            let renames: Vec<_> = events.iter().filter(|event| matches!(event, PresetEvent::Rename { .. })).cloned().collect();
            let expected = if commit { vec![PresetEvent::rename(key, "Renamed")] } else { Vec::new() };
            assert_eq!(renames, expected, "{name}, commit={commit}: {events:?}");
            assert!(
                !events.iter().any(|event| matches!(event, PresetEvent::Activate { .. } | PresetEvent::Open(_))),
                "{name}: the double click neither applies nor toggles: {events:?}"
            );
        }
    }
    let (mut fixture, events) = label_rig(false);
    let at = painted(&fixture, "Alpha").center();
    fixture.click_at(at).click_at(at).settle();
    let activated = events.borrow().iter().any(|event| matches!(event, PresetEvent::Activate { key: ALPHA, .. }));
    assert!(activated, "off, the double click applies: {:?}", events.borrow());
    fixture.type_text("Renamed").key(Key::Enter, Modifiers::NONE).settle();
    let events = events.borrow();
    assert!(!events.iter().any(|event| matches!(event, PresetEvent::Rename { .. })), "off, it renames nothing: {events:?}");
}

/// A double click on a preset's row away from its name (in the row's indent) applies it with the option on as without
/// it, and opens no rename.
#[trial]
fn a_double_click_beside_the_name_applies_the_preset() {
    for on in [false, true] {
        let (mut fixture, events) = label_rig(on);
        let row = fixture.by_label("Alpha").expect("the row is shown").rect;
        let name = painted(&fixture, "Alpha");
        let at = pos2(row.left() + 6.0, row.center().y);
        assert!(!name.contains(at) && row.contains(at), "the point lies on the row beside the name");
        fixture.click_at(at).click_at(at).settle();
        let activated = events.borrow().iter().any(|event| matches!(event, PresetEvent::Activate { key: ALPHA, .. }));
        assert!(activated, "on={on}: the double click applies: {:?}", events.borrow());
        fixture.type_text("Renamed").key(Key::Enter, Modifiers::NONE).settle();
        let events = events.borrow();
        assert!(!events.iter().any(|event| matches!(event, PresetEvent::Rename { .. })), "on={on}: {events:?}");
    }
}

/// A double click on a row in the blank space after a short name applies the preset (opens the group) and opens no
/// rename: the name's own width decides what is on the label, not the room the row reserves for text.
#[trial]
fn a_double_click_right_of_a_short_name_applies_the_preset() {
    for (key, name) in [(ALPHA, "Alpha"), (GROUP, "Group")] {
        let (mut fixture, events) = label_rig(true);
        let row = fixture.by_label(name).expect("the row is shown").rect;
        let text = painted(&fixture, name);
        let at = pos2(text.right() + 12.0, row.center().y);
        assert!(!text.contains(at) && row.contains(at), "{name}: the point lies on the row, right of the name");
        fixture.click_at(at).click_at(at).settle();
        let applied = events.borrow().iter().any(|event| match event {
            PresetEvent::Activate { key: seen, .. } => *seen == key,
            PresetEvent::Open(change) => change.key == key,
            _ => false,
        });
        assert!(applied, "{name}: the double click applies: {:?}", events.borrow());
        fixture.type_text("Renamed").key(Key::Enter, Modifiers::NONE).settle();
        let events = events.borrow();
        assert!(!events.iter().any(|event| matches!(event, PresetEvent::Rename { .. })), "{name}: no rename: {events:?}");
    }
}

/// In the grid a double click on a group's header renames the group when opted in, and Enter reports the typed name.
#[trial]
fn a_double_click_on_a_grid_group_header_renames_the_group_when_opted_in() {
    for on in [true, false] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1)]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let out =
                    PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(PresetView::Grid).label_double_click_rename(on).show(ui);
                seen.borrow_mut().extend(out.events);
            });
        });
        fixture.room(vec2(480.0, 320.0)).record_paint().settle();
        let at = painted(&fixture, "Group").center();
        fixture.click_at(at).click_at(at).settle();
        fixture.type_text("Renamed").key(Key::Enter, Modifiers::NONE).settle();
        let renames: Vec<_> = events.borrow().iter().filter(|event| matches!(event, PresetEvent::Rename { .. })).cloned().collect();
        let expected = if on { vec![PresetEvent::rename(GROUP, "Renamed")] } else { Vec::new() };
        assert_eq!(renames, expected, "on={on}");
    }
}

/// A group the source may not rename opens no rename field in the grid on a double click on its header.
#[trial]
fn a_grid_group_the_source_may_not_rename_opens_no_field() {
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| vec![PresetRow::group(GROUP, "Group", 0), PresetRow::item(ALPHA, "Alpha", 1)]).can_rename(|_, key| *key != GROUP),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let _ =
                PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows).view_lock(PresetView::Grid).label_double_click_rename(true).show(ui);
        });
    });
    fixture.room(vec2(480.0, 320.0)).record_paint().settle();
    let at = painted(&fixture, "Group").center();
    fixture.click_at(at).click_at(at).settle();
    let fields = fixture.by_role(craft_ui::contract::Role::TEXT_INPUT).len();
    assert_eq!(fields, 0, "no rename field opens");
}

/// With `row_menu_needs_row`, a secondary click below the last row opens no row menu even while a preset is selected,
/// and the selection stays; a secondary click on the row still opens its menu. Without it the empty area opens the
/// selected preset's menu, as before.
#[trial]
fn a_secondary_click_on_the_empty_area_opens_the_lead_menu_only_without_row_menu_needs_row() {
    use craft_ui::contract::Role;
    for needs_row in [false, true] {
        let selection = Rc::new(RefCell::new(Selection::single(ALPHA)));
        let held = selection.clone();
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0)]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let mut chosen = held.borrow().clone();
                let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                    .view_lock(PresetView::List)
                    .selection(Bind::bound(&mut chosen))
                    .row_menu_needs_row(needs_row)
                    .show(ui);
                *held.borrow_mut() = chosen;
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let alpha = fixture.by_label("Alpha").expect("the preset").rect;
        let below = pos2(alpha.center().x, alpha.bottom() + 60.0);
        assert!(BROWSER.contains(below), "the point below the row is inside the browser");
        let secondary_click = |fixture: &mut Fixture, at: Pos2| {
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
            fixture.frame(vec![Event::PointerMoved(at)]);
            fixture.frame(vec![button(true)]);
            fixture.frame(vec![button(false)]);
            fixture.idle(2);
        };
        secondary_click(&mut fixture, below);
        let menu_items = |fixture: &Fixture| fixture.by_role(Role::MENU_ITEM).len();
        assert_eq!(menu_items(&fixture) > 0, !needs_row, "the empty area opens a row menu only without row_menu_needs_row ({needs_row})");
        assert_eq!(selection.borrow().items, [ALPHA], "the selection stays ({needs_row})");

        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.idle(2);
        secondary_click(&mut fixture, alpha.center());
        assert!(menu_items(&fixture) > 0, "a secondary click on the row opens its menu ({needs_row})");
    }
}

/// A secondary click on a row whose menu does not open, since the host gives no item for it, leaves no target behind:
/// with `row_menu_needs_row`, a secondary click on the empty area opens no menu once the host has an item for that row.
#[trial]
fn a_row_whose_menu_did_not_open_is_no_target_for_the_empty_area() {
    use craft_ui::contract::{Entry, Role};
    use craft_ui::patterns::presets::PresetRowMenu;
    let has_item = Rc::new(Cell::new(false));
    let given = has_item.clone();
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
            let item = given.get();
            let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .row_menu(PresetRowMenu::Host)
                .row_menu_needs_row(true)
                .row_items(move |_: &u32| {
                    let mut entries = vec![Entry::heading("Section")];
                    entries.extend(item.then(|| Entry::new(String::from("options"), "Options…")));
                    entries
                })
                .show(ui);
        });
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let alpha = fixture.by_label("Alpha").expect("the preset").rect;
    let below = pos2(alpha.center().x, alpha.bottom() + 60.0);
    let mut secondary_click = |at: Pos2| {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        fixture.frame(vec![Event::PointerMoved(at)]).frame(vec![button(true)]).frame(vec![button(false)]).idle(2);
        fixture.by_role(Role::MENU_ITEM).len()
    };
    assert_eq!(secondary_click(alpha.center()), 0, "the host has no item for the row, so no menu opens");
    has_item.set(true);
    assert_eq!(secondary_click(below), 0, "the empty area opens no menu for the row clicked before");
    assert_eq!(secondary_click(alpha.center()), 1, "the row itself opens its menu");
}

/// With `secondary_picks`, a secondary click picks the preset once, whether or not it is the selected one, in both
/// views, and the context-menu key picks nothing. Without it a secondary click is no pick.
#[trial]
fn a_secondary_click_picks_only_with_secondary_picks() {
    use craft_ui::patterns::presets::PresetRowMenu;
    const BETA: u32 = 77;
    for (picks, view) in [(true, PresetView::Grid), (true, PresetView::List), (false, PresetView::Grid), (false, PresetView::List)] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(BETA, "Beta", 0)]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let out = PresetBrowser::new("Tips", Bind::bound(&mut state), &rows)
                    .view_lock(view)
                    .selection(Bind::given(Selection::single(ALPHA)))
                    .row_menu(PresetRowMenu::Off)
                    .secondary_picks(picks)
                    .show(ui);
                seen.borrow_mut().extend(out.events);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let picked = |events: &RefCell<Vec<PresetEvent<u32>>>| -> Vec<u32> {
            events.borrow_mut().drain(..).filter_map(|event| if let PresetEvent::Select { key, .. } = event { Some(key) } else { None }).collect()
        };
        for (key, name) in [(BETA, "Beta"), (ALPHA, "Alpha")] {
            let at = fixture.by_label(name).expect("the preset").rect.center();
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
            fixture.frame(vec![Event::PointerMoved(at)]);
            fixture.frame(vec![button(true)]);
            fixture.frame(vec![button(false)]);
            fixture.idle(2);
            let expected = if picks { vec![key] } else { Vec::new() };
            assert_eq!(picked(&events), expected, "{name}, {view:?}, secondary_picks({picks})");
        }
        fixture.key(Key::F10, Modifiers::SHIFT);
        fixture.idle(2);
        assert!(picked(&events).is_empty(), "the context-menu key, {view:?}");
    }

    // Under `Multi` with two presets selected, a secondary click on one of them narrows the selection to it, as a
    // plain click does, and then picks it.
    for view in [PresetView::Grid, PresetView::List] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0), PresetRow::item(BETA, "Beta", 0)]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let out = PresetBrowser::new("Tips", Bind::bound(&mut state), &rows)
                    .view_lock(view)
                    .select(SelectMode::Multi)
                    .selection(Bind::given(Selection::new(vec![ALPHA, BETA], Some(BETA), Some(ALPHA))))
                    .row_menu(PresetRowMenu::Off)
                    .secondary_picks(true)
                    .show(ui);
                seen.borrow_mut().extend(out.events);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        events.borrow_mut().clear();
        let at = fixture.by_label("Beta").expect("the preset").rect.center();
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        fixture.frame(vec![Event::PointerMoved(at)]);
        fixture.frame(vec![button(true)]);
        fixture.frame(vec![button(false)]);
        fixture.idle(2);
        let seen: Vec<String> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                PresetEvent::Selection(SelectionChange::Set(keys)) => Some(format!("set {keys:?}")),
                PresetEvent::Select { key, .. } => Some(format!("select {key}")),
                _ => None,
            })
            .collect();
        assert_eq!(seen, [format!("set {:?}", vec![BETA]), format!("select {BETA}")], "Multi, {view:?}");
    }
}

/// With `secondary_picks`, a secondary click on a row's mark picks nothing, and neither does one on a row of a browser
/// that selects nothing.
#[trial]
fn a_secondary_click_on_a_mark_or_without_selection_picks_nothing() {
    use craft_behavior::IconId;
    use craft_ui::patterns::presets::{PresetMark, PresetRowMenu};
    for (select, on_mark) in [(SelectMode::Single, true), (SelectMode::Single, false), (SelectMode::None, false)] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0).mark(false).automation_key("k")]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            let out = PresetBrowser::new("Tips", Bind::bound(&mut state), &rows)
                .view_lock(PresetView::List)
                .select(select)
                .mark(PresetMark::new(IconId::new("star_filled"), IconId::new("star"), "Favourite {row}"))
                .row_menu(PresetRowMenu::Off)
                .secondary_picks(true)
                .show(ui);
            seen.borrow_mut().extend(out.events);
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        let tree = fixture.tree();
        let mark = tree.bounds_of(tree.find_key("k.mark")[0]).expect("the mark has bounds").center();
        let at = if on_mark { mark } else { fixture.by_label("Alpha").expect("the preset").rect.center() };
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        fixture.frame(vec![Event::PointerMoved(at)]);
        fixture.frame(vec![button(true)]);
        fixture.frame(vec![button(false)]);
        fixture.idle(2);
        let picked = events.borrow().iter().any(|event| matches!(event, PresetEvent::Select { .. }));
        assert_eq!(picked, select == SelectMode::Single && !on_mark, "{select:?}, on the mark: {on_mark}");
    }
}

/// With `secondary_picks`, a secondary press and release on different columns or presets, within click slop, is no pick.
#[trial]
fn a_secondary_click_picks_nothing_after_a_drift_onto_another_column_or_row() {
    use craft_behavior::IconId;
    use craft_ui::patterns::presets::{PresetMark, PresetRowMenu};
    const BETA: u32 = 77;
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| vec![PresetRow::item(ALPHA, "Alpha", 0).mark(false).automation_key("k"), PresetRow::item(BETA, "Beta", 0)]),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let out = PresetBrowser::new("Tips", Bind::bound(&mut state), &rows)
            .view_lock(PresetView::List)
            .mark(PresetMark::new(IconId::new("star_filled"), IconId::new("star"), "Favourite {row}"))
            .row_menu(PresetRowMenu::Off)
            .secondary_picks(true)
            .show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(vec2(480.0, 320.0)).settle();
    let drift = |fixture: &mut Fixture, from: Pos2, to: Pos2| -> Vec<u32> {
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        events.borrow_mut().clear();
        fixture.frame(vec![Event::PointerMoved(from)]);
        fixture.frame(vec![button(from, true)]);
        fixture.frame(vec![Event::PointerMoved(to)]);
        fixture.frame(vec![button(to, false)]);
        fixture.idle(2);
        events.borrow_mut().drain(..).filter_map(|event| if let PresetEvent::Select { key, .. } = event { Some(key) } else { None }).collect()
    };
    let tree = fixture.tree();
    let mark = tree.bounds_of(tree.find_key("k.mark")[0]).expect("the mark has bounds").center();
    let alpha = fixture.by_label("Alpha").expect("the preset").rect.center();
    let beta = fixture.by_label("Beta").expect("the preset").rect.center();
    // From the mark to its row's name, and from one preset to the next.
    for (from, to, step, reached, left) in [
        (mark, alpha, vec2((alpha.x - mark.x).signum(), 0.0), ALPHA, vec![]),
        (alpha, beta, vec2(0.0, (beta.y - alpha.y).signum()), BETA, vec![ALPHA]),
    ] {
        // The last point before the edge: a click one point further picks `reached`.
        let mut edge = from;
        while drift(&mut fixture, edge + step, edge + step) != [reached] {
            edge += step;
            assert!((edge - from).length() < (to - from).length(), "no edge before {reached}");
        }
        assert!(drift(&mut fixture, edge, edge + step).is_empty(), "a drift onto {reached}");
        // Pressed and released before the edge, with the pointer ending the pass of the release on `reached`: the click
        // is on what the button went up over, the mark, which picks nothing, or the preset before the edge.
        let button = |pressed| Event::PointerButton { pos: edge, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        events.borrow_mut().clear();
        fixture.frame(vec![Event::PointerMoved(edge)]);
        fixture.frame(vec![button(true)]);
        fixture.frame(vec![button(false), Event::PointerMoved(edge + step)]);
        fixture.idle(2);
        let picked: Vec<u32> =
            events.borrow_mut().drain(..).filter_map(|event| if let PresetEvent::Select { key, .. } = event { Some(key) } else { None }).collect();
        assert_eq!(picked, left, "a click before {reached} that the pointer carries onto it in the pass of its release");
    }
}

/// Another `lead_version`, with the selection cleared, leaves the list with no lead where it is scrolled, in both views.
#[trial]
fn another_lead_version_starts_the_lead_over_and_keeps_the_scroll() {
    for view in [PresetView::List, PresetView::Grid] {
        let browser = Id::unique("lead version");
        let (selection, version) = (Rc::new(RefCell::new(Selection::single(1))), Rc::new(Cell::new(0)));
        let (held, given) = (selection.clone(), version.clone());
        let rows = PresetSource::new((), PresetFns::new(|_, _| (1..=200).map(|key| PresetRow::item(key, format!("Preset {key}"), 0)).collect()));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(BROWSER), |ui| {
                let _ = PresetBrowser::new("Patterns", Bind::bound(&mut state), &rows)
                    .browser_id(browser)
                    .view_lock(view)
                    .selection(Bind::given(held.borrow().clone()))
                    .lead_version(given.get())
                    .show(ui);
            });
        });
        fixture.room(vec2(480.0, 320.0)).settle();
        click_preset(&mut fixture, 1, Modifiers::NONE);
        fixture.key(Key::End, Modifiers::NONE);
        fixture.idle(30);
        let lead = |fixture: &Fixture| craft_ui::contract::lead_position(fixture.ctx(), PresetBrowser::<u32>::list_id(browser));
        let place = |fixture: &Fixture| fixture.by_label("Preset 200").map(|row| row.rect);
        assert_eq!(lead(&fixture), Some(199), "{view:?}: the keys reach the last preset");
        let (before, focused) = (place(&fixture), fixture.focused());
        assert!(before.is_some_and(|row| BROWSER.contains_rect(row)), "{view:?}: the list is scrolled to its end: {before:?}");

        *selection.borrow_mut() = Selection::default();
        version.set(1);
        fixture.frame(Vec::new()).settle();
        assert_eq!(lead(&fixture), None, "{view:?}: no row is the lead");
        assert_eq!(place(&fixture), before, "{view:?}: the list stays where it was");
        assert_eq!(fixture.focused(), focused, "{view:?}: the key focus stays");
    }
}
