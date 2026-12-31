//! Step 1, env: enabled, read-only and the resolved props.

use crate::contract::{Common, Component, Internal, Resolved, Show};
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

/// Whether a component with `common` is enabled: instance AND `scopes` AND the state of its bound `command`, as
/// `command_enabled` (`Component::command_enabled`) reads it.
fn enabled(
    env: &Env,
    common: &Common,
    scopes: bool,
    command: Option<&ResolvedCommand>,
    command_enabled: impl FnOnce(&ResolvedCommand) -> bool,
) -> bool {
    // Under a clear backdrop the window behind a modal shows as it is: a control the modal rule alone refuses there
    // keeps its enabled look. The layer takes its presses, and its bound command still does not fire (`Resolved`).
    let as_is = |command: &ResolvedCommand| !command.enabled && command.shows_enabled(env.get::<crate::style::ModalBackdrop>());
    common.enabled.unwrap_or(true) && scopes && command.is_none_or(|command| command_enabled(command) || as_is(command))
}

/// Whether `child` will be enabled when it runs under `env`, where its composite or container hands it `scopes`: step
/// 1's answer, for what shows with the child before it runs (its caption).
pub(crate) fn child_enabled<C: Show>(ctx: &Context, env: &Env, child: &C, scopes: bool) -> bool {
    let common = child.common(Internal::new());
    let command = common.command.as_ref().map(|command| commands::resolve_bound(ctx, &env.commands, command));
    enabled(env, common, scopes, command.as_deref(), |command| child.command_enabled(command))
}

/// Step 1, env: enabled ([`enabled`]); read-only = instance OR scopes; size; variant; label.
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
    EnvStep {
        enabled: enabled(env, common, env.enabled, command.as_deref(), command_enabled),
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
