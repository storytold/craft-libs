//! The padding an app gives a collection's style goes around its header and rows: the collection lays them out in the
//! room the padding leaves.

use craft_behavior::{ColumnKey, ColumnWidth, Insets, PartKey, keyed};
use craft_i18n::Direction;
use craft_theme::Srgba;
use craft_ui::choice::{SwatchRoom, SwatchTable, SwatchTableStyle};
use craft_ui::contract::{ColumnSpec, Props as _, Role, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{EventList, EventListStyle, FindingsList, FindingsListStyle, List, ListRow, ListStyle, UndoList, UndoListStyle};
use craft_ui::runtime::env::{Env, Label, Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::table::{Table, TableStyle};
use craft_ui::tabs::{Tab, TabKind, TabStrip, TabWidth};
use craft_ui::testing::{Fixture, trial};
use craft_ui::tile_grid::{Tile, TileGrid, TileGridStyle};
use egui::{Id, Rect, Ui, UiBuilder, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The same padding on every side, and one that tells the sides apart.
const PADDINGS: [Insets; 2] = [Insets::uniform(10.0), Insets::new(7.0, 16.0, 11.0, 24.0)];

type Change = fn(&mut Overrides);

/// Sets each of `PADDINGS` as the padding of the style.
macro_rules! padded {
    ($style:ty) => {{
        static UNIFORM: Adjust<$style> = Adjust::new("test.uniform-padding", |style, _| style.metrics.padding = PADDINGS[0]);
        static UNEVEN: Adjust<$style> = Adjust::new("test.uneven-padding", |style, _| style.metrics.padding = PADDINGS[1]);
        [|scope| _ = scope.adjust(&UNIFORM), |scope| _ = scope.adjust(&UNEVEN)]
    }};
}

/// A collection's id and rect, and the rects of its rows and their cells.
type Seen = (Id, Rect, Vec<Rect>);

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    /// Shows a collection of so many rows, sized so.
    show: fn(&mut Ui, usize, Sizing) -> Seen,
    padded: [Change; 2],
}

/// What a collection response saw.
macro_rules! seen {
    ($out:expr) => {{
        let out = $out;
        let rows = out.shown.iter().flat_map(|row| std::iter::once(row.rect).chain(row.cells.iter().map(|(_, cell)| *cell)));
        (out.response.id, out.response.rect, rows.collect())
    }};
}

fn name(at: usize) -> String {
    format!("Item {at}")
}

fn cases() -> [Case; 7] {
    [
        Case {
            name: "List",
            show: |ui, count, sizing| {
                let keys: Vec<usize> = (0..count).collect();
                let list = List::new("Items").sizing(sizing);
                seen!(list.show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, _| ListRow::new(name(*key))))
            },
            padded: padded!(ListStyle),
        },
        Case { name: "Table", show: |ui, count, sizing| table(ui, count, sizing, None), padded: padded!(TableStyle) },
        Case {
            name: "TileGrid",
            show: |ui, count, sizing| {
                let keys: Vec<usize> = (0..count).collect();
                let grid = TileGrid::new("Items").sizing(sizing);
                seen!(grid.show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, _| Tile::new(name(*key))).response)
            },
            padded: padded!(TileGridStyle),
        },
        Case {
            name: "SwatchTable",
            show: |ui, count, sizing| {
                let entries: Vec<(Label, Srgba)> = (0..2 * count).map(|at| (Label::from(name(at)), Srgba::BLACK)).collect();
                let out = SwatchTable::new("Items", &entries).wells(true).sizing(sizing).show_all(ui);
                (out.response.id, out.response.rect, Vec::new())
            },
            padded: padded!(SwatchTableStyle),
        },
        Case {
            name: "FindingsList",
            show: |ui, count, sizing| {
                let keys: Vec<u64> = (0..count as u64).collect();
                let list = FindingsList::new("Items").sizing(sizing);
                seen!(list.show_items(ui, &keyed(&keys, |key: &u64| *key), &mut |key, _| ListRow::new(name(*key as usize))))
            },
            padded: padded!(FindingsListStyle),
        },
        Case {
            name: "EventList",
            show: |ui, count, sizing| {
                let keys: Vec<u64> = (0..count as u64).collect();
                let list = EventList::new("Items").sizing(sizing);
                seen!(list.show_items(ui, &keyed(&keys, |key: &u64| *key), &mut |key, _| ListRow::new(name(*key as usize))))
            },
            padded: padded!(EventListStyle),
        },
        Case {
            name: "UndoList",
            show: |ui, count, sizing| {
                let keys: Vec<usize> = (0..count).collect();
                let list = UndoList::new("Items").sizing(sizing);
                seen!(list.show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, _| ListRow::new(name(*key))))
            },
            padded: padded!(UndoListStyle),
        },
    ]
}

/// Columns that share the width, one twice as wide as the other, and at most `most` rows.
fn table(ui: &mut Ui, count: usize, sizing: Sizing, most: Option<u16>) -> Seen {
    const NAME: ColumnKey = ColumnKey::new("name");
    const KIND: ColumnKey = ColumnKey::new("kind");
    let keys: Vec<usize> = (0..count).collect();
    let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(2.0)), ColumnSpec::new(KIND, "Kind", ColumnWidth::fill(1.0))];
    let table = Table::new("Items", columns).sizing(sizing);
    let table = if let Some(most) = most { table.max_rows(most) } else { table };
    seen!(table.show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, icx| ListRow::new(name(*key)).cells(icx.cells())))
}

/// The room of a padded collection.
const ROOM: f32 = 300.0;

/// How a collection is shown: its rows, which scroll in `ROOM` or fit in it, its size, the direction and its place in
/// `PADDINGS`.
type Show = (usize, Sizing, Direction, usize);

const SHOWS: [Show; 4] = [
    (14, Sizing::Fill, Direction::Rtl, 1),
    (14, Sizing::Content, Direction::Ltr, 1),
    (3, Sizing::Fill, Direction::Ltr, 0),
    (3, Sizing::Content, Direction::Rtl, 0),
];

/// The ways of `SHOWS` a collection is shown in this trial: a log lays out its rows as a `List` does, so it needs no more
/// than scrolling rows, in both directions.
fn shows(case: &Case, direction: Direction) -> impl Iterator<Item = (usize, Show)> + use<> {
    let most = if matches!(case.name, "FindingsList" | "EventList" | "UndoList") { 2 } else { SHOWS.len() };
    SHOWS.into_iter().enumerate().take(most).filter(move |(_, show)| show.2 == direction)
}

/// Shows `show` in a `Ui` over `rect`.
fn at<R>(ui: &mut Ui, rect: Rect, show: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().max_rect(rect), show).inner
}

/// What a collection with a padding, `padded`, shows other than `plain`, the one without in the room the padding leaves:
/// it is that one with the padding around it, its rows and cells moved in from the edges.
fn other((plain, expected): (Rect, &[Rect]), (rect, got): (Rect, &[Rect]), padding: Insets, direction: Direction) -> Option<String> {
    let near = |a: Rect, b: Rect| (a.min - b.min).abs().max_elem() < 0.5 && (a.max - b.max).abs().max_elem() < 0.5;
    let left = if direction == Direction::Rtl { padding.end } else { padding.start };
    let inner = Rect::from_min_size(rect.min + vec2(left, padding.top), rect.size() - taken(padding));
    let by = inner.min - plain.min;
    let same = expected.len() == got.len() && expected.iter().zip(got).all(|(a, b)| near(a.translate(by), *b));
    (!near(plain.translate(by), inner) || !same).then(|| {
        let first = expected.first().map(|row| row.translate(by));
        let (count, room) = (expected.len(), plain.translate(by));
        format!("{} rows and cells from {:?} in {inner:?}, not {count} from {first:?} in {room:?}", got.len(), got.first())
    })
}

/// What `padding` takes of the width and of the height.
fn taken(padding: Insets) -> Vec2 {
    vec2(padding.start + padding.end, padding.top + padding.bottom)
}

/// The area in the row `line` and the column `column` of a frame with one collection in each area, clear of the others.
fn area(column: usize, line: usize, size: Vec2) -> Rect {
    Rect::from_min_size(pos2(column as f32, line as f32) * (ROOM + 40.0), size)
}

/// A collection with a padding shows what one without shows in the room the padding leaves: the same rows, columns and
/// cells, moved in from the edges.
#[trial]
fn a_collections_padding_goes_around_its_rows() {
    // A collection's rooms stand in one line: for each way to show it the one without the padding, then the padded one.
    let place = |case: usize, show: usize, padded: bool| area(2 * show + usize::from(padded), case, Vec2::splat(ROOM));
    let seen: Rc<RefCell<Vec<Seen>>> = Rc::default();
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = Vec::new();
        let direction = Env::of(ui).direction;
        for (line, case) in cases().into_iter().enumerate() {
            for (column, (count, sizing, _, padding)) in shows(&case, direction) {
                for padded in [false, true] {
                    let mut room = place(line, column, padded);
                    if !padded {
                        room.max -= taken(PADDINGS[padding]);
                    }
                    let scope = |scope: &mut Overrides| {
                        if padded {
                            case.padded[padding](scope)
                        }
                    };
                    let show = |ui: &mut Ui| {
                        let stack = Stack::new().fill().id_salt((line, column, padded));
                        stack.show(ui, |ui, _| (case.show)(ui, count, sizing)).inner.expect("the area shows")
                    };
                    shown.push(at(ui, room, |ui| with_env(ui, scope, show)));
                }
            }
        }
        *seen.borrow_mut() = shown;
    });
    fixture.room(vec2(2800.0, 2400.0));
    let mut wrong = Vec::new();
    for direction in [Direction::Ltr, Direction::Rtl] {
        fixture.direction(direction).idle(2);
        let options: Vec<Rect> = fixture.by_role(Role::LIST_BOX_OPTION).iter().map(|option| option.rect).collect();
        let mut shown = out.borrow().clone().into_iter();
        for (line, case) in cases().iter().enumerate() {
            for (column, show) in shows(case, direction) {
                let [(plain, expected), (rect, got)] = [false, true].map(|padded| {
                    let (id, rect, mut inside) = shown.next().expect("a collection in every room");
                    if fixture.part_rect(id, PartKey::new("items_scroll_x")).is_some() {
                        wrong.push(format!("{} {show:?}, padded {padded}: a sideways scroll bar", case.name));
                    }
                    let place = place(line, column, padded).expand(20.0);
                    inside.extend(options.iter().filter(|option| place.contains(option.center())));
                    (rect, inside)
                });
                assert!(!expected.is_empty(), "{} {show:?} shows its rows", case.name);
                let other = other((plain, &expected), (rect, &got), PADDINGS[show.3], direction);
                wrong.extend(other.map(|other| format!("{} {show:?}: {other}", case.name)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Where a table stands: how much of its room's height it gets and from what its width comes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Host {
    /// It shows at most four of its rows.
    Capped,
    /// It shares a height too short for both with a list that fills as well, and keeps its least.
    Shared,
    /// A column sized from its content.
    Content,
    /// It shares the width with a list, and its columns run past its share.
    Beside,
}

fn hosted(ui: &mut Ui, host: Host) -> Seen {
    let list = |ui: &mut Ui, sizing: Sizing| {
        let keys = [0_usize, 1];
        let _ = List::new("Others").sizing(sizing).show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |_, _| ListRow::new("Other"));
    };
    let shown = match host {
        Host::Capped => Stack::new().fill().show(ui, |ui, _| table(ui, 14, Sizing::Fill, Some(4))).inner,
        Host::Shared => {
            let both = |ui: &mut Ui| {
                let shown = table(ui, 14, Sizing::Fill, None);
                list(ui, Sizing::Fill);
                shown
            };
            Stack::new().fill().show(ui, |ui, _| both(ui)).inner
        }
        Host::Content => Stack::new().sizing(Sizing::Content).show(ui, |ui, _| table(ui, 3, Sizing::Fill, None)).inner,
        Host::Beside => {
            let both = |ui: &mut Ui| {
                const WIDE: ColumnKey = ColumnKey::new("wide");
                let keys: Vec<usize> = (0..14).collect();
                let columns = vec![ColumnSpec::new(WIDE, "Wide", ColumnWidth::Fixed(220.0))];
                let wide = Table::new("Items", columns).sizing(Sizing::FillWidth);
                let shown =
                    seen!(wide.show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, icx| ListRow::new(name(*key)).cells(icx.cells())));
                list(ui, Sizing::FillWidth);
                shown
            };
            Row::new().fill_width().show(ui, |ui, _| both(ui)).inner
        }
    };
    shown.expect("the table shows")
}

/// The padding counts once in what a table asks of its host too: under a cap on its rows, in a height it shares, in a
/// host sized from its content, and where a scroll bar takes room once the width is shared.
#[trial]
fn a_hosts_room_holds_a_tables_padding() {
    const HOSTS: [(Host, f32); 4] = [(Host::Capped, 300.0), (Host::Shared, 80.0), (Host::Content, 300.0), (Host::Beside, 200.0)];
    let padding = PADDINGS[1];
    let seen: Rc<RefCell<Vec<[Seen; 2]>>> = Rc::default();
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [_, uneven]: [Change; 2] = padded!(TableStyle);
        let mut shown = Vec::new();
        for (line, (host, height)) in HOSTS.into_iter().enumerate() {
            shown.push([false, true].map(|padded| {
                let room = vec2(ROOM, height) - if padded { Vec2::ZERO } else { taken(padding) };
                let scope = |scope: &mut Overrides| {
                    if padded {
                        uneven(scope)
                    }
                };
                let area = area(usize::from(padded), line, room);
                let builder = UiBuilder::new().max_rect(area).id_salt((line, padded));
                ui.scope_builder(builder, |ui| with_env(ui, scope, |ui| hosted(ui, host))).inner
            }));
        }
        *seen.borrow_mut() = shown;
    });
    fixture.room(vec2(800.0, 1400.0)).settle();
    let mut wrong = Vec::new();
    for ((host, _), [plain, padded]) in HOSTS.into_iter().zip(out.borrow().iter()) {
        if host == Host::Beside {
            let (plain, padded) = (plain.1.height() + taken(padding).y, padded.1.height());
            if (plain - padded).abs() > 0.5 {
                wrong.push(format!("{host:?}: {padded} high, not {plain}"));
            }
        } else {
            let other = other((plain.1, &plain.2), (padded.1, &padded.2), padding, Direction::Ltr);
            wrong.extend(other.map(|other| format!("{host:?}: {other}")));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// A swatch table higher than its rows of cells.
static HIGH_TABLE: Adjust<SwatchTableStyle> = Adjust::new("test.high-table", |style, _| style.metrics.min_size.y = 400.0);

/// The room kept for a swatch table whose cells are still to come is as high as the table with its padding and its least
/// height.
#[trial]
fn a_swatch_room_is_as_high_as_its_table() {
    let [_, uneven]: [Change; 2] = padded!(SwatchTableStyle);
    let heights = |change: Change| {
        let seen = Rc::new(Cell::new([0.0; 2]));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            with_env(ui, change, |ui| {
                Stack::new().show(ui, |ui, _| {
                    let entries = vec![(Label::from("Black"), Srgba::BLACK); 40];
                    let table = SwatchTable::new("Items", &entries).wells(true).show_all(ui).response.rect.height();
                    seen.set([table, SwatchRoom::new(40).wells(true).show(ui).rect.height()]);
                });
            });
        });
        fixture.room(vec2(ROOM, 900.0)).settle();
        out.get()
    };
    let [plain, _] = heights(|_| {});
    for change in [uneven, |scope| _ = scope.adjust(&HIGH_TABLE)] {
        let [table, room] = heights(change);
        assert!(table > plain && (table - room).abs() < 0.5, "the table is {table} high, its room {room}");
    }
}

/// Without an adjustment the strip lead stands once before the first tab, and a strip that takes its width from its
/// tabs asks for the lead beside the style's padding.
#[trial]
fn an_unadjusted_tab_strip_keeps_its_lead() {
    const PAGES: [&str; 3] = ["General", "Recording and monitoring", "Keys"];
    const KINDS: [(TabKind, TabWidth); 2] = [(TabKind::Ribbon, TabWidth::Natural), (TabKind::Text, TabWidth::Even)];
    /// The room's width, and whether the strip takes its own from its tabs.
    const HOSTS: [(f32, bool); 3] = [(600.0, true), (600.0, false), (150.0, true)];
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = Vec::new();
        for (line, (kind, width)) in KINDS.into_iter().enumerate() {
            for (at_host, (room, from_tabs)) in HOSTS.into_iter().enumerate() {
                let salt = shown.len();
                let strip = |ui: &mut Ui| {
                    let keys = [0_usize, 1, 2];
                    let strip = TabStrip::new("Pages").kind(kind).width(width).shown(0);
                    let out = strip.show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, _| Tab::new(PAGES[*key]));
                    // A measuring run places no tab.
                    let tabs = out.tab_rects.iter().map(|(_, tab)| *tab).reduce(Rect::union).unwrap_or(Rect::NOTHING);
                    (out.response.response.rect, tabs, Env::of(ui).tokens.space.pad.regular)
                };
                let got = at(ui, area(2 * at_host, line, vec2(room, 100.0)), |ui| {
                    if from_tabs {
                        Row::new().sizing(Sizing::Content).id_salt(salt).show(ui, |ui, _| strip(ui)).inner
                    } else {
                        Stack::new().fill_width().id_salt(salt).show(ui, |ui, _| strip(ui)).inner
                    }
                });
                shown.push(got.expect("the strip shows"));
            }
        }
        *seen.borrow_mut() = shown;
    });
    fixture.room(Vec2::splat(2000.0)).settle();
    let hosts = KINDS.into_iter().flat_map(|(kind, _)| HOSTS.map(|host| (kind, host)));
    for ((kind, (room, from_tabs)), &(strip, tabs, lead)) in hosts.zip(out.borrow().iter()) {
        assert!((tabs.left() - strip.left() - lead).abs() < 0.01, "{kind:?}: the lead stands once before the first tab: {tabs:?} in {strip:?}");
        let expected = match (from_tabs, room > 300.0) {
            (true, true) => tabs.width() + 2.0 * lead,
            (true, false) => room + lead,
            (false, _) => room,
        };
        let wide = strip.width();
        assert!((wide - expected).abs() < 0.01, "{kind:?} in {room}, from its tabs {from_tabs}: {wide} wide, not {expected}");
    }
}
