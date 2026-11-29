//! `PaneArea`: a pane docks only at the edges its spec allows, and Escape during a pane's title drag cancels the drag.

use craft_behavior::Intent;
use craft_i18n::Direction;
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{BodyCx, PaneEdge, Role};
use craft_ui::docking::GroupDrag;
use craft_ui::patterns::dock::{PaneArea, PaneCommands, PaneContent, PaneEdges, PanePlace, PaneRequest, PaneSpec, PaneState};
use craft_ui::runtime::commands::{FireSource, fire};
use craft_ui::runtime::{drag, keys};
use craft_ui::testing::layout::allocate;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::style::tokens;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ROOM: Vec2 = Vec2::new(900.0, 600.0);
/// The floating frame a pane starts in, clear of every edge band.
const FLOAT: Rect = Rect { min: Pos2::new(300.0, 200.0), max: Pos2::new(540.0, 360.0) };
/// Where a floating frame's title row is first tried from its corner; [`Bed::title`] steps past any button there.
const TITLE_AT: Vec2 = Vec2::new(24.0, 10.0);
/// The content of the pane's body. A pane's window sizes to its content: with an empty body its title row, and the
/// move band under it, would be only as wide as the row's Float and Close buttons, so no point of the band would be
/// free of a button, and a press on a button over the band is the button's and never moves the window. A body half as
/// wide and high as the frame, as a real pane has content, leaves the band free room before the buttons at its end.
const BODY: Vec2 = Vec2::new(120.0, 80.0);
/// How far past a button's bounds [`Bed::title`] steps, clear of the button's part.
const PAST_BUTTON: f32 = 8.0;

/// The app's one pane: it docks at `edges` and the app keeps its state by applying the area's requests.
struct Panes {
    edges: PaneEdges,
    state: Rc<Cell<PaneState>>,
}

impl PaneContent<u32> for Panes {
    fn spec(&self, pane: &u32) -> PaneSpec {
        let mut spec = PaneSpec::new(format!("Pane {pane}"), PaneState::floating(FLOAT), FLOAT.size());
        spec.edges = self.edges;
        spec
    }

    fn state(&self, _: &u32) -> Option<PaneState> {
        Some(self.state.get())
    }

    fn body(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        allocate(ui, BODY);
    }
}

/// A pane area of one pane starting at `start`, with what the app saw.
struct Bed {
    fixture: Fixture,
    state: Rc<Cell<PaneState>>,
    requests: Rc<RefCell<Vec<PaneRequest<u32>>>>,
    /// The window Cancels no component took, read last in the UI.
    window_cancels: Rc<Cell<usize>>,
}

fn bed(edges: PaneEdges, start: PaneState) -> Bed {
    let state = Rc::new(Cell::new(start));
    let requests = Rc::new(RefCell::new(Vec::new()));
    let window_cancels = Rc::new(Cell::new(0));
    let (kept, seen, cancels) = (Rc::clone(&state), Rc::clone(&requests), Rc::clone(&window_cancels));
    let mut fixture = Fixture::new(move |ui| {
        let mut content = Panes { edges, state: Rc::clone(&kept) };
        let out = PaneArea::new("Panes", &[0_u32], &mut content).show(ui, |_, _| {});
        for request in out.requests {
            let mut next = kept.get();
            next.apply(&request);
            kept.set(next);
            seen.borrow_mut().push(request);
        }
        if keys::with_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel)) {
            cancels.set(cancels.get() + 1);
        }
    });
    fixture.room(ROOM).settle();
    Bed { fixture, state, requests, window_cancels }
}

impl Bed {
    /// The requests since the last call.
    fn take(&self) -> Vec<PaneRequest<u32>> {
        std::mem::take(&mut *self.requests.borrow_mut())
    }

    /// The places the requests since the last call asked for.
    fn places(&self) -> Vec<PanePlace> {
        self.take()
            .into_iter()
            .filter_map(|request| match request {
                PaneRequest::Place(_, place) => Some(place),
                _ => None,
            })
            .collect()
    }

    /// A point on the floating pane's title row where the window's move band takes the press: clear of the row's
    /// buttons (Float and Close). A press on a button over the band is the button's and never moves the window, so the
    /// point steps past any button at the fixed corner offset; the pane's body ([`BODY`]) keeps the band wider than the
    /// buttons.
    fn title(&self) -> Pos2 {
        let frame = self.state.get().float_rect.unwrap_or(FLOAT);
        let y = frame.min.y + TITLE_AT.y;
        let buttons: Vec<Rect> = self
            .fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .map(|button| button.rect)
            .filter(|button| frame.contains(button.center()) && button.y_range().contains(y))
            .collect();
        let mut x = frame.min.x + TITLE_AT.x;
        while let Some(button) = buttons.iter().find(|button| button.expand(PAST_BUTTON / 2.0).x_range().contains(x)) {
            x = button.max.x + PAST_BUTTON;
        }
        assert!(x < frame.max.x, "the title row keeps a free point of its band: buttons {buttons:?} in {frame:?}");
        Pos2::new(x, y)
    }

    /// Presses the floating pane's title and moves it to `to` in steps, leaving the button down.
    fn hold_title_at(&mut self, to: Pos2) {
        let from = self.title();
        self.fixture.frame(vec![moved(from)]);
        self.fixture.frame(vec![press(from)]);
        for step in 1..=4 {
            self.fixture.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))]);
        }
        self.fixture.idle(1);
    }

    /// Whether the pane menu shows a row labelled `label`.
    fn menu_has(&self, label: &str) -> bool {
        self.fixture.by_label(label).is_some()
    }
}

/// `PaneEdges::SIDES`: the pane menu lists no Move to Top or Bottom, a run of those commands does nothing, and a drop
/// in the top edge band is refused with no drop mark; Start and End still dock.
#[trial]
fn a_pane_offers_and_takes_only_its_dock_edges() {
    let mut start = PaneState::docked(PaneEdge::Start, 200.0);
    start.float_rect = Some(FLOAT);
    let mut bed = bed(PaneEdges::SIDES, start);
    let menu = bed.fixture.by_label("More actions").expect("the docked pane's menu button");
    bed.fixture.click(&menu).idle(2);
    assert!(bed.menu_has("Move to Start") && bed.menu_has("Move to End") && bed.menu_has("Float"), "the side moves and Float are listed");
    // Start, End, Float and Close: a row for Top or Bottom, under any label, makes the count larger.
    assert_eq!(bed.fixture.by_role(Role::MENU_ITEM).len(), 4, "no move to an edge the pane may not dock at");
    bed.fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    bed.take();

    for refused in [PaneCommands::MoveToTop, PaneCommands::MoveToBottom] {
        assert!(!fire(bed.fixture.ctx(), refused, FireSource::Key), "{refused:?} is disabled for the pane");
        bed.fixture.idle(2);
        assert_eq!(bed.places(), Vec::new(), "{refused:?} moves nothing");
    }
    assert!(fire(bed.fixture.ctx(), PaneCommands::MoveToEnd, FireSource::Key), "Move to End runs");
    bed.fixture.idle(2);
    assert_eq!(bed.places(), vec![PanePlace::Docked(PaneEdge::End)], "the pane docks at the end edge");

    assert!(fire(bed.fixture.ctx(), PaneCommands::Float, FireSource::Key), "Float runs");
    bed.fixture.idle(2);
    assert_eq!(bed.places(), vec![PanePlace::Floating]);
    let area = bed.fixture.shown();
    let top = Pos2::new(area.center().x, area.top() + 2.0);
    bed.hold_title_at(top);
    assert!(drag::active::<GroupDrag<u32>>(bed.fixture.ctx()).is_some(), "the title move started a window drag");
    assert!(drag::mark(bed.fixture.ctx()).is_none(), "the top edge band takes no drop and draws no mark");
    bed.fixture.frame(vec![release(top)]).idle(2);
    assert_eq!(bed.places(), Vec::new(), "the release over the top edge docks nothing");
    assert_eq!(bed.state.get().place, PanePlace::Floating);

    let side = Pos2::new(area.left() + 2.0, area.center().y);
    bed.hold_title_at(side);
    assert!(drag::mark(bed.fixture.ctx()).is_some(), "the start edge band takes the drop and marks it");
    bed.fixture.frame(vec![release(side)]).idle(2);
    assert_eq!(bed.places(), vec![PanePlace::Docked(PaneEdge::Start)], "the release over the start edge docks the pane there");
}

/// Escape during a floating pane's title drag cancels the drag: no drop runs, the pane is back at the rect it had, and
/// neither the window nor the app sees the Escape.
#[trial]
fn escape_during_a_pane_title_drag_cancels_it_and_reaches_nothing_else() {
    let mut bed = bed(PaneEdges::ALL, PaneState::floating(FLOAT));
    bed.take();
    let area = bed.fixture.shown();
    let start = Pos2::new(area.left() + 2.0, area.center().y);
    bed.hold_title_at(start);
    assert!(drag::active::<GroupDrag<u32>>(bed.fixture.ctx()).is_some(), "the title move started a window drag");
    assert!(drag::mark(bed.fixture.ctx()).is_some(), "over the start edge band a release would dock the pane");
    bed.window_cancels.set(0);
    bed.fixture.key(Key::Escape, Modifiers::NONE);
    assert!(drag::active::<GroupDrag<u32>>(bed.fixture.ctx()).is_none(), "Escape cancelled the drag");
    bed.fixture.frame(vec![release(start)]).idle(2);
    assert_eq!(bed.places(), Vec::new(), "the release after Escape docks nothing");
    assert_eq!(bed.state.get().place, PanePlace::Floating, "the pane stays floating");
    assert_eq!(bed.state.get().float_rect, Some(FLOAT), "the pane is back where the drag began");
    assert_eq!(bed.window_cancels.get(), 0, "the Escape went to the drag alone");
}

/// The float rects a pane's requests since the last call reported.
fn float_rects(requests: &[PaneRequest<u32>]) -> Vec<Rect> {
    requests
        .iter()
        .filter_map(|request| match request {
            PaneRequest::FloatRect(_, rect) => Some(*rect),
            _ => None,
        })
        .collect()
}

/// Float reports the rect the pane floats in with its place, so an app that keeps the float rect (as WordCraft keeps
/// the Styles pane's) has it from the Float on, not only after a move or resize: a pane with no kept rect reports
/// where the area draws it, one with a kept rect reports that rect.
#[trial]
fn float_reports_the_rect_the_pane_floats_in() {
    let mut bed = bed(PaneEdges::ALL, PaneState::docked(PaneEdge::Start, 200.0));
    bed.take();
    assert!(fire(bed.fixture.ctx(), PaneCommands::Float, FireSource::Key), "Float runs");
    bed.fixture.idle(2);
    let requests = bed.take();
    assert!(requests.contains(&PaneRequest::Place(0, PanePlace::Floating)), "{requests:?}");
    let reported = float_rects(&requests);
    assert_eq!(reported.len(), 1, "the Float reports one rect: {requests:?}");
    assert_eq!(reported[0].size(), FLOAT.size(), "at the pane's float size");
    assert_eq!(bed.state.get().float_rect, Some(reported[0]), "the app kept it by applying the requests");
    let frame = bed.fixture.by_label("Pane 0").expect("the floating pane").rect;
    assert!((frame.min - reported[0].min).length() < 1.0, "the pane floats where the rect says: {frame:?} against {:?}", reported[0]);

    // A docked pane that keeps a float rect reports that rect.
    let mut start = PaneState::docked(PaneEdge::Start, 200.0);
    start.float_rect = Some(FLOAT);
    let mut kept = self::bed(PaneEdges::ALL, start);
    kept.take();
    assert!(fire(kept.fixture.ctx(), PaneCommands::Float, FireSource::Key), "Float runs");
    kept.fixture.idle(2);
    assert_eq!(float_rects(&kept.take()), vec![FLOAT], "the kept rect is reported");
    let frame = kept.fixture.by_label("Pane 0").expect("the floating pane").rect;
    assert!((frame.min - FLOAT.min).length() < 1.0, "the pane floats in its kept rect: {frame:?}");
}

<<<<<<< HEAD
/// Inner bottom panes occupy only the outer centre, and resizing one reports to that area alone.
#[trial]
fn a_pane_area_nests_in_another_areas_centre() {
    struct Nested {
        states: Rc<RefCell<[PaneState; 3]>>,
    }

    impl PaneContent<u32> for Nested {
        fn spec(&self, pane: &u32) -> PaneSpec {
            PaneSpec::new(format!("Nested pane {pane}"), self.states.borrow()[*pane as usize], FLOAT.size())
        }

        fn state(&self, pane: &u32) -> Option<PaneState> {
            Some(self.states.borrow()[*pane as usize])
        }

        fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}
    }

    let states = Rc::new(RefCell::new([
        PaneState::docked(PaneEdge::Start, 180.0),
        PaneState::docked(PaneEdge::End, 180.0),
        PaneState::docked(PaneEdge::Bottom, 150.0),
    ]));
    let outer_requests = Rc::new(RefCell::new(Vec::new()));
    let inner_requests = Rc::new(RefCell::new(Vec::new()));
    let centres = Rc::new(Cell::new(Rect::NOTHING));
    let (kept, outer_seen, inner_seen, centre_seen) = (states.clone(), outer_requests.clone(), inner_requests.clone(), centres.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut outer = Nested { states: kept.clone() };
        let output = PaneArea::new("Outer area", &[0_u32, 1], &mut outer).show(ui, |ui, _| {
            let mut inner = Nested { states: kept.clone() };
            let output = PaneArea::new("Inner area", &[2_u32], &mut inner).show(ui, |_, _| {});
            centre_seen.set(output.response.rect);
            for request in output.requests {
                if let PaneRequest::Resize(pane, _) = &request {
                    kept.borrow_mut()[*pane as usize].apply(&request);
                }
                inner_seen.borrow_mut().push(request);
            }
        });
        outer_seen.borrow_mut().extend(output.requests);
    });
    fixture.room(ROOM).settle();
    let start = fixture.by_label("Nested pane 0").expect("the start pane").rect;
    let end = fixture.by_label("Nested pane 1").expect("the end pane").rect;
    let bottom = fixture.by_label("Nested pane 2").expect("the inner bottom pane").rect;
    let centre = centres.get();
    assert!((start.top() - end.top()).abs() < 1.0 && (start.bottom() - end.bottom()).abs() < 1.0);
    assert!(start.top() < bottom.top() && end.top() < bottom.top(), "both side panes span above the inner bottom pane");
    assert!(bottom.left() >= start.right() && bottom.right() <= end.left(), "the inner pane lies between the outer sides");
    assert!((bottom.width() - centre.width()).abs() < 1.0, "the inner bottom pane spans its area's width");
    assert!(
        (start.bottom() - centre.bottom()).abs() < 1.0 && (end.bottom() - centre.bottom()).abs() < 1.0,
        "the outer side panes span the full height"
    );

    outer_requests.borrow_mut().clear();
    inner_requests.borrow_mut().clear();
    fixture.drag_at(bottom.center_top(), Vec2::new(0.0, -50.0)).settle();
    assert!(
        inner_requests.borrow().iter().any(|request| matches!(request, PaneRequest::Resize(2, size) if *size > bottom.height())),
        "the inner area's grip reports the increased extent"
    );
    assert!(
        !outer_requests.borrow().iter().any(|request| matches!(request, PaneRequest::Resize(..))),
        "resizing the inner pane never resizes an outer pane"
    );
=======
/// The x of each vertical divider-coloured line one frame of `bed` paints.
fn vertical_rules(bed: &mut Bed) -> Vec<f32> {
    let divider = craft_ui::style::rgba_color(tokens(Mode::Light, Contrast::Standard).color.line.divider);
    bed.fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points: [a, b], stroke } if (a.x - b.x).abs() < 0.5 && stroke.color == divider => Some(a.x),
            _ => None,
        })
        .collect()
}

/// A docked pane rules its inner edge, the one facing the centre, which flips in RTL; a floating pane rules nothing.
#[trial]
fn a_docked_pane_rules_its_inner_edge_and_a_floating_one_does_not() {
    const EXTENT: f32 = 200.0;
    for (edge, rtl, inner) in [
        (PaneEdge::Start, false, EXTENT),
        (PaneEdge::End, false, ROOM.x - EXTENT),
        (PaneEdge::Start, true, ROOM.x - EXTENT),
        (PaneEdge::End, true, EXTENT),
    ] {
        let mut bed = bed(PaneEdges::SIDES, PaneState::docked(edge, EXTENT));
        if rtl {
            bed.fixture.direction(Direction::Rtl).settle();
        }
        let rules = vertical_rules(&mut bed);
        assert!(rules.iter().any(|x| (x - inner).abs() < 3.0), "{edge:?} rtl={rtl}: a rule on the inner edge at {inner}, got {rules:?}");
        assert_eq!(rules.len(), 1, "{edge:?} rtl={rtl}: no rule on the outer edge");
    }
    let mut floating = bed(PaneEdges::SIDES, PaneState::floating(FLOAT));
    assert_eq!(vertical_rules(&mut floating), Vec::<f32>::new(), "a floating pane draws no inner-edge rule");
>>>>>>> 07a8c471ed
}
