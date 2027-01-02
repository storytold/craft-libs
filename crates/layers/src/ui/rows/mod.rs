//! `BlendRows`: Blend mode, Opacity, Lock and Fill as one block.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{ColumnWidth, EditEvent, EditEvents, IconId};
use craft_theme::ControlSize;
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Entry, Gap, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, TooltipSpec};
use craft_ui::form::Field;
use craft_ui::layout::ColumnGroup;
use craft_ui::layout_components::{Grid, Row};
use craft_ui::pickers::{Select, SelectLook};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::text::{NumberField, RangeAlert};
use egui::{Id, Response, Ui};

use super::tree::{LayerProperties, LockKind};

/// An edit of the active layer's properties, which the app applies to every selected layer (the
/// Background left out of a multi-layer change, as PhotoCraft).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum LayerPropertyEdit {
    /// The blend mode, by the app's key. While the list is open the hovered mode is proposed
    /// (`Update`, which the app previews on the canvas) and closing the list without a pick is a
    /// `Cancel`; a pick in the list commits, and an arrow key or a wheel notch over the closed
    /// select is a `Set`.
    Blend(EditEvent<String>),
    /// Opacity, 0 to 100: a scrub or slider drag is a gesture (`Begin`, `Update`, `Commit` or
    /// `Cancel`, Escape restores), typing, an arrow step and a wheel step are `Set`.
    Opacity(EditEvent<f64>),
    /// Fill, 0 to 100, as Opacity.
    Fill(EditEvent<f64>),
    /// A typed Opacity or Fill value was held to its range. The host shows its range alert.
    OutOfRange(RangeAlert),
    /// A lock button: the lock `kind` asks to be `on`.
    #[non_exhaustive]
    Lock {
        /// The lock.
        kind: LockKind,
        /// The state asked for.
        on: bool,
    },
}

craft_ui::words! {
    /// The words of the blend, opacity, lock and fill rows.
    pub struct BlendRowsWords {
        /// The blend select's name.
        blend_mode: "blendRows.blendMode" = "Blend Mode";
        /// The caption and name of the Opacity field.
        opacity: "blendRows.opacity" = "Opacity";
        /// The caption and name of the Fill field.
        fill: "blendRows.fill" = "Fill";
        /// The caption before the lock buttons.
        lock: "blendRows.lock" = "Lock";
        /// The lock buttons' tooltips and names, in [`LockKind::ALL`] order.
        lock_transparency: "blendRows.lockTransparency" = "Lock transparent pixels";
        lock_pixels: "blendRows.lockPixels" = "Lock image pixels";
        lock_position: "blendRows.lockPosition" = "Lock position";
        lock_artboard: "blendRows.lockArtboard" = "Prevent auto-nesting in and out of Artboards and Frames";
        lock_all: "blendRows.lockAll" = "Lock all";
        /// Why Lock transparent pixels is disabled while Lock image pixels is on.
        transparency_included: "blendRows.lockTransparencyIncluded" = "Included in Lock image pixels";
        /// Why a lock is disabled while Lock all is on.
        all_included: "blendRows.lockAllIncluded" = "Included in Lock all";
        /// Why the controls are disabled with no layer.
        no_layer: "blendRows.noLayer" = "No layer is selected";
        /// Why the blend mode, Opacity and Fill are disabled on the Background.
        background: "blendRows.background" = "The Background layer has no blend mode, opacity or fill";
        /// Why the blend mode, Opacity and Fill are disabled on a layer with Lock all on.
        locked: "blendRows.locked" = "Lock all is on for this layer";
        /// Why a host has temporarily disabled a control.
        unavailable: "blendRows.unavailable" = "This control is unavailable";
        /// Why the lock buttons are disabled in a document that takes no locks.
        locks_unavailable: "blendRows.locksUnavailable" = "Locks are not available in this color mode";
        /// Why a lock button is disabled on a layer of a kind the lock does not apply to.
        lock_not_applicable: "blendRows.lockNotApplicable" = "This lock does not apply to this kind of layer";
    }
}

/// Blend mode, Opacity, Lock and Fill as one block: the two rows above the Layers panel's list,
/// usable alone (a Properties panel).
///
/// - **Row 1**: the blend [`Select`] with `blend_modes` and their separators, then Opacity as a
///   percent field with its pop-up slider. A wheel notch over the closed select steps one mode;
///   hovering a mode in the open list proposes it (`LayerPropertyEdit::Blend` with an `Update`).
/// - **Row 2** (with [`locks`](Self::locks)): five small toggle buttons that touch, in [`LockKind::ALL`] order beside
///   their "Lock" caption, then Fill as Opacity's field. Lock image pixels disables Lock transparent pixels. Lock
///   all shows the other four on and disabled.
/// - **Caption**: a drag on the "Opacity" or "Fill" caption scrubs its field.
/// - **States**: with no properties the rows show Normal, 100 %, unlocked, all disabled with a
///   reason. With `editable` false (the Background, a layer with Lock all on) the select, Opacity and Fill are disabled with
///   a reason; the locks stay. With `locks_enabled` false the five lock buttons are disabled with a reason,
///   and each lock in `locks_not_applicable` has its button disabled with a reason.
///   The host can disable Fill alone with [`Self::fill_enabled`], or the Lock caption and buttons with [`Self::lock_buttons_enabled`].
/// - **Values**: the app passes its value back each pass; a field shows the value it is given.
/// - **Keyboard**: each control is a Tab stop; the fields take arrows (with Shift by 10) and
///   typing; Escape during a scrub cancels it. Tab or Shift+Tab in Opacity or Fill commits the typed value and moves to
///   the other field with its text selected, so the two fields form a cycle of their own. This holds while both fields
///   are editable and shown and the layer is not a group and has no lock on; otherwise Tab keeps the panel's order.
/// - **Typing**: a typed value applies only when the field commits (Tab, Enter, leaving it); Escape drops it.
/// - **Pointer**: a click in a field's value puts the caret at the click; a double-click or a click on the caption
///   selects the whole value.
#[must_use = "show the rows with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct BlendRows<'a> {
    properties: Option<&'a LayerProperties>,
    blend_modes: &'a [Entry<String>],
    /// Whether the Lock and Fill row shows; the default is true.
    #[prop]
    locks: bool,
    /// Keeps disabled percent fields out of the keyboard path for a lone Background layer.
    #[prop(vis = "pub(super)")]
    background_percent_hover_only: bool,
    /// The active layer is the Background, whose own reason comes before Lock all's, also with other layers selected.
    #[prop(vis = "pub(super)")]
    background: bool,
    /// Whether the controls can be edited while their values remain visible. Defaults to true.
    #[prop]
    enabled: bool,
    /// Whether the lock buttons accept edits independently of blend mode, opacity and fill. Defaults to true.
    #[prop]
    lock_buttons_enabled: bool,
    /// Whether Fill accepts edits independently of blend mode and Opacity. Defaults to true.
    #[prop]
    fill_enabled: bool,
}

/// What [`BlendRows::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edits"]
pub struct BlendRowsOutput {
    /// The block.
    pub response: Response,
    /// The edits of this pass, in order.
    pub events: Vec<LayerPropertyEdit>,
}

impl Outcome for BlendRowsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<'a> BlendRows<'a> {
    /// The rows for the active layer's `properties` (`None`: no active layer), offering
    /// `blend_modes`.
    pub fn new(properties: Option<&'a LayerProperties>, blend_modes: &'a [Entry<String>]) -> Self {
        Self {
            properties,
            blend_modes,
            locks: true,
            background_percent_hover_only: false,
            background: false,
            enabled: true,
            lock_buttons_enabled: true,
            fill_enabled: true,
        }
    }

    /// Draws the rows over the available width.
    pub fn show(self, ui: &mut Ui) -> BlendRowsOutput {
        let Self { properties, blend_modes, locks, background_percent_hover_only, background, enabled, lock_buttons_enabled, fill_enabled } = self;
        let words = Env::of(ui).words::<BlendRowsWords>();
        let fallback = LayerProperties::new("normal");
        let live = properties.is_some();
        let props = properties.unwrap_or(&fallback);
        let editable = live && props.editable;
        // The host greyed the controls of a layer with Lock all on; the Background keeps its own reason.
        let locked = live && !editable && props.locks.all && !background;
        let no_layer = words.no_layer.clone();
        let unavailable = if !live {
            no_layer.clone()
        } else if !enabled {
            words.unavailable.clone()
        } else if locked {
            words.locked.clone()
        } else {
            words.background.clone()
        };
        let percent_tooltip = |caption: &Label| {
            if (background_percent_hover_only || locked) && !editable {
                // A disabled-text reason keeps an editor focusable. The Background's and a locked layer's values only
                // need a hover explanation.
                TooltipSpec::new(unavailable.clone())
            } else {
                TooltipSpec::new(caption.clone()).disabled_text(unavailable.clone())
            }
        };

        let mut events = Vec::new();
        let (mut opacity, mut fill) = (None, None);
        // Keep the percentages in one column when there is room. A narrow dock stacks the cells
        // at their measured minimum widths, so neither label nor editor is pushed past its edge. The
        // blend select is fitted, with no field-length floor, so the first column's least is the
        // lock strip and the grid stacks only where that and the percentage column do not fit.
        const COLUMNS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::Content];
        let block = Grid::new(COLUMNS).fill_width().gap(Gap::Item).enabled(enabled).show(ui, |ui, _| {
            let blend_name = words.blend_mode.clone();
            let picked = Select::new(blend_name.clone(), Bind::given(props.blend_key.clone()), blend_modes)
                .preview()
                .look(SelectLook::Fitted)
                .sizing(Sizing::FillWidth)
                .enabled(editable)
                .tooltip(TooltipSpec::new(blend_name).disabled_text(unavailable.clone()))
                .show(ui);
            events.extend(picked.events.into_iter().map(LayerPropertyEdit::Blend));
            let caption = words.opacity.clone();
            let field = percent_field(ui, &caption, props.opacity, editable, percent_tooltip(&caption), props.whole_percentages);
            events.extend(field.edits.into_iter().map(LayerPropertyEdit::Opacity));
            events.extend(field.alert.map(LayerPropertyEdit::OutOfRange));
            opacity = Some((field.id, field.left_by_tab));
            if !locks {
                return;
            }
            // Measure the lock strip with its own caption, independently of the Grid's field labels.
            Row::new().show(ui, |ui, _| {
                ColumnGroup::barrier(ui, |ui| {
                    Field::new(words.lock.clone()).sizing(Sizing::Content).enabled(lock_buttons_enabled).show(ui, |ui, _| {
                        Row::new().gap(Gap::None).show(ui, |ui, _| {
                            let names = [&words.lock_transparency, &words.lock_pixels, &words.lock_position, &words.lock_artboard, &words.lock_all];
                            let icons = ["grid", "brush", "move", "scan", "lock"];
                            for ((kind, name), icon) in LockKind::ALL.into_iter().zip(names).zip(icons) {
                                let held = props.locks;
                                let included = kind != LockKind::All && held.all;
                                let unavailable = live && !props.locks_enabled;
                                let not_taken = if unavailable {
                                    Some(&words.locks_unavailable)
                                } else if live && props.locks_not_applicable.get(kind) {
                                    Some(&words.lock_not_applicable)
                                } else {
                                    None
                                };
                                let reason = if not_taken.is_some() {
                                    not_taken
                                } else if included {
                                    Some(&words.all_included)
                                } else if kind == LockKind::Transparency && held.pixels {
                                    Some(&words.transparency_included)
                                } else {
                                    None
                                };
                                let disabled_reason = reason.unwrap_or(if live { &words.unavailable } else { &no_layer });
                                let name = name.clone();
                                let button = ToggleButton::new(name.clone(), Bind::given(held.get(kind) || included))
                                    .icon(IconId::new(icon))
                                    .icon_only()
                                    .size(ControlSize::Sm)
                                    .enabled(live && lock_buttons_enabled && reason.is_none())
                                    .tooltip(TooltipSpec::new(name).disabled_text(disabled_reason.clone()));
                                // Where the document or the layer does not take the lock a screen reader hears why, not
                                // only the tooltip.
                                let button = if let Some(why) = not_taken { button.description(why.as_str()) } else { button };
                                let button = button.show(ui);
                                if let Some(on) = button.value() {
                                    events.push(LayerPropertyEdit::Lock { kind, on: *on });
                                }
                            }
                        });
                    });
                });
            });
            let caption = words.fill.clone();
            let tooltip = if fill_enabled || !editable || !enabled {
                percent_tooltip(&caption)
            } else {
                TooltipSpec::new(caption.clone()).disabled_text(words.unavailable.clone())
            };
            let field = percent_field(ui, &caption, props.fill, editable && fill_enabled, tooltip, props.whole_percentages);
            events.extend(field.edits.into_iter().map(LayerPropertyEdit::Fill));
            events.extend(field.alert.map(LayerPropertyEdit::OutOfRange));
            fill = Some((field.id, field.left_by_tab));
        });
        // Tab and Shift+Tab off one of the two fields go to the other, not to the next stop in the panel. A group or a
        // layer with a lock on keeps the panel's Tab order.
        let cycles = editable && fill_enabled && !props.group && !props.locks.any();
        if let (true, Some((opacity, off_opacity)), Some((fill, off_fill))) = (cycles, opacity, fill) {
            if off_opacity {
                focus::request(ui.ctx(), FocusTarget::Id(fill));
            } else if off_fill {
                focus::request(ui.ctx(), FocusTarget::Id(opacity));
            }
        }
        BlendRowsOutput { response: block.output, events }
    }
}

/// What [`percent_field`] returns.
struct PercentField {
    /// The field's edits of this pass.
    edits: EditEvents<f64>,
    /// The attempted value and the value retained by the field.
    alert: Option<RangeAlert>,
    /// The field, for a focus request.
    id: Id,
    /// Tab or Shift+Tab moved the focus off the field in this pass.
    left_by_tab: bool,
}

/// A 0 to 100 % field with its pop-up slider and a caption that scrubs it.
/// Whole-percentage rejection is opt-in; otherwise typed fractions keep the normal commit rounding.
/// A double-click selects the whole value (photocraft#19893).
fn percent_field(ui: &mut Ui, caption: &Label, value: f64, enabled: bool, tooltip: TooltipSpec, whole: bool) -> PercentField {
    let mut out = PercentField { edits: EditEvents::new(), alert: None, id: Id::NULL, left_by_tab: false };
    Field::new(caption.clone()).side(SideLabel::new().scrub(true)).sizing(Sizing::Content).show(ui, |ui, _| {
        // Deferring typed whole percentages keeps rejected fractions out of the host's provisional edits and History.
        let field = percent_base(caption, value, enabled, tooltip.clone())
            .whole_only(whole)
            .snap_typed(whole)
            .reject_fractional_typing(whole)
            .commit_decimals(0)
            .commit_typed(true)
            // A typed letter never reaches the text, as in the reference application; typed arithmetic still reads.
            .refuse_letters(true)
            .pointer_caret_on_focus(true)
            .popup_slider(PERCENT)
            .show(ui);
        let mut alert = field.out_of_range;
        if whole
            && let Some(alert) = alert.as_mut()
            && alert.typed.fract() != 0.0
        {
            alert.kept = value;
        }
        out = PercentField {
            alert,
            id: field.edit.response.id,
            left_by_tab: field.edit.left_by_tab.is_some(),
            edits: percent_events(field.edit.events, value),
        };
    });
    out
}

/// The range of a percent field and of its pop-up slider.
pub(crate) const PERCENT: std::ops::RangeInclusive<f64> = 0.0..=100.0;

/// The 0 to 100 % field `percent_field` shows, without its pop-up slider or its whole-percent commit: a field a drag
/// on it scrubs, named `name`, with `reason`, if any, as its disabled tooltip, for a host that places it itself
/// (`BlendPair`).
pub(crate) fn percent_number(name: &Label, value: f64, enabled: bool, reason: Option<&Label>) -> NumberField<'static> {
    let tip = TooltipSpec::new(name.clone());
    percent_base(
        name,
        value,
        enabled,
        match reason {
            Some(reason) => tip.disabled_text(reason.clone()),
            None => tip,
        },
    )
}

/// The 0 to 100 % field a drag on it scrubs, named `name`, with `tooltip`: what every percent field of the rows shares.
fn percent_base(name: &Label, value: f64, enabled: bool, tooltip: TooltipSpec) -> NumberField<'static> {
    NumberField::new(name.clone(), Bind::given(Some(value)))
        .range(PERCENT)
        .unit_kind(UnitKind::Percent)
        .scrub_by_label()
        .enabled(enabled)
        .tooltip(tooltip)
}

/// The percent field's edits as values: a cleared field keeps `value`.
pub(crate) fn percent_events(events: EditEvents<Option<f64>>, value: f64) -> EditEvents<f64> {
    events.map(|typed| typed.unwrap_or(value))
}
