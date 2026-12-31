//! `Adjust` on the room around a control's parts: what is drawn stays where it takes presses and in line with the parts
//! beside it.

use craft_behavior::{IconId, Insets, Mixed};
use craft_i18n::Direction;
use craft_theme::TypeRole;
use craft_ui::buttons::{IconButton, PopupMark, SplitButton, SplitButtonStyle};
use craft_ui::contract::{Bind, Entry, LeastWidth, MeasureCx, PaintUi, PopupKind, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::graph::{Node, NodeId, NodeKind, NodeStyle};
use craft_ui::layout_components::{LayoutStyle, Stack};
use craft_ui::list::{ListRow, ListRowStyle};
use craft_ui::menu::{Menu, MenuDetailPlace, MenuItem, MenuItemStyle};
use craft_ui::pickers::{
    Anchor9, Calendar, CalendarStyle, CalendarView, DatePrecision, PickedDate, ReferencePoint, ReferencePointLook, ReferencePointStyle,
};
use craft_ui::primitives::HAlign;
use craft_ui::runtime::env::{Label, Overrides, with_env};
use craft_ui::style::{Adjust, OwnIcons, marks};
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::{PointPicker, PointPickerStyle, RangeSlider, RangeSliderStyle};
use egui::{Rect, Shape, TextureId, Ui, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;

type Change = fn(&mut Overrides);

/// The room the adjustments below put before a control's content.
const ASIDE: f32 = 40.0;
/// How far apart two places may be that are the same but for the rounding to pixels.
const SAME: f32 = 0.5;

static ROOMY_SQUARES: Adjust<ReferencePointStyle> = Adjust::new("test.roomy-squares", |style, _| style.metrics.min_size = Vec2::splat(3.0 * ASIDE));
static WELL_ASIDE: Adjust<PointPickerStyle> = Adjust::new("test.well-aside", |style, _| style.metrics.padding.start = ASIDE);
static RANGE_ASIDE: Adjust<RangeSliderStyle> = Adjust::new("test.range-aside", |style, _| style.metrics.padding.start = ASIDE);
static NODE_ASIDE: Adjust<NodeStyle> = Adjust::new("test.node-aside", |style, _| {
    let end = style.metrics.padding.end;
    style.metrics.padding = Insets::new(end + ASIDE, end, end, end);
});
static SPLIT_ASIDE: Adjust<SplitButtonStyle> = Adjust::new("test.split-aside", |style, _| style.metrics.padding.end += ASIDE);
static LARGE_UNAVAILABLE: Adjust<CalendarStyle> = Adjust::new("test.large-unavailable", |style, _| style.unavailable.role = TypeRole::PageTitle);

static STACK_ASIDE: Adjust<LayoutStyle> = Adjust::new("test.stack-aside", |style, _| style.metrics.padding = Insets::new(ASIDE, 0.0, ASIDE, 0.0));

/// `show` settled in a scope with `change`, at the start of a column.
fn fixture(direction: Direction, change: Change, show: impl Fn(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| with_env(ui, change, &show));
    });
    fixture.direction(direction).room(vec2(400.0, 400.0)).settle();
    fixture
}

/// The rectangles drawn inside `within`, itself left out.
fn rects(fixture: &mut Fixture, within: Rect) -> Vec<Rect> {
    let rect = |shape: &Shape| if let Shape::Rect(shape) = shape { Some(shape.rect) } else { None };
    let inside = |at: &Rect| at.is_positive() && within.expand(SAME).contains_rect(*at) && *at != within;
    fixture.frame_shapes().iter().filter_map(rect).filter(inside).collect()
}

/// A press on the last square drawn picks the last point, also in a picker an app gives more room than its squares take.
#[trial]
fn a_press_on_a_drawn_square_picks_its_point() {
    for change in [(|_| {}) as Change, |scope| _ = scope.adjust(&ROOMY_SQUARES)] {
        let picked = Rc::new(Cell::new((Some(Anchor9::TopLeft), Rect::NOTHING)));
        let out = picked.clone();
        let mut fixture = fixture(Direction::Ltr, change, move |ui| {
            let (mut value, _) = picked.get();
            let rect = ReferencePoint::new("Point", Bind::bound(&mut value)).look(ReferencePointLook::Squares).show(ui).response.rect;
            picked.set((value, rect));
        });
        let shown = out.get().1;
        let last = rects(&mut fixture, shown).into_iter().max_by(|a, b| (a.min.x + a.min.y).total_cmp(&(b.min.x + b.min.y)));
        fixture.click_at(last.expect("the squares are drawn").center()).settle();
        assert_eq!(out.get().0, Some(Anchor9::BottomRight), "{last:?} in {shown:?}");
    }
}

/// The well of a point picker takes presses past the padding an app gives it, and none in the padding.
#[trial]
fn a_wells_padding_takes_no_presses() {
    let start = [0.5; 2];
    let picked = |press: f32| {
        let seen = Rc::new(Cell::new((start.map(Mixed::Same), Rect::NOTHING)));
        let out = seen.clone();
        let mut fixture = fixture(
            Direction::Ltr,
            |scope| _ = scope.adjust(&WELL_ASIDE),
            move |ui| {
                let (mut value, _) = seen.get();
                let rect = PointPicker::new(Bind::bound(&mut value), 0.0..=1.0, 0.0..=1.0).label("Point").show(ui).response.rect;
                seen.set((value, rect));
            },
        );
        let rect = out.get().1;
        fixture.click_at(rect.left_center() + vec2(press, 0.0)).settle();
        out.get().0[0].same().copied().unwrap_or(f64::NAN)
    };
    assert_eq!(picked(ASIDE / 2.0), start[0], "a press in the padding");
    let edge = picked(ASIDE + 1.0);
    assert!(edge < start[0] / 10.0, "a press at the well's edge picks {edge}");
}

/// The padding an app adds at the end of a split button is the arrow part's, up to the chevron before it: a press there
/// leaves the action alone.
#[trial]
fn a_split_buttons_end_padding_is_the_arrows() {
    let runs = |change: Change, press: f32| {
        let seen = Rc::new(Cell::new((false, Rect::NOTHING)));
        let out = seen.clone();
        let mut fixture = fixture(Direction::Ltr, change, move |ui| {
            let output = SplitButton::new("Save", &[Entry::new(0u8, "Save a copy")]).show(ui);
            seen.set((seen.get().0 || output.activated, output.response.rect));
        });
        let rect = out.get().1;
        fixture.click_at(rect.right_center() - vec2(press, 0.0)).settle();
        out.get().0
    };
    let chevron = ASIDE + SAME;
    assert!(runs(|_| {}, chevron), "without the padding the action is there");
    for press in [SAME, chevron] {
        assert!(!runs(|scope| _ = scope.adjust(&SPLIT_ASIDE), press), "a press {press} from the end runs the action");
    }
}

/// Padding before a range slider moves the groove, the fill and the thumbs together, whichever way it reads.
#[trial]
fn a_range_sliders_fill_moves_with_its_thumbs() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let drawn = |change: Change| {
            let seen = Rc::new(Cell::new(Rect::NOTHING));
            let out = seen.clone();
            let mut fixture = fixture(direction, change, move |ui| {
                let ends = Bind::given((Mixed::Same(2.0), Mixed::Same(6.0)));
                seen.set(RangeSlider::new(ends, 0.0..=10.0).label("Range").show(ui).response.rect);
            });
            (rects(&mut fixture, out.get()), out.get())
        };
        let ((plain, around), (moved, wider)) = (drawn(|_| {}), drawn(|scope| _ = scope.adjust(&RANGE_ASIDE)));
        // The padding stands between the start edge, wherever the wider slider has it, and the content.
        let by = if direction == Direction::Rtl { wider.right() - around.right() - ASIDE } else { wider.left() - around.left() + ASIDE };
        let apart = |(a, b): (&Rect, &Rect)| (a.left() + by - b.left()).abs().max((a.right() + by - b.right()).abs());
        let most = plain.iter().zip(&moved).map(apart).fold(0.0, f32::max);
        assert!(!plain.is_empty() && plain.len() == moved.len() && most < SAME, "{direction:?}: {moved:?} against {plain:?}");
    }
}

/// A kind whose control fills the room it is given.
struct Wide;

impl NodeKind<()> for Wide {
    fn title(&self) -> &str {
        "Wide"
    }

    fn measure_controls(&self, _: &MeasureCx<'_, Node<'_, ()>>) -> Vec2 {
        vec2(4.0 * ASIDE, ASIDE)
    }

    fn controls(&self, ui: &mut PaintUi<'_>, rect: Rect) -> Option<()> {
        ui.child("control", rect, Text::new("Control"));
        None
    }
}

/// The veil of a dimmed node leaves its controls bare, whatever room an app keeps before them.
#[trial]
fn a_dimmed_nodes_veil_leaves_its_controls_bare() {
    let veiled = |change: Change| {
        let drawn = |dimmed: bool| {
            let seen = Rc::new(Cell::new(Rect::NOTHING));
            let out = seen.clone();
            let mut fixture = fixture(Direction::Ltr, change, move |ui| {
                seen.set(Node::new(NodeId::new(0), &Wide).dimmed(dimmed).show(ui).response.rect);
            });
            let control = fixture.by_label("Control").expect("the control is shown").rect;
            (rects(&mut fixture, out.get()), control)
        };
        let ((plain, _), (dimmed, control)) = (drawn(false), drawn(true));
        let veil: Vec<Rect> = dimmed.into_iter().filter(|at| !plain.contains(at)).collect();
        assert!(!veil.is_empty(), "the veil leaves the card bare around {control:?}");
        veil.iter().map(|at| at.intersect(control)).filter(Rect::is_positive).map(|over| over.width()).fold(0.0, f32::max)
    };
    let (plain, aside) = (veiled(|_| {}), veiled(|scope| _ = scope.adjust(&NODE_ASIDE)));
    assert!(aside < plain + SAME, "the veil covers {aside} of the controls, {plain} without the padding");
}

/// The day of a cell outside the bounds stands in the cell's middle in a larger type too, level with the day before it.
#[trial]
fn an_unavailable_day_stands_in_the_middle_of_its_cell() {
    let days = |change: Change| {
        let fixture = fixture(Direction::Ltr, change, |ui| {
            let day = PickedDate::day(2026, 2, 10);
            let view = CalendarView::open(Some(day), None, &[DatePrecision::Day], &craft_i18n::DateFormat::from_tag("en-US"));
            Calendar::new("Due date", view, None).max(day).show(ui);
        });
        ["10", "11"].map(|day| fixture.texts().iter().find(|run| run.text == day).expect("the day is painted").rect)
    };
    let ([_, plain], [open, large]) = (days(|_| {}), days(|scope| _ = scope.adjust(&LARGE_UNAVAILABLE)));
    assert!(large.height() > plain.height() && (large.center().y - open.center().y).abs() < 2.0 * SAME, "{large:?} beside {open:?}");
}

/// A stack of a role's width is as high as the lines its text shows, also with room at its sides that an app adds: the text
/// measures in the width it shows at.
#[trial]
fn a_padded_stack_of_a_roles_width_ends_with_its_text() {
    let ends = Rc::new(Cell::new((0.0, 0.0)));
    for words in (6..40).step_by(3) {
        let out = ends.clone();
        let mut fixture = fixture(
            Direction::Ltr,
            |scope| _ = scope.adjust(&STACK_ASIDE),
            move |ui| {
                let stack = Stack::new().width(LeastWidth::Palette);
                let shown = stack.show(ui, |ui, _| Text::new(Label::from("ordinary ".repeat(words))).show(ui).rect.bottom());
                if let Some(text) = shown.inner {
                    out.set((shown.output.rect.bottom(), text));
                }
            },
        );
        // Wider than the stack with its padding.
        fixture.room(vec2(1000.0, 800.0)).settle();
        let (stack, text) = ends.get();
        assert!((stack - text).abs() < SAME, "{words} words end at {text}, the stack at {stack}");
    }
}

/// The rects of the icons in `fixture`, in paint order.
fn icons(fixture: &mut Fixture) -> Vec<Rect> {
    let textured = |shape: &Shape| match shape {
        Shape::Rect(shape) => shape.brush.as_ref().is_some_and(|brush| brush.fill_texture_id != TextureId::default()),
        Shape::Mesh(mesh) => mesh.texture_id != TextureId::default(),
        _ => false,
    };
    fixture.frame_shapes().iter().filter(|shape| textured(shape)).map(Shape::visual_bounding_rect).collect()
}

/// An app's own icon for the arrow of a menu button hangs under the glyph and inside the button.
#[trial]
fn an_own_menu_arrow_stands_between_the_glyph_and_the_buttons_edge() {
    static STAR: OwnIcons = OwnIcons::new("test.menu-star", &[(marks::MENU_BUTTON, "star")]);
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = Fixture::new(|ui| {
            with_env(
                ui,
                |scope| _ = scope.own_icons(&STAR),
                |ui| _ = IconButton::new(IconId::new("plus")).label("Add").popup(PopupKind::Menu).popup_mark(PopupMark::Menu).show(ui),
            );
        });
        fixture.direction(direction);
        fixture.settle();
        let button = fixture.by_label("Add").expect("the button").rect;
        let shown = icons(&mut fixture);
        let [glyph, mark] = shown[..] else { panic!("the glyph and the mark show: {shown:?}") };
        assert!(mark.top() >= glyph.bottom() - SAME, "{direction:?}: the mark {mark:?} is under the glyph {glyph:?}");
        assert!(button.expand(SAME).contains_rect(mark), "{direction:?}: the mark {mark:?} is inside the button {button:?}");
    }
}

static CENTRED_ITEM: Adjust<MenuItemStyle> = Adjust::new("test.centred-item", |style, _| style.text.align = Some(HAlign::Center));
static ENDED_ITEM: Adjust<MenuItemStyle> = Adjust::new("test.ended-item", |style, _| style.text.align = Some(HAlign::End));
static CENTRED_ROW: Adjust<ListRowStyle> = Adjust::new("test.centred-row", |style, _| style.text.align = Some(HAlign::Center));
static ENDED_ROW: Adjust<ListRowStyle> = Adjust::new("test.ended-row", |style, _| style.text.align = Some(HAlign::End));

/// A label that an app centres or ends keeps clear of the detail after it on its line, which follows it in reading order.
#[trial]
fn a_detail_follows_a_label_wherever_the_look_puts_it() {
    const DETAIL: &str = "in the shared folder";
    fn item(ui: &mut Ui) {
        Menu::inline("Recent").show(ui, |ui, _| {
            MenuItem::new("A row that is wider than the label and the detail of the other one together").show(ui);
            MenuItem::new("Poster").detail(DETAIL).detail_place(MenuDetailPlace::After).show(ui);
        });
    }
    fn row(ui: &mut Ui) {
        let place = Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(300.0, 24.0));
        let _ = ListRow::new("Poster").detail(DETAIL).detail_after().show_at(ui, place);
    }
    type Case = (&'static str, fn(&mut Ui), Change);
    let cases: [Case; 4] = [
        ("centred item", item, |scope| _ = scope.adjust(&CENTRED_ITEM)),
        ("ended item", item, |scope| _ = scope.adjust(&ENDED_ITEM)),
        ("centred row", row, |scope| _ = scope.adjust(&CENTRED_ROW)),
        ("ended row", row, |scope| _ = scope.adjust(&ENDED_ROW)),
    ];
    for (name, show, change) in cases {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let mut fixture = Fixture::new(move |ui| with_env(ui, change, show));
            fixture.direction(direction);
            fixture.room(vec2(800.0, 400.0)).settle();
            let text = |wanted: &str| fixture.texts().iter().find(|run| run.text == wanted).expect("the text is painted").rect;
            let (label, detail) = (text("Poster"), text(DETAIL));
            let gap = if direction == Direction::Ltr { detail.left() - label.right() } else { label.left() - detail.right() };
            assert!(gap > 0.0, "{name}, {direction:?}: the detail {detail:?} follows the label {label:?}");
        }
    }
}
