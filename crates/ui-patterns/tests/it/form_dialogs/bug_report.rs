//! The report dialog files a single request and lets the reporter change consent after a failed attempt.

use craft_ui::dialog::{DialogHost, DialogResult, HeldOk};
use craft_ui::patterns::form_dialogs::{BugReportDialog, RuntimeDiagnostics};
use craft_ui::testing::{Fixture, access, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn a_failed_submission_keeps_the_description_and_lets_the_reporter_retry_with_details() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(BugReportDialog::new());
    let draw = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| draw.borrow_mut().run(ui));
    fixture.idle(12);

    let description = fixture.by_label("What were you trying to do? What went wrong?").expect("the description");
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
    let details = fixture.by_label("Include system details");
    assert_eq!(details.is_some(), can_collect, "the consent box follows the build's diagnostics support");
    if let Some(details) = details {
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
