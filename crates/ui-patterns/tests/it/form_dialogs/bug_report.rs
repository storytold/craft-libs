//! The report dialog files a single request and lets the reporter change consent after a failed attempt.

use craft_ui::contract::ShowContainer as _;
use craft_ui::dialog::{DialogHost, DialogId, DialogResult, DialogStack, HeldOk, StackDialog};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::form_dialogs::{BugReportDialog, BugReportKind, BugReportWords, RuntimeDiagnostics};
use craft_ui::runtime::commands::{CommandAccess as _, CommandScope};
use craft_ui::runtime::env::{BodyMode, Env, Label, ShellCx, ShellEntry, ShellRegions, WindowKey, with_values};
use craft_ui::runtime::{frame, toast};
use craft_ui::testing::{Fixture, access, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Key, Modifiers, ViewportBuilder, ViewportId};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The message of the toast that says a report was sent.
fn sent(ctx: &egui::Context) -> Label {
    Env::of_root(ctx).words::<BugReportWords>().sent.clone()
}

/// A dialog of the report dialog's id. Opened first, it is the one the host shows.
struct Cover;

impl StackDialog for Cover {
    type Result = ();

    fn id(&self) -> DialogId {
        StackDialog::id(&BugReportDialog::new())
    }

    fn show(&mut self, _: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        None
    }
}

/// A delivered report that another dialog of its id hides closes in the real run of a pass that measures first, and
/// the user is told once that it was sent.
#[trial]
fn a_hidden_delivered_report_says_so_in_a_measured_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = super::hosted::measured_fixture(&host);
    let ctx = fixture.ctx().clone();
    let mut report = BugReportDialog::new();
    report.set_json_field(&ctx, "description", json!("Timeline stalls")).expect("a valid description");
    assert_eq!(report.confirm(&ctx), None, "the report waits for delivery");
    report.take_submission().expect("the report is filed");
    report.answer_submission(&ctx, true);
    host.borrow_mut().open(Cover);
    host.borrow_mut().open(report);
    fixture.idle(2);
    assert_eq!(host.borrow_mut().take::<BugReportDialog>(), Some(DialogResult::Ok(())), "the delivered report closes");
    assert!(host.borrow().is_open::<Cover>(), "the dialog over it stays open");
    let posted: Vec<_> = toast::snapshot(&ctx).into_iter().map(|(window, card)| (window, card.toast.message)).collect();
    assert_eq!(posted, [(WindowKey::main(), sent(&ctx))]);
}

/// A delivered report that is confirmed between passes tells the user in the OS window and the shell window its dialog
/// showed in, not in the main ones.
#[trial]
fn a_report_confirmed_between_passes_says_so_in_the_window_it_showed_in() {
    let (main, second, sent) = messages_of_a_report_confirmed_between_passes(false);
    assert_eq!((main, second), (vec![], vec![sent]), "only the second window says that the report was sent");
}

/// Where the window the dialog showed in closed before the report was delivered, the main window tells the user.
#[trial]
fn a_report_confirmed_after_its_window_closed_says_so_in_the_main_window() {
    let (main, _, sent) = messages_of_a_report_confirmed_between_passes(true);
    assert_eq!(main, [sent]);
}

/// The toasts of the main window and of the second window that showed the dialog, after a delivered report is confirmed
/// between passes, and the message that says it was sent. The second window closes before that where `closes` is set.
fn messages_of_a_report_confirmed_between_passes(closes: bool) -> (Vec<Label>, Vec<Label>, Label) {
    let windows = Windows::new();
    let (child, key) = (ViewportId::from_hash_of("second window"), WindowKey::new("second"));
    let host = RefCell::new(DialogHost::new());
    host.borrow_mut().open(BugReportDialog::new());
    let cards = RefCell::new([Vec::new(), Vec::new()]);
    let frame = |open: bool| {
        windows.frame(Vec::new(), Vec::new(), |ui| {
            let messages =
                |ctx: &egui::Context, key: &WindowKey| toast::cards(ctx, key).into_iter().map(|card| card.toast.message).collect::<Vec<_>>();
            cards.borrow_mut()[0] = messages(ui.ctx(), &WindowKey::main());
            if !open {
                return;
            }
            ui.ctx().show_viewport_immediate(child, ViewportBuilder::default(), |ui, _| {
                let shell = ShellCx::new(key.clone(), BodyMode::Normal, ShellRegions::new(ui.max_rect()));
                let values = |values: &mut craft_ui::runtime::env::AppValues| {
                    values.set(ShellEntry(Some(shell)));
                };
                with_values(ui, values, |ui| host.borrow_mut().run(ui));
                cards.borrow_mut()[1] = messages(ui.ctx(), &key);
            });
        });
    };
    // A frame's input lists the windows of the frame before it.
    frame(true);
    frame(true);
    if closes {
        frame(false);
        frame(false);
    }
    let ctx = windows.ctx.clone();
    deliver_and_confirm(&mut host.borrow_mut(), &ctx);
    frame(!closes);
    let [main, second] = cards.into_inner();
    (main, second, sent(&ctx))
}

/// Files a report in the open dialog of `host`, delivers it and confirms the dialog, all between passes.
fn deliver_and_confirm(host: &mut DialogHost, ctx: &egui::Context) {
    let dialog = host.get_mut::<BugReportDialog>().expect("the dialog is open");
    dialog.set_json_field(ctx, "description", json!("Timeline stalls")).expect("a valid description");
    assert_eq!(dialog.confirm(ctx), None, "the report waits for delivery");
    dialog.take_submission().expect("the report is filed");
    dialog.answer_submission(ctx, true);
    assert!(host.confirm::<BugReportDialog>(ctx), "the delivered report closes");
}

/// A shell embedded in the main window shares its viewport. Its own toasts tell that a report was sent while it shows; once
/// it is gone, from the first pass without it, the main window's do.
#[trial]
fn a_report_confirmed_after_its_embedded_shell_went_away_says_so_in_the_main_window() {
    const SHELL: CommandScope = CommandScope::new("Embedded shell");
    for goes in [false, true] {
        let key = WindowKey::new("embedded");
        let host = Rc::new(RefCell::new(DialogHost::new()));
        host.borrow_mut().open(BugReportDialog::new());
        let shows = Rc::new(Cell::new(true));
        let (shown_host, shown, window) = (Rc::clone(&host), Rc::clone(&shows), key.clone());
        let mut fixture = Fixture::new(move |ui| {
            if !shown.get() {
                return;
            }
            // What `AppShell::embedded` does for its body.
            Stack::new().fill().command_scope(SHELL).show(ui, |ui, cx| {
                let root = cx.command_chain().innermost(SHELL.name()).expect("the shell's root is an instance");
                frame::note_shell(ui.ctx(), ui.ctx().viewport_id(), &window, root);
                let shell = ShellCx::new(window.clone(), BodyMode::Normal, ShellRegions::new(ui.max_rect()));
                let values = |values: &mut craft_ui::runtime::env::AppValues| {
                    values.set(ShellEntry(Some(shell)));
                };
                with_values(ui, values, |ui| shown_host.borrow_mut().run(ui));
            });
        });
        fixture.room(egui::Vec2::new(1400.0, 1000.0));
        fixture.idle(4);
        shows.set(!goes);
        fixture.idle(1);
        let ctx = fixture.ctx().clone();
        deliver_and_confirm(&mut host.borrow_mut(), &ctx);
        let posted: Vec<_> = toast::snapshot(&ctx).into_iter().map(|(window, card)| (window, card.toast.message)).collect();
        let expected = if goes { WindowKey::main() } else { key };
        assert_eq!(posted, [(expected, sent(&ctx))], "the window that shows says that the report was sent (shell goes: {goes})");
    }
}

#[trial]
fn a_failed_submission_keeps_the_description_and_lets_the_reporter_retry_with_details() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(BugReportDialog::new());
    let draw = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| draw.borrow_mut().run(ui));
    fixture.idle(12);

    let description = fixture.by_label("What went wrong?").expect("the description");
    let send = fixture.by_label("Send Report").expect("the submit button");
    assert_eq!(access::focused_key(fixture.tree()), description.node, "the report is ready for typing");
    fixture.type_text("  ").idle(2);
    assert!(fixture.tree().is_disabled_key(send.node), "whitespace cannot be submitted");

    fixture.type_text("Scrubbing the timeline stalls").key(Key::Enter, Modifiers::NONE).idle(3);
    assert!(host.borrow().held_state(id).is_none(), "Enter in the description can add a line without sending");
    fixture.type_text("The preview freezes.").idle(3);
    let send = fixture.by_label("Send Report").expect("the submit button");
    fixture.click(&send).idle(3);
    let first = {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<BugReportDialog>().expect("the draft stays open during delivery");
        let first = dialog.take_submission().expect("the explicit send files a report");
        assert!(!first.include_system_details, "consent is optional for this submission");
        assert!(first.collect_diagnostics(RuntimeDiagnostics::default()).is_none(), "an unchecked submission has no diagnostics attachment");
        assert!(first.description.contains('\n'), "the report preserves both lines");
        assert!(dialog.take_submission().is_none(), "one send yields one request");
        dialog.answer_submission(fixture.ctx(), false);
        first
    };
    fixture.idle(4);
    assert!(matches!(host.borrow().held_state(id), Some(HeldOk::Refused(_))), "the failed send leaves a retryable draft");
    let can_collect = craft_platform::diagnostics::available();
    assert_eq!(fixture.by_label("Include system details").is_some(), can_collect, "the consent box follows the build's diagnostics support");
    if can_collect {
        let info = fixture.by_label("About system details").expect("the checkbox has an explanation");
        let shows_details = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text.starts_with("Shares your OS and version"));
        assert!(!shows_details(&fixture), "the explanation is collapsed at first");
        fixture.click(&info).idle(2);
        assert!(shows_details(&fixture), "the information button explains what consent shares");
        fixture.click(&info).idle(2);
        let details = fixture.by_label("Include system details").expect("the explanation leaves consent available");
        fixture.click(&details).idle(2);
    }
    let send = fixture.by_label("Send Report").expect("the retry button");
    fixture.click(&send).idle(3);

    let mut host_borrow = host.borrow_mut();
    let dialog = host_borrow.get_mut::<BugReportDialog>().expect("the retry stays open during delivery");
    let retry = dialog.take_submission().expect("the retry files a report");
    assert_eq!(retry.description, first.description, "the reporter can retry without retyping");
    assert_eq!(retry.include_system_details, can_collect, "the retry uses the new opt-in when collection is supported");
    let mut runtime = RuntimeDiagnostics::default();
    runtime.graphics_adapter = Some("Test adapter".into());
    runtime.previous_frame_cpu_ms = Some(12);
    let attachment = retry.collect_diagnostics(runtime.clone());
    assert_eq!(attachment.is_some(), can_collect, "the opt-in yields a diagnostics attachment on supported builds");
    if let Some(attachment) = attachment {
        let payload = serde_json::to_value(attachment).expect("serialize the attachment");
        assert_eq!(payload["graphicsAdapter"], runtime.graphics_adapter.as_deref().expect("the supplied adapter"));
        assert_eq!(payload["previousFrameCpuMs"], runtime.previous_frame_cpu_ms.expect("the supplied timing"));
        assert!(payload.get("graphicsBackend").is_none(), "unavailable renderer values are omitted");
    }
    dialog.answer_submission(fixture.ctx(), true);
    drop(host_borrow);
    fixture.idle(4);
    assert!(matches!(host.borrow_mut().take::<BugReportDialog>(), Some(DialogResult::Ok(()))), "confirmed delivery completes the dialog");
}

#[trial]
fn automation_can_submit_a_valid_draft_without_enabling_hidden_diagnostics_or_overwriting_a_pending_send() {
    let mut host = DialogHost::new();
    let ctx = egui::Context::default();
    let id = host.open(BugReportDialog::new().offer_system_details(false));

    host.set_json_field(&ctx, id, "description", json!("  ")).expect("a draft can start with whitespace");
    host.confirm_by_id(&ctx, id);
    assert!(host.held_state(id).is_none(), "automation cannot submit a whitespace-only description");
    assert!(host.set_json_field(&ctx, id, "description", json!("é".repeat(4_001))).is_err(), "automation respects the description limit");
    assert!(host.set_json_field(&ctx, id, "includeSystemDetails", json!(true)).is_err(), "automation cannot enable hidden diagnostics");

    host.set_json_field(&ctx, id, "description", json!("  Timeline stalls  ")).expect("a valid description");
    host.set_json_field(&ctx, id, "kind", json!("performance")).expect("a valid issue type");
    let dialog = host.get_mut::<BugReportDialog>().expect("the draft is open");
    dialog.answer_submission(&ctx, true);
    assert!(dialog.held_state().is_none(), "a delivery reply before Send cannot change the draft state");
    assert_eq!(dialog.json_fields().expect("the draft is visible to automation")["kind"], "performance");

    host.confirm_by_id(&ctx, id);
    assert!(matches!(host.held_state(id), Some(HeldOk::Waiting)), "a valid confirm requests delivery");
    assert!(host.set_json_field(&ctx, id, "description", json!("Changed while sending")).is_err(), "a pending draft cannot be edited");
    host.confirm_by_id(&ctx, id);
    let dialog = host.get_mut::<BugReportDialog>().expect("the draft remains open during delivery");
    let submitted = dialog.take_submission().expect("a single report was queued");
    assert_eq!(submitted.description, "Timeline stalls");
    assert_eq!(submitted.kind, BugReportKind::Performance);
    assert!(!submitted.include_system_details);
    assert!(dialog.take_submission().is_none(), "a repeated confirm cannot queue a second report");
}
