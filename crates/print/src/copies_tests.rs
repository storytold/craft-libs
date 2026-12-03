//! photocraft#14132: a job asks for 1 to 9999 copies, as the reference print dialog allows; every backend sends at
//! most [`MOST_COPIES`] and the dialog's copies setting takes them.

use super::*;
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

/// A driver that can't collate takes collated copies as a job each ([`send_copies`]): the jobs it was given, and the
/// error the submission ends with.
fn non_collating_driver(copies: usize, cancel: &Cancel, mut on_copy: impl FnMut(usize) -> Result<(), String>) -> (Vec<usize>, Result<usize, Error>) {
    let mut jobs = Vec::new();
    let result = send_copies(copies, cancel, |copy| {
        jobs.push(copy);
        on_copy(copy)
    });
    (jobs, result)
}

/// FredApps on #3736: with 9999 copies a driver that can't collate gets up to 9999 jobs, so they stay countable,
/// cancellable between jobs and stop at the first failed one.
#[trial]
fn a_non_collating_driver_gets_one_job_per_copy_up_to_the_most_copies() {
    for copies in [1, 3, MOST_COPIES as usize] {
        let cancel = Cancel::new();
        assert_eq!(cancel.start_sending(), Ok(()));
        let (jobs, result) = non_collating_driver(copies, &cancel, |_| Ok(()));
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
        Ok(())
    });
    assert_eq!(jobs, [0, 1, 2], "no job after the cancel");
    let Err(Error::Spool(message)) = result else { panic!("a cancel midway is an error: {result:?}") };
    assert!(message.starts_with("3 of 9999 copies were sent") && message.contains("cancelled"), "{message}");
}

#[trial]
fn a_failed_copy_stops_the_rest_and_says_how_many_were_sent() {
    let cancel = Cancel::new();
    assert_eq!(cancel.start_sending(), Ok(()));
    let (jobs, result) = non_collating_driver(9999, &cancel, |copy| if copy == 3 { Err("paper jam".into()) } else { Ok(()) });
    assert_eq!(jobs, [0, 1, 2, 3], "no job after the failed one");
    assert_eq!(result, Err(Error::Spool("3 of 9999 copies were sent, each as a job of its own, and the next was not: paper jam".into())));
    // The first copy failing is the driver's error as it is.
    let (jobs, result) = non_collating_driver(5, &cancel, |_| Err("offline".into()));
    assert_eq!((jobs, result), (vec![0], Err(Error::Spool("offline".into()))));
}

/// Losing the app (the print helper's parent) keeps every copy of a job being sent; it cancels only a job with
/// nothing sent.
#[trial]
fn losing_the_app_cancels_only_an_unsent_job() {
    let sending = Cancel::new();
    assert_eq!(sending.start_sending(), Ok(()));
    assert!(!sending.cancel_unsent());
    let (jobs, result) = non_collating_driver(4, &sending, |_| Ok(()));
    assert_eq!((jobs.len(), result), (4, Ok(4)), "every copy is sent");
    let pending = Cancel::new();
    assert!(pending.cancel_unsent());
    assert!(pending.start_sending().is_err(), "an unsent job never starts");
}
