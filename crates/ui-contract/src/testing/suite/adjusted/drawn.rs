//! What each component drew in its run: the pipeline notes every real run of a component here while the check watches.

use crate::contract::steps::next_shape;
use crate::runtime::egui::areas::Layer;
use crate::runtime::egui::fixture::{Drawn, drawn_since};
use craft_behavior::Insets;
use egui::{Id, Rect, Ui, Vec2};
use std::any::TypeId;
use std::cell::RefCell;

/// One run of a component.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub id: Id,
    /// The component's type name.
    pub name: &'static str,
    /// The type of its style.
    pub style: TypeId,
    /// The component is a canvas control.
    pub on_canvas: bool,
    /// The component it was shown in.
    pub parent: Option<Id>,
    /// Where it was shown.
    pub rect: Rect,
    /// The size it measured, before the room it was offered capped it and its place gave it another.
    pub asked: Vec2,
    /// The room its padding takes inside `rect`, the edges left and right.
    pub content: Rect,
    /// What it and the components in it drew, in paint order.
    pub shapes: Vec<Drawn>,
}

#[derive(Default)]
struct Log {
    open: Vec<Id>,
    runs: Vec<Run>,
}

thread_local! {
    static LOG: RefCell<Option<Log>> = const { RefCell::new(None) };
}

/// Runs `f` and returns the last run in it of each component, by id. A memoized component runs once for a change and
/// is replayed after it, so its run is not one of the last frame.
pub(super) fn watch<R>(f: impl FnOnce() -> R) -> (R, Vec<Run>) {
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            LOG.with(|log| log.borrow_mut().take());
        }
    }
    let _stop = Stop;
    LOG.with(|log| *log.borrow_mut() = Some(Log::default()));
    let result = f();
    (result, LOG.with(|log| log.borrow_mut().take()).map(|log| log.runs).unwrap_or_default())
}

/// A component whose run began, until it drops.
pub(crate) struct Open {
    id: Id,
    layer: Layer,
    from: usize,
}

impl Drop for Open {
    fn drop(&mut self) {
        LOG.with(|log| {
            if let Some(log) = log.borrow_mut().as_mut() {
                log.open.pop();
            }
        });
    }
}

/// Begins the run of the component `id` in `ui`; `None` while nothing watches and in a run that paints nothing.
pub(crate) fn open(ui: &Ui, id: Id) -> Option<Open> {
    LOG.with(|log| {
        let mut log = log.borrow_mut();
        let log = log.as_mut()?;
        if ui.is_sizing_pass() || crate::runtime::measure::active(ui.ctx()) {
            return None;
        }
        log.open.push(id);
        Some(Open { id, layer: ui.layer_id(), from: next_shape(ui) })
    })
}

/// What the pipeline tells of the run that ends.
pub(crate) struct Ended {
    pub name: &'static str,
    pub style: TypeId,
    pub on_canvas: bool,
    pub rect: Rect,
    pub asked: Vec2,
    pub padding: Insets,
    pub rtl: bool,
}

/// Ends the run `open` began.
pub(crate) fn close(open: Option<Open>, ui: &Ui, ended: Ended) {
    let Some(open) = open.filter(|open| open.layer == ui.layer_id()) else { return };
    let shapes = drawn_since(ui, open.from);
    let Ended { name, style, on_canvas, rect, asked, padding, rtl } = ended;
    let content = craft_behavior::Flow::new(rect, rtl).inset(padding);
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            let parent = log.open.iter().rev().nth(1).copied();
            let run = Run { id: open.id, name, style, on_canvas, parent, rect, asked, content, shapes };
            match log.runs.iter_mut().find(|known| known.id == open.id) {
                Some(known) => *known = run,
                None => log.runs.push(run),
            }
        }
    });
}
