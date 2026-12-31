//! Step 1, env: enabled, read-only and the resolved props.

use crate::contract::{Common, Component, Resolved};
use crate::runtime::commands::{self, ResolvedCommand};
use crate::runtime::env::{Env, Label};
use crate::style::{ComponentStyle, GlyphRole, accepted_variant};
use craft_theme::{ControlSize, Variant};
use egui::{Context, Id};
use std::sync::Arc;

/// What step 1 resolves.
pub(crate) struct EnvStep {
    pub enabled: bool,
    pub read_only: bool,
    pub size: ControlSize,
    pub glyphs: GlyphRole,
    /// The variant the component accepts for the one requested.
    pub variant: Variant,
    /// The variant as requested, which the style cache logs a fallback from.
    pub requested: Variant,
    pub label: Label,
    /// The bound command gave the label.
    pub label_from_command: bool,
    pub command: Option<Arc<ResolvedCommand>>,
    pub adjust: Option<crate::style::Adjustments>,
}

/// The variant `asked` for, else `C`'s default in `env`, else the style's first, and the variant `C` accepts for it.
pub(crate) fn variants<C: Component>(asked: Option<Variant>, env: &Env) -> (Variant, Variant) {
    let default = <C::Style as ComponentStyle>::VARIANTS.first().copied().unwrap_or(Variant::SECONDARY);
    let requested = asked.or_else(|| C::default_variant(env)).unwrap_or(default);
    (requested, accepted_variant::<C::StyleKey, C::Style>(requested).variant)
}

/// Step 1, env: enabled = instance AND scopes AND the bound command's state; read-only = instance OR scopes;
/// size; variant; label.
/// `(requested, variant)` comes from `variants`.
pub(crate) fn env(
    ctx: &Context,
    env: &Env,
    common: &Common,
    (requested, variant): (Variant, Variant),
    command_enabled: impl FnOnce(&ResolvedCommand) -> bool,
) -> EnvStep {
    let command = common.command.as_ref().map(|command| commands::resolve_bound(ctx, &env.commands, command));
    let (label, label_from_command) = match (&common.label, &command) {
        (Label::Empty, Some(command)) => (Label::Shared(command.label.clone()), true),
        (label, _) => (label.resolved(&env.words), false),
    };
    // Under a clear backdrop the window behind a modal shows as it is: a control the modal rule alone refuses there
    // keeps its enabled look. The layer takes its presses, and its bound command still does not fire (`Resolved`).
    let as_is = |command: &ResolvedCommand| !command.enabled && command.shows_enabled(env.get::<crate::style::ModalBackdrop>());
    EnvStep {
        enabled: common.enabled.unwrap_or(true) && env.enabled && command.as_deref().is_none_or(|command| command_enabled(command) || as_is(command)),
        read_only: common.read_only == Some(true) || env.read_only,
        size: common.size.unwrap_or(env.size),
        glyphs: common.glyphs.unwrap_or(env.glyphs),
        variant,
        requested,
        label,
        label_from_command,
        command,
        adjust: common.adjust.clone(),
    }
}

/// `Resolved` over the frame's locals.
pub(crate) fn resolved<'p>(id: Id, step: &'p EnvStep, common: &'p Common) -> Resolved<'p> {
    Resolved {
        id,
        label: step.label.as_str(),
        label_value: &step.label,
        label_from_command: step.label_from_command,
        enabled: step.enabled,
        read_only: step.read_only,
        size: step.size,
        variant: step.variant,
        selected: common.selected,
        live: common.live,
        keeps_name: common.keeps_name,
        access_key: common.access_key,
        default_stop: common.default_stop,
        focus_request: common.focus_request,
        ltr_axis: common.ltr_axis,
        canvas_layer: common.canvas_layer,
        hooks: common.hooks.as_ref(),
        sizing: common.sizing,
        adjust: common.adjust.as_ref(),
        pad: 0.0,
        description: common.description.as_deref(),
        tooltip: common.tooltip.as_ref(),
        doc_key: common.doc_key,
        automation_key: common.automation_key.as_deref(),
        command: step.command.as_deref(),
    }
}
