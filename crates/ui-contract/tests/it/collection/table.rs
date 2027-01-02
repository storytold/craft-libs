//! Collections with columns and reordering, and the trials of the header's sideways reveal and its bound layout.

use super::kit::{Count, Dismissed, ROW_H, Row};
use craft_behavior::{CanvasTransform, ColumnKey, ColumnWidth, ItemSource, Selection, SpanLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnEvent, ColumnLayout, ColumnSpec, Common, Component,
    ContainerProps, Cx, Props as _, Role, Scroll, Show as _, ShowCollection as _, ShowContainer as _, scroll_position,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, input, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;

/// A list of rows at `ROW_H` with the collection props the trial gives, and the column layout it binds.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
pub struct Table<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    column_layout: Option<Bind<'a, ColumnLayout>>,
}

impl<'a> Table<'a> {
    pub fn new(items: CollectionProps) -> Self {
        Table { common: Common::new(), props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill), items, column_layout: None }
    }

    /// The column arrangement the trial owns.
    pub fn column_layout(mut self, layout: Bind<'a, ColumnLayout>) -> Self {
        self.column_layout = Some(layout);
        self
    }

    pub fn transformed(mut self, transform: CanvasTransform) -> Self {
        self.props = self.props.transform(transform);
        self
    }
}

impl Component for Table<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: TableStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Table<'_> {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn column_layout(&mut self) -> Option<BindMut<'_, ColumnLayout>> {
        self.column_layout.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(400.0, 240.0);
const COL: f32 = 100.0;
/// Places that differ by less are the same place: the rounding of the layout.
const SAME: f32 = 0.5;

/// Where each row was last shown.
#[derive(Default)]
struct Rows(RefCell<Vec<(usize, Rect)>>);

impl Rows {
    fn note(&self, key: usize, rect: Rect) {
        let mut rows = self.0.borrow_mut();
        rows.retain(|(held, _)| *held != key);
        rows.push((key, rect));
    }

    fn row(&self, key: usize) -> Rect {
        self.0.borrow().iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect).expect("the row was shown")
    }

    /// The height of the middle of the header row, above the first row.
    fn header_y(&self) -> f32 {
        (ORIGIN.y + self.row(0).min.y) / 2.0
    }
}

fn sorts(events: &[CollectionEvent<usize, Dismissed>]) -> Vec<ColumnKey> {
    events
        .iter()
        .filter_map(|event| if let CollectionEvent::Column(ColumnEvent::Sort { key, .. }) = event { Some(key.clone()) } else { None })
        .collect()
}

/// Collection, header, grip and row keys identify their corresponding accessibility nodes; a column with an
/// automation part keys its header and grip by that part, and a header cell offers the header menu.
#[trial]
fn a_collections_header_cells_grip_and_items_take_keys_under_its_key() {
    use craft_ui::contract::ToggleColumn;
    use craft_ui::testing::Fixture;
    for keyed in [true, false] {
        let mut fixture = Fixture::new(move |ui| {
            let columns = vec![
                ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Fixed(COL)).resizable(),
                ColumnSpec::toggle(ColumnKey::new("mark"), "Mark", ToggleColumn::default()),
                ColumnSpec::new(ColumnKey::new("size"), "Size", ColumnWidth::Fixed(COL)).resizable().automation_part("Size"),
            ];
            let table = Table::new(CollectionProps::new().columns(columns)).id_salt("table");
            let table = if keyed { table.automation_key("k") } else { table };
            table.show_items(ui, &Count(1), &mut |_, _| {
                let row = Row::new();
                if keyed { row.automation_key("row") } else { row }
            });
        });
        fixture.settle();
        for key in ["k.header.name", "k.resize.name", "k.header.Size", "k.resize.Size", "row", "row.mark"] {
            assert_eq!(fixture.tree().find_key(key).len(), usize::from(keyed), "key {key}");
        }
        for header in fixture.tree().find_key("k.header.name") {
            assert!(fixture.tree().declares_key(header, craft_ui::runtime::egui::access::Declared::ContextMenu), "the header cell offers its menu");
        }
    }
}

#[trial]
fn toggle_cells_use_only_the_current_pass_record() {
    use craft_ui::contract::{RowToggle, ToggleColumn, put_toggle_names};
    use craft_ui::testing::Fixture;
    use std::cell::Cell;
    use std::rc::Rc;

    const MARK: ColumnKey = ColumnKey::new("mark");
    fn named(ctx: &egui::Context, item: egui::Id, rect: Rect) {
        let cell = RowToggle { column: MARK, name: "Mark this row".into(), mixed: false, check_box: true, cell: item, key: None, tipped: false };
        RowToggle::record(ctx, item, vec![cell], Some(rect.with_min_y(rect.center().y)));
    }

    let record = Rc::new(Cell::new(Some(named as fn(&egui::Context, egui::Id, Rect))));
    let current = record.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns =
            vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Fixed(COL)), ColumnSpec::toggle(MARK, "Mark", ToggleColumn::default())];
        Table::new(CollectionProps::new().columns(columns)).id_salt("table").show_items(ui, &Count(1), &mut |_, _| {
            let row = Row::new().automation_key("row");
            if let Some(record) = current.get() { row.record_toggles(record) } else { row }
        });
    });
    fixture.settle();
    let cell = fixture.tree().find_key("row.mark")[0];
    let band = fixture.tree().bounds_of(cell).unwrap();
    assert_eq!(fixture.tree().name_of(cell), Some("Mark this row"));
    assert_eq!(fixture.tree().role_of(cell), Some(Role::CHECK_BOX));

    record.set(Some(|ctx, item, rect| {
        named(ctx, item, rect);
        put_toggle_names(ctx, item, Vec::new());
    }));
    fixture.settle();
    assert!(fixture.tree().find_key("row.mark").is_empty(), "an explicitly empty row suppresses the column fallback");

    record.set(None);
    fixture.settle();
    let fallback = fixture.tree().find_key("row.mark")[0];
    assert_eq!(fixture.tree().name_of(fallback), Some("Mark"));
    assert_eq!(fixture.tree().role_of(fallback), Some(Role::SWITCH));
    assert!(fixture.tree().bounds_of(fallback).unwrap().height() > band.height(), "the old row band must not clip the fallback");
}

fn press(frames: &mut Frames, key: Key, mods: Modifiers, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![input::key_press(key, mods)], &mut *show);
    frames.frame(vec![craft_ui::testing::focus::key_release(key, mods)], &mut *show);
}

/// Six columns wider together than the table: focus on the first header cell and Forward until the last holds focus
/// scrolls the header sideways to show the last cell whole, and the rows by the same offset, so a press where the
/// rows' offset puts the last cell lands on it. Guards keyboard reach to header cells out of view.
#[trial]
fn focus_on_an_out_of_view_header_cell_scrolls_it_in() {
    const NAMES: [&str; 6] = ["a", "b", "c", "d", "e", "f"];
    let last = ColumnKey::new(NAMES[5]);
    let columns = || {
        let specs = NAMES
            .iter()
            .map(|name| {
                let spec = ColumnSpec::new(ColumnKey::new(name), *name, ColumnWidth::Fixed(COL));
                if *name == NAMES[5] { spec.sortable() } else { spec }
            })
            .collect();
        CollectionProps::new().columns(specs)
    };
    let (rows, source) = (Rows::default(), Count(4));
    let events = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let out = Table::new(columns()).id_salt("table").show_items(ui, &source, &mut |key, cx| {
                rows.note(*key, cx.rect);
                Row::new()
            });
            events.borrow_mut().extend(out.events);
        });
    };
    frames.idle(3, &mut show);
    let header_y = rows.header_y();
    // Tab enters the rows; Shift+Tab goes back to the header row, on its first column (a press on a header cell takes
    // no focus).
    press(&mut frames, Key::Tab, Modifiers::NONE, &mut show);
    press(&mut frames, Key::Tab, Modifiers::SHIFT, &mut show);
    for _ in 1..NAMES.len() {
        press(&mut frames, Key::ArrowRight, Modifiers::NONE, &mut show);
    }
    frames.idle(2, &mut show);
    let scrolled = ORIGIN.x - rows.row(0).min.x;
    let cell = (ORIGIN.x + COL * 5.0 - scrolled)..=(ORIGIN.x + COL * 6.0 - scrolled);
    assert!(
        *cell.start() >= ORIGIN.x - SAME && *cell.end() <= ORIGIN.x + VIEW.x + SAME,
        "the last header cell lies whole in the header's view: {cell:?}, rows scrolled by {scrolled}"
    );
    events.borrow_mut().clear();
    pointer::click(&mut frames, Pos2::new((cell.start() + cell.end()) / 2.0, header_y), &mut show);
    assert_eq!(sorts(&events.borrow()), vec![last], "the header cell sits where the rows' sideways offset puts it");
}

/// Shift+Tab from the rows of a table that scrolls its own rows to its header scrolls the body around, which showed the
/// lead row and cut the header off, back to the header cell. Regression: the table took the reveal and asked for none.
#[trial]
fn focus_on_a_header_cell_out_of_view_scrolls_the_body_around_to_it() {
    const ABOVE: f32 = 300.0;
    const LEAD: usize = 6;
    let (rows, source) = (Rows::default(), Count(20));
    let body = Id::unique("body around a table");
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        // Lower than the rows down to the lead row.
        in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(VIEW.x, 4.0 * ROW_H)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(body).show(ui, |ui, _| {
                Block::new(Vec2::new(100.0, ABOVE)).show(ui);
                let columns = vec![ColumnSpec::new(ColumnKey::new("a"), "a", ColumnWidth::Fixed(COL)).sortable()];
                let items = CollectionProps::new().columns(columns).max_rows(10).keyboard_lead(Some(LEAD));
                Table::new(items).id_salt("table").show_items(ui, &source, &mut |key, cx| {
                    rows.note(*key, cx.rect);
                    Row::new()
                });
            });
        });
    };
    frames.idle(3, &mut show);
    press(&mut frames, Key::Tab, Modifiers::NONE, &mut show);
    frames.idle(3, &mut show);
    let on_rows = scroll_position(&frames.ctx, body).y;
    assert!(on_rows > f64::from(ABOVE + ROW_H), "the body shows the lead row and not the header: {on_rows}");
    press(&mut frames, Key::Tab, Modifiers::SHIFT, &mut show);
    frames.idle(3, &mut show);
    let on_header = scroll_position(&frames.ctx, body).y;
    assert!((on_header - f64::from(ABOVE)).abs() <= f64::from(ROW_H) / 2.0, "the body goes back to the header, at {ABOVE}: {on_header}");
}

/// Six removable columns wider together than the table: the header cells and remove controls past the table's end are
/// not painted, and the bounds the platform gets for their nodes stay inside the header's view, so a hit test beside
/// the table does not find them.
#[trial]
fn header_cells_past_the_view_have_bounds_only_inside_it() {
    const NAMES: [&str; 6] = ["a", "b", "c", "d", "e", "f"];
    let columns = || {
        let specs = NAMES
            .iter()
            .map(|name| ColumnSpec::new(ColumnKey::new(name), *name, ColumnWidth::Fixed(COL)).removable(format!("Remove {name}"), true))
            .collect();
        CollectionProps::new().columns(specs)
    };
    let (rows, source) = (Rows::default(), Count(4));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Table::new(columns()).id_salt("table").show_items(ui, &source, &mut |key, cx| {
                rows.note(*key, cx.rect);
                Row::new()
            });
        });
    };
    frames.idle(3, &mut show);
    let tree = frames.platform_tree();
    let bounds = |role: Role, name: &str| {
        let key = tree.with_role(role).into_iter().find(|key| tree.name_of(*key) == Some(name)).unwrap_or_else(|| panic!("a node named {name}"));
        tree.bounds_of(key).unwrap_or_else(|| panic!("the platform gets the bounds of {name}"))
    };
    let (start, end) = (ORIGIN.x - SAME, ORIGIN.x + VIEW.x + SAME);
    for name in NAMES {
        let cell = bounds(Role::COLUMN_HEADER, name);
        let remove = bounds(Role::BUTTON, &format!("Remove {name}"));
        for (what, rect) in [("header cell", cell), ("remove control", remove)] {
            assert!(rect.min.x >= start && rect.max.x <= end, "the {what} of {name} has bounds {rect:?} inside the header's view {start}..={end}");
        }
    }
}

/// Removable columns that the app makes narrower than the header's height: each remove control's bounds stay inside its
/// own header cell, so its node and its press area do not reach into the cell before it. A column narrower than the
/// resize grip still gives its remove control a press area, whether it is resizable or not.
#[trial]
fn a_narrow_column_keeps_its_remove_control_in_its_cell() {
    const NAMES: [&str; 3] = ["a", "b", "c"];
    const NARROW: f32 = 4.0;
    let columns = || {
        let specs = NAMES
            .iter()
            .enumerate()
            .map(|(at, name)| {
                let width = if at == 0 { COL } else { NARROW };
                let spec = ColumnSpec::new(ColumnKey::new(name), *name, ColumnWidth::Fixed(width)).removable(format!("Remove {name}"), true);
                if at == 2 { spec.resizable() } else { spec }
            })
            .collect();
        CollectionProps::new().columns(specs)
    };
    let (rows, source) = (Rows::default(), Count(4));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Table::new(columns()).id_salt("table").show_items(ui, &source, &mut |key, cx| {
                rows.note(*key, cx.rect);
                Row::new()
            });
        });
    };
    frames.idle(3, &mut show);
    let tree = frames.platform_tree();
    let bounds = |role: Role, name: &str| {
        let key = tree.with_role(role).into_iter().find(|key| tree.name_of(*key) == Some(name)).unwrap_or_else(|| panic!("a node named {name}"));
        tree.bounds_of(key).unwrap_or_else(|| panic!("the platform gets the bounds of {name}"))
    };
    for name in NAMES {
        let cell = bounds(Role::COLUMN_HEADER, name);
        let remove = bounds(Role::BUTTON, &format!("Remove {name}"));
        assert!(
            remove.min.x >= cell.min.x - SAME && remove.max.x <= cell.max.x + SAME,
            "the remove control of {name} has bounds {remove:?} inside its header cell {cell:?}"
        );
        assert!(remove.width() > SAME, "the remove control of {name} has a press area, not the bounds {remove:?}");
    }
}

/// A column narrower than the remove icon paints the icon inside its remove control, whether it is resizable or not, so
/// no part of the visible mark lies over the strip that sorts or resizes the column.
#[trial]
fn a_narrow_column_keeps_its_remove_icon_inside_its_control() {
    for resizable in [false, true] {
        let columns = || {
            let spec = ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Fixed(14.0)).removable("Remove column", true);
            let spec = if resizable { spec.resizable() } else { spec };
            CollectionProps::new().columns(vec![spec])
        };
        let source = Count(4);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                Table::new(columns()).id_salt("table").show_items(ui, &source, &mut |_, _| Row::new());
            });
        };
        frames.idle(3, &mut show);
        let tree = frames.platform_tree();
        let key = tree.with_role(Role::BUTTON).into_iter().find(|key| tree.name_of(*key) == Some("Remove column")).expect("the remove control");
        let remove = tree.bounds_of(key).expect("the remove control has bounds");
        let icons: Vec<Rect> = frames
            .frame_shapes(&mut show)
            .into_iter()
            .filter(|shape| shape.texture_id() != egui::TextureId::default())
            .map(|shape| shape.visual_bounding_rect())
            .filter(|rect| remove.contains(rect.center()))
            .collect();
        assert_eq!(icons.len(), 1, "the remove control {remove:?} paints one icon: {icons:?}");
        assert!(remove.expand(SAME).contains_rect(icons[0]), "the remove icon {icons:?} fits inside its control {remove:?}");
    }
}

/// A narrow sortable column without a resize grip has a header press area outside its remove control.
#[trial]
fn a_narrow_non_resizable_column_keeps_a_header_press_area() {
    const NAME: ColumnKey = ColumnKey::new("name");
    const NARROW: f32 = 16.0;
    let columns = || {
        let spec = ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(NARROW)).sortable().removable("Remove Name", true);
        CollectionProps::new().columns(vec![spec])
    };
    let source = Count(4);
    let events = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let out = Table::new(columns()).id_salt("table").show_items(ui, &source, &mut |_, _| Row::new());
            events.borrow_mut().extend(out.events);
        });
    };
    frames.idle(3, &mut show);
    let tree = frames.platform_tree();
    let bounds = |role: Role, name: &str| {
        let key = tree.with_role(role).into_iter().find(|key| tree.name_of(*key) == Some(name)).unwrap_or_else(|| panic!("a node named {name}"));
        tree.bounds_of(key).unwrap_or_else(|| panic!("the platform gets the bounds of {name}"))
    };
    let cell = bounds(Role::COLUMN_HEADER, "Name");
    let remove = bounds(Role::BUTTON, "Remove Name");
    assert!(cell.width() > 0.0 && cell.width() <= cell.height(), "the header cell is narrow: {cell:?}");
    assert!(cell.max.x - remove.max.x > SAME, "the header cell {cell:?} has a strip past its remove control {remove:?}");
    let at = Pos2::new((remove.max.x + cell.max.x) / 2.0, cell.center().y);
    assert!(cell.contains(at) && !remove.contains(at), "the header press at {at:?} lies outside the remove control {remove:?}");
    events.borrow_mut().clear();
    pointer::click(&mut frames, at, &mut show);
    assert_eq!(sorts(&events.borrow()), vec![NAME], "a press outside the remove control sorts the column");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, CollectionEvent::Column(ColumnEvent::Removed { .. }))),
        "a header press does not remove the column"
    );
}

/// A table bound to a layout that moves a column and hides another shows the bound order, and a resize by a header
/// edge drag writes the width into the binding in the pass that reports it. Guards restoring a saved layout.
#[trial]
fn a_bound_column_layout_is_restored_and_receives_changes() {
    const NAME: ColumnKey = ColumnKey::new("name");
    const SIZE: ColumnKey = ColumnKey::new("size");
    const DATE: ColumnKey = ColumnKey::new("date");
    let columns = || {
        CollectionProps::new().columns(vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)).sortable().resizable().movable(),
            ColumnSpec::new(SIZE, "Size", ColumnWidth::Fixed(COL)).sortable().movable(),
            ColumnSpec::new(DATE, "Date", ColumnWidth::Fixed(COL)).sortable().hideable(),
        ])
    };
    let saved = RefCell::new(ColumnLayout { order: vec![SIZE, NAME, DATE], widths: Vec::new(), hidden: vec![DATE] });
    let (rows, source) = (Rows::default(), Count(4));
    let events = RefCell::new(Vec::new());
    // Widths a pass reported whose binding did not hold them at the end of that pass.
    let unsaved = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = saved.borrow().clone();
        let mut got = Vec::new();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            got = Table::new(columns())
                .column_layout(Bind::bound(&mut held))
                .id_salt("table")
                .show_items(ui, &source, &mut |key, cx| {
                    rows.note(*key, cx.rect);
                    Row::new()
                })
                .events;
        });
        for event in &got {
            if let CollectionEvent::Column(ColumnEvent::Resized { key, width, .. }) = event
                && !held.widths.contains(&(key.clone(), *width))
            {
                unsaved.borrow_mut().push(*width);
            }
        }
        *saved.borrow_mut() = held;
        events.borrow_mut().extend(got);
    };
    frames.idle(2, &mut show);
    let header_y = rows.header_y();
    // Size first at its fixed width, Name filling the rest, Date hidden.
    pointer::click(&mut frames, Pos2::new(ORIGIN.x + COL / 2.0, header_y), &mut show);
    pointer::click(&mut frames, Pos2::new(ORIGIN.x + (COL + VIEW.x) / 2.0, header_y), &mut show);
    assert_eq!(sorts(&events.borrow()), vec![SIZE, NAME], "the header shows the bound order without the hidden column");

    events.borrow_mut().clear();
    let edge = Pos2::new(ORIGIN.x + VIEW.x - 1.0, header_y);
    pointer::drag(&mut frames, edge, Vec2::new(-30.0, 0.0), &mut show);
    let widths: Vec<f32> = events
        .borrow()
        .iter()
        .filter_map(|event| {
            if let CollectionEvent::Column(ColumnEvent::Resized { key, width, .. }) = event { (*key == NAME).then_some(*width) } else { None }
        })
        .collect();
    let width = widths.last().copied().expect("the edge drag resizes the Name column");
    assert!(width < VIEW.x - COL, "the column narrowed: {width}");
    assert!(unsaved.borrow().is_empty(), "every reported width was in the binding in its own pass: {:?}", unsaved.borrow());
    let layout = saved.borrow().clone();
    assert_eq!(layout.widths, vec![(NAME, width)], "the binding holds the new width");
    assert_eq!((layout.order, layout.hidden), (vec![SIZE, NAME, DATE], vec![DATE]), "the resize keeps the bound order and hidden column");
}

/// A secondary drag on a resize grip leaves the width alone; a primary drag changes it.
#[trial]
fn only_the_primary_button_resizes_a_column() {
    let (rows, source) = (Rows::default(), Count(4));
    let events = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let props = CollectionProps::new().columns(vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Fixed(COL)).resizable()]);
            let out = Table::new(props).show_items(ui, &source, &mut |key, cx| {
                rows.note(*key, cx.rect);
                Row::new()
            });
            events.borrow_mut().extend(out.events);
        });
    };
    frames.idle(3, &mut show);
    let edge = Pos2::new(ORIGIN.x + COL - 1.0, rows.header_y());
    let end = edge + Vec2::new(40.0, 0.0);
    frames.frame(vec![pointer::moved(edge)], &mut show);
    frames.frame(vec![pointer::secondary(edge, true)], &mut show);
    frames.frame(vec![pointer::moved(end)], &mut show);
    frames.frame(vec![pointer::secondary(end, false)], &mut show);
    assert!(!events.borrow().iter().any(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { .. }))));
    pointer::drag(&mut frames, edge, end - edge, &mut show);
    assert!(events.borrow().iter().any(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { .. }))));
}

/// With the header row off, a resizable column keeps its grip: a drag at its end edge over the rows resizes it with
/// the same events, the widened column shows wider, and an unkeyed collection keys the grip by the column's
/// automation part alone (a list/lane divider's own key).
#[trial]
fn a_headless_column_keeps_its_full_height_grip() {
    let (rows, source) = (Rows::default(), Count(4));
    let events = RefCell::new(Vec::new());
    let width = std::cell::Cell::new(COL);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let columns = vec![
                ColumnSpec::new(ColumnKey::new("list"), "", ColumnWidth::Fixed(width.get())).resizable().automation_part("host.divider"),
                ColumnSpec::new(ColumnKey::new("lane"), "", ColumnWidth::fill(1.0)),
            ];
            let out = Table::new(CollectionProps::new().columns(columns).header(false)).show_items(ui, &source, &mut |key, cx| {
                rows.note(*key, cx.rect);
                Row::new()
            });
            for event in &out.events {
                if let CollectionEvent::Column(ColumnEvent::Resized { width: next, .. }) = event {
                    width.set(*next);
                }
            }
            events.borrow_mut().extend(out.events);
        });
    };
    frames.idle(3, &mut show);
    assert!(rows.row(0).min.y < ORIGIN.y + 1.0, "no header row stands above the rows");
    let low = rows.row(3).center().y;
    let edge = Pos2::new(ORIGIN.x + COL - 1.0, low);
    let end = edge + Vec2::new(40.0, 0.0);
    frames.frame(vec![pointer::moved(edge)], &mut show);
    frames.frame(vec![pointer::press(edge)], &mut show);
    frames.frame(vec![pointer::moved(end)], &mut show);
    frames.frame(vec![pointer::release(end)], &mut show);
    let settled = events.borrow().iter().filter(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { settled: true, .. }))).count();
    assert_eq!(settled, 1, "the release settles the drag once: {:?}", events.borrow());
    assert!(width.get() > COL + 30.0, "the column widened by the drag: {}", width.get());

    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let columns = vec![
            ColumnSpec::new(ColumnKey::new("list"), "", ColumnWidth::Fixed(COL)).resizable().automation_part("host.divider"),
            ColumnSpec::new(ColumnKey::new("lane"), "", ColumnWidth::fill(1.0)),
        ];
        Table::new(CollectionProps::new().columns(columns).header(false)).id_salt("table").show_items(ui, &Count(2), &mut |_, _| Row::new());
    });
    fixture.settle();
    let grips = fixture.tree().find_key("host.divider");
    assert_eq!(grips.len(), 1, "the grip carries the host's key");
    let name = grips.first().and_then(|grip| fixture.tree().name_of(*grip)).unwrap_or_default();
    assert!(!name.is_empty(), "the grip of a column with no header text still has a name");
}

/// A host that keeps only the settled widths, and rebuilds its columns from them every pass, gets the width the drag
/// reached at the release, not the width it showed before the drag.
#[trial]
fn the_release_settles_the_width_the_drag_reached() {
    let (rows, source) = (Rows::default(), Count(4));
    let stored = std::cell::Cell::new(COL);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let props =
                CollectionProps::new().columns(vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Fixed(stored.get())).resizable()]);
            let out = Table::new(props).show_items(ui, &source, &mut |key, cx| {
                rows.note(*key, cx.rect);
                Row::new()
            });
            for event in &out.events {
                if let CollectionEvent::Column(ColumnEvent::Resized { width, settled: true, .. }) = event {
                    stored.set(*width);
                }
            }
        });
    };
    frames.idle(3, &mut show);
    let edge = Pos2::new(ORIGIN.x + COL - 1.0, rows.header_y());
    let end = edge + Vec2::new(40.0, 0.0);
    frames.frame(vec![pointer::moved(edge)], &mut show);
    frames.frame(vec![pointer::press(edge)], &mut show);
    frames.frame(vec![pointer::moved(edge + Vec2::new(20.0, 0.0))], &mut show);
    frames.frame(vec![pointer::moved(end)], &mut show);
    frames.frame(vec![pointer::release(end)], &mut show);
    assert!(stored.get() > COL + 30.0, "the stored width is the one the drag reached: {}", stored.get());
}

/// A resize reports intermediate widths separately from its final save point.
#[trial]
fn a_resize_drag_reports_settled_once_at_release() {
    let (rows, source) = (Rows::default(), Count(4));
    let events = RefCell::new(Vec::new());
    let width = std::cell::Cell::new(COL);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let props =
                CollectionProps::new().columns(vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Fixed(width.get())).resizable()]);
            let out = Table::new(props).show_items(ui, &source, &mut |key, cx| {
                rows.note(*key, cx.rect);
                Row::new()
            });
            for event in &out.events {
                if let CollectionEvent::Column(ColumnEvent::Resized { width: next, .. }) = event {
                    width.set(*next);
                }
            }
            events.borrow_mut().extend(out.events);
        });
    };
    frames.idle(3, &mut show);
    let edge = Pos2::new(ORIGIN.x + COL - 1.0, rows.header_y());
    let end = edge + Vec2::new(40.0, 0.0);
    frames.frame(vec![pointer::moved(edge)], &mut show);
    frames.frame(vec![pointer::press(edge)], &mut show);
    frames.frame(vec![pointer::moved(end)], &mut show);
    assert!(events.borrow().iter().any(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { settled: false, .. }))));
    assert!(!events.borrow().iter().any(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { settled: true, .. }))));
    frames.frame(vec![pointer::release(end)], &mut show);
    assert_eq!(events.borrow().iter().filter(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { settled: true, .. }))).count(), 1);
    assert!(events.borrow().iter().any(
        |e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { width: final_width, settled: true, .. }) if *final_width == width.get())
    ));

    // A new drag returning to its starting width still ends with a save point.
    frames.idle(60, &mut show);
    events.borrow_mut().clear();
    let edge = Pos2::new(ORIGIN.x + width.get() - 1.0, rows.header_y());
    frames.frame(vec![pointer::moved(edge)], &mut show);
    frames.frame(vec![pointer::press(edge)], &mut show);
    frames.frame(vec![pointer::moved(edge + Vec2::new(25.0, 0.0))], &mut show);
    frames.frame(vec![pointer::moved(edge)], &mut show);
    frames.frame(vec![pointer::release(edge)], &mut show);
    assert_eq!(events.borrow().iter().filter(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { settled: true, .. }))).count(), 1);

    frames.idle(60, &mut show);
    events.borrow_mut().clear();
    let original = width.get();
    frames.frame(vec![pointer::moved(edge)], &mut show);
    frames.frame(vec![pointer::press(edge)], &mut show);
    frames.frame(vec![pointer::moved(edge + Vec2::new(25.0, 0.0))], &mut show);
    frames.frame(vec![input::key_press(Key::Escape, Modifiers::NONE)], &mut show);
    assert_eq!(events.borrow().iter().filter(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { settled: true, .. }))).count(), 1);
    assert_eq!(width.get(), original, "cancel restores the original width");
}

/// The bottom thumb scrolls both the rows and the sortable header, even with no vertical overflow.
#[trial]
fn sideways_bar_moves_the_header_with_the_rows() {
    for count in [4, 100] {
        let (rows, source) = (Rows::default(), Count(count));
        let events = RefCell::new(Vec::new());
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let specs = ["a", "b", "c", "d", "e", "f"]
                    .into_iter()
                    .map(|name| ColumnSpec::new(ColumnKey::new(name), name, ColumnWidth::Fixed(COL)).sortable())
                    .collect();
                let out = Table::new(CollectionProps::new().columns(specs)).id_salt("wide").show_items(ui, &source, &mut |key, cx| {
                    rows.note(*key, cx.rect);
                    Row::new()
                });
                events.borrow_mut().extend(out.events);
            });
        };
        frames.idle(3, &mut show);
        let before = rows.row(0);
        let thumb = ORIGIN + Vec2::new(45., VIEW.y - 3.);
        pointer::drag(&mut frames, thumb, Vec2::new(VIEW.x * 0.6, 0.), &mut show);
        frames.idle(3, &mut show);
        let after = rows.row(0);
        assert!(after.left() < before.left() - COL, "drag should reveal later columns: {before:?} -> {after:?}");
        assert!((after.top() - before.top()).abs() < SAME);
        let hit = Pos2::new(after.left() + 5.5 * COL, rows.header_y());
        frames.frame(vec![pointer::moved(hit)], &mut show);
        frames.frame(vec![pointer::press(hit)], &mut show);
        frames.frame(vec![pointer::release(hit)], &mut show);
        assert_eq!(sorts(&events.borrow()), [ColumnKey::new("f")]);
    }
}

/// The bottom thumb moves columns that run past the view until the last one is clear of a docked vertical bar. Columns
/// that fit the view do not scroll, also where the gutter cuts their rows.
#[trial]
fn sideways_bar_shows_the_last_column_clear_of_a_docked_bar() {
    for columns in [6, 4] {
        let (rows, source) = (Rows::default(), Count(100));
        let clear = std::cell::Cell::new(Rect::NOTHING);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let specs = ["a", "b", "c", "d", "e", "f"]
                    .into_iter()
                    .take(columns)
                    .map(|name| ColumnSpec::new(ColumnKey::new(name), name, ColumnWidth::Fixed(COL)))
                    .collect();
                let table = Table::new(CollectionProps::new().columns(specs).docked_bar(true)).id_salt("docked");
                let out = table.show_items(ui, &source, &mut |key, cx| {
                    rows.note(*key, cx.rect);
                    Row::new()
                });
                clear.set(out.shown.first().expect("a row shows").visible_rect);
            });
        };
        frames.idle(3, &mut show);
        let before = rows.row(0);
        assert!(clear.get().right() < ORIGIN.x + VIEW.x - 1.0, "premise: the gutter cuts the rows: {:?}", clear.get());
        pointer::drag(&mut frames, ORIGIN + Vec2::new(45.0, VIEW.y - 3.0), Vec2::new(VIEW.x, 0.0), &mut show);
        frames.idle(3, &mut show);
        let after = rows.row(0);
        if columns == 6 {
            let end = after.left() + 6.0 * COL;
            assert!((end - clear.get().right()).abs() < SAME, "the last column ends at {end}, and the rows show in {:?}", clear.get());
        } else {
            assert!((after.left() - before.left()).abs() < SAME, "columns that fit stay: {before:?} -> {after:?}");
        }
    }
}

#[trial]
fn sideways_bar_adds_room_under_capped_rows_and_owns_the_track_at_a_grip() {
    use craft_ui::contract::{LeastWidth, Sizing};
    let wide = Vec2::new(900., VIEW.y);
    for (count, room, sizing) in [
        (4, VIEW, Sizing::FillWidth),
        (100, VIEW, Sizing::FillWidth),
        (4, wide, Sizing::RoleWidth(LeastWidth::Points(400))),
        (100, wide, Sizing::RoleWidthAtMost(LeastWidth::Points(400))),
    ] {
        let rows = Rows::default();
        let mut frames = Frames::new();
        let bottom = std::cell::Cell::new(0.);
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, room), |ui| {
                let columns = vec![
                    ColumnSpec::new(ColumnKey::new("left"), "", ColumnWidth::Fixed(3. * COL)).resizable(),
                    ColumnSpec::new(ColumnKey::new("right"), "", ColumnWidth::Fixed(5. * COL)),
                ];
                let mut table = Table::new(CollectionProps::new().columns(columns).header(false).max_rows(4));
                table.props = ContainerProps::new().sizing(sizing);
                let out = table.show_items(ui, &Count(count), &mut |key, cx| {
                    rows.note(*key, cx.rect);
                    Row::new()
                });
                bottom.set(out.response.rect.max.y);
                assert!(!out.events.iter().any(|e| matches!(e, CollectionEvent::Column(ColumnEvent::Resized { .. }))));
            });
        };
        frames.idle(3, &mut show);
        let low = rows.row(3).bottom();
        assert!(bottom.get() > low + SAME, "the lane fits below four whole rows");
        let at = Pos2::new(ORIGIN.x + 3. * COL - 1., (low + bottom.get()) / 2.);
        let before = rows.row(0).left();
        frames.frame(vec![pointer::moved(at)], &mut show);
        frames.frame(vec![pointer::press(at)], &mut show);
        frames.frame(vec![pointer::release(at)], &mut show);
        frames.idle(3, &mut show);
        assert!(rows.row(0).left() < before - SAME, "the track pages even below the divider");
    }
}

/// `Fill` columns that exactly fit the table never show a bar with nothing to scroll, at any whole-point width.
#[trial]
fn sideways_bar_stays_away_when_fill_columns_fit() {
    use craft_ui::contract::Sizing;
    for fills in [3, 6] {
        let mut heights = Vec::new();
        for width in 420..480 {
            let rows = Rows::default();
            let mut frames = Frames::new();
            let bottom = std::cell::Cell::new(0.);
            frames.idle(4, |ui| {
                in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(width as f32, VIEW.y)), |ui| {
                    let mut columns = vec![ColumnSpec::new(ColumnKey::new("fixed"), "", ColumnWidth::Fixed(72.))];
                    columns.extend((0..fills).map(|n| ColumnSpec::new(ColumnKey::index(n), "", ColumnWidth::fill(1.))));
                    let mut table = Table::new(CollectionProps::new().columns(columns).header(false).max_rows(4));
                    table.props = ContainerProps::new().sizing(Sizing::FillWidth);
                    let out = table.show_items(ui, &Count(4), &mut |key, cx| {
                        rows.note(*key, cx.rect);
                        Row::new()
                    });
                    bottom.set(out.response.rect.max.y);
                });
            });
            heights.push((width, bottom.get() - rows.row(3).bottom()));
        }
        let first = heights[0].1;
        for (width, below) in heights {
            assert!((below - first).abs() < SAME, "{fills} fill columns at {width} points leave {below} below the rows, not {first}");
        }
    }
}

#[trial]
fn sideways_bar_keeps_four_rows_when_a_sibling_takes_half_the_width() {
    use craft_ui::contract::{LeastWidth, ShowContainer as _, Sizing};
    use craft_ui::layout::BodyLayout;
    use craft_ui_test_kit::contract::Panel;
    for first in [true, false] {
        let rows = Rows::default();
        let mut frames = Frames::new();
        let bounds = std::cell::Cell::new(Rect::NOTHING);
        frames.idle(5, |ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(900., VIEW.y)), |ui| {
                Panel::new().layout(BodyLayout::row()).sizing(Sizing::Fill).show(ui, |ui, _| {
                    if first {
                        Panel::new().sizing(Sizing::Fill).id_salt("other").show(ui, |_, _| {});
                    }
                    let columns = vec![
                        ColumnSpec::new(ColumnKey::new("left"), "", ColumnWidth::Fixed(300.)),
                        ColumnSpec::new(ColumnKey::new("right"), "", ColumnWidth::Fixed(400.)),
                    ];
                    let mut table = Table::new(CollectionProps::new().columns(columns).header(false).max_rows(4));
                    table.props = ContainerProps::new().sizing(Sizing::RoleWidthAtMost(LeastWidth::Points(1000)));
                    let out = table.show_items(ui, &Count(4), &mut |key, cx| {
                        rows.note(*key, cx.rect);
                        Row::new()
                    });
                    bounds.set(out.response.rect);
                    if !first {
                        Panel::new().sizing(Sizing::Fill).id_salt("other").show(ui, |_, _| {});
                    }
                });
            });
        });
        let table = bounds.get();
        assert!(table.width() > 300. && table.width() < 700., "shared width {table:?}");
        assert!(table.bottom() > rows.row(3).bottom() + SAME, "no lane below the fourth row in {table:?}");
    }
}
