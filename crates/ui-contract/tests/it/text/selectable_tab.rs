//! A selection part made a Tab stop (`SelectablePart::tab_stop`): Tab and Shift+Tab reach it between the controls
//! around it, its component's node reports the focus, and Select All then Copy copy its text. Without the opt-in Tab
//! passes over it.

use craft_behavior::overlay::{Align, Side};
use craft_behavior::{PartKey, Sense};
use craft_ui::contract::overlay::{Anchor, Place as Placement};
use craft_ui::contract::{
    Access, Common, Component, ContainerProps, Cx, Focus as _, Input, MeasureCx, Mount, Overlay, PaintUi, PartsCx, Props as _, Role, Show as _,
    ShowContainer as _, Sizing,
};
use craft_ui::primitives::TextRun;
use craft_ui::runtime::focus::{FocusPolicy, Initial, request_first_in};
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::{begin_body, end_body, named_id, pop_scope, push_scope};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Response, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TEXT: PartKey = PartKey::new("text");
const QUOTE: &str = "Check the bleed on page 4";

/// Read-only text named by its label, whose one selection part is a Tab stop when `tab_stop` says so.
#[derive(craft_ui::contract::Component)]
struct Quote {
    #[common]
    common: Common,
    tab_stop: bool,
}

impl Component for Quote {
    const ROLE: Role = Role::LABEL;
    const INPUT: Input = Input::Display;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: QuoteStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.layout(&TextRun::new(QUOTE)).size()
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let part = cx.selectable_text(TEXT, &TextRun::new(QUOTE));
        if self.tab_stop {
            part.tab_stop();
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.value(QUOTE.to_owned());
    }

    // No padding: the text fills the component's rect, which its paint is clipped to.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.selectable_text(TEXT, cx.rect, &TextRun::new(QUOTE));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The stroked rects of `shapes` that go round `text`: the focus rings around it.
fn rings_round(shapes: &[(Rect, egui::Shape)], text: Rect) -> Vec<(Rect, Rect)> {
    let ring = |shape: &egui::Shape| match shape {
        egui::Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.rect.contains_rect(text) => Some(rect.rect),
        _ => None,
    };
    shapes.iter().filter_map(|(clip, shape)| ring(shape).map(|rect| (*clip, rect))).collect()
}

/// A control, the quote and a control, with the ids each showed under.
fn between(tab_stop: bool) -> (Fixture, Rc<[Cell<Id>; 3]>) {
    let ids = Rc::new([Cell::new(Id::NULL), Cell::new(Id::NULL), Cell::new(Id::NULL)]);
    let seen = ids.clone();
    let probes = Rc::new([RefCell::new(Seen::default()), RefCell::new(Seen::default())]);
    // A margin keeps the window's edge from cutting a ring that sits outside a control.
    let mut fixture = Fixture::new(move |ui| {
        egui::Frame::NONE.inner_margin(8.0).show(ui, |ui| {
            seen[0].set(Probe::new(&probes[0]).label("Before").id_salt("before").show(ui).id);
            seen[1].set(Quote { common: Common::new(), tab_stop }.label("Comment").show(ui).id);
            seen[2].set(Probe::new(&probes[1]).label("After").id_salt("after").show(ui).id);
        });
    });
    fixture.settle();
    (fixture, ids)
}

fn stop(fixture: &Fixture) -> Option<(Id, Option<craft_behavior::PartRef>)> {
    fixture.focused_stop()
}

/// Tab goes from the control before the text to the text and on to the control after it, and Shift+Tab comes back to
/// it: the text holds egui's focus, and its component's node, a label named by its visible label, is the focused node.
/// Select All then Copy copy the whole text.
#[trial]
fn tab_reaches_a_selection_part_made_a_tab_stop_and_copy_takes_its_text() {
    let (mut fixture, ids) = between(true);
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[0].get(), None)));
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))), "Tab reaches the text");
    let focused = fixture.focused().expect("egui focus moved");
    assert_ne!(focused, ids[0].get(), "egui's focus left the control before");
    let node = fixture.node_of(ids[1].get()).expect("the text's component has a node");
    let tree = fixture.tree();
    assert_eq!(tree.focused_key(), node.node, "the text's node reports the focus");
    assert_eq!(tree.role_of(node.node), Some(Role::LABEL), "read-only text, not an editable field");
    assert!(tree.name_of(node.node).is_some_and(|name| name.starts_with("Comment")), "named by its label");
    let text = fixture.texts().iter().find(|painted| painted.text == QUOTE).expect("the text is painted").rect;
    let ringed = fixture.frame_shapes().iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.stroke.width > 0.0 && rect.rect.contains_rect(text),
        _ => false,
    });
    assert!(ringed, "a focus ring goes round the text");

    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), [QUOTE], "Select All then Copy copy the whole text");

    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[2].get(), None)), "Tab moves on from the text");
    fixture.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))), "Shift+Tab comes back to the text");
}

/// Reached by Tab with nothing selected, Copy copies the whole text: no caret shows where a selection would start.
#[trial]
fn copy_with_nothing_selected_takes_a_tab_stops_whole_text() {
    let (mut fixture, ids) = between(true);
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))));
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), [QUOTE]);
}

/// Without the opt-in the selection part stays press-only: Tab goes from the control before it to the one after.
#[trial]
fn tab_passes_over_a_selection_part_by_default() {
    let (mut fixture, ids) = between(false);
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[0].get(), None)));
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[2].get(), None)), "Tab passes over the text");
}

/// A drag across a selection part, a Tab stop or not, gives it the focus and selects: Copy copies part of its text, as
/// a press on a press-only part does. Pressed, a Tab stop holds the focus, so Tab moves on from it to the control after
/// it. (A press shows no ring, as on any control: the ring marks keyboard focus.)
#[trial]
fn a_press_on_a_selection_part_focuses_it_and_selects_whether_or_not_it_is_a_tab_stop() {
    for tab_stop in [false, true] {
        let (mut fixture, ids) = between(tab_stop);
        let text = fixture.texts().iter().find(|painted| painted.text == QUOTE).expect("the text is painted").rect;
        fixture.drag_at(text.left_center() + Vec2::new(1.0, 0.0), Vec2::new(text.width() / 2.0, 0.0));
        assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))), "tab stop: {tab_stop}: the press focuses the text");
        assert!(fixture.focused().is_some(), "tab stop: {tab_stop}: egui's focus moved");
        fixture.frame(vec![Event::Copy]);
        let copied = fixture.copied();
        assert_eq!(copied.len(), 1, "tab stop: {tab_stop}: Copy copies once");
        assert!(
            !copied[0].is_empty() && copied[0].len() < QUOTE.len() && QUOTE.starts_with(copied[0].as_str()),
            "tab stop: {tab_stop}: the drag selected the start of the text, got {copied:?}"
        );
        if tab_stop {
            fixture.key(Key::Tab, Modifiers::NONE);
            assert_eq!(stop(&fixture), Some((ids[2].get(), None)), "Tab moves on from the pressed text");
        }
    }
}

/// The ring of a Tab stop that fills its component's rect paints outside the component's content clip, as a
/// component's own ring does: all of it lies inside the clip it paints under, so none of it is cut away.
#[trial]
fn a_tab_stops_ring_is_not_cut_by_its_components_clip() {
    let (mut fixture, ids) = between(true);
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids[1].get(), Some(TEXT.into()))));
    let shapes = fixture.frame_clipped_shapes();
    let text = fixture.texts().iter().find(|painted| painted.text == QUOTE).expect("the text is painted").rect;
    let rings = rings_round(&shapes, text);
    assert!(!rings.is_empty(), "a focus ring goes round the text");
    for (clip, ring) in rings {
        assert!(clip.contains_rect(ring), "the ring {ring:?} lies inside the clip {clip:?} it paints under");
    }
}

const FIRST: PartKey = PartKey::new("first");
const SECOND: PartKey = PartKey::new("second");
const FIRST_LINE: &str = "Proof one";
const SECOND_LINE: &str = "Proof two";

/// Two lines of read-only text, each a Tab stop; `update` moves the focus from the first to the second when `hop` is
/// set.
#[derive(craft_ui::contract::Component)]
struct Pair {
    #[common]
    common: Common,
    hop: Rc<Cell<bool>>,
}

impl Component for Pair {
    const ROLE: Role = Role::LABEL;
    const INPUT: Input = Input::Display;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PairStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let line = cx.layout(&TextRun::new(FIRST_LINE)).size().max(cx.layout(&TextRun::new(SECOND_LINE)).size());
        Vec2::new(line.x, line.y * 2.0)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.selectable_text(FIRST, &TextRun::new(FIRST_LINE)).tab_stop();
        cx.selectable_text(SECOND, &TextRun::new(SECOND_LINE)).tab_stop();
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.hop.take() && cx.is_focused() {
            cx.focus_part(SECOND);
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.value(format!("{FIRST_LINE} {SECOND_LINE}"));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (top, bottom) = cx.content_rect.split_top_bottom_at_fraction(0.5);
        ui.selectable_text(FIRST, top, &TextRun::new(FIRST_LINE));
        ui.selectable_text(SECOND, bottom, &TextRun::new(SECOND_LINE));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// `update` moves the focus from one Tab stop to the other: the pass that moves it rings the text that now holds
/// the focus, not the one it left.
#[trial]
fn the_ring_follows_a_focus_move_that_update_makes() {
    let hop = Rc::new(Cell::new(false));
    let id = Rc::new(Cell::new(Id::NULL));
    let (shown, seen) = (hop.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Pair { common: Common::new(), hop: shown.clone() }.label("Proofs").show(ui).id);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((id.get(), Some(FIRST.into()))), "Tab reaches the first line");
    hop.set(true);
    let shapes = fixture.frame_clipped_shapes();
    assert_eq!(stop(&fixture), Some((id.get(), Some(SECOND.into()))), "update moved the focus to the second line");
    let rect_of = |line: &str| fixture.texts().iter().find(|painted| painted.text == line).expect("the line is painted").rect;
    let (first, second) = (rect_of(FIRST_LINE), rect_of(SECOND_LINE));
    assert!(!rings_round(&shapes, second).is_empty(), "the ring goes round the line that holds the focus");
    assert!(rings_round(&shapes, first).iter().all(|(_, ring)| ring.contains_rect(second)), "no ring marks the line focus left");
}

/// A Tab stop's text is not where focus lands when something moves it into a region for the user: a dialog with no
/// field or default stop opens on the first control of its body after it, and a host that focuses a region it shows
/// focuses the control after it, so the text's typing keys hold none of the app's shortcuts.
#[trial]
fn opening_focus_passes_over_a_tab_stops_text() {
    for dialog in [true, false] {
        let after = Rc::new(Cell::new(Id::NULL));
        let seen = after.clone();
        let probe = Rc::new(RefCell::new(Seen::default()));
        let mut fixture = Fixture::new(move |ui| {
            let region = |ui: &mut egui::Ui| {
                Quote { common: Common::new(), tab_stop: true }.label("Comment").show(ui);
                seen.set(Probe::new(&probe).label("After").id_salt("after").show(ui).id);
            };
            if dialog {
                push_scope(ui.ctx(), named_id("dialog"), FocusPolicy::DIALOG, None);
                begin_body(ui.ctx());
                region(ui);
                end_body(ui.ctx());
                pop_scope(ui.ctx());
            } else {
                let ctx = ui.ctx().clone();
                request_first_in(&ctx, || region(ui));
            }
        });
        fixture.settle();
        assert_eq!(stop(&fixture), Some((after.get(), None)), "dialog: {dialog}: focus lands on the control after the text");
    }
}

/// Where `Placed` paints its Tab-stop text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// In `paint`, inside `PaintUi::clipped` cut to the start half of its rect.
    Cut,
    /// In `paint_over`.
    Over,
}

/// Read-only text whose one selection part is a Tab stop, painted where `place` says.
#[derive(craft_ui::contract::Component)]
struct Placed {
    #[common]
    common: Common,
    place: Place,
}

impl Component for Placed {
    const ROLE: Role = Role::LABEL;
    const INPUT: Input = Input::Display;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PlacedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.layout(&TextRun::new(QUOTE)).size()
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.selectable_text(TEXT, &TextRun::new(QUOTE)).tab_stop();
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.value(QUOTE.to_owned());
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.place == Place::Cut {
            let cut = Rect::from_min_max(cx.rect.min, cx.rect.center_bottom());
            ui.clipped(cut, |ui| ui.selectable_text(TEXT, cx.rect, &TextRun::new(QUOTE)));
        }
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.place == Place::Over {
            ui.selectable_text(TEXT, cx.rect, &TextRun::new(QUOTE));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// `Placed` alone, reached by Tab, with the clipped shapes of the pass that shows it focused and the painted text's rect.
fn tabbed_to(place: Place) -> (Vec<(Rect, egui::Shape)>, Rect) {
    let id = Rc::new(Cell::new(Id::NULL));
    let seen = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        egui::Frame::NONE.inner_margin(8.0).show(ui, |ui| {
            seen.set(Placed { common: Common::new(), place }.label("Comment").show(ui).id);
        });
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((id.get(), Some(TEXT.into()))), "{place:?}: Tab reaches the text");
    let shapes = fixture.frame_clipped_shapes();
    let text = fixture.texts().iter().find(|painted| painted.text == QUOTE).expect("the text is painted").rect;
    (shapes, text)
}

/// Text painted inside `PaintUi::clipped` rings under that cut: the part of the ring past the cut is not drawn.
#[trial]
fn a_tab_stops_ring_keeps_the_cut_it_was_painted_in() {
    let (shapes, text) = tabbed_to(Place::Cut);
    let rings = rings_round(&shapes, text);
    assert!(!rings.is_empty(), "a focus ring goes round the text");
    for (clip, ring) in rings {
        assert!(clip.max.x < text.max.x, "the ring {ring:?} paints under the cut, not the clip {clip:?} past it");
    }
}

/// Text painted in `paint_over` rings when Tab reaches it, as text painted in `paint` does.
#[trial]
fn a_tab_stop_painted_over_the_content_rings() {
    let (shapes, text) = tabbed_to(Place::Over);
    assert!(!rings_round(&shapes, text).is_empty(), "a focus ring goes round the text");
}

/// A host that moves the focus into a region by key (a form row's access key) asks `stops_in` for the region's first
/// stop: it is the control after a Tab stop's text, not the text, whose typing keys would hold the app's shortcuts.
#[trial]
fn a_regions_first_stop_passes_over_a_tab_stops_text() {
    let after = Rc::new(Cell::new(Id::NULL));
    let first = Rc::new(Cell::new(None));
    let (seen, found) = (after.clone(), first.clone());
    let probe = Rc::new(RefCell::new(Seen::default()));
    let mut fixture = Fixture::new(move |ui| {
        let ctx = ui.ctx().clone();
        let ((), stops) = craft_ui::runtime::focus::stops_in(&ctx, || {
            Quote { common: Common::new(), tab_stop: true }.label("Comment").show(ui);
            seen.set(Probe::new(&probe).label("After").id_salt("after").show(ui).id);
        });
        found.set(stops.first);
    });
    fixture.settle();
    assert_eq!(first.get(), Some(craft_ui::runtime::focus::FocusTarget::Id(after.get())), "the region's first stop is the control");
}

/// A scope that opens on its first stop (`initial`) with a Tab stop's text before a control, and the control's id.
fn opened_with(initial: Initial) -> (Fixture, Rc<Cell<Id>>) {
    let after = Rc::new(Cell::new(Id::NULL));
    let seen = after.clone();
    let probe = Rc::new(RefCell::new(Seen::default()));
    let mut fixture = Fixture::new(move |ui| {
        push_scope(ui.ctx(), named_id("flyout"), FocusPolicy::POPUP.initial(initial), None);
        Quote { common: Common::new(), tab_stop: true }.label("Comment").show(ui);
        seen.set(Probe::new(&probe).label("After").id_salt("after").show(ui).id);
        pop_scope(ui.ctx());
    });
    fixture.settle();
    (fixture, after)
}

/// A scope that opens on its first stop (`Initial::First`) opens on the first control, not on a Tab stop's text
/// before it.
#[trial]
fn a_scope_opening_on_its_first_stop_passes_over_a_tab_stops_text() {
    let (fixture, after) = opened_with(Initial::First);
    assert_eq!(stop(&fixture), Some((after.get(), None)), "focus lands on the control after the text");
}

/// A scope that opens on its default stop (`Initial::Default`) and has none opens on its first control, not on a Tab
/// stop's text before it.
#[trial]
fn a_scope_opening_on_its_default_stop_passes_over_a_tab_stops_text() {
    let (fixture, after) = opened_with(Initial::Default);
    assert_eq!(stop(&fixture), Some((after.get(), None)), "focus lands on the control after the text");
}

/// A popover below a spot near the window's corner.
fn popover() -> Slab {
    let below = Placement::anchored(Anchor::Rect(Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::splat(40.0))), Side::Below, Align::Start);
    Slab::new(ContainerProps::new().mount(Mount::Layer(Overlay::popover().place(below))).sizing(Sizing::Content))
}

/// A popover opens on its first control, not on a Tab stop's text before it, so a Copy right after it opens does not
/// copy text the user never reached.
#[trial]
fn a_popover_opens_on_its_first_control_not_a_tab_stops_text() {
    let after = Rc::new(Cell::new(Id::NULL));
    let seen = after.clone();
    let probe = Rc::new(RefCell::new(Seen::default()));
    let mut fixture = Fixture::new(move |ui| {
        popover().id_salt("flyout").show(ui, |ui, _| {
            Quote { common: Common::new(), tab_stop: true }.label("Comment").show(ui);
            seen.set(Probe::new(&probe).label("After").id_salt("after").show(ui).id);
        });
    });
    fixture.settle();
    assert_eq!(stop(&fixture), Some((after.get(), None)), "focus lands on the control after the text");
    fixture.frame(vec![Event::Copy]);
    assert!(!fixture.copied().iter().any(|copied| copied == QUOTE), "Copy takes none of the text");
}

/// A popover that holds only a Tab stop's text opens on the text: opened on nothing, Tab would not reach it.
#[trial]
fn a_popover_holding_only_a_tab_stops_text_opens_on_it() {
    let id = Rc::new(Cell::new(Id::NULL));
    let seen = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        popover().id_salt("flyout").show(ui, |ui, _| {
            seen.set(Quote { common: Common::new(), tab_stop: true }.label("Comment").show(ui).id);
        });
    });
    fixture.settle();
    assert_eq!(stop(&fixture), Some((id.get(), Some(TEXT.into()))), "focus lands on the text");
}

const CONTROL: PartKey = PartKey::new("control");

/// Read-only text, a Tab stop, with a control part after it while `control` is set; the component has no stop of its
/// own.
#[derive(craft_ui::contract::Component)]
struct Captioned {
    #[common]
    common: Common,
    control: bool,
}

impl Component for Captioned {
    const ROLE: Role = Role::LABEL;
    const INPUT: Input = Input::Display;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CaptionedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        cx.layout(&TextRun::new(QUOTE)).size() + Vec2::new(40.0, 0.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.selectable_text(TEXT, &TextRun::new(QUOTE)).tab_stop();
        if self.control {
            let end = Rect::from_min_max(Pos2::new(rect.max.x - 40.0, rect.min.y), rect.max);
            cx.part(CONTROL, end).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).focusable();
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.value(QUOTE.to_owned());
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let text = Rect::from_min_max(cx.rect.min, Pos2::new(cx.rect.max.x - 40.0, cx.rect.max.y));
        ui.selectable_text(TEXT, text, &TextRun::new(QUOTE));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A request for a component with no stop of its own, made in a pass after the component removed its control and
/// kept its text, lands on the text the pass shows, not on the control the pass before showed, which would leave the
/// focus nowhere.
#[trial]
fn a_request_lands_on_a_stop_the_component_shows_now_not_one_it_removed() {
    let control = Rc::new(Cell::new(true));
    let ask = Rc::new(Cell::new(false));
    let id = Rc::new(Cell::new(Id::NULL));
    let (shows, asks, seen) = (control.clone(), ask.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let shown = Captioned { common: Common::new(), control: shows.get() }.label("Caption").show(ui).id;
        seen.set(shown);
        if asks.take() {
            craft_ui::runtime::focus::request(ui.ctx(), craft_ui::runtime::focus::FocusTarget::Id(shown));
        }
    });
    fixture.settle();
    control.set(false);
    ask.set(true);
    fixture.frame(Vec::new());
    fixture.settle();
    assert_eq!(stop(&fixture), Some((id.get(), Some(TEXT.into()))), "focus lands on the text the component still shows");
}

/// A container whose Tab-stop text is painted in `paint_over`, above a body that shows its children.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Noted {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Noted {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: NotedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.selectable_text(TEXT, &TextRun::new(QUOTE)).tab_stop();
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let text = Rect::from_min_size(cx.content_rect.min, Vec2::new(cx.content_rect.width(), 20.0));
        ui.selectable_text(TEXT, text, &TextRun::new(QUOTE));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl craft_ui::contract::Container for Noted {}

/// A child that takes the focus while its container's body runs, from the container's Tab-stop text painted in
/// `paint_over`, leaves no ring round the text: the ring marks where the focus is when the text is painted.
#[trial]
fn a_child_taking_the_focus_in_the_body_leaves_no_ring_on_the_text_painted_over_it() {
    let ask = Rc::new(Cell::new(false));
    let (ids, child) = (Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Id::NULL)));
    let (asks, seen, seen_child) = (ask.clone(), ids.clone(), child.clone());
    let probe = Rc::new(RefCell::new(Seen::default()));
    let mut fixture = Fixture::new(move |ui| {
        egui::Frame::NONE.inner_margin(8.0).show(ui, |ui| {
            let out = Noted { common: Common::new(), props: ContainerProps::new().sizing(Sizing::FillWidth) }.label("Notes").show(ui, |ui, _| {
                ui.add_space(24.0);
                let id = Probe::new(&probe).label("After").id_salt("after").show(ui).id;
                seen_child.set(id);
                if asks.take() {
                    craft_ui::runtime::focus::request(ui.ctx(), craft_ui::runtime::focus::FocusTarget::Id(id));
                }
            });
            seen.set(out.output.id);
        });
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some((ids.get(), Some(TEXT.into()))), "Tab reaches the text");
    let text = fixture.texts().iter().find(|painted| painted.text == QUOTE).expect("the text is painted").rect;
    assert!(!rings_round(&fixture.frame_clipped_shapes(), text).is_empty(), "the focused text rings");
    ask.set(true);
    let shapes = fixture.frame_clipped_shapes();
    assert_eq!(stop(&fixture), Some((child.get(), None)), "the child took the focus");
    let text = fixture.texts().iter().find(|painted| painted.text == QUOTE).expect("the text is painted").rect;
    assert!(rings_round(&shapes, text).is_empty(), "no ring marks the text focus left");
}
