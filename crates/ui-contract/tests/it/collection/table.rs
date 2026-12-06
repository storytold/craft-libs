//! Collections with columns and reordering, and the trials of the header's sideways reveal and its bound layout.

use super::kit::{Count, Dismissed, ROW_H, Row};
use craft_behavior::{CanvasTransform, ColumnKey, ColumnWidth, ItemSource, Selection, SpanLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnEvent, ColumnLayout, ColumnSpec, Common, Component,
    ContainerProps, Cx, Props as _, Role, ShowCollection as _,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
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
