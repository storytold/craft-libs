//! Popups: the dismissal rules, and the wheel and keys of an open popup list.

use crate::overlay::kit::{Leaf, Opened, Opener, Seen};
use craft_behavior::overlay::MinWidth;
use craft_behavior::{CanvasTransform, DisplayOrder, EditEvent, ItemSource, keyed};
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{Dismiss, opened_from};
use craft_ui::contract::{
    Bind, CollectionEvent, ContainerProps, EditResponse, Mount, Overlay, Props as _, Role, Scroll, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing, Trigger, clicked, request_rename,
};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow, RowEvent};
use craft_ui::popover::{Popover, PopupList, PopupListKind};
use craft_ui::testing::pointer::{self, click, moved, press, release};
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui::text::{NumberField, TextField};
use craft_ui_test_kit::body::Slab;
use egui::{Id, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const OPENER: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(180.0, 120.0) };
const BELOW: Rect = Rect { min: Pos2::new(300.0, 300.0), max: Pos2::new(360.0, 330.0) };

/// An opener of the preset `make` and a leaf below it at a fixed place; returns whether the popup body ran.
fn scene(frames: &mut Frames, events: Vec<egui::Event>, trigger: Trigger, make: fn() -> Overlay, open: bool, below: &RefCell<Seen>) -> bool {
    let opened = Opened::default();
    let content = RefCell::new(Seen::default());
    frames.frame(events, |ui: &mut Ui| {
        Opener::new(&opened, &content, trigger, make).open(open).id_salt("opener").show_at(ui, OPENER);
        Leaf::new(below, Vec2::new(60.0, 30.0)).id_salt("below").show_at(ui, BELOW);
    });
    opened.shown.get()
}

/// Opens the popup, then presses outside it on the leaf below; returns whether the popup still shows after the press
/// and what the leaf below saw.
fn press_outside(make: fn() -> Overlay) -> (bool, u32) {
    let mut frames = Frames::new();
    let below = RefCell::new(Seen::default());
    let frame = |frames: &mut Frames, events, open| scene(frames, events, Trigger::Manual, make, open, &below);
    for _ in 0..3 {
        frame(&mut frames, vec![], false);
    }
    frame(&mut frames, vec![], true);
    for _ in 0..30 {
        frame(&mut frames, vec![], false);
    }
    assert!(frame(&mut frames, vec![], false), "the popup is open before the press");
    let at = BELOW.center();
    frame(&mut frames, vec![moved(at)], false);
    frame(&mut frames, vec![press(at)], false);
    frame(&mut frames, vec![release(at)], false);
    let still = [frame(&mut frames, vec![], false), frame(&mut frames, vec![], false)];
    let presses = below.borrow().presses;
    (still[1], presses)
}

#[trial]
fn an_outside_press_closes_a_dropdown_and_reaches_the_widget_below() {
    let (open, presses) = press_outside(Overlay::dropdown);
    assert!(!open, "an outside press closes the popup");
    assert!(presses > 0, "the press reaches the widget below");
}

#[trial]
fn a_click_on_the_opener_closes_its_open_menu() {
    let mut frames = Frames::new();
    let below = RefCell::new(Seen::default());
    let opened = Opened::default();
    let content = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        opened.shown.set(false);
        Opener::new(&opened, &content, Trigger::Click, Overlay::menu).id_salt("opener").show_at(ui, OPENER);
        Leaf::new(&below, Vec2::new(60.0, 30.0)).id_salt("below").show_at(ui, BELOW);
    };
    frames.idle(3, &mut show);
    click(&mut frames, OPENER.center(), &mut show);
    frames.idle(30, &mut show);
    assert!(opened.shown.get(), "a click opens the menu");
    click(&mut frames, OPENER.center(), &mut show);
    frames.idle(30, &mut show);
    assert!(!opened.shown.get(), "the press on the opener reaches it, and its toggle closes the menu");
}

/// Both editable and plain content are inside the popover's dismissal boundary.
#[trial]
fn a_press_inside_a_popovers_content_keeps_it_open() {
    let open = Rc::new(Cell::new(false));
    let shown_open = Rc::clone(&open);
    let mut query = String::new();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Icons").show(ui);
        let mut is_open = shown_open.get();
        if opener.clicked() {
            is_open = !is_open;
        }
        Popover::new("Icon choices", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
            TextField::new("Search icons", Bind::bound(&mut query)).show(ui);
            Text::new("Shapes").show(ui);
        });
        shown_open.set(is_open);
    });
    fixture.settle();
    let opener = fixture.by_label("Icons").expect("the popover's opener");
    fixture.click(&opener).settle();
    assert!(open.get(), "the opener shows the popover");
    for label in ["Search icons", "Shapes"] {
        let at = fixture.by_label(label).expect("the content is visible").center();
        fixture.frame(vec![moved(at)]).frame(vec![press(at)]);
        assert!(open.get(), "a press on {label} stays inside the popover");
        fixture.frame(vec![release(at)]).settle();
        assert!(fixture.by_label(label).is_some(), "the popover keeps its content after release");
    }
    let popup = fixture.by_role(Role::DIALOG).first().cloned().expect("the open popover").rect;
    let outside = popup.right_bottom() + Vec2::splat(40.0);
    fixture.frame(vec![moved(outside)]).frame(vec![press(outside)]);
    assert!(!open.get(), "a press outside closes the popover");
    fixture.frame(vec![release(outside)]).settle();
    assert!(fixture.by_label("Search icons").is_none(), "the closed popover hides its content");
}

#[trial]
fn a_number_draft_in_a_popover_commits_when_an_outside_press_closes_it() {
    let (open, value) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(Some(10.0f64))));
    let (shown_open, shown_value) = (open.clone(), value.clone());
    let mut fixture = Fixture::new(move |ui| {
        let opener = craft_ui::buttons::Button::new("Stroke").show(ui);
        let mut is_open = shown_open.get();
        Popover::new("Stroke options", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
            let mut number = shown_value.get();
            NumberField::new("Weight", Bind::bound(&mut number)).show(ui);
            shown_value.set(number);
        });
        shown_open.set(is_open);
    });
    fixture.settle();
    let field = fixture.by_label("Weight").expect("the field shows in the popover");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    // An expression applies on commit only, so it stays a draft until the popover closes.
    fixture.type_text("3+4");
    fixture.idle(2);
    assert_eq!(value.get(), Some(10.0), "the expression is a draft before the press");
    let dialog = fixture.by_role(Role::DIALOG).first().cloned().expect("the popover shows");
    fixture.click_at(dialog.rect.right_bottom() + Vec2::splat(40.0));
    fixture.idle(30);
    assert_eq!(value.get(), Some(7.0), "the draft commits when the outside press closes the popover");
    assert!(!open.get(), "the outside press closes the popover");
}

/// The rows of the popup list: more than its share of the window shows.
const ROWS: usize = 40;
/// The buttons below the opener: enough to make the page taller than the window.
const PAGE: usize = 40;

pub(super) fn row(at: usize) -> String {
    format!("Row {at}")
}

struct Rows;

impl DisplayOrder<usize> for Rows {
    fn len(&self) -> usize {
        ROWS
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Owned(row(at)))
    }
}

impl ItemSource<usize> for Rows {}

/// A short options list fills its opener's width without padding making the popup wider than the opener.
#[trial]
fn a_popup_list_with_short_rows_fits_its_wide_opener() {
    let mut open = true;
    let anchor = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(240.0, 30.0));
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show_at(ui, anchor).response;
        PopupList::new("Popup", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            List::<usize>::options("Choices").show_items(ui, &Rows, &mut |at, _| ListRow::new(row(*at)).option());
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let opener = fixture.by_label("Open").expect("the opener").rect;
    let popup = fixture.by_label("Popup").expect("the popup").rect;
    let row = fixture.by_label(&row(0)).expect("a row").rect;
    assert!(popup.width() >= opener.width() - 1.0, "the popup is at least as wide as its opener: {popup:?} {opener:?}");
    assert!(popup.width() <= opener.width() + 1.0, "padding does not widen the popup: {popup:?} {opener:?}");
    assert!(row.left() >= popup.left() && row.right() <= popup.right(), "the row stays inside the popup: {row:?} {popup:?}");
}

/// An open list follows its opener's width on screen as the body the opener is in zooms out: neither the list nor its
/// rows keep the width they had at the larger scale. The body moves with its scale so that the opener's foot, and with
/// it the room below, stays where it was.
#[trial]
fn an_open_popup_list_follows_the_scale_of_the_body_its_opener_is_in() {
    const BODY: Rect = Rect { min: Pos2::new(100.0, 40.0), max: Pos2::new(1300.0, 440.0) };
    const SIZE: Vec2 = Vec2::new(200.0, 30.0);
    let scale = Rc::new(Cell::new(2.0));
    let shown = Rc::clone(&scale);
    let mut fixture = Fixture::new(move |ui| {
        let scale = shown.get();
        let moved = CanvasTransform::new(scale, Vec2::new(0.0, 2.0 * SIZE.y - scale * SIZE.y));
        Stack::new().fill().transform(moved).show_at(ui, BODY, |ui, _| {
            let opener = Button::new("Open").show_at(ui, Rect::from_min_size(BODY.min, SIZE)).response;
            PopupList::new("Popup", Bind::given(true)).opened_by(&opener).show(ui, |ui, _| {
                List::<usize>::options("Choices").show_items(ui, &Rows, &mut |at, _| ListRow::new(row(*at)).option());
            });
        });
    });
    fixture.room(Vec2::new(1400.0, 700.0)).settle();
    for at in [2.0, 1.0] {
        scale.set(at);
        fixture.idle(1);
        let width = at * SIZE.x;
        let popup = fixture.by_label("Popup").expect("the popup").rect;
        let row = fixture.by_label(&row(0)).expect("a row").rect;
        assert!((popup.width() - width).abs() <= 1.0, "scale {at}: the popup is {width} wide, as its opener shows: {popup:?}");
        assert!(row.width() <= width + 1.0, "scale {at}: the row stays inside it: {row:?}");
    }
}

/// A layer that opens from another opener while it fades out hangs from that opener, at least as wide, from the first
/// pass it is open: the pointer an earlier right-click opened it at no longer counts.
#[trial]
fn a_layer_reopened_by_another_opener_while_it_fades_hangs_from_it_at_once() {
    const TARGET: Rect = Rect { min: Pos2::new(400.0, 200.0), max: Pos2::new(560.0, 230.0) };
    const LIST: Rect = Rect { min: Pos2::new(40.0, 40.0), max: Pos2::new(280.0, 70.0) };
    // Each run of the layer: whether it is open, and its rect.
    let runs = Rc::new(RefCell::new(Vec::<(bool, Rect)>::new()));
    let seen = Rc::clone(&runs);
    let mut fixture = Fixture::new(move |ui| {
        let target = Button::new("Target").show_at(ui, TARGET).response;
        let list = Button::new("List").show_at(ui, LIST).response;
        let overlay = Overlay::popover().opened_by(&target, Trigger::Context).opened_by(&list, Trigger::Click);
        let out = Slab::new(ContainerProps::new().mount(Mount::Layer(overlay))).show(ui, |ui, _| {
            List::<usize>::options("Choices").show_items(ui, &Rows, &mut |at, _| ListRow::new(row(*at)).option());
        });
        if !ui.is_sizing_pass() {
            seen.borrow_mut().push((opened_from(ui.ctx(), target.id), out.output.rect));
        }
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let at = TARGET.center();
    fixture.frame(vec![moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).settle();
    let (open, hung) = *runs.borrow().last().expect("the layer ran");
    assert!(open && (hung.left() - at.x).abs() <= 1.0, "premise: the right-click opens it at the pointer: {hung:?}");
    fixture.frame(vec![moved(LIST.center())]).key(Key::Escape, Modifiers::NONE);
    assert!(!runs.borrow().last().expect("the layer ran").0, "premise: Escape closes it");
    runs.borrow_mut().clear();
    fixture.frame(vec![press(LIST.center())]).frame(vec![release(LIST.center())]).idle(2);
    let first = runs.borrow().iter().find(|(open, _)| *open).expect("the click opens it").1;
    assert!((first.left() - LIST.left()).abs() <= 1.0, "it hangs from the list button in the pass it opens: {first:?}");
    assert!(first.width() >= LIST.width() - 1.0, "at least as wide as the button in the pass it opens: {first:?}");
}

/// The rows of a list layer opened at the pointer are as wide as the least width in points the layer is given.
#[trial]
fn a_list_layer_opened_at_the_pointer_keeps_its_least_width_in_points() {
    const TARGET: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(260.0, 130.0) };
    const LEAST: f32 = 320.0;
    let mut fixture = Fixture::new(|ui| {
        let target = Button::new("Target").show_at(ui, TARGET).response;
        let overlay = Overlay::popover().min_width(MinWidth::Points(LEAST)).opened_by(&target, Trigger::Context);
        Slab::new(ContainerProps::new().mount(Mount::Layer(overlay))).show(ui, |ui, _| {
            List::<usize>::options("Choices").show_items(ui, &Found(Rc::new(Cell::new(3))), &mut |at, _| ListRow::new(row(*at)).option());
        });
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    let at = TARGET.center();
    fixture.frame(vec![moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).settle();
    let choices = fixture.by_label("Choices").expect("the right-click opens the layer").rect;
    assert!((choices.width() - LEAST).abs() <= 1.0, "the list is {LEAST} wide: {choices:?}");
}

/// The first `0` of the trial rows: a search result.
pub(super) struct Found(pub(super) Rc<Cell<usize>>);

impl DisplayOrder<usize> for Found {
    fn len(&self) -> usize {
        self.0.get()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Owned(row(at)))
    }
}

impl ItemSource<usize> for Found {}

/// A popup list whose result empties stays as wide as its opener, and when rows come back they get that width and
/// show: neither the empty pass's size nor its measurement carries over.
#[trial]
fn a_popup_list_whose_result_empties_and_fills_again_shows_its_rows_across_the_opener() {
    let mut open = true;
    let found = Rc::new(Cell::new(3));
    let shown = Rc::clone(&found);
    let anchor = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(240.0, 30.0));
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show_at(ui, anchor).response;
        PopupList::new("Popup", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            let count = shown.get();
            List::<usize>::options("Choices").empty("No matches").sizing(Sizing::FillWidth).rows_stamp(count as u64).show_items(
                ui,
                &Found(Rc::clone(&shown)),
                &mut |at, _| ListRow::new(row(*at)).option(),
            );
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let opener = fixture.by_label("Open").expect("the opener").rect;
    let before = fixture.by_label(&row(0)).expect("a row before the result empties").rect;
    found.set(0);
    fixture.settle();
    assert!(fixture.by_role(Role::LIST_BOX_OPTION).is_empty(), "an empty result shows no rows");
    let popup = fixture.by_label("Popup").expect("the popup stays open").rect;
    assert!(popup.width() >= opener.width() - 1.0, "an empty popup is at least as wide as its opener: {popup:?} {opener:?}");
    found.set(3);
    fixture.settle();
    let popup = fixture.by_label("Popup").expect("the popup").rect;
    let after = fixture.by_label(&row(0)).expect("the rows show again").rect;
    assert!(after.width() >= before.width() - 1.0, "the row is as wide as before the result emptied: {after:?} {before:?}");
    assert!(after.left() >= popup.left() && after.right() <= popup.right(), "the row stays inside the popup: {after:?} {popup:?}");
    let last = fixture.by_label(&row(2)).expect("the last row shows").rect;
    assert!(popup.contains_rect(last), "the popup grows back around its rows: {last:?} {popup:?}");
}

/// A document field's options start at its edge, so the selection fills the field's width.
#[trial]
fn a_document_popup_list_aligns_its_rows_with_the_opener() {
    let mut open = true;
    let anchor = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(240.0, 30.0));
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show_at(ui, anchor).response;
        PopupList::new("Popup", Bind::bound(&mut open)).kind(PopupListKind::Document).opened_by(&opener).show(ui, |ui, _| {
            List::<usize>::options("Choices").show_items(ui, &Rows, &mut |at, _| ListRow::new(row(*at)).option());
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let opener = fixture.by_label("Open").expect("the opener").rect;
    let row = fixture.by_label(&row(0)).expect("a row").rect;
    assert!((row.left() - opener.left()).abs() <= 1.0 && (row.right() - opener.right()).abs() <= 1.0, "row {row:?}, opener {opener:?}");
}

/// A popover's content stands `space.pad.regular` in from every edge of its surface, as a panel's does.
#[trial]
fn a_popover_pads_its_content_as_a_panel() {
    let mut open = true;
    let pad = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&pad);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(craft_ui::runtime::env::Env::of(ui).tokens.tokens().space.pad.regular);
        let opener = Button::new("Open").show_at(ui, OPENER).response;
        Popover::new("Options", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            Button::new("Snap").show(ui);
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let popover = fixture.by_label("Options").expect("the popover").rect;
    let snap = fixture.by_label("Snap").expect("the popover's button").rect;
    let pad = pad.get();
    assert!(pad > 0.0, "the tokens give a regular pad");
    for (edge, inset) in [
        ("left", snap.left() - popover.left()),
        ("top", snap.top() - popover.top()),
        ("right", popover.right() - snap.right()),
        ("bottom", popover.bottom() - snap.bottom()),
    ] {
        assert!((inset - pad).abs() <= 0.5, "the {edge} inset is {inset}, not the regular pad {pad}: {snap:?} in {popover:?}");
    }
}

/// A scrolling page taller than the window: an "Open" button that opens a popup list of `ROWS` rows while `open`, then
/// `PAGE` buttons. The rows the list activates go to `activated`.
fn page(open: Rc<Cell<bool>>, activated: Rc<RefCell<Vec<usize>>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            let opener = Button::new("Open").show(ui);
            if clicked(&opener) {
                open.set(true);
            }
            for at in 0..PAGE {
                Button::new(format!("Page {at}")).show(ui);
            }
            let mut shown = open.get();
            // The popup names its list, which takes the opener's list keys (`PopupList::list`).
            let list = opener.id.with("rows");
            PopupList::new("Rows", Bind::bound(&mut shown)).opened_by(&opener).list(list).show(ui, |ui, _| {
                let out = List::<usize>::options("Rows").id(list).show_items(ui, &Rows, &mut |at, _| ListRow::new(row(*at)).option());
                activated.borrow_mut().extend(out.events.iter().filter_map(|event| match event {
                    CollectionEvent::Activate(at) => Some(*at),
                    _ => None,
                }));
            });
            open.set(shown);
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    fixture
}

/// The wheel over an open popup list scrolls the list and leaves the page below where it was; over the page, with the
/// list closed, the same wheel scrolls the page.
#[trial]
fn the_wheel_over_an_open_popup_list_scrolls_the_list_and_not_the_surface_below() {
    let open = Rc::new(Cell::new(true));
    let mut fixture = page(Rc::clone(&open), Rc::default());
    let opener = fixture.by_label("Open").expect("the opener shows").rect;
    let first = fixture.by_label(&row(0)).expect("the list shows its first row").rect;
    let over = fixture.by_label(&row(2)).expect("the list shows its third row").rect.center();
    fixture.frame(vec![pointer::moved(over)]);
    for _ in 0..3 {
        fixture.frame(vec![pointer::wheel(-60.0)]);
    }
    fixture.settle();
    assert!(open.get(), "the wheel leaves the list open");
    assert!(fixture.by_label(&row(0)).is_none_or(|shown| shown.rect.min.y < first.min.y - 1.0), "the wheel over the list scrolls it");
    assert_eq!(fixture.by_label("Open").map(|shown| shown.rect), Some(opener), "the page below the list stays where it was");

    open.set(false);
    fixture.settle();
    let on_page = fixture.by_label("Page 4").expect("the page shows its buttons").rect.center();
    fixture.frame(vec![pointer::moved(on_page)]);
    fixture.frame(vec![pointer::wheel(-60.0)]);
    fixture.settle();
    assert!(fixture.by_label("Open").is_none_or(|shown| shown.rect.min.y < opener.min.y - 1.0), "the wheel over the page scrolls it");
}

/// A pointer resting on the list keeps no hold on the lead: End scrolls another row under it, and Enter picks the row
/// End went to. The list keys reach the list through its opener's key focus; a click gives a button none, so the
/// opener is reached by Tab.
#[trial]
fn a_resting_pointer_leaves_the_lead_where_the_keys_moved_it() {
    let open = Rc::new(Cell::new(false));
    let activated = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = page(Rc::clone(&open), Rc::clone(&activated));
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(open.get(), "Space on the focused opener opens the list");
    let rest = fixture.by_label(&row(3)).expect("the list shows its fourth row").rect.center();
    fixture.frame(vec![pointer::moved(rest)]).settle();
    fixture.key(Key::End, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*activated.borrow(), [ROWS - 1], "Enter picks the row End went to, not the one under the resting pointer");
}

/// The events a popup list's rig records.
type Events = Rc<RefCell<Vec<CollectionEvent<usize, RowEvent>>>>;

/// An open popup list whose rows rename, opened from a focused button: the fixture, whether the popup is open, what
/// the list reported and the list's id.
fn renaming_popup() -> (Fixture, Rc<Cell<bool>>, Events, Id) {
    let open = Rc::new(Cell::new(false));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&open), Rc::clone(&events));
    let list = Id::NULL.with("renaming rows");
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show_at(ui, OPENER);
        if clicked(&opener) {
            held.set(true);
        }
        let mut shown = held.get();
        PopupList::new("Rows", Bind::bound(&mut shown)).opened_by(&opener).list(list).show(ui, |ui, _| {
            let out = List::<usize>::options("Rows").id(list).rename(true).show_items(ui, &Rows, &mut |at, _| ListRow::new(row(*at)).option());
            seen.borrow_mut().extend(out.events);
        });
        held.set(shown);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(open.get(), "Space on the focused opener opens the list");
    (fixture, open, events, list)
}

/// The rows a list's events activated, and the names its renames committed.
fn activated_and_renamed(events: &[CollectionEvent<usize, RowEvent>]) -> (Vec<usize>, Vec<String>) {
    let activated = events.iter().filter_map(|event| if let CollectionEvent::Activate(at) = event { Some(*at) } else { None }).collect();
    let renamed = events
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(after.name.clone()),
            _ => None,
        })
        .collect();
    (activated, renamed)
}

/// The Enter that ends a rename in a popup list's row is the rename's: it commits a typed name, or ends an untyped one,
/// and activates no row, so the popup stays open. Enter after the rename picks the lead row again.
#[trial]
fn enter_that_ends_a_rename_in_a_popup_list_activates_no_row() {
    let (mut fixture, open, events, list) = renaming_popup();
    request_rename(fixture.ctx(), list, &1_usize);
    fixture.settle();
    fixture.type_text("Renamed");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let (activated, renamed) = activated_and_renamed(&events.borrow());
    assert_eq!(renamed, ["Renamed"], "Enter commits the typed name");
    assert!(activated.is_empty(), "the Enter that commits the rename activates no row: {activated:?}");
    assert!(open.get(), "the popup stays open after the rename");

    events.borrow_mut().clear();
    request_rename(fixture.ctx(), list, &2_usize);
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let (activated, renamed) = activated_and_renamed(&events.borrow());
    assert!(renamed.is_empty(), "Enter on the unchanged name commits nothing: {renamed:?}");
    assert!(activated.is_empty(), "the Enter that ends an untyped rename activates no row: {activated:?}");
    assert!(open.get(), "the popup stays open after the untyped rename");

    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let (activated, _) = activated_and_renamed(&events.borrow());
    assert_eq!(activated, [2], "Enter with no rename running activates the lead row");
}

/// The rows a list's events moved its lead to.
fn led_to(events: &[CollectionEvent<usize, RowEvent>]) -> Vec<usize> {
    events.iter().filter_map(|event| if let CollectionEvent::LeadMoved { key, .. } = event { Some(*key) } else { None }).collect()
}

/// The field that renames a row of a popup list keeps Home and End for its caret and Enter for the name, as in a list
/// outside a popup. Down takes the focus out of the field, which commits the typed name with the letter typed in the
/// frame of the Down, and leads the list to the next row.
#[trial]
fn a_rename_in_a_popup_list_keeps_its_keys() {
    use craft_ui::testing::input::{key_press, text};
    let (mut fixture, open, events, list) = renaming_popup();
    let rename = |fixture: &mut Fixture| {
        request_rename(fixture.ctx(), list, &1_usize);
        fixture.settle();
        events.borrow_mut().clear();
    };
    rename(&mut fixture);
    fixture.key(Key::Home, Modifiers::NONE).type_text("A").key(Key::End, Modifiers::NONE).type_text("B").settle();
    assert!(led_to(&events.borrow()).is_empty(), "Home and End do not lead the list: {:?}", events.borrow());
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let (activated, renamed) = activated_and_renamed(&events.borrow());
    assert_eq!(renamed, ["ARow 1B"], "Home and End move the caret, and Enter commits the name");
    assert!(activated.is_empty(), "Enter picks no row: {activated:?}");

    rename(&mut fixture);
    fixture.type_text("Rename").frame(vec![text("d"), key_press(Key::ArrowDown, Modifiers::NONE)]).settle();
    let (_, renamed) = activated_and_renamed(&events.borrow());
    assert_eq!((renamed, led_to(&events.borrow())), (vec!["Renamed".to_owned()], vec![2]), "Down commits the name and leads the list");
    assert!(open.get(), "the popup stays open");
}

/// The texts that the fields of a popup committed.
type Texts = Rc<RefCell<Vec<String>>>;

/// An open popup list with a text field in each row ("Note 0" and on), one in the body below the rows ("Below") and one in
/// a popover that a button of the popup opens ("Filter"), after a click on the field `name`: the fixture, whether the popup
/// is open, what the list reported after the click and the texts the fields committed. An empty field shows its name.
fn popup_list_field(name: &str) -> (Fixture, Rc<Cell<bool>>, Events, Texts) {
    let (open, events, texts) = (Rc::new(Cell::new(false)), Events::default(), Texts::default());
    let (held, seen, committed) = (Rc::clone(&open), Rc::clone(&events), Rc::clone(&texts));
    let id = Id::NULL.with("rows with fields");
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show_at(ui, OPENER);
        let mut shown = held.get() || clicked(&opener);
        let field = |name: &str| TextField::new(name.to_owned(), Bind::kept()).placeholder(name.to_owned());
        let keep = |shown: EditResponse<String>| {
            committed.borrow_mut().extend(shown.events.into_iter().filter_map(|event| match event {
                EditEvent::Commit { after, .. } => Some(after),
                _ => None,
            }));
        };
        let popup = PopupList::new("Rows", Bind::bound(&mut shown)).opened_by(&opener).list(id);
        popup.overlay(|overlay| overlay.dismiss(Dismiss::new())).show(ui, |ui, _| {
            let more = Button::new("More").show(ui);
            let popover = Popover::new("Options", Bind::kept()).overlay(|overlay| overlay.opened_by(&more, Trigger::Click));
            popover.show(ui, |ui, _| keep(field("Filter").show(ui)));
            let rows = keyed(&[0_usize, 1, 2], |key| *key);
            let list = List::<usize>::options("Rows").id(id).tail_body(|ui| keep(field("Below").show(ui)));
            let out = list.show_items(ui, &rows, &mut |at, _| ListRow::new(row(*at)).trailing_field(field(&format!("Note {at}")), keep).option());
            seen.borrow_mut().extend(out.events);
        });
        held.set(shown);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let buttons: &[&str] = if name == "Filter" { &["Open", "More"] } else { &["Open"] };
    for button in buttons {
        let button = fixture.by_label(button).expect("the button shows");
        fixture.click(&button).settle();
    }
    let at = fixture.texts().iter().find(|run| run.text == name).map(|run| run.rect.center()).expect("the empty field shows its name");
    fixture.click_at(at).settle();
    events.borrow_mut().clear();
    (fixture, open, events, texts)
}

/// A field of a popup list keeps its keys, as in a list outside a popup, whether it is in a row, in the body below the rows
/// or in a popover opened from inside the popup: Home and End move its caret and Enter commits its text, and the list
/// neither moves its lead nor activates a row.
#[trial]
fn a_field_inside_a_popup_list_keeps_its_keys() {
    for name in ["Note 1", "Below", "Filter"] {
        let (mut fixture, _, events, texts) = popup_list_field(name);
        fixture.type_text("B").key(Key::Home, Modifiers::NONE).type_text("A").key(Key::End, Modifiers::NONE).type_text("C").settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*texts.borrow(), ["ABC"], "{name}: Home and End move the caret, and Enter commits the text");
        let (activated, _) = activated_and_renamed(&events.borrow());
        assert_eq!((led_to(&events.borrow()), activated), (vec![], vec![]), "{name}: the keys neither lead the list nor activate a row");
    }
}

/// Alt+Up closes a popup list from a field in one of its rows, from one in the body below them and from one in a popover
/// opened from inside the popup, as it does from the button that opened the popup.
#[trial]
fn alt_up_in_a_field_of_a_popup_list_closes_the_popup() {
    for name in ["Note 1", "Below", "Filter"] {
        let (mut fixture, open, _, _) = popup_list_field(name);
        assert!(open.get(), "{name}: a click on the field leaves the popup open");
        fixture.key(Key::ArrowUp, Modifiers::ALT).settle();
        assert!(!open.get(), "{name}: Alt+Up closes the popup");
    }
}
