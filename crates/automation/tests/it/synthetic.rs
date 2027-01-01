//! Synthetic input through the window host: held presses and keys, drags, modifiers, the wheel, Caps Lock, hover rest,
//! document coordinates and input-method compositions, as the passes see them, and the params refused before
//! anything is queued.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_automation::access::{NO_CONTROL, NO_TREE};
use craft_automation::synthetic::{
    At, Click, ClickTarget, Focus, KeyPress, MAX_CLICKS, MAX_DRAG_STEPS, MAX_SCREEN_POINT, NO_DOCUMENT, NO_NODES, NOT_FINITE, OFF_SCREEN,
    input_method,
};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::egui::injected::hook_without_pass;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Event, ImeEvent, Key, Pos2, Rect, ViewportId, pos2};
use serde_json::{Value, json};

/// What one pass saw of the input.
#[derive(Clone, Debug, Default)]
struct Seen {
    primary_down: bool,
    pos: Option<Pos2>,
    alt: bool,
    shift: bool,
    space_down: bool,
    any_key_down: bool,
    events: Vec<Event>,
    injected: bool,
}

struct Rig {
    fx: Fixture,
    passes: Rc<RefCell<Vec<Seen>>>,
}

/// Screen points between one page's top and the next's, in a canvas that stacks its pages down the screen.
const PAGE_STEP: f32 = 200.0;

/// Document points are screen points doubled, as a canvas at 50 % shows them, with each page [`PAGE_STEP`] below
/// the one before.
fn map(page: usize, at: Pos2) -> Option<Pos2> {
    let page = u16::try_from(page).ok()?;
    Some(pos2(at.x / 2.0, at.y / 2.0 + f32::from(page) * PAGE_STEP))
}

impl Rig {
    fn new() -> Self {
        let passes = Rc::new(RefCell::new(Vec::new()));
        let seen = passes.clone();
        let fx = Fixture::new(move |ui| {
            let injected = WindowHost::of(ui.ctx()).injected_pass();
            seen.borrow_mut().push(ui.input(|i| Seen {
                primary_down: i.pointer.primary_down(),
                pos: i.pointer.latest_pos(),
                alt: i.modifiers.alt,
                shift: i.modifiers.shift,
                space_down: i.keys_down.contains(&Key::Space),
                any_key_down: !i.keys_down.is_empty(),
                events: i.events.clone(),
                injected,
            }));
        });
        Self { fx, passes }
    }

    fn host(&self) -> WindowHost {
        WindowHost::of(self.fx.ctx())
    }

    /// Sends `method` and runs frames until the host has processed the input, then one more.
    fn send(&mut self, method: &str, params: Value) -> &mut Self {
        let host = self.host();
        input_method(method, &params, &host, ViewportId::ROOT, &map).expect("an input method").expect("valid params");
        for _ in 0..32 {
            self.fx.frame(Vec::new());
            if host.injected_idle() {
                break;
            }
        }
        assert!(host.injected_idle(), "{method} was processed");
        self.fx.frame(Vec::new());
        self
    }

    /// A rig that shows one plain text field instead of recording the passes, with the field's text and where it
    /// lies.
    fn with_field() -> (Self, Rc<RefCell<String>>, Rc<Cell<Rect>>) {
        let (text, rect) = (Rc::new(RefCell::new(String::new())), Rc::new(Cell::new(Rect::NOTHING)));
        let (shown_text, shown_rect) = (text.clone(), rect.clone());
        let fx = Fixture::new(move |ui| {
            shown_rect.set(TextField::new("Name", Bind::bound(&mut *shown_text.borrow_mut())).show(ui).response.rect);
        });
        (Self { fx, passes: Rc::default() }, text, rect)
    }

    /// What the latest pass saw.
    fn now(&self) -> Seen {
        self.passes.borrow().last().cloned().expect("a pass ran")
    }

    /// Every pass's events since the last call.
    fn take(&self) -> Vec<Seen> {
        std::mem::take(&mut *self.passes.borrow_mut())
    }
}

/// A press held with `hold: true` stays down across passes; moves while held drag; `ui.release` lets it go. The
/// points are document points the application maps.
#[trial]
fn a_held_press_stays_down_until_its_release() {
    let mut rig = Rig::new();
    rig.send("ui.click", json!({"x": 200, "y": 100, "coordinates": "document", "hold": true}));
    rig.fx.idle(3);
    assert!(rig.now().primary_down, "the press is held across passes");
    assert_eq!(rig.now().pos, Some(pos2(100.0, 50.0)), "the document point is mapped");
    rig.send("ui.move", json!({"x": 300, "y": 100, "coordinates": "document"}));
    assert!(rig.now().primary_down && rig.now().pos == Some(pos2(150.0, 50.0)), "a move while held drags");
    rig.send("ui.move", json!({"x": 300, "y": 100, "coordinates": "document", "page": 1}));
    assert_eq!(rig.now().pos, Some(pos2(150.0, 50.0 + PAGE_STEP)), "a document point is mapped on the page it names");
    rig.send("ui.release", json!({}));
    assert!(!rig.now().primary_down, "the release lets it go");
    rig.send("ui.click", json!({"x": 10, "y": 10}));
    assert!(!rig.now().primary_down, "a click without hold releases");
}

/// `ui.drag` presses at its start, moves with the button down through `steps` points towards its end, each on a pass
/// of its own, and lets go at the end. Its points are mapped as every request's are.
#[trial]
fn a_drag_presses_moves_held_and_releases_at_its_end() {
    let mut rig = Rig::new();
    rig.fx.settle();
    rig.take();
    rig.send(
        "ui.drag",
        json!({"from": {"x": 200, "y": 100, "coordinates": "document"}, "to": {"x": 600, "y": 300, "coordinates": "document"}, "steps": 4}),
    );
    let (from, to) = (pos2(100.0, 50.0), pos2(300.0, 150.0));
    let passes = rig.take();
    let held: Vec<Pos2> = passes.iter().filter(|pass| pass.primary_down).filter_map(|pass| pass.pos).collect();
    assert_eq!(held.first(), Some(&from), "the press goes down at the mapped start");
    let moved: Vec<Pos2> = held.iter().copied().filter(|at| *at != from).collect();
    assert!(moved.len() >= 3, "the moves land on passes of their own with the button down: {held:?}");
    assert!(moved.windows(2).all(|pair| pair[1].x >= pair[0].x && pair[1].y >= pair[0].y), "they head for the end: {moved:?}");
    let released = passes.iter().flat_map(|pass| &pass.events).find_map(|event| match event {
        Event::PointerButton { pressed: false, pos, .. } => Some(*pos),
        _ => None,
    });
    assert_eq!(released, Some(to), "the release is at the mapped end");
    assert!(passes.last().is_some_and(|pass| !pass.primary_down), "nothing stays held");
}

/// `ui.drag` presses at `from`, moves to `to` in `steps` even steps with the button down, releases at `to` with its
/// modifiers held throughout, then lets them go. Each point is in its own space: `to` here is a document point.
#[trial]
fn a_drag_presses_moves_in_steps_and_releases_at_its_end() {
    let mut rig = Rig::new();
    rig.fx.settle();
    rig.take();
    let to = map(0, pos2(220.0, 40.0)).expect("the test map places every point");
    rig.send("ui.drag", json!({"from": {"x": 10, "y": 20}, "to": {"x": 220, "y": 40, "coordinates": "document"}, "steps": 4, "shift": true}));
    let after = rig.now();
    let events: Vec<Event> = rig.take().into_iter().flat_map(|pass| pass.events).collect();
    let buttons: Vec<(Pos2, bool, bool)> = events
        .iter()
        .filter_map(|event| match event {
            Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers } => Some((*pos, *pressed, modifiers.shift)),
            _ => None,
        })
        .collect();
    assert_eq!(buttons, vec![(pos2(10.0, 20.0), true, true), (to, false, true)], "one press at `from`, one release at `to`, both with Shift");
    let held = events.iter().skip_while(|event| !matches!(event, Event::PointerButton { pressed: true, .. }));
    let moves: Vec<Pos2> = held
        .take_while(|event| !matches!(event, Event::PointerButton { pressed: false, .. }))
        .filter_map(|event| match event {
            Event::PointerMoved(at) => Some(*at),
            _ => None,
        })
        .collect();
    assert_eq!(moves.len(), 4, "one move per step while the button is down: {moves:?}");
    assert!(moves.windows(2).all(|pair| pair[1].x > pair[0].x), "each step goes further towards `to`: {moves:?}");
    assert_eq!(moves.last(), Some(&to), "the last step lands on `to`");
    assert!(!after.primary_down && !after.shift, "the drag leaves no button or modifier held");
}

/// A drag keeps its modifiers held after its release while other input stays down, as a click does.
#[trial]
fn a_drag_keeps_its_modifiers_while_a_held_key_stays_down() {
    let mut rig = Rig::new();
    rig.send("ui.key", json!({"key": "Space", "hold": true}));
    rig.send("ui.drag", json!({"from": {"x": 10, "y": 10}, "to": {"x": 60, "y": 10}, "steps": 2, "shift": true}));
    let after = rig.now();
    assert!(after.space_down && !after.primary_down, "the key stays down and the drag's button is up");
    assert!(after.shift, "the modifiers stay with the held key");
    rig.send("ui.release", json!({}));
    assert!(!rig.now().space_down && !rig.now().shift, "the release lets everything go");
}

/// A move's modifiers stay held after it (a hover with modifiers); a click that holds nothing lets its own go.
#[trial]
fn a_move_keeps_its_modifiers_and_a_click_lets_them_go() {
    let mut rig = Rig::new();
    rig.send("ui.move", json!({"x": 40, "y": 40, "alt": true}));
    rig.fx.idle(3);
    assert!(rig.now().alt, "the move's modifier stays held");
    rig.send("ui.click", json!({"x": 40, "y": 40, "shift": true}));
    let seen = rig.now();
    assert!(!seen.alt && !seen.shift, "the click names its own modifiers and lets them go");
    let presses: Vec<_> = rig
        .take()
        .into_iter()
        .flat_map(|pass| pass.events)
        .filter_map(|event| match event {
            Event::PointerButton { pressed: true, modifiers, .. } => Some(modifiers),
            _ => None,
        })
        .collect();
    assert!(presses.len() == 1 && presses[0].shift && !presses[0].alt, "the press carries the click's modifiers");
}

/// A key held with `hold: true` stays down across passes until `ui.release {key}`.
#[trial]
fn a_held_key_stays_down_until_its_release() {
    let mut rig = Rig::new();
    rig.send("ui.key", json!({"key": "Space", "hold": true}));
    rig.fx.idle(3);
    assert!(rig.now().space_down);
    rig.send("ui.release", json!({"key": "Space"}));
    assert!(!rig.now().space_down);
    rig.send("ui.key", json!({"key": "Space"}));
    assert!(!rig.now().space_down, "a key without hold is released");
}

/// `ui.key` reads chord text as the apps' scripts write it: `Cmd+D` is D with the command flag, and a chord's
/// modifiers add to the modifier fields; a chord with no key is refused.
#[trial]
fn a_key_written_as_a_chord_presses_with_its_modifiers() {
    let press = |params: Value| KeyPress::from_params(&params);
    assert_eq!(press(json!({"key": "Cmd+D"})), press(json!({"key": "D", "command": true})), "the chord's modifier is the flag's");
    let both = press(json!({"key": "Shift+D", "command": true})).expect("a chord with a flag");
    assert!(both.mods.shift && both.mods.cmd, "the chord's and the field's modifiers are both held: {both:?}");
    assert!(press(json!({"key": "Cmd+"})).is_err(), "a chord with no key is refused");
}

/// A wheel turn reaches the pass at its point with its delta and modifiers.
#[trial]
fn a_wheel_turn_carries_its_modifiers() {
    let mut rig = Rig::new();
    rig.send("ui.wheel", json!({"x": 30, "y": 20, "dy": 40, "alt": true}));
    let passes = rig.take();
    let turn = passes.iter().find_map(|pass| {
        pass.events.iter().find_map(|event| match event {
            Event::MouseWheel { delta, modifiers, .. } => Some((pass.pos, *delta, *modifiers)),
            _ => None,
        })
    });
    let (pos, delta, modifiers) = turn.expect("a pass saw the turn");
    assert_eq!(pos, Some(pos2(30.0, 20.0)));
    assert!(delta.y > 0.0 && delta.x == 0.0 && modifiers.alt);
}

/// The injected Caps Lock state wins over the platform's until it is cleared.
#[trial]
fn injected_caps_lock_holds_until_cleared() {
    let mut rig = Rig::new();
    let platform = craft_ui::runtime::lock_keys::caps_lock(rig.fx.ctx());
    rig.send("ui.capsLock", json!({"on": !platform}));
    assert_eq!(craft_ui::runtime::lock_keys::caps_lock(rig.fx.ctx()), !platform);
    assert_eq!(rig.host().injected_caps_lock(), Some(!platform));
    rig.send("ui.capsLock", json!({"on": null}));
    assert_eq!(rig.host().injected_caps_lock(), None);
}

/// Per pass: whether the waiter had its reply by the pass's end, and the pointer position the pass saw.
type PassLog = Rc<RefCell<Vec<(bool, Option<Pos2>)>>>;

/// A fixture whose UI polls `channel` at the end of each pass, as an application does after its UI, with `discard`
/// asking egui to run the pass again on the passes it is true for; `answered` records, per pass, whether the waiter
/// had its reply by the pass's end and the pointer position the pass saw.
fn polling_fixture(
    channel: Rc<RefCell<craft_automation::control::ControlChannel>>,
    reply: Rc<std::sync::mpsc::Receiver<craft_automation::control::ControlResponse>>,
    discard: impl Fn(usize) -> bool + 'static,
) -> (Fixture, PassLog) {
    let answered = Rc::new(RefCell::new(Vec::new()));
    let seen = answered.clone();
    let fx = Fixture::new(move |ui| {
        let pass = seen.borrow().len();
        if discard(pass) {
            ui.ctx().request_discard("the test runs this pass again");
        }
        channel.borrow_mut().poll_input(&WindowHost::of(ui.ctx()));
        let pos = ui.input(|i| i.pointer.latest_pos());
        seen.borrow_mut().push((reply.try_recv().is_ok(), pos));
    });
    (fx, answered)
}

/// A waiter on a move is answered at the end of the pass that ran the move, not a pass later: the application polls
/// after its UI, where the running pass has not ended yet.
#[trial]
fn a_waiter_is_answered_by_the_pass_that_ran_its_step() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};

    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (req, reply) = ControlRequest::new("ui.move", json!({"x": 30, "y": 20}));
    let (mut fx, answered) = polling_fixture(channel.clone(), Rc::new(reply), |_| false);
    fx.idle(2);
    answered.borrow_mut().clear();
    let host = WindowHost::of(fx.ctx());
    input_method("ui.move", &json!({"x": 30, "y": 20}), &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    channel.borrow_mut().settle(req, Reply::AfterInput, None, 0.0);
    fx.frame(Vec::new());
    let passes = answered.borrow().clone();
    assert_eq!(passes, vec![(true, Some(pos2(30.0, 20.0)))], "the pass that saw the move answered it");
}

/// Wheel turns a client sends one after another, each after the reply to the one before, take one frame each when
/// the application takes them from the channel before the frame: the turn enters the frame about to run, and that
/// frame answers it.
#[trial]
fn input_taken_before_the_frame_is_answered_by_that_frame() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    use craft_automation::synthetic::is_input_method;

    let (transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (replies, reply) = std::sync::mpsc::channel();
    let (mut fx, answered) = polling_fixture(channel.clone(), Rc::new(reply), |_| false);
    let host = WindowHost::of(fx.ctx());
    // The pointer is already where the turns go, so each turn is one step with no move before it.
    input_method("ui.move", &json!({"x": 30, "y": 20}), &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    fx.idle(2);
    answered.borrow_mut().clear();
    for (turn, dy) in [40, -40, 40].into_iter().enumerate() {
        // The client sends the next turn once it has read the reply to the one before.
        let (mut sent, _) = ControlRequest::new("ui.wheel", json!({"x": 30, "y": 20, "dy": dy}));
        sent.reply = replies.clone();
        transport.send(sent).expect("sent");
        // Before the frame, as eframe's `App::raw_input_hook` runs.
        let req = channel.borrow_mut().next_request_if(is_input_method).expect("the turn is taken before the frame");
        input_method(&req.method, &req.params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
        channel.borrow_mut().settle(req, Reply::AfterInput, None, 0.0);
        fx.frame(Vec::new());
        let passes = std::mem::take(&mut *answered.borrow_mut());
        assert_eq!(passes, vec![(true, Some(pos2(30.0, 20.0)))], "turn {turn}: the frame that ran the turn answered it");
    }
}

/// A pass egui runs again (`request_discard`) does not answer: the pass that runs again, and draws what the step
/// did, does.
#[trial]
fn a_pass_run_again_leaves_the_answer_to_its_rerun() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};

    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (req, reply) = ControlRequest::new("ui.move", json!({"x": 30, "y": 20}));
    let start = Rc::new(Cell::new(usize::MAX));
    let first = start.clone();
    let (mut fx, answered) = polling_fixture(channel.clone(), Rc::new(reply), move |pass| pass == first.get());
    fx.idle(2);
    start.set(answered.borrow().len());
    let host = WindowHost::of(fx.ctx());
    input_method("ui.move", &json!({"x": 30, "y": 20}), &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    channel.borrow_mut().settle(req, Reply::AfterInput, None, 0.0);
    fx.frame(Vec::new());
    assert_eq!(fx.passes(), 2, "egui ran the discarded pass again");
    let passes: Vec<bool> = answered.borrow()[start.get()..].iter().map(|(done, _)| *done).collect();
    assert_eq!(passes, vec![false, true], "the rerun answers, the discarded pass does not");
}

/// A withdrawal of another request does not answer in a pass egui runs again either: the rerun answers both requests.
#[trial]
fn a_withdrawal_in_a_pass_run_again_is_answered_by_its_rerun() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};

    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let params = json!({"key": "A", "hold": true});
    let (req, reply) = ControlRequest::new("ui.key", params.clone());
    let reply = Rc::new(reply);
    let start = Rc::new(Cell::new(usize::MAX));
    let first = start.clone();
    let (mut fx, answered) = polling_fixture(channel.clone(), reply, move |pass| pass == first.get());
    fx.idle(2);
    start.set(answered.borrow().len());
    let host = WindowHost::of(fx.ctx());
    input_method("ui.key", &params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    let key = host.injected_last_request();
    channel.borrow_mut().settle(req, Reply::after_input_request(key), None, 0.0);
    let click = json!({"x": 20, "y": 20});
    input_method("ui.click", &click, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    let (req, dropped) = ControlRequest::new("ui.click", click);
    channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
    host.withdraw_injected(ViewportId::ROOT);
    fx.frame(Vec::new());
    assert_eq!(fx.passes(), 2, "egui ran the discarded pass again");
    let passes: Vec<bool> = answered.borrow()[start.get()..].iter().map(|(done, _)| *done).collect();
    assert_eq!(passes, vec![false, true], "the rerun answers the key, the discarded pass does not");
    assert_eq!(dropped.try_recv().expect("the click is answered")["ok"], false);
}

/// The payload the delivery trial's tile drags.
struct Tile(u32);

/// Where the delivery trial's tile lies, and the zone that takes its drop.
const TILE: Rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(50.0, 40.0));
const SLOT: Rect = Rect::from_min_max(pos2(200.0, 10.0), pos2(300.0, 80.0));

/// Per pass of the delivery trial: whether the drag's waiter had its reply by the pass's end, and the tile dropped.
type DeliveryLog = Rc<RefCell<Vec<(bool, Option<u32>)>>>;

/// A zone target that takes any tile.
struct TakesTiles;

impl craft_ui::runtime::drag::DropTarget<Tile> for TakesTiles {
    type Drop = u32;

    fn accept(&self, payload: &Tile, _: Pos2, _: craft_behavior::DropOperation) -> Option<u32> {
        Some(payload.0)
    }

    fn mark(&self, _: &u32) -> craft_ui::runtime::drag::DropMark {
        craft_ui::runtime::drag::DropMark::Into(SLOT)
    }
}

/// A drop is delivered in the pass after its release, so the waiter on a `ui.drag` released over a target is answered
/// by the pass that delivered the drop: a following request reads the application with the drop made.
#[trial]
fn a_drag_released_over_a_target_is_answered_once_the_drop_is_delivered() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    use craft_ui::runtime::drag::{self, DragPreview, DropZone};

    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let params = json!({"from": {"x": TILE.center().x, "y": TILE.center().y}, "to": {"x": SLOT.center().x, "y": SLOT.center().y}, "steps": 4});
    let (req, reply) = ControlRequest::new("ui.drag", params.clone());
    let answered: DeliveryLog = Rc::default();
    let (polling, seen) = (channel.clone(), answered.clone());
    let dropped = Rc::new(Cell::new(None));
    let mut fx = Fixture::new(move |ui| {
        let tile = ui.interact(TILE, ui.scope_id().with("tile"), egui::Sense::drag());
        if tile.drag_started() {
            let env = craft_ui::runtime::env::Env::of(ui);
            drag::start(ui.ctx(), tile.id, &env.view(), std::sync::Arc::new(Tile(7)), Vec::new(), DragPreview::None);
        }
        if let Some(tile) = drag::zone_target(ui, ui.scope_id().with("slot"), DropZone::new(ui.layer_id(), SLOT), &TakesTiles) {
            dropped.set(Some(tile));
        }
        polling.borrow_mut().poll_input(&WindowHost::of(ui.ctx()));
        seen.borrow_mut().push((reply.try_recv().is_ok(), dropped.get()));
    });
    fx.idle(2);
    let host = WindowHost::of(fx.ctx());
    input_method("ui.drag", &params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    channel.borrow_mut().settle(req, Reply::AfterInput, None, 0.0);
    fx.idle(12);
    let passes = answered.borrow().clone();
    let answer = passes.iter().find(|(done, _)| *done).expect("the drag was answered");
    assert_eq!(answer.1, Some(7), "the pass that answered had the drop: {passes:?}");
}

/// A move with `rest` counts as processed only once the pointer has rested that long.
#[trial]
fn a_hover_rest_holds_the_reply_until_it_has_passed() {
    let mut rig = Rig::new();
    let host = rig.host();
    input_method("ui.move", &json!({"x": 50, "y": 50, "rest": 0.5}), &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    rig.fx.idle(3);
    assert!(!host.injected_idle(), "the rest has not passed");
    rig.fx.advance(1.0).frame(Vec::new());
    assert!(host.injected_idle(), "the rest has passed");
}

/// Only the passes that carry an injected step act for automation: one per step, none after.
#[trial]
fn injected_passes_are_the_passes_that_carry_a_step() {
    let mut rig = Rig::new();
    rig.take();
    rig.send("ui.click", json!({"x": 20, "y": 20}));
    rig.fx.idle(2);
    let flags: Vec<bool> = rig.take().into_iter().map(|pass| pass.injected).collect();
    assert_eq!(flags.iter().filter(|carried| **carried).count(), 3, "move, press and release: {flags:?}");
    assert!(!flags.last().copied().unwrap_or(true), "idle passes act for no one");
}

/// A document point with no canvas to map it is refused before anything is queued; screen points need no map.
#[trial]
fn document_points_need_a_canvas() {
    let rig = Rig::new();
    let host = rig.host();
    let none = |_: usize, _: Pos2| None;
    let refused = input_method("ui.move", &json!({"x": 1, "y": 1, "coordinates": "document"}), &host, ViewportId::ROOT, &none);
    assert_eq!(refused, Some(Err(NO_DOCUMENT.to_owned())));
    assert!(host.injected_idle());
    let screen = input_method("ui.move", &json!({"x": 1, "y": 1}), &host, ViewportId::ROOT, &none);
    assert_eq!(screen, Some(Ok(())));
}

/// A drag whose end cannot be placed is refused whole: its press at a screen point is not queued either. That holds
/// for a document end without a canvas and for a control end that names no control of the window.
#[trial]
fn a_drag_with_an_end_it_cannot_place_queues_no_press() {
    let mut rig = Rig::new();
    rig.fx.settle();
    let (host, ctx) = (rig.host(), rig.fx.ctx().clone());
    let none = |_: usize, _: Pos2| None;
    let params = json!({"from": {"x": 1, "y": 1}, "to": {"x": 5, "y": 5, "coordinates": "document"}});
    assert_eq!(input_method("ui.drag", &params, &host, ViewportId::ROOT, &none), Some(Err(NO_DOCUMENT.to_owned())));
    assert!(host.injected_idle());
    assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "the refused drag queued nothing");
    let params = json!({"from": {"x": 1, "y": 1}, "to": {"control": {"name": "Save"}, "x": 4}});
    let answer = input_method("ui.drag", &params, &host, ViewportId::ROOT, &map);
    assert!(matches!(&answer, Some(Err(error)) if error.starts_with(NO_CONTROL)), "{answer:?}");
    assert!(host.injected_idle());
    assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "the drag to an unplaced control queued nothing");
}

/// The reply a waiter on `method` gets once `channel` polls `rig`'s host after its passes ran out of input.
fn answer_after_input(rig: &mut Rig, channel: &mut craft_automation::control::ControlChannel, reply: &std::sync::mpsc::Receiver<Value>) -> Value {
    let host = rig.host();
    for _ in 0..32 {
        channel.poll_input(&host);
        if let Ok(answer) = reply.try_recv() {
            return answer;
        }
        rig.fx.frame(Vec::new());
    }
    panic!("the waiter is answered");
}

/// A click at a point handed to the input whose pass has not run is withdrawn when the focus moved, and when the
/// application withdraws the input because its document or layout changed: its point now means another place. The
/// integration's preserved copy leaves the input, the rest of the click goes with it, no button stays down, and the
/// waiter fails with `TARGET_CHANGED`.
#[trial]
fn a_click_at_a_point_is_withdrawn_when_its_target_changes() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    use craft_automation::synthetic::TARGET_CHANGED;
    use craft_ui::runtime::egui::injected::move_focus_without_pass;

    let (_transport, requests) = std::sync::mpsc::channel();
    let mut channel = ControlChannel::new(requests);
    let mut rig = Rig::new();
    let (host, ctx) = (rig.host(), rig.fx.ctx().clone());
    let changes: [&dyn Fn(); 2] =
        [&|| move_focus_without_pass(&ctx, ViewportId::ROOT, egui::Id::unique("elsewhere")), &|| host.withdraw_injected(ViewportId::ROOT)];
    for change in changes {
        input_method("ui.click", &json!({"x": 30, "y": 20}), &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
        let (req, reply) = ControlRequest::new("ui.click", json!({"x": 30, "y": 20}));
        channel.settle(req, Reply::AfterInput, None, 0.0);
        let handed = hook_without_pass(&ctx, ViewportId::ROOT);
        assert!(!handed.is_empty(), "the move was handed to the input");
        change();
        rig.take();
        rig.fx.frame(handed);
        let answer = answer_after_input(&mut rig, &mut channel, &reply);
        let passes = rig.take();
        let pointer = |event: &&Event| matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. });
        assert!(!passes.iter().flat_map(|pass| &pass.events).any(|event| pointer(&event)), "the click left the input");
        assert!(passes.iter().all(|pass| !pass.primary_down), "no button stays down");
        assert!(answer["error"].as_str().is_some_and(|error| error.contains(TARGET_CHANGED)), "{answer}");
        assert!(host.injected_idle());
    }
}

/// A key handed to the input whose pass has not run stays when the focus moved or the application withdrew its input:
/// it goes to the focus current when it runs, as a user's next key does, and its waiter is answered with success.
#[trial]
fn a_key_goes_to_the_focus_current_when_it_runs() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    use craft_ui::runtime::egui::injected::move_focus_without_pass;

    let (_transport, requests) = std::sync::mpsc::channel();
    let mut channel = ControlChannel::new(requests);
    let mut rig = Rig::new();
    let (host, ctx) = (rig.host(), rig.fx.ctx().clone());
    let changes: [&dyn Fn(); 2] =
        [&|| move_focus_without_pass(&ctx, ViewportId::ROOT, egui::Id::unique("elsewhere")), &|| host.withdraw_injected(ViewportId::ROOT)];
    for change in changes {
        input_method("ui.key", &json!({"key": "A"}), &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
        let (req, reply) = ControlRequest::new("ui.key", json!({"key": "A"}));
        channel.settle(req, Reply::AfterInput, None, 0.0);
        let handed = hook_without_pass(&ctx, ViewportId::ROOT);
        assert!(!handed.is_empty(), "the press was handed to the input");
        change();
        rig.take();
        rig.fx.frame(handed);
        let answer = answer_after_input(&mut rig, &mut channel, &reply);
        let passes = rig.take();
        let keys = |pressed: bool| {
            passes
                .iter()
                .flat_map(|pass| &pass.events)
                .filter(|event| matches!(event, Event::Key { key: Key::A, pressed: p, .. } if *p == pressed))
                .count()
        };
        assert_eq!((keys(true), keys(false)), (1, 1), "the press ran once and its release came");
        assert_eq!(answer["ok"], true, "{answer}");
        assert!(passes.last().is_some_and(|pass| !pass.any_key_down), "no key stays down");
    }
}

/// An unknown field, a wrong type, an unknown name, too many clicks or a point too far out refuses the whole request
/// before any of it is queued: no half-queued press or held key is left behind. A node target takes no other point
/// field and names exactly one of `id` and `label`; `fx` and `fy` go with a node and lie inside it.
#[trial]
fn bad_input_params_are_refused_before_anything_is_queued() {
    let mut rig = Rig::new();
    rig.fx.settle();
    let (host, ctx) = (rig.host(), rig.fx.ctx().clone());
    let far = MAX_SCREEN_POINT * 2.0;
    let refused = [
        ("ui.click", json!({"x": 10, "hold": true, "nudge": 1})),
        ("ui.click", json!({"x": "10"})),
        ("ui.click", json!({"x": 10, "button": "thumb"})),
        ("ui.click", json!({"x": 10, "hold": true, "count": MAX_CLICKS + 1})),
        ("ui.click", json!({"x": far, "hold": true})),
        ("ui.move", json!({"x": 10, "y": 10, "nudge": 1})),
        ("ui.move", json!({"x": 10, "y": 10, "rest": "long"})),
        ("ui.move", json!({"x": 10, "y": 10, "coordinates": "page"})),
        ("ui.move", json!({"x": 10, "y": -far})),
        ("ui.drag", json!({"from": {"x": 10}})),
        ("ui.drag", json!({"from": {"x": 10}, "to": {"x": 20, "nudge": 1}})),
        ("ui.drag", json!({"from": {"x": 10}, "to": [20, 20]})),
        ("ui.drag", json!({"from": {"x": 10}, "to": {"x": far}})),
        ("ui.drag", json!({"from": {"x": 10}, "to": {"x": 20}, "steps": 0})),
        ("ui.drag", json!({"from": {"x": 10}, "to": {"x": 20}, "steps": MAX_DRAG_STEPS + 1})),
        ("ui.drag", json!({"from": {"x": 10}, "to": {"x": 20}, "x": 5})),
        ("ui.drag", json!({"from": {"x": 10}, "to": {"control": {"name": "Save"}, "coordinates": "document"}})),
        ("ui.key", json!({"key": "A", "hold": true, "nudge": 1})),
        ("ui.key", json!({"key": 5})),
        ("ui.key", json!({"key": "NoSuchKey", "hold": true})),
        ("ui.ime", json!({"preedit": "ab", "cursor": [1, 9]})),
        ("ui.click", json!({"x": 10, "y": 10, "label": "Save"})),
        ("ui.click", json!({"label": "Save", "fx": 1.5})),
        ("ui.click", json!({"fx": 0.5, "x": 10, "y": 10})),
        ("ui.move", json!({"label": "Save", "control": {"name": "Save"}})),
        ("ui.move", json!({"fy": 0.5, "x": 10, "y": 10})),
        ("ui.release", json!({"fx": 0.5})),
        ("ui.release", json!({"button": "left", "fy": 0.5})),
        ("ui.drop", json!({"paths": ["a.pdf"], "fx": 0.5})),
        ("ui.click", json!({"id": "twelve"})),
        ("ui.focus", json!({"id": "12", "label": "Save"})),
        ("ui.focus", json!({})),
        ("ui.drop", json!({"paths": []})),
        ("ui.drop", json!({"paths": ["a.pdf"], "alt": true})),
        ("ui.drop", json!({"hover_only": true})),
        ("ui.drag", json!({"from": {"x": 10, "y": 10}, "to": {"x": 50}, "steps": 0})),
        ("ui.drag", json!({"from": {"x": 10, "y": 10}, "to": {"x": 50, "y": 50}, "steps": MAX_DRAG_STEPS + 1})),
    ];
    for (method, params) in &refused {
        let answer = input_method(method, params, &host, ViewportId::ROOT, &map);
        assert!(matches!(answer, Some(Err(_))), "{method} {params} is refused: {answer:?}");
        assert!(host.injected_idle(), "{method} {params} left nothing waiting");
        assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "{method} {params} queued nothing");
    }
    // This window keeps no access tree, so a node request is refused there whatever it says; its parameters alone
    // refuse the other node rows, and the secondary button, a node's context menu, is allowed. An `id` that is no
    // number is an automation key: its parameters are valid, and it is refused because no node has that key.
    let names_a_key = |params: &Value| params.get("id").and_then(Value::as_str).is_some_and(|id| id.parse::<u64>().is_err());
    let node_rows = refused
        .iter()
        .filter(|(_, params)| (params.get("id").is_some() || params.get("label").is_some() || params == &json!({})) && !names_a_key(params));
    for (method, params) in node_rows {
        let by_params = if *method == "ui.focus" { Focus::from_params(params).is_err() } else { Click::from_params(params).is_err() };
        assert!(by_params, "{method} {params} is refused by its parameters");
    }
    assert!(Click::from_params(&json!({"label": "Save", "button": "secondary"})).is_ok());
    assert!(Click::from_params(&json!({"id": "twelve"})).is_ok(), "a key is a valid target; the missing node refuses it");
    // A node clicked with a repeat, a hold, modifiers, the middle button or a fraction is a pointer press at the
    // node's place: valid parameters, and refused here only because this window keeps no tree to place it on.
    for params in [
        json!({"label": "Save", "count": 2}),
        json!({"label": "Save", "hold": true}),
        json!({"label": "Save", "shift": true}),
        json!({"label": "Save", "button": "middle"}),
        json!({"id": "12", "button": "middle"}),
        json!({"id": "12", "fx": 0.25}),
    ] {
        let click = Click::from_params(&params);
        assert!(matches!(&click, Ok(Click { target: ClickTarget::At(At::Node { .. }), .. })), "{params} is a press at the node: {click:?}");
        let answer = input_method("ui.click", &params, &host, ViewportId::ROOT, &map);
        assert!(matches!(answer, Some(Err(_))), "{params} has no tree to be placed on: {answer:?}");
        assert!(host.injected_idle() && hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "{params} queued nothing");
    }
}

/// A file hover held with `hover_only` is seen on every later pass of the window, a pass run again in one frame too,
/// until it ends: a release with nothing named or of the files ends it with no drop, and a drop drops the files once.
/// A drop without `paths` is refused, and a drop of the held hover with nothing held queues nothing.
#[trial]
fn a_hovered_file_drag_stays_until_its_drop_or_release() {
    use craft_ui::runtime::windows::Released;
    use std::path::PathBuf;

    // Per pass: the paths it saw hovered and how many files it saw dropped.
    type HoverAndDrops = (Vec<PathBuf>, usize);
    let passes: Rc<RefCell<Vec<HoverAndDrops>>> = Rc::default();
    let rerun = Rc::new(Cell::new(false));
    let (seen, again) = (passes.clone(), rerun.clone());
    let mut fx = Fixture::new(move |ui| {
        if again.replace(false) {
            ui.ctx().request_discard("the trial runs this pass again");
        }
        let pass = ui.input(|i| (i.raw.hovered_files.iter().filter_map(|file| file.path.clone()).collect(), i.raw.dropped_files.len()));
        seen.borrow_mut().push(pass);
    });
    let (host, ctx) = (WindowHost::of(fx.ctx()), fx.ctx().clone());
    fx.settle();
    let files = vec![PathBuf::from("clip.mov"), PathBuf::from("still.png")];
    let send = |fx: &mut Fixture, method: &str, params: Value| {
        input_method(method, &params, &host, ViewportId::ROOT, &map).expect("an input method").expect("valid params");
        fx.run_injected();
    };
    let take = || std::mem::take(&mut *passes.borrow_mut());

    send(&mut fx, "ui.drop", json!({"paths": ["clip.mov", "still.png"], "hover_only": true}));
    take();
    fx.idle(1);
    rerun.set(true);
    fx.frame(Vec::new());
    assert_eq!(fx.passes(), 2, "egui ran the pass again");
    fx.idle(1);
    let held = take();
    assert!(held.len() >= 4, "pass n, a pass run again and pass n + 2: {held:?}");
    assert!(held.iter().all(|(hovered, dropped)| *hovered == files && *dropped == 0), "every pass sees the hover, none a drop: {held:?}");
    assert_eq!(host.injected_files(ViewportId::ROOT), files);

    let missing = input_method("ui.drop", &json!({"hover_only": true}), &host, ViewportId::ROOT, &map);
    assert!(matches!(missing, Some(Err(_))), "a drop without paths is refused: {missing:?}");
    assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "the refusal queued nothing");
    assert_eq!(host.injected_files(ViewportId::ROOT), files, "the refusal left the hover held");

    send(&mut fx, "ui.release", json!({}));
    fx.idle(2);
    let released = take();
    assert!(released.iter().all(|(hovered, dropped)| hovered.is_empty() && *dropped == 0), "a release ends the hover with no drop: {released:?}");
    assert!(host.injected_files(ViewportId::ROOT).is_empty());

    send(&mut fx, "ui.drop", json!({"paths": ["clip.mov", "still.png"], "hover_only": true}));
    host.inject_release(ViewportId::ROOT, None, Released::Files);
    fx.run_injected().idle(2);
    let let_go = take();
    assert!(let_go.last().is_some_and(|(hovered, _)| hovered.is_empty()), "releasing the files ends the hover: {let_go:?}");
    assert!(let_go.iter().all(|(_, dropped)| *dropped == 0), "with no drop: {let_go:?}");
    assert!(host.injected_files(ViewportId::ROOT).is_empty());

    send(&mut fx, "ui.drop", json!({"paths": ["clip.mov", "still.png"], "hover_only": true}));
    send(&mut fx, "ui.drop", json!({"paths": ["clip.mov", "still.png"]}));
    fx.idle(2);
    let dropped = take();
    let drops: Vec<usize> = dropped.iter().map(|(_, dropped)| *dropped).filter(|dropped| *dropped > 0).collect();
    assert_eq!(drops, vec![files.len()], "the files are dropped once: {dropped:?}");
    assert!(dropped.last().is_some_and(|(hovered, _)| hovered.is_empty()), "and hover no more: {dropped:?}");
    assert!(host.injected_files(ViewportId::ROOT).is_empty());

    host.inject_files(ViewportId::ROOT, None, Vec::new(), true);
    assert!(host.injected_idle() && hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "with nothing held there is nothing to drop");
}

/// A key whose press moves the focus (Tab from one field to the next) still has its release carried out: the release
/// is not cancelled as input whose focus changed, no key stays down, and the waiter is answered as processed. The
/// framework takes the Tab press it acts on out of egui's input, so egui's fields never read it.
#[trial]
fn a_key_release_is_carried_out_after_its_press_moves_focus() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};

    let passes: Rc<RefCell<Vec<Seen>>> = Rc::default();
    let rects = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let (seen, shown) = (passes.clone(), rects.clone());
    let (first, second) = (Rc::new(RefCell::new(String::new())), Rc::new(RefCell::new(String::new())));
    let fx = Fixture::new(move |ui| {
        let a = TextField::new("First", Bind::bound(&mut *first.borrow_mut())).show(ui).response.rect;
        let b = TextField::new("Second", Bind::bound(&mut *second.borrow_mut())).show(ui).response.rect;
        shown.set([a, b]);
        seen.borrow_mut().push(ui.input(|i| Seen { any_key_down: !i.keys_down.is_empty(), events: i.events.clone(), ..Seen::default() }));
    });
    let mut rig = Rig { fx, passes };
    rig.fx.settle();
    let at = rects.get()[0].center();
    rig.send("ui.click", json!({"x": at.x, "y": at.y}));
    let before = rig.fx.focused();
    assert!(before.is_some(), "the click focused the first field");

    let (_transport, requests) = std::sync::mpsc::channel();
    let mut channel = ControlChannel::new(requests);
    let host = rig.host();
    rig.take();
    input_method("ui.key", &json!({"key": "Tab"}), &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    let (req, reply) = ControlRequest::new("ui.key", json!({"key": "Tab"}));
    channel.settle(req, Reply::AfterInput, None, 0.0);
    let mut answer = None;
    for _ in 0..32 {
        rig.fx.frame(Vec::new());
        channel.poll_input(&host);
        answer = reply.try_recv().ok();
        if answer.is_some() {
            break;
        }
    }
    rig.fx.frame(Vec::new());

    let answer = answer.expect("the waiter is answered");
    assert_eq!(answer["ok"], true, "processed, not cancelled: {answer}");
    assert!(rig.fx.focused().is_some() && rig.fx.focused() != before, "the press moved the focus");
    let passes = rig.take();
    let tab = |event: &Event| matches!(event, Event::Key { key: Key::Tab, pressed: true, .. });
    assert!(!passes.iter().any(|pass| pass.events.iter().any(tab)), "the Tab press the framework took reaches no field in egui");
    assert!(passes.last().is_some_and(|pass| !pass.any_key_down), "no key stays down");
}

/// `ui.ime` queues behind the input before it: typed text, then the composition with its converted segment, then
/// its commit reach the focused field in that order, one step each, and the field ends with the typed and the
/// committed text. A request with both `preedit` and `commit` is refused and queues nothing.
#[trial]
fn ui_ime_reaches_a_focused_text_field_as_a_preedit_then_a_commit_in_order() {
    let (mut rig, text, rect) = Rig::with_field();
    rig.fx.settle();
    let at = rect.get().center();
    rig.send("ui.click", json!({"x": at.x, "y": at.y}));
    assert!(rig.fx.focused().is_some(), "the click focused the field");

    let (host, ctx) = (rig.host(), rig.fx.ctx().clone());
    let queued = [("ui.type", json!({"text": "ab"})), ("ui.ime", json!({"preedit": "kzk", "cursor": [1, 2]})), ("ui.ime", json!({"commit": "漢"}))];
    for (method, params) in queued {
        input_method(method, &params, &host, ViewportId::ROOT, &map).expect("an input method").expect("valid params");
    }
    // Each step is handed to the input, then its own pass runs with it; the next hook hands the next step.
    let (mut steps, mut composing_shown) = (Vec::new(), false);
    for _ in 0..8 {
        let handed = hook_without_pass(&ctx, ViewportId::ROOT);
        if handed.is_empty() {
            break;
        }
        steps.push(handed.iter().filter(|event| matches!(event, Event::Text(_) | Event::Ime(_))).cloned().collect::<Vec<_>>());
        rig.fx.frame(handed);
        composing_shown |= rig.fx.texts().iter().any(|run| run.text.contains("abkzk"));
    }
    let expected = [
        vec![Event::Text("ab".to_owned())],
        vec![Event::Ime(ImeEvent::Preedit { text: "kzk".to_owned(), active_range_chars: Some(1..2) })],
        vec![Event::Ime(ImeEvent::Commit("漢".to_owned()))],
    ];
    assert_eq!(steps, expected, "one step each, in the order queued, the cursor as the converted segment");
    rig.fx.settle();
    assert!(composing_shown, "the field showed the composition after the typed text");
    assert_eq!(*text.borrow(), "ab漢", "the commit replaced the composition");
    assert!(host.injected_idle());

    let both = input_method("ui.ime", &json!({"preedit": "a", "commit": "b"}), &host, ViewportId::ROOT, &map);
    assert!(matches!(both, Some(Err(_))), "{both:?}");
    assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "the refused request queued nothing");
}

/// A NaN or infinite point of a request is an error at the request, in either coordinate space, not a panic in the pass.
#[trial]
fn a_point_that_is_not_finite_is_refused() {
    let no_controls = &|_: &_| Err(NO_TREE.to_owned());
    let no_nodes = &|_: &_| Err(NO_TREE.to_owned());
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for at in [At::Screen(pos2(bad, 1.0)), At::Screen(pos2(1.0, bad)), At::Document(pos2(bad, 1.0), 0)] {
            assert_eq!(at.resolve_with_nodes(&|_, p| Some(p), no_controls, no_nodes), Err(NOT_FINITE.to_owned()), "{at:?}");
        }
    }
    assert_eq!(At::Screen(pos2(3.0, 4.0)).resolve_with_nodes(&|_, _| None, no_controls, no_nodes), Ok(pos2(3.0, 4.0)));
}

/// The deprecated two-map `resolve` places screen, document and control points as before; a node point, which it
/// has no nodes for, is the error `NO_NODES`.
#[trial]
#[allow(deprecated)]
fn the_deprecated_resolve_places_points_as_before_and_refuses_a_node() {
    let control = Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(30.0, 40.0));
    let controls = &|_: &_| Ok(control);
    let no_controls = &|_: &_| Err(NO_TREE.to_owned());
    let page_one = |page: usize, p: Pos2| (page == 1).then(|| p + egui::vec2(100.0, 0.0));
    assert_eq!(At::Screen(pos2(3.0, 4.0)).resolve(&|_, _| None, no_controls), Ok(pos2(3.0, 4.0)));
    assert_eq!(At::Screen(pos2(f32::NAN, 4.0)).resolve(&|_, _| None, no_controls), Err(NOT_FINITE.to_owned()));
    assert_eq!(At::Document(pos2(3.0, 4.0), 1).resolve(&page_one, no_controls), Ok(pos2(103.0, 4.0)));
    assert_eq!(At::Document(pos2(3.0, 4.0), 0).resolve(&page_one, no_controls), Err(NO_DOCUMENT.to_owned()));
    assert_eq!(At::Document(pos2(1e30, 4.0), 0).resolve(&|_, p| Some(p), no_controls), Err(OFF_SCREEN.to_owned()));
    let Ok(Click { target: ClickTarget::At(at @ At::Control { .. }), .. }) =
        Click::from_params(&json!({"control": {"name": "OK"}, "button": "middle"}))
    else {
        panic!("a control press is a point at the control");
    };
    assert_eq!(at.resolve(&|_, _| None, controls), Ok(control.center()));
    assert_eq!(at.resolve(&|_, _| None, no_controls), Err(NO_TREE.to_owned()));
    let Ok(Click { target: ClickTarget::At(node @ At::Node { .. }), .. }) = Click::from_params(&json!({"label": "Save", "button": "middle"})) else {
        panic!("a node press is a point at the node");
    };
    assert_eq!(node.resolve(&|_, p| Some(p), controls), Err(NO_NODES.to_owned()));
    assert_eq!(node.resolve_with_nodes(&|_, p| Some(p), controls, &|_| Ok(control)), Ok(control.center()));
}

/// `ui.wheel` in lines queues whole notches in the line unit, clamped; without `unit` the turn is in points; an
/// unknown unit is refused.
#[trial]
fn a_wheel_in_lines_turns_by_notches() {
    fn turn(rig: &mut Rig, params: Value) -> (egui::MouseWheelUnit, egui::Vec2) {
        rig.send("ui.wheel", params);
        rig.take()
            .into_iter()
            .flat_map(|pass| pass.events)
            .find_map(|event| match event {
                Event::MouseWheel { unit, delta, .. } => Some((unit, delta)),
                _ => None,
            })
            .expect("a pass saw the turn")
    }
    let mut rig = Rig::new();
    assert_eq!(turn(&mut rig, json!({"x": 30, "y": 20, "dy": 2.4, "unit": "lines"})), (egui::MouseWheelUnit::Line, egui::vec2(0.0, 2.0)));
    assert_eq!(turn(&mut rig, json!({"dy": 500, "unit": "lines"})).1, egui::vec2(0.0, 100.0), "notches are clamped");
    assert_eq!(turn(&mut rig, json!({"dy": 2.4})), (egui::MouseWheelUnit::Point, egui::vec2(0.0, 2.4)));
    let refused = input_method("ui.wheel", &json!({"dy": 1, "unit": "pages"}), &rig.host(), ViewportId::ROOT, &map);
    assert!(matches!(refused, Some(Err(_))), "{refused:?}");
    assert!(rig.host().injected_idle(), "the refused turn queued nothing");
}

/// `ui.move` requires both `x` and `y`: omitting either coordinate refuses the request before anything is queued
/// instead of silently moving to 0 on the missing axis.
#[trial]
fn ui_move_refuses_a_missing_coordinate() {
    let mut rig = Rig::new();
    rig.fx.settle();
    let (host, ctx) = (rig.host(), rig.fx.ctx().clone());
    for params in [json!({"x": 1}), json!({"y": 1}), json!({})] {
        let answer = input_method("ui.move", &params, &host, ViewportId::ROOT, &map);
        assert!(matches!(answer, Some(Err(_))), "ui.move {params} is refused: {answer:?}");
        assert!(host.injected_idle(), "ui.move {params} left nothing waiting");
        assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "ui.move {params} queued nothing");
    }
}

/// A rig whose UI refuses every pressed key named in `refused`, reporting it to `channel` as the running pass's
/// refusal, polls the channel's input waiters at the end of each pass as an application does, and records which
/// request each pass carried.
fn refusing_rig(channel: &Rc<RefCell<craft_automation::control::ControlChannel>>, refused: &'static [Key]) -> (Rig, Rc<RefCell<Vec<Option<u64>>>>) {
    let running = Rc::new(RefCell::new(Vec::new()));
    let (seen, channel) = (running.clone(), channel.clone());
    let fx = Fixture::new(move |ui| {
        let host = WindowHost::of(ui.ctx());
        seen.borrow_mut().push(host.injected_running_request());
        let pressed: Vec<Key> =
            ui.input(|i| i.events.iter().filter_map(|e| if let Event::Key { key, pressed: true, .. } = e { Some(*key) } else { None }).collect());
        for key in pressed.into_iter().filter(|key| refused.contains(key)) {
            let request = host.injected_running_request().expect("a pressed key comes from injected input");
            channel.borrow_mut().input_refused(request, &format!("{key:?} is not available"));
        }
        channel.borrow_mut().poll_input(&host);
    });
    (Rig { fx, passes: Rc::default() }, running)
}

/// Queues `ui.key` for `key` in the main window and parks its reply on the request's own number.
fn queue_key(rig: &Rig, channel: &Rc<RefCell<craft_automation::control::ControlChannel>>, key: &str) -> std::sync::mpsc::Receiver<Value> {
    queue_key_in(rig, channel, key, ViewportId::ROOT)
}

/// [`queue_key`] for the window `viewport`.
fn queue_key_in(
    rig: &Rig,
    channel: &Rc<RefCell<craft_automation::control::ControlChannel>>,
    key: &str,
    viewport: ViewportId,
) -> std::sync::mpsc::Receiver<Value> {
    use craft_automation::control::{ControlRequest, Reply};
    let host = rig.host();
    input_method("ui.key", &json!({"key": key}), &host, viewport, &map).expect("a method").expect("valid");
    let (req, reply) = ControlRequest::new("ui.key", json!({"key": key}));
    channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
    reply
}

/// Queues `ui.key` holding `key` down (one step, no release) in the main window and parks its reply on the request's
/// own number.
fn queue_held_key(rig: &Rig, channel: &Rc<RefCell<craft_automation::control::ControlChannel>>, key: &str) -> std::sync::mpsc::Receiver<Value> {
    use craft_automation::control::{ControlRequest, Reply};
    let host = rig.host();
    let params = json!({"key": key, "hold": true});
    input_method("ui.key", &params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    let (req, reply) = ControlRequest::new("ui.key", params);
    channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
    reply
}

/// Two input requests in flight: each reply carries only the refusals its own input caused, and input that caused
/// none still replies `ok`.
#[trial]
fn each_input_reply_carries_only_its_own_requests_refusals() {
    use craft_automation::control::ControlChannel;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, _) = refusing_rig(&channel, &[Key::B, Key::C]);
    rig.fx.settle();
    let a = queue_key(&rig, &channel, "A");
    let b = queue_key(&rig, &channel, "B");
    let c = queue_key(&rig, &channel, "C");
    let host = rig.host();
    for _ in 0..32 {
        rig.fx.frame(Vec::new());
        if host.injected_idle() {
            break;
        }
    }
    // The pass after the input settled answers its waiters.
    rig.fx.frame(Vec::new());
    assert_eq!(a.try_recv().expect("A is answered"), json!({"ok": true, "result": null}));
    assert_eq!(b.try_recv().expect("B is answered"), json!({"ok": false, "error": "B is not available", "errors": ["B is not available"]}));
    assert_eq!(c.try_recv().expect("C is answered"), json!({"ok": false, "error": "C is not available", "errors": ["C is not available"]}));
}

/// A key the one-press rule holds back behind a real press of the same frame runs in the next frame, and its reply
/// waits for it: the refusal it causes there reaches its own reply.
#[trial]
fn a_key_held_behind_a_real_press_replies_with_its_own_refusal() {
    use craft_automation::control::ControlChannel;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, _) = refusing_rig(&channel, &[Key::B]);
    rig.fx.settle();
    let b = queue_held_key(&rig, &channel, "B");
    let at = pos2(20.0, 20.0);
    let press = Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    rig.fx.frame(vec![Event::PointerMoved(at), press]);
    assert!(b.try_recv().is_err(), "B's key waits behind the press, so its reply waits too");
    let release = Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE };
    rig.fx.frame(vec![release]);
    let host = rig.host();
    for _ in 0..32 {
        if host.injected_idle() {
            break;
        }
        rig.fx.frame(Vec::new());
    }
    rig.fx.frame(Vec::new());
    assert_eq!(b.try_recv().expect("B is answered"), json!({"ok": false, "error": "B is not available", "errors": ["B is not available"]}));
}

/// Input cancelled after a request's input ran keeps that request's own reply; the request whose input was still
/// queued or running is cancelled.
#[trial]
fn cancelled_input_keeps_the_replies_of_requests_that_already_ran() {
    use craft_automation::control::ControlChannel;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, running) = refusing_rig(&channel, &[Key::A]);
    rig.fx.settle();
    let a = queue_key(&rig, &channel, "A");
    let b = queue_key(&rig, &channel, "B");
    let host = rig.host();
    let b_number = host.injected_last_request();
    for _ in 0..32 {
        rig.fx.frame(Vec::new());
        if running.borrow().last().copied().flatten() == Some(b_number) {
            break;
        }
    }
    assert_eq!(running.borrow().last().copied().flatten(), Some(b_number), "B's input is running");
    assert!(a.try_recv().is_err() && b.try_recv().is_err(), "nothing is answered while input remains");
    assert!(channel.borrow_mut().cancel_input(&host, "the test cancelled it"));
    assert_eq!(a.try_recv().expect("A is answered"), json!({"ok": false, "error": "A is not available", "errors": ["A is not available"]}));
    assert_eq!(b.try_recv().expect("B is answered"), json!({"ok": false, "error": "input cancelled: the test cancelled it"}));
}

/// Past `MAX_INPUT_REFUSALS` a reply keeps the first refusals and says it is truncated; a refusal for a request no
/// reply waits on goes to no one.
#[trial]
fn a_reply_with_too_many_refusals_is_truncated_and_idle_passes_report_nothing() {
    use craft_automation::control::{ControlChannel, MAX_INPUT_REFUSALS};
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let flood = channel.clone();
    let mut rig = Rig {
        fx: Fixture::new(move |ui| {
            let host = WindowHost::of(ui.ctx());
            if let Some(request) = host.injected_running_request() {
                for i in 0..MAX_INPUT_REFUSALS + 3 {
                    flood.borrow_mut().input_refused(request, &format!("refusal {i}"));
                }
            }
            flood.borrow_mut().poll_input(&host);
        }),
        passes: Rc::default(),
    };
    rig.fx.settle();
    let reply = queue_key(&rig, &channel, "A");
    let host = rig.host();
    assert!(!channel.borrow_mut().input_refused(host.injected_last_request() + 1, "unknown"), "no reply waits on that request");
    for _ in 0..32 {
        rig.fx.frame(Vec::new());
        if host.injected_idle() {
            break;
        }
    }
    rig.fx.frame(Vec::new());
    let answer = reply.try_recv().expect("answered");
    assert_eq!(answer["truncated"], true, "{answer}");
    let first: Vec<Value> = (0..MAX_INPUT_REFUSALS).map(|i| json!(format!("refusal {i}"))).collect();
    assert_eq!(answer["errors"], Value::Array(first), "the first refusals are kept, in order");
    assert_eq!(answer["error"], "refusal 0");
}

/// A window the rig never runs a pass of: input queued there stays queued.
fn idle_window() -> ViewportId {
    ViewportId::from_hash_of("a window with no passes")
}

/// Request numbers count across windows, but each window runs its own queue: input still queued in
/// one window has not run because a later request ran in another, so a cancel cancels it.
#[trial]
fn input_queued_in_another_window_is_not_taken_for_run() {
    use craft_automation::control::ControlChannel;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, _) = refusing_rig(&channel, &[Key::B]);
    rig.fx.settle();
    let elsewhere = queue_key_in(&rig, &channel, "A", idle_window());
    let main = queue_key(&rig, &channel, "B");
    let host = rig.host();
    for _ in 0..32 {
        rig.fx.frame(Vec::new());
        if !host.injected_request_queued(host.injected_last_request()) {
            break;
        }
    }
    rig.fx.frame(Vec::new());
    assert!(main.try_recv().is_err() && elsewhere.try_recv().is_err(), "the other window's input keeps both waiting");
    assert!(channel.borrow_mut().cancel_input(&host, "the test cancelled it"));
    assert_eq!(elsewhere.try_recv().expect("A is answered"), json!({"ok": false, "error": "input cancelled: the test cancelled it"}));
    assert_eq!(main.try_recv().expect("B is answered"), json!({"ok": false, "error": "B is not available", "errors": ["B is not available"]}));
}

/// Withdrawing one window's input cancels the requests it dropped (input aimed at a point, which a
/// target change makes stale); a request queued in another window keeps waiting, and is answered
/// once its own input has run.
#[trial]
fn a_withdrawal_keeps_the_waiters_of_input_it_did_not_drop() {
    use craft_automation::control::ControlChannel;
    use craft_automation::synthetic::TARGET_CHANGED;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, _) = refusing_rig(&channel, &[]);
    rig.fx.settle();
    let host = rig.host();
    let click = json!({"x": 20, "y": 20});
    input_method("ui.click", &click, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    let (req, dropped) = craft_automation::control::ControlRequest::new("ui.click", click);
    channel.borrow_mut().settle(req, craft_automation::control::Reply::after_input_request(host.injected_last_request()), None, 0.0);
    let elsewhere = queue_key_in(&rig, &channel, "B", idle_window());
    host.withdraw_injected(ViewportId::ROOT);
    rig.fx.frame(Vec::new());
    let answer = dropped.try_recv().expect("the withdrawn request is answered");
    assert!(answer["error"].as_str().is_some_and(|error| error.contains(TARGET_CHANGED)), "{answer}");
    assert!(elsewhere.try_recv().is_err(), "the other window's request still waits on its input");
    assert!(host.injected_request_queued(host.injected_last_request()), "its input is still queued");
}

/// A key still held behind a real press has not run: a cancel before the frame that delivers it cancels its reply.
#[trial]
fn a_key_held_behind_a_real_press_is_cancelled_before_it_runs() {
    use craft_automation::control::ControlChannel;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, _) = refusing_rig(&channel, &[]);
    rig.fx.settle();
    let b = queue_held_key(&rig, &channel, "B");
    let at = pos2(20.0, 20.0);
    let press = Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    rig.fx.frame(vec![Event::PointerMoved(at), press]);
    assert!(b.try_recv().is_err(), "B's key waits behind the press");
    assert!(channel.borrow_mut().cancel_input(&rig.host(), "the test cancelled it"));
    assert_eq!(b.try_recv().expect("B is answered"), json!({"ok": false, "error": "input cancelled: the test cancelled it"}));
}

/// A withdrawal carried out in the pass that runs a request's last step drops only the stale requests: the one that
/// ran keeps its own reply.
#[trial]
fn a_request_that_runs_in_the_withdrawal_s_pass_keeps_its_reply() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    use craft_automation::synthetic::TARGET_CHANGED;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, _) = refusing_rig(&channel, &[Key::A]);
    rig.fx.settle();
    let host = rig.host();
    let a = queue_held_key(&rig, &channel, "A");
    let click = json!({"x": 20, "y": 20});
    input_method("ui.click", &click, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    let (req, dropped) = ControlRequest::new("ui.click", click);
    channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
    host.withdraw_injected(ViewportId::ROOT);
    rig.fx.frame(Vec::new());
    assert_eq!(a.try_recv().expect("A is answered"), json!({"ok": false, "error": "A is not available", "errors": ["A is not available"]}));
    let answer = dropped.try_recv().expect("the click is answered");
    assert!(answer["error"].as_str().is_some_and(|error| error.contains(TARGET_CHANGED)), "{answer}");
}

/// A move whose rest ends in the pass of a withdrawal has run, though that pass carries no step of it: only the request
/// the withdrawal dropped is cancelled.
#[trial]
fn a_rest_that_ends_in_the_withdrawal_s_pass_keeps_its_reply() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    use craft_automation::synthetic::TARGET_CHANGED;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, _) = refusing_rig(&channel, &[]);
    rig.fx.settle();
    let host = rig.host();
    let queue = |method: &str, params: Value| {
        input_method(method, &params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
        let (req, reply) = ControlRequest::new(method, params);
        channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
        reply
    };
    let rested = queue("ui.move", json!({"x": 50, "y": 50, "rest": 0.5}));
    let dropped = queue("ui.click", json!({"x": 20, "y": 20}));
    rig.fx.frame(Vec::new());
    assert!(rested.try_recv().is_err(), "the reply waits for the rest");
    rig.fx.advance(1.0);
    host.withdraw_injected(ViewportId::ROOT);
    rig.fx.frame(Vec::new());
    assert_eq!(rested.try_recv().expect("the move is answered"), json!({"ok": true, "result": null}));
    let answer = dropped.try_recv().expect("the click is answered");
    assert!(answer["error"].as_str().is_some_and(|error| error.contains(TARGET_CHANGED)), "{answer}");
}

/// A focus loss cancels the move whose rest it cuts short, with or without another request queued behind it; a rest that
/// had passed by then keeps its reply.
#[trial]
fn a_rest_cut_short_by_a_focus_loss_is_cancelled() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    for (passed, behind) in [(false, false), (false, true), (true, false), (true, true)] {
        let (_transport, requests) = std::sync::mpsc::channel();
        let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
        let (mut rig, _) = refusing_rig(&channel, &[]);
        rig.fx.settle();
        let host = rig.host();
        let params = json!({"x": 50, "y": 50, "rest": 0.5});
        input_method("ui.move", &params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
        let (req, rested) = ControlRequest::new("ui.move", params);
        channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
        let dropped = behind.then(|| queue_key(&rig, &channel, "A"));
        rig.fx.frame(Vec::new());
        assert!(rested.try_recv().is_err(), "the reply waits for the rest");
        if passed {
            rig.fx.advance(1.0);
        }
        rig.fx.frame(vec![Event::WindowFocused(false)]);
        assert_eq!(rested.try_recv().expect("the move is answered")["ok"], passed, "the rest passed: {passed}, a key behind it: {behind}");
        if let Some(dropped) = dropped {
            assert_eq!(dropped.try_recv().expect("the key is answered")["ok"], false);
        }
    }
}

/// A key still held behind a real press when the window loses the focus is cancelled and never arrives, with or without
/// another request queued behind it: the next request's reply does not carry its refusal.
#[trial]
fn a_key_held_at_a_focus_loss_is_cancelled_and_never_arrives() {
    use craft_automation::control::ControlChannel;
    for behind in [false, true] {
        let (_transport, requests) = std::sync::mpsc::channel();
        let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
        let (mut rig, _) = refusing_rig(&channel, &[Key::B]);
        rig.fx.settle();
        let held = queue_held_key(&rig, &channel, "B");
        let queued = behind.then(|| queue_key(&rig, &channel, "A"));
        let at = pos2(20.0, 20.0);
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        // One press arrives in each frame, so the key behind the second is still held after the next frame.
        rig.fx.frame(vec![Event::PointerMoved(at), button(true), button(false), button(true)]);
        assert!(held.try_recv().is_err(), "B's key waits behind the presses");
        rig.fx.frame(vec![Event::WindowFocused(false)]);
        let answer = held.try_recv().expect("B is answered");
        assert!(answer["error"].as_str().is_some_and(|error| error.contains("input cancelled")), "a key behind it: {behind}: {answer}");
        if let Some(queued) = queued {
            assert_eq!(queued.try_recv().expect("A is answered")["ok"], false);
        }
        let next = queue_key(&rig, &channel, "C");
        rig.fx.idle(4);
        assert_eq!(next.try_recv().expect("C is answered"), json!({"ok": true, "result": null}), "a key behind B: {behind}");
    }
}

/// A request that started and lost its remaining steps to a focus loss has not run: it is cancelled.
#[trial]
fn a_request_that_lost_its_remaining_steps_is_cancelled() {
    use craft_automation::control::ControlChannel;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (mut rig, running) = refusing_rig(&channel, &[]);
    rig.fx.settle();
    let a = queue_key(&rig, &channel, "A");
    let host = rig.host();
    let number = host.injected_last_request();
    for _ in 0..32 {
        rig.fx.frame(Vec::new());
        if running.borrow().last().copied().flatten() == Some(number) {
            break;
        }
    }
    assert!(host.injected_request_queued(number), "the key's release is still queued");
    rig.fx.frame(vec![Event::WindowFocused(false)]);
    let answer = a.try_recv().expect("A is answered");
    assert!(answer["error"].as_str().is_some_and(|error| error.contains("input cancelled")), "{answer}");
}

/// Each queued input keeps its result until delivery, and a cancelled input never reports success.
#[trial]
fn input_results_wait_for_delivery_and_are_discarded_on_cancel() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};

    let (_transport, requests) = std::sync::mpsc::channel();
    let mut channel = ControlChannel::new(requests);
    let (click, clicked) = ControlRequest::new("ui.click", json!({}));
    let (key, keyed) = ControlRequest::new("ui.key", json!({}));
    let point = json!({"x": 12.5, "y": 24.0});
    channel.settle(click, Reply::AfterInputWith(point.clone()), None, 0.0);
    channel.settle(key, Reply::AfterInput, None, 0.0);
    assert!(clicked.try_recv().is_err() && keyed.try_recv().is_err());
    channel.input_processed();
    assert_eq!(clicked.try_recv().expect("the click was delivered"), json!({"ok": true, "result": point}));
    assert_eq!(keyed.try_recv().expect("the key was delivered"), json!({"ok": true, "result": null}));
    let (pending, reply) = ControlRequest::new("ui.move", json!({}));
    channel.settle(pending, Reply::AfterInputWith(point), None, 0.0);
    channel.input_cancelled("target changed");
    let cancelled = reply.try_recv().expect("the move was cancelled");
    assert_eq!(cancelled["ok"], false);
    assert!(cancelled.get("result").is_none());
    assert!(cancelled["error"].as_str().is_some_and(|error| error.contains("target changed")));
}

/// A cancelled key held behind a real press never arrives, while the user's own equal key held with it does.
#[trial]
fn a_cancelled_key_held_behind_a_press_never_arrives() {
    use craft_automation::control::ControlChannel;
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let pressed: Rc<RefCell<Vec<Key>>> = Rc::default();
    let log = pressed.clone();
    let fx = Fixture::new(move |ui| {
        ui.input(|i| {
            log.borrow_mut().extend(i.events.iter().filter_map(|e| if let Event::Key { key, pressed: true, .. } = e { Some(*key) } else { None }))
        });
    });
    let mut rig = Rig { fx, passes: Rc::default() };
    for own in [false, true] {
        rig.fx.settle();
        pressed.borrow_mut().clear();
        let b = queue_held_key(&rig, &channel, "B");
        let at = pos2(20.0, 20.0);
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let key = |pressed| Event::Key { key: Key::B, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let mut events = vec![Event::PointerMoved(at), button(true)];
        events.extend(own.then(|| key(true)));
        rig.fx.frame(events);
        assert!(channel.borrow_mut().cancel_input(&rig.host(), "the test cancelled it"));
        assert_eq!(b.try_recv().expect("B is answered")["ok"], false);
        rig.fx.frame(vec![button(false)]);
        rig.fx.idle(3);
        assert_eq!(pressed.borrow().iter().filter(|key| **key == Key::B).count(), usize::from(own), "only the user's key arrives (own: {own})");
        rig.fx.frame(vec![key(false)]);
    }
}

/// The release that ends a drag over a target has not run until the drop is delivered: a cancel between the two cancels
/// its reply.
#[trial]
fn a_drag_cancelled_before_its_drop_is_not_answered_as_run() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    use craft_ui::runtime::drag::{self, DragPreview, DropZone};

    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    let (polling, dropped, pending) = (channel.clone(), Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
    let (taken, awaits) = (dropped.clone(), pending.clone());
    let mut fx = Fixture::new(move |ui| {
        let tile = ui.interact(TILE, ui.scope_id().with("tile"), egui::Sense::drag());
        if tile.drag_started() {
            let env = craft_ui::runtime::env::Env::of(ui);
            drag::start(ui.ctx(), tile.id, &env.view(), std::sync::Arc::new(Tile(7)), Vec::new(), DragPreview::None);
        }
        if let Some(tile) = drag::zone_target(ui, ui.scope_id().with("slot"), DropZone::new(ui.layer_id(), SLOT), &TakesTiles) {
            taken.set(Some(tile));
        }
        let host = WindowHost::of(ui.ctx());
        polling.borrow_mut().poll_input(&host);
        awaits.set(host.drop_pending());
    });
    fx.idle(2);
    let host = WindowHost::of(fx.ctx());
    let send = |method: &str, params: &Value| input_method(method, params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
    let (from, to) = (TILE.center(), SLOT.center());
    send("ui.click", &json!({"x": from.x, "y": from.y, "hold": true}));
    send("ui.move", &json!({"x": from.lerp(to, 0.5).x, "y": from.lerp(to, 0.5).y}));
    send("ui.move", &json!({"x": to.x, "y": to.y}));
    let params = json!({"x": to.x, "y": to.y});
    send("ui.release", &params);
    let (req, reply) = ControlRequest::new("ui.release", params);
    channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
    for _ in 0..32 {
        fx.frame(Vec::new());
        if pending.get() {
            break;
        }
    }
    assert!(pending.get() && dropped.get().is_none(), "the drag was released and its drop is on its way");
    assert!(reply.try_recv().is_err(), "its reply waits for the drop");
    channel.borrow_mut().cancel_input(&host, "the test cancelled it");
    assert_eq!(reply.try_recv().expect("the drag is answered"), json!({"ok": false, "error": "input cancelled: the test cancelled it"}));
}

/// A move with `rest` has not run until its rest has passed: a cancel during the rest cancels its reply.
#[trial]
fn a_move_cancelled_while_it_rests_is_not_answered_as_run() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};
    let (_transport, requests) = std::sync::mpsc::channel();
    let channel = Rc::new(RefCell::new(ControlChannel::new(requests)));
    for passes in [false, true] {
        let (mut rig, _) = refusing_rig(&channel, &[]);
        rig.fx.settle();
        let host = rig.host();
        let params = json!({"x": 50, "y": 50, "rest": 0.5});
        input_method("ui.move", &params, &host, ViewportId::ROOT, &map).expect("a method").expect("valid");
        let (req, reply) = ControlRequest::new("ui.move", params);
        channel.borrow_mut().settle(req, Reply::after_input_request(host.injected_last_request()), None, 0.0);
        rig.fx.idle(3);
        assert!(reply.try_recv().is_err(), "the reply waits for the rest");
        if passes {
            rig.fx.advance(1.0).frame(Vec::new());
        } else {
            channel.borrow_mut().cancel_input(&host, "the test cancelled it");
        }
        assert_eq!(reply.try_recv().expect("the move is answered")["ok"], passes, "the rest passed: {passes}");
    }
}
