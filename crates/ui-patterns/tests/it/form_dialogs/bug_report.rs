//! The report dialog files a single request and lets the reporter change consent after a failed attempt.

use craft_ui::dialog::{DialogHost, DialogResult, HeldOk, StackDialog};
use craft_ui::patterns::form_dialogs::{BugReportDialog, BugReportKind, RuntimeDiagnostics};
use craft_ui::testing::{Fixture, access, trial};
use egui::{Key, Modifiers};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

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
