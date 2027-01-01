//! `Adjust` on the side of a glyph, a button or a lamp, and on a tree's indent: what is drawn and what takes presses lie
//! inside the component.

use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, IconId, ItemSource, PartKey};
use craft_theme::variant::Tone;
use craft_theme::{AppSizes, ControlSize};
use craft_ui::choice::{Switch, SwitchLook, SwitchStyle};
use craft_ui::contract::{Bind, CollectionEvent, ColumnSpec, Entry, Props as _, Show as _, ShowCollection as _, ShowContainer as _, ToggleColumn};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow, ListRowStyle, ToggleCell, TreeIndent};
use craft_ui::menu::{Menu, MenuIcon, MenuIconRow, MenuIconRowStyle};
use craft_ui::pickers::{ComboBox, DatePicker, Select, SelectFaceStyle, SelectLook};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Overrides, RootEnv, with_env};
use craft_ui::style::Adjust;
use craft_ui::tabs::{Tab, TabKind, TabShows, TabStyle};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{FieldStyle, NumberField, NumberPick, TextField};
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, Tile, TileBadge, TileStyle};
use egui::{Id, Rect, Response, Shape, TextureId, Ui, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

type Change = fn(&mut Overrides);

static FIELD_GLYPH: Adjust<FieldStyle> = Adjust::new("test.field-glyph", |style, _| style.glyph.side *= 2.0);
static FIELD_BUTTON: Adjust<FieldStyle> = Adjust::new("test.field-button", |style, _| style.button *= 2.0);
static FACE_ICON: Adjust<SelectFaceStyle> = Adjust::new("test.face-icon", |style, _| style.chevron.side *= 2.0);
static FACE_MARK: Adjust<SelectFaceStyle> = Adjust::new("test.face-mark", |style, _| style.mark *= 2.0);
static TAB_ICON: Adjust<TabStyle> = Adjust::new("test.tab-side", |style, _| style.icon.side *= 2.0);
static LAMP: Adjust<SwitchStyle> = Adjust::new("test.lamp", |style, _| style.lamp_face *= 2.0);
static LARGE_LAMP: Adjust<SwitchStyle> = Adjust::new("test.large-lamp", |style, _| style.lamp_face *= 3.0);
static PILL: Adjust<TileStyle> = Adjust::new("test.pill", |style, _| style.pill_icon.side *= 2.0);
static MENU_GLYPH: Adjust<MenuIconRowStyle> = Adjust::new("test.menu-glyph", |style, _| style.glyph.side *= 3.0);
static INDENT: Adjust<ListRowStyle> = Adjust::new("test.indent", |style, _| style.sizes.indent *= 2.0);

/// What `shape` draws, text aside.
fn drawn(shape: &Shape) -> Option<Rect> {
    match shape {
        Shape::Noop | Shape::Text(_) => None,
        _ => Some(shape.visual_bounding_rect()).filter(|rect| rect.is_positive()),
    }
}

/// Where `shape` draws an icon.
fn icon(shape: &Shape) -> Option<Rect> {
    drawn(shape).filter(|_| shape.texture_id() != TextureId::default() && !matches!(shape, Shape::Text(_)))
}

/// A component of a style field that sets a side, the change that doubles it, and the part placed by it.
struct Case {
    name: &'static str,
    show: fn(&mut Ui) -> Response,
    change: Change,
    part: Option<PartKey>,
}

fn search(ui: &mut Ui) -> Response {
    TextField::search("Find", Bind::given("eye".to_owned())).show(ui).response
}

fn select(ui: &mut Ui, look: fn(Select<'_, u8>) -> Select<'_, u8>) -> Response {
    let entries = [Entry::new(0u8, "Left"), Entry::new(1u8, "Right")];
    look(Select::new("Side", Bind::given(0u8), &entries)).show(ui).response
}

fn tab(ui: &mut Ui, kind: TabKind, shows: TabShows) -> Response {
    Tab::new("Map").kind(kind).shows(shows).icon(IconId::new("eye")).show(ui).response
}

const CASES: [Case; 11] = [
    Case { name: "a field's glyph", show: search, change: |scope| _ = scope.adjust(&FIELD_GLYPH), part: None },
    Case { name: "a field's button", show: search, change: |scope| _ = scope.adjust(&FIELD_BUTTON), part: Some(PartKey::new("clear")) },
    Case {
        name: "a date field's button",
        show: |ui| DatePicker::new("Due", Bind::given(None)).show(ui).response,
        change: |scope| _ = scope.adjust(&FIELD_BUTTON),
        part: Some(PartKey::new("calendar")),
    },
    Case {
        name: "a combo box's button",
        show: |ui| ComboBox::new("Size", Bind::given(String::new()), &[Entry::new("12".to_owned(), "12")]).show(ui).edit.response,
        change: |scope| _ = scope.adjust(&FIELD_BUTTON),
        part: Some(PartKey::new("chevron")),
    },
    Case {
        name: "a number field's button",
        show: |ui| {
            let presets = [Entry::new(NumberPick::Number(4.0), "4")];
            NumberField::new("Width", Bind::given(Some(4.0))).presets(&presets).show(ui).edit.response
        },
        change: |scope| _ = scope.adjust(&FIELD_BUTTON),
        part: Some(PartKey::new("presets")),
    },
    Case {
        name: "a select's icon",
        show: |ui| select(ui, |select| select.face_icon(IconId::new("eye"))),
        change: |scope| _ = scope.adjust(&FACE_ICON),
        part: None,
    },
    Case {
        name: "a select's mark",
        show: |ui| select(ui, |select| select.look(SelectLook::Mark).mark(IconSpec::svg(IconId::new("eye")))),
        change: |scope| _ = scope.adjust(&FACE_MARK),
        part: None,
    },
    Case {
        name: "a filled tab's icon",
        show: |ui| tab(ui, TabKind::Filled, TabShows::Title),
        change: |scope| _ = scope.adjust(&TAB_ICON),
        part: None,
    },
    Case { name: "a text tab's icon", show: |ui| tab(ui, TabKind::Text, TabShows::Title), change: |scope| _ = scope.adjust(&TAB_ICON), part: None },
    Case {
        name: "an icon alone in a tab",
        show: |ui| tab(ui, TabKind::Filled, TabShows::Icon),
        change: |scope| _ = scope.adjust(&TAB_ICON),
        part: None,
    },
    Case {
        name: "a lamp",
        show: |ui| Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Mute").show(ui).response,
        change: |scope| _ = scope.adjust(&LAMP),
        part: None,
    },
];

/// The rect of what `case` shows under the app's `sizes`, of its part, and what it draws, but for the window behind it.
fn shown(case: &Case, sizes: &str, change: Change) -> (Rect, Option<Rect>, Vec<Rect>) {
    let seen = Rc::new(Cell::new((Id::NULL, Rect::NOTHING)));
    let (out, show) = (seen.clone(), case.show);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            let response = with_env(ui, change, show);
            out.set((response.id, response.rect));
        });
    });
    let mut root = RootEnv::new();
    root.sizes = Arc::new(AppSizes::parse(format!("{{ \"all\": {{ {sizes} }} }}").as_bytes()).expect("valid app sizes"));
    fixture.root(root).room(vec2(300.0, 300.0)).settle();
    let (id, rect) = seen.get();
    let part = case.part.map(|key| fixture.part_rect(id, key).unwrap_or_else(|| panic!("{}: the part is shown", case.name)));
    let own = |at: &Rect| rect.contains(at.center()) && at.height() < 2.0 * rect.height();
    let shapes = fixture.frame_shapes().iter().filter_map(drawn).filter(own).collect();
    (rect, part, shapes)
}

#[trial]
fn a_component_holds_a_side_an_app_doubled() {
    let mut wrong = Vec::new();
    for case in &CASES {
        let (plain, own, _) = shown(case, "", |_| {});
        let (rect, part, shapes) = shown(case, "", case.change);
        let room = rect.expand(1.0);
        if rect.area() <= plain.area() || own.zip(part).is_some_and(|(own, part)| part.height() <= own.height()) {
            wrong.push(format!("{}: {rect:?} with {part:?} did not grow from {plain:?} with {own:?}", case.name));
        }
        wrong.extend(shapes.iter().chain(&part).filter(|at| !room.contains_rect(**at)).map(|at| format!("{}: {at:?} leaves {rect:?}", case.name)));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An app's own sizes that make the glyphs larger than the component leave it its height.
#[trial]
fn a_token_larger_than_the_component_leaves_its_height() {
    const GLYPHS: &str = r#""size.icon.sm": 32, "size.icon.md": 32, "size.icon.lg": 32"#;
    for case in CASES.iter().filter(|case| case.part.is_none()) {
        let (plain, sized) = (shown(case, "", |_| {}).0, shown(case, GLYPHS, |_| {}).0);
        assert_eq!(sized.height(), plain.height(), "{}: {sized:?} against {plain:?}", case.name);
    }
}

/// A lamp in a cell of a fixed size, a badge's glyph and a menu's icons stay in the place they have.
#[trial]
fn a_glyph_in_a_place_of_its_own_stays_in_it() {
    let shapes = |change: Change, show: fn(&mut Ui) -> Rect| {
        let seen = Rc::new(Cell::new(Rect::NOTHING));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| out.set(with_env(ui, change, show)));
        fixture.room(vec2(300.0, 300.0)).settle();
        (seen.get(), fixture.frame_shapes())
    };

    let (cell, lamp) = shapes(
        |scope| _ = scope.adjust(&LARGE_LAMP),
        |ui| {
            let side = craft_ui::style::StyleCx::with_root(ui.ctx(), |cx| cx.control_of(ControlSize::Sm).height);
            let cell = Rect::from_min_size(ui.max_rect().center(), Vec2::splat(side));
            Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Mute").show_at(ui, cell);
            cell
        },
    );
    let mut wrong = Vec::new();
    let own = lamp.iter().filter_map(drawn).filter(|at| cell.contains(at.center()) && at.height() < 2.0 * cell.height());
    wrong.extend(own.filter(|at| !cell.expand(1.0).contains_rect(*at)).map(|at| format!("the lamp {at:?} leaves its cell {cell:?}")));

    let (tile, badge) = shapes(
        |scope| _ = scope.adjust(&PILL),
        |ui| {
            let glyph = BadgeKind::Glyph(IconId::new("eye"));
            Tile::new("Photo").badge(TileBadge::new(BadgeSlot::StartTop, glyph, Tone::Neutral, None)).show(ui).response.rect
        },
    );
    let glyph = badge.iter().filter_map(icon).find(|at| tile.contains(at.center())).expect("the badge's glyph is drawn");
    let plain = badge.iter().filter(|shape| icon(shape).is_none()).filter_map(drawn);
    if !plain.into_iter().any(|at| at.expand(0.5).contains_rect(glyph) && at.width() < tile.width() / 2.0) {
        wrong.push(format!("the glyph {glyph:?} is larger than its pill"));
    }

    let (row, menu) = shapes(
        |scope| _ = scope.adjust(&MENU_GLYPH),
        |ui| {
            let icons = [MenuIcon::new(IconId::new("eye"), "Show"), MenuIcon::new(IconId::new("lock"), "Lock")];
            let shown = Menu::inline("Rows").show(ui, |ui, _| MenuIconRow::new("Layer", &icons).show(ui).response.rect);
            shown.inner.unwrap_or(Rect::NOTHING)
        },
    );
    let glyphs: Vec<_> = menu.iter().filter_map(icon).filter(|at| row.contains(at.center())).collect();
    let [show, lock] = glyphs[..] else { panic!("the row draws its icons: {glyphs:?}") };
    if !row.expand(0.5).contains_rect(show) || show.right() > lock.left() {
        wrong.push(format!("{show:?} and {lock:?} in {row:?}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

const EYE: ColumnKey = ColumnKey::new("eye");
const NAME: ColumnKey = ColumnKey::new("name");

/// A row and its sub-row, `SUB_ROW`, one level in.
struct Effects;

const SUB_ROW: usize = 1;

impl DisplayOrder<usize> for Effects {
    fn len(&self) -> usize {
        SUB_ROW + 1
    }

    fn key(&self, at: usize) -> usize {
        at
    }
}

impl ItemSource<usize> for Effects {
    fn sub_row(&self, at: usize) -> Option<usize> {
        (at == SUB_ROW).then_some(1)
    }
}

/// The key of the row whose eye a press on the eye drawn in the sub-row flips, and how far in that eye is drawn.
fn flipped(change: Change) -> (Option<usize>, f32) {
    let flips = Rc::new(Cell::new(None));
    let out = flips.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        with_env(ui, change, |ui| {
            let shown = List::new("Layers").columns(columns).show_items(ui, &Effects, &mut |key, icx| {
                ListRow::new(["Layer", "Shadow"][*key]).cells(icx.cells()).toggle(ToggleCell::eye(EYE, true))
            });
            for event in shown.events {
                if let CollectionEvent::Toggle(edit) = event {
                    out.set(edit.value().map(|edit| edit.key));
                }
            }
        });
    });
    fixture.room(vec2(300.0, 200.0)).settle();
    let eye = fixture.frame_shapes().iter().filter_map(icon).max_by(|a, b| a.top().total_cmp(&b.top())).expect("the sub-row's eye is drawn");
    fixture.click_at(eye.center()).settle();
    (flips.get(), eye.left())
}

/// A press on the eye drawn in a sub-row flips it, also when an app indents the rows further, over a host's own step or
/// the size set's.
#[trial]
fn a_sub_rows_toggle_takes_presses_where_an_app_indents_it() {
    let (plain, start) = flipped(|_| {});
    let (deep, further) = flipped(|scope| _ = scope.adjust(&INDENT));
    let (host, furthest) = flipped(|scope| _ = scope.adjust(&INDENT).values.set(TreeIndent::new(40.0)));
    assert!(start < further && further < furthest, "the eye is drawn at {start}, {further} and {furthest}");
    assert_eq!([plain, deep, host], [Some(SUB_ROW); 3], "the press flips the sub-row's eye");
}
