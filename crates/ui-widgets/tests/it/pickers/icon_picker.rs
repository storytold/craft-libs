//! The icon picker's filter row: a category shows only its group's tiles, All shows every group, the search narrows
//! inside the category, and the category outlives a pass.

use craft_behavior::IconId;
use craft_ui::contract::{Bind, ContainerProps, Props as _, Scroll, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::pickers::{IconPicker, IconPickerGroup, IconPickerGroups, IconPickerItem, IconPickerSearch};
use craft_ui::primitives::IconSpec;
use craft_ui::testing::{Fixture, Room, trial};
use craft_ui_test_kit::body::Slab;

fn groups() -> Vec<IconPickerGroup<u8>> {
    vec![
        IconPickerGroup::new("Selection", vec![IconPickerItem::new(1, "Move"), IconPickerItem::new(2, "Marquee")]),
        IconPickerGroup::new("Drawing", vec![IconPickerItem::new(3, "Brush"), IconPickerItem::new(4, "Eraser")]),
    ]
}

fn shows(fixture: &Fixture, name: &str) -> bool {
    fixture.by_label(name).is_some()
}

#[trial]
fn the_category_row_filters_the_grid_and_search_stays_inside_it() {
    let mut fixture = Fixture::new(|ui| {
        let groups = groups();
        let mut value = None;
        IconPicker::new("Tool", Bind::bound(&mut value), &groups).group_display(IconPickerGroups::Filter).empty("Nothing here").show(ui);
    });
    fixture.in_room(Room::Dialog).settle();
    assert!(shows(&fixture, "Move") && shows(&fixture, "Brush"), "All shows every group");

    let drawing = fixture.by_label("Drawing").expect("the category's tab");
    fixture.click(&drawing).settle();
    assert!(shows(&fixture, "Brush") && shows(&fixture, "Eraser"), "the chosen category's tiles show");
    assert!(!shows(&fixture, "Move"), "another category's tiles are hidden");
    fixture.idle(2);
    assert!(!shows(&fixture, "Move"), "the category survives a pass");

    let search = fixture.by_label("Search icons").expect("the search field");
    fixture.click(&search).type_text("era").settle();
    assert!(shows(&fixture, "Eraser") && !shows(&fixture, "Brush"), "the search narrows inside the category");

    fixture.type_text("zzz").settle();
    assert!(fixture.texts().iter().any(|painted| painted.text == "Nothing here"), "no match shows the empty text");

    let all = fixture.by_label("All").expect("the All tab");
    fixture.click(&all).settle();
    assert!(!shows(&fixture, "Move"), "the search still applies under All");
}

fn icon_groups() -> Vec<IconPickerGroup<u8>> {
    let item = |key: u8, name: &str| IconPickerItem::new(key, name).icon(IconSpec::svg(IconId::new("settings")));
    vec![
        IconPickerGroup::new("Selection", vec![item(1, "Move"), item(2, "Marquee")]),
        IconPickerGroup::new("Drawing", vec![item(3, "Brush"), item(4, "Eraser")]),
    ]
}

/// A picker in a room, with or without large previews.
fn picker_fixture(large: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let groups = icon_groups();
        let mut value = None;
        let picker = IconPicker::new("Tool", Bind::bound(&mut value), &groups).group_display(IconPickerGroups::Filter).columns(2);
        if large { picker.large_previews() } else { picker }.show(ui);
    });
    fixture.in_room(Room::Dialog).settle();
    fixture
}

#[trial]
fn large_previews_make_the_cells_larger() {
    let side = |large: bool| {
        let fixture = picker_fixture(large);
        fixture.by_label("Move").expect("the first tile").rect.width()
    };
    assert!(side(true) > side(false), "a large preview fills a larger cell");
}

/// A wide face must survive both the tile's measurement and the grid's cell fitting without being elided or
/// becoming a tall square. The default keeps the compact cells used by symbol pickers.
#[trial]
fn wide_glyph_cells_fit_the_text_without_growing_into_squares() {
    use craft_ui::tile_grid::GlyphLayout;
    use egui::Vec2;

    const GLYPH: &str = "1. 2. 3.";
    let shown = |layout| {
        let mut fixture = Fixture::new(move |ui| {
            let groups = [IconPickerGroup::new(
                "",
                vec![
                    IconPickerItem::new(1u8, "Sequence").glyph(GLYPH).glyph_layout(layout),
                    IconPickerItem::new(2u8, "Alternative").glyph("a. b. c.").glyph_layout(layout),
                ],
            )];
            IconPicker::new("Sequences", Bind::given(Some(1)), &groups).search(craft_ui::pickers::IconPickerSearch::None).show(ui);
        });
        fixture.room(Vec2::new(600.0, 400.0)).settle();
        fixture
    };
    let square = shown(GlyphLayout::Square);
    let wide = shown(GlyphLayout::Wide);
    let cell = wide.by_label("Sequence").expect("the wide tile is accessible").rect;
    let compact = square.by_label("Sequence").expect("the default tile is accessible").rect;
    assert!(cell.width() > compact.width(), "the wide face gets more room than a square glyph");
    assert!(cell.width() > cell.height(), "the grid preserves the wide face's measured shape");
    assert!((cell.height() - compact.height()).abs() < 0.5, "widening does not make the row taller");
    let text = wide.texts().iter().find(|painted| painted.text == GLYPH).expect("the glyph is painted");
    assert!(!text.elided, "the full sequence fits");
    assert!(cell.contains_rect(text.rect), "the glyph stays inside its cell");
    let next = wide.by_label("Alternative").expect("the adjacent tile is accessible").rect;
    assert!(cell.intersect(next).area() <= 0.0, "neighbouring cells do not overlap");
}

/// A picker shown in a body that scrolls along its rows takes its natural height, so the body scrolls it whole: a
/// picker that kept its own scroll there would share the body's (the collection rule 16.3, asserted in debug builds).
#[trial]
fn a_natural_height_picker_shows_whole_in_a_scrolling_body() {
    let mut fixture = Fixture::new(|ui| {
        let groups = groups();
        let mut value = None;
        Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("dialog body").show(ui, |ui, _| {
            IconPicker::new("Tool", Bind::bound(&mut value), &groups).natural_height(true).show(ui);
        });
    });
    fixture.in_room(Room::Dialog).settle();
    assert!(shows(&fixture, "Move") && shows(&fixture, "Eraser"), "every group's cells show in the scrolling body");
}

/// DeckCraft's Bullets: a picker that takes its width from its content asks for the columns it names, so its cells
/// share a row where it would otherwise stand them one per row.
#[trial]
fn a_content_sized_picker_asks_for_its_columns() {
    let rows = |columns: usize| {
        let mut fixture = Fixture::new(move |ui| {
            let groups = [IconPickerGroup::new("", (1..=4u8).map(|key| IconPickerItem::new(key, format!("Cell {key}"))).collect())];
            let mut value = None;
            Row::new().show(ui, |ui, _| {
                IconPicker::new("Bullets", Bind::bound(&mut value), &groups).search(IconPickerSearch::None).columns(columns).show(ui);
            });
        });
        fixture.in_room(Room::Dialog).settle();
        let top = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name}")).rect.center().y;
        (top("Cell 1"), top("Cell 3"), top("Cell 4"))
    };
    let (first, third, fourth) = rows(3);
    assert!((third - first).abs() < 1.0, "three columns hold the third cell on the first row");
    assert!(fourth > first + 1.0, "the fourth cell starts the next row");
    let (first, third, _) = rows(0);
    assert!(third > first + 1.0, "without columns the content-sized picker is one cell wide");
}

/// A keyword search that leaves one wide cell should not reserve the other columns at that width.
#[trial]
fn a_content_sized_picker_can_drop_empty_columns_after_a_search() {
    use craft_ui::tile_grid::GlyphLayout;

    let width = |query: &'static str| {
        let mut fixture = Fixture::new(move |ui| {
            let name = "Wide instrument name";
            let groups = [IconPickerGroup::new(
                "",
                vec![
                    IconPickerItem::new(1u8, name).glyph(name).glyph_layout(GlyphLayout::Wide).keywords(vec!["Maker".into()]),
                    IconPickerItem::new(2u8, "Pad").glyph("Pad").glyph_layout(GlyphLayout::Wide),
                    IconPickerItem::new(3u8, "Bass").glyph("Bass").glyph_layout(GlyphLayout::Wide),
                ],
            )];
            Row::new().show(ui, |ui, _| {
                IconPicker::new("Plugins", Bind::given(None), &groups)
                    .search(IconPickerSearch::None)
                    .query(Bind::given(query.to_owned()))
                    .columns(3)
                    .fit_columns()
                    .show(ui);
            });
        });
        fixture.in_room(Room::Dialog).settle();
        let cell = fixture.by_label("Wide instrument name").expect("the vendor's tile remains").rect;
        let grid = fixture.by_label("Plugins").expect("the picker grid").rect;
        assert!(grid.contains_rect(cell));
        grid.width()
    };
    assert!(width("Maker") < width(""));
}

/// Escape with a query typed in the search field of a picker in a popover: the default field clears the query and the
/// popover stays; a field that keeps its query hands the same Escape on, and the popover closes.
#[trial]
fn a_picker_that_keeps_its_query_closes_its_popover_on_one_escape() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::pickers::IconPickerSearch;
    use craft_ui::popover::Popover;
    use craft_ui::testing::contract::clicked;
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    use std::rc::Rc;
    let open_after_escape = |search: IconPickerSearch| {
        let open = Rc::new(Cell::new(false));
        let shown = open.clone();
        let mut fixture = Fixture::new(move |ui| {
            let groups = groups();
            let opener = Button::new("Choose an icon").show(ui);
            let mut is_open = shown.get();
            if clicked(&opener) {
                is_open = !is_open;
            }
            Popover::new("Icons", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
                IconPicker::new("Tool", Bind::given(None), &groups).search(search).max_rows(4).show(ui);
            });
            shown.set(is_open);
        });
        fixture.settle();
        let button = fixture.by_label("Choose an icon").expect("the opener");
        fixture.click(&button).idle(4);
        let field = fixture.by_label("Search icons").expect("the search field");
        fixture.click(&field).type_text("bru").idle(2);
        assert!(open.get() && shows(&fixture, "Brush") && !shows(&fixture, "Move"), "the query filters the open popover");
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.idle(6);
        open.get()
    };
    assert!(open_after_escape(IconPickerSearch::Field), "the default field takes the Escape to clear its query");
    assert!(!open_after_escape(IconPickerSearch::KeepsQuery), "one Escape closes the popover over a kept query");
}

/// The rects of a capped picker's popover and grid before and after a search that leaves one cell, for `display`.
fn popover_before_and_after_search(display: IconPickerGroups) -> (Fixture, [egui::Rect; 4]) {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Show as _, Trigger};
    use craft_ui::pickers::IconPickerSearch;
    use craft_ui::popover::Popover;
    let mut fixture = Fixture::new(move |ui| {
        let groups = [
            IconPickerGroup::new("Shapes", (0..40u8).map(|at| IconPickerItem::new(at, format!("Shape {at}"))).collect()),
            IconPickerGroup::new("Drawing", vec![IconPickerItem::new(100, "Brush")]),
        ];
        let opener = Button::new("Choose an icon").show(ui);
        Popover::new("Icons", Bind::kept()).overlay(|overlay| overlay.opened_by(&opener, Trigger::Click)).show(ui, |ui, _| {
            IconPicker::new("Tool", Bind::given(None), &groups).group_display(display).search(IconPickerSearch::KeepsQuery).max_rows(4).show(ui);
        });
    });
    fixture.settle();
    let button = fixture.by_label("Choose an icon").expect("the opener");
    fixture.click(&button).idle(4);
    let rects = |fixture: &Fixture| {
        let popover = fixture.by_label("Icons").expect("the open popover").rect;
        let grid = fixture.by_label("Tool").expect("the grid").rect;
        (popover, grid)
    };
    let (popover, grid) = rects(&fixture);
    assert!(fixture.texts().iter().any(|painted| painted.text == "Search icons"), "the empty search field shows its hint");
    let field = fixture.by_label("Search icons").expect("the search field");
    fixture.click(&field).type_text("bru").settle();
    assert!(shows(&fixture, "Brush") && !shows(&fixture, "Shape 0"), "the query leaves one cell");
    let (searched_popover, searched_grid) = rects(&fixture);
    let brush = fixture.by_label("Brush").expect("the matching cell").rect;
    assert!(searched_grid.bottom() - brush.bottom() < brush.height() / 2.0, "the grid {searched_grid:?} ends at its last row {brush:?}");
    (fixture, [popover, grid, searched_popover, searched_grid])
}

/// A capped picker whose search leaves fewer rows than its cap is as tall as those rows, and its popover shrinks with
/// it: no blank room under a short result.
#[trial]
fn a_capped_picker_shrinks_its_popover_to_a_short_search_result() {
    let (_, [popover, grid, searched_popover, searched_grid]) = popover_before_and_after_search(IconPickerGroups::Headings);
    assert!(searched_grid.height() < grid.height(), "the grid {searched_grid:?} is shorter than its capped rows {grid:?}");
    assert!(searched_popover.height() < popover.height(), "the popover {searched_popover:?} shrinks from {popover:?}");
    let room_under = (searched_popover.bottom() - searched_grid.bottom()) - (popover.bottom() - grid.bottom());
    assert!(room_under.abs() <= 1.0, "the room under the grid stays the popover's padding: {room_under}");
}

/// Groups shown as headings drop them while a search is typed when the picker asks for a flat result, and keep them
/// otherwise.
#[trial]
fn a_flat_while_searching_picker_lists_its_matches_without_headings() {
    let (headed, _) = popover_before_and_after_search(IconPickerGroups::Headings);
    assert!(shows(&headed, "Drawing"), "headings stay over the matches by default");
    let (flat, _) = popover_before_and_after_search(IconPickerGroups::FlatWhileSearching);
    assert!(!shows(&flat, "Drawing"), "the matches show as one list without their group's heading");
}

/// A picker whose search is bound to the host's string: what the host sets filters the cells, what is typed writes
/// back to the host, and one Escape still closes the popover the picker is in.
#[trial]
fn a_bound_query_filters_the_cells_and_the_hosts_string_follows_the_typing() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::popover::Popover;
    use craft_ui::testing::contract::clicked;
    use egui::{Key, Modifiers};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    let open = Rc::new(Cell::new(false));
    // The host sets its string before the picker first shows.
    let host = Rc::new(RefCell::new("br".to_owned()));
    let (shown, query) = (open.clone(), host.clone());
    let mut fixture = Fixture::new(move |ui| {
        let groups = groups();
        let opener = Button::new("Choose an icon").show(ui);
        let mut is_open = shown.get();
        if clicked(&opener) {
            is_open = !is_open;
        }
        let mut text = query.borrow_mut();
        Popover::new("Icons", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
            IconPicker::new("Tool", Bind::given(None), &groups).search(IconPickerSearch::KeepsQuery).query(Bind::bound(&mut *text)).show(ui);
        });
        shown.set(is_open);
    });
    fixture.settle();
    let button = fixture.by_label("Choose an icon").expect("the opener");
    fixture.click(&button).idle(4);
    assert!(shows(&fixture, "Brush") && !shows(&fixture, "Move"), "the string the host set filters the cells");

    // Whether the click keeps the host's text or selects it, what is typed ends the host's string.
    let field = fixture.by_label("Search icons").expect("the search field");
    fixture.click(&field).type_text("ush").settle();
    let typed = host.borrow().clone();
    assert!(typed.ends_with("ush"), "the typing writes the host's string: {typed:?}");
    assert!(shows(&fixture, "Brush") && !shows(&fixture, "Eraser") && !shows(&fixture, "Move"), "the typed string filters the cells");

    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(6);
    assert!(!open.get(), "one Escape closes the popover over the bound query");
    assert_eq!(*host.borrow(), typed, "the Escape leaves the host's string as it was");
}

/// A collection's empty line is keyed `<collection key>.empty`, so a host finds it whatever the empty text says; an
/// unkeyed picker still shows its empty line.
#[trial]
fn an_empty_keyed_picker_names_its_empty_line_by_its_key() {
    let shown = |key: Option<&'static str>| {
        let mut fixture = Fixture::new(move |ui| {
            let groups = groups();
            let picker = IconPicker::new("Tool", Bind::given(None), &groups)
                .search(IconPickerSearch::None)
                .query(Bind::given("zzz".to_owned()))
                .empty("Nothing here");
            let picker = match key {
                Some(key) => picker.automation_key(key),
                None => picker,
            };
            picker.show(ui);
        });
        fixture.in_room(Room::Dialog).settle();
        fixture
    };
    let keyed = shown(Some("picker"));
    assert!(!shows(&keyed, "Move") && !shows(&keyed, "Brush"), "the host's query matches nothing");
    let lines = keyed.tree().find_key("picker.empty");
    assert_eq!(lines.len(), 1, "the keyed picker's empty line is found by its part key");
    assert_eq!(keyed.tree().name_of(lines[0]), Some("Nothing here"), "the keyed node is the empty line");

    let unkeyed = shown(None);
    assert!(unkeyed.by_label("Nothing here").is_some(), "an unkeyed picker keeps its empty line");
    assert!(unkeyed.tree().find_key("picker.empty").is_empty(), "no key is made up for an unkeyed picker");
}

/// A lamp before a wide face takes room of its own at the reading start: the face's text starts after it, in either
/// direction, and the cell holds both.
#[trial]
fn a_lamp_tile_keeps_its_lamp_clear_of_its_wide_text() {
    use craft_theme::variant::Tone;
    use craft_ui::runtime::env::Direction;
    use craft_ui::tile_grid::GlyphLayout;
    use egui::Vec2;

    const GLYPH: &str = "1. 2. 3.";
    let check = |direction: Direction| {
        let mut fixture = Fixture::new(move |ui| {
            let groups =
                [IconPickerGroup::new("", vec![IconPickerItem::new(1u8, "Sequence").glyph(GLYPH).glyph_layout(GlyphLayout::Wide).lamp(Tone::Good)])];
            IconPicker::new("Sequences", Bind::given(None), &groups).search(IconPickerSearch::None).show(ui);
        });
        fixture.direction(direction).room(Vec2::new(600.0, 400.0)).settle();
        let cell = fixture.by_label("Sequence").expect("the lamp tile is accessible").rect;
        let text = fixture.texts().iter().find(|painted| painted.text == GLYPH).expect("the glyph is painted").clone();
        assert!(!text.elided && cell.contains_rect(text.rect), "the whole face fits its cell beside the lamp");
        let rtl = direction == Direction::Rtl;
        // The lamp: a mark in the cell smaller than the text's line, wholly on the reading-start side of the text.
        let lamp = fixture.shape_bounds().iter().copied().find(|bounds| {
            let before = if rtl { bounds.left() >= text.rect.right() } else { bounds.right() <= text.rect.left() };
            bounds.width() > 0.0 && bounds.height() > 0.0 && bounds.height() < text.rect.height() && cell.contains_rect(*bounds) && before
        });
        assert!(lamp.is_some(), "the lamp lies before the text at the reading start ({direction:?})");
    };
    check(Direction::Ltr);
    check(Direction::Rtl);
}

/// A long picker with its rows capped keeps its own scroll in a body that scrolls (16.3): it is as tall as its first
/// rows, so the search field above stays in view and the cells past the cap wait in the grid's scroll.
#[trial]
fn a_capped_picker_scrolls_its_own_rows_in_a_scrolling_body() {
    let mut fixture = Fixture::new(|ui| {
        let groups = [IconPickerGroup::new("Shapes", (0..240u8).map(|at| IconPickerItem::new(at, format!("Shape {at}"))).collect())];
        let mut value = None;
        Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("menu body").show(ui, |ui, _| {
            IconPicker::new("Shapes", Bind::bound(&mut value), &groups).max_rows(3).show(ui);
        });
    });
    fixture.in_room(Room::Dialog).settle();
    assert!(fixture.by_label("Search icons").is_some() && shows(&fixture, "Shape 0"), "the search field and the first row show");
    assert!(!shows(&fixture, "Shape 239"), "the cells past the cap are scrolled out of the grid");
}

/// With a query typed, the first match is active, so Enter in the search field picks it without a move into the cells
/// (journey 17: "pluck", then Enter).
#[trial]
fn enter_after_a_query_picks_the_first_match() {
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    use std::rc::Rc;
    let picked = Rc::new(Cell::new(None));
    let held = picked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let groups = groups();
        let mut value = held.get();
        IconPicker::new("Tool", Bind::bound(&mut value), &groups).show(ui);
        held.set(value);
    });
    fixture.in_room(Room::Dialog).settle();
    let search = fixture.by_label("Search icons").expect("the search field");
    // "r" matches Marquee, Brush and Eraser; Marquee is listed first.
    fixture.click(&search).type_text("r").settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(picked.get(), Some(2), "Enter picks the first match listed");
}

/// A cell given a tooltip says what picking it does (production's "Add Sampler as a channel"): its tile's node is
/// hinted with that text, so an agent reading the tree finds each cell explained.
#[trial]
fn a_cell_given_a_tooltip_is_hinted_with_it() {
    const HINT: &str = "Add Brush as a channel";
    let mut fixture = Fixture::new(|ui| {
        let groups = vec![IconPickerGroup::new("Drawing", vec![IconPickerItem::new(3, "Brush").tooltip(HINT), IconPickerItem::new(4, "Eraser")])];
        let mut value = None;
        IconPicker::new("Tool", Bind::bound(&mut value), &groups).show(ui);
    });
    fixture.in_room(Room::Dialog).settle();
    let brush = fixture.by_label("Brush").expect("the Brush cell").node;
    let tree = fixture.tree();
    assert!(tree.hinted(brush), "the cell given a tooltip is hinted");
    let described = tree.description_of(brush).map(str::to_owned);
    assert!(described.as_deref().is_some_and(|text| text.contains(HINT)), "its hint is the given text: {described:?}");
}

#[trial]
fn a_named_search_shows_and_announces_what_the_tiles_represent() {
    let mut fixture = Fixture::new(|ui| {
        IconPicker::new("Tool", Bind::given(None), &groups()).search_label("Find a tool").show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Find a tool").expect("the field names the items being searched");
    assert!(fixture.texts().iter().any(|text| text.text == "Find a tool"));
    fixture.click(&field).type_text("bru").settle();
    assert!(shows(&fixture, "Brush") && !shows(&fixture, "Eraser"));
}
