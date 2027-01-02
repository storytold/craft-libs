//! `MeasureCx`: step 5's read view of a component.

use crate::contract::label::CaptionWidth;
use crate::contract::{ColumnLead, Component, Resolved, Show, ValueOf};
use crate::primitives::{LeastLayout, TextEnv, TextLayout, TextRun};
use crate::runtime::commands::{self, CommandRef, ResolvedCommand};
use crate::runtime::env::{EnvView, Label};
use crate::runtime::frame::{self, PerViewport, Stamped};
use crate::runtime::layout_memory;
use crate::style::{ComponentStyle as _, Ink, UiTokens};
use craft_behavior::Proposal;
use egui::{Id, Ui, Vec2};
use std::fmt::Debug;
use std::hash::Hash;

/// What `measure` reads: step 5's view of the environment, the style, the resolved props and the shown value.
#[non_exhaustive]
pub struct MeasureCx<'a, C: Component> {
    /// What the inherited context holds that component code may read.
    pub env: EnvView<'a>,
    /// The env `env` views: the env installed for `ui`, in the component's own scope, so its layout facts are those of
    /// the place `ui`'s children are shown in.
    pub(crate) scope: &'a crate::runtime::env::Env,
    /// The component's cached style.
    pub style: &'a C::Style,
    /// `Common` after step 1.
    pub resolved: &'a Resolved<'a>,
    /// The size the parent proposes.
    pub proposal: Proposal,
    /// The width the parent offers the content: the parent's room less the component's padding, which the pipeline
    /// adds to what `measure` returns.
    pub room: Option<f32>,
    pub(crate) value: Option<&'a ValueOf<C>>,
    #[doc(hidden)]
    pub ui: &'a Ui,
    #[doc(hidden)]
    pub tokens: &'a UiTokens,
    pub(crate) ink: Ink,
    #[doc(hidden)]
    pub id: Id,
    pub(crate) enabled_size: (bool, craft_theme::ControlSize),
}

impl<'a, C: Component> MeasureCx<'a, C> {
    /// The shown value; it has the stage's lifetime, so a borrow of `cx` is not held.
    pub fn value(&self) -> Option<&'a ValueOf<C>> {
        self.value
    }
}

impl<C: Component> MeasureCx<'_, C> {
    /// The enclosing container's reading-width cap, if it sets one.
    pub fn wrap_limit(&self) -> Option<f32> {
        self.env.measure()
    }

    /// How far in this layer's points a shape's feathered edge spans when tessellated into [`Draw::kept_mesh`](crate::primitives::Draw::kept_mesh)
    /// (`0.0` when feathering is off).
    pub fn feather_reach(&self) -> f32 {
        crate::runtime::egui::areas::feather_reach(self.ui.ctx(), self.ui.layer_id())
    }

    /// The bound command as step 1 resolved it, with the scoped bindings of the scopes above the component.
    pub fn command(&self) -> Option<&ResolvedCommand> {
        self.resolved.command
    }

    /// `command` as this component shows it: the label, icon and chord with the scoped bindings of the scopes above
    /// the component, and the enabled state of its instance. `None` when the command is scoped and no instance of
    /// its scope is above the component.
    pub fn resolve_command(&self, command: impl Into<CommandRef>) -> Option<std::sync::Arc<ResolvedCommand>> {
        commands::resolve_scoped(self.ui.ctx(), self.env.command_chain(), &command.into())
    }

    /// The width a component whose height follows its width (wrapped text, a square plot) sizes at: the room the
    /// parent offers, else the width the column has, or in a row the width the row has. A measuring run in a content
    /// column offers no room (nothing there fills it), yet such a component takes the size it will show at: a message
    /// wider than a capped dialog takes the lines it will show. A row asks its units what they take in no room as
    /// what they take alone in it, so a text after a field reports its line, not what the field left it, and the
    /// row's shrink step decides who gives way. A container that sets a wrap width (a dialog's) caps it there.
    /// `None` when the width is unbounded and no wrap width is set.
    pub fn column_room(&self) -> Option<f32> {
        self.capped(self.room.or_else(|| self.column_width()))
    }

    /// [`column_room`](Self::column_room), less the style's padding where the parent offers no width. A width the parent
    /// offers is without the padding already; the padding a caller adds with `Props::pad` stays in the column's own width.
    pub fn content_room(&self) -> Option<f32> {
        let padding = self.style.metrics().padding;
        self.capped(self.room.or_else(|| self.column_width().map(|width| (width - padding.start - padding.end).max(0.0))))
    }

    /// `room`, at most the enclosing container's reading width.
    fn capped(&self, room: Option<f32>) -> Option<f32> {
        match (room, self.env.measure()) {
            (Some(room), Some(measure)) => Some(room.min(measure)),
            (room, measure) => room.or(measure),
        }
    }

    /// The width the column has, or in a row the width the row has, `None` when it is unbounded.
    fn column_width(&self) -> Option<f32> {
        // The column is an input of this measure call besides its room (step 5 opens the call), and of the calls
        // around it that measure it.
        let ctx = self.ui.ctx();
        let width = crate::layout::row_alone_room(self.scope)
            .or_else(|| crate::layout::spread_alone_room(ctx, self.scope))
            .unwrap_or_else(|| crate::layout::flow_room(self.ui, self.scope).x);
        let width = layout_memory::read_input(ctx, layout_memory::calls_from(ctx), self.id.with("column_room"), width);
        Some(width).filter(|width| width.is_finite())
    }

    /// Whether the component is a direct child of a `Row` body, a bar's included. A component that could wrap into
    /// lines keeps its one-line least there, and the row's shrink step decides who gives way.
    pub fn in_row(&self) -> bool {
        crate::layout::row_alone_room(self.scope).is_some()
    }

    /// The width a band picture sizes at (a plot, a strip), one whose height is its own whatever its width: it takes
    /// the room it is offered, up to `most`. At its least, where the width is unbounded, and in a measuring run of a
    /// column that sizes its width from its content (which offers no room), it is `least`: a picture needs no width of
    /// its own, so it never sets that column's width, and the real run shows it across the width the column settles
    /// on. Offered less room than `least` (a panel at its narrowest width), it takes that room, down to the plot's
    /// least height (`size.plot.height`, or `least` when that is smaller), so it stays inside its container. A picture
    /// the host sized to its content (`Sizing::Content`) is `least` whatever the room, so the units beside it in a row
    /// take the rest.
    pub fn picture_width(&self, least: f32, most: f32) -> f32 {
        let content = self.resolved.sizing() == Some(crate::contract::Sizing::Content);
        match self.room.filter(|_| self.proposal != Proposal::Min && !content) {
            Some(room) => room.clamp(least.min(self.tokens.size.plot.height), most.max(least)),
            None => least,
        }
    }

    /// The size of a picture whose height follows from its width (a square graph, a wheel, an image at its aspect):
    /// [`picture_width`](Self::picture_width)'s width, and `height` of it. Where a content column's measuring run
    /// offers it no room, it is a held child of the column (`layout::HeldKind::Picture`): when the column settles
    /// wider than the picture, the column sweeps again and offers it that width, so the picture is measured as tall
    /// as it shows.
    pub fn picture_size(&self, least: f32, most: f32, height: impl FnOnce(f32) -> f32) -> Vec2 {
        // The width it reports is its placed width, which the place step gives (`run::place_root`).
        if self.room.is_none()
            && self.proposal != Proposal::Min
            && let Some(column) = self.env.column_first_sweep()
        {
            crate::layout::report_held(self.ui.ctx(), column, self.id, crate::layout::HeldKind::Picture, f32::INFINITY);
        }
        let width = self.picture_width(least, most);
        Vec2::new(width, height(width))
    }

    /// The content's width where the component keeps its style's ideal width in a wider room, its padding off: a text
    /// that wraps in it is measured at that width, not at the room's. `None` where the width is another's: the
    /// component fills, it is sized to its content, or a host proposes its width.
    pub fn kept_width(&self) -> Option<f32> {
        use crate::contract::Sizing;
        let own = !matches!(self.resolved.sizing(), Some(Sizing::Fill | Sizing::FillWidth | Sizing::Content));
        let padding = crate::contract::steps::padding(self.style.metrics().padding, self.resolved.pad);
        (own && self.proposal == Proposal::Ideal && !self.scope.cell_fills.reaches(C::ROLE))
            .then(|| (self.style.metrics().ideal_width - padding.start - padding.end).max(0.0))
    }

    /// The label as given.
    pub fn label(&self) -> Label {
        self.resolved.label_value.clone()
    }

    /// The label of the enclosing field container, when the component sits in one: `Accessible::field_label` as the
    /// measure reads it, so a composite that names its parts by it measures them as it shows them.
    pub fn field_label(&self) -> Option<crate::runtime::access::FieldLabel> {
        crate::runtime::access::scope::field_label(self.ui.ctx())
    }

    /// Reports, from the `Ideal` measure of a collection's item, the width its content in `column` takes unclipped,
    /// its padding included. The collection sizes its `Content` columns by the widest it hears and fits a column to it
    /// on a double click on the column's edge. Outside such a measure it does nothing.
    pub fn cell_width(&self, column: &craft_behavior::ColumnKey, width: f32) {
        crate::runtime::measure::report_cell_width(self.ui.ctx(), column, width);
    }

    /// Lays `run` out in the content's room, as `Draw::text` will paint it.
    pub fn layout(&self, run: &TextRun<'_>) -> TextLayout {
        self.layout_at(run, self.room.unwrap_or(f32::INFINITY))
    }

    /// Lays `run` out `width` wide, for a text that paints in a band narrower than the room.
    pub fn layout_at(&self, run: &TextRun<'_>, width: f32) -> TextLayout {
        let layout = run.layout(self.ui.ctx(), &self.text_env(), width);
        // Its lines break at the width it is given: a label step measures it again where that width changes.
        if run.wrap == crate::primitives::text::Wrap::Wrap && width.is_finite() {
            crate::runtime::access::scope::record_control_wraps(self.ui.ctx());
        }
        // A text laid out at its scope's line length that broke a line there (not at a newline of its own) would take
        // more of a column that settles wider: the column sweeps again across its width (`layout::LineBreaks`).
        if let Some(line) = self.env.measure()
            && (width - line).abs() <= 0.5
            && layout.galley.rows.iter().rev().skip(1).any(|row| !row.ends_with_newline)
        {
            crate::layout::report_line_break(self.ui.ctx());
        }
        layout
    }

    /// `run`, a run that elides, laid out whole and its width at its readable least
    /// ([`TextRun::READABLE_CHARACTERS`]): what an elidable text reports at `Proposal::Min`. Each is laid out once.
    pub fn least(&self, run: &TextRun<'_>) -> LeastLayout {
        run.least(self.ui.ctx(), &self.text_env())
    }

    /// The width of the widest word of `run`, up to the reading-width cap ([`wrap_limit`](Self::wrap_limit)): a line
    /// breaks between words, so a run that wraps is no narrower. A no-break space ends no word.
    pub fn widest_word(&self, run: &TextRun<'_>) -> f32 {
        let widest = run.words().iter().map(|word| self.layout_at(word, f32::INFINITY).size().x).fold(0.0, f32::max);
        widest.min(self.wrap_limit().unwrap_or(f32::INFINITY))
    }

    /// The width at which a text that wraps breaks its lines at `Proposal::Min`, where `widest` is its least width.
    /// A component that fills the height of a column (`Sizing::Fill`) breaks them at the column's width, less its
    /// padding: the column gives it no less height than it reports. Any other, and one in a column of unbounded
    /// width, breaks them at `widest`.
    pub fn least_band(&self, widest: f32) -> f32 {
        let along_y = self.scope.fill_body.is_some_and(|(_, along)| along == craft_behavior::Axis::Y);
        if !along_y || self.resolved.sizing() != Some(crate::contract::Sizing::Fill) {
            return widest;
        }
        let padding = crate::contract::steps::padding(self.style.metrics().padding, self.resolved.pad);
        self.column_width().map_or(widest, |width| (width - padding.start - padding.end).max(0.0))
    }

    /// The least size of `run`, a run that wraps: what a wrapping text reports at `Proposal::Min`. It is as wide as its
    /// [`widest_word`](Self::widest_word) and as tall as its lines are at [`least_band`](Self::least_band).
    pub fn least_wrapped(&self, run: &TextRun<'_>) -> Vec2 {
        let width = self.widest_word(run);
        Vec2::new(width, self.layout_at(run, self.least_band(width)).size().y)
    }

    /// The size document `text` takes at its least: a text that wraps is as wide as its widest word, and one that elides
    /// is at its readable least. Neither reads the text's own `wrap`. The first has the cap and the lines of
    /// [`least_wrapped`](Self::least_wrapped).
    pub fn least_doc(&self, text: &crate::primitives::DocText<'_>) -> Vec2 {
        let band = |widest: f32| self.least_band(widest);
        text.least(self.ui.ctx(), self.tokens, self.env.text_direction(), (self.wrap_limit(), &band))
    }

    fn text_env(&self) -> TextEnv<'_> {
        TextEnv {
            tokens: self.tokens,
            direction: self.env.text_direction(),
            ink: crate::style::ink_color(self.tokens, self.ink),
            fonts: crate::fonts::stack_facts(self.ui.ctx()),
        }
    }

    /// The room an editable text in a control sized by its text needs for `run`: the laid-out text and the caret the
    /// editor draws past its last letter, so the caret stays inside the control and the text never scrolls.
    pub fn field_text(&self, run: &TextRun<'_>) -> Vec2 {
        let text = self.layout(run).size();
        Vec2::new(text.x + crate::runtime::egui::style::caret_width(self.ui.ctx()), text.y)
    }

    /// Lays document `text` out `text.wrap` wide, as `ContentPainterCx::layout` will paint it: the galley a content
    /// painter's measure sizes its band by is the one its paint draws.
    pub fn layout_doc(&self, text: &crate::primitives::DocText<'_>) -> TextLayout {
        text.layout(self.ui.ctx(), self.tokens, craft_i18n::Direction::Ltr)
    }

    /// Measures a child under the composite's resolved `enabled` and `size`, as `PaintUi::child` will show it.
    ///
    /// The child is measured as it is. A child built for this call goes to [`built_child`](Self::built_child), which
    /// runs an app's `Change`s on it, as showing it does. One the composite keeps to show takes them from
    /// [`with_changes`](Self::with_changes) before it is measured. A child that took neither is measured without the
    /// changes it is shown with, and a debug build stops there; where no scope changes its type nothing differs.
    pub fn child<D: Show>(&self, key: impl Hash + Debug, child: &mut D, proposal: Proposal) -> Vec2 {
        let id = self.id.with(key);
        crate::contract::measure_under(child, self.ui, Some(id), proposal, Some(&self.under()))
    }

    /// [`child`](Self::child) for a child built for this call: it is measured with the changes the app makes to it
    /// (`Change`), as `PaintUi::child` shows it.
    pub fn built_child<D: Show>(&self, key: impl Hash + Debug, child: D, proposal: Proposal) -> Vec2 {
        self.child(key, &mut self.with_changes(child), proposal)
    }

    /// `child` with the changes the app makes to it (`Change`), for a child the composite keeps: it is then measured
    /// as `&mut` and shown. Each change runs on it once, however often it goes through here.
    pub fn with_changes<D: Component>(&self, child: D) -> D {
        crate::contract::changed(child, self.scope)
    }

    /// [`with_changes`](Self::with_changes) for a child the composite keeps in an `Option` until it shows it: the child
    /// takes the changes in its slot, and comes back to be measured.
    pub fn with_changes_in<'s, D: Component>(&self, slot: &'s mut Option<D>) -> Option<&'s mut D> {
        crate::contract::change_kept(slot, self.scope);
        slot.as_mut()
    }

    /// Measures a container child with its body under `key`, through the measure memo, as a leaf child is measured. The
    /// container is measured as it is: one built for this call goes to [`built_container`](Self::built_container), and
    /// one the composite keeps takes an app's `Change`s from [`with_changes`](Self::with_changes) first, as for
    /// [`child`](Self::child).
    pub fn container<D: crate::contract::ShowContainer, R>(
        &self,
        key: impl Hash + Debug,
        container: &mut D,
        body: &mut dyn FnMut(&mut Ui, &mut crate::contract::BodyCx<'_>) -> R,
        proposal: Proposal,
    ) -> Vec2 {
        // The id and env are the ones `PaintUi::container` shows the container under, so the measure memo keys the
        // measurement where the shown run reads it.
        let id = self.id.with(key);
        crate::contract::run::measure_container(container, self.ui, proposal, body, Some(id), Some(&self.under()))
    }

    /// [`container`](Self::container) for a container built for this call: it is measured with the changes the app makes
    /// to it (`Change`), as `PaintUi::container` shows it.
    pub fn built_container<D: crate::contract::ShowContainer, R>(
        &self,
        key: impl Hash + Debug,
        container: D,
        body: &mut dyn FnMut(&mut Ui, &mut crate::contract::BodyCx<'_>) -> R,
        proposal: Proposal,
    ) -> Vec2 {
        self.container(key, &mut self.with_changes(container), body, proposal)
    }

    /// Measures a child as `PaintUi::labelled` measures it with `side`: under the parent's size, the enabled state
    /// of both parent and child, and the inside label `side` gives it. The label's own room is the composite's to
    /// add. The child is measured as it is: one built for this call goes to [`built_labelled`](Self::built_labelled),
    /// and one the composite keeps takes an app's `Change`s from [`with_changes`](Self::with_changes) first.
    pub fn labelled<D: Show>(&self, key: impl Hash + Debug, side: &crate::contract::SideLabel, child: &mut D, proposal: Proposal) -> Vec2 {
        let id = self.id.with(key);
        // The env the child itself is measured and shown in, which holds no command scope of the composite's own.
        let env = crate::runtime::env::Env::of(self.ui);
        let mut under = crate::contract::label::leaf_under((self.ui.ctx(), &env), side, child, self.enabled_size);
        // Paint's UI is already in the composite's axis order.
        under.ltr_axis = self.resolved.ltr_axis;
        crate::contract::measure_under(child, self.ui, Some(id), proposal, Some(&under))
    }

    /// [`labelled`](Self::labelled) for a child built for this call: it is measured with the changes the app makes to it
    /// (`Change`), as `PaintUi::labelled` shows it.
    pub fn built_labelled<D: Show>(&self, key: impl Hash + Debug, side: &crate::contract::SideLabel, child: D, proposal: Proposal) -> Vec2 {
        self.labelled(key, side, &mut self.with_changes(child), proposal)
    }

    /// The width the label `label` with `side` takes beside a child that `PaintUi::labelled_in_column` shows (`lead`
    /// 0) or `PaintUi::labelled_in_column_after` shows with `lead` points kept free before it: the label column of the
    /// group around the composite, which a measuring run reports the lead and the label to, or the lead and the
    /// label's own width where no column is shared. The gap after it is the composite's to add. Neither run reports
    /// the child's least width with this method. Use [`Self::label_column_with_control_min`] to report it.
    pub fn label_column(&self, key: impl Hash + Debug, label: &Label, side: &crate::contract::SideLabel, lead: f32) -> f32 {
        self.caption_column(key, label, side, (ColumnLead::new(lead), 0.0)).width
    }

    /// The caption column, with the child's least width reported to the group. A visible caption takes its own width
    /// plus the lead if the column cannot hold it or the column and child cannot fit beside each other in the cell.
    /// Measure `control_min` with [`built_labelled`](Self::built_labelled) (or [`labelled`](Self::labelled)
    /// on the child with changes applied) at [`Proposal::Min`], with the same child, key and side label used in paint. Paint with
    /// [`ColumnLead::report_control_min`](crate::contract::ColumnLead::report_control_min) and the same lead and
    /// [`cells`](crate::contract::ColumnLead::cells). A width of 0 or less, or one that is not a number, reports
    /// nothing. The [`column`](crate::contract::ColumnLead::column) of `lead` is not used here.
    pub fn label_column_with_control_min(
        &self,
        key: impl Hash + Debug,
        label: &Label,
        side: &crate::contract::SideLabel,
        lead: impl Into<ColumnLead>,
        control_min: f32,
    ) -> f32 {
        let lead = lead.into().report_control_min();
        self.caption_column(key, label, side, (lead, control_min)).measured_after_lead(self.ui, self.scope, side, lead, control_min)
    }

    fn caption_column(&self, key: impl Hash + Debug, label: &Label, side: &crate::contract::SideLabel, room: (ColumnLead, f32)) -> CaptionWidth {
        let key = self.id.with(key).with("label");
        crate::contract::label::caption_column(self.ui, self.scope, key, label, side, &self.under(), room)
    }

    /// What the component hands the children, faces and labels it measures, which are as `paint` shows them. The `Ui`
    /// it measures in holds the env of the component being shown, so a component measured inside a kept axis hands
    /// that order on to what it measures.
    fn under(&self) -> crate::contract::cx::Under {
        let ltr_axis = self.resolved.ltr_axis || !self.scope.direction.is_rtl();
        crate::contract::cx::Under { ltr_axis, ..crate::contract::cx::Under::new(self.enabled_size.0, self.enabled_size.1) }
    }

    /// The size `face` has when `PaintUi::face` shows it as the look of a part: steps 1, 2 and 4 of the face run
    /// under the composite's resolved `enabled`, `size` and sizing. A composite measured at its least measures the face at
    /// its least; otherwise the face has no proposal.
    /// The face is measured inside the composite's own run (measure, parts or header parts). Only the composite's
    /// measure call sizes the composite: its answer and the inputs the face read are what the layout memory keeps,
    /// and the face keeps no entry of its own.
    pub fn face<S: Show>(&self, mut face: S) -> Vec2 {
        // The face is the composite's look: a composite sized to its content sizes its face so.
        if let Some(sizing) = self.resolved.sizing {
            face.set_sizing(sizing, crate::contract::Internal::new());
        }
        let mut face = crate::contract::changed(face, self.scope);
        let id = self.id.with("face");
        let proposal = if self.proposal == Proposal::Min { Proposal::Min } else { Proposal::Ideal };
        crate::contract::run::measure_face(&mut face, self.ui, id, proposal, &self.under())
    }

    /// The size `measure` gives, kept across passes: a later call of the same component with an equal `key` takes the
    /// kept size and does not run `measure`. `key` holds what `measure` reads besides what the call keys on itself:
    /// whether the proposal is `Min` (what [`face`](Self::face) reads of it), the resolved `enabled`, `size` and
    /// sizing, the order of its axis (`Props::ltr_axis`), the ink, the scope's style and inherited values, the instance's
    /// adjustments, and egui's fonts. A `measure` that reads the room, or more of the proposal than whether it is `Min`,
    /// feeds what it reads into `key`. A scope whose key cannot follow its inputs (an item's facts, an inside label)
    /// keeps nothing, and `measure` runs on every call. Each component keeps the sizes of its last two keys, so a
    /// component asked at its least and its ideal in turn keeps both. A `measure` that reads the width of the column
    /// around it (`column_room`, `content_room`, `picture_size`) is not kept: a kept size reads nothing.
    pub fn kept(&self, key: impl Hash, measure: impl FnOnce() -> Vec2) -> Vec2 {
        let (scope, follows) = self.scope.scope_key(self.ui.ctx());
        if !follows {
            return measure();
        }

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        (scope, self.scope.key, self.ink, self.enabled_size, self.resolved.sizing.as_ref().map(std::mem::discriminant)).hash(&mut hasher);

        // Child measurements inherit the component axis
        (self.proposal == Proposal::Min, self.resolved.ltr_axis).hash(&mut hasher);
        if let Some(own) = self.resolved.adjust {
            own.hash(&mut hasher);
        }
        let key = std::hash::Hasher::finish(&hasher);
        let ctx = self.ui.ctx();
        let fonts = ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used());
        let facts = frame::facts(ctx);
        let pass = facts.pass_nr;
        let cached = KeptMeasures::with(ctx, facts, |kept| kept.get(self.id, key, &fonts, pass));
        if let Some(size) = cached {
            return size;
        }

        // A child can ask for another kept size during measurement
        let size = measure();
        KeptMeasures::with(ctx, facts, |kept| kept.keep(self.id, KeptMeasure { key, fonts, size, used: pass }));

        size
    }

    /// The icon side of the component's size.
    pub fn icon(&self) -> f32 {
        self.env.control(self.resolved.size).icon
    }

    /// The gap between the component's items.
    pub fn gap(&self) -> f32 {
        self.style.metrics().gap
    }
}

/// Passes a kept size stays without being read.
const KEPT_UNUSED_PASSES: u64 = 60;

/// A size `MeasureCx::kept` keeps: the key it was measured under, egui's fonts then, and the pass that last read it.
#[derive(Clone)]
struct KeptMeasure {
    key: u64,
    fonts: egui::epaint::text::FontCacheRevision,
    size: Vec2,
    used: u64,
}

/// The sizes `MeasureCx::kept` keeps, by component: the last two keys of each, the newer first.
#[derive(Default)]
pub(crate) struct KeptMeasures {
    by_id: egui::IdMap<[Option<KeptMeasure>; 2]>,
    /// Lower bound on the last use of every size in this viewport.
    oldest: u64,
}

impl KeptMeasures {
    fn with<R>(ctx: &egui::Context, facts: frame::PassFacts, read: impl FnOnce(&mut Self) -> R) -> R {
        PerViewport::<Stamped<KeptMeasures>>::with_pass(ctx, facts.viewport, facts.pass_nr, |kept, _| kept.expire(facts.pass_nr), read)
    }

    fn expire(&mut self, pass: u64) {
        if pass.saturating_sub(self.oldest) >= KEPT_UNUSED_PASSES {
            self.prune(pass);
        }
    }

    /// The size kept for `id` under `key` with `fonts`, marked read in `pass`.
    fn get(&mut self, id: Id, key: u64, fonts: &egui::epaint::text::FontCacheRevision, pass: u64) -> Option<Vec2> {
        let kept = self.by_id.get_mut(&id)?.iter_mut().flatten().find(|kept| kept.key == key && kept.fonts == *fonts)?;
        kept.used = pass;
        Some(kept.size)
    }

    /// Skip scanning the whole cache again until at least one surviving size could expire.
    fn prune(&mut self, pass: u64) {
        let mut oldest = pass;
        self.by_id.retain(|_, slots| {
            for slot in slots.iter_mut() {
                let Some(kept) = slot else { continue };
                if pass.saturating_sub(kept.used) >= KEPT_UNUSED_PASSES {
                    *slot = None;
                } else {
                    oldest = oldest.min(kept.used);
                }
            }
            slots.iter().any(Option::is_some)
        });
        self.oldest = oldest;
    }

    /// Keeps `kept` as `id`'s newest size; the older of its two goes.
    fn keep(&mut self, id: Id, kept: KeptMeasure) {
        let slots = self.by_id.entry(id).or_default();
        let [first, second] = std::mem::take(slots);
        let older = first.filter(|old| old.key != kept.key).or_else(|| second.filter(|old| old.key != kept.key));
        *slots = [Some(kept), older];
    }
}
