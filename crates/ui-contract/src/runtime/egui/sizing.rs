//! Sizing passes and `request_discard`.

use egui::{Context, Layout, Ui, UiBuilder, Vec2};

/// The reason of the rerun that delivers an update a given binding held in the pass before. That rerun writes the update to
/// the host, so the purity check of the suite's fixture lets it change state.
pub(crate) const HELD_UPDATE_RERUN: &str = "craft_ui: an update is held for the next pass";

/// Why a pass asks egui to discard it and run again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rerun {
    /// Layout memory: a size the pass placed by changed.
    Layout,
    /// An edit changed a value the pass showed.
    Edit,
    /// An update a binding held is delivered in the next pass.
    HeldUpdate,
    /// The input filter holds input the pass must see.
    Input(&'static str),
    /// An app or host's own reason.
    App(&'static str),
}

impl Rerun {
    fn reason(self) -> &'static str {
        match self {
            Rerun::Layout => "craft_ui: layout memory changed",
            Rerun::Edit => "craft_ui: an edit changed the value",
            Rerun::HeldUpdate => HELD_UPDATE_RERUN,
            Rerun::Input(reason) | Rerun::App(reason) => reason,
        }
    }
}

/// The pass that asked for a discard last, and every reason it asked for.
#[derive(Clone)]
struct Asked {
    pass: u64,
    reasons: Vec<Rerun>,
    /// Whether egui was also asked for the discard directly, with a reason none of `reasons` gives (`note_foreign`).
    foreign: bool,
}

fn asked_id(ctx: &Context) -> egui::Id {
    egui::Id::NULL.with(("craft_ui::discard_asked", super::pass::current_viewport(ctx)))
}

fn running_pass(ctx: &Context) -> u64 {
    super::pass::pass_nr(ctx, super::pass::current_viewport(ctx))
}

/// The `log` target of the rerun diagnostics: each ask names its class here, and the site that asks names what changed.
pub(crate) const RERUN_LOG: &str = "craft_ui::rerun";

/// Asks egui to discard the running pass and run it again.
pub(crate) fn request_discard(ctx: &Context, rerun: Rerun) {
    log::debug!(target: RERUN_LOG, "pass {} asks for a rerun: {rerun:?}", running_pass(ctx));
    let (id, pass) = (asked_id(ctx), running_pass(ctx));
    super::memory::locked(ctx, |data| {
        let asked = data.get_temp_mut_or(id, Asked { pass, reasons: Vec::new(), foreign: false });
        if asked.pass != pass {
            *asked = Asked { pass, reasons: Vec::new(), foreign: false };
        }
        if !asked.reasons.contains(&rerun) {
            asked.reasons.push(rerun);
        }
    });
    ctx.request_discard(rerun.reason());
}

/// The pass whose discard reasons `note_foreign_output` checks, noted at the end of the pass.
#[derive(Clone, Copy)]
struct PendingNote {
    id: egui::Id,
    pass: u64,
}

fn pending_note_id() -> egui::Id {
    egui::Id::NULL.with("craft_ui::discard_note")
}

/// At the end of the running pass, notes whether egui was asked for a discard directly, with a reason the pass's own
/// asks (`request_discard`) do not give, and notes the pass for `note_foreign_output`.
pub(crate) fn note_foreign(ctx: &Context) {
    let note = PendingNote { id: asked_id(ctx), pass: running_pass(ctx) };
    let reasons = ctx.output(|output| output.request_discard_reasons.iter().map(|cause| cause.reason.clone()).collect::<Vec<_>>());
    mark_foreign(ctx, note, reasons.iter().map(|reason| reason.as_ref()));
    super::memory::put(ctx, pending_note_id(), note);
}

/// From the output of the pass `note_foreign` noted, notes the direct discard asks of plugins whose end hooks run after
/// the runtime's.
pub(crate) fn note_foreign_output(ctx: &Context, output: &egui::FullOutput) {
    let Some(note) = super::memory::take::<PendingNote>(ctx, pending_note_id()) else { return };
    mark_foreign(ctx, note, output.platform_output.request_discard_reasons.iter().map(|cause| cause.reason.as_ref()));
}

fn mark_foreign<'a>(ctx: &Context, PendingNote { id, pass }: PendingNote, mut reasons: impl Iterator<Item = &'a str>) {
    let asked = super::memory::peek_clone::<Asked>(ctx, id).filter(|asked| asked.pass == pass);
    let Some(asked) = asked else { return };
    let craft = |reason: &str| asked.reasons.iter().any(|rerun| reason == rerun.reason());
    if reasons.any(|reason| !craft(reason)) {
        super::memory::locked(ctx, |data| data.get_temp_mut_or(id, asked.clone()).foreign = true);
    }
}

/// Why the running pass runs again: `None` in a frame's first pass, else the reasons the discarded pass asked for
/// (empty when egui discarded it on its own).
pub(crate) fn rerun_reasons(ctx: &Context) -> Option<Vec<Rerun>> {
    if super::pass::first_of_frame(ctx) {
        return None;
    }
    let (id, pass) = (asked_id(ctx), running_pass(ctx));
    let asked = super::memory::peek_clone::<Asked>(ctx, id);
    Some(asked.filter(|asked| asked.pass + 1 == pass).map(|asked| asked.reasons).unwrap_or_default())
}

/// Whether the pass the running one reruns also asked egui for its discard directly (`note_foreign`).
pub(crate) fn rerun_has_foreign(ctx: &Context) -> bool {
    let (id, pass) = (asked_id(ctx), running_pass(ctx));
    super::memory::peek_clone::<Asked>(ctx, id).is_some_and(|asked| asked.pass + 1 == pass && asked.foreign)
}

/// Whether a discard requested in the running pass would be honoured: egui runs at most `Options::max_passes` passes a
/// frame.
pub(crate) fn discardable(ctx: &Context) -> bool {
    ctx.current_pass_index() + 1 < pass_limit(ctx)
}

/// Whether egui discards the pass that `output` ends and runs another one in its place. It sees the asks of every end
/// hook, those of plugins that run after the runtime's included, and not those of their output hooks.
pub(crate) fn output_discarded(ctx: &Context, output: &egui::FullOutput) -> bool {
    output.platform_output.requested_discard() && output_discardable(ctx, output)
}

/// Whether the frame of the pass that `output` ends has another pass left.
pub(crate) fn output_discardable(ctx: &Context, output: &egui::FullOutput) -> bool {
    output.platform_output.num_completed_passes < pass_limit(ctx)
}

/// The configured number of passes available to one frame.
fn pass_limit(ctx: &Context) -> usize {
    ctx.options(|options| options.max_passes.get())
}

/// Runs `f` in an invisible sizing pass `width` wide, at the start of the rest of the parent's region, and returns
/// what it took.
/// The parent allocates nothing, and the focused widget keeps its focus (`focus::keep_over_hidden_run`).
pub(crate) fn run_sized<R>(ui: &mut Ui, width: f32, layout: Layout, f: impl FnOnce(&mut Ui) -> R) -> (R, Vec2) {
    let _focus = crate::runtime::focus::keep_over_hidden_run(ui.ctx());
    // The rest of the parent's region, not its cursor: a right-to-left cursor starts at negative infinity.
    let room = super::alloc::corner_of(ui.available_rect_before_wrap(), Vec2::new(width, f32::INFINITY));
    let mut child = ui.new_child(UiBuilder::new().max_rect(room).layout(layout).sizing_pass().invisible());
    let inner = f(&mut child);
    (inner, child.min_rect().size())
}
