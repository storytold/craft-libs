//! `Change` on the controls composites build inside: a composite measures its inner controls with the change it shows
//! them with, so each stands whole and inside its owner.

use craft_behavior::{Arrangement, IconId, Keyed, Mixed, Proposal, Sense, keyed};
use craft_host::{AppInfo, Host};
use craft_i18n::{Direction, Word};
use craft_theme::variant::Tone;
use craft_theme::{Size, TypeRole};
use craft_ui::bars::BreadcrumbBar;
use craft_ui::buttons::{Button, Link};
use craft_ui::contract::{
    AnyChange, Bind, Change, ChangeCx, Common, Component, Cx, Entry, FieldLayout, MeasureCx, MemoProps, MemoView, PaintUi, Props as _, Role,
    SetPosition, Show as _, ShowCollection as _, ShowContainer as _, SideLabel, Sizing, measure_item,
};
use craft_ui::display::{Picture, PictureSize, Text};
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::layout::{Placed, arrange};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{LeadColumn, List, ListRow, ThumbAspect, ThumbSize};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::notices::{Notice, NoticeAction, NoticeLayout};
use craft_ui::pickers::{Select, UnitSelect};
use craft_ui::popover::Popover;
use craft_ui::rails::RailWords;
use craft_ui::runtime::env::{Env, EnvValue, Overrides, UnitKind, with_env};
use craft_ui::sections::{DialogRole, FooterBar, FooterButton};
use craft_ui::style::StyleCx;
use craft_ui::tabs::{Tab, TabStrip};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{LinkedFields, NumberField};
use craft_ui::value_drag::Slider;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Response, Ui, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The label the changes give, longer than any their owners build.
const LONG: &str = "Longer than its owner built it";

/// An app value that no style reads: whether the changes below do anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnvValue, MemoProps)]
struct Changing(bool);

impl Default for Changing {
    fn default() -> Self {
        Changing(true)
    }
}

/// `comp` changed by `change`, unless the app's [`Changing`] says not.
fn when<C>(comp: C, cx: &ChangeCx<'_>, change: impl FnOnce(C) -> C) -> C {
    if cx.env.get::<Changing>().0 { change(comp) } else { comp }
}

static BUTTONS: Change<Button<'static>> =
    Button::change("test.long-button", |button, cx| when(button, cx, |button| button.label(LONG).icon(IconId::new("plus"))));
static LINKS: Change<Link> = Link::change("test.long-link", |link, cx| when(link, cx, |link| link.label(LONG)));
static TABS: Change<Tab<'static>> = Tab::change("test.long-tab", |tab, cx| when(tab, cx, |tab| tab.label(LONG)));
static ROWS: Change<ListRow<'static>> = ListRow::change("test.long-row", |row, cx| when(row, cx, |row| row.label(LONG)));
static ITEMS: Change<MenuItem<'static>> = MenuItem::change("test.long-item", |item, cx| when(item, cx, |item| item.label(LONG)));
static NUMBERS: Change<NumberField<'static>> =
    NumberField::change("test.long-unit", |field, cx| when(field, cx, |field| field.unit(LONG).sizing(Sizing::Content)));
static PICTURES: Change<Picture<'static>> = Picture::change("test.wide-picture", |picture, cx| {
    when(picture, cx, |picture| picture.extent(PictureSize::Thumb(ThumbSize::Large)).aspect(ThumbAspect::new(8, 1)).placeholder(LONG))
});
static TEXTS: Change<Text> = Text::change("test.title-text", |text, cx| when(text, cx, |text| text.role(TypeRole::Title)));
static SLIDERS: Change<Slider<'static>> =
    Slider::change("test.captioned-marks", |slider, cx| when(slider, cx, |slider| slider.marks_labelled([(0.0, LONG), (1.0, LONG)])));
static UNITS: Change<Select<'static, UnitKind>> =
    Select::change("test.select-icon", |select, cx| when(select, cx, |select| select.face_icon(IconId::new("search"))));

/// The unit the unit select shows, wider than the select's least width.
const UNIT: &str = "Pixels of the whole page, bleed and slug included";

/// A composite and the change made around it: `whole` is a text of the changed control, cut when the control is
/// measured without the change. `show` returns the composite's rect.
struct Case {
    name: &'static str,
    change: &'static dyn AnyChange,
    whole: &'static str,
    show: fn(&mut Ui) -> Rect,
}

const CASES: &[Case] = &[
    Case { name: "a notice's action", change: &BUTTONS, whole: LONG, show: notice },
    Case { name: "dialog buttons", change: &BUTTONS, whole: LONG, show: footer },
    Case { name: "dialog buttons beside leading controls", change: &BUTTONS, whole: LONG, show: footer_leading },
    Case { name: "a button's picture", change: &PICTURES, whole: LONG, show: picture },
    Case { name: "a labelled child", change: &BUTTONS, whole: LONG, show: labelled },
    Case { name: "an arranged child", change: &BUTTONS, whole: LONG, show: arranged },
    Case { name: "a popover's content", change: &BUTTONS, whole: LONG, show: popover },
    Case { name: "a memoized view in the scope", change: &BUTTONS, whole: LONG, show: memoized },
    Case { name: "the faces of a breadcrumb", change: &TEXTS, whole: "Library", show: breadcrumb },
    Case { name: "a control a list row hosts", change: &LINKS, whole: LONG, show: hosted },
    Case { name: "a tab strip's tabs", change: &TABS, whole: LONG, show: tabs },
    Case { name: "a content-sized list's rows", change: &ROWS, whole: LONG, show: list },
    Case { name: "the rows of a list with a stamp", change: &ROWS, whole: LONG, show: stamped },
    Case { name: "a menu's items", change: &ITEMS, whole: LONG, show: menu },
    Case { name: "an inline slider field", change: &NUMBERS, whole: LONG, show: slider_inline },
    Case { name: "a stacked slider field", change: &SLIDERS, whole: LONG, show: slider_stacked },
    Case { name: "linked fields", change: &NUMBERS, whole: LONG, show: linked },
    Case { name: "linked fields with captions", change: &NUMBERS, whole: LONG, show: linked_captions },
    Case { name: "a unit select", change: &UNITS, whole: UNIT, show: unit_select },
];

fn notice(ui: &mut Ui) -> Rect {
    let notice = Notice::new(Tone::Neutral, "Generate content").layout(NoticeLayout::Centred);
    notice.action(NoticeAction::new("Browse")).show(ui).response.rect
}

fn dialog_buttons() -> FooterBar {
    FooterBar::buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
}

fn footer(ui: &mut Ui) -> Rect {
    dialog_buttons().show_footer(ui).response.rect
}

fn footer_leading(ui: &mut Ui) -> Rect {
    dialog_buttons().show_footer_leading(ui, |ui, _| drop(Text::new("Preview").show(ui))).0.response.rect
}

fn picture(ui: &mut Ui) -> Rect {
    Button::new("Enlarge").picture_face(Picture::painter("", ThumbAspect::SQUARE, |_, _| ())).show(ui).rect
}

fn labelled(ui: &mut Ui) -> Rect {
    let stack = Stack::new().sizing(Sizing::Content);
    let side = || SideLabel::new().layout(FieldLayout::Beside);
    stack.show(ui, |ui, body| drop(body.labelled(ui, "apply", "Preset".into(), side(), Button::new("Apply")))).output.rect
}

/// The children side by side from the start edge.
struct Line;

impl Arrangement for Line {
    fn place(&self, room: Rect, sizes: &[Vec2], out: &mut Vec<Rect>) -> Vec2 {
        let mut taken = Vec2::ZERO;
        for size in sizes {
            out.push(Rect::from_min_size(room.min + vec2(taken.x, 0.0), *size));
            taken = vec2(taken.x + size.x, taken.y.max(size.y));
        }
        taken
    }
}

fn arranged(ui: &mut Ui) -> Rect {
    arrange(ui, &Line, &mut [Placed::new("apply", Button::new("Apply")), Placed::new("note", Text::new("Note"))])
}

fn popover(ui: &mut Ui) -> Rect {
    let opener = Text::new("Opener").show(ui);
    let mut open = true;
    let shown = Popover::new("Options", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| drop(Button::new("Snap").show(ui)));
    shown.output.response.rect
}

#[derive(MemoProps)]
struct Nothing;

fn memoized(ui: &mut Ui) -> Rect {
    let place = ui.available_rect_before_wrap();
    MemoView::new("memoized", Nothing, |_, ui| _ = notice(ui)).show(ui);
    place
}

fn breadcrumb(ui: &mut Ui) -> Rect {
    let crumbs = [Entry::new(0, "Library"), Entry::new(1, "Textures")];
    BreadcrumbBar::new("Path", &crumbs).show(ui).response.rect
}

fn rows() -> Keyed<'static, usize, usize> {
    keyed(&[0, 1], |key| *key)
}

fn hosted(ui: &mut Ui) -> Rect {
    let list = List::new("Artboards").sizing(Sizing::Content);
    let row = |key: &usize| ListRow::new(format!("Artboard {key}")).lead_column(LeadColumn::new("9").field(Link::new("Go"), |_| ()));
    list.show_items(ui, &rows(), &mut |key, _| row(key)).response.rect
}

fn tabs(ui: &mut Ui) -> Rect {
    TabStrip::new("Documents").shown(0).show_items(ui, &rows(), &mut |key, _| Tab::new(format!("Tab {key}"))).response.response.rect
}

fn list(ui: &mut Ui) -> Rect {
    List::new("Artboards").sizing(Sizing::Content).show_items(ui, &rows(), &mut |key, _| ListRow::new(format!("Row {key}"))).response.rect
}

fn stamped(ui: &mut Ui) -> Rect {
    let list = List::new("Artboards").sizing(Sizing::Content).rows_stamp(7);
    list.show_items(ui, &rows(), &mut |key, _| ListRow::new(format!("Row {key}"))).response.rect
}

fn menu(ui: &mut Ui) -> Rect {
    let mut open = true;
    Menu::new("Edit").open(Bind::bound(&mut open)).show(ui, |ui, _| drop(MenuItem::new("Cut").show(ui))).output.response.rect
}

fn slider(ui: &mut Ui, layout: SliderFieldLayout) -> Rect {
    Stack::new()
        .sizing(Sizing::Content)
        .show(ui, |ui, _| drop(SliderField::new("Size", Bind::given(0.5), 0.0..=1.0).layout(layout).show(ui)))
        .output
        .rect
}

fn slider_inline(ui: &mut Ui) -> Rect {
    slider(ui, SliderFieldLayout::Inline)
}

fn slider_stacked(ui: &mut Ui) -> Rect {
    slider(ui, SliderFieldLayout::Stacked)
}

fn linked_fields() -> LinkedFields<'static, 2> {
    LinkedFields::new("Size", Bind::given(Mixed::each([Some(1.0), Some(2.0)])), Bind::given(false))
}

fn linked(ui: &mut Ui) -> Rect {
    linked_fields().show(ui).response.rect
}

fn linked_captions(ui: &mut Ui) -> Rect {
    linked_fields().captions(["Width", "Height"]).show(ui).response.rect
}

fn unit_select(ui: &mut Ui) -> Rect {
    let units = [Entry::new(UnitKind::Pixels, UNIT), Entry::new(UnitKind::Points, "Points")];
    UnitSelect::new("Width", Bind::given(Some(10.0)), Bind::given(UnitKind::Pixels), &units).show(ui).response.rect
}

/// What stands wrong with the changed controls of `case`, shown in `owner`, in the fixture's last frame.
fn wrong(case: &Case, fixture: &Fixture, owner: Rect) -> Option<String> {
    let owner = owner.expand(0.5);
    let texts = fixture.texts();
    let whole = || texts.iter().filter(|text| text.text == case.whole);
    if whole().next().is_none() {
        return Some(format!("no control shows {:?}", case.whole));
    }
    if let Some(cut) = whole().find(|text| text.elided || !text.clip.expand(0.5).contains_rect(text.rect)) {
        return Some(format!("a text is cut: {cut:?}"));
    }
    if let Some(out) = whole().find(|text| !owner.contains_rect(text.rect)) {
        return Some(format!("a text at {:?} lies outside its owner {owner:?}", out.rect));
    }
    let over = whole().find_map(|text| texts.iter().find(|other| **other != *text && other.rect.shrink(0.5).intersects(text.rect.shrink(0.5))));
    over.map(|over| format!("a text lies over {over:?}"))
}

/// What turns a case's change on and off.
#[derive(Clone, Copy, Debug)]
enum Switch {
    /// The scope has the change or not.
    Scope,
    /// The scope has it, and it reads an app value.
    Value,
}

/// A fixture that shows `case` with its change while `on` says so, and the rect of its composite.
fn shown(case: &'static Case, by: Switch, on: &Rc<Cell<bool>>, (density, direction): (Size, Direction)) -> (Fixture, Rc<Cell<Rect>>) {
    let owner = Rc::new(Cell::new(Rect::NOTHING));
    let (now, out) = (on.clone(), owner.clone());
    let mut fixture = Fixture::new(move |ui| {
        let scope = |scope: &mut Overrides| {
            match by {
                Switch::Scope if !now.get() => return,
                Switch::Scope => {}
                Switch::Value => _ = scope.values.set(Changing(now.get())),
            }
            scope.change(case.change);
        };
        out.set(with_env(ui, scope, case.show));
    });
    fixture.density(density).direction(direction).room(vec2(900.0, 400.0)).settle();
    (fixture, owner)
}

#[trial]
fn composites_measure_their_inner_controls_with_the_change_they_show_them_with() {
    let mut failures = Vec::new();
    for case in CASES {
        for setting in [
            (Size::Comfortable, Direction::Ltr),
            (Size::Compact, Direction::Ltr),
            (Size::Comfortable, Direction::Rtl),
            (Size::Compact, Direction::Rtl),
        ] {
            let (fixture, owner) = shown(case, Switch::Scope, &Rc::new(Cell::new(true)), setting);
            failures.extend(wrong(case, &fixture, owner.get()).map(|wrong| format!("{} ({setting:?}): {wrong}", case.name)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A change that starts and stops leaves no size behind, whether its scope comes and goes or it reads an app value that
/// no style and no stamp of a list tells: without it the composite is as it is without one, and with it again as where it
/// always was.
#[trial]
fn a_change_that_switches_measures_afresh() {
    let setting = (Size::Compact, Direction::Ltr);
    let mut failures = Vec::new();
    for case in CASES {
        let settled = |on: bool| shown(case, Switch::Scope, &Rc::new(Cell::new(on)), setting).1.get();
        let (off, on) = (settled(false), settled(true));
        for by in [Switch::Scope, Switch::Value] {
            let switch = Rc::new(Cell::new(true));
            let (mut fixture, owner) = shown(case, by, &switch, setting);
            for (state, expected) in [(false, off), (true, on), (false, off)] {
                switch.set(state);
                fixture.settle();
                if owner.get() != expected {
                    failures.push(format!("{} switched to {state} by its {by:?}: {:?}, not {expected:?}", case.name, owner.get()));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Adds a mark to the label the button was built with.
static MARKED: Change<Button<'static>> = Button::change("test.marked", |button, cx| button.label(format!("{}+", cx.label.as_str())));

/// The texts of the button `show` puts in a scope that marks buttons.
fn marked(show: fn(&mut Ui)) -> Vec<String> {
    let mut fixture = Fixture::new(move |ui| with_env(ui, |scope| _ = scope.change(&MARKED), show));
    fixture.settle();
    fixture.texts().iter().map(|text| text.text.clone()).collect()
}

#[trial]
fn a_kept_component_takes_a_change_once() {
    let texts = marked(|ui| {
        let mut button = Button::new("Apply").with_changes(ui);
        let sizes = [Proposal::Ideal, Proposal::Min, Proposal::Ideal].map(|proposal| button.measure_in(ui, proposal));
        assert_eq!(sizes[0], sizes[2]);
        // A scope inside that changes another type adds nothing to the button.
        let shown = with_env(ui, |scope| _ = scope.change(&LINKS), |ui| button.with_changes(ui).show(ui));
        assert_eq!(shown.rect.size(), sizes[0], "shown at the size it was measured at");
    });
    assert_eq!(texts, ["Apply+"]);
}

/// Marks the label again.
static MARKED_AGAIN: Change<Button<'static>> = Button::change("test.marked-again", |button, cx| button.label(format!("{}*", cx.label.as_str())));

/// A change reads the label as the one before it left it, in one scope and in a scope inside another.
#[trial]
fn a_change_reads_the_label_the_one_before_it_left() {
    let inside = marked(|ui| {
        let button = Button::new("Apply").with_changes(ui);
        with_env(ui, |scope| _ = scope.change(&MARKED_AGAIN), |ui| button.show(ui));
    });
    let mut together =
        Fixture::new(|ui| with_env(ui, |scope| _ = scope.change(&MARKED).change(&MARKED_AGAIN), |ui| _ = Button::new("Apply").show(ui)));
    together.settle();
    let together: Vec<String> = together.texts().iter().map(|text| text.text.clone()).collect();
    assert_eq!([inside, together].map(|texts| texts.concat()), ["Apply+*", "Apply+*"]);
}

/// The control labelled with the word for Close, and no other, says "Shut".
static CLOSE: Change<Button<'static>> = Button::change("test.close", |button, cx| {
    let close = &cx.env.words::<RailWords>().drawer_close;
    if cx.label.as_str() == close.as_str() { button.label("Shut") } else { button }
});

/// A change reads the label in the interface's language, whether its owner gave the words of a set or a word of its own
/// that is not looked up yet.
#[trial]
fn a_change_reads_the_label_in_the_interfaces_language() {
    let (i18n, problems) =
        craft_i18n::I18n::from_owned([("de".to_owned(), "@id\ttoolbarDrawer.close\tSchließen\n".to_owned(), String::new())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    let german = i18n.from_code("de").expect("the test language");
    let host = Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |scope| _ = scope.change(&CLOSE),
            |ui| {
                Stack::new().show(ui, |ui, _| {
                    let _ = Button::new(Env::of(ui).words::<RailWords>().drawer_close.clone()).show(ui);
                    let _ = Button::new(Word::keyed("toolbarDrawer.close", "Close")).show(ui);
                    let _ = Button::new("Apply").show(ui);
                });
            },
        );
    });
    for host in [host.with_lang(german), host] {
        fixture.host(Arc::new(host)).settle();
        let texts: Vec<&str> = fixture.texts().iter().map(|text| text.text.as_str()).collect();
        assert_eq!(texts, ["Shut", "Shut", "Apply"]);
    }
}

/// Has the id of `MARKED` by mistake.
static SAME_ID: Change<Button<'static>> = Button::change("test.marked", |button, _| button.icon(IconId::new("plus")));

/// Two changes that share an id by mistake both run in one scope, and a scope that switches from one to the other keeps
/// nothing of the first.
#[trial]
fn two_changes_that_share_an_id_stay_apart() {
    type Changes = &'static [&'static dyn AnyChange];
    static CASES: [Changes; 5] = [&[&MARKED], &[&SAME_ID], &[&MARKED], &[&MARKED, &SAME_ID], &[&SAME_ID]];
    let fixture = |changes: &Rc<Cell<Changes>>| {
        let (now, width) = (changes.clone(), Rc::new(Cell::new(0.0)));
        let out = width.clone();
        let fixture = Fixture::new(move |ui| {
            let scope = |scope: &mut Overrides| now.get().iter().for_each(|change| _ = scope.change(*change));
            out.set(with_env(ui, scope, |ui| Button::new("Apply").show(ui).rect.width()));
        });
        (fixture, width)
    };
    let shown = |(fixture, width): &mut (Fixture, Rc<Cell<f32>>)| {
        fixture.settle();
        let texts: Vec<String> = fixture.texts().iter().map(|text| text.text.clone()).collect();
        (texts.concat(), width.get())
    };
    let switch = Rc::new(Cell::<Changes>::new(&[]));
    let mut switched = fixture(&switch);
    let [marked, icon, _, both, _] = CASES.map(|changes| {
        switch.set(changes);
        let now = shown(&mut switched);
        assert_eq!(now, shown(&mut fixture(&Rc::new(Cell::new(changes)))), "{changes:?}: as in a scope that always had them");
        now
    });
    assert_eq!([&marked.0, &icon.0, &both.0], ["Apply+", "Apply", "Apply+"]);
    assert!(both.1 > marked.1 && both.1 > icon.1, "both ran: {marked:?}, {icon:?}, {both:?}");
}

/// A composite that keeps its button and measures it as `&mut`, in every form a caller of these functions writes: a
/// `&mut` variable used again, a reborrow, a named type and a type with a size only its value gives.
#[derive(Component)]
struct Keeps {
    #[common]
    common: Common,
    button: Option<Button<'static>>,
    /// The size the button was measured at.
    measured: Vec2,
}

impl Component for Keeps {
    const ROLE: Role = Role::GROUP;
    const STOPS: bool = false;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: KeepsStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let Some(button) = cx.with_changes_in(&mut self.button) else { return Vec2::ZERO };
        let ideal = cx.child("apply", button, Proposal::Ideal);
        let least = cx.child("apply", &mut *button, Proposal::Min);
        let labelled = cx.labelled("apply", &SideLabel::new(), button, Proposal::Ideal);
        let named = cx.child::<Button<'_>>("apply", button, Proposal::Ideal);
        assert!(least.x <= ideal.x && labelled == ideal && named == ideal, "{least:?}, {labelled:?} and {named:?} beside {ideal:?}");
        let fields = LinkedFields::new("Size", Bind::given(Mixed::each([Some(1.0), Some(2.0)])), Bind::given(false));
        assert!(cx.child("fields", &mut { fields }, Proposal::Ideal).x > 0.0);
        let row = &mut Row::new();
        let sizes = [Proposal::Ideal, Proposal::Ideal].map(|room| cx.container("row", row, &mut |ui, _| drop(Text::new("Note").show(ui)), room));
        assert_eq!(sizes[0], sizes[1]);
        self.measured = ideal;
        ideal
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(button) = self.button.take() {
            let shown = ui.child("apply", cx.rect, button).rect.size();
            assert_eq!(shown, self.measured, "shown at the size it was measured at");
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

fn keeps(ui: &mut Ui) {
    let mut keeps = Keeps { common: Common::new(), button: Some(Button::new("Apply")), measured: Vec2::ZERO };
    keeps.measure_in(ui, Proposal::Ideal);
    keeps.show(ui);
    let row = &mut ListRow::new("Row").with_changes(ui);
    let at = SetPosition::new(0).of(1);
    let sizes = [measure_item(ui, row, at, Proposal::Ideal), measure_item(ui, &mut *row, at, Proposal::Ideal)];
    assert_eq!(sizes[0], sizes[1]);
}

/// The functions that measure a component lent as `&mut` take every form of it, and a kept one takes a change once.
#[trial]
fn a_kept_component_is_measured_as_a_mutable_reference() {
    assert_eq!(marked(keeps), ["Apply+"]);
    let mut fixture = Fixture::new(keeps);
    fixture.settle();
    assert_eq!(fixture.texts().iter().map(|text| text.text.as_str()).collect::<Vec<_>>(), ["Apply"], "with no change in scope");
}

/// The panic a scope that marks buttons ends in, when `show` measures one without its change.
#[cfg(debug_assertions)]
fn stopped(show: fn(&mut Ui)) -> Option<String> {
    let stopped = std::panic::catch_unwind(|| marked(show)).err()?;
    stopped.downcast_ref::<String>().cloned().or_else(|| stopped.downcast_ref::<&str>().map(|text| (*text).to_owned()))
}

/// A component measured without the change it is shown with stops a debug build, whether the measure or the show is
/// inside the scope.
#[cfg(debug_assertions)]
#[trial]
fn a_measure_without_the_change_is_caught() {
    let inside = stopped(|ui| _ = Button::new("Apply").measure_in(ui, Proposal::Ideal));
    let wrapped = stopped(|ui| {
        let mut text = Link::new("Go").with_changes(ui);
        text.measure_in(ui, Proposal::Ideal);
        with_env(ui, |scope| _ = scope.change(&LINKS), |ui| drop(text.show(ui)));
    });
    for (stopped, name) in [(inside, "Button"), (wrapped, "Link")] {
        let text = stopped.expect("the build stops");
        assert!(
            text.contains(name) && ["is measured without a `Change`", "built_child", "with_changes"].iter().all(|part| text.contains(part)),
            "{text}"
        );
    }
    assert_eq!(stopped(|ui| _ = Text::new("Note").measure_in(ui, Proposal::Ideal)), None, "no change concerns a text");
}

/// A component that took the changes of one scope and is shown in another beside it stops a debug build: what is left to
/// run can't be told there.
#[cfg(debug_assertions)]
#[trial]
fn a_component_shown_in_another_scope_than_it_took_changes_of_is_caught() {
    let text = stopped(|ui| {
        let button = with_env(ui, |scope| _ = scope.change(&LINKS), |ui| Button::new("Apply").with_changes(ui));
        with_env(ui, |scope| _ = scope.change(&MARKED_AGAIN), |ui| drop(button.show(ui)));
    });
    let text = text.expect("the build stops");
    assert!(text.contains("Button") && text.contains("took the changes of a scope it is not shown in"), "{text}");
}

/// A component with the lifetime of what it borrows in the bounds of its type parameter.
#[derive(Component)]
#[component(unregistered)]
struct Borrows<'a, T: AsRef<str> + 'a + 'static>
where
    T: 'a,
{
    #[common]
    common: Common,
    value: &'a T,
}

impl<T: AsRef<str>> Component for Borrows<'_, T> {
    const ROLE: Role = Role::GROUP;
    const STOPS: bool = false;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: BorrowsStyleKey<T>) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.built_child("text", Text::new(self.value.as_ref().to_owned()), Proposal::Ideal)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.child("text", cx.rect, Text::new(self.value.as_ref().to_owned()));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

static BORROWED: Change<Borrows<'static, String>> = Borrows::change("test.borrowed", |shown, _| shown.tooltip("Borrowed"));

#[trial]
fn a_component_that_bounds_its_type_by_its_lifetime_takes_a_change() {
    let mut fixture = Fixture::new(|ui| {
        let value = String::from("Note");
        with_env(ui, |scope| _ = scope.change(&BORROWED), |ui| drop(Borrows { common: Common::new(), value: &value }.show(ui)));
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|text| text.text == "Note"));
}

/// `Row` with a body measured by hand, as an app sizes a box around one: its body shows with the changes.
#[trial]
fn a_measured_body_shows_its_controls_with_their_changes() {
    let texts = marked(|ui| {
        let body = |ui: &mut Ui| drop(Button::new("Apply").show(ui));
        let size = Row::new().with_changes(ui).measure_in(ui, Proposal::Ideal, |ui, _| body(ui));
        let shown = Row::new().show(ui, |ui, _| body(ui));
        assert_eq!(size, shown.output.rect.size());
    });
    assert_eq!(texts, ["Apply+"]);
}
