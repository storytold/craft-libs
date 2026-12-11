//! `BlendRows`: Blend mode, Opacity, Lock and Fill as one block.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{EditEvent, EditEvents, IconId};
use craft_theme::ControlSize;
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Entry, Gap, NoValue, Outcome, Props as _, RowAlign, Show as _, ShowContainer as _, SideLabel, Sizing, TooltipSpec};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::runtime::focus::FocusRequest;
use craft_ui::text::NumberField;
use egui::{Response, Ui};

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
        /// Why the lock buttons are disabled in a document that takes no locks.
        locks_unavailable: "blendRows.locksUnavailable" = "Locks are not available in this color mode";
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
///   reason. With `editable` false (the Background) the select, Opacity and Fill are disabled with
///   a reason; the locks stay. With `locks_enabled` false the five lock buttons are disabled with a reason.
/// - **Values**: the app passes its value back each pass; a field shows the value it is given.
/// - **Keyboard**: each control is a Tab stop; the fields take arrows (with Shift by 10) and
///   typing; Escape during a scrub cancels it. While both fields are editable and shown, Tab and Shift+Tab in
///   Opacity or Fill commit it and move to the other field with its whole value selected, so the two fields form a
///   cycle of their own.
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
        Self { properties, blend_modes, locks: true, background_percent_hover_only: false }
    }

    /// Draws the rows over the available width.
    pub fn show(self, ui: &mut Ui) -> BlendRowsOutput {
        let Self { properties, blend_modes, locks, background_percent_hover_only } = self;
        let words = Env::of(ui).words::<BlendRowsWords>();
        let fallback = LayerProperties::new("normal");
        let live = properties.is_some();
        let props = properties.unwrap_or(&fallback);
        let editable = live && props.editable;
        let no_layer = words.no_layer.clone();
        let unavailable = if live { words.background.clone() } else { no_layer.clone() };
        let percent_tooltip = |caption: &Label| {
            if background_percent_hover_only && !editable {
                // A disabled-text reason keeps an editor focusable. The Background values only need a hover explanation.
                TooltipSpec::new(unavailable.clone())
            } else {
                TooltipSpec::new(caption.clone()).disabled_text(unavailable.clone())
            }
        };
        // Tab and Shift+Tab in Opacity or Fill move to the other of the two, its whole value selected:
        // the pair is a cycle of its own. The field that Tab leaves for is focused in the next pass, so a Tab in Fill
        // reaches Opacity, drawn before it.
        let cycles = editable && locks;
        let pending = ui.make_persistent_id("blendRows.percentTab");
        let next = ui.data_mut(|data| {
            let next = data.get_temp::<Percent>(pending);
            data.remove::<Percent>(pending);
            next
        });
        let mut tabbed = None;

        let mut events = Vec::new();
        let block = Stack::new().fill_width().show(ui, |ui, _| {
            // Opacity ends the blend row and Fill ends the lock row, as in Photoshop, so the two fields share one
            // column; the blend select takes the room before Opacity. A section gap keeps each caption with its field
            // rather than with the group before it.
            Row::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
                let blend_name = words.blend_mode.clone();
                let picked = Select::new(blend_name.clone(), Bind::given(props.blend_key.clone()), blend_modes)
                    .preview()
                    .sizing(Sizing::FillWidth)
                    .enabled(editable)
                    .tooltip(TooltipSpec::new(blend_name).disabled_text(unavailable.clone()))
                    .show(ui);
                events.extend(picked.events.into_iter().map(LayerPropertyEdit::Blend));
                let caption = words.opacity.clone();
                let shown =
                    percent_field(ui, &caption, props.opacity, editable, percent_tooltip(&caption), cycles.then_some(next == Some(Percent::Opacity)));
                events.extend(shown.edit.into_iter().map(LayerPropertyEdit::Opacity));
                if shown.tabbed {
                    tabbed = Some(Percent::Fill);
                }
            });
            if !locks {
                return;
            }
            Row::new().fill_width().align(RowAlign::SpaceBetween).gap(Gap::Section).show(ui, |ui, _| {
                // The lock buttons' side label: it names the group, and each button keeps its own name.
                Field::new(words.lock.clone()).sizing(Sizing::Content).show(ui, |ui, _| {
                    // Small buttons that touch, as Photoshop's: the five fit beside Fill in a panel's width.
                    Row::new().gap(Gap::None).show(ui, |ui, _| {
                        let names = [&words.lock_transparency, &words.lock_pixels, &words.lock_position, &words.lock_artboard, &words.lock_all];
                        let icons = ["grid", "brush", "move", "scan", "lock"];
                        for ((kind, name), icon) in LockKind::ALL.into_iter().zip(names).zip(icons) {
                            let held = props.locks;
                            let included = kind != LockKind::All && held.all;
                            let unavailable = live && !props.locks_enabled;
                            let reason = if unavailable {
                                Some(&words.locks_unavailable)
                            } else if included {
                                Some(&words.all_included)
                            } else if kind == LockKind::Transparency && held.pixels {
                                Some(&words.transparency_included)
                            } else {
                                None
                            };
                            let name = name.clone();
                            let button = ToggleButton::new(name.clone(), Bind::given(held.get(kind) || included))
                                .icon(IconId::new(icon))
                                .icon_only()
                                .size(ControlSize::Sm)
                                .enabled(live && reason.is_none())
                                .tooltip(TooltipSpec::new(name).disabled_text(reason.map_or_else(|| no_layer.clone(), |reason| reason.clone())));
                            // Where the document takes no locks a screen reader hears why, not only the tooltip.
                            let button = if unavailable { button.description(words.locks_unavailable.as_str()) } else { button };
                            let button = button.show(ui);
                            if let Some(on) = button.value() {
                                events.push(LayerPropertyEdit::Lock { kind, on: *on });
                            }
                        }
                    });
                });
                let caption = words.fill.clone();
                let shown =
                    percent_field(ui, &caption, props.fill, editable, percent_tooltip(&caption), cycles.then_some(next == Some(Percent::Fill)));
                events.extend(shown.edit.into_iter().map(LayerPropertyEdit::Fill));
                if shown.tabbed {
                    tabbed = Some(Percent::Opacity);
                }
            });
        });
        if let Some(to) = tabbed {
            ui.data_mut(|data| data.insert_temp(pending, to));
            ui.ctx().request_repaint();
        }
        BlendRowsOutput { response: block.output, events }
    }
}

/// One of the two percent fields that Tab cycles between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Percent {
    Opacity,
    Fill,
}

/// What [`percent_field`] returns.
struct PercentShown {
    /// The field's edits.
    edit: EditEvents<f64>,
    /// Tab or Shift+Tab was pressed in the field, which kept the focus for the caller to move.
    tabbed: bool,
}

/// A 0 to 100 % field with its pop-up slider and a caption that scrubs it; returns its edits. It shows and commits whole
/// percents ("70%"), as the reference application's Opacity and Fill do: a typed fraction rounds to the nearest whole
/// percent, and a double-click, which selects a word, selects the whole value (photocraft#19893). With `cycle` the field
/// reports Tab instead of moving focus along the panel, and `Some(true)` takes the focus with the whole value selected.
fn percent_field(ui: &mut Ui, caption: &Label, value: f64, enabled: bool, tooltip: TooltipSpec, cycle: Option<bool>) -> PercentShown {
    let mut shown = PercentShown { edit: EditEvents::new(), tabbed: false };
    Field::new(caption.clone()).side(SideLabel::new().scrub(true)).sizing(Sizing::Content).show(ui, |ui, _| {
        let mut field = NumberField::new(caption.clone(), Bind::given(Some(value)))
            .range(0.0..=100.0)
            .unit_kind(UnitKind::Percent)
            .commit_decimals(0)
            .commit_typed(true)
            .pointer_caret_on_focus(true)
            .popup_slider(0.0..=100.0)
            .scrub_by_label()
            .enabled(enabled)
            .tooltip(tooltip.clone());
        if let Some(arrives) = cycle {
            field = field.tab_reports();
            if arrives {
                field = field.select_all(true).request_focus(FocusRequest::Take);
            }
        }
        let field = field.show(ui);
        shown.tabbed = field.edit.tab.is_some();
        shown.edit = field.edit.events.map(|typed| typed.unwrap_or(value));
    });
    shown
}
