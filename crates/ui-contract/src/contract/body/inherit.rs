//! What a container's regions and body inherit from the env, and the command scopes it joins.

use super::BodyHooks;
use super::regions::footer_in_end;
use super::reorder::REORDER_SCOPE;
use super::scroll::scroll_of;
use super::view::ContainerPass;
use crate::contract::{ContainerProps, DragBand, Mount, QuietHeader, Scroll, WrapWidth};
use crate::runtime::commands::{self, CommandSet as _, WindowCommand};
use crate::runtime::env::{AppValues, ArenaId, Scoped, ScrollOwner};
use crate::runtime::memory::sub;
use crate::style::SurfaceKind;
use craft_i18n::Direction;
use egui::{Context, Id, Vec2};

/// What a container's body env needs from the pass that built it.
pub(super) struct BodyScope {
    pub(super) room: Vec2,
    pub(super) real: bool,
    pub(super) content_column: bool,
    pub(super) scroll: Option<Scroll>,
    /// The width a side label beside the body took from the container's row.
    pub(super) label_width: f32,
    /// The width of a caption above the body.
    pub(super) caption: f32,
    /// The width the regions beside the body take on its line (`Regions::beside`).
    pub(super) beside: f32,
    /// The id the body's layout runs under (`BodyPlan::layout_id`).
    pub(super) layout: Id,
}

/// The surface a container paints under its regions: its props' surface, else its style's in its current state.
pub(super) fn own_surface(props: &ContainerProps, pass: &dyn ContainerPass<'_>) -> Option<SurfaceKind> {
    props.surface.or_else(|| pass.style_surface())
}

/// Registers the container as an instance of its command scope and of the window scope of its window.
pub(super) fn register_instances(ctx: &Context, props: &ContainerProps, id: Id, window: Option<Id>) {
    if let Some(scope) = props.command_scope {
        commands::register_instance(ctx, scope, id);
    }
    if let Some(window) = window {
        commands::register_instance(ctx, WindowCommand::SCOPE, window);
    }
}

impl BodyHooks<'_> {
    /// What the container's regions inherit from the env: its enabled state, window and reorder commands, values, axis
    /// and ink. The container's token scope is in the env already (step 1).
    pub(super) fn scope_regions(
        &self,
        scoped: &mut Scoped,
        props: &ContainerProps,
        core: &crate::contract::CxCore<'_>,
        window: Option<Id>,
        values: &AppValues,
        real: bool,
    ) {
        let id = core.id;
        // A layer's content starts from its opener's scope with the layer-local fields fresh, in a measure under the
        // opener's env as in the run under the layer's.
        let layer = matches!(props.mount, Mount::Layer(_) | Mount::Viewport { .. } | Mount::FullWindow);
        if layer {
            scoped.start_layer();
            let floor = self.layer_floor((&core.ctx, id), props, &scoped.tokens);
            scoped.inherited_mut().values.set(crate::contract::overlay::LayerFloor(floor));
        }
        // A labeled row's toggle belongs with those of the rows beside it. A container with a header is a group of its own.
        if props.toggle_sweep {
            scoped.sweep_group = Some(id);
        } else if props.header.is_some() {
            scoped.sweep_group = None;
        } else if props.label.is_some() && !layer {
            scoped.sweep_group = core.pointer_group.or(scoped.sweep_group);
        }
        // The container's own `enabled(false)` greys everything inside it, as a scope would.
        scoped.enabled &= core.resolved.enabled;
        if let Some(collection) = props.fallback_collection {
            scoped.fallback_collection = Some(collection);
        }
        // A layer opens with the focus on a button outside its body.
        if layer && scroll_of(props).is_some() {
            scoped.page_keys = Some(id);
        }
        if let Some(window) = window {
            scoped.inherited_mut().commands = scoped.commands.pushed(WindowCommand::SCOPE, window);
        }
        scoped.extend_values(values);
        if let Some(scheme) = props.labels {
            scoped.inherited_mut().values.set(scheme);
        }
        if core.resolved.ltr_axis {
            scoped.direction = Direction::Ltr;
        }
        // A container that paints a fill reads in that fill's ink, so what it holds (an app icon's accent parts, text with
        // no colour of its own) does too: OnAccentFill on a brand rail, OnDark on a scrim, OnPanel on a panel nested inside one. A frame
        // paints no fill, and a container with no surface paints none either: both keep the ink they sit in.
        scoped.ink = match props.surface {
            None | Some(SurfaceKind::Frame) => core.ink,
            Some(kind) => kind.ink(),
        };
        // A unit of a row given its width, counted in no room (`mount_room`).
        let counted = crate::layout::counts_in_no_room(scoped, props.fit_rank.is_some());
        // The row whose counting sweep runs the container as a unit: a ranked row in its body hands that row its units.
        let unit_of = match scoped.shrink {
            Some(crate::layout::Shrink::Count(row)) => Some(row),
            _ => None,
        };
        scoped.start_room();
        scoped.region_of = Some(sub(id, "layout"));
        scoped.shrink_unit_of = unit_of;
        // The view the row scrolls in along x is no room of the unit either: the rows in it keep their whole widths.
        if let Some(view) = scoped.lazy.as_mut().filter(|_| counted) {
            view.no_room_x = true;
        }
        // A container that sized an axis itself (a rect it was shown at, a fixed layer, a role's width) bounds the room
        // along it for every region: a child that fills its header's or footer's width takes the band, never the view
        // of a body further out that scrolls. One measured in a room unbounded along an axis it does not scroll (a
        // row's probe for its units' leasts, a row's counting sweep) leaves that axis unbounded, so its children never
        // take a width from an infinite rect.
        let unbounded_x = scoped.unbounded.0 || counted;
        scoped.unbounded = (unbounded_x && !self.room.x.is_finite(), scoped.unbounded.1 && !self.room.y.is_finite());
        // Its room height is a y-scrolling view's share, handed on until a container sets a height of its own.
        scoped.room_from_scroll_y = self.scroll_room;
        // An inside label and a filling cell are their control's alone: a container shows neither to what it holds.
        scoped.inside_label = None;
        scoped.cell_fills = crate::runtime::env::CellFill::Own;
        // Along a width the container takes from its content, its regions measure at their content widths: a child
        // that fills takes what it needs, not the whole room. A container given its width (a rect, a column's width it
        // passes on, or the width its column settled on) lays its regions out across it in both runs: its bands are as
        // wide as the container, so a child that fills takes the band, whatever column its parent is.
        if self.wide() {
            scoped.content_column = false;
            scoped.content.0 = false;
        } else if !real {
            scoped.content_column = true;
        }
        if props.header.is_some_and(|header| header.band == DragBand::Reorder) {
            scoped.inherited_mut().commands = scoped.commands.pushed(REORDER_SCOPE, id);
        }
        // A host env (a layer's) does not carry the push the container's own context made.
        if let Some(scope) = props.command_scope
            && scoped.commands.innermost(scope.name()) != Some(id)
        {
            scoped.inherited_mut().commands = scoped.commands.pushed(scope, id);
        }
        // A container given its width (a resized dialog) leaves its paragraphs the room it has. One that wraps at its
        // room does so at any width it is given, whatever line length it inherits: a form's line of controls in a body
        // that fills its dialog.
        if let Some(wrap) = props.wrap_width.filter(|wrap| !self.wide() || *wrap == WrapWidth::Room) {
            scoped.measure = Some(wrap.points(scoped.tokens.tokens())).filter(|points| points.is_finite());
        }
        // A container whose content is at least a size role wide (a wide dialog's credit tab) lays its paragraphs and
        // wrapping rows across that width when it is longer than the line it inherits, in the same pass it widens. A
        // container that sets its own wrap width keeps to it.
        if props.wrap_width.is_none()
            && let (Some(measure), Some(least)) = (scoped.measure, props.least_width)
        {
            scoped.measure = Some(measure.max(least.points(scoped.tokens.tokens())));
        }
    }

    /// What the body inherits on top of the line's env: arena, transform, the room it is offered and its scroll axes.
    pub(super) fn scope_body(&self, scoped: &mut Scoped, props: &ContainerProps, id: Id, body: BodyScope) {
        let BodyScope { room, real, content_column, scroll, label_width, caption, beside, layout } = body;
        if props.arena {
            scoped.arena = Some(ArenaId::new(id));
        }
        // The body's flow starts after a rule when the container draws one under its header or its title heads the
        // body as one would (`QuietHeader::Heads`), or when the container draws nothing of its own (no header, surface
        // or mount) and itself started after a rule.
        let heads = scoped.values.get::<QuietHeader>() == QuietHeader::Heads;
        scoped.after_rule = props.header.is_some_and(|header| (header.rule || (header.heads && heads)) && !header.inline)
            || (props.header.is_none() && props.surface.is_none() && props.mount == Mount::Inline && self.after_rule);
        scoped.flow_body = None;
        scoped.region_of = None;
        scoped.view_flow = None;
        scoped.column_row =
            self.in_column && matches!(props.layout, crate::layout::BodyLayout::Row { wrap: false, align: crate::layout::RowAlign::Start });
        // Children side by side share the layer's width, so none of them spans it: a collection in a row or a grid takes
        // its own content width, not the layer's floor. Only a floor that is set is cleared, so the bodies of rows
        // outside a layer share their scope and memo key with their parent's.
        if !matches!(props.layout, crate::layout::BodyLayout::Stack) && scoped.values.get::<crate::contract::overlay::LayerFloor>().0 != 0.0 {
            scoped.inherited_mut().values.set(crate::contract::overlay::LayerFloor(0.0));
        }
        // A bracketed row's rows report to it up to the first labelled container, whose body is its own control.
        if props.bracket.is_some() {
            scoped.bracket = Some(layout);
        } else if props.label.is_some() {
            scoped.bracket = None;
        }
        // `scoped` starts as the enclosing scope's: nested zooms multiply.
        scoped.view_scale *= props.transform.map_or(1.0, |transform| transform.scale);
        scoped.content_column = content_column;
        scoped.given_column = !content_column && matches!(props.layout, crate::layout::BodyLayout::Stack);
        scoped.row_room = None;
        scoped.row_line = None;
        scoped.content = (!self.wide(), !self.given.1);
        // A container not given the width offers its children, in the real run, the width this pass measured it at:
        // its parent sizes from its content, so a fill container there is shown at its measured width like a
        // content-sized one, and a child that fits itself into its room (a bar moving items into "More") fits the
        // width the container takes, not the room it could have taken. A fill container held in a content-sized
        // column shows across the width the column settles on, so it offers the room, and so does a container that
        // passes its column's width on: its measuring run offered the room too.
        // The regions beside the body on its line and a side label's column are not the body's: the children are
        // offered what is left beside them. A container laid out across a grid column (`lay_across_cell`) offers the width
        // it measured at: its cell can reach past the room the grid has left.
        scoped.offered = ((!self.given.0 || self.cell.is_some()) && room.x.is_finite()).then(|| {
            let offered =
                if real && !self.held && !self.passes { self.wanted_width(props).map_or(room.x, |wanted| wanted.min(room.x)) } else { room.x };
            (offered - beside - label_width).max(0.0)
        });
        let sized_grid = !self.wide() && matches!(props.layout, crate::layout::BodyLayout::Grid { .. });
        let shown_least = if sized_grid && !real {
            // The room and region widths are already inside the padding. Use only sizes known before the body runs.
            let header = self.header_size.unwrap_or_default();
            let end = self.end_size.unwrap_or_default();
            let footer = self.measured_footer;
            let width = self.regions_size(props, Vec2::new(caption, 0.0), header, footer, end).x.max(self.least_width);
            // A positive-width end region that follows the body leaves any spare width past itself.
            let follows_body = props.end.is_some_and(|end| end.after_body) && (end.x > 0.0 || (footer_in_end(props) && footer.x > 0.0));
            let width = if follows_body { width.min(caption + beside) } else { width };
            width.min(self.most_width).min(room.x.max(0.0))
        } else {
            self.least_width
        };
        scoped.shown_least = ((content_column || sized_grid) && shown_least > 0.0).then(|| (shown_least - beside - label_width).max(0.0));
        if scroll.is_some() || props.scroll_owner {
            scoped.scroll_owner = Some(ScrollOwner { id, view: scroll.is_none(), covered: 0.0 });
        }
        // The regions' env bounds the axes the container sized itself (`scope_regions`); the body is unbounded along the
        // axes it scrolls.
        if let Some(scroll) = scroll {
            scoped.unbounded = (scroll.horizontal_on() || scoped.unbounded.0, scroll.vertical_on() || scoped.unbounded.1);
        }
    }
}
