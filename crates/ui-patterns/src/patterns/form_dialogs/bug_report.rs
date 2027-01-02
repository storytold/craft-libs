//! A voluntary bug report from the app's Help menu. The app owns report delivery.

use super::FormDialog;
use crate::buttons::ToggleButton;
use crate::choice::Checkbox;
use crate::contract::{Bind, Entry, FieldLayout, Politeness, Props as _, Show as _, ShowContainer as _, Sizing};
use crate::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, StackDialog, dialog_id, serde_fields, set_serde_field};
use crate::display::{Shade, Text};
use crate::form::Field;
use crate::layout_components::{Row, Stack};
use crate::pickers::Select;
use crate::runtime::access::announce;
use crate::runtime::env::{Env, ShellEntry, WindowKey};
use crate::runtime::frame;
use crate::runtime::toast::{self, Toast};
use crate::runtime::windows::WindowHost;
use crate::runtime::words::CommonWords;
use crate::text::TextField;
use craft_behavior::IconId;
use craft_platform::diagnostics;
pub use craft_platform::diagnostics::{RuntimeDiagnostics, SystemDiagnostics};
use craft_theme::{Variant, variant::Tone};
use egui::{Context, Ui, ViewportId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const COMMAND: &str = "help.reportBug";
const DESCRIPTION_LIMIT: usize = 4_000;

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// Labels and feedback for the bug report dialog.
    pub struct BugReportWords {
        title: "bugReport.title" = "Report a Bug";
        description: "bugReport.description" = "What went wrong?";
        kind: "bugReport.kind" = "Issue type";
        performance: "bugReport.performance" = "Performance";
        other: "bugReport.other" = "Other";
        include_details: "bugReport.includeDetails" = "Include system details";
        about_details: "bugReport.aboutDetails" = "About system details";
        details: "bugReport.details" = "Shares your OS and version, CPU, memory, and available graphics and frame timing details.";
        send: "bugReport.send" = "Send Report";
        sending: "bugReport.sending" = "Sending report…";
        sent: "bugReport.sent" = "Report sent. Thank you!";
        failed: "bugReport.failed" = "Couldn't send the report. Try again.";
    }
}

/// The issue type chosen by the reporter.
#[derive(Clone, Copy, Default, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum BugReportKind {
    /// Slowness, stutter, or another performance problem.
    Performance,
    /// Any other problem.
    #[default]
    Other,
}

/// The form values handed to the app on Send Report. The app adds its name and version.
#[derive(Clone, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BugReport {
    /// What the reporter was doing and what went wrong. May contain personal information typed by the reporter.
    pub description: String,
    /// The reporter's classification of the issue.
    pub kind: BugReportKind,
    /// This submission's permission to attach the details described in [`BugReportWords`].
    pub include_system_details: bool,
}

impl BugReport {
    /// Builds the optional diagnostics attachment for this report. Call on the delivery worker after taking a
    /// submission. Pass default runtime details if the app has no graphics or frame information available.
    pub fn collect_diagnostics(&self, runtime: RuntimeDiagnostics) -> Option<SystemDiagnostics> {
        if self.include_system_details { diagnostics::collect(runtime) } else { None }
    }
}

/// The shared Help → Report a Bug dialog, opened in the app's [`DialogHost`](crate::dialog::DialogHost).
///
/// Open a fresh instance for `help.reportBug`. After the host draws it, start delivery when
/// [`take_submission`](Self::take_submission) returns a report. Use [`BugReport::collect_diagnostics`] on the delivery worker,
/// and call [`answer_submission`](Self::answer_submission) on the same open instance when delivery finishes.
/// Use the host's open serial to match asynchronous results. Closing the dialog while sending dismisses the UI.
#[derive(crate::contract::Pattern)]
#[pattern(dialog)]
pub struct BugReportDialog {
    draft: BugReport,
    offer_system_details: bool,
    details_open: bool,
    held: HeldAnswer<BugReport>,
    /// Where the dialog last showed, for an answer given outside a pass.
    shown_in: Option<ShownIn>,
}

/// The window a dialog shows in, whose toasts tell how it ended.
#[derive(Clone)]
struct ShownIn {
    viewport: ViewportId,
    window: WindowKey,
    /// Whether a shell ran for the window: the toasts then go with it.
    in_shell: bool,
}

impl ShownIn {
    /// The running viewport and the shell window `env` is in, or the main window outside a shell.
    fn of(ctx: &Context, env: &Env) -> ShownIn {
        let (viewport, shell) = (ctx.viewport_id(), env.get::<ShellEntry>().0);
        let window = shell.map_or_else(WindowKey::main, |shell| shell.window().clone());
        let in_shell = frame::shell_shows(ctx, viewport, &window);
        ShownIn { viewport, window, in_shell }
    }

    /// Whether the window can show a toast still: its viewport is open, and its shell, which can be embedded in another
    /// window, still shows.
    fn shows(&self, ctx: &Context) -> bool {
        WindowHost::of(ctx).is_open(self.viewport) && (!self.in_shell || frame::shell_shows(ctx, self.viewport, &self.window))
    }
}

impl Default for BugReportDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl BugReportDialog {
    /// A fresh report. Where collection is supported, its system details box starts unchecked.
    pub fn new() -> Self {
        Self {
            draft: BugReport::default(),
            offer_system_details: diagnostics::available(),
            details_open: false,
            held: HeldAnswer::new(),
            shown_in: None,
        }
    }

    /// Shows or hides the unchecked consent box on builds that support collection.
    #[must_use]
    pub fn offer_system_details(mut self, on: bool) -> Self {
        self.offer_system_details = on && diagnostics::available();
        self
    }

    /// Takes an explicit Send Report request once. The app owns delivery and retry policy.
    pub fn take_submission(&mut self) -> Option<BugReport> {
        let mut report = self.held.take()?;
        report.description = report.description.trim().to_owned();
        report.include_system_details &= self.offer_system_details;
        Some(report)
    }

    /// Finishes the outstanding send. A failed send keeps the draft and lets the reporter try again.
    /// Call with `sent = true` after the app has delivery confirmation.
    pub fn answer_submission(&mut self, ctx: &Context, sent: bool) {
        if self.held.state() != Some(HeldOk::Waiting) {
            return;
        }
        let words = Env::of_root(ctx).words::<BugReportWords>();
        if sent {
            self.held.answer(Ok(()));
        } else {
            self.held.answer(Err(words.failed.clone()));
            announce(ctx, words.failed.as_str(), Politeness::Assertive);
        }
        crate::runtime::frame::request_repaint(ctx);
    }

    /// Posts the sent toast, in the words of `env`, to the window `to`.
    fn post_sent(ctx: &Context, env: &Env, to: &ShownIn) {
        toast::post_to(ctx, to.viewport, &to.window, Toast::new(env.words::<BugReportWords>().sent.clone()).tone(Tone::Good));
    }

    /// [`StackDialog::confirm`] with the words of `env`: finishes an accepted report, whose toast goes to the window `to`,
    /// or files the draft.
    fn confirm_with_env(&mut self, ctx: &Context, env: &Env, to: &ShownIn) -> Option<()> {
        if self.held.finish().is_some() {
            Self::post_sent(ctx, env, to);
            return Some(());
        }
        if !self.held.is_waiting() && !self.draft.description.trim().is_empty() {
            self.held.file(self.draft.clone());
            let words = env.words::<BugReportWords>();
            announce(ctx, words.sending.as_str(), Politeness::Polite);
        }
        None
    }
}

impl StackDialog for BugReportDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(COMMAND)
    }

    fn key(&self) -> Option<&str> {
        Some(COMMAND)
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let env = Env::of(ui);
        let window = ShownIn::of(ui.ctx(), &env);
        self.shown_in = Some(window.clone());
        let words = env.words::<BugReportWords>();
        let waiting = self.held.is_waiting();
        let mut open = true;
        let mut form = FormDialog::new(words.title.clone(), Bind::bound(&mut self.draft))
            .opened(Bind::bound(&mut open))
            .ok_label(if waiting { words.sending.clone() } else { words.send.clone() })
            .alt_resets(false)
            .enter_confirms(false)
            .shaped(|dialog| dialog.title_icon(IconId::new("bug")))
            .held(&mut self.held);
        if waiting {
            form = form.cancel_label(env.words::<CommonWords>().close.clone());
        }
        let output = form.show(ui, |ui, _, draft| {
            Stack::new().show(ui, |ui, _| {
                Field::new(words.description.clone()).layout(FieldLayout::Above).show(ui, |ui, _| {
                    TextField::new(words.description.clone(), Bind::bound(&mut draft.description))
                        .lines(5)
                        .limit(DESCRIPTION_LIMIT)
                        .tab_inserts(false)
                        .enabled(!waiting)
                        .sizing(Sizing::FillWidth)
                        .show(ui)
                });
                let kinds =
                    [Entry::new(BugReportKind::Performance, words.performance.clone()), Entry::new(BugReportKind::Other, words.other.clone())];
                Field::new(words.kind.clone())
                    .show(ui, |ui, _| Select::new(words.kind.clone(), Bind::bound(&mut draft.kind), &kinds).enabled(!waiting).show(ui));
                if self.offer_system_details {
                    Row::new().show(ui, |ui, _| {
                        Checkbox::new(Bind::bound(&mut draft.include_system_details))
                            .label(words.include_details.clone())
                            .description(words.details.as_str())
                            .enabled(!waiting)
                            .show(ui);
                        ToggleButton::new(words.about_details.clone(), Bind::bound(&mut self.details_open))
                            .icon(IconId::new("info"))
                            .icon_only()
                            .variant(Variant::GHOST)
                            .tooltip(words.about_details.clone())
                            .show(ui);
                    });
                    if self.details_open {
                        Text::new(words.details.clone()).shade(Shade::Muted).show(ui);
                    }
                }
            });
            !draft.description.trim().is_empty()
        });

        if output.accepted.is_some() {
            Self::post_sent(ui.ctx(), &env, &window);
            Some(DialogResult::Ok(()))
        } else {
            if !waiting && self.held.is_waiting() {
                announce(ui.ctx(), words.sending.as_str(), Politeness::Polite);
            }
            output.closed.map(|_| DialogResult::Cancel)
        }
    }

    fn confirm(&mut self, ctx: &Context) -> Option<()> {
        let env = Env::of_root(ctx);
        // A window that closed while the report was under way, or an embedded shell that went away, shows no toast.
        let shown_in = self.shown_in.clone().filter(|shown_in| shown_in.shows(ctx));
        let window = shown_in.unwrap_or_else(|| ShownIn::of(ctx, &env));
        self.confirm_with_env(ctx, &env, &window)
    }

    fn confirm_in(&mut self, ui: &Ui) -> Option<()> {
        let env = Env::of(ui);
        let window = ShownIn::of(ui.ctx(), &env);
        self.confirm_with_env(ui.ctx(), &env, &window)
    }

    fn confirms_accepted(&self) -> bool {
        true
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    fn json_fields(&self) -> Option<Value> {
        serde_fields(&self.draft)
    }

    fn set_json_field(&mut self, _: &Context, field: &str, value: Value) -> Result<(), String> {
        if self.held.is_waiting() || (field == "includeSystemDetails" && !self.offer_system_details) {
            return Err(FieldRefusal::Inactive.message(field));
        }
        if field == "description" && value.as_str().is_none_or(|text| text.chars().count() > DESCRIPTION_LIMIT) {
            return Err(format!("`description` requires text of at most {DESCRIPTION_LIMIT} characters"));
        }
        set_serde_field(&mut self.draft, field, value)
    }
}
