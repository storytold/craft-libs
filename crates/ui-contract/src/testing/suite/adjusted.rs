//! The adjusted looks: every open field of every style a story uses is changed alone, through the public `Adjust`, and
//! the component keeps the look whole. An app can set any of these fields, so what a component measures, where it places
//! its parts and what it draws read the same field.
//!
//! A story is shown unadjusted and settled, then with one field changed at a time. A field enlarged by as much as an app
//! would (`fields` has the steps) must not draw outside its component, cut or overlap text, or push content into the
//! padding, where the story did not without the change. Zero, a negative value and a huge one must neither panic nor
//! loop.
//!
//! A second case takes away every colour, line and ring of a style at once and tabs through the story: a stop that showed
//! the keyboard focus still does.
//!
//! What a check of drawings can't see is not covered: whether a press area follows a part an app enlarged (the kit
//! doesn't tell which drawing belongs to which part), how a focus ring an app changed looks, and a field of a type
//! `fields` doesn't know.

pub(crate) mod drawn;
pub(crate) mod fields;

use super::{ANY, Case, Subject, nodes, panic_text};
use crate::contract::Probe;
use crate::runtime::egui::fixture::{Drawn, PaintedText};
use crate::runtime::egui::widgets;
use crate::testing::fixture::Fixture;
use crate::testing::relations::inside;
use crate::testing::story::Story;
use craft_behavior::MotionMode;
use drawn::Run;
use egui::epaint::ColorMode;
use egui::{Key, Modifiers, Rect, Shape, Stroke, Vec2};
use fields::{Changed, How, Kind, Member, Seen};
use std::any::TypeId;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

pub(super) const CASES: &[Case] =
    &[Case::new("adjusted", ANY, every_open_field_is_read_whole), Case::new("adjusted-focus", ANY, the_focus_outlives_every_adjustment)];

/// A field whose doc states a limit the check would report: the style's name, the field's path and the reason. A finding
/// is no reason for a row.
const EXEMPT: &[(&str, &str, &str)] = &[
    ("AngleDialStyle", "needle_start", "a share of the needle's length, where the check takes its zero for a length"),
    ("FieldStyle", "text.role", "a field keeps its width, and its text scrolls inside it"),
    ("FieldStyle", "text.setting", "a field keeps its width, and its text scrolls inside it"),
    ("SelectStyle", "text.setting", "a fitted select is at most a field's length wide, and a longer text elides there"),
    ("SelectFaceStyle", "text.setting", "a fitted select is at most a field's length wide, and a longer text elides there"),
    ("NodeGraphStyle", "title.role", "the document places the notes and markers beside a backdrop's title"),
    ("NodeGraphStyle", "title.setting", "the document places the notes and markers beside a backdrop's title"),
];

/// The styles whose `metrics` doc says that the component draws over its whole rect, so padding only makes it larger: a
/// plot, a ruler, a lane, a colour field. A node stands here for its ports, which lie on its edge where the graph's wires
/// end. For them content in the padding is no finding.
const FILLS: &[&str] = &[
    "AngleDialStyle",
    "AngleGridStyle",
    "BalanceWheelStyle",
    "ClipLaneStyle",
    "ClipLauncherStyle",
    "ColorAreaStyle",
    "ColorDiscStyle",
    "ColorRampStyle",
    "ColorStripStyle",
    "ColorWarningChipStyle",
    "ColorWheelStyle",
    "ColumnBarStyle",
    "ColumnsPreviewStyle",
    "CommentRowStyle",
    "CompareSwatchStyle",
    "CurveGraphStyle",
    "CurvePreviewStyle",
    "EdgePickerStyle",
    "FontPreviewBannerStyle",
    "FontStyleRowStyle",
    "GradientBarStyle",
    "GraphEditorStyle",
    "HeaderTextStyle",
    "HistogramStyle",
    "LevelPlotStyle",
    "LevelsEditorStyle",
    "LinedScriptStyle",
    "LutPickerStyle",
    "MarkerStripStyle",
    "NavigatorStyle",
    "NodeStyle",
    "OverviewStyle",
    "PaintChipStyle",
    "ParagraphPreviewStyle",
    "PianoKeysStyle",
    "PinStyle",
    "PreviewStyle",
    "PreviewSwatchStyle",
    "PrintPreviewStyle",
    "ResponsePlotStyle",
    "SelectStyle",
    "SlipMonitorStyle",
    "StepLaneStyle",
    "StrokeButtonStyle",
    "SwatchStyle",
    "TextRulerStyle",
    "TimelineRulerStyle",
    "TipEllipseStyle",
    "TipStyle",
    "TransitionLaneStyle",
    "TreePickerStyle",
    "VectorscopeStyle",
    "VerticalRulerStyle",
    "WaveformStripStyle",
];

/// The room the stories are shown in: wide and high enough that a component whose field doubles gets what it asks for.
const ROOM: Vec2 = Vec2::new(1200.0, 900.0);

/// How much further out than without the change a drawing may reach: a rounding to pixels.
const SLACK: f32 = 1.0;

/// A component that lets this much of its drawing be cut unadjusted cuts there by design: a long text it scrolls, a
/// picture that fills it.
const CUT: f32 = 4.0;

/// How far two texts that were apart may run into each other: the ink of a line reaches a little past its box.
const TOUCH: f32 = 2.0;

/// How long the frames of one change may take. They take milliseconds; a loop that never ends collects shapes until the
/// machine is out of memory, so the wait is short.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long the frames of one change may take. With a function, that one tells when they never end, and the time does not
/// count.
type Limit = (Duration, Option<fn() -> bool>);

/// What a frame shows of a story under a change.
struct Shot {
    runs: Vec<Run>,
    /// The views that cut what they show by design: of the scroll regions and the canvases.
    views: Vec<Rect>,
    texts: Vec<PaintedText>,
}

/// A story in its fixture and what it shows without a change.
struct Shown<'a> {
    story: &'a Story,
    fixture: Fixture,
    base: Shot,
    styles: Vec<Seen>,
}

impl<'a> Shown<'a> {
    fn of(story: &'a Story) -> Self {
        let mut fixture = Fixture::story_scoped(story, fields::scope);
        // A loop animation keeps a story from settling, and its still form is drawn by code of its own.
        fixture.room(ROOM).motion(MotionMode::Reduced);
        let (base, styles) = fields::watch(|| shoot(&mut fixture, None));
        Shown { story, fixture, base, styles }
    }
}

/// Settles `fixture` under `changed` and reads what it shows.
fn shoot(fixture: &mut Fixture, changed: Option<Changed>) -> Shot {
    let ((), runs) = drawn::watch(|| {
        fields::with(changed, || {
            fixture.settle();
        });
    });
    let canvases = runs.iter().filter(|run| runs.iter().any(|control| control.on_canvas && control.parent == Some(run.id))).map(|run| run.rect);
    let views = widgets::scroll_regions(fixture.ctx()).into_iter().map(|region| region.view).chain(canvases).collect();
    Shot { runs, views, texts: fixture.texts().to_vec() }
}

/// An axis of a rect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Across,
    Down,
}

impl Axis {
    fn of(self, size: Vec2) -> f32 {
        match self {
            Axis::Across => size.x,
            Axis::Down => size.y,
        }
    }

    fn range(self, rect: Rect) -> egui::Rangef {
        match self {
            Axis::Across => rect.x_range(),
            Axis::Down => rect.y_range(),
        }
    }
}

impl Shot {
    fn run(&self, id: egui::Id) -> Option<&Run> {
        self.runs.iter().find(|run| run.id == id)
    }

    /// What of `shape` its component has to hold: all of it, but of what a view cuts by design the part the view shows.
    fn held(&self, shape: &Drawn) -> Option<Rect> {
        let view = self.views.iter().filter(|view| inside(shape.clip, **view)).min_by(|a, b| a.area().total_cmp(&b.area()));
        let Some(view) = view else { return Some(shape.rect) };
        let seen = shape.rect.intersect(*view);
        (seen.min.x <= seen.max.x && seen.min.y <= seen.max.y).then_some(seen)
    }

    /// How far the drawing of `run` reaches past each edge of its rect: left, right, top, bottom, each with the shape that
    /// reaches furthest.
    fn outside<'s>(&self, run: &'s Run) -> [(f32, Option<&'s Drawn>); 4] {
        let mut out = [(0.0_f32, None); 4];
        for shape in &run.shapes {
            let Some(rect) = self.held(shape) else { continue };
            let past = [run.rect.min.x - rect.min.x, rect.max.x - run.rect.max.x, run.rect.min.y - rect.min.y, rect.max.y - run.rect.max.y];
            for (out, past) in out.iter_mut().zip(past) {
                if past - shape.overshoot > out.0 {
                    *out = (past - shape.overshoot, Some(shape));
                }
            }
        }
        out
    }

    /// The component that has to make room for what `run` lacks along `axis`: `run` where it got the size it measured,
    /// else the nearest component around it that got its own and gave its child less. `None` where every one of them got
    /// less or fills the window, for the room is too small. A component that measures nothing takes the size it is given.
    fn lacking<'s>(&'s self, run: &'s Run, axis: Axis) -> Option<&'s Run> {
        let mut at = run;
        loop {
            if axis.of(at.rect.size()) + SLACK >= axis.of(ROOM) {
                return None;
            }
            if axis.of(at.asked) > 0.0 && axis.of(at.rect.size()) + SLACK >= axis.of(at.asked) {
                return Some(at);
            }
            at = self.run(at.parent?)?;
        }
    }
}

/// The name of a type without its module path and arguments.
fn short(name: &str) -> &str {
    let path = name.split('<').next().unwrap_or(name);
    path.rsplit("::").next().unwrap_or(path)
}

/// `run`, and the component that gave it too little.
fn blame(run: &Run, at: &Run) -> String {
    if run.id == at.id {
        return short(run.name).to_owned();
    }
    format!("{} (measured {}, shown in {} by {})", short(run.name), run.asked, run.rect.size(), short(at.name))
}

/// `shape` in a message.
fn named(shape: &Drawn) -> String {
    match &shape.text {
        Some((text, _)) => format!("`{text}`"),
        None => format!("a shape of {:.0} by {:.0}", shape.rect.width(), shape.rect.height()),
    }
}

/// A component whose drawing reaches further outside it than without the change.
fn draws_outside(base: &Shot, now: &Shot) -> Option<String> {
    const EDGES: [(&str, Axis); 4] = [("left", Axis::Across), ("right", Axis::Across), ("top", Axis::Down), ("bottom", Axis::Down)];
    // What lies on a canvas is drawn where the document has it, whatever rect its component was given.
    now.runs.iter().filter(|run| !run.on_canvas).find_map(|run| {
        let before = base.run(run.id)?;
        let (before, after) = (base.outside(before), now.outside(run));
        EDGES.iter().zip(before.into_iter().zip(after)).find_map(|((edge, axis), ((before, _), (after, shape)))| {
            let at = (before <= CUT && after > before + SLACK).then(|| now.lacking(run, *axis)).flatten()?;
            let shape = named(shape?);
            Some(format!("outside: {} draws {shape} {after:.1} past its {edge}, {before:.1} without the change", blame(run, at)))
        })
    })
}

/// The `nth` of the runs of the same text in `texts` that the run at `at` of `all` is.
fn same<T>(all: &[T], at: usize, texts: &[T], text: impl Fn(&T) -> &str) -> Option<usize> {
    let wanted = text(&all[at]);
    let nth = all[..at].iter().filter(|other| text(other) == wanted).count();
    texts.iter().enumerate().filter(|(_, other)| text(other) == wanted).nth(nth).map(|(index, _)| index)
}

/// A text that was whole and is elided, in a component that has the room it asked for. The component is as wide as its
/// texts make it: it grew with the change, or it was as wide as this text. Another one has a width of its own and cuts what
/// is longer.
fn cuts_text(base: &Shot, now: &Shot) -> Option<String> {
    now.texts.iter().enumerate().filter(|(_, run)| run.elided).find_map(|(at, text)| {
        let before = &base.texts[same(&now.texts, at, &base.texts, |run| &run.text)?];
        let holds = |run: &&Run| {
            let mut lines = run.shapes.iter().filter_map(|shape| shape.text.as_ref()).map(|(_, lines)| *lines);
            lines.any(|lines| inside(lines, text.rect) && inside(text.rect, lines))
        };
        let run = now.runs.iter().filter(holds).min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))?;
        let was = base.run(run.id)?;
        let follows = run.asked.x > was.asked.x + SLACK || was.content.width() - before.rect.width() <= SLACK;
        let at = (!before.elided && follows).then(|| now.lacking(run, Axis::Across)).flatten()?;
        Some(format!("cut: {} elides `{}`", blame(run, at), text.text))
    })
}

/// The texts `run` shows, with the rect each is seen in.
fn seen_texts<'s>(shot: &Shot, run: &'s Run) -> Vec<(&'s str, Rect)> {
    let texts = run.shapes.iter().filter_map(|shape| Some((shape.text.as_ref()?.0.as_str(), shot.held(shape)?.intersect(shape.clip))));
    texts.filter(|(text, rect)| !text.trim().is_empty() && rect.is_positive()).collect()
}

/// How far two rects run into each other, along the axis they do so least.
fn overlap(a: Rect, b: Rect) -> f32 {
    let both = a.intersect(b);
    both.width().min(both.height())
}

/// Two texts of a component that were apart and lie on each other.
fn runs_texts_together(base: &Shot, now: &Shot) -> Option<String> {
    now.runs.iter().rev().find_map(|run| {
        let before = seen_texts(base, base.run(run.id)?);
        let after = seen_texts(now, run);
        (0..after.len()).find_map(|first| {
            (first + 1..after.len()).filter(|second| overlap(after[first].1, after[*second].1) > TOUCH).find_map(|second| {
                let was = |at: usize| same(&after, at, &before, |(text, _)| text).map(|at| before[at].1);
                let apart = overlap(was(first)?, was(second)?) <= 0.0;
                apart.then(|| format!("overlap: {} draws `{}` over `{}`", short(run.name), after[second].0, after[first].0))
            })
        })
    })
}

/// A part that stood inside the padding of a component with the style `style` and does not since one edge of the padding
/// grew. What reaches from edge to edge is the component's ground, not its content.
fn enters_padding(style: TypeId, base: &Shot, now: &Shot) -> Option<String> {
    now.runs.iter().filter(|run| run.style == style).find_map(|run| {
        let before = base.run(run.id)?;
        if before.shapes.len() != run.shapes.len() {
            return None;
        }
        [Axis::Across, Axis::Down].into_iter().find_map(|axis| {
            let (was_room, room) = (axis.range(before.content), axis.range(run.content));
            let whole = axis.range(before.rect);
            let deepest = before.shapes.iter().zip(&run.shapes).filter_map(|(was, shape)| {
                let (was, is) = (axis.range(base.held(was)?), axis.range(now.held(shape)?));
                let ground = was.min <= whole.min + SLACK && was.max >= whole.max - SLACK;
                let stood = was.min >= was_room.min - SLACK && was.max <= was_room.max + SLACK;
                (stood && !ground).then(|| (room.min - is.min).max(is.max - room.max)).map(|deep| (deep, shape))
            });
            let (deep, shape) = deepest.max_by(|a, b| a.0.total_cmp(&b.0))?;
            let at = (deep > SLACK).then(|| now.lacking(run, axis)).flatten()?;
            Some(format!("padding: {} draws {} {deep:.1} into its padding", blame(run, at), named(shape)))
        })
    })
}

/// What is wrong with `now`, which shows what `base` does after `member` of `style` was enlarged.
fn judge(style: &Seen, member: Member, base: &Shot, now: &Shot) -> Vec<String> {
    let pads = member.kind == Kind::Edge && !FILLS.contains(&style.short());
    let padding = pads.then(|| enters_padding(style.style, base, now)).flatten();
    [draws_outside(base, now), cuts_text(base, now), runs_texts_together(base, now), padding].into_iter().flatten().collect()
}

/// A change to try on a story.
#[derive(Clone, Copy)]
struct Try {
    style: usize,
    member: Member,
    how: How,
}

/// The failures of one type, one per field and kind of failure.
struct Failures {
    /// What ends a change.
    limit: Limit,
    lines: Vec<String>,
    known: HashSet<(TypeId, Member, String)>,
}

impl Failures {
    fn add(&mut self, story: &Story, style: &Seen, change: Try, what: &str) {
        let class = what.split(':').next().unwrap_or(what).to_owned();
        if self.known.insert((style.style, change.member, class)) {
            self.lines.push(format!("{}: {}.{} {}: {what}", story.name, style.short(), change.member, change.how));
        }
    }
}

/// How many changes the gate tries on a type: a few of each kind, spread over its fields. The full run tries all.
const LOOKS_AT_GATE: usize = 3;
const EXTREMES_AT_GATE: usize = 1;

/// At most `most` of `all`, spread evenly from a place that `name` picks, so types with the same fields try others.
fn spread(all: Vec<Try>, most: usize, name: &str) -> Vec<Try> {
    let first = name.bytes().fold(0_usize, |sum, byte| sum.wrapping_mul(31).wrapping_add(usize::from(byte)));
    let count = all.len();
    if count <= most { all } else { (0..most).map(|nth| all[(first + nth * count / most) % count]).collect() }
}

impl Shown<'_> {
    /// Every member of the styles `wanted` takes, but the exempt ones.
    fn members(&self, wanted: impl Fn(&Seen, Member) -> bool) -> Vec<(usize, Member)> {
        let exempt = |style: &Seen, member: Member| EXEMPT.iter().any(|(name, path, _)| *name == style.short() && *path == member.to_string());
        let styles = self.styles.iter().enumerate();
        let all = styles.flat_map(|(index, style)| style.members.iter().map(move |&member| (index, member)));
        all.filter(|(index, member)| wanted(&self.styles[*index], *member) && !exempt(&self.styles[*index], *member)).collect()
    }
}

/// The styles of the type's own component in `shown`: a story of it also shows others, inside it and beside it.
fn own_styles(subject: &Subject, shown: &Shown<'_>) -> HashSet<TypeId> {
    shown.base.runs.iter().filter(|run| run.name == subject.probe.type_name()).map(|run| run.style).collect()
}

/// The case: see the module.
fn every_open_field_is_read_whole(subject: &Subject) -> Result<(), String> {
    check(subject, (PATIENCE, None), nodes::samples_repeats())
}

/// The case in full over one story of the type `probe` describes. A change whose frames take longer than `patience` ends
/// the process.
pub fn adjusted_case(probe: &Probe, story: &Story, patience: Duration) -> Result<(), String> {
    check(&Subject::new(probe, vec![*story], true), (patience, None), false)
}

/// [`adjusted_case`] without a time limit, for a component that can tell that its loop does not end. A thread asks `stuck`
/// while the frames of a change run, and ends the process with the name of that change once `stuck` says that they never
/// end. The thread watches every case of the process, so `stuck` returns at once and waits for nothing.
pub fn adjusted_case_until(probe: &Probe, story: &Story, stuck: fn() -> bool) -> Result<(), String> {
    check(&Subject::new(probe, vec![*story], true), (PATIENCE, Some(stuck)), false)
}

fn check(subject: &Subject, limit: Limit, sampled: bool) -> Result<(), String> {
    let mut failures = Failures { limit, lines: Vec::new(), known: HashSet::new() };
    let mut parts = HashSet::new();
    let mut unseen: HashMap<Member, bool> = HashMap::new();
    let mut skipped = BTreeSet::new();
    let stories = if sampled { &subject.stories[..subject.stories.len().min(1)] } else { &subject.stories[..] };
    for (nth, story) in stories.iter().enumerate() {
        let mut shown = Shown::of(story);
        let own = own_styles(subject, &shown);
        // The type's own fields change in every story of it. Those of the parts it shows change once, for their own types
        // have stories of their own.
        let looks = shown.members(|style, member| own.contains(&style.style) || (!sampled && !parts.contains(&(style.style, member))));
        let looks = looks.iter().flat_map(|&(style, member)| member.kind.looks().iter().map(move |&how| Try { style, member, how }));
        parts.extend(shown.members(|_, _| true).into_iter().map(|(style, member)| (shown.styles[style].style, member)));
        // A loop or a panic can hide in the one story that draws a part. The largest value draws most, so every third story takes it.
        let values = shown.members(|style, _| own.contains(&style.style));
        let extremes = values.iter().flat_map(|&(style, member)| {
            member.kind.extremes().iter().filter(move |how| **how != How::Huge || nth % 3 == 0).map(move |&how| Try { style, member, how })
        });
        let (mut looks, mut extremes): (Vec<Try>, Vec<Try>) = (looks.collect(), extremes.collect());
        if sampled {
            let name = subject.probe.type_name();
            (looks, extremes) = (spread(looks, LOOKS_AT_GATE, name), spread(extremes, EXTREMES_AT_GATE, name));
        }
        looks.into_iter().for_each(|change| look(&mut shown, change, &mut failures));
        extremes.into_iter().for_each(|change| extreme(&mut shown, change, &mut failures));
        if !sampled {
            changes_nothing(story, &own, limit, &mut unseen);
            skipped.extend(shown.styles.iter().filter(|style| own.contains(&style.style)).flat_map(|style| style.skipped.iter().copied()));
        }
    }
    let mut dead: Vec<String> = unseen.iter().filter(|(_, seen)| !**seen).map(|(member, _)| member.to_string()).collect();
    if !dead.is_empty() {
        dead.sort();
        eprintln!("note: {}: no story's picture shows a change of {}", subject.probe.type_name(), dead.join(", "));
    }
    if !skipped.is_empty() {
        let skipped = skipped.into_iter().collect::<Vec<_>>().join(", ");
        eprintln!("note: {}: fields of a type this check doesn't know: {skipped}", subject.probe.type_name());
    }
    if failures.lines.is_empty() { Ok(()) } else { Err(failures.lines.join("\n")) }
}

/// How many stops of a story the focus case tabs to: at the gate, and in the full run.
const STOPS: [usize; 2] = [1, 12];

/// The case: a stop that shows the keyboard focus still shows it when an adjustment took away every cue of a style.
///
/// It takes any difference for the focus, the caret and the selection of a text field included, so it can't tell that a
/// field lost its edge.
fn the_focus_outlives_every_adjustment(subject: &Subject) -> Result<(), String> {
    let sampled = nodes::samples_repeats();
    let [few, all] = STOPS;
    let (stories, stops) = if sampled { (&subject.stories[..subject.stories.len().min(1)], few) } else { (&subject.stories[..], all) };
    let lost = stories.iter().flat_map(|story| lost_focus(subject, story, stops)).collect::<Vec<_>>();
    if lost.is_empty() { Ok(()) } else { Err(lost.join("\n")) }
}

/// The styles of the type's own that leave a stop of `story` without a visible focus once they are wiped.
fn lost_focus(subject: &Subject, story: &Story, stops: usize) -> Vec<String> {
    let shown = Shown::of(story);
    let own = own_styles(subject, &shown);
    let (rest, focused) = tabbed(story, None, stops);
    if focused.iter().all(|picture| *picture == rest) {
        return Vec::new();
    }
    let styles = shown.styles.iter().filter(|style| own.contains(&style.style));
    let lost = styles.filter_map(|style| {
        let (bare, wiped) = tabbed(story, Some(style.wiped()), stops);
        let stop = focused.iter().zip(&wiped).position(|(focused, wiped)| *focused != rest && *wiped == bare)?;
        Some(format!("{}: nothing shows the keyboard focus on stop {} once an adjustment cleared {}", story.name, stop + 1, style.short()))
    });
    lost.collect()
}

/// What `story` shows under `changed` without the focus, and with it on each of its first `stops` stops.
fn tabbed(story: &Story, changed: Option<Changed>, stops: usize) -> (Vec<Shape>, Vec<Vec<Shape>>) {
    fields::with(changed, || {
        let mut fixture = Fixture::story_scoped(story, fields::scope);
        fixture.room(ROOM).motion(MotionMode::Reduced).settle();
        let rest = visible(&mut fixture);
        let focused = (0..stops).map(|_| visible(fixture.key(Key::Tab, Modifiers::NONE).settle())).collect();
        (rest, focused)
    })
}

/// The shapes of a frame of `fixture` that show: neither clear nor without a width.
fn visible(fixture: &mut Fixture) -> Vec<Shape> {
    let shows = |stroke: &Stroke| stroke.width > 0.0 && stroke.color.a() > 0;
    let shapes = fixture.frame_shapes().into_iter().map(|mut shape| {
        if let Shape::Rect(rect) = &mut shape
            && !shows(&rect.stroke)
        {
            rect.stroke = Stroke::NONE;
        }
        shape
    });
    let seen = |shape: &Shape| match shape {
        Shape::Noop => false,
        Shape::Rect(rect) => rect.fill.a() > 0 || rect.stroke != Stroke::NONE || rect.brush.is_some(),
        Shape::LineSegment { stroke, .. } => shows(stroke),
        Shape::Circle(circle) => circle.fill.a() > 0 || shows(&circle.stroke),
        Shape::Path(path) => path.fill.a() > 0 || !matches!(path.stroke.color, ColorMode::Solid(color) if color.a() == 0),
        Shape::Mesh(mesh) => mesh.vertices.iter().any(|vertex| vertex.color.a() > 0),
        _ => true,
    };
    shapes.filter(seen).collect()
}

/// Tries the enlarged field `change` on `shown`.
fn look(shown: &mut Shown<'_>, change: Try, failures: &mut Failures) {
    let style = shown.styles[change.style].clone();
    let changed = style.adjustment(change.member, change.how);
    let wrong = guarded(shown, failures.limit, (&style, change), |shown| {
        let now = shoot(&mut shown.fixture, Some(changed));
        judge(&style, change.member, &shown.base, &now)
    });
    // A story keeps what earlier changes left behind (a scroll position, a split's share), so a finding counts when the
    // change alone gives it.
    let wrong = match wrong {
        Ok(found) if !found.is_empty() => {
            *shown = Shown::of(shown.story);
            guarded(shown, failures.limit, (&style, change), |shown| {
                let now = shoot(&mut shown.fixture, Some(changed));
                judge(&style, change.member, &shown.base, &now)
            })
        }
        other => other,
    };
    match wrong {
        Ok(found) => found.iter().for_each(|what| failures.add(shown.story, &style, change, what)),
        Err(what) => {
            failures.add(shown.story, &style, change, &what);
            *shown = Shown::of(shown.story);
        }
    }
}

/// Tries the value `change` sets on `shown`.
fn extreme(shown: &mut Shown<'_>, change: Try, failures: &mut Failures) {
    let style = shown.styles[change.style].clone();
    let changed = style.adjustment(change.member, change.how);
    let wrong = guarded(shown, failures.limit, (&style, change), |shown| {
        fields::with(Some(changed), || {
            shown.fixture.frame(Vec::new());
        });
    });
    if let Err(what) = wrong {
        failures.add(shown.story, &style, change, &what);
        *shown = Shown::of(shown.story);
    }
}

/// Notes in `seen` which members of the type's own styles `story`'s picture shows a change of.
fn changes_nothing(story: &Story, own: &HashSet<TypeId>, limit: Limit, seen: &mut HashMap<Member, bool>) {
    let mut shown = Shown::of(story);
    shown.fixture.record_paint().frame(Vec::new());
    let base = (shown.fixture.shown(), shown.fixture.picture());
    let styles: Vec<(usize, Seen)> = shown.styles.iter().cloned().enumerate().filter(|(_, style)| own.contains(&style.style)).collect();
    for (at, style) in &styles {
        for &member in &style.members {
            let seen = seen.entry(member).or_insert(false);
            if *seen {
                continue;
            }
            let how = match member.kind {
                Kind::Role => How::Up(1),
                Kind::Setting => How::Loud,
                Kind::Size | Kind::Edge => How::Huge,
                Kind::Corners | Kind::Ink | Kind::Switch => How::Other,
            };
            let changed = style.adjustment(member, how);
            let picture = guarded(&mut shown, limit, (style, Try { style: *at, member, how }), |shown| {
                fields::with(Some(changed), || shown.fixture.settle().picture())
            });
            *seen = picture.is_ok_and(|picture| (shown.fixture.shown(), picture) != base);
        }
    }
}

/// Runs `f`, which shows `shown` under `change`: a panic is an error, and a loop ends the process.
fn guarded<R>(shown: &mut Shown<'_>, limit: Limit, (style, change): (&Seen, Try), f: impl FnOnce(&mut Shown<'_>) -> R) -> Result<R, String> {
    let _watch = watchdog::Watch::over(limit, format!("{}: {}.{} {}", shown.story.name, style.name, change.member, change.how));
    catch_unwind(AssertUnwindSafe(|| f(shown))).map_err(|payload| format!("panic: {}", panic_text(payload)))
}

/// Ends the process when a change keeps a story from ending its frame: a loop in a component can't be stopped, and a test
/// run that never ends says nothing.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod watchdog {
    use super::Limit;
    use std::sync::{Mutex, MutexGuard, Once, PoisonError};
    use std::time::Duration;

    /// How often the watch looks. A change's time is counted in looks, so a process that was stopped loses none of it.
    const LOOK: Duration = Duration::from_millis(250);

    /// A running change.
    struct Running {
        id: u64,
        /// What is left of its limit.
        limit: Limit,
        what: String,
    }

    static OPEN: Mutex<Vec<Running>> = Mutex::new(Vec::new());
    static STARTED: Once = Once::new();

    fn open() -> MutexGuard<'static, Vec<Running>> {
        OPEN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks once at the changes that run, and gives one whose frames do not end.
    fn endless(open: &mut [Running]) -> Option<&str> {
        for change in open.iter_mut() {
            change.limit.0 = change.limit.0.saturating_sub(LOOK);
        }
        let ended = |(left, stuck): Limit| stuck.map_or(left.is_zero(), |stuck| stuck());
        open.iter().find(|change| ended(change.limit)).map(|change| change.what.as_str())
    }

    /// A change that runs, until it drops.
    pub(super) struct Watch(u64);

    impl Watch {
        pub(super) fn over(limit: Limit, what: String) -> Watch {
            STARTED.call_once(|| {
                std::thread::spawn(|| {
                    loop {
                        std::thread::sleep(LOOK);
                        if let Some(what) = endless(&mut open()) {
                            eprintln!("the suite's adjusted looks: a frame did not end: {what}");
                            std::process::exit(101);
                        }
                    }
                });
            });
            let mut open = open();
            let id = open.iter().map(|change| change.id + 1).max().unwrap_or_default();
            open.push(Running { id, limit, what });
            Watch(id)
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            open().retain(|change| change.id != self.0);
        }
    }

    /// A change with a time is named at the look that uses it up, and one with a function only when that says so.
    #[crate::testing::trial]
    fn a_change_is_named_once_its_frames_do_not_end() {
        let change = |limit: Limit, what: &str| Running { id: 0, limit, what: what.to_owned() };
        let timed = || change((LOOK * 3, None), "timed");
        let mut open = [change((LOOK, Some(|| false)), "goes on"), timed()];
        for look in 1..3 {
            assert_eq!(endless(&mut open), None, "look {look}");
        }
        assert_eq!(endless(&mut open), Some("timed"));
        assert_eq!(endless(&mut [timed(), change((LOOK * 3, Some(|| true)), "stuck")]), Some("stuck"));
        assert_eq!(endless(&mut []), None);
    }
}

#[cfg(target_arch = "wasm32")]
mod watchdog {
    /// Nothing watches where there are no threads.
    pub(super) struct Watch;

    impl Watch {
        pub(super) fn over(_: super::Limit, _: String) -> Watch {
            Watch
        }
    }
}
