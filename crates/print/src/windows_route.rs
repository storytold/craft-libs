//! Which Windows print path a job takes ([`WindowsRoute`]), and how a failed job on the GDI path
//! is reported. The module compiles under `cfg(any(windows, test))`, so these rules are tested on
//! every platform; `windows.rs` holds the calls into the spooler.

use crate::WindowsRoute;
use crate::sheets::{MAX_PAGES, MAX_REPEATED, NotRepeated};
use crate::submission::{Failure, JobId, NativeStatus, Receipt};

/// The path a Windows job takes to the driver, settled before anything is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Direct2D into the XPS print API.
    Xps,
    /// Bitmaps on a GDI printer DC.
    Gdi,
}

/// The path for `requested` on a queue whose driver renders XPS itself (`Some(true)`), does not
/// (`Some(false)`), or could not be asked (`None`). [`WindowsRoute::GdiRaster`] is refused, with
/// nothing sent, unless the driver is known not to render XPS.
pub(crate) fn route(requested: WindowsRoute, xps_driver: Option<bool>) -> Result<Route, Failure> {
    match (requested, xps_driver) {
        (WindowsRoute::Xps, _) => Ok(Route::Xps),
        (WindowsRoute::GdiRaster, Some(false)) => Ok(Route::Gdi),
        (WindowsRoute::GdiRaster, Some(true)) => Err(Failure::not_submitted(
            "the printer's driver renders XPS itself, so the GDI raster route is not used for it; print on the XPS route. Nothing was sent",
        )),
        (WindowsRoute::GdiRaster, None) => Err(Failure::not_submitted(
            "whether the printer's driver renders XPS could not be read, so the GDI raster route was not used. Nothing was sent",
        )),
    }
}

/// Where a job on the GDI path stood when it failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GdiStage {
    /// Before `StartDoc` created a spooler job: nothing reached the queue.
    BeforeJob,
    /// After the spooler job was created, with its ID when the error names it.
    InJob(Option<u32>),
}

/// The failure of copy `copy` (counted from 0) of a job sent as `jobs` jobs on the GDI path. The
/// spooler reported each earlier copy printed or sent to the printer whole, so a failure after the
/// first copy is [`Failure::OutcomeUnknown`] with a receipt that counts them. A failure after the spooler job was created is also
/// [`Failure::OutcomeUnknown`], with the job's ID when the error names it: pages a printer had
/// already taken can still come out. Only a failure of the first copy before its job existed is
/// [`Failure::NotSubmitted`].
pub(crate) fn gdi_failure(stage: GdiStage, message: String, status: Option<NativeStatus>, copy: usize, jobs: usize) -> Failure {
    let job_id = match stage {
        GdiStage::InJob(id) => id,
        GdiStage::BeforeJob => None,
    };
    if copy > 0 {
        let receipt = Receipt {
            message: format!("{copy} of {jobs} copies printed or reached the printer, each as a job of its own"),
            job_id: job_id.map(JobId::Windows),
            status: None,
        };
        return Failure::OutcomeUnknown { message, status, receipt: Some(receipt) };
    }
    match stage {
        GdiStage::BeforeJob => Failure::not_submitted(message).with_status(status),
        GdiStage::InJob(id) => {
            let receipt = id.map(|id| Receipt { message: format!("Windows queue job {id}"), job_id: Some(JobId::Windows(id)), status: None });
            Failure::OutcomeUnknown { message, status, receipt }
        }
    }
}

/// The failure of copy `copy` (counted from 0) of a job sent as `jobs` jobs on the XPS path, with the
/// driver's `message` and `status` and the queue's acknowledgement so far (`receipt`, from this copy or
/// an earlier one). After the first copy the earlier copies reached the queue, so the failure is
/// [`Failure::OutcomeUnknown`] and its message starts by counting them, whether or not the queue
/// acknowledged one; without an acknowledgement the receipt counts them too. A first copy with an
/// acknowledgement is [`Failure::OutcomeUnknown`] as well. Otherwise it is [`Failure::NotSubmitted`]
/// when the error came `before_queue`, else [`Failure::OutcomeUnknown`].
pub(crate) fn xps_failure(
    message: String,
    status: Option<NativeStatus>,
    receipt: Option<Receipt>,
    before_queue: bool,
    copy: usize,
    jobs: usize,
) -> Failure {
    if copy > 0 {
        let counted = format!("{copy} of {jobs} copies reached the queue, each as a job of its own");
        let message = format!("{counted}; {message}");
        let receipt = receipt.unwrap_or_else(|| Receipt::message(counted));
        return Failure::OutcomeUnknown { message, status, receipt: Some(receipt) };
    }
    match receipt {
        Some(receipt) => Failure::OutcomeUnknown { message, status, receipt: Some(receipt) },
        None if before_queue => Failure::NotSubmitted { message, status },
        None => Failure::OutcomeUnknown { message, status, receipt: None },
    }
}

/// The most jobs one request sends when each copy is a job of its own ([`copy_jobs`]). It is lower
/// than [`crate::MOST_COPIES`], which a driver or one combined document takes as a single job: here
/// every copy adds an entry to the print queue.
pub(crate) const MOST_COPY_JOBS: u32 = 999;

/// The jobs that print `copies` copies that can't share one job for `cause`, on a driver that can't
/// print them itself: one per copy when the copies are `in_sets` (collated, or of a single page).
/// Refused, with nothing sent, past [`MOST_COPY_JOBS`], so fewer copies than asked are never
/// printed quietly, and when only one job keeps the order ([`copy_order_refusal`]): uncollated
/// pages, or a driver that multiplies copies (`keep_one_job`).
pub(crate) fn copy_jobs(cause: CopyRefusal, copies: u32, in_sets: bool, keep_one_job: bool) -> Result<u32, Failure> {
    if !in_sets || keep_one_job {
        return Err(copy_order_refusal(cause, keep_one_job, copies));
    }
    if copies > MOST_COPY_JOBS {
        return Err(Failure::not_submitted(format!(
            "the printer's driver can't print these copies itself and they can't be arranged in one job, so each copy would be a job of its \
             own, and at most {MOST_COPY_JOBS} are sent at a time; print {MOST_COPY_JOBS} copies or fewer at a time. Nothing was sent"
        )));
    }
    Ok(copies)
}

/// Why a job's copies could not be arranged for a driver that can't print them itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyRefusal {
    /// The job's two-sided, pages-per-sheet, binding or stapling settings keep the copies from
    /// sharing one job (`ticket::one_job_sides` is `None`).
    Layout,
    /// The copies can't be written into one PDF.
    Repeat(NotRepeated),
}

/// The refusal, before anything is sent, of copies that must share one job and can't: why, and
/// what the user can change. `keep_one_job` is a driver that multiplies copies, so every copy must
/// be in one job and ticking Collate doesn't help; otherwise the job is uncollated, and Collate
/// sends each copy as a job of its own, up to [`MOST_COPY_JOBS`] `copies`. Printing fewer copies is
/// suggested only where the copy count is the cause, and one copy at a time where only that helps.
fn copy_order_refusal(cause: CopyRefusal, keep_one_job: bool, copies: u32) -> Failure {
    let driver = if keep_one_job {
        "the printer's driver doesn't reliably order copies, so they must be arranged in one job"
    } else {
        "the printer's driver can't print these copies itself, so uncollated copies must be arranged in one job"
    };
    let collate_helps = !keep_one_job && copies <= MOST_COPY_JOBS;
    let collate = if collate_helps { "tick Collate, " } else { "" };
    let (why, what) = match cause {
        CopyRefusal::Layout => (
            "this job's two-sided, pages-per-sheet, binding or stapling settings don't allow that".to_owned(),
            format!("{collate}print one copy at a time, or change those settings"),
        ),
        CopyRefusal::Repeat(NotRepeated::TooManyPages) => (
            format!("these copies would take more than {} pages, the most one job takes", grouped(MAX_PAGES)),
            if collate_helps { "tick Collate or print fewer copies".to_owned() } else { "print fewer copies".to_owned() },
        ),
        CopyRefusal::Repeat(NotRepeated::TooLarge) => (
            format!("these copies would take more than {} MB of page data, the most one job takes", MAX_REPEATED >> 20),
            if collate_helps { "tick Collate or print fewer copies".to_owned() } else { "print fewer copies".to_owned() },
        ),
        CopyRefusal::Repeat(NotRepeated::Encrypted) => (
            "an encrypted PDF's pages can't be copied into one job, whatever the number of copies".to_owned(),
            format!("{collate}print one copy at a time, or print an unencrypted copy of the document"),
        ),
        CopyRefusal::Repeat(NotRepeated::Annotated) => (
            "a page has annotations, which can't be copied into one job, whatever the number of copies".to_owned(),
            format!("{collate}print one copy at a time, or flatten the annotations into the pages"),
        ),
        CopyRefusal::Repeat(NotRepeated::NoCatalog) => (
            "the PDF doesn't name its catalog, so its pages can't be copied into one job".to_owned(),
            if collate_helps { "tick Collate or print one copy at a time".to_owned() } else { "print one copy at a time".to_owned() },
        ),
    };
    Failure::not_submitted(format!("{driver}, but {why}; {what}. Nothing was sent"))
}

/// `n` with a comma between each group of three digits, as the messages write counts.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn the_gdi_route_is_taken_only_for_a_driver_known_not_to_render_xps() {
        assert_eq!(route(WindowsRoute::GdiRaster, Some(false)), Ok(Route::Gdi));
        for xps_driver in [Some(true), None] {
            let refused = route(WindowsRoute::GdiRaster, xps_driver);
            assert!(matches!(refused, Err(Failure::NotSubmitted { status: None, .. })), "{xps_driver:?}: {refused:?}");
        }
        for xps_driver in [Some(true), Some(false), None] {
            assert_eq!(route(WindowsRoute::Xps, xps_driver), Ok(Route::Xps), "{xps_driver:?}");
        }
    }

    #[trial]
    fn a_gdi_failure_before_the_spooler_job_exists_is_not_sent() {
        let status = Some(NativeStatus::WindowsHResult(0x8007_0005_u32 as i32));
        let failure = gdi_failure(GdiStage::BeforeJob, "StartDocW failed".into(), status, 0, 1);
        assert_eq!(failure, Failure::NotSubmitted { message: "StartDocW failed".into(), status });
    }

    #[trial]
    fn a_gdi_failure_inside_a_spooler_job_may_have_printed_and_names_the_job() {
        let failure = gdi_failure(GdiStage::InJob(Some(41)), "deleted".into(), None, 0, 1);
        let Failure::OutcomeUnknown { receipt: Some(receipt), .. } = failure else { panic!("{failure:?}") };
        assert_eq!(receipt.job_id, Some(JobId::Windows(41)));
        let failure = gdi_failure(GdiStage::InJob(None), "EndPage failed".into(), None, 0, 1);
        assert!(matches!(failure, Failure::OutcomeUnknown { receipt: None, .. }), "{failure:?}");
    }

    #[trial]
    fn a_gdi_failure_after_the_first_copy_printed_is_never_reported_as_not_sent() {
        for stage in [GdiStage::BeforeJob, GdiStage::InJob(None), GdiStage::InJob(Some(9))] {
            let failure = gdi_failure(stage, "failed".into(), None, 2, 3);
            let Failure::OutcomeUnknown { receipt: Some(receipt), .. } = &failure else { panic!("{stage:?}: {failure:?}") };
            assert!(receipt.message.starts_with("2 of 3 copies printed"), "{stage:?}: {receipt:?}");
            assert_eq!(receipt.job_id, if stage == GdiStage::InJob(Some(9)) { Some(JobId::Windows(9)) } else { None });
        }
    }

    /// CodeRabbit on #3736: a later copy's failure counts the copies that reached the queue, also
    /// when an earlier copy left the queue's acknowledgement, which the failure keeps.
    #[trial]
    fn an_xps_failure_after_the_first_copy_counts_the_copies_sent() {
        let queued = Receipt { message: "queued job 7".into(), job_id: Some(JobId::Windows(7)), status: None };
        let status = Some(NativeStatus::WindowsHResult(0x8007_0005_u32 as i32));
        let failure = xps_failure("the driver failed".into(), status, Some(queued.clone()), true, 999, 1000);
        assert_eq!(
            failure,
            Failure::OutcomeUnknown {
                message: "999 of 1000 copies reached the queue, each as a job of its own; the driver failed".into(),
                status,
                receipt: Some(queued),
            }
        );
        let failure = xps_failure("the driver failed".into(), None, None, true, 2, 3);
        let Failure::OutcomeUnknown { message, receipt: Some(receipt), .. } = failure else { panic!("{failure:?}") };
        assert_eq!(message, "2 of 3 copies reached the queue, each as a job of its own; the driver failed");
        assert_eq!(receipt.message, "2 of 3 copies reached the queue, each as a job of its own");
    }

    #[trial]
    fn an_xps_failure_of_the_first_copy_keeps_the_drivers_message() {
        let status = Some(NativeStatus::WindowsHResult(0x8007_0005_u32 as i32));
        assert_eq!(xps_failure("refused".into(), status, None, true, 0, 3), Failure::NotSubmitted { message: "refused".into(), status });
        assert_eq!(
            xps_failure("lost".into(), None, None, false, 0, 3),
            Failure::OutcomeUnknown { message: "lost".into(), status: None, receipt: None }
        );
        let queued = Receipt { message: "queued job 7".into(), job_id: Some(JobId::Windows(7)), status: None };
        assert_eq!(
            xps_failure("lost".into(), None, Some(queued.clone()), true, 0, 3),
            Failure::OutcomeUnknown { message: "lost".into(), status: None, receipt: Some(queued) }
        );
    }

    /// CodeRabbit on #3736: a refusal says why the copies can't be arranged and what to change.
    /// Collate is offered only where it sends a job per copy, fewer copies only where the count is
    /// the cause, and every refusal says nothing was sent.
    #[trial]
    fn a_copy_refusal_says_why_and_what_to_change() {
        use NotRepeated::*;
        let message = |cause, keep_one_job| match copy_order_refusal(cause, keep_one_job, 2) {
            Failure::NotSubmitted { message, status: None } => message,
            other => panic!("{cause:?}: {other:?}"),
        };
        let cases: [(CopyRefusal, bool, &[&str], &[&str]); 12] = [
            (CopyRefusal::Layout, false, &["binding or stapling", "tick Collate", "one copy at a time"], &["fewer"]),
            (CopyRefusal::Layout, true, &["binding or stapling", "one copy at a time"], &["Collate", "fewer"]),
            (CopyRefusal::Repeat(TooManyPages), false, &["more than 100,000 pages", "tick Collate or print fewer copies"], &[]),
            (CopyRefusal::Repeat(TooManyPages), true, &["more than 100,000 pages", "; print fewer copies"], &["Collate"]),
            (CopyRefusal::Repeat(TooLarge), false, &["more than 64 MB", "tick Collate or print fewer copies"], &[]),
            (CopyRefusal::Repeat(TooLarge), true, &["more than 64 MB", "; print fewer copies"], &["Collate"]),
            (
                CopyRefusal::Repeat(Encrypted),
                false,
                &["encrypted", "copied into one job, whatever", "tick Collate", "unencrypted copy"],
                &["fewer", "repeated"],
            ),
            (
                CopyRefusal::Repeat(Encrypted),
                true,
                &["encrypted", "copied into one job, whatever", "one copy at a time", "unencrypted copy"],
                &["Collate", "fewer", "repeated"],
            ),
            (CopyRefusal::Repeat(Annotated), false, &["annotations, which can't be copied", "tick Collate", "flatten"], &["fewer", "repeated"]),
            (
                CopyRefusal::Repeat(Annotated),
                true,
                &["annotations, which can't be copied", "one copy at a time", "flatten"],
                &["Collate", "fewer", "repeated"],
            ),
            (CopyRefusal::Repeat(NoCatalog), false, &["doesn't name its catalog", "; tick Collate or print one copy at a time. "], &["fewer"]),
            (CopyRefusal::Repeat(NoCatalog), true, &["doesn't name its catalog", "; print one copy at a time. "], &["Collate", "fewer"]),
        ];
        for (cause, keep_one_job, has, lacks) in cases {
            let text = message(cause, keep_one_job);
            assert!(text.ends_with(". Nothing was sent"), "{text}");
            let driver = if keep_one_job { "doesn't reliably order copies" } else { "can't print these copies itself" };
            assert!(text.contains(driver), "{text}");
            for part in has {
                assert!(text.contains(part), "{cause:?} {keep_one_job}: {part:?} in {text}");
            }
            for part in lacks {
                assert!(!text.contains(part), "{cause:?} {keep_one_job}: no {part:?} in {text}");
            }
        }
        assert_eq!(
            message(CopyRefusal::Repeat(TooManyPages), false),
            "the printer's driver can't print these copies itself, so uncollated copies must be arranged in one job, but these copies \
             would take more than 100,000 pages, the most one job takes; tick Collate or print fewer copies. Nothing was sent"
        );
    }

    #[trial]
    fn counts_are_written_with_thousands_commas() {
        for (n, text) in [(0, "0"), (999, "999"), (1000, "1,000"), (64_000, "64,000"), (100_000, "100,000"), (1_234_567, "1,234,567")] {
            assert_eq!(grouped(n), text);
        }
    }
}
