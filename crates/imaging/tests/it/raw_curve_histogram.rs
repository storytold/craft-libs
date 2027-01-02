//! RAW Develop's Curve section: its graph draws the picture's histogram behind the curve, from the counts the scope
//! shows (photocraft#27535).
//!
//! Each trial opens the window once, which takes most of its time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::scopes::ClippingMask;
use craft_imaging::ui::raw_develop::{RawDevelopSource, RawDevelopWorkspace, RawPreviewRequest, RawTarget};
use craft_imaging::ui::scopes::{ScopeFrame, ScopeReadout};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_imaging::ui::{ChannelColor, HistogramSet, ScopeChannel};
use craft_ui::canvas::RasterSource;
use craft_ui::dialog::{DialogHost, HostedWorkspace};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::pending::Job;
use craft_ui::style::DataChannel;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, pos2};

use super::raw_develop::{Source, fixture, open};

/// The levels the counts of the trials' pictures peak at: the developed picture's after a first and after a second
/// develop, and the before picture's.
const SHADOWS: usize = 64;
const HIGHLIGHTS: usize = 192;
const BEFORE: usize = 128;
/// The level the red channel's counts peak at, which is none of the composite's: a graph that drew another channel
/// than the composite would show it.
const RED: usize = 240;

/// Counts that peak at `level` and fall to nothing forty levels beside it.
fn hill(level: usize) -> [u32; 256] {
    std::array::from_fn(|at| 40_u32.saturating_sub(at.abs_diff(level) as u32))
}

/// The app's side: the pictures of the workspace's other trials, and a scope that hands the counts of the develop
/// the trial says is done.
struct Counted {
    pictures: Arc<Source>,
    /// The level the developed picture's counts peak at; `None` until the first develop is done.
    developed: Mutex<Option<usize>>,
}

impl Counted {
    fn new() -> Arc<Self> {
        Arc::new(Counted { pictures: Source::new(), developed: Mutex::new(None) })
    }

    /// A develop is done: the developed picture's counts peak at `level` from now on.
    fn develop_done(&self, level: usize) {
        *self.developed.lock().unwrap() = Some(level);
    }
}

impl RawDevelopSource for Counted {
    fn after(&self) -> &dyn RasterSource {
        self.pictures.after()
    }

    fn before(&self) -> &dyn RasterSource {
        self.pictures.before()
    }

    fn develop(&self, request: &RawPreviewRequest) -> Job<PreviewDone, String> {
        self.pictures.develop(request)
    }

    fn auto(&self, settings: &RawDevelopSettings) -> RawDevelopSettings {
        self.pictures.auto(settings)
    }

    fn scope(&self, before: bool, _: bool, _: Option<[f64; 2]>, show: &mut dyn FnMut(Option<ScopeFrame<'_>>)) {
        let Some(developed) = *self.developed.lock().unwrap() else { return show(None) };
        let composite = hill(if before { BEFORE } else { developed });
        let red = hill(RED);
        let channels = [
            ScopeChannel::new("rgb", "RGB", ChannelColor::Channel(DataChannel::Luma), &composite, false),
            ScopeChannel::new("red", "Red", ChannelColor::Channel(DataChannel::Red), &red, true),
        ];
        show(Some(ScopeFrame::histogram(HistogramSet::new(&channels))));
    }

    fn clipping(&self) -> Option<(Arc<ClippingMask>, Revision)> {
        self.pictures.clipping()
    }

    fn sample(&self, at: [f64; 2], before: bool, lab: bool) -> Option<ScopeReadout> {
        self.pictures.sample(at, before, lab)
    }

    fn has_selection(&self) -> bool {
        self.pictures.has_selection()
    }
}

/// The workspace over `source`, with its Curve section opened.
fn opened(target: RawTarget, source: &Arc<Counted>) -> Fixture {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(target)), source.clone()));
    fixture.idle(10);
    let tree = fixture.tree();
    let section = fixture.by_role(Role::BUTTON).into_iter().find(|part| tree.name_of(part.node) == Some("Curve")).expect("the Curve section");
    fixture.click(&section).idle(2);
    fixture
}

/// The plot of the curve graph. The curve is the unchanged one: its two end points, the only parts of their role in
/// the window, stand in the plot's lower start corner and its upper end corner.
fn plot(fixture: &Fixture) -> Rect {
    let mut points: Vec<_> = fixture.by_role(Role::GRAPHICS_OBJECT).into_iter().map(|point| point.center()).collect();
    points.sort_by(|a, b| a.x.total_cmp(&b.x));
    let [first, last] = points[..] else { panic!("the unchanged curve shows its two end points: {points:?}") };
    Rect::from_min_max(pos2(first.x, last.y), pos2(last.x, first.y))
}

/// The level at which the histogram behind the curve is tallest in one more frame, or `None` when the graph draws no
/// histogram. The histogram is the one mesh of more than a rectangle that lies inside the plot.
fn histogram_peak(fixture: &mut Fixture) -> Option<f32> {
    let shapes = fixture.frame_shapes();
    let plot = plot(fixture);
    // The end points' nodes calibrate the plot to a point.
    let inside = plot.expand(1.0);
    let mut meshes = shapes.iter().filter_map(|shape| match shape {
        Shape::Mesh(mesh) if mesh.vertices.len() > 4 && mesh.vertices.iter().all(|vertex| inside.contains(vertex.pos)) => Some(mesh),
        _ => None,
    });
    let mesh = meshes.next()?;
    assert!(meshes.next().is_none(), "the graph draws one histogram");
    let top = mesh.vertices.iter().min_by(|a, b| a.pos.y.total_cmp(&b.pos.y))?;
    // A histogram draws each of its 256 counts at the middle of its slot.
    Some((top.pos.x - plot.left()) / plot.width() * 256.0 - 0.5)
}

/// Whether `peak` is the level `level`, as near as the plot is known: a point of the graph is about a level.
fn peaks_at(peak: Option<f32>, level: usize) -> bool {
    peak.is_some_and(|peak| (peak - level as f32).abs() < 4.0)
}

#[trial]
fn the_curve_graph_draws_the_composite_counts_the_scope_shows_and_follows_each_develop() {
    let source = Counted::new();
    let mut fixture = opened(RawTarget::Filter, &source);
    assert_eq!(histogram_peak(&mut fixture), None, "before the first develop is done the graph shows its grid and the curve alone");

    source.develop_done(SHADOWS);
    let peak = histogram_peak(&mut fixture);
    assert!(peaks_at(peak, SHADOWS), "the graph draws the composite's counts, which peak at {SHADOWS}, in the pass that gets them: {peak:?}");

    source.develop_done(HIGHLIGHTS);
    let peak = histogram_peak(&mut fixture);
    assert!(peaks_at(peak, HIGHLIGHTS), "the counts of a new develop, which peak at {HIGHLIGHTS}, take their place: {peak:?}");
}

#[trial]
fn the_curve_graph_keeps_the_histogram_of_the_picture_shown_while_the_scope_floats() {
    let source = Counted::new();
    source.develop_done(SHADOWS);
    let mut fixture = opened(RawTarget::OpenRaw, &source);
    let float = fixture.by_label("Float").expect("the docked scope offers Float");
    fixture.click(&float).idle(2);
    assert!(fixture.by_label("Dock").is_some(), "the scope floats in its own window");
    let peak = histogram_peak(&mut fixture);
    assert!(peaks_at(peak, SHADOWS), "the column has no scope now and still draws the developed picture's counts: {peak:?}");

    let before = fixture.by_label("Show Before").expect("the Show Before button under the preview");
    fixture.click(&before);
    let peak = histogram_peak(&mut fixture);
    assert!(peaks_at(peak, BEFORE), "with Show Before on the graph draws the before picture's counts, as the floating scope does: {peak:?}");
}
