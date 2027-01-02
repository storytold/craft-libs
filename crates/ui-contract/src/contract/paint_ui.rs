//! `PaintUi` (5.3): what `paint` and `paint_over` get instead of a `Ui`. It lives in the contract (layer 4)
//! because `child` and `face` show components; `Draw` and the painters stay in `primitives`.

use super::label::{self, LeafLabel};
use super::run::{self, FaceSource, ShowAt};
use super::{BodyCx, ContentPainter, Cx, Inner, Show, ShowContainer, TipFn};
use super::{InsideLabel, SideLabel};
use crate::primitives::sensing::PartResults;
use crate::primitives::text_adapter;
use crate::primitives::{ContentPainterCx, DataMode, Draw, DrawEnv, PaintRecord, PaintSlot, TextRun};
use crate::runtime::access;
use crate::runtime::egui::{alloc, child};
use crate::runtime::env::{Env, Label};
use crate::runtime::layout_memory;
use crate::runtime::memory::sub;
use crate::style::{Flags, Ink, Stateful, StyleColor, StyleCx};
use craft_behavior::PartRef;
use craft_theme::{ControlSize, Variant};
use egui::{Id, Rect, Response, Ui};
use std::cell::RefCell;
use std::fmt::Debug;
use std::hash::Hash;
use std::sync::Arc;

/// What `paint` and `paint_over` get instead of a `Ui`.
pub struct PaintUi<'a> {
    pub(crate) ui: &'a mut Ui,
    #[doc(hidden)]
    pub env: &'a Env,
    /// The ink of the component's own surface, which `draw` paints text and rules in.
    pub(crate) ink: Ink,
    /// How `draw` paints data colours: dimmed while the component paints its Disabled state.
    pub(crate) data: DataMode,
    pub(crate) id: Id,
    pub(crate) rect: Rect,
    pub(crate) record: &'a RefCell<PaintRecord>,
    /// Button faces share their group's motion and lifetime without opening a stage of their own.
    pub(crate) button_stage: Option<&'a crate::runtime::memory::MemoryStage>,
    /// The part results of this pass; faces read their part's state from here.
    pub(crate) results: &'a PartResults,
    pub(crate) response: &'a Response,
    pub(crate) active: Option<(PartRef, bool)>,
    /// The composite's text colour, which its faces take as their host ink.
    pub(crate) text: Option<&'a Stateful<StyleColor>>,
    /// The composite's muted text colour (its second text look), which its faces take as their host's muted ink.
    pub(crate) muted: Option<&'a Stateful<StyleColor>>,
    /// The composite's validity flags, which its faces carry.
    pub(crate) flags: Flags,
    /// The component asked for the `on` look of its style ([`Cx::show_on_look`](super::Cx::show_on_look)): its faces take it too.
    pub(crate) on_look: bool,
    /// The composite's resolved enabled state and size, which the children it builds inherit.
    pub(crate) enabled: bool,
    /// The component's resolved read-only state.
    pub(crate) read_only: bool,
    pub(crate) size: ControlSize,
    /// The selection parts step 7 declared.
    pub(crate) selections: &'a [PartRef],
    /// The fade `steps::fade` began (`DisabledLook::Faded`): the faces paint their enabled look, and the children
    /// shown from here lie under the component's veil.
    pub(crate) fade: Option<super::steps::Fade>,
    /// The composite has a node (`CxCore::node`): its step 16 fills its parts' sub-nodes from the faces' records.
    pub(crate) node: bool,
    /// The children's `Ui`, built on the first child under `sub(id, "children")`.
    pub(crate) kids: Option<Ui>,
    /// The bounds of the rects the children were given so far.
    pub(crate) shown: Option<Rect>,
}

impl PaintUi<'_> {
    /// The content-paint API: text, rules, surfaces and shapes, recorded for the later steps. While the component
    /// paints its Disabled state (`DisabledLook::States`), its data colours paint at `Opacity::DISABLED`.
    pub fn draw(&self) -> Draw<'_> {
        Draw::new(
            self.ui.painter(),
            self.record,
            DrawEnv { tokens: &self.env.tokens, direction: self.env.direction, ink: self.ink, mark: self.env.get::<crate::primitives::FlagMark>() },
        )
        .text_direction(self.env.text_direction)
        .data(self.data)
        .owned_by(self.id)
    }

    /// Shows the selection part `part` (`PartsCx::selectable_text`): `run` in `rect`, painted as `Draw::text`
    /// paints it, with the selection behind its characters; a line wider than `rect` is cut at its edge. A run that
    /// elides (shown so while nothing selects in it; the part declares the whole line) records its full text as
    /// `Draw::text` does, the tooltip and name while it is cut. A part step 7 did not declare (a face, an inert
    /// component) paints as plain text. A shown selection part supports selection and copy. It reports a primary
    /// click only while the component is enabled and writable.
    pub fn selectable_text(&mut self, part: impl Into<PartRef>, rect: Rect, run: &TextRun<'_>) {
        let part = part.into();
        let run = &*run.as_written();
        if !self.selections.contains(&part) {
            self.draw().text(rect, run);
            return;
        }
        let (mut layout, at, _) = self.draw().place_text(rect, run, false);
        {
            let mut record = self.record.borrow_mut();
            record.baseline.get_or_insert(at.y + layout.first_baseline);
            if layout.elided && record.elided.is_none() {
                record.elided = Some(layout.full().to_owned());
            }
        }
        layout.galley = crate::primitives::text::note_painted(self.ui.ctx(), std::sync::Arc::clone(&layout.galley), &layout);
        let widget = super::text::selection_id(self.id, part);
        let ink = crate::style::ink_color(&self.env.tokens, self.ink);
        let can_activate = self.enabled && !self.read_only;
        let click = text_adapter::show_selectable(
            self.ui,
            text_adapter::Selectable { widget, owner: self.id, rect, layout: &layout, at, run, enabled: self.enabled, can_activate, ink },
        );
        if let Some(click) = click {
            self.record.borrow_mut().selection_clicks.push((part, click));
        }
    }

    /// The content-paint API for painting `part`: as [`draw`](Self::draw), and when the part was declared
    /// [`inactive`](super::PartBuilder::inactive) its data colours use the theme's disabled fill. A run it cuts is the
    /// part's, so the cut text is not the component's tooltip.
    pub fn draw_part(&self, part: impl Into<PartRef>) -> Draw<'_> {
        let part = part.into();
        let inactive = self.results.get(&(part.key, part.index)).is_some_and(|result| result.inactive);
        let draw = self.draw().for_part();
        if inactive { draw.data(DataMode::Inactive) } else { draw }
    }

    /// Runs `paint` with this `PaintUi` cut to `rect` (inside the clip already in force), as `Draw::clipped` does for a
    /// `Draw`: content painted whole over one pane of the component, such as a sheet's merged cell under a frozen row.
    /// The children shown inside take the cut too; the clip is restored afterwards.
    pub fn clipped<R>(&mut self, rect: Rect, paint: impl FnOnce(&mut Self) -> R) -> R {
        let kept = self.ui.clip_rect();
        let kids_kept = self.kids.as_ref().map(Ui::clip_rect);
        self.ui.set_clip_rect(rect.intersect(kept));
        if let Some(kids) = &mut self.kids {
            kids.set_clip_rect(rect.intersect(kids.clip_rect()));
        }
        let out = paint(self);
        self.ui.set_clip_rect(kept);
        if let Some(kids) = &mut self.kids {
            // Children first shown inside `paint` built their Ui under the cut; they get the clip it had before.
            kids.set_clip_rect(kids_kept.unwrap_or(kept));
        }
        out
    }

    /// Runs `f` with the style context of this component's env, so app hooks called from `paint` pick colours and
    /// sizes through tokens as `style` does.
    pub fn with_style<R>(&self, variant: Variant, f: impl FnOnce(&StyleCx<'_>) -> R) -> R {
        let env = self.env;
        let cx = StyleCx::new(
            self.ui.ctx(),
            &env.tokens,
            &env.values,
            self.size,
            variant,
            env.direction,
            env.scale,
            env.os,
            env.active,
            env.key,
            env.line_ratio,
        )
        .surface_ink(env.ink);
        f(&cx)
    }

    /// The bounds of the rects of the children shown so far, with their labels; `None` before the first. They are the
    /// rects given, not what a child paints in its own, so they hold still while a child's look changes.
    pub fn children_rect(&self) -> Option<Rect> {
        self.shown
    }

    /// Adds `rect` to the bounds of the children shown.
    fn note_shown(&mut self, rect: Rect) {
        self.shown = Some(self.shown.map_or(rect, |shown| shown.union(rect)));
    }

    /// Shows a child component at a physical rect, with id `cx.key(key)`. The child `Ui` is pinned left to
    /// right: this site is unmirrored.
    pub fn child<C: Show>(&mut self, key: impl Hash + Debug, rect: Rect, child: C) -> C::Output {
        self.child_with(self.id.with(key), rect, child, None, None)
    }

    /// Shows `child` as the owner's own control, such as a picker the owner draws its field with. The child's node
    /// folds into the owner's: the owner's node stands for the child's focus stop, carries the child's value text when
    /// the owner's `access` sets none, and takes the actions and requests aimed at it, which reach the child. The
    /// owner's name names the control.
    pub fn inner<C: Show>(&mut self, key: impl Hash + Debug, rect: Rect, child: C) -> C::Output {
        let id = self.id.with(key);
        access::fold::request(self.ui.ctx(), id, self.id);
        self.child_with(id, rect, child, None, None)
    }

    /// Makes the child shown with `key` the one a click on the composite's label focuses, in place of the composite's
    /// first stop, such as the number field of a row whose slider comes first in Tab order. A child with no stop this
    /// pass leaves the first stop.
    pub fn label_target(&mut self, key: impl Hash + Debug) {
        access::scope::label_target(self.ui.ctx(), self.id, self.id.with(key));
    }

    /// Shows a child with rich tooltip content.
    pub fn child_with_tip<C: Show>(&mut self, key: impl Hash + Debug, rect: Rect, child: C, tip: impl FnOnce(&mut Ui)) -> C::Output {
        self.child_with(self.id.with(key), rect, child, Some(Box::new(tip)), None)
    }

    /// Runs the label step (B2) for one leaf child at `rect`: the label's placement beside or above the child, the
    /// label scope, scrub and the reset dot. The child gets the width the label leaves and its own height at the top
    /// of that rect, as in a labelled container's body, so the label lines up with its baseline on either path.
    pub fn labelled<C: Show>(&mut self, key: impl Hash + Debug, rect: Rect, label: Label, side: SideLabel, child: C) -> C::Output {
        self.label_step(key, rect, label, side, child, Column::Own)
    }

    /// `labelled`, with a beside label that joins the label column of the group around the composite: in a field
    /// group, or any container whose labelled rows share a label column, the label takes that column's width, so the
    /// child starts at the group's control edge when `rect` starts at the row's start. Where `rect` is too narrow for
    /// the column, the gap and the child's least, and outside a group, it is `labelled`. The composite measures the
    /// label's room with [`MeasureCx::label_column`](super::MeasureCx::label_column).
    pub fn labelled_in_column<C: Show>(&mut self, key: impl Hash + Debug, rect: Rect, label: Label, side: SideLabel, child: C) -> C::Output {
        self.label_step(key, rect, label, side, child, Column::Shared)
    }

    /// `labelled_in_column`, with the first `lead` points of the label column kept free for a control the composite
    /// draws there (a link beside a pair of fields): the label sits against the child, and the column the group shares
    /// is at least `lead` and the label wide, so the child still starts at the group's control edge. Where `rect` is too
    /// narrow for that, the label takes `lead` and its own width. The composite measures the room with
    /// [`MeasureCx::label_column`](super::MeasureCx::label_column) at the same `lead`, or with
    /// [`MeasureCx::label_column_with_control_min`](super::MeasureCx::label_column_with_control_min) for a lead with
    /// [`ColumnLead::report_control_min`]. A [`ColumnLead::column`] gives the labels a composite stacks one width
    /// where no group around shares one.
    pub fn labelled_in_column_after<C: Show>(
        &mut self,
        key: impl Hash + Debug,
        rect: Rect,
        lead: impl Into<ColumnLead>,
        label: Label,
        side: SideLabel,
        child: C,
    ) -> C::Output {
        self.label_step(key, rect, label, side, child, Column::After(lead.into()))
    }

    /// The natural width of the label `label` with `side`, as `labelled_in_column_after` shows it under `key`: the
    /// width a [`ColumnLead::column`] over several labels holds. A hidden label and one not beside its child take none.
    pub fn label_width(&self, key: impl Hash + Debug, label: &Label, side: &SideLabel) -> f32 {
        let under = crate::contract::cx::Under::new(self.enabled, self.size);
        label::caption_width(&*self.ui, &Env::of(self.ui), self.id.with(key).with("label"), label, side, &under)
    }

    /// The label step of `labelled`, with the label column `column` says.
    fn label_step<C: Show>(&mut self, key: impl Hash + Debug, rect: Rect, label: Label, side: SideLabel, child: C, column: Column) -> C::Output {
        let id = self.id.with(key);
        let env = Env::of(self.ui);
        // A change can make the child inert, so it runs before the check. It runs once: `child_with` finds it done.
        let mut child = super::changed(child, &env);
        if label::drops_inert(&env, id, &child) {
            return self.child_with(id, rect, child, None, None);
        }
        self.note_shown(rect);
        let under = label::leaf_under((self.ui.ctx(), &env), &side, &child, (self.enabled, self.size));
        let beside = side.layout == label::FieldLayout::Beside;
        // A label joins the group's column only where the column, the gap and the child's least fit `rect`; in a
        // narrower cell it keeps its own width, so it is never pushed above a child that fits beside it.
        let (shared, row) = match column {
            Column::Shared | Column::After(_) if beside => {
                let column_lead = if let Column::After(lead) = column { lead } else { ColumnLead::new(0.0) };
                let ColumnLead { lead, column: own_column, .. } = column_lead;
                let plain = crate::contract::cx::Under::new(under.enabled, under.size);
                let least = run::measure_under(&mut child, &*self.ui, Some(id), craft_behavior::Proposal::Min, Some(&under)).x;
                let mut caption = label::caption_column(&*self.ui, &env, id.with("label"), &label, &side, &plain, (column_lead, least));
                // Where no group shares a column, the composite's own column over its stacked labels holds.
                if !caption.shared {
                    caption.width = caption.width.max(own_column);
                }
                let label::CaptionWidth { width, own, .. } = caption;
                let gap = label::label_gap(&env);
                let fits = width + gap + least <= label::with_tolerance(self.ui.ctx(), rect.width());
                match column {
                    Column::After(_) => {
                        // The label at its natural width against the child, past the lead and the column's free room.
                        // A hidden label draws nothing and, in its field group, reads no column: the child skips the
                        // shared column and the gap itself where one applies, and the lead elsewhere.
                        let skip = if side.kind == label::LabelKind::Hidden {
                            if caption.shared && fits { width + gap } else { lead }
                        } else {
                            (caption.after_lead(lead, fits) - own).max(0.0)
                        };
                        let mut row = rect;
                        if env.direction.is_rtl() {
                            row.max.x -= skip;
                        } else {
                            row.min.x += skip;
                        }
                        // A child under a hidden label keeps its least width in a rect a rounding narrower.
                        if fits && side.kind == label::LabelKind::Hidden {
                            if env.direction.is_rtl() {
                                row.min.x = row.min.x.min(row.max.x - least);
                            } else {
                                row.max.x = row.max.x.max(row.min.x + least);
                            }
                        }
                        (false, row)
                    }
                    _ => (fits, rect),
                }
            }
            _ => (false, rect),
        };
        // Without a node of its own the composite leaves the label to the node its own `Ui` sits under.
        let parent = self.node.then_some(self.id);
        // The caption-column read above owns the composite's report, including for a leaf that reads the column here.
        let at =
            LeafLabel { id, owner: self.id, parent, row, egui_cell: false, text: &label, side: &side, under: &under, reports_control_min: false };
        // The label placed after a lead takes its natural width, which the skip above holds against: the column's
        // floor is already in the shared column it skips.
        let env = if beside && matches!(column, Column::After(_)) {
            env.derive(|scoped| {
                let values = &mut scoped.inherited_mut().values;
                values.set(super::InspectorLabelColumn::MEASURED);
                values.set(super::FormLabelColumn::MEASURED);
            })
        } else {
            env
        };
        let ctx = self.ui.ctx().clone();
        layout_memory::boundary(&ctx, true, || {
            let placed = if shared {
                label::leaf(&mut *self.ui, &env, &at, &mut child, None)
            } else {
                crate::layout::ColumnGroup::field(&mut *self.ui, |ui| label::leaf(ui, &env, &at, &mut child, None))
            };
            let mut control = placed.control;
            if !env.lazy.is_some_and(|view| view.whole_rows) && child.fills() != Some(craft_behavior::Axis::Y) {
                let ideal = run::measure_under(&mut child, &*self.ui, Some(id), craft_behavior::Proposal::Ideal, Some(&under));
                control.max.y = control.max.y.min(control.min.y + ideal.y);
            }
            let output = self.show_labelled_control(id, control, child, under.inside.clone(), &env, placed.scroll_row(true));
            placed.finish(&ctx);
            output
        })
    }

    fn show_labelled_control<C: Show>(
        &mut self,
        id: Id,
        control: Rect,
        child: C,
        inside: Option<Arc<InsideLabel>>,
        env: &Env,
        row: Rect,
    ) -> C::Output {
        let Some(view) = env.lazy.filter(|view| view.whole_rows) else {
            return self.child_with(id, control, child, None, inside);
        };
        let clipped = !self.ui.is_sizing_pass() && run::cut_by_scroll_view(self.ui, env, row, true);
        let child_env = Env::of(self.ui).derive_local(|scoped| scoped.hold_strip_row(view, view.rect_from(self.ui, row)));
        let installed = Env::install_for(self.ui, child_env);
        let clip = if clipped { Rect::NOTHING } else { self.ui.clip_rect() };
        let output = self.clipped(clip, |paint| paint.child_with(id, control, child, None, inside));
        Env::restore(self.ui.ctx(), installed);
        output
    }

    /// Shows a container component with its `body` at a physical rect, with id `cx.key(key)`: the container runs as
    /// [`ShowContainer::show_at`] runs it, so a body function written for an egui `Ui` (a field group of labelled
    /// fields) serves a composite that paints through `PaintUi` too. The container's `Ui` is pinned left to right, as
    /// [`child`](Self::child)'s is.
    pub fn container<C: ShowContainer, R>(
        &mut self,
        key: impl Hash + Debug,
        rect: Rect,
        container: C,
        body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
    ) -> Inner<C::Output, R> {
        let id = self.id.with(key);
        self.note_shown(rect);
        self.in_kids(None, |kids, _| super::Props::id(container, id).show_at(kids, rect, body))
    }

    /// Shows `child` at `rect` under the composite's `enabled` and `size`, and `inside`, the inside label of the side
    /// label the child is the control of.
    fn child_with<C: Show>(&mut self, id: Id, rect: Rect, child: C, tip: Option<TipFn<'_>>, inside: Option<Arc<InsideLabel>>) -> C::Output {
        self.note_shown(rect);
        let child = super::changed(child, self.env);
        self.in_kids(inside, |kids, env| run::show_leaf(&mut Some(super::Props::id(child, id)), kids, (ShowAt::Rect(rect), env), tip))
    }

    /// Runs `show` in the children's `Ui`, with the env it installs there: the composite's `enabled` and `size`, and
    /// `inside`, the inside label of the side label the child is the control of.
    fn in_kids<R>(&mut self, inside: Option<Arc<InsideLabel>>, show: impl FnOnce(&mut Ui, Env) -> R) -> R {
        let scope = sub(self.id, "children");
        let parent = &mut *self.ui;
        // The kids' `Ui` holds no entry of its own: they inherit the env of the composite's `Ui`.
        let outer = Env::of(parent);
        let kids = self.kids.get_or_insert_with(|| {
            let builder = egui::UiBuilder::new().layout(child::pinned_layout()).scope_id(scope).max_rect(self.rect);
            // Without a node of its own the composite leaves its children to the node its own `Ui` sits under.
            alloc::child(parent, if self.node { access::with_parent(builder, self.id) } else { builder })
        });
        let ctx = kids.ctx().clone();
        let env = super::cx::child_env(&outer, &super::cx::Under { inside, ..super::cx::Under::new(self.enabled, self.size) });
        // A child shown while the owner's fade runs lies under the owner's veil, so a faded child adds none of its own.
        let env = match self.fade {
            Some(_) => {
                let layer = kids.layer_id();
                env.derive_local(|scoped| {
                    scoped.inherited_mut().values.set(super::steps::UnderVeil(Some(layer)));
                })
            }
            None => env,
        };
        // A composite that hosts row children (`Cx::host_row_children`) shows them in its row group.
        let env = match self.record.borrow().row_group {
            Some(group) => env.derive_local(|scoped| scoped.row = Some(group)),
            None => env,
        };
        let installed = Env::install_for(kids, env.clone());
        // The child sits in a rect its owner chose, and the owner's own measure answers for it: no body's transcript
        // holds it.
        let output = layout_memory::boundary(&ctx, true, || show(kids, env));
        Env::restore(&ctx, installed);
        output
    }

    /// Clear feedback for a button face while it is absent so it returns in its current state.
    pub fn forget_face_feedback(&self, part: impl Into<PartRef>) {
        if let Some(stage) = self.button_stage {
            crate::runtime::motion::forget_child_feedback(stage, crate::primitives::face_id(self.id, part.into()));
        }
    }

    /// Paints `face` as the look of `part`: its style, surface and state fill from the part's state merged with the
    /// instance's `flags()` and the host's validity flags, then its own `paint`. The face reads the host's text
    /// colour through `StyleCx::host_ink` and its muted colour through `StyleCx::host_muted_ink`. It registers no id, senses nothing, opens no memory stage and
    /// fires nothing.
    pub fn face<C: Show>(&mut self, part: impl Into<PartRef>, face: C) {
        self.face_with(part.into(), face, (self.text, false), true);
    }

    /// `face`, for a face on a fill the composite draws for that part alone (a plate over a picture): the face reads
    /// `ink` through `StyleCx::host_ink` instead of the composite's text colour.
    pub fn face_in<C: Show>(&mut self, part: impl Into<PartRef>, face: C, ink: &Stateful<StyleColor>) {
        self.face_with(part.into(), face, (Some(ink), false), true);
    }

    /// `face_in`, for a face on a fill that replaces the panel under the whole composite (a selected row), `ink` being
    /// the ink the composite pairs with that fill: a neutral ghost button and a disclosure draw their glyph in `ink`,
    /// and the button's hover and pressed fills are translucent tints of it (`StyleCx::on_fill`).
    pub fn face_on_fill<C: Show>(&mut self, part: impl Into<PartRef>, face: C, ink: &Stateful<StyleColor>) {
        self.face_with(part.into(), face, (Some(ink), true), true);
    }

    /// [`face`](Self::face) painted `share` as opaque as it would be (1 paints as `face` does, 0 paints nothing): a
    /// component fading in or out as the one component that draws it. A share outside 0 to 1 is clamped and a
    /// non-finite one leaves the opacity as it was; fades stack with the opacity already in force. A faded face is a
    /// look only: it reports no sub-node, so a component fading out has no node while it fades.
    pub fn face_faded<C: Show>(&mut self, part: impl Into<PartRef>, face: C, share: f32) {
        let kept = self.ui.opacity();
        if share.is_finite() {
            self.ui.set_opacity(kept * share.clamp(0.0, 1.0));
        }
        self.face_with(part.into(), face, (self.text, false), false);
        self.ui.set_opacity(kept);
    }

    /// Paints `face` for `part`; a `reported` face gives the part's sub-node its facts (`steps::report_parts`).
    /// `(ink, on_fill)` is the ink the face reads and whether it is the ink of a fill under the face.
    /// The face paints under the composite's resolved size, the size `MeasureCx::face` measured it at: a composite
    /// sized apart from its scope (`ControlSize::Sm` in an `Md` scope) lays its parts out at its own size, and a face
    /// painted at the scope's size would not fit them.
    fn face_with<C: Show>(&mut self, part: PartRef, face: C, (ink, on_fill): (Option<&Stateful<StyleColor>>, bool), reported: bool) {
        let Some(result) = self.results.get(&(part.key, part.index)) else {
            debug_assert!(false, "face for a part `parts` did not declare");
            return;
        };
        let size = self.size;
        let sized;
        let env = if self.env.size == size {
            self.env
        } else {
            sized = self.env.derive_local(|scoped| scoped.size = size);
            &sized
        };
        let face = super::changed(face, env);
        let focus = self.active.filter(|(active, _)| *active == part).map(|(_, visible)| visible);
        let source = FaceSource {
            id: self.id,
            button_stage: self.button_stage,
            result,
            focus,
            response: self.response,
            ink,
            muted: self.muted,
            on_fill,
            flags: self.flags,
            on_look: self.on_look,
            enabled: self.enabled,
            faded: self.fade.is_some(),
            reported: reported && self.node,
        };
        let (baseline, cut, record) = run::paint_face(self.ui, env, &source, part, face);
        let mut own = self.record.borrow_mut();
        if let Some(baseline) = baseline {
            own.baseline.get_or_insert(baseline);
        }
        if let Some(cut) = cut {
            // A face with no node of its own (unreported, or a look with no role) leaves its cut text to the host's
            // node; the face's part shows the whole text on hover either way.
            if !source.reported || !matches!(C::ROLE, crate::contract::Role::Node(_)) {
                own.elided.get_or_insert_with(|| cut.clone());
            }
            own.cut_faces.push((part, cut));
        }
        own.faces.extend(record);
    }

    /// Reserves an empty shape at the end of the component's layer, clipped to `clip`, for shapes added later by code
    /// that holds no painter (`PaintSlot::extend`).
    pub fn reserve_slot(&self, clip: Rect) -> PaintSlot {
        PaintSlot::reserve_on(self.ui.ctx(), self.response.layer_id, clip)
    }

    /// The raw painter for an allowlisted content painter, clipped to the component's own rect. Its data paths paint
    /// data colours as [`draw`](Self::draw) does.
    pub fn content_painter<C: ContentPainter>(&self, cx: &Cx<'_, C>) -> ContentPainterCx<'_> {
        ContentPainterCx::new(self.ui.painter().with_clip_rect(cx.core.rect.intersect(self.ui.clip_rect())), self.env, self.ink).data(self.data)
    }
}

/// What [`PaintUi::labelled_in_column_after`] keeps before a label: the points free for a control the composite draws
/// there, and the width of the column the composite's own labels share.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColumnLead {
    pub(crate) lead: f32,
    column: f32,
    pub(crate) reports: bool,
    /// The cells side by side in the composite; 0 counts as 1.
    cells: usize,
    /// The width the composite keeps out of its cells.
    past: f32,
}

impl ColumnLead {
    /// The first `lead` points of the label column kept free, and no column of the composite's own.
    pub const fn new(lead: f32) -> Self {
        ColumnLead { lead, column: 0.0, reports: false, cells: 1, past: 0.0 }
    }

    /// The label and its child sit in one of `count` equal cells side by side, and the composite keeps `past` points of
    /// its width out of the cells: the gaps between them and what it shows beside them. The child's least width is then
    /// held against the cell, not against the composite's whole width. A cell too narrow for its own label beside the
    /// child's least width reports no least width. Without this the cell is the whole width. The measure needs the same
    /// values as the paint. The composite is taken to be as wide as the group's room. A count of 0 counts as 1.
    /// A negative or NaN `past` counts as 0. A `past` wider than the composite leaves the cells with no width.
    #[must_use]
    pub const fn cells(mut self, count: usize, past: f32) -> Self {
        self.cells = count;
        self.past = past;
        self
    }

    /// The part of a composite `room` wide that lies outside one of its cells.
    pub(crate) fn outside_cell(&self, room: f32) -> f32 {
        let cell = (room - self.past.max(0.0)) / self.cells.max(1) as f32;
        room - cell.clamp(0.0, room.max(0.0))
    }

    /// The label column is at least `width` wide, its lead included, where no group around shares one: the widest of
    /// the labels a composite stacks, so their children start at one edge. A rect too narrow for it keeps each label's
    /// own width.
    #[must_use]
    pub const fn column(mut self, width: f32) -> Self {
        self.column = width;
        self
    }

    /// Reports the child's least width to the shared column, which caps the column for every row of the group. Use this
    /// with [`MeasureCx::label_column_with_control_min`](super::MeasureCx::label_column_with_control_min), so the
    /// measuring run reports the same width. A column of glyph labels, a row sized by its content and a group without
    /// a finite room have no cap, so nothing is reported there.
    #[must_use]
    pub const fn report_control_min(mut self) -> Self {
        self.reports = true;
        self
    }
}

impl From<f32> for ColumnLead {
    fn from(lead: f32) -> Self {
        ColumnLead::new(lead)
    }
}

/// The label column `PaintUi::label_step` gives a label.
#[derive(Clone, Copy)]
enum Column {
    /// Its own width (`labelled`).
    Own,
    /// The group's shared column (`labelled_in_column`).
    Shared,
    /// The group's shared column with its first points kept free (`labelled_in_column_after`).
    After(ColumnLead),
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod tests {
    use super::ColumnLead;
    use crate::testing::trial;

    #[trial]
    fn outside_cell_handles_zero_count_and_invalid_past() {
        let lead = ColumnLead::new(0.0);
        assert_eq!(lead.cells(0, 12.0).outside_cell(100.0), 12.0);
        for past in [-12.0, f32::NAN] {
            assert_eq!(lead.cells(0, past).outside_cell(100.0), 0.0);
        }
        for past in [120.0, f32::INFINITY] {
            assert_eq!(lead.cells(2, past).outside_cell(100.0), 100.0);
        }
    }
}
