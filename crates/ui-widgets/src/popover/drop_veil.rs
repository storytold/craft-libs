//! `DropVeil` (8.4, 12.4): a container over its body that takes files dragged in from the OS. While files hover it
//! dims the body, frames it and shows a card with the label; a drop is reported in the output.

use crate::contract::{
    Accessible as _, Common, Component, Container, ContainerProps, Cx, DropMark, DropOperation, Inner, NoValue, OsFile, OsFiles, Outcome, Pad,
    PaintUi, PartsCx, Pointer as _, Politeness, Props as _, Remember as _, Role, ShowContainer, Sizing, WindowDropTarget, WordSetCx as _,
};
use crate::display::StatusCard;
use crate::runtime::drag;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Corners, StyleCx, SurfaceKind};
use craft_behavior::{Metrics, Proposal, Sense};
use egui::{Rect, Response, Ui};
use std::sync::{Arc, Mutex, PoisonError};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a drop veil: the scrim comes from the surface kind; the card is a child.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DropVeilStyle {
    /// The padding around the content the veil covers, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// What a drop veil reports: its response and the files dropped on it in this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct DropVeilOutput {
    /// The veil's response.
    pub response: Response,
    /// The files dropped anywhere in the window in this pass.
    pub dropped: Option<OsFiles>,
}

impl Outcome for DropVeilOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Which of the files the OS drags a window target takes ([`WholeWindow::accepting`]).
type FileFilter = Arc<dyn Fn(&OsFile) -> bool + Send + Sync>;

/// The accepting side of a veil: by default any files, anywhere in the window, by any operation, and none while a
/// modal layer holds input. Other containers that report the files nothing else in their window took use it too.
#[derive(Clone)]
pub struct WholeWindow {
    rect: Rect,
    positional: bool,
    marked: bool,
    under_modal: bool,
    fallback: bool,
    accepting: Option<FileFilter>,
}

impl WholeWindow {
    /// A target over the window, marked with `rect` while files hover.
    pub fn new(rect: Rect) -> Self {
        WholeWindow { rect, positional: false, marked: true, under_modal: false, fallback: false, accepting: None }
    }

    /// Waits for the pointer so a more specific target can take the drop at that position.
    #[must_use]
    pub fn positional(mut self) -> Self {
        self.positional = true;
        self
    }

    /// Shows no mark while files hover: for a window whose only drop target is this one, where an outline round the
    /// whole window would say nothing.
    #[must_use]
    pub fn unmarked(mut self) -> Self {
        self.marked = false;
        self
    }

    /// Whether the window takes files while a modal layer holds input ([`WindowDropTarget::under_modal`]): an app whose
    /// modal dialog lets dropped files through to the window (images for an import list under a configuration dialog).
    #[must_use]
    pub fn under_modal(mut self, under_modal: bool) -> Self {
        self.under_modal = under_modal;
        self
    }

    /// Takes only what no other target took ([`WindowDropTarget::fallback`]): for a container that reports the files
    /// left over, so that a window target around or inside it wins.
    #[must_use]
    pub fn fallback(mut self) -> Self {
        self.fallback = true;
        self
    }

    /// Takes only the files `takes` accepts: a drop of several files keeps those, in the OS's order, and is refused when
    /// none is left. While files hover, the OS may tell only their types, with empty names.
    #[must_use]
    pub fn accepting(mut self, takes: impl Fn(&OsFile) -> bool + Send + Sync + 'static) -> Self {
        self.accepting = Some(Arc::new(takes));
        self
    }
}

impl WindowDropTarget<OsFiles> for WholeWindow {
    type Drop = OsFiles;

    fn requires_pointer(&self) -> bool {
        self.positional
    }

    fn fallback(&self) -> bool {
        self.fallback
    }

    fn accept(&self, payload: &OsFiles, _op: DropOperation) -> Option<OsFiles> {
        let mut taken = payload.clone();
        if let Some(takes) = &self.accepting {
            taken.files.retain(|file| takes(file));
        }
        (!taken.files.is_empty()).then_some(taken)
    }

    fn mark(&self, _drop: &OsFiles) -> DropMark {
        if self.marked { DropMark::Into(self.rect) } else { DropMark::None }
    }

    fn under_modal(&self) -> bool {
        self.under_modal
    }
}

/// Whether the hover of the current files has been announced.
#[derive(Clone, Default)]
struct Announced(bool);

/// A body that dims and shows `label` on a card while the OS drags files over the window, and reports the files
/// dropped on the window. The body gets the files dropped in the pass that runs it, so it acts on them in that pass.
#[derive(crate::contract::Component)]
#[component(container)]
pub struct DropVeil {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    hovering: bool,
    /// The window target's options; its rect is the veil's, set in `update`.
    target: WholeWindow,
    /// The files dropped this pass: `update` writes them before the body runs, the body and `finish` read them. A veil
    /// is built anew every pass, so nothing outlives it.
    dropped: Arc<Mutex<Option<OsFiles>>>,
    /// The card's rect, from the card child's measured size.
    card: Option<Rect>,
}

impl DropVeil {
    /// A veil saying `label` ("Import 3 photos") while files hover.
    pub fn new(label: impl Into<Label>) -> Self {
        let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::None);
        let target = WholeWindow::new(Rect::NOTHING);
        DropVeil { common: Common::new(), props, hovering: false, target, dropped: Arc::default(), card: None }.label(label)
    }

    /// Waits for the pointer before accepting a drop, allowing a target under it to take the files first.
    #[must_use]
    pub fn positional(mut self) -> Self {
        self.target = self.target.positional();
        self
    }

    /// Whether the veil takes files while a modal layer holds input, as [`WholeWindow::under_modal`] says. Its scrim and
    /// card show below the modal layer.
    #[must_use]
    pub fn under_modal(mut self, under_modal: bool) -> Self {
        self.target = self.target.under_modal(under_modal);
        self
    }

    /// Takes only the files `takes` accepts, as [`WholeWindow::accepting`] says: the body gets those of a drop, and a drop
    /// with none of them is refused.
    #[must_use]
    pub fn accepting(mut self, takes: impl Fn(&OsFile) -> bool + Send + Sync + 'static) -> Self {
        self.target = self.target.accepting(takes);
        self
    }

    /// Shows the veil over `body`, which gets the files dropped on the window in this pass, if any.
    pub fn show_with_files<R>(self, ui: &mut Ui, mut body: impl FnMut(&mut Ui, Option<&OsFiles>) -> R) -> Inner<DropVeilOutput, R> {
        let dropped = Arc::clone(&self.dropped);
        ShowContainer::show(self, ui, move |ui, _| {
            let files = dropped.lock().unwrap_or_else(PoisonError::into_inner).clone();
            body(ui, files.as_ref())
        })
    }
}

impl Component for DropVeil {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    type Style = DropVeilStyle;
    type Output = DropVeilOutput;

    fn style(_: &StyleCx<'_>, _: DropVeilStyleKey) -> DropVeilStyle {
        DropVeilStyle { metrics: Metrics::new() }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let held = drag::active::<OsFiles>(cx.ui.ctx()).is_some_and(|files| !files.files.is_empty());
        self.card = held.then(|| {
            let size = cx.built_child("card", StatusCard::new(cx.label()), Proposal::Width(rect.width()));
            Rect::from_center_size(rect.center(), size)
        });
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let held = drag::active::<OsFiles>(&cx.ctx).is_some_and(|files| !files.files.is_empty());
        let target = WholeWindow { rect: cx.rect, ..self.target.clone() };
        let (id, ordinal) = (cx.id, drag::next_ordinal(&cx.ctx, cx.id));
        let dropped = cx.window_drop_target::<OsFiles, _>(&target);
        // The veil shows only while it is the target that would take the drop.
        self.hovering = held && dropped.is_none() && drag::winning(&cx.ctx, id, ordinal);
        *self.dropped.lock().unwrap_or_else(PoisonError::into_inner) = dropped;
        let announced = cx.memory::<Announced>();
        let first = self.hovering && !announced.0;
        announced.0 = self.hovering;
        if first {
            let text = cx.env.resolve(&cx.label()).as_str().to_owned();
            cx.announce(text, Politeness::Polite);
        }
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if !self.hovering {
            return;
        }
        let draw = ui.draw();
        draw.surface(cx.rect, SurfaceKind::Scrim, Corners::None);
        if let Some(card) = self.card {
            ui.child("card", card, StatusCard::new(cx.label()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> DropVeilOutput {
        let dropped = self.dropped.lock().unwrap_or_else(PoisonError::into_inner).take();
        DropVeilOutput { response: cx.response.clone(), dropped }
    }
}

impl Container for DropVeil {}
