//! photocraft#14132: a job asks for 1 to 9999 copies, as the reference print dialog allows; every backend sends at
//! most [`MOST_COPIES`] and the dialog's copies setting takes them.

use super::*;
use crate::submission::{Failure, JobId, Receipt};
use craft_ui::testing::trial;

/// Each row: the copies asked for and the copies sent.
const ROWS: [(u32, u32); 6] = [(1, 1), (999, 999), (1000, 1000), (9999, 9999), (10000, 9999), (0, 1)];

#[trial]
fn every_backend_sends_up_to_9999_copies() {
    assert_eq!(MOST_COPIES, 9999);
    for (asked, sent) in ROWS {
        let job = Job { copies: asked, ..Job::default() };
        let args = lp_args(&job);
        let n = args.iter().position(|arg| arg == "-n").and_then(|at| args.get(at + 1));
        assert_eq!(n, Some(&sent.to_string()), "lp -n for {asked}: {args:?}");
        assert!(windows_preview(&job, None).contains(&format!("copies={sent}")), "the Windows job for {asked}");
        let ticket = ticket::ticket_xml(&job, false);
        assert!(ticket.contains(&format!(">{sent}</psf:Value>")), "the print ticket for {asked}: {ticket}");
    }
}

/// The direct CUPS transport refuses only counts past the range, before any endpoint is tried.
#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn direct_cups_takes_up_to_9999_copies() {
    let destination = cups::Destination { name: "Office".into(), is_class: false };
    let refusal = |copies: u32| match cups::submit_as_at(&[], &destination, b"%PDF", &Job { copies, ..Job::default() }, "someone") {
        Err(Error::Spool(message)) => message,
        other => panic!("{copies}: {other:?}"),
    };
    for copies in [1, 1000, 9999] {
        assert_eq!(refusal(copies), "no CUPS endpoint selected", "{copies} copies are taken");
    }
    for copies in [0, 10000] {
        assert_eq!(refusal(copies), "copies must be between 1 and 9999", "{copies} copies are refused");
    }
}

/// The print dialog's copies setting takes 1 to 9999 through automation and refuses the rest.
#[cfg(feature = "ui")]
#[trial]
fn the_dialog_copies_take_up_to_9999() {
    use craft_ui::dialog::StackDialog as _;
    use craft_ui::patterns::form_dialogs::DialogFields;
    let mut dialog = ui::HostedPrint::new(ui::State::default(), DialogFields::default(), Vec::new());
    let ctx = egui::Context::default();
    for copies in [1, 1000, 9999] {
        dialog.set_json_field(&ctx, "copies", serde_json::json!(copies)).unwrap_or_else(|e| panic!("{copies}: {e}"));
        assert_eq!(dialog.state().settings.copies, copies);
    }
    for copies in [0, 10000] {
        assert!(dialog.set_json_field(&ctx, "copies", serde_json::json!(copies)).is_err(), "{copies} is refused");
    }
}

/// A driver that can't collate takes collated copies as a job each, through the check the Windows copy loop makes
/// before each one ([`next_copy`]); a copy's own submission (`on_copy`) is the stand-in driver. Answers the jobs it
/// was given and how the submission ended.
fn non_collating_driver(copies: usize, cancel: &Cancel, mut on_copy: impl FnMut(usize)) -> (Vec<usize>, Result<usize, Failure>) {
    let mut jobs = Vec::new();
    let mut accepted = None;
    for copy in 0..copies {
        if let Err(failure) = next_copy(copy, copies, cancel, accepted.as_ref()) {
            return (jobs, Err(failure));
        }
        jobs.push(copy);
        on_copy(copy);
        accepted.get_or_insert_with(|| Receipt { message: "queued job 7".into(), job_id: Some(JobId::Windows(7)), status: None });
    }
    (jobs, Ok(copies))
}

/// FredApps on #3736: with 9999 copies a driver that can't collate gets up to 9999 jobs, so they stay countable and
/// cancellable between jobs.
#[trial]
fn a_non_collating_driver_gets_one_job_per_copy_up_to_the_most_copies() {
    for copies in [1, 3, MOST_COPIES as usize] {
        let cancel = Cancel::new();
        assert_eq!(cancel.start_sending(), Ok(()));
        let (jobs, result) = non_collating_driver(copies, &cancel, |_| {});
        assert_eq!(jobs.len(), copies, "{copies} copies are {copies} jobs");
        assert_eq!(result, Ok(copies));
    }
}

#[trial]
fn a_cancel_between_copies_sends_no_further_job_and_says_how_many_were_sent() {
    let cancel = Cancel::new();
    assert_eq!(cancel.start_sending(), Ok(()));
    let ui = cancel.clone();
    let (jobs, result) = non_collating_driver(9999, &cancel, |copy| {
        if copy == 2 {
            assert!(!ui.cancel(), "the copy under way still completes");
        }
    });
    assert_eq!(jobs, [0, 1, 2], "no job after the cancel");
    let Err(Failure::OutcomeUnknown { message, receipt: Some(receipt), .. }) = result else {
        panic!("a cancel midway is an error that keeps the queue's receipt: {result:?}")
    };
    assert_eq!(message, "3 of 9999 copies were sent, each as a job of its own, and the rest were cancelled");
    assert_eq!(receipt.job_id, Some(JobId::Windows(7)), "the queue's acknowledgement of the copies sent");
}

/// Without a queue acknowledgement (the GDI route has none), the receipt says how many copies reached the queue.
#[trial]
fn a_cancel_between_copies_without_a_receipt_counts_the_copies() {
    let cancel = Cancel::new();
    assert_eq!(cancel.start_sending(), Ok(()));
    assert!(!cancel.cancel());
    assert_eq!(next_copy(0, 5, &cancel, None), Ok(()), "the first copy is the job under way");
    let Err(Failure::OutcomeUnknown { receipt: Some(receipt), .. }) = next_copy(4, 5, &cancel, None) else { panic!("stops before copy 5") };
    assert_eq!(receipt.message, "4 of 5 copies reached the queue, each as a job of its own");
}

/// craft-libs#3736 (autocraft review): an app shutting down, or a print helper that loses its parent, cancels only a
/// job with nothing sent ([`Cancel::cancel_unsent`]); a job being sent keeps every copy.
#[trial]
fn shutdown_and_losing_the_app_cancel_only_an_unsent_job() {
    let sending = Cancel::new();
    assert_eq!(sending.start_sending(), Ok(()));
    assert!(!sending.cancel_unsent());
    let (jobs, result) = non_collating_driver(4, &sending, |copy| {
        if copy == 1 {
            assert!(!sending.cancel_unsent(), "a shutdown during the copies");
        }
    });
    assert_eq!((jobs.len(), result), (4, Ok(4)), "every copy is sent");
    let pending = Cancel::new();
    assert!(pending.cancel_unsent());
    assert!(pending.start_sending().is_err(), "an unsent job never starts");
}
