//! What a host that catches a panic of its UI and goes on finds: the popup whose content panics closes with
//! `overlay::end_popups` and no later pass runs that content, and a panic in a window of its own leaves the pass of the
//! window around it running.

use craft_behavior::Proposal;
use craft_behavior::overlay::{Align, Side};
use craft_ui::contract::overlay::{Anchor, Place};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Mount, Overlay, OverlayUi, Overlays as _, Props as _, Role, Show as _,
    ShowContainer as _,
};
use craft_ui::runtime::overlay;
use craft_ui::runtime::windows::WindowSpec;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use craft_ui_test_kit::windows::Windows;
use egui::{Pos2, Rect, Response, Ui, Vec2, ViewportId};
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

/// What the test asks of the UI and what the UI did.
#[derive(Default)]
struct State {
    /// Opens the popup in the next pass.
    ask: Cell<bool>,
    /// Whether the popup's content panics.
    fails: Cell<bool>,
    /// Whether the popup is open: the value the caller binds in the bound form.
    open: Cell<bool>,
    /// The runs of the popup's content.
    runs: Cell<u32>,
    /// The passes that reached the part after the popup.
    whole: Cell<u32>,
    /// The panics the host caught.
    caught: Cell<u32>,
}

impl State {
    fn content(&self, ui: &mut Ui) {
        self.runs.set(self.runs.get() + 1);
        if self.fails.get() {
            // Unwinds as a panic does, without a message in the test's output.
            resume_unwind(Box::new("the popup's content fails"));
        }
        Block::new(Vec2::new(60.0, 40.0)).show(ui);
    }
}

fn below_the_corner() -> Overlay {
    let anchor = Rect::from_min_size(Pos2::ZERO, Vec2::splat(10.0));
    Overlay::menu().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start))
}

/// A component that opens a popup of its own.
#[derive(Component)]
#[component(overlay)]
struct Opener {
    #[common]
    common: Common,
    state: Rc<State>,
}

impl Component for Opener {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: OpenerStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(40.0, 20.0))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.state.ask.take() {
            cx.popup("menu").open(cx);
        }
        let open = cx.popup("menu").is_open(cx);
        self.state.open.set(open);
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        ui.show(cx.popup("menu"), below_the_corner(), |ui, _| self.state.content(ui));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A popup layer whose caller holds whether it is open.
#[derive(Component)]
#[component(container)]
struct Sheet<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'a, bool>,
}

impl Component for Sheet<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: SheetStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Sheet<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}

/// Runs `show` as a host that catches its panics and goes on does.
fn guarded(state: &State, ui: &mut Ui, show: impl FnOnce(&mut Ui)) {
    let shown = catch_unwind(AssertUnwindSafe(|| {
        show(ui);
        state.whole.set(state.whole.get() + 1);
    }));
    if shown.is_err() {
        state.caught.set(state.caught.get() + 1);
        overlay::end_popups(ui.ctx());
    }
}

fn opener_fixture(state: &Rc<State>) -> Fixture {
    let state = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        guarded(&state, ui, |ui| {
            Opener { common: Common::new(), state: state.clone() }.id_salt("opener").show(ui);
        });
    });
    fixture.settle();
    fixture
}

/// After the one pass whose popup content panicked, the passes are whole and the content does not run; opened again once
/// its content works, the popup shows it.
fn closed_until_opened_again(fixture: &mut Fixture, state: &State) {
    assert_eq!(state.caught.get(), 1, "the content panicked in one pass");
    let (runs, whole) = (state.runs.get(), state.whole.get());
    fixture.idle(4);
    assert_eq!(state.caught.get(), 1, "no later pass panics");
    assert_eq!(state.runs.get(), runs, "the content of the closed popup does not run");
    assert!(state.whole.get() > whole, "the part after the popup shows again");
    assert!(!state.open.get(), "the popup is closed");
    state.fails.set(false);
    state.ask.set(true);
    fixture.settle();
    assert!(state.open.get(), "the popup opens again");
    assert!(state.runs.get() > runs, "its content shows again");
    assert_eq!(state.caught.get(), 1);
}

/// A popup that has shown would fade out after a plain close, and its content would panic in each pass of the fade.
#[trial]
fn a_shown_popup_whose_content_panics_closes_without_a_fade() {
    let state = Rc::new(State::default());
    let mut fixture = opener_fixture(&state);
    state.ask.set(true);
    fixture.settle();
    assert!(state.runs.get() > 0 && state.open.get(), "the popup shows");
    state.fails.set(true);
    fixture.frame(Vec::new());
    closed_until_opened_again(&mut fixture, &state);
}

/// The open a popup waits for when its content panics in the pass that opens it is dropped.
#[trial]
fn a_popup_whose_content_panics_as_it_opens_stays_closed() {
    let state = Rc::new(State::default());
    let mut fixture = opener_fixture(&state);
    state.fails.set(true);
    state.ask.set(true);
    while state.caught.get() == 0 && state.whole.get() < 64 {
        fixture.frame(Vec::new());
    }
    closed_until_opened_again(&mut fixture, &state);
}

/// A popup whose caller holds its open state gets the close written to the caller's value, though its content would
/// panic in each pass that measures it.
#[trial]
fn a_popup_open_by_its_callers_value_closes_there() {
    bound_popup_closes(false, false);
}

/// As above when the caller measures the popup before it shows it, so the content panics outside the popup's show.
#[trial]
fn a_popup_its_caller_measures_closes_there() {
    bound_popup_closes(true, false);
}

/// A caller that closes the popup itself after the panic opens it again later: no close waits for that opening.
#[trial]
fn a_popup_its_caller_closed_opens_again() {
    bound_popup_closes(false, true);
}

fn bound_popup_closes(measured: bool, caller_closes: bool) {
    let state = Rc::new(State::default());
    let shown = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        if shown.ask.take() {
            shown.open.set(true);
        }
        let mut open = shown.open.get();
        let caught = shown.caught.get();
        guarded(&shown, ui, |ui| {
            let props = ContainerProps::new().mount(Mount::Layer(below_the_corner()));
            let mut sheet = Sheet { common: Common::new(), props, open: Bind::bound(&mut open) }.id_salt("sheet");
            if measured {
                sheet.measure_in(ui, Proposal::Ideal, |ui, _| shown.content(ui));
            }
            sheet.show(ui, |ui, _| shown.content(ui));
        });
        shown.open.set(open && !(caller_closes && shown.caught.get() > caught));
    });
    fixture.settle();
    state.ask.set(true);
    fixture.settle();
    assert!(state.runs.get() > 0 && state.open.get(), "the popup shows");
    state.fails.set(true);
    fixture.frame(Vec::new());
    if caller_closes {
        fixture.idle(12);
    }
    closed_until_opened_again(&mut fixture, &state);
}

/// A panic in the content of a window of its own, caught in the window around it, leaves that window's pass the running
/// one.
#[trial]
fn a_panic_in_a_window_leaves_the_pass_around_it_running() {
    let windows = Windows::new();
    let state = State::default();
    let running = Cell::new(None);
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            guarded(&state, ui, |ui| {
                let props = ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), WindowSpec::tool()));
                let mut open = true;
                let sheet = Sheet { common: Common::new(), props, open: Bind::bound(&mut open) };
                sheet.id_salt("window").show(ui, |ui, _| {
                    // The run in the window panics, not the one that measures in the main window.
                    if ui.ctx().viewport_id() != ViewportId::ROOT {
                        state.content(ui);
                    }
                });
            });
            running.set(Some(ui.ctx().viewport_id()));
        })
    };
    for _ in 0..3 {
        frame();
    }
    assert!(state.runs.get() > 0, "the window shows its content");
    state.fails.set(true);
    frame();
    assert!(state.caught.get() > 0, "the host caught the panic");
    assert_eq!(running.get(), Some(ViewportId::ROOT), "the main window's pass goes on");
    state.fails.set(false);
    let runs = state.runs.get();
    frame();
    assert_eq!(running.get(), Some(ViewportId::ROOT));
    assert!(state.runs.get() > runs, "the window shows its content again");
}
