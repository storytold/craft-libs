//! `ThumbRow` rules: the order thumbs keep, split halves, wrapping; and what a press on the row moves.

use craft_behavior::{EditEvent, Mixed, MotionMode, MoveMods, NavMove};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::value_drag::{Anchor, Neighbours, OffThumbs, Order, RowOp, SliderScale, SpanEnd, SpanInk, Thumb, ThumbOp, ThumbRow, ThumbSpan};
use egui::{Modifiers, Pos2, Rangef, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn forward(thumb: usize) -> RowOp {
    RowOp::new(thumb, ThumbOp::Move(NavMove::Forward, MoveMods::PLAIN))
}

/// In an anchored row the last thumb stays within the span past the first and the thumbs keep their order round
/// the period.
#[trial]
fn an_anchored_row_keeps_its_span_and_order() {
    let thumbs = [Thumb::new("a"), Thumb::new("b"), Thumb::new("c"), Thumb::new("d")];
    let row = ThumbRow::new(Bind::given(Mixed::each([340.0, 10.0, 50.0, 80.0])), 0.0..=360.0).step(1.0).anchor(Anchor::new(0, 100.0)).thumbs(thumbs);
    let rules = row.rules();
    let at = Mixed::each([340.0, 10.0, 50.0, 80.0]);
    // The last thumb is 100 past the first at most: 340 + 100 = 80 round the period.
    assert_eq!(rules.apply(&forward(3), &at), at);
    // A middle thumb stops at the next one.
    assert_eq!(rules.apply(&RowOp::new(1, ThumbOp::Set(70.0)), &at), Mixed::each([340.0, 50.0, 50.0, 80.0]));
}

/// Two split pairs ordered black below white, as a Blend If bar's handles: in a row that pushes, setting the black
/// high half past the white pair moves the black pair there and pushes the white pair along, and the order holds; in
/// a row that stops, the black pair stops at the white pair.
#[trial]
fn a_pushing_row_moves_the_thumbs_ahead_and_a_stopping_row_stops_at_them() {
    let ordered = |below, above| Order::between(below, above, 0.0);
    let thumbs = || {
        [
            Thumb::new("black low").split().order(ordered(None, Some(2))),
            Thumb::new("black high").order(ordered(Some(0), Some(2))),
            Thumb::new("white low").split().order(ordered(Some(1), None)),
            Thumb::new("white high").order(ordered(Some(1), None)),
        ]
    };
    let at = Mixed::each([10.0, 20.0, 100.0, 120.0]);
    let set = RowOp::new(1, ThumbOp::Set(150.0));
    let pushing = ThumbRow::new(Bind::given(at), 0.0..=255.0).step(1.0).thumbs(thumbs()).neighbours(Neighbours::Push);
    assert_eq!(pushing.rules().apply(&set, &at), Mixed::each([140.0, 150.0, 150.0, 150.0]));
    let stopping = ThumbRow::new(Bind::given(at), 0.0..=255.0).step(1.0).thumbs(thumbs());
    assert_eq!(stopping.rules().apply(&set, &at), Mixed::each([90.0, 100.0, 100.0, 120.0]));
}

/// A key, the wheel or a set value on either half of a split thumb moves the pair and keeps the spread, up to where
/// the pair meets the end; with Alt (the fine flag) the focused half moves alone, by the plain step.
#[trial]
fn a_split_thumb_moves_as_a_pair_and_with_alt_as_one_half() {
    let at = Mixed::each([10.0, 20.0]);
    let row = ThumbRow::new(Bind::given(at), 0.0..=255.0).step(1.0).thumbs([Thumb::new("low").split(), Thumb::new("high")]);
    let rules = row.rules();
    assert_eq!(rules.apply(&forward(1), &at), Mixed::each([11.0, 21.0]));
    let alt = RowOp::new(1, ThumbOp::Move(NavMove::Forward, MoveMods::PLAIN.fine(true)));
    assert_eq!(rules.apply(&alt, &at), Mixed::each([10.0, 21.0]));
    assert_eq!(rules.apply(&RowOp::new(0, ThumbOp::Set(100.0)), &at), Mixed::each([100.0, 110.0]));
    assert_eq!(rules.apply(&RowOp::new(0, ThumbOp::Set(250.0)), &at), Mixed::each([245.0, 255.0]));
}

/// A key moves a thumb from between two stops to the next one in its direction, which is not always the one nearest to a
/// whole step away. A neighbour stops it before that. In a wrapping row the stop after the last is the start of the range,
/// also where the range is no multiple of the step.
#[trial]
fn a_thumb_steps_from_between_two_stops_to_the_next_one() {
    let (plain, fine) = (MoveMods::PLAIN, MoveMods::PLAIN.fine(true));
    let (forward, back) = (NavMove::Forward, NavMove::Back);
    for (wrap, step, from, mv, mods, expected) in [
        (false, 10.0, 36.0, forward, plain, 40.0),
        (false, 10.0, 34.0, back, plain, 30.0),
        (false, 10.0, 34.0, forward, fine, 40.0),
        (false, 10.0, 40.0, forward, plain, 50.0),
        (false, 10.0, 34.0, NavMove::Start, plain, 0.0),
        (false, 10.0, 34.0, NavMove::End, plain, 360.0),
        (true, 10.0, 336.0, forward, plain, 340.0),
        (true, 10.0, 336.0, back, plain, 330.0),
        (true, 10.0, 336.0, back, fine, 330.0),
        (true, 10.0, 355.0, forward, plain, 0.0),
        (true, 10.0, 350.0, forward, plain, 0.0),
        (true, 10.0, 0.0, back, plain, 350.0),
        (true, 50.0, 340.0, forward, plain, 350.0),
        (true, 50.0, 350.0, forward, plain, 0.0),
        (true, 50.0, 355.0, forward, plain, 0.0),
        (true, 50.0, 0.0, back, plain, 350.0),
    ] {
        let at = Mixed::each([from]);
        let row = ThumbRow::new(Bind::given(at), 0.0..=360.0).step(step).thumbs([Thumb::new("a")]);
        let row = if wrap { row.wrap() } else { row };
        let moved = row.rules().apply(&RowOp::new(0, ThumbOp::Move(mv, mods)), &at);
        assert_eq!(moved, Mixed::each([expected]), "{mv:?} from {from} by {step}, wrapping {wrap}, fine {}", mods.fine);
    }

    // A stop just before the end of the period counts, and the float rounding of a period of whole steps adds none.
    for (range, step, from, mv, expected) in [
        (0.0..=1.000_000_000_5, 1.0, 0.0, forward, 1.0),
        (0.0..=1.000_000_000_5, 1.0, 0.0, back, 1.0),
        (0.0..=1.000_000_000_5, 1.0, 1.0, forward, 0.0),
        (1.0e15..=1.0e15 + 1.5, 1.0, 1.0e15, forward, 1.0e15 + 1.0),
        (0.0..=0.3, 0.1, 0.2, forward, 0.0),
        (1000.1..=1001.2, 0.1, 1001.1, forward, 1000.1),
    ] {
        let at = Mixed::each([from]);
        let row = ThumbRow::new(Bind::given(at), range.clone()).step(step).thumbs([Thumb::new("a")]).wrap();
        let [moved] = row.rules().apply(&RowOp::new(0, ThumbOp::Move(mv, plain)), &at);
        let moved = moved.same().copied().expect("one value");
        assert!((moved - expected).abs() < 1e-9, "{mv:?} from {from} by {step} in {range:?}: {moved}");
    }

    let at = Mixed::each([36.0, 38.0]);
    let order = [Thumb::new("low").order(Order::between(None, Some(1), 0.0)), Thumb::new("high").order(Order::between(Some(0), None, 0.0))];
    let ordered = ThumbRow::new(Bind::given(at), 0.0..=360.0).step(10.0).thumbs(order);
    assert_eq!(ordered.rules().apply(&self::forward(0), &at), Mixed::each([38.0, 38.0]), "it stops at its neighbour");
    let at = Mixed::each([340.0, 14.0, 17.0]);
    let anchored = ThumbRow::new(Bind::given(at), 0.0..=360.0).step(10.0).anchor(Anchor::new(0, 100.0)).thumbs(["a", "b", "c"].map(Thumb::new));
    assert_eq!(anchored.rules().apply(&self::forward(1), &at), Mixed::each([340.0, 17.0, 17.0]), "round the period too");
    assert_eq!(anchored.rules().apply(&self::forward(2), &at), Mixed::each([340.0, 14.0, 20.0]));
}

/// A locked thumb is a stationary boundary: a split half moves alone up to its locked partner, and in a row that
/// pushes a thumb stops at a locked neighbour instead of pushing it.
#[trial]
fn a_locked_thumb_bounds_a_move_and_is_never_taken_along_or_pushed() {
    let at = Mixed::each([20.0, 80.0]);
    let split = ThumbRow::new(Bind::given(at), 0.0..=255.0).step(1.0).thumbs([Thumb::new("low").split(), Thumb::new("high").locked(true)]);
    assert_eq!(split.rules().apply(&RowOp::new(0, ThumbOp::Set(40.0)), &at), Mixed::each([40.0, 80.0]));
    assert_eq!(split.rules().apply(&RowOp::new(0, ThumbOp::Set(100.0)), &at), Mixed::each([80.0, 80.0]));

    let thumbs =
        [Thumb::new("low").order(Order::between(None, Some(1), 0.0)), Thumb::new("driven").locked(true).order(Order::between(Some(0), None, 0.0))];
    let pushing = ThumbRow::new(Bind::given(at), 0.0..=255.0).step(1.0).thumbs(thumbs).neighbours(Neighbours::Push);
    assert_eq!(pushing.rules().apply(&RowOp::new(0, ThumbOp::Set(100.0)), &at), Mixed::each([80.0, 80.0]));
}

const FIELD: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(276.0, 50.0) };

/// A split thumb shown in `FIELD` over 0..=255, holding its values and where its thumbs travel.
struct Split {
    values: RefCell<[Mixed<f64>; 2]>,
    travel: Cell<Rangef>,
    off: OffThumbs,
}

impl Split {
    /// The split thumb at `values` in a row whose presses off the thumbs do `off`, shown and settled.
    fn rig(values: [f64; 2], off: OffThumbs) -> (Rc<Split>, Fixture) {
        let split = Rc::new(Split { values: RefCell::new(Mixed::each(values)), travel: Cell::new(Rangef::NOTHING), off });
        let shown = Rc::clone(&split);
        let mut fixture = Fixture::new(move |ui| shown.show(ui));
        fixture.motion(MotionMode::Off).settle();
        (split, fixture)
    }

    fn show(&self, ui: &mut egui::Ui) {
        let thumbs = [Thumb::new("low").split(), Thumb::new("high")];
        let mut values = self.values.borrow_mut();
        let row = ThumbRow::new(Bind::bound(&mut *values), 0.0..=255.0).step(1.0).thumbs(thumbs).off_thumbs(self.off).label("Blend");
        self.travel.set(row.show_at(ui, FIELD).travel);
    }

    /// The point on the row at `value`.
    fn at(&self, value: f64) -> Pos2 {
        let travel = self.travel.get();
        Pos2::new(travel.min + travel.span() * (value / 255.0) as f32, FIELD.center().y)
    }

    fn values(&self) -> [f64; 2] {
        let values = *self.values.borrow();
        values.map(|value| value.same().copied().unwrap_or(f64::NAN))
    }
}

/// Presses at `from`, moves `by` along the row in four frames, with Alt held from the third on when `alt`, and
/// releases.
fn drag(fixture: &mut Fixture, from: Pos2, by: f32, alt: bool) {
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    for step in 1..=4 {
        if alt && step == 3 {
            fixture.hold(Modifiers::ALT);
        }
        fixture.frame(vec![pointer::moved(from + Vec2::new(by * step as f32 / 4.0, 0.0))]);
    }
    fixture.frame(vec![pointer::release(from + Vec2::new(by, 0.0))]);
    fixture.hold(Modifiers::NONE).settle();
}

/// The thumb that has the focus.
fn focused(fixture: &Fixture) -> Option<u64> {
    fixture.focused_stop().and_then(|(_, part)| part).and_then(|part| part.index)
}

/// A drag on a half of a split thumb moves the pair; once Alt is held, the half alone, from where the drag began.
#[trial]
fn a_drag_moves_a_split_pair_and_with_alt_held_its_half() {
    let (split, mut fixture) = Split::rig([100.0, 150.0], OffThumbs::Jump);
    drag(&mut fixture, split.at(150.0), 20.0, false);
    let [low, high] = split.values();
    assert!(high > 150.0 && high - low == 50.0, "the pair did not move together: {low}, {high}");
    drag(&mut fixture, split.at(high), 20.0, true);
    let [alone_low, alone_high] = split.values();
    assert!(alone_low == low && alone_high > high, "the high half did not move alone: {alone_low}, {alone_high}");
}

/// A press on the triangle of coinciding halves takes the half on its side of the tip, even as it drags toward the
/// other side.
#[trial]
fn a_press_on_coinciding_halves_takes_the_half_on_its_side_of_the_tip() {
    for (side, half) in [(-3.0_f32, 0), (3.0, 1)] {
        let (split, mut fixture) = Split::rig([100.0, 100.0], OffThumbs::Jump);
        drag(&mut fixture, split.at(100.0) + Vec2::new(side, 0.0), -20.0 * side.signum(), false);
        assert_eq!(focused(&fixture), Some(half), "a press {side} points from the tip took another half");
    }
}

/// A tap off the thumbs focuses the nearest thumb in a row whose presses off them take the nearest, and does nothing
/// in a row that ignores them; neither moves a thumb.
#[trial]
fn a_tap_off_the_thumbs_focuses_the_nearest_or_does_nothing_as_the_row_says() {
    for (off, expected) in [(OffThumbs::Nearest, Some(1)), (OffThumbs::Ignore, None)] {
        let (split, mut fixture) = Split::rig([100.0, 150.0], off);
        fixture.click_at(split.at(220.0)).settle();
        assert_eq!(split.values(), [100.0, 150.0], "a tap in a {off:?} row moved a thumb");
        assert_eq!(focused(&fixture), expected, "a tap in a {off:?} row focused another thumb");
    }
}

/// A double click on an opening thumb that has no default reports it opened and changes no value: a thumb that did not
/// take its own double click would let it reset the whole row.
#[trial]
fn a_double_click_on_an_opening_thumb_without_a_default_opens_it_and_changes_nothing() {
    let start = Mixed::each([100.0, 150.0]);
    let values = Rc::new(RefCell::new(start));
    let travel = Rc::new(Cell::new(Rangef::NOTHING));
    let opened = Rc::new(Cell::new(None));
    let (held, span, seen) = (Rc::clone(&values), Rc::clone(&travel), Rc::clone(&opened));
    let mut fixture = Fixture::new(move |ui| {
        let thumbs = [Thumb::new("low"), Thumb::new("high").opens()];
        let out = ThumbRow::new(Bind::bound(&mut *held.borrow_mut()), 0.0..=255.0).step(1.0).thumbs(thumbs).label("Blend").show_at(ui, FIELD);
        span.set(out.travel);
        if let Some(thumb) = out.opened {
            seen.set(Some(thumb));
        }
    });
    fixture.motion(MotionMode::Off).settle();
    // Just under the row's top, on the thumb's triangle itself rather than the row around it.
    let at = Pos2::new(travel.get().min + travel.get().span() * (150.0 / 255.0), FIELD.top() + 2.0);
    fixture.click_at(at).click_at(at).settle();
    assert_eq!(opened.get(), Some(1), "the double click did not open the thumb");
    assert_eq!(*values.borrow(), start, "the double click changed a value");
}

/// Equal frequency ratios occupy equal distances, and dragging a thumb cannot cross its neighbour.
#[trial]
fn a_log_row_spreads_equal_ratios_evenly_and_keeps_its_thumbs_in_order() {
    use craft_ui::runtime::access::Role;
    let values = Rc::new(RefCell::new(Mixed::each([10.0, 100.0, 1000.0])));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let thumbs = [
            Thumb::new("Low").order(Order::between(None, Some(1), 0.0)),
            Thumb::new("Middle").order(Order::between(Some(0), Some(2), 0.0)),
            Thumb::new("High").order(Order::between(Some(1), None, 0.0)),
        ];
        ThumbRow::new(Bind::bound(&mut *shown.borrow_mut()), 1.0..=10000.0)
            .scale(SliderScale::Log)
            .thumbs(thumbs)
            .label("Frequency")
            .show_at(ui, FIELD);
    });
    fixture.motion(MotionMode::Off).settle();
    let mut nodes = fixture.by_role(Role::SLIDER);
    nodes.sort_by(|a, b| a.center().x.total_cmp(&b.center().x));
    assert_eq!(nodes.len(), 3);
    let [a, b, c] = [nodes[0].center().x, nodes[1].center().x, nodes[2].center().x];
    assert!(((b - a) - (c - b)).abs() < 1.0, "equal ratios: {a}, {b}, {c}");
    drag(&mut fixture, nodes[1].center(), FIELD.width(), false);
    let row = values.borrow();
    assert!(*row[1].same().unwrap() > 100.0);
    assert!(row[1].same().unwrap() <= row[2].same().unwrap());
}

/// A value near the end reads the caller's words and paints them before the tip within the row.
#[trial]
fn a_value_text_flips_before_its_tip_at_the_row_end_and_is_the_thumbs_access_value() {
    use craft_ui::runtime::access::Role;
    let mut fixture = Fixture::new(|ui| {
        ThumbRow::new(Bind::given(Mixed::each([100.0])), 0.0..=100.0)
            .thumbs([Thumb::new("High")])
            .value_texts(["High frequency".into()])
            .label("Frequency")
            .show_at(ui, FIELD);
    });
    fixture.settle();
    let thumb = fixture.by_role(Role::SLIDER).first().copied().expect("thumb");
    assert_eq!(fixture.tree().value_of(thumb.node), Some("High frequency"));
    let shapes = fixture.frame_shapes();
    let text = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "High frequency" => Some(text.visual_bounding_rect()),
            _ => None,
        })
        .expect("value text");
    assert!(text.left() >= FIELD.left() && text.right() <= FIELD.right());
    assert!(text.right() < thumb.center().x, "text precedes the end thumb: {text:?}");
}

/// Captions at either row end appear only when the corresponding span has room.
#[trial]
fn a_span_caption_is_dropped_when_it_does_not_fit_and_a_span_may_start_at_the_row_start() {
    let value = Rc::new(Cell::new(50.0));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let spans = [
            ThumbSpan::between(SpanEnd::Start, SpanEnd::Thumb(0), SpanInk::Faint).caption("Start band".into()),
            ThumbSpan::between(SpanEnd::Thumb(0), SpanEnd::End, SpanInk::Muted).caption("End band".into()),
        ];
        ThumbRow::new(Bind::given(Mixed::each([shown.get()])), 0.0..=100.0)
            .thumbs([Thumb::new("Cut")])
            .spans(&spans)
            .label("Bands")
            .show_at(ui, FIELD);
    });
    fixture.settle();
    let text_rect = |shapes: &[egui::Shape], label: &str| {
        shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.visual_bounding_rect()),
            _ => None,
        })
    };
    let shapes = fixture.frame_shapes();
    let start = text_rect(&shapes, "Start band").expect("start caption");
    let end = text_rect(&shapes, "End band").expect("end caption");
    assert!(start.center().x < FIELD.center().x && end.center().x > FIELD.center().x);
    value.set(1.0);
    let shapes = fixture.frame_shapes();
    assert!(text_rect(&shapes, "Start band").is_none());
    assert!(text_rect(&shapes, "End band").is_some());
    value.set(99.0);
    let shapes = fixture.frame_shapes();
    assert!(text_rect(&shapes, "Start band").is_some());
    assert!(text_rect(&shapes, "End band").is_none());
}

#[trial]
fn keyed_thumb_row_names_each_thumb_separately() {
    let mut fixture = Fixture::new(|ui| {
        ThumbRow::new(Bind::given(Mixed::each([0.2, 0.8])), 0.0..=1.0)
            .thumbs([Thumb::new("Low"), Thumb::new("High")])
            .automation_key("levels")
            .show(ui);
    });
    fixture.settle();
    let low = fixture.tree().find_key("levels.thumb.0");
    let high = fixture.tree().find_key("levels.thumb.1");
    assert_eq!(low.len(), 1);
    assert_eq!(high.len(), 1);
    assert_ne!(low, high);
}

#[trial]
fn a_thumb_drag_reports_its_own_gesture_for_the_thumb_moved() {
    let values = Rc::new(RefCell::new(Mixed::each([0.2, 0.8])));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown, captured) = (values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = ThumbRow::new(Bind::bound(&mut *shown.borrow_mut()), 0.0..=1.0).thumbs([Thumb::new("Low"), Thumb::new("High")]).show_at(ui, FIELD);
        captured.borrow_mut().extend(out.thumb_events);
    });
    fixture.settle();
    let high = fixture.by_label("High").expect("high thumb");
    drag(&mut fixture, high.center(), -20.0, false);
    let events = events.borrow();
    assert!(events.iter().all(|(thumb, _)| *thumb == 1), "only the dragged thumb is named: {events:?}");
    assert!(matches!(events.first(), Some((_, EditEvent::Begin { .. }))), "the thumb's gesture begins: {events:?}");
    let Some((_, EditEvent::Commit { after, .. })) = events.last() else { panic!("the thumb's gesture commits: {events:?}") };
    assert!(*after < 0.8, "the committed value is the thumb's own, moved left: {after}");
}

/// Where the thumbs of the locked rig start; the middle one is locked.
const LOCKED_AT: [f64; 3] = [20.0, 100.0, 240.0];

/// Three free thumbs shown in `FIELD` over 0..=255, the middle one locked.
struct Locked {
    values: RefCell<[Mixed<f64>; 3]>,
    travel: Cell<Rangef>,
    off: OffThumbs,
}

impl Locked {
    /// The row at `LOCKED_AT` whose presses off the thumbs do `off`, shown and settled.
    fn rig(off: OffThumbs) -> (Rc<Locked>, Fixture) {
        let locked = Rc::new(Locked { values: RefCell::new(Mixed::each(LOCKED_AT)), travel: Cell::new(Rangef::NOTHING), off });
        let shown = Rc::clone(&locked);
        let mut fixture = Fixture::new(move |ui| shown.show(ui));
        fixture.motion(MotionMode::Off).settle();
        (locked, fixture)
    }

    fn show(&self, ui: &mut egui::Ui) {
        let thumbs = [Thumb::new("low"), Thumb::new("driven").locked(true), Thumb::new("high")];
        let mut values = self.values.borrow_mut();
        let row = ThumbRow::new(Bind::bound(&mut *values), 0.0..=255.0).step(1.0).thumbs(thumbs).off_thumbs(self.off).label("Levels");
        self.travel.set(row.show_at(ui, FIELD).travel);
    }

    fn at(&self, value: f64) -> Pos2 {
        let travel = self.travel.get();
        Pos2::new(travel.min + travel.span() * (value / 255.0) as f32, FIELD.center().y)
    }

    fn values(&self) -> [f64; 3] {
        let values = *self.values.borrow();
        values.map(|value| value.same().copied().unwrap_or(f64::NAN))
    }
}

/// A locked thumb keeps its value: a drag that starts on it moves nothing in a row that ignores presses off the
/// thumbs, a tap beside it in a row whose thumbs jump moves the nearest unlocked thumb instead, Tab passes over it and
/// the arrow keys step only the unlocked thumb that has focus.
#[trial]
fn a_locked_thumb_takes_no_drag_or_keys() {
    let (row, mut fixture) = Locked::rig(OffThumbs::Ignore);
    drag(&mut fixture, row.at(LOCKED_AT[1]), 30.0, false);
    assert_eq!(row.values(), LOCKED_AT, "a drag that started on the locked thumb moved a thumb");
    assert_ne!(focused(&fixture), Some(1), "a drag on the locked thumb focused it");

    // 160 is off every thumb, nearer the locked thumb than the high one and nearer the high one than the low one.
    let (row, mut fixture) = Locked::rig(OffThumbs::Jump);
    fixture.click_at(row.at(160.0)).settle();
    let [low, driven, high] = row.values();
    assert_eq!((low, driven), (LOCKED_AT[0], LOCKED_AT[1]), "a tap beside the locked thumb moved it or the far thumb");
    assert!(high < LOCKED_AT[2], "a tap beside the locked thumb did not move the nearest unlocked one: {high}");
    assert_eq!(focused(&fixture), Some(2), "a tap beside the locked thumb did not focus the nearest unlocked one");

    let (row, mut fixture) = Locked::rig(OffThumbs::Ignore);
    drag(&mut fixture, row.at(LOCKED_AT[0]), 10.0, false);
    let [moved, ..] = row.values();
    assert!(moved > LOCKED_AT[0], "a drag on an unlocked thumb beside the locked one did not move it: {moved}");
    assert_eq!(focused(&fixture), Some(0), "the dragged thumb did not take focus");
    fixture.key(egui::Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), Some(2), "Tab from the low thumb did not pass over the locked one");
    fixture.key(egui::Key::ArrowRight, Modifiers::NONE).settle();
    let [_, driven, high] = row.values();
    assert_eq!(driven, LOCKED_AT[1], "an arrow key moved the locked thumb");
    assert!(high > LOCKED_AT[2], "an arrow key did not step the focused unlocked thumb: {high}");
}

/// Enter on a thumb that does not open goes on to the host's default action, though another thumb of the row opens;
/// on the opening thumb it opens it and stops there.
#[trial]
fn enter_on_a_thumb_that_does_not_open_reaches_the_default_action_beside_an_opening_thumb() {
    use egui::Key;
    let values = Rc::new(RefCell::new(Mixed::each([100.0, 150.0])));
    let opened = Rc::new(Cell::new(None));
    let defaults = Rc::new(Cell::new(0u32));
    let (held, seen, submits) = (Rc::clone(&values), Rc::clone(&opened), Rc::clone(&defaults));
    let mut fixture = Fixture::new(move |ui| {
        let thumbs = [Thumb::new("low"), Thumb::new("high").opens()];
        let out = ThumbRow::new(Bind::bound(&mut *held.borrow_mut()), 0.0..=255.0).step(1.0).thumbs(thumbs).label("Blend").show_at(ui, FIELD);
        if let Some(thumb) = out.opened {
            seen.set(Some(thumb));
        }
        if craft_ui::testing::focus::take_submit(ui.ctx()) {
            submits.set(submits.get() + 1);
        }
    });
    fixture.motion(MotionMode::Off).settle();
    // The keyboard reaches the thumbs by Tab: a thumb senses drags, so a click without one focuses nothing.
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), Some(0), "Tab did not focus the low thumb");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(opened.get(), None, "Enter opened a thumb that does not open");
    assert!(defaults.get() > 0, "Enter on a thumb that does not open was taken before the default action");

    let before = defaults.get();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), Some(1), "Tab did not focus the high thumb");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(opened.get(), Some(1), "Enter did not open the opening thumb");
    assert_eq!(defaults.get(), before, "Enter on the opening thumb also reached the default action");
}

/// The wheel over a row of one thumb in a `WheelScope::Free` scope (an adjustment dialog) steps the thumb without
/// focus and the scrolling panel under it stays; when that thumb is locked there is nothing to step, so the wheel
/// scrolls the panel. In a `WheelScope::Plain` scope (a panel) the unfocused row leaves the wheel to the panel.
#[trial]
fn the_wheel_over_a_row_of_one_locked_thumb_scrolls_the_panel() {
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::Frames;
    use craft_ui::testing::layout::{Block, in_region};
    use craft_ui_test_kit::body::Slab;

    /// How far the value and the panel moved after one wheel turn over the row.
    fn turned(locked: bool, scope: WheelScope) -> (f64, f32) {
        let values = RefCell::new(Mixed::each([100.0]));
        let (top, row) = (Cell::new(0.0_f32), Cell::new(None));
        let mut show = |ui: &mut egui::Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 200.0)), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                    top.set(ui.next_widget_position().y);
                    with_env(
                        ui,
                        |set| set.wheel = Some(scope),
                        |ui| {
                            let mut values = values.borrow_mut();
                            let thumbs = [Thumb::new("Level").locked(locked)];
                            let shown = ThumbRow::new(Bind::bound(&mut *values), 0.0..=255.0).step(1.0).thumbs(thumbs).label("Threshold").show(ui);
                            row.set(Some(shown.edit.response.rect));
                        },
                    );
                    Block::new(Vec2::new(100.0, 1000.0)).show(ui);
                });
            });
        };
        let level = || values.borrow()[0].same().copied().unwrap_or(f64::NAN);
        let mut frames = Frames::new();
        frames.idle(3, &mut show);
        let rect: Rect = row.get().expect("the row showed");
        let (level_before, top_before) = (level(), top.get());
        frames.frame(vec![pointer::moved(rect.center())], &mut show);
        frames.frame(vec![pointer::wheel(-40.0)], &mut show);
        frames.idle(2, &mut show);
        (level() - level_before, top_before - top.get())
    }

    let (value, panel) = turned(false, WheelScope::Free);
    assert!(value != 0.0 && panel == 0.0, "an unlocked thumb steps unfocused and the panel stays ({value}, {panel})");
    let (value, panel) = turned(false, WheelScope::Plain);
    assert!(value == 0.0 && panel > 0.0, "outside a dialog an unfocused thumb stays and the panel scrolls ({value}, {panel})");
    let (value, panel) = turned(true, WheelScope::Free);
    assert!(value == 0.0 && panel > 0.0, "a locked thumb stays and the panel scrolls ({value}, {panel})");
}
