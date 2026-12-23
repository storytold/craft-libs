//! The body of a container whose axis keeps its left-to-right order (`Props::ltr_axis`) under a right-to-left
//! interface: its content, its scroll offset, its bars and its regions follow the kept order. Its label, the regions
//! of a labeled one and the layers opened from it follow the interface.

use craft_behavior::overlay::{Align, Side};
use craft_behavior::{Axis, PartKey, Sense};
use craft_ui::contract::overlay::{Anchor, Place};
use craft_ui::contract::{
    BodyCx, Bracket, Common, Component, Container, ContainerProps, Cx, EndRegion, FooterPlace, FooterRegion, HeaderEdge, HeaderParts, HeaderRegion,
    MeasureCx, Mount, Overlay, PaneEdge, PartsCx, Props as _, Role, Scroll, ShellPane, Show as _, ShowContainer as _, SideLabel, Sizing, THUMB,
    reset_scroll, scroll_position,
};
use craft_ui::layout::BodyLayout;
use craft_ui::runtime::env::Direction;
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Event, Id, Pos2, Rect, Response, Ui, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ORIGIN: Pos2 = Pos2::new(40.0, 40.0);
const VIEW: Vec2 = vec2(300.0, 200.0);
/// The horizontal and the vertical bar of a scrolling body.
const BAR_X: PartKey = PartKey::new("body_scroll_x");
const BAR_Y: PartKey = PartKey::new("body_scroll_y");

/// A scrolling body whose content is a row, `first` then `last`, wider and taller than its view.
struct Wide {
    fixture: Fixture,
    id: Id,
    first: Rc<RefCell<Seen>>,
    last: Rc<RefCell<Seen>>,
    /// The body asks for its last child to be scrolled into view.
    reveal: Rc<Cell<bool>>,
}

impl Wide {
    /// A scrolling body with the given interface direction, axis, and label.
    fn new(scroll: Scroll, direction: Direction, kept: bool, labeled: bool) -> Self {
        let id = Id::unique("wide body");
        let (first, last): (Rc<RefCell<Seen>>, Rc<RefCell<Seen>>) = Default::default();
        let reveal = Rc::new(Cell::new(false));
        let shown = (first.clone(), last.clone(), reveal.clone());
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, view(), |ui| {
                let props = ContainerProps::new().layout(BodyLayout::row()).scroll(scroll);
                let props = if labeled { props.label(SideLabel::new()) } else { props };
                let slab = Slab::new(props).id(id).label("Balance");
                let slab = if kept { slab.ltr_axis() } else { slab };
                slab.show(ui, |ui, body| {
                    // They take no press, so one on a bar reaches the bar.
                    Probe::new(&shown.0).id_salt("first").size(vec2(700.0, 600.0)).sense(Sense::HOVER).show(ui);
                    let last = Probe::new(&shown.1).id_salt("last").size(vec2(60.0, 600.0)).sense(Sense::HOVER).show(ui);
                    if shown.2.get() {
                        body.reveal_widget(&last);
                    }
                });
            });
        });
        fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(direction).settle();
        Wide { fixture, id, first, last, reveal }
    }

    fn kept(scroll: Scroll) -> Self {
        Self::new(scroll, Direction::Rtl, true, false)
    }

    /// The horizontal offset.
    fn x(&self) -> f64 {
        scroll_position(self.fixture.ctx(), self.id).x
    }

    fn part(&self, part: impl Into<craft_behavior::PartRef>) -> Rect {
        self.fixture.part_rect(self.id, part).expect("the bar is registered")
    }
}

fn view() -> Rect {
    Rect::from_min_size(ORIGIN, VIEW)
}

/// A sideways mouse wheel by `dx` points: a negative one asks for content further to the right.
pub(super) fn sideways(dx: f32) -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(dx, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }
}

#[trial]
fn a_kept_axis_starts_at_the_left_of_its_content_and_the_wheel_scrolls_it_to_the_right() {
    let mut body = Wide::kept(Scroll::horizontal());
    let start = body.first.borrow().rect;
    assert!(start.left() >= view().left(), "the content's first child starts inside the view: {start:?}");
    assert!(body.last.borrow().rect.left() > view().right(), "its last child is past the right edge");
    body.fixture.frame(vec![pointer::moved(view().center())]).frame(vec![sideways(-80.0)]).settle();
    assert!(body.x() > 0.0, "the wheel scrolls into the content");
    assert!(body.first.borrow().rect.left() < start.left(), "the content moves left: {:?}", body.first.borrow().rect);
    body.fixture.frame(vec![sideways(500.0)]).settle();
    assert_eq!(body.x(), 0.0, "the wheel back returns to the start");
}

#[trial]
fn resetting_a_horizontal_body_from_its_end_accepts_the_next_wheel_in_its_content_direction() {
    for (kept, forward) in [(false, 80.0), (true, -80.0)] {
        let mut body = Wide::new(Scroll::horizontal(), Direction::Rtl, kept, false);
        body.fixture.frame(vec![pointer::moved(view().center())]).frame(vec![sideways(forward * 100.0)]).settle();
        let end = body.x();
        assert!(view().x_range().contains(body.last.borrow().rect.center().x), "kept {kept}: the last child scrolls into view");

        reset_scroll(body.fixture.ctx(), body.id);
        body.fixture.frame(vec![sideways(forward)]);
        assert!(0.0 < body.x() && body.x() < end, "kept {kept}: the next wheel scrolls from the reset position");
    }
}

#[trial]
fn a_kept_axis_reveals_a_child_past_its_right_edge() {
    let mut body = Wide::kept(Scroll::horizontal());
    body.reveal.set(true);
    body.fixture.frame(Vec::new()).settle();
    let last = body.last.borrow().rect;
    assert!(view().x_range().contains(last.center().x), "the last child is scrolled into view: {last:?}");
}

/// Scroll Right goes on in a kept axis and back in one that mirrors, and Scroll Left the other way round.
#[trial]
fn access_scrolls_move_a_kept_axis_by_its_own_order() {
    for (kept, on, back) in
        [(true, AccessActionKind::ScrollRight, AccessActionKind::ScrollLeft), (false, AccessActionKind::ScrollLeft, AccessActionKind::ScrollRight)]
    {
        let mut body = Wide::new(Scroll::horizontal(), Direction::Rtl, kept, false);
        let node = body.fixture.node_of(body.id).expect("the body has a node");
        body.fixture.access(on, &node).settle();
        let paged = body.x();
        assert!(paged > 0.0, "kept {kept}: {on:?} pages into the content");
        body.fixture.access(back, &node).settle();
        assert!(body.x() < paged, "kept {kept}: {back:?} pages back");
    }
}

/// The thumb of a kept axis starts at the left of its track, a drag to the right scrolls on, and the bars are painted
/// where they are pressed: the vertical one at the right edge.
#[trial]
fn a_kept_axis_has_its_bars_where_a_left_to_right_body_has_them() {
    let mut body = Wide::kept(Scroll::both());
    let (track, thumb, upright) = (body.part(BAR_X), body.part(BAR_X.at(THUMB)), body.part(BAR_Y));
    assert!(thumb.left() - track.left() < track.right() - thumb.right(), "the thumb rests at the left: {thumb:?} in {track:?}");
    assert!(upright.center().x > view().center().x, "the vertical bar is at the right: {upright:?}");
    let upright_thumb = body.part(BAR_Y.at(THUMB));
    assert_painted(&mut body.fixture, upright_thumb, Axis::Y);
    assert_painted(&mut body.fixture, thumb, Axis::X);
    body.fixture.drag_at(thumb.center(), vec2(40.0, 0.0)).settle();
    assert!(body.x() > 0.0, "a drag to the right scrolls on");
    assert!(body.part(BAR_X.at(THUMB)).left() > thumb.left(), "the thumb follows the pointer");
}

/// A thumb follows the whole drag, including the first motion past slop, in the bar's own direction.
#[trial]
fn a_scroll_thumb_keeps_its_grip_through_the_first_move() {
    for (direction, kept) in [(Direction::Ltr, false), (Direction::Rtl, false), (Direction::Rtl, true)] {
        let mut body = Wide::new(Scroll::both(), direction, kept, false);
        let forward = if direction == Direction::Rtl && !kept { -1.0 } else { 1.0 };
        for (bar, by) in [(BAR_X, vec2(forward * 40.0, 0.0)), (BAR_Y, vec2(0.0, 40.0))] {
            let from = body.part(bar.at(THUMB)).center();
            body.fixture.drag_at(from, by).settle();
            let moved = body.part(bar.at(THUMB)).center() - from;
            assert!((moved - by).length() <= 1.0, "{direction:?}, kept {kept}: thumb moved {moved:?} for a drag of {by:?}");
        }
    }
}

/// Bars that take their own lanes leave the corner free. With overlay bars, the horizontal track spans the full width.
#[trial]
fn a_horizontal_bar_leaves_the_corner_free_when_the_bars_take_lanes() {
    for (direction, kept, labeled) in
        [(Direction::Ltr, false, false), (Direction::Rtl, false, false), (Direction::Rtl, true, false), (Direction::Rtl, true, true)]
    {
        let body = Wide::new(Scroll::both(), direction, kept, labeled);
        let (track, upright) = (body.part(BAR_X), body.part(BAR_Y));
        let corner_on_left = direction == Direction::Rtl && (!kept || labeled);
        let clear = if corner_on_left { upright.right() <= track.left() + 0.5 } else { track.right() <= upright.left() + 0.5 };
        assert!(clear, "{direction:?}, kept {kept}, labeled {labeled}: {track:?} leaves room for {upright:?}");

        let overlay = Wide::new(Scroll::both().overlay(), direction, kept, labeled).part(BAR_X);
        let full = Wide::new(Scroll::horizontal().overlay(), direction, kept, labeled).part(BAR_X);
        assert!(overlay.left() <= full.left() && overlay.right() >= full.right(), "{direction:?}, kept {kept}: {overlay:?} spans {full:?}");
    }
}

/// A container with an end region and a footer.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Ended {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// The first and the last probe in the end region, and the one in the footer.
    seen: [Rc<RefCell<Seen>>; 3],
}

impl Component for Ended {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: EndedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Ended {
    fn end(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Probe::new(&self.seen[0]).id_salt("end first").show(ui);
        Probe::new(&self.seen[1]).id_salt("end last").show(ui);
    }

    fn footer(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let probe = Probe::new(&self.seen[2]).id_salt("footer");
        let width = cx.rect.width();
        if self.props.footer.is_some_and(|footer| footer.place == FooterPlace::Across) && width.is_finite() {
            probe.size(vec2(width.max(0.0), 20.0)).show(ui);
        } else {
            probe.show(ui);
        }
    }
}

/// Shows a kept axis under a right-to-left interface and returns its probe rects and its content column.
fn regions(labeled: bool, place: FooterPlace) -> (Fixture, [Rect; 5], Rect) {
    let seen: [Rc<RefCell<Seen>>; 5] = Default::default();
    let shown = seen.clone();
    let column = Rc::new(Cell::new(Rect::NOTHING));
    let shown_column = column.clone();
    let mut fixture = Fixture::new(move |ui| {
        in_region(ui, view(), |ui| {
            let footer = FooterRegion::new().place(place);
            let end = EndRegion::new().full_height(labeled && place == FooterPlace::Across);
            let props = ContainerProps::new().layout(BodyLayout::row()).end(end).footer(footer).sizing(Sizing::FillWidth);
            let props = if labeled { props.label(SideLabel::new()) } else { props };
            let ended = Ended { common: Common::new(), props, seen: [shown[2].clone(), shown[3].clone(), shown[4].clone()] };
            ended.ltr_axis().label("Balance").id_salt("regions").show(ui, |ui, body| {
                shown_column.set(body.rect);
                Probe::new(&shown[0]).id_salt("first").show(ui);
                Probe::new(&shown[1]).id_salt("last").show(ui);
            });
        });
    });
    fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(Direction::Rtl).settle();
    let rects = seen.map(|seen| seen.borrow().rect);
    assert!(rects.iter().all(|rect| rect.is_positive() && view().contains_rect(*rect)), "every region shows: {rects:?}");
    (fixture, rects, column.get())
}

#[trial]
fn a_kept_axis_has_its_end_region_at_the_right_of_its_content() {
    let (_, [first, last, end, end_last, _], _) = regions(false, FooterPlace::Across);
    let row = [first, last, end, end_last];
    assert!(row.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "from the left, the content, then the end region: {row:?}");
}

/// A labeled container lines up with the rows around it: its label is at the right, its end region at the left, and
/// the content between them and the controls in the end region keep their order. A footer below the content clears the
/// label, and one in the end region stands there.
#[trial]
fn a_labeled_kept_axis_has_its_label_and_its_end_region_on_the_interfaces_sides() {
    for place in [FooterPlace::Across, FooterPlace::EndTop, FooterPlace::EndBottom] {
        let (fixture, [first, last, end, end_last, footer], column) = regions(true, place);
        let label = painted_label(&fixture);
        let row = [end, end_last, first, last, label];
        assert!(
            row.windows(2).all(|pair| pair[0].right() <= pair[1].left()),
            "{place:?}: from the left, the end region, the content, then the label: {row:?}"
        );
        let limit = if place == FooterPlace::Across { label.left() } else { first.left() };
        assert!(footer.right() <= limit, "{place:?}: the footer {footer:?} ends before {limit}");
        if place == FooterPlace::Across {
            assert!(footer.top() >= first.bottom(), "the footer is below the content: {footer:?} {first:?}");
            assert!(
                (footer.left() - column.left()).abs() <= 0.5 && (footer.right() - column.right()).abs() <= 0.5,
                "the footer reaches both edges of the content column: {footer:?} {column:?}"
            );
        }
    }
}

/// The part a `Headed` container declares at the end edge of its header's line.
const GRIP: PartKey = PartKey::new("grip");

/// A container whose header has a child, two trailing controls and a part of its own at the end edge.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Headed {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// The header's child, then the first and the last control.
    seen: [Rc<RefCell<Seen>>; 3],
}

impl Component for Headed {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: HeadedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let slot = cx.header_slot(HeaderEdge::End).expect("the header keeps a slot at its end edge");
        let _ = cx.header_part(HeaderEdge::End, GRIP, slot).sense(Sense::CLICK);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Headed {
    fn header_parts(&self, _: &MeasureCx<'_, Self>) -> HeaderParts {
        HeaderParts::NONE.end(24.0)
    }

    fn header(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Probe::new(&self.seen[0]).id_salt("title").show(ui);
    }

    fn controls(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Probe::new(&self.seen[1]).id_salt("control first").show(ui);
        Probe::new(&self.seen[2]).id_salt("control last").show(ui);
    }
}

/// The trailing controls and end part sit to the right of the header's child in an unlabeled kept axis and to its
/// left in a labeled one. The controls keep their order, and an inline header stands to the left of the body.
#[trial]
fn the_header_of_a_kept_axis_places_its_controls_and_its_end_part_on_one_side() {
    for (labeled, inline) in [(false, false), (true, false), (false, true)] {
        let id = Id::unique("headed");
        let seen: [Rc<RefCell<Seen>>; 3] = Default::default();
        let shown = seen.clone();
        let body = Rc::new(RefCell::new(Seen::default()));
        let shown_body = body.clone();
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, view(), |ui| {
                let header = HeaderRegion::new().trailing(true).inline(inline);
                let props = ContainerProps::new().header(header).sizing(Sizing::FillWidth);
                let props = if labeled { props.label(SideLabel::new()) } else { props };
                Headed { common: Common::new(), props, seen: shown.clone() }.ltr_axis().label("Balance").id(id).show(ui, |ui, _| {
                    Probe::new(&shown_body).id_salt("content").show(ui);
                });
            });
        });
        fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(Direction::Rtl).settle();
        let grip = fixture.part_rect(id, GRIP).expect("the header part is registered");
        let [title, first, last] = seen.map(|seen| seen.borrow().rect);
        let line = if labeled { [grip, first, last, title] } else { [title, first, last, grip] };
        assert!(line.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "labeled {labeled}: from the left: {line:?}");
        if inline {
            let body = body.borrow().rect;
            assert!(grip.right() <= body.left(), "the inline header ends before the body starts: {grip:?} {body:?}");
        }
    }
}

/// Where the label "Balance" is painted.
pub(super) fn painted_label(fixture: &Fixture) -> Rect {
    fixture.texts().iter().find(|text| text.text == "Balance").expect("the label is painted").rect
}

#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Led {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    lead: Rc<RefCell<Seen>>,
}

impl Component for Led {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: LedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Led {
    fn lead(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Probe::new(&self.lead).size(vec2(12.0, 12.0)).show(ui);
    }
}

#[trial]
fn a_labeled_kept_axis_places_its_lead_to_the_right_of_its_label() {
    let lead: Rc<RefCell<Seen>> = Default::default();
    let shown = lead.clone();
    let mut fixture = Fixture::new(move |ui| {
        in_region(ui, view(), |ui| {
            let props = ContainerProps::new().lead(true).label(SideLabel::new()).sizing(Sizing::FillWidth);
            Led { common: Common::new(), props, lead: shown.clone() }.ltr_axis().label("Balance").show(ui, |ui, _| {
                Probe::new(&RefCell::default()).show(ui);
            });
        });
    });
    fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(Direction::Rtl).settle();
    let (lead, label) = (lead.borrow().rect, painted_label(&fixture));
    assert!(lead.is_positive() && label.right() <= lead.left(), "the lead is right of the label and clears it: {lead:?} {label:?}");
}

#[trial]
fn a_linked_bracket_reaches_toward_its_link_in_the_rows_direction() {
    for kept in [false, true] {
        let seen: [Rc<RefCell<Seen>>; 3] = Default::default();
        let shown = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, view(), |ui| {
                let props = ContainerProps::new().layout(BodyLayout::row()).bracket(Bracket::Linked);
                let row = Slab::new(props);
                let row = if kept { row.ltr_axis() } else { row };
                row.show(ui, |ui, _| {
                    Slab::new(ContainerProps::new()).show(ui, |ui, _| {
                        for (name, control) in ["Width", "Height"].into_iter().zip(&shown[..2]) {
                            let props = ContainerProps::new().label(SideLabel::new()).sizing(Sizing::Content);
                            Slab::new(props).ltr_axis().label(name).id_salt(name).show(ui, |ui, _| {
                                Probe::new(control).show(ui);
                            });
                        }
                    });
                    Probe::new(&shown[2]).id_salt("link").show(ui);
                });
            });
        });
        fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(Direction::Rtl).settle();
        let shapes = fixture.frame_shapes();
        let [first, last, link] = seen.map(|seen| seen.borrow().rect);
        for control in [first, last] {
            assert!(
                shapes.iter().any(|shape| {
                    let egui::Shape::LineSegment { points: [control_end, link_end], .. } = shape else { return false };
                    (link_end.y - control.center().y).abs() <= 1.0
                        && link_end.y == control_end.y
                        && link.x_range().contains(link_end.x)
                        && if kept {
                            control.right() <= control_end.x && control_end.x < link_end.x
                        } else {
                            link_end.x < control_end.x && control_end.x <= control.left()
                        }
                }),
                "kept row {kept}: a bracket tick runs from {control:?} toward {link:?}"
            );
        }
    }
}

/// The vertical bar of a labeled kept axis stands on the side away from the label, is painted where it is pressed, and
/// leaves the content free.
#[trial]
fn a_labeled_kept_axis_has_its_vertical_bar_away_from_its_label() {
    let id = Id::unique("labeled column");
    let content: Rc<RefCell<Seen>> = Default::default();
    let shown = content.clone();
    let mut fixture = Fixture::new(move |ui| {
        in_region(ui, view(), |ui| {
            let props = ContainerProps::new().label(SideLabel::new()).scroll(Scroll::vertical()).sizing(Sizing::FillWidth);
            Slab::new(props).ltr_axis().label("Balance").id(id).show(ui, |ui, _| {
                Probe::new(&shown).id_salt("content").size(vec2(60.0, 900.0)).show(ui);
            });
        });
    });
    fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(Direction::Rtl).settle();
    let thumb = fixture.part_rect(id, BAR_Y.at(THUMB)).expect("the vertical thumb is registered");
    let (content, label) = (content.borrow().rect, painted_label(&fixture));
    assert!(thumb.right() <= content.left() + 0.5, "the bar clears the content: {thumb:?} {content:?}");
    assert!(content.right() <= label.left(), "the label is on the other side: {content:?} {label:?}");
    let track = fixture.part_rect(id, BAR_Y).expect("the vertical track is registered");
    let painted = assert_painted(&mut fixture, thumb, Axis::Y);
    assert!(painted.left() - track.left() < track.right() - painted.right(), "the painted thumb hugs the left edge: {painted:?} in {track:?}");
}

/// Finds the painted thumb at rest within the thumb's registered rect.
pub(super) fn assert_painted(fixture: &mut Fixture, thumb: Rect, axis: Axis) -> Rect {
    let length = |rect: Rect| if axis == Axis::X { rect.width() } else { rect.height() };
    fixture
        .frame_shapes()
        .iter()
        .map(egui::Shape::visual_bounding_rect)
        .find(|bounds| length(*bounds) > length(thumb) / 2.0 && thumb.expand(1.0).contains_rect(*bounds))
        .unwrap_or_else(|| panic!("the {axis:?} thumb is painted where it is pressed: {thumb:?}"))
}

/// A labeled kept axis measured with no width limit, in a row, takes a finite width that holds its label and its
/// content, as an unlabeled one does.
#[trial]
fn a_kept_axis_measured_without_a_width_limit_holds_its_content() {
    for labeled in [false, true] {
        let (content, outer): (Rc<RefCell<Seen>>, Rc<Cell<Rect>>) = (Rc::default(), Rc::new(Cell::new(Rect::NOTHING)));
        let starts_at_edge = Rc::new(Cell::new(false));
        let shown = (content.clone(), outer.clone());
        let measured_from_edge = starts_at_edge.clone();
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, view(), |ui| {
                let around = ContainerProps::new().layout(BodyLayout::row()).scroll(Scroll::horizontal());
                Slab::new(around).id_salt("around").show(ui, |ui, _| {
                    let start = ui.available_rect_before_wrap().right();
                    let props = ContainerProps::new().sizing(Sizing::Content);
                    let props = if labeled { props.label(SideLabel::new()) } else { props };
                    let shown_at = Slab::new(props).ltr_axis().label("Balance").id_salt("kept").show(ui, |ui, body| {
                        if !labeled && ui.is_sizing_pass() && start.is_finite() && body.rect.left() >= start - 0.5 {
                            measured_from_edge.set(true);
                        }
                        Probe::new(&shown.0).id_salt("content").show(ui);
                    });
                    shown.1.set(shown_at.output.rect);
                });
            });
        });
        fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(Direction::Rtl).settle();
        let (content, outer) = (content.borrow().rect, outer.get());
        assert!(outer.width() < VIEW.x, "labeled {labeled}: it is as wide as its content: {outer:?}");
        assert!(outer.expand(0.5).contains_rect(content), "labeled {labeled}: {outer:?} holds {content:?}");
        if labeled {
            let label = painted_label(&fixture);
            assert!(outer.expand(0.5).contains_rect(label), "{outer:?} holds {label:?}");
        } else {
            assert!(starts_at_edge.get(), "the left-to-right body measures from the finite edge of its parent's room");
        }
    }
}

/// A pane docked at a side of the window has its grip on the edge toward the centre, on the side the interface docks it
/// at, also when its content keeps its axis order: a drag of that edge toward the centre widens the pane.
#[trial]
fn a_pane_of_a_kept_axis_resizes_from_the_edge_toward_the_centre() {
    for (direction, kept) in [(Direction::Ltr, false), (Direction::Rtl, false), (Direction::Rtl, true)] {
        for edge in [PaneEdge::Start, PaneEdge::End] {
            let id = Id::unique("side pane");
            let rect = Rc::new(Cell::new(Rect::NOTHING));
            let shown = rect.clone();
            let mut fixture = Fixture::new(move |ui| {
                in_region(ui, view(), |ui| {
                    let pane = Slab::new(ContainerProps::new().mount(Mount::Pane(ShellPane::new("side").edge(edge)))).id(id);
                    let pane = if kept { pane.ltr_axis() } else { pane };
                    shown.set(pane.show(ui, |_, _| ()).output.rect);
                });
            });
            fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).direction(direction).settle();
            let case = format!("{direction:?}, kept {kept}, {edge:?}");
            let before = rect.get();
            let on_left = before.center().x < view().center().x;
            assert_eq!(on_left, (edge == PaneEdge::Start) == (direction == Direction::Ltr), "{case}: the pane's side: {before:?}");

            let grip = fixture.part_rect(id, PartKey::new("pane_grip")).expect("the grip is registered");
            assert_eq!(grip.center().x > before.center().x, on_left, "{case}: the grip is on the edge toward the centre: {grip:?} in {before:?}");
            let inward = if on_left { 30.0 } else { -30.0 };
            fixture.drag_at(grip.center(), vec2(inward, 0.0)).settle();
            let after = rect.get();
            assert!(after.width() > before.width(), "{case}: the drag widens the pane: {before:?} -> {after:?}");
        }
    }
}

/// A layer opened from a kept axis follows the interface's direction or keeps its own left-to-right order.
#[trial]
fn a_layer_opened_from_a_kept_axis_scrolls_in_its_own_direction() {
    for (kept, forward) in [(false, 80.0), (true, -80.0)] {
        let id = Id::unique("wide layer");
        let first: Rc<RefCell<Seen>> = Default::default();
        let (shown, button) = (first.clone(), RefCell::new(Seen::default()));
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, view(), |ui| {
                Slab::new(ContainerProps::new().layout(BodyLayout::row())).ltr_axis().id_salt("axis").show(ui, |ui, _| {
                    Probe::new(&button).id_salt("opener").sense(Sense::CLICK).show(ui);
                    let anchor = Rect::from_min_size(ORIGIN + vec2(140.0, 0.0), vec2(40.0, 20.0));
                    let overlay = Overlay::popover().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay)).layout(BodyLayout::row()).scroll(Scroll::horizontal());
                    let layer = Slab::new(props).id(id);
                    let layer = if kept { layer.ltr_axis() } else { layer };
                    layer.show(ui, |ui, _| {
                        Probe::new(&shown).id_salt("first").size(vec2(1500.0, 60.0)).show(ui);
                    });
                });
            });
        });
        fixture.room(vec2(400.0, 300.0)).direction(Direction::Rtl).settle();
        let start = first.borrow().rect;
        let track = fixture.part_rect(id, BAR_X).expect("the layer's bar is registered");
        fixture.frame(vec![pointer::moved(Pos2::new(track.center().x, start.center().y))]).frame(vec![sideways(forward)]).settle();
        assert!(scroll_position(fixture.ctx(), id).x > 0.0, "kept layer {kept}: the wheel scrolls into the content");
        let after = first.borrow().rect;
        assert!((after.left() - start.left()) * forward > 0.0, "kept layer {kept}: the content moves from {start:?} to {after:?}");
    }
}
