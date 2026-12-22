//! The canvas preset's slot keys and `CanvasPanel`, which lays out the canvas panel in the body of a document editor's
//! shell. The editor's slots are the canvas setters of `AppShell` (`title_bar_if`, `options_bar`, `status`).
//!
//! ```text
//! +-----------------------------------------+
//! | title                                   |
//! | options                                 |
//! +-----------------------------------------+
//! |  body (dock with toolbar, canvas panel) |
//! +-----------------------------------------+
//! | status                                  |
//! +-----------------------------------------+
//!
//! canvas panel:  +----------------------+
//!                | document tabs        |
//!                +----------------------+
//!                | document             |
//!                +----------------------+
//! ```

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::app_shell::{RegionBody, ShellRegion};
use super::words::ShellWords;
use crate::contract::{BodyCx, NoValue, Outcome, PaneEdge, Props as _, ShellPane, ShowContainer as _};
use crate::primitives::{CheckerArea, paint_surround};
use crate::runtime::env::{BodyMode, Env, ShellEntry};
use crate::style::{SurfaceKind, SurroundLook};
use crate::tabs::{DocumentTabHeight, DocumentTabLook};
use egui::{CornerRadius, Rect, Response, Ui, UiBuilder};

/// The slot keys of the preset.
pub mod slots {
    use crate::runtime::env::SlotKey;

    /// The title bar: the menu bar and window controls.
    pub const TITLE: SlotKey = "title";
    /// The options bar, below the title.
    pub const OPTIONS: SlotKey = "options";
    /// The status bar, the lowest bottom bar.
    pub const STATUS: SlotKey = "status";
}

/// What a [`CanvasPanel`] drew.
#[derive(Debug)]
#[non_exhaustive]
pub struct CanvasPanelOutput {
    /// The response of the document region.
    pub response: Response,
    /// The tab strip's rect, when it showed.
    pub tabs: Option<Rect>,
    /// The document area.
    pub document: Rect,
    /// The second press of a double click on the document pane's own surface, where no document control took it.
    pub empty_double: bool,
}

impl Outcome for CanvasPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The canvas panel of a dock: the document tab strip flush against the document, then the document area, over the
/// canvas surround. Fill the tab strip with `tabs::DocumentTabs`.
///
/// - **Tabs.** They show in normal mode when the host says so (`ShellCx::tabs_visible`), or while documents are
///   [`opening`](CanvasPanel::opening) (a file that is still loading has a tab). Body-only mode shows no tabs.
/// - **Surround.** The document area shows the canvas surround, and a double click on its empty room is
///   [`empty_double`](CanvasPanelOutput::empty_double).
///
/// With no documents the host shows its start screen instead, or the panel with an empty document area. Outside a
/// shell the panel shows everything.
#[must_use = "show the panel with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct CanvasPanel<'a> {
    /// The document tab strip.
    #[prop(func = "FnMut(&mut Ui, &mut BodyCx<'_>)")]
    tabs: Option<RegionBody<'a>>,
    /// Documents are opening: the tab strip shows even when the host hides the tabs, in normal mode.
    #[prop]
    opening: bool,
    /// The tab strip shows large tabs (`size.bar.tab_large` high, not `size.bar.tab`): give the strip's
    /// `DocumentTabs::large` the same value.
    #[prop]
    large_tabs: bool,
}

impl<'a> CanvasPanel<'a> {
    /// A panel with no tab strip.
    pub fn new() -> Self {
        CanvasPanel { tabs: None, opening: false, large_tabs: false }
    }

    /// Lays the panel out in `ui`, the body of the dock's canvas panel, with `document` in the area left.
    pub fn show(self, ui: &mut Ui, document: impl FnMut(&mut Ui, &mut BodyCx<'_>)) -> CanvasPanelOutput {
        let scope = ui.scope_id();
        let height_setting = Env::of(ui).get::<DocumentTabHeight>();
        if self.tabs.is_some() && !self.large_tabs && height_setting == DocumentTabHeight::Compact {
            return ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| self.show_panel(ui, scope, height_setting, document)).inner;
        }
        self.show_panel(ui, scope, height_setting, document)
    }

    fn show_panel(
        self,
        ui: &mut Ui,
        scope: egui::Id,
        height_setting: DocumentTabHeight,
        mut document: impl FnMut(&mut Ui, &mut BodyCx<'_>),
    ) -> CanvasPanelOutput {
        let CanvasPanel { tabs, opening, large_tabs } = self;
        let env = Env::of(ui);
        let words = env.words::<ShellWords>();
        let shell = env.get::<ShellEntry>().0;
        let normal = shell.as_ref().is_none_or(|shell| shell.body_mode() == BodyMode::Normal);
        let tabs_shown = shell.as_ref().is_none_or(|shell| shell.tabs_visible()) || (opening && normal);

        let mut tabs_rect = None;
        let mut document_room = None;
        if let (Some(mut add), true) = (tabs.map(|RegionBody(add)| add), tabs_shown) {
            let compact = !large_tabs && height_setting == DocumentTabHeight::Compact;
            let height = if large_tabs { env.tokens.size.bar.tab_large } else { height_setting.resolve(&env.tokens, env.get::<DocumentTabLook>()) };
            let mut room = ui.available_rect_before_wrap();
            let pane = ShellPane::new("document_tabs").edge(PaneEdge::Top);
            let pane = if compact { pane.at_content_extent(room) } else { pane.extent(height) };
            let tab_region = scope.with(egui::IdSalt::new("document_tabs"));
            let out =
                ShellRegion::pane(pane).surface(SurfaceKind::Background).id(tab_region).label(words.document_tabs.clone()).show(ui, |ui, cx| {
                    add(ui, cx);
                    if compact {
                        ui.set_min_height(height);
                    }
                });
            let rect = if compact { out.response.rect.intersect(room) } else { out.response.rect };
            if compact {
                room.set_top(rect.bottom());
                document_room = Some(room);
            }
            tabs_rect = Some(rect);
        }
        let mut empty_double = false;
        let document_region = scope.with(egui::IdSalt::new("document"));
        let mut show_document = |ui: &mut Ui| {
            ShellRegion::pane(ShellPane::new("document")).id(document_region).label(words.document.clone()).senses_surface().show(ui, |ui, cx| {
                // Painted first, so a document the closure shows covers it.
                let look = SurroundLook::of(&env.tokens).shown(cx.env.canvas_pattern());
                paint_surround(ui.painter(), CheckerArea::Rect(cx.rect, CornerRadius::ZERO), &look);
                empty_double |= cx.surface_double_pressed();
                document(ui, cx);
            })
        };
        let out =
            if let Some(room) = document_room { ui.scope_builder(UiBuilder::new().max_rect(room), show_document).inner } else { show_document(ui) };
        CanvasPanelOutput { document: out.response.rect, response: out.output.response, tabs: tabs_rect, empty_double }
    }
}

impl Default for CanvasPanel<'_> {
    fn default() -> Self {
        Self::new()
    }
}
