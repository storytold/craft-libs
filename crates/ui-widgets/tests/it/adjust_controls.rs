//! `Adjust` on the controls: a field changed alone changes the measured control, and an app's change to a style
//! reaches the components that are laid out by a copy of it.

use craft_behavior::{IconId, Insets, Mixed};
use craft_theme::{Srgba, TypeRole};
use craft_ui::bars::{BreadcrumbBar, BreadcrumbBarStyle};
use craft_ui::buttons::{Link, LinkStyle, ToggleButton, ToggleButtonStyle};
use craft_ui::choice::{
    Checkbox, CheckboxStyle, Radio, RadioGroup, RadioStyle, Rating, RatingStyle, Segmented, SegmentedStyle, Swatch, SwatchStyle, SwatchTable,
};
use craft_ui::contract::{Bind, Entry, LabelStyle, Props as _, Show as _, ShowContainer as _};
use craft_ui::controls::disclosure::{Disclosure, DisclosureStyle};
use craft_ui::display::Progress;
use craft_ui::form::SliderField;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Label, Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{ChipField, FieldStyle, NumberField, TextField};
use craft_ui::value_drag::{
    AngleDial, AngleDialStyle, PointPicker, PointPickerStyle, RangeSlider, RangeSliderForm, RangeSliderStyle, Slider, SliderStyle, Thumb, ThumbRow,
    ThumbRowStyle, TrackFace,
};
use egui::{Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

type Shown = fn(&mut Ui) -> Vec2;
type ShownAt = fn(&mut Ui, egui::Rect);
type Change = fn(&mut Overrides);
type Holds = fn(Vec2, Vec2) -> bool;

/// The size `show` gives in a scope with `change`.
fn size(show: Shown, change: Change) -> Vec2 {
    let seen = Rc::new(Cell::new(Vec2::ZERO));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| seen.set(with_env(ui, change, show)));
    });
    fixture.room(egui::vec2(900.0, 900.0)).settle();
    out.get()
}

/// The size the adjustments below set, larger than any part they change and shorter than a track.
const BIG: f32 = 50.0;

static CHECK: Adjust<CheckboxStyle> = Adjust::new("test.check", |style, _| style.side = BIG);
static RADIO: Adjust<RadioStyle> = Adjust::new("test.radio", |style, _| style.icon = BIG);
static STAR: Adjust<RatingStyle> = Adjust::new("test.star", |style, _| style.lit.side = BIG);
static TURN: Adjust<DisclosureStyle> = Adjust::new("test.turn", |style, _| style.glyph.side = BIG);
static LINE: Adjust<SegmentedStyle> = Adjust::new("test.line", |style, _| style.metrics.min_size.y = BIG);
static THUMB: Adjust<RangeSliderStyle> = Adjust::new("test.thumb", |style, _| style.thumb_height = BIG);
static GROOVE: Adjust<SliderStyle> = Adjust::new("test.groove", |style, _| style.track.thickness = BIG);
static RAMP: Adjust<SliderStyle> = Adjust::new("test.ramp", |style, _| style.track.ramp = BIG);
static RANGE_GROOVE: Adjust<RangeSliderStyle> = Adjust::new("test.range-groove", |style, _| style.track.thickness = BIG);
static BAR: Adjust<RangeSliderStyle> = Adjust::new("test.bar", |style, _| style.bar_height = BIG);
static HANDLE: Adjust<ThumbRowStyle> = Adjust::new("test.handle", |style, _| style.thumb.y = BIG);
static SPAN: Adjust<ThumbRowStyle> = Adjust::new("test.span", |style, _| style.span = BIG);
static CHEVRON: Adjust<BreadcrumbBarStyle> = Adjust::new("test.chevron", |style, _| style.separator.side = BIG);
static SHORT: Adjust<SliderStyle> = Adjust::new("test.short", |style, _| style.length = BIG);
static WELL: Adjust<PointPickerStyle> = Adjust::new("test.well", |style, _| style.metrics.min_size = Vec2::splat(BIG));
static SCALE_RING: Adjust<AngleDialStyle> = Adjust::new("test.scale-ring", |style, _| style.scale_ring = BIG);
static SCALE_DOT: Adjust<AngleDialStyle> = Adjust::new("test.scale-dot", |style, _| style.scale_dot = BIG / 2.0);
static LARGE_DIAL: Adjust<AngleDialStyle> = Adjust::new("test.large-dial", |style, _| {
    style.metrics.min_size = Vec2::splat(2.0 * BIG);
    style.scale_ring = BIG;
});
static LINK: Adjust<LinkStyle> = Adjust::new("test.link", |style, _| style.text.role = TypeRole::PageTitle);
static TOGGLE: Adjust<ToggleButtonStyle> = Adjust::new("test.toggle", |style, _| style.text.role = TypeRole::PageTitle);
static CAPTION: Adjust<LabelStyle> = Adjust::new("test.caption", |style, _| style.name.role = TypeRole::PageTitle);
static CAPTION_LEAST: Adjust<LabelStyle> = Adjust::new("test.caption-least", |style, _| style.metrics.min_size.x = 900.0);
static CAPTION_SIDES: Adjust<LabelStyle> = Adjust::new("test.caption-sides", |style, _| style.metrics.padding.start = BIG);
static APART: Adjust<ToggleButtonStyle> = Adjust::new("test.apart", |style, _| style.metrics.gap = BIG);

fn check(ui: &mut Ui) -> Vec2 {
    Checkbox::new(Bind::given(true)).label("Check").show(ui).response.rect.size()
}

fn radio(ui: &mut Ui) -> Vec2 {
    let group = RadioGroup::new("Size", Bind::given(1u8));
    group.show(ui, |ui, _| Radio::new(1u8).label("One").show(ui).rect.size()).inner.unwrap_or_default()
}

fn rating(ui: &mut Ui) -> Vec2 {
    Rating::new(Bind::given(2u8), 5).label("Rating").show(ui).response.rect.size()
}

fn disclosure(ui: &mut Ui) -> Vec2 {
    Disclosure::new(Bind::given(true)).label("Details").show(ui).response.rect.size()
}

fn segments(ui: &mut Ui) {
    let entries = [Entry::new(0u8, "Left"), Entry::new(1u8, "Right")];
    Segmented::new("Align", Bind::given(0u8), &entries).show(ui);
}

fn range(ui: &mut Ui) -> Vec2 {
    let ends = Bind::given((Mixed::Same(2.0), Mixed::Same(6.0)));
    RangeSlider::new(ends, 0.0..=10.0).label("Range").show(ui).response.rect.size()
}

fn slider(ui: &mut Ui) -> Vec2 {
    Slider::new(Bind::given(4.0), 0.0..=10.0).label("Size").show(ui).response.rect.size()
}

fn faced_slider(ui: &mut Ui) -> Vec2 {
    let face = TrackFace::new(Progress::new(1.0).label("Face"));
    Slider::new(Bind::given(4.0), 0.0..=10.0).label("Size").track_face(face).show(ui).response.rect.size()
}

fn span(ui: &mut Ui) -> Vec2 {
    let ends = Bind::given((Mixed::Same(2.0), Mixed::Same(6.0)));
    RangeSlider::new(ends, 0.0..=10.0).form(RangeSliderForm::Span).label("Span").show(ui).response.rect.size()
}

fn thumbs(ui: &mut Ui) -> Vec2 {
    let row = ThumbRow::new(Bind::given(Mixed::each([2.0, 6.0])), 0.0..=10.0).thumbs([Thumb::new("Low"), Thumb::new("High")]);
    row.label("Row").show(ui).edit.response.rect.size()
}

fn path(ui: &mut Ui) -> Vec2 {
    let crumbs = [Entry::new(0u8, "Home"), Entry::new(1u8, "Photos")];
    BreadcrumbBar::new("Path", &crumbs).show(ui).response.rect.size()
}

fn point(ui: &mut Ui) -> Vec2 {
    // In a row, which gives the well the width it asks for.
    let row = Row::new().show(ui, |ui, _| {
        let point = Bind::given([Mixed::Same(0.5), Mixed::Same(0.5)]);
        PointPicker::new(point, 0.0..=1.0, 0.0..=1.0).label("Point").show(ui).response.rect.size()
    });
    row.inner.unwrap_or_default()
}

fn dial(ui: &mut Ui) -> Vec2 {
    AngleDial::new(Bind::given(20.0)).range(0.0..=100.0).sweep(135.0).scale(11).label("Pan").show(ui).response.rect.size()
}

fn link(ui: &mut Ui) -> Vec2 {
    Link::new("Read more").show(ui).rect.size()
}

fn toggle(ui: &mut Ui) -> Vec2 {
    ToggleButton::new("Bold", Bind::given(false)).show(ui).edit.response.rect.size()
}

fn one_icon(ui: &mut Ui) -> Vec2 {
    ToggleButton::new("Bold", Bind::given(true)).icon(IconId::new("plus")).icon_only().show(ui).edit.response.rect.size()
}

fn two_icons(ui: &mut Ui) -> Vec2 {
    let toggle = ToggleButton::new("Bold", Bind::given(true)).icon(IconId::new("plus")).trailing_icon(IconId::new("check"));
    toggle.icon_only().show(ui).edit.response.rect.size()
}

/// A stacked row whose caption is wider than the slider under it, so the caption's line sets the row's width.
fn captioned(ui: &mut Ui) -> Vec2 {
    let caption = "The strength of the noise over the whole picture, in per cent of the full range";
    SliderField::new(caption, Bind::given(4.0), 0.0..=10.0).show(ui).edit.response.rect.size()
}

#[trial]
fn one_field_changed_alone_changes_the_measured_control() {
    let high: Holds = |shared, adjusted| shared.y < BIG && adjusted.y >= BIG;
    let larger: Holds = |shared, adjusted| adjusted.x > shared.x + 1.0 && adjusted.y > shared.y;
    let around: Holds = |shared, adjusted| shared.y < 2.0 * BIG && adjusted.y >= 2.0 * BIG + 24.0;
    let rows: [(&str, Shown, Change, Holds); 24] = [
        ("check box side", check, |scope| _ = scope.adjust(&CHECK), high),
        ("radio circle", radio, |scope| _ = scope.adjust(&RADIO), high),
        ("star", rating, |scope| _ = scope.adjust(&STAR), |_, adjusted| adjusted.y >= BIG && adjusted.x >= 5.0 * BIG),
        ("disclosure", disclosure, |scope| _ = scope.adjust(&TURN), high),
        ("range thumb", range, |scope| _ = scope.adjust(&THUMB), high),
        ("slider groove", slider, |scope| _ = scope.adjust(&GROOVE), high),
        ("slider ramp", faced_slider, |scope| _ = scope.adjust(&RAMP), high),
        ("range groove", range, |scope| _ = scope.adjust(&RANGE_GROOVE), high),
        ("span bar", span, |scope| _ = scope.adjust(&BAR), high),
        ("row thumb", thumbs, |scope| _ = scope.adjust(&HANDLE), high),
        ("row span", thumbs, |scope| _ = scope.adjust(&SPAN), high),
        ("chevron", path, |scope| _ = scope.adjust(&CHEVRON), high),
        ("slider length", slider, |scope| _ = scope.adjust(&SHORT), |shared, adjusted| shared.x > 2.0 * BIG && (adjusted.x - BIG).abs() < 1.0),
        (
            "point well",
            point,
            |scope| _ = scope.adjust(&WELL),
            |shared, adjusted| shared.x > 2.0 * BIG && (adjusted - Vec2::splat(BIG)).length() < 1.0,
        ),
        ("ring of a dial's scale", dial, |scope| _ = scope.adjust(&SCALE_RING), around),
        ("dots of a dial's scale", dial, |scope| _ = scope.adjust(&SCALE_DOT), around),
        ("ring of a larger dial", dial, |scope| _ = scope.adjust(&LARGE_DIAL), |_, adjusted| adjusted.y > 3.0 * BIG),
        ("link role", link, |scope| _ = scope.adjust(&LINK), larger),
        ("toggle role", toggle, |scope| _ = scope.adjust(&TOGGLE), |shared, adjusted| adjusted.x > shared.x + 1.0),
        ("role of a slider field's caption", captioned, |scope| _ = scope.adjust(&CAPTION), |shared, adjusted| adjusted.x > shared.x + BIG),
        (
            "sides of a slider field's caption",
            captioned,
            |scope| _ = scope.adjust(&CAPTION_SIDES),
            |shared, adjusted| (adjusted.x - shared.x - BIG).abs() < 0.5,
        ),
        ("least width of a slider field's caption", captioned, |scope| _ = scope.adjust(&CAPTION_LEAST), |_, adjusted| adjusted.x > 900.0),
        ("gap of one icon", one_icon, |scope| _ = scope.adjust(&APART), |shared, adjusted| shared == adjusted),
        ("gap of two icons", two_icons, |scope| _ = scope.adjust(&APART), |shared, adjusted| adjusted.x > shared.x + BIG / 2.0),
    ];
    for (name, show, change, holds) in rows {
        let (shared, adjusted) = (size(show, |_| {}), size(show, change));
        assert!(holds(shared, adjusted), "{name}: {adjusted:?} against {shared:?}");
    }
}

/// The segments are as high as the strip an app makes higher, not a line of the shared height in it.
#[trial]
fn the_segments_fill_a_higher_strip() {
    let height = |change: Change| {
        let mut fixture = Fixture::new(move |ui| with_env(ui, change, segments));
        fixture.room(egui::vec2(900.0, 900.0)).settle();
        fixture.by_label("Left").expect("the segment is shown").rect.height()
    };
    let (shared, adjusted) = (height(|_| {}), height(|scope| _ = scope.adjust(&LINE)));
    assert!(shared < BIG && adjusted > BIG - 5.0, "{adjusted} against {shared}");
}

static CELL: Adjust<SwatchStyle> = Adjust::new("test.cell", |style, _| style.side = BIG);
static FIELD: Adjust<FieldStyle> = Adjust::new("test.field", |style, _| style.metrics.min_size.y = BIG);

fn swatch(ui: &mut Ui) -> Vec2 {
    Swatch::new("Black", Srgba::BLACK).show(ui).response.rect.size()
}

fn swatches(ui: &mut Ui) -> Vec2 {
    let entries = [(Label::from("Black"), Srgba::BLACK), (Label::from("White"), Srgba::WHITE)];
    SwatchTable::new("Colors", &entries).per_row(2).show_all(ui).response.rect.size()
}

fn text(ui: &mut Ui) -> Vec2 {
    TextField::new("Name", Bind::given(String::new())).show(ui).response.rect.size()
}

fn number(ui: &mut Ui) -> Vec2 {
    NumberField::new("Width", Bind::given(Some(4.0))).show(ui).edit.response.rect.size()
}

fn select(ui: &mut Ui) -> Vec2 {
    let entries = [Entry::new(0u8, "Left"), Entry::new(1u8, "Right")];
    Select::new("Side", Bind::given(0u8), &entries).show(ui).response.rect.size()
}

fn chips(ui: &mut Ui) -> Vec2 {
    ChipField::new("Tags", Bind::given(vec!["one".to_owned()])).show(ui).edit.response.rect.size()
}

#[trial]
fn a_change_to_a_style_reaches_the_components_laid_out_by_it() {
    let rows: [(&str, Shown, Change); 6] = [
        ("swatch", swatch, |scope| _ = scope.adjust(&CELL)),
        ("swatch table", swatches, |scope| _ = scope.adjust(&CELL)),
        ("text field", text, |scope| _ = scope.adjust(&FIELD)),
        ("number field", number, |scope| _ = scope.adjust(&FIELD)),
        ("select", select, |scope| _ = scope.adjust(&FIELD)),
        ("chip field", chips, |scope| _ = scope.adjust(&FIELD)),
    ];
    for (name, show, change) in rows {
        let (shared, adjusted) = (size(show, |_| {}), size(show, change));
        assert!(shared.y < BIG && adjusted.y >= BIG, "{name}: {adjusted:?} against {shared:?}");
    }
}

static WIDE_SIDES: Adjust<FieldStyle> = Adjust::new("test.wide-sides", |style, _| style.metrics.padding = Insets::uniform(BIG));

#[trial]
fn a_field_whose_padding_leaves_its_text_no_room_takes_presses() {
    // As wide and high as the padding of one side.
    let place = egui::Rect::from_min_size(egui::pos2(BIG, BIG), Vec2::splat(BIG));
    let fields: [(&str, ShownAt); 2] = [
        ("text", |ui, place| _ = TextField::new("Name", Bind::given("Ada Lovelace".to_owned())).show_at(ui, place)),
        ("number", |ui, place| _ = NumberField::new("Size", Bind::given(Some(12_345.0))).show_at(ui, place)),
    ];
    for (name, show) in fields {
        let mut fixture = Fixture::new(move |ui| with_env(ui, |scope| _ = scope.adjust(&WIDE_SIDES), |ui| show(ui, place)));
        fixture.settle();
        for at in [place.center(), place.left_center() + Vec2::X, place.center()] {
            fixture.click_at(at).drag_at(at, place.right_center() - at);
            assert!(fixture.focused_stop().is_some(), "{name}: a press at {at:?} focuses the field");
        }
    }
}
