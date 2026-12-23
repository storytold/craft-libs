//! A scroll body whose content is taller beside the vertical bar's lane than at the full width (wrapped text): the
//! body shows no bar when the content fits the view at the full width, and scrolls to the end of the content it lays
//! out beside the bar when it does not.

use craft_behavior::ColumnKey;
use craft_theme::TextSize;
use craft_ui::contract::{ContainerProps, Lazy, PastEnd, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout::ambient_width;
use craft_ui::runtime::env::{Direction, RootEnv, with_env};
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Frames, is_measuring, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

/// The container's rect.
const AT: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(220.0, 120.0) };

/// A column the rows of a label-column body read, other than its labels.
const COLUMN: ColumnKey = ColumnKey::new("values");

/// The content's height, in views, at the widths of at least `full` and at the narrower ones.
#[derive(Clone, Copy, Debug)]
struct Content {
    full: f32,
    at_full: f32,
    narrower: f32,
}

impl Content {
    /// Content as tall at every width.
    fn even(views: f32) -> Self {
        Self { full: 0.0, at_full: views, narrower: views }
    }
}

/// The width the content was laid out at in the body's last real run, and where its block lay after a wheel to the
/// end, under `content`.
fn laid_out(content: Content) -> (f32, Rect) {
    let (width, block) = (Cell::new(f32::NAN), Cell::new(Rect::NOTHING));
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
        Slab::new(props).id_salt("wraps").show_at(ui, AT, |ui, _| {
            let room = ui.available_width();
            let views = if room >= content.full - 0.5 { content.at_full } else { content.narrower };
            let rect = Block::new(Vec2::new(room, AT.height() * views)).show(ui).rect;
            if !is_measuring(ui.ctx()) {
                width.set(room);
                block.set(rect);
            }
        });
    };
    let mut frames = Frames::new();
    frames.frame(vec![pointer::moved(AT.center())], &mut show);
    frames.idle(4, &mut show);
    frames.frame(vec![pointer::wheel(-10_000.0)], &mut show);
    frames.idle(4, &mut show);
    (width.get(), block.get())
}

#[trial]
fn content_that_fits_at_the_full_width_shows_no_bar() {
    let (full, _) = laid_out(Content::even(0.5));
    let (lane, _) = laid_out(Content::even(1.5));
    assert!(full.is_finite() && lane.is_finite() && lane < full - 0.5, "content that overflows lies beside the bar: full {full}, beside {lane}");
    let (wraps, _) = laid_out(Content { full, at_full: 0.5, narrower: 1.5 });
    assert!((wraps - full).abs() < 0.5, "content that fits at the full width takes it, with no bar: full {full}, laid out at {wraps}");
}

/// Paragraphs of `words` (each paragraph's width on one line) that wrap at the width they are given, `line` tall a line.
#[derive(Clone, Debug)]
struct Text {
    words: Vec<f32>,
    line: f32,
}

impl Text {
    fn height(&self, width: f32) -> f32 {
        self.words.iter().map(|words| (words / width).ceil().max(1.0) * self.line).sum()
    }

    /// Whether a view of `view` shows the text beside the bar's lane `lane` wide, and the sweeps of a measuring run that
    /// knows nothing of an earlier one: beside the lane first; content a view or more past the view stays there, content
    /// that fits takes the full width, and content between them does when it fits there.
    fn settles(&self, view: Vec2, lane: f32) -> (bool, usize) {
        let (beside, full) = (self.height(view.x - lane) - view.y, self.height(view.x) - view.y);
        match (beside > 0.5, beside < view.y, full > 0.5) {
            (false, ..) => (false, 2),
            (true, false, _) => (true, 1),
            (true, true, over) => (over, if over { 3 } else { 2 }),
        }
    }
}

/// What a frame showed of a scroll body: the place of its text in the last real run, and how many sweeps each pass
/// measured it in. The text changes without a word to the runtime, so a frame that replays a kept measurement finds it
/// stale in its first pass, with no sweep, and measures in a second one.
#[derive(Clone, Debug)]
struct Shown {
    text: Rect,
    sweeps: Vec<usize>,
}

/// One frame of a scroll body at `at` over `text`, and of a second one over `inner` at the top of it when there is one.
fn wrapped_frame(frames: &mut Frames, direction: Direction, at: Rect, text: &Text, inner: Option<(f32, &Text)>) -> (Shown, Rect) {
    let (sweeps, shown, shown_inner) = (RefCell::new(vec![0_usize]), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let props = || ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
    let passes = frames.frame(vec![], |ui| {
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                Slab::new(props()).id_salt("outer").show_at(ui, at, |ui, _| {
                    let room = ui.available_width();
                    let rect = Block::new(Vec2::new(room, text.height(room))).show(ui).rect;
                    if let Some((height, inner)) = inner {
                        let top = Rect::from_min_size(rect.min, Vec2::new(rect.width(), height));
                        Slab::new(props()).id_salt("inner").show_at(ui, top, |ui, _| {
                            let room = ui.available_width();
                            let rect = Block::new(Vec2::new(room, inner.height(room))).show(ui).rect;
                            if !is_measuring(ui.ctx()) {
                                shown_inner.set(rect);
                            }
                        });
                    }
                    if is_measuring(ui.ctx()) {
                        *sweeps.borrow_mut().last_mut().unwrap() += 1;
                    } else {
                        shown.set(rect);
                        sweeps.borrow_mut().push(0);
                    }
                });
            },
        );
    });
    let mut sweeps = sweeps.into_inner();
    assert_eq!(sweeps.pop(), Some(0), "no sweep follows the last real run");
    assert_eq!(sweeps.len(), passes, "a real run a pass");
    (Shown { text: shown.get(), sweeps }, shown_inner.get())
}

/// The width of the bar's lane in `frames`: what content that overflows leaves of the view.
fn lane_of(frames: &mut Frames) -> f32 {
    let long = Text { words: vec![1.0], line: AT.height() * 4.0 };
    AT.width() - wrapped_frame(frames, Direction::Ltr, AT, &long, None).0.text.width()
}

/// Content that overflows its view by half a view is measured at the full width and beside the bar, once each, in a pass
/// that changes it. The pass a body first shows in knows no earlier extent and measures beside the bar twice. A repeat
/// change inside the repeat-change gate asks for no discard pass in its own frame, so a step's measurement lands in the
/// following frame, with the same text.
#[trial]
fn content_that_keeps_overflowing_by_less_than_a_view_is_measured_twice() {
    let mut frames = Frames::new();
    let mut sweeps = Vec::new();
    for step in 0..6 {
        let text = Text { words: vec![1.0], line: AT.height() * 1.5 + step as f32 };
        let (first, _) = wrapped_frame(&mut frames, Direction::Ltr, AT, &text, None);
        let (shown, _) = wrapped_frame(&mut frames, Direction::Ltr, AT, &text, None);
        assert!(shown.text.width() < AT.width() - 0.5, "the content lies beside the bar: {shown:?}");
        let expected = if step == 0 { vec![3] } else { vec![2] };
        let trigger: Vec<usize> = first.sweeps.iter().copied().filter(|sweeps| *sweeps > 0).collect();
        assert!(trigger.is_empty() || trigger == expected, "step {step}: the trigger frame measures at most once each: {trigger:?}");
        let measured = if trigger.is_empty() { shown.sweeps } else { first.sweeps };
        let step_sweeps: Vec<usize> = measured.into_iter().filter(|sweeps| *sweeps > 0).collect();
        assert_eq!(step_sweeps, expected, "step {step}: the full width and the lane, once each");
        sweeps.extend(step_sweeps);
    }
    assert_eq!(sweeps, [3, 2, 2, 2, 2, 2], "the first pass, then the full width and the lane, once each");
}

/// The sweeps of each pass, by frame, of a body that overflows by less than a view while its last child grows by a
/// point a frame and the wheel scrolls it by `steps`, and the offset the content is placed at in each frame.
fn sweeps_while_scrolled(past_end: PastEnd, steps: &[f32]) -> Vec<(Vec<usize>, f32)> {
    let (sweeps, start) = (RefCell::new(vec![0_usize]), Cell::new(f32::NAN));
    let mut frames = Frames::new();
    frames.pixels_per_point(1.0);
    let last_height = Cell::new(60.0f32);
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical().past_end(past_end));
        Slab::new(props).id_salt("scrolled").show_at(ui, AT, |ui, _| {
            let measuring = is_measuring(ui.ctx());
            if !measuring {
                start.set(ui.max_rect().min.y);
            }
            for (key, height) in [50.0, 20.0, last_height.get()].into_iter().enumerate() {
                Lazy::new(key, height).show(ui, |ui| {
                    let room = ui.available_width();
                    Block::new(Vec2::new(room, height)).show(ui);
                });
            }
            if measuring {
                *sweeps.borrow_mut().last_mut().unwrap() += 1;
            } else {
                sweeps.borrow_mut().push(0);
            }
        });
    };
    let (prev_last, prev_changed) = (Cell::new(60.0), Cell::new(false));
    let mut frame = |events, last: f32| {
        let changed = last != prev_last.get();
        let gated = changed && prev_changed.get();
        last_height.set(last);
        let passes = frames.frame(events, &mut show);
        let mut counted = sweeps.replace(vec![0]);
        assert_eq!(counted.pop(), Some(0), "no sweep follows the last real run");
        assert_eq!(counted.len(), passes, "a real run a pass");
        // A repeat change inside the gate asks for no discard pass in its own frame; the same
        // content one frame later is where its fresh measurement shows. The trigger frame's own
        // sweeps are the counted ones above, so assert them empty on a gated step instead of
        // letting the following frame's fresh run cover an added discard pass there.
        let settled_passes = frames.frame(vec![], &mut show);
        let mut settled = sweeps.replace(vec![0]);
        assert_eq!(settled.pop(), Some(0), "no sweep follows the last real run");
        assert_eq!(settled.len(), settled_passes, "a real run a pass");
        if gated {
            assert!(counted.iter().all(|sweeps| *sweeps == 0), "a gated repeat change asks no discard pass in its own frame; counted {counted:?}");
        }
        prev_last.set(last);
        prev_changed.set(changed);
        let counted = if settled.iter().any(|sweeps| *sweeps > 0) { settled } else { counted };
        (counted, AT.min.y - start.get())
    };
    frame(vec![pointer::moved(AT.center())], 60.0);
    for _ in 0..4 {
        frame(vec![], 60.0);
    }
    steps.iter().enumerate().map(|(at, step)| frame(vec![pointer::wheel(-step)], 61.0 + at as f32)).collect()
}

/// A body that scrolls between two pixels while its content changes is measured as it is at a whole pixel: in as many
/// passes, and at the full width and beside the bar once each. The room past the end is part of the extent that orders
/// the sweeps, so it must not follow the rounding of the offset. A repeat change inside the gate measures in the
/// following frame; the whole-pixel and between-pixels runs take the same two frames per step.
#[trial]
fn a_body_scrolled_between_pixels_is_measured_as_at_a_whole_pixel() {
    for past_end in [PastEnd::None, PastEnd::Always] {
        let whole = sweeps_while_scrolled(past_end, &[10.0, 2.0, -2.0, 2.0, -2.0]);
        let between = sweeps_while_scrolled(past_end, &[10.4, 1.1, -1.1, 1.1, -1.1]);
        assert_eq!(between, whole, "{past_end:?}: the sweeps of each pass and the place of the content");
        assert_eq!(between.iter().map(|(_, at)| *at).collect::<Vec<_>>(), [10.0, 12.0, 10.0, 12.0, 10.0], "{past_end:?}");
        for (sweeps, _) in &between {
            assert_eq!(sweeps.iter().copied().filter(|sweeps| *sweeps > 0).collect::<Vec<_>>(), [2], "{past_end:?}: one pass measures, {sweeps:?}");
        }
    }
}

/// The view a measuring run starts from never decides where it ends. Wrapping content grows and shrinks a line at a time
/// across every boundary, the view is resized, the writing direction and the text size vary and a second scroll body
/// nests in the first: each pass shows what a run that knows no earlier pass settles on. A repeat change inside the
/// gate asks for no discard pass in its own frame, so its settling pass is the next frame, on the same content.
#[trial]
fn the_last_pass_never_decides_the_layout_of_wrapping_content() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut draw = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let (mut gained, mut lost, mut only_beside) = (0, 0, 0);
    for (direction, text_size, nested) in [Direction::Ltr, Direction::Rtl]
        .into_iter()
        .flat_map(|direction| [TextSize::Small, TextSize::Large].map(|size| (direction, size)))
        .flat_map(|(direction, size)| [false, true].map(|nested| (direction, size, nested)))
    {
        let line = if text_size == TextSize::Large { 17.0 } else { 11.0 };
        let env = || {
            let mut root = RootEnv::default();
            root.text_size = text_size;
            root
        };
        let mut probe = Frames::new();
        probe.root(env());
        let lane = lane_of(&mut probe);
        assert!(lane > 0.5, "the bar takes room: {lane}");
        let mut frames = Frames::new();
        frames.root(env());
        let (mut at, mut text, mut inner) = (AT, Text { words: vec![], line }, Text { words: vec![1.0], line });
        let (mut growing, mut was, mut last) = (true, None, None::<(f32, f32)>);
        for step in 0..if nested { 90 } else { 260 } {
            // Paragraphs near the view's width wrap beside the bar and not without it.
            let width = at.width();
            let words = |draw: &mut dyn FnMut(usize) -> usize| width - lane * 2.0 + draw(30) as f32;
            if draw(12) == 0 {
                at.max = at.min + Vec2::new(150.0 + draw(120) as f32, 60.0 + draw(80) as f32);
            } else if growing {
                text.words.push(words(&mut draw));
            } else {
                text.words.pop();
            }
            if inner.words.len() > 1 && draw(2) == 0 {
                inner.words.pop();
            } else {
                inner.words.push(words(&mut draw));
            }
            growing = if text.words.is_empty() { true } else { growing && text.height(at.width()) < at.height() * 2.6 };
            let at_inner = 40.0_f32;
            let (first, _) = wrapped_frame(&mut frames, direction, at, &text, nested.then_some((at_inner, &inner)));
            // A repeat change inside the gate asks for no discard pass in its own frame, so the placement
            // above can be the last text's; the same text one frame later is where the fresh run shows.
            // Sweep counts are read from whichever of the two frames measured.
            let (shown, shown_inner) = wrapped_frame(&mut frames, direction, at, &text, nested.then_some((at_inner, &inner)));
            let measured = if first.sweeps.iter().any(|sweeps| *sweeps > 0) { first.clone() } else { shown.clone() };
            let content = |width: f32| if nested { text.height(width).max(at_inner) } else { text.height(width) };
            let place = |view: Rect, beside: bool| {
                let width = view.width() - if beside { lane } else { 0.0 };
                if direction == Direction::Rtl { view.max.x - width..=view.max.x } else { view.min.x..=view.min.x + width }
            };
            let matches = |rect: Rect, view: Rect, beside: bool| {
                let span = place(view, beside);
                (rect.min.x - span.start()).abs() < 0.5 && (rect.max.x - span.end()).abs() < 0.5 && (rect.min.y - view.min.y).abs() < 0.5
            };
            let (beside, today) = text.settles(at.size(), lane);
            let context = format!("{direction:?} {text_size:?} nested {nested} step {step}: {shown:?} of {text:?} in {at:?}");
            assert!(matches(shown.text, at, beside), "beside the bar: {beside}; {context}");
            assert!((shown.text.height() - text.height(shown.text.width())).abs() < 0.5, "laid out for another width; {context}");
            if nested {
                let view = Rect::from_min_size(shown.text.min, Vec2::new(shown.text.width(), at_inner));
                let (beside, _) = inner.settles(view.size(), lane);
                assert!(
                    matches(shown_inner, view, beside),
                    "inner body beside the bar: {beside}, {shown_inner:?} in {view:?} of {inner:?}; {context}"
                );
            }
            // At most the pass that finds the kept measurement stale comes before the last: where a run starts adds none.
            let (settled, stale) = measured.sweeps.split_last().unwrap();
            assert!(stale.len() < 2, "a pass more than the stale one and the one that settles; {context}");
            // A body whose content overflowed by less than a view in the pass before asks the full width first. The pass
            // that replayed a stale measurement laid this text out where the last text lay.
            if !stale.is_empty() {
                last = Some((content(at.width() - if was == Some(true) { lane } else { 0.0 }), at.height()));
            }
            let asks = last.is_some_and(|(extent, view)| extent - view > 0.5 && extent - view < view);
            let beside_over = content(at.width() - lane) - at.height() > 0.5;
            let full_over = content(at.width()) - at.height() > 0.5;
            let from_no_earlier = match (asks, full_over) {
                (false, _) => today,
                (true, true) => 2,
                (true, false) => today + 1,
            };
            let sweeps = if first.sweeps.iter().all(|sweeps| *sweeps == 0) {
                // A gated step settles next frame with its kept measurement dropped, so the settling
                // run starts beside the bar with no earlier extent to ask the full width first:
                // beside the bar, then the full width when the content fits there — never a third
                // sweep back beside it. One more only when the step before lay beside the bar, its
                // extent overflowed it by less than a view, and this content fits only at the full
                // width: then the settling run asks the full width first, as a run with an earlier
                // pass does.
                today.min(2) + usize::from(asks && was == Some(true) && beside_over && !full_over)
            } else {
                from_no_earlier
            };
            // The second body's own measures run the first one's content too, so only a body alone counts its sweeps.
            if !nested {
                assert!(stale.iter().all(|sweeps| *sweeps == 0), "one pass measures; {context}");
                // A stale pass is followed by the discard pass that settles, rerun from the stale
                // pass's kept extent: the computed count, full width first when it asks. Only a gated
                // step, whose first frame measured nothing, settles next frame starting beside the
                // bar instead; there the computed count is the truncated one.
                assert_eq!(*settled, sweeps, "asks {asks}, {today} from no earlier pass; {context}");
            }
            gained += usize::from(was == Some(false) && beside);
            lost += usize::from(was == Some(true) && !beside);
            only_beside += usize::from(was == Some(true) && !beside && text.height(at.width() - lane) - at.height() > 0.5);
            was = Some(beside);
            last = Some((content(shown.text.width()), at.height()));
        }
    }
    assert!(
        gained > 20 && lost > 20 && only_beside > 5,
        "the run crosses each boundary: {gained} gained, {lost} lost, {only_beside} overflowing only beside the bar"
    );
}

#[trial]
fn a_label_column_that_settles_into_a_view_of_overflow_runs_no_full_width_measure() {
    let (full, _) = laid_out(Content::even(0.5));
    let at_full = Cell::new(0_usize);
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()).label_column(true);
        Slab::new(props).id_salt("settles").show_at(ui, AT, |ui, _| {
            let room = ui.available_width();
            // The first row reads the column before the second widens it: the first sweep finds the narrower width and
            // the settled sweep the wider one.
            let first = ambient_width(ui.ctx(), &COLUMN, 10.0).unwrap_or(10.0);
            let _ = ambient_width(ui.ctx(), &COLUMN, 50.0);
            let views = if first < 50.0 - 0.5 { 1.5 } else { 3.0 };
            Block::new(Vec2::new(room, AT.height() * views)).show(ui);
            if is_measuring(ui.ctx()) && room >= full - 0.5 {
                at_full.set(at_full.get() + 1);
            }
        });
    };
    let mut frames = Frames::new();
    frames.frame(vec![pointer::moved(AT.center())], &mut show);
    frames.idle(4, &mut show);
    assert_eq!(at_full.get(), 0, "content that settles a view or more past the lane is not measured at the full width ({full})");
}

#[trial]
fn content_that_overflows_at_the_full_width_too_scrolls_to_its_end_beside_the_bar() {
    let (full, _) = laid_out(Content::even(0.5));
    let (width, block) = laid_out(Content { full, at_full: 1.2, narrower: 1.6 });
    assert!(width < full - 0.5, "content that overflows at the full width lies beside the bar: full {full}, laid out at {width}");
    assert!((block.max.y - AT.max.y).abs() < 0.5, "a wheel to the end shows the end of the content laid out beside the bar: {block:?} in {AT:?}");
}
