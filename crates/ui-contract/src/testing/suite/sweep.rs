//! The sweep cases: a story takes the pointer anywhere, and a change of room while the pointer rests on a part, without
//! a contract check firing. A check fires as a panic in a test build (`PaintUi::face_with` painting a face for a part
//! the pass's `parts` did not declare is one), so a case fails on the first panic of a story and names the point.
//!
//! The sweep hovers a fixed sample of points: a grid over the story and points of the hit shapes the latest pass
//! recorded, repeats sampled. It hovers the scroll bar of a scrolling body the story sits in too, as a page of a dialog
//! does, because the pointer over that bar reruns what the body holds. The gate runs one story of each kind and fewer
//! points ([`nodes::samples_repeats`]); the nightly run takes every story and more points.

use super::drive::{for_input, input_fixture, root_target};
use super::{ANY, Case, Subject, nodes, panic_text};
use crate::contract::{Common, Component, Container, ContainerProps, Cx, Props as _, Role, Scroll, Show as _, ShowContainer as _, Tracked};
use crate::runtime::commands::CommandInput;
use crate::style::{ComponentStyle, StyleCx};
use crate::testing::fixture::Fixture;
use crate::testing::layout::Block;
use crate::testing::pointer::moved;
use crate::testing::story::{Story, StoryData};
use craft_behavior::{Metrics, PartKey};
use egui::{Id, Pos2, Rect, Response, Vec2};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(super) const CASES: &[Case] = &[
    Case::new("pointer-sweep", ANY, the_pointer_anywhere_fires_no_check),
    Case::new("width-sweep", ANY, a_room_change_under_the_pointer_fires_no_check),
];

/// The fractions across a rect the grid hovers, along each axis.
const GRID: [f32; 3] = [0.1, 0.5, 0.9];

/// The most points a sweep hovers in one story, taken evenly from the full set: at the gate, and in the nightly run.
const MOST_POINTS: (usize, usize) = (24, 64);

/// How far inside a shape's end edge the sweep hovers, in points: where a row keeps its trailing parts.
const END_INSET: f32 = 4.0;

/// The room changes the width sweep runs, in points from the story's settled width, one frame each: narrower step by
/// step, then back, so a slot that drops at one width and returns at the next is crossed both ways.
const WIDTH_STEPS: [f32; 8] = [-1.0, -3.0, -8.0, -16.0, -8.0, -3.0, -1.0, 0.0];

/// The most points the width sweep holds the pointer on in one story: at the gate, and in the nightly run.
const WIDTH_POINTS: (usize, usize) = (3, 6);

/// The gate's or the nightly run's value of `budget`.
fn budget(budget: (usize, usize)) -> usize {
    if nodes::samples_repeats() { budget.0 } else { budget.1 }
}

/// The id source of the scrolling body the hosted sweep shows a story in.
const HOST: &str = "suite sweep host";

/// The style of a [`SweepHost`]: its size comes from its room.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct SweepHostStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A scrolling body with no look of its own, which holds the story and a block past it, so it always overflows and shows
/// its bar.
#[derive(Component)]
#[component(container, unregistered)]
struct SweepHost {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for SweepHost {
    const ROLE: Role = Role::GROUP;
    type Style = SweepHostStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: SweepHostStyleKey) -> SweepHostStyle {
        SweepHostStyle { metrics: Metrics::new() }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for SweepHost {}

/// A fixture that shows `story` at the top of a vertical scrolling body that fills the room and overflows it, settled
/// for input, and the body's id. The story's values live in the host closure, so [`Fixture::data`] is empty.
fn hosted_fixture(story: &Story) -> (Fixture, Id) {
    let host_id = crate::runtime::egui::memory::unique(HOST);
    let data = RefCell::new(StoryData::of(story));
    let show = story.show;
    let mut fixture = Fixture::hosted(move |ui| {
        data.borrow_mut().sync_commands(ui.ctx());
        let room = ui.max_rect();
        let mut output = None;
        let host = SweepHost { common: Common::new(), props: ContainerProps::new().scroll(Scroll::vertical()) };
        host.id(host_id).show_at(ui, room, |ui, _| {
            output = Some(show(ui, &mut data.borrow_mut()));
            Block::new(Vec2::new(1.0, 2.0 * room.height())).show(ui);
        });
        output
    });
    fixture.commands(CommandInput::new().states(&Tracked::new(Story::command_states([story]))));
    (for_input(fixture), host_id)
}

/// The visible bounds of every hit shape the latest pass recorded, each with the key of its part and its owner, in
/// screen points: what the sweep hovers.
fn hit_shapes(fixture: &Fixture) -> Vec<(Id, Option<PartKey>, Rect)> {
    crate::runtime::pointer::hit_areas(fixture.ctx(), |_| true)
        .into_iter()
        .map(|(owner, part, bounds, _, clip)| (owner, part.map(|part| part.key), bounds.intersect(clip)))
        .filter(|(_, _, rect)| rect.is_positive())
        .collect()
}

/// The first, middle and last of `members`; all of them when there are three or fewer.
fn sample<T: Copy>(members: &[T]) -> Vec<T> {
    match members.len() {
        0..=3 => members.to_vec(),
        n => vec![members[0], members[n / 2], members[n - 1]],
    }
}

/// `points` cut to at most `most`, taken evenly, the first and last kept.
fn evenly(points: Vec<Pos2>, most: usize) -> Vec<Pos2> {
    if points.len() <= most || most < 2 {
        return points;
    }
    let last = points.len() - 1;
    (0..most).map(|at| points[at * last / (most - 1)]).collect()
}

/// The middle of `rect` and a point just inside its end edge.
fn shape_points(rect: Rect) -> [Pos2; 2] {
    let end = Pos2::new((rect.max.x - END_INSET).max(rect.center().x), rect.center().y);
    [rect.center(), end]
}

/// A kind of hit shape: its part, if any, and its size rounded to whole points.
type HitKind = (Option<PartKey>, i64, i64);

/// The points of the hit shapes in `fixture`'s latest pass: two of each shape ([`shape_points`]), of a repeated kind
/// of shape (one part key at one size, or same-sized shapes without a part: the rows of a list) only the first, middle
/// and last, in reading order.
fn shape_sample(fixture: &Fixture) -> Vec<Pos2> {
    let mut shapes = hit_shapes(fixture);
    shapes.sort_by(|a, b| a.2.min.y.total_cmp(&b.2.min.y).then(a.2.min.x.total_cmp(&b.2.min.x)));
    let kind = |part: Option<PartKey>, rect: Rect| -> HitKind { (part, rect.width().round() as i64, rect.height().round() as i64) };
    let mut kinds: Vec<(HitKind, Vec<Rect>)> = Vec::new();
    for (_, part, rect) in shapes {
        let key = kind(part, rect);
        match kinds.iter_mut().find(|(known, _)| *known == key) {
            Some((_, rects)) => rects.push(rect),
            None => kinds.push((key, vec![rect])),
        }
    }
    let mut points: Vec<Pos2> = kinds.iter().flat_map(|(_, rects)| sample(rects)).flat_map(shape_points).collect();
    points.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    points.dedup();
    points
}

/// The sweep's points over `area` in `fixture`: the grid, then the hit shapes' sample, at most [`MOST_POINTS`].
fn sweep_points(fixture: &Fixture, area: Rect) -> Vec<Pos2> {
    let mut points: Vec<Pos2> = GRID.iter().flat_map(|fy| GRID.iter().map(move |fx| area.min + area.size() * Vec2::new(*fx, *fy))).collect();
    points.extend(shape_sample(fixture));
    evenly(points, budget(MOST_POINTS))
}

/// Runs `step` on `fixture`; a panic is the failure `what` of `story`.
fn checked(fixture: &mut Fixture, story: &Story, what: &str, step: impl FnOnce(&mut Fixture)) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| step(fixture))).map_err(|payload| format!("{}: {what} panicked: {}", story.name, panic_text(payload)))
}

/// Hovers each of `points`, one frame each, then leaves the window.
fn hover_each(fixture: &mut Fixture, story: &Story, points: &[Pos2], place: &str) -> Result<(), String> {
    for point in points {
        checked(fixture, story, &format!("the pointer at {point:?} {place}"), |fixture| {
            fixture.frame(vec![moved(*point)]);
        })?;
    }
    checked(fixture, story, &format!("the pointer leaving {place}"), |fixture| {
        fixture.frame(vec![egui::Event::PointerGone]);
    })
}

/// The sweep of one story shown alone: the grid over what it shows and its hit shapes' sample, one frame per point.
pub(super) fn sweep_alone(story: &Story) -> Result<(), String> {
    let mut fixture = None;
    let made = catch_unwind(AssertUnwindSafe(|| fixture = Some(input_fixture(story))));
    let Some(mut fixture) = fixture.filter(|_| made.is_ok()) else {
        return Err(format!("{}: showing the story panicked", story.name));
    };
    let area = fixture.root_id().and_then(|id| fixture.node_of(id)).map_or_else(|| fixture.shown(), |target| target.rect);
    let points = sweep_points(&fixture, if area.is_positive() { area } else { fixture.shown() });
    hover_each(&mut fixture, story, &points, "over the story")
}

/// The sweep of one story at the top of a scrolling body: the body's scroll bar along its length, then across from the
/// bar onto the story.
fn sweep_hosted(story: &Story) -> Result<(), String> {
    let mut fixture = None;
    let made = catch_unwind(AssertUnwindSafe(|| fixture = Some(hosted_fixture(story))));
    let Some((mut fixture, host)) = fixture.filter(|_| made.is_ok()) else {
        return Err(format!("{}: showing the story in a scrolling body panicked", story.name));
    };
    let bars: Vec<Rect> =
        hit_shapes(&fixture).into_iter().filter(|(owner, part, _)| *owner == host && part.is_some()).map(|(_, _, rect)| rect).collect();
    let Some(bar) = bars.first().copied() else {
        return Err(format!("{}: the scrolling body around the story shows no scroll bar to hover", story.name));
    };
    let story_rect = root_target(&fixture).rect;
    let mut points: Vec<Pos2> = GRID.iter().map(|fy| Pos2::new(bar.center().x, bar.min.y + bar.height() * fy)).collect();
    // From the bar across its inner edge onto the story, at the story's height.
    let y = if story_rect.is_positive() { story_rect.center().y.clamp(bar.min.y, bar.max.y) } else { bar.center().y };
    for x in [bar.max.x - 1.0, bar.min.x + 1.0, bar.min.x - 1.0, bar.min.x - END_INSET] {
        points.push(Pos2::new(x, y));
    }
    hover_each(&mut fixture, story, &points, "over the scroll bar of the body around the story")
}

/// Hovering any point of a story, and the scroll bar of a body it sits in, fires no contract check.
fn the_pointer_anywhere_fires_no_check(subject: &Subject) -> Result<(), String> {
    let failures: Vec<String> = subject.stories.iter().flat_map(|story| [sweep_alone(story).err(), sweep_hosted(story).err()]).flatten().collect();
    if failures.is_empty() { Ok(()) } else { Err(failures.join("\n")) }
}

/// The room width sweep of one story: with the pointer resting on each of a few of its parts, the room narrows by a
/// few points a frame from the story's settled width and widens back, in the same fixture, so `parts` and `paint` run
/// at widths around the one where a slot drops.
fn width_sweep(story: &Story) -> Result<(), String> {
    let mut fixture = None;
    let made = catch_unwind(AssertUnwindSafe(|| fixture = Some(input_fixture(story))));
    let Some(mut fixture) = fixture.filter(|_| made.is_ok()) else {
        return Err(format!("{}: showing the story panicked", story.name));
    };
    let shown = fixture.shown();
    let width = shown.width().ceil().max(1.0);
    let height = crate::testing::fixture::Room::Panel.size().y.max(shown.height().ceil());
    let mut points = vec![root_target(&fixture).rect.center()];
    points.extend(shape_sample(&fixture));
    let points = evenly(points, budget(WIDTH_POINTS));
    checked(&mut fixture, story, &format!("a room of the story's width {width}"), |fixture| {
        fixture.room(Vec2::new(width, height)).settle();
    })?;
    for point in points {
        checked(&mut fixture, story, &format!("the pointer at {point:?}"), |fixture| {
            fixture.frame(vec![moved(point)]);
        })?;
        for step in WIDTH_STEPS {
            let room = Vec2::new((width + step).max(1.0), height);
            checked(&mut fixture, story, &format!("the pointer at {point:?} in a room of {room:?}"), |fixture| {
                fixture.room(room).frame(Vec::new());
            })?;
        }
    }
    Ok(())
}

/// A room that narrows and widens by a few points under a resting pointer fires no contract check.
fn a_room_change_under_the_pointer_fires_no_check(subject: &Subject) -> Result<(), String> {
    let failures: Vec<String> = subject.stories.iter().filter_map(|story| width_sweep(story).err()).collect();
    if failures.is_empty() { Ok(()) } else { Err(failures.join("\n")) }
}
