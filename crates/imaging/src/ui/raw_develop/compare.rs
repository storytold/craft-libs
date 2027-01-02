//! The before and after views of the preview: side by side or split in the middle, their key, button and menu.

use craft_behavior::{CancelReason, CanvasView, IconId, Proposal};
use craft_ui::buttons::{ActiveLook, IconButton, ToggleButton};
use craft_ui::canvas::{NavigationOptions, RasterDisplay, RasterSource, ZoomTool};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui::dialog::{FullWindowCanvas, FullWindowView};
use craft_ui::display::Badge;
use craft_ui::layout_components::Stack;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::{Checker, IconSpec};
use craft_ui::runtime::env::Label;
use craft_ui::style::SurfaceKind;
use egui::{Context, Id, Rect, Ui, UiBuilder, pos2};

use super::commands::RawDevelopCommands;
use super::words::RawDevelopWords;

/// The least distance on screen, in points, that shows.
const VISIBLE: f64 = 0.1;

/// The least width and height, in points, of each of two pictures.
const LEAST_PANE: f32 = 8.0;

/// How the preview shows the picture before and after the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RawBeforeAfter {
    /// One picture: after the settings, or before them while Show Before is on or Y is held.
    #[default]
    Single,
    /// Two whole pictures, before at the left.
    LeftRight,
    /// One picture, its left half before.
    LeftRightSplit,
    /// Two whole pictures, before at the top.
    TopBottom,
    /// One picture, its top half before.
    TopBottomSplit,
}

impl RawBeforeAfter {
    /// The views in the order Q goes through them, each with the command that picks it.
    pub(super) const COMMANDS: [(RawBeforeAfter, RawDevelopCommands); 5] = [
        (RawBeforeAfter::Single, RawDevelopCommands::ViewSingle),
        (RawBeforeAfter::LeftRight, RawDevelopCommands::ViewLeftRight),
        (RawBeforeAfter::LeftRightSplit, RawDevelopCommands::ViewLeftRightSplit),
        (RawBeforeAfter::TopBottom, RawDevelopCommands::ViewTopBottom),
        (RawBeforeAfter::TopBottomSplit, RawDevelopCommands::ViewTopBottomSplit),
    ];

    /// The view `command` shows next; `None` for a command that picks no view.
    pub(super) fn after(self, command: RawDevelopCommands) -> Option<RawBeforeAfter> {
        let mut views = Self::COMMANDS.iter().map(|(view, _)| *view).cycle();
        if command == RawDevelopCommands::BeforeAfterViews {
            return views.by_ref().find(|view| *view == self).and_then(|_| views.next());
        }
        Self::COMMANDS.iter().find(|(_, picks)| *picks == command).map(|(view, _)| *view)
    }

    fn top_bottom(self) -> bool {
        matches!(self, RawBeforeAfter::TopBottom | RawBeforeAfter::TopBottomSplit)
    }

    /// One picture is split, rather than shown twice.
    pub(super) fn is_split(self) -> bool {
        matches!(self, RawBeforeAfter::LeftRightSplit | RawBeforeAfter::TopBottomSplit)
    }

    /// The before and the after part of `room`, `gap` apart. Before is at the left in a right-to-left interface too, as
    /// pictures are never mirrored.
    fn parts(self, room: Rect, gap: f32) -> [Rect; 2] {
        let (middle, half) = (room.center(), gap / 2.0);
        if self.top_bottom() {
            [Rect::from_min_max(room.min, pos2(room.right(), middle.y - half)), Rect::from_min_max(pos2(room.left(), middle.y + half), room.max)]
        } else {
            [Rect::from_min_max(room.min, pos2(middle.x - half, room.bottom())), Rect::from_min_max(pos2(middle.x + half, room.top()), room.max)]
        }
    }

    /// The rects of the two pictures in `ui`, `None` for a view of one picture, or where there is no room for two: the
    /// picture after the settings shows alone then.
    pub(super) fn panes(self, ui: &Ui) -> Option<[Rect; 2]> {
        let two = self != RawBeforeAfter::Single && !self.is_split();
        let panes = two.then(|| self.parts(ui.available_rect_before_wrap(), ui.spacing().item_spacing.x));
        panes.filter(|panes| panes.iter().all(|pane| pane.is_finite() && pane.size().min_elem() >= LEAST_PANE))
    }

    /// Over the picture after the settings in the canvas `rect`: the half before them, in a split view, and the names of
    /// the halves at the line between them. Beside a before pane only After is named, at the pane's edge.
    pub(super) fn show_over(self, ui: &mut Ui, rect: Rect, before: &dyn RasterSource, checker: Option<Checker>, words: &RawDevelopWords) {
        match self {
            RawBeforeAfter::Single => {}
            RawBeforeAfter::LeftRight | RawBeforeAfter::TopBottom => name(ui, rect, &words.after, self.top_bottom(), false),
            RawBeforeAfter::LeftRightSplit | RawBeforeAfter::TopBottomSplit => {
                let [first, second] = self.parts(rect, 0.0);
                // A picture with transparency and no grid lies on the canvas, not on the picture after the settings.
                if checker.is_none() {
                    Stack::new().fill().surface(SurfaceKind::Canvas).show_at(ui, first, |_, _| {});
                }
                let clip = first.intersect(ui.clip_rect());
                ui.scope(|ui| {
                    ui.set_clip_rect(clip);
                    let mut picture = RasterDisplay::new(Label::Empty, before).id_salt("before-half").outlined();
                    if let Some(checker) = checker {
                        picture = picture.checkerboard(checker);
                    }
                    picture.show_at(ui, rect);
                });
                name(ui, first, &words.before, self.top_bottom(), true);
                name(ui, second, &words.after, self.top_bottom(), false);
            }
        }
    }
}

/// Names the picture in `rect` where it meets the other one: `first` is the one at the left or the top.
fn name(ui: &mut Ui, rect: Rect, label: &Label, top_bottom: bool, first: bool) {
    let mut badge = Badge::new(label.clone());
    let size = badge.measure_in(ui, Proposal::Ideal);
    let inner = rect.shrink2(ui.spacing().item_spacing);
    let at = match (top_bottom, first) {
        (false, true) => pos2(inner.right() - size.x, inner.top()),
        (true, true) => pos2(inner.left(), inner.bottom() - size.y),
        (_, false) => inner.min,
    };
    badge.show_at(ui, Rect::from_min_size(at, size));
}

/// Whether two panes show the picture visibly apart. Two fitted ones never do: each fits its own rect, which layout may
/// round differently.
pub(super) fn apart(a: &FullWindowView, b: &FullWindowView) -> bool {
    if a.is_fit() && b.is_fit() {
        return false;
    }
    let (a, b) = (a.view(), b.view());
    let reach = f64::from(a.rect.size().max_elem());
    (a.zoom / b.zoom - 1.0).abs() * reach > VISIBLE || (a.center - b.center).hypot() * a.zoom > VISIBLE
}

/// The before pane beside the preview.
#[derive(Default)]
pub(super) struct BeforePane {
    canvas: Option<Id>,
    zoom: Option<ZoomTool>,
    /// The Zoom tool ran in the last pass, rather than the Hand the canvas keeps.
    zooming: bool,
}

impl BeforePane {
    /// Shows `source`, the picture before the settings, at `rect` through the `view` it shares with the preview. The Zoom
    /// tool works in it with `zooming`; otherwise a drag moves the picture. Returns the canvas's id.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        (compare, rect): (RawBeforeAfter, Rect),
        (source, view): (&dyn RasterSource, &mut FullWindowView),
        (navigation, checker, zooming): (NavigationOptions, Option<Checker>, bool),
        words: &RawDevelopWords,
    ) -> Id {
        let mut pane = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("before-pane"));
        let mut canvas = FullWindowCanvas::new(Bind::bound(view), source)
            .navigation(navigation)
            .controls(|ui, rect| name(ui, rect, &words.before, compare.top_bottom(), true));
        if let Some(checker) = checker {
            canvas = canvas.checkerboard(checker);
        }
        self.zooming = zooming;
        if zooming {
            let zoom = self.zoom.get_or_insert_with(|| ZoomTool::new(navigation));
            zoom.options = navigation;
            canvas = canvas.tool(zoom);
        }
        let id = canvas.show(&mut pane).response.id;
        self.canvas = Some(id);
        id
    }

    /// Ends a gesture on the pane. Returns the view it puts back: the pane may not show again to report it.
    pub(super) fn cancel(&mut self, ctx: &Context, reason: CancelReason) -> Option<CanvasView> {
        let canvas = self.canvas?;
        // The zoom and the hand request no URLs, so the cancel response has nothing to open.
        let _ = match self.zoom.as_mut().filter(|_| self.zooming) {
            Some(zoom) => FullWindowCanvas::cancel(ctx, canvas, Some(zoom), reason),
            None => FullWindowCanvas::cancel(ctx, canvas, None, reason),
        };
        FullWindowCanvas::take_cancelled_view(ctx, canvas)
    }
}

/// The button that goes through the views, lit while one compares, and the menu that picks one.
pub(super) fn view_button(ui: &mut Ui, compare: RawBeforeAfter, words: &RawDevelopWords) {
    let icon = if compare.top_bottom() { "split_horizontal" } else { "split_vertical" };
    ToggleButton::command(RawDevelopCommands::BeforeAfterViews)
        .icon(IconSpec::svg(IconId::new(icon)))
        .icon_only()
        .active_look(ActiveLook::Solid)
        .show(ui);
    let button = IconButton::new(IconId::new("chevron_down"))
        .label(words.pick_before_after.clone())
        .tooltip(words.pick_before_after.clone())
        .id_salt("before-after-menu")
        .show(ui);
    Menu::new(words.pick_before_after.clone()).opened_by(&button, Trigger::Press).show(ui, |ui, _| {
        for (_, command) in RawBeforeAfter::COMMANDS {
            MenuItem::command(command).show(ui);
        }
    });
}
