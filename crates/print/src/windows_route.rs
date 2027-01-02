//! Which Windows print path a job takes ([`WindowsRoute`]), how a failed page is named, and how a
//! failed job on the GDI path is reported. The module compiles under `cfg(any(windows, test))`, so
//! these rules are tested on every platform; `windows.rs` holds the calls into the spooler.

use crate::WindowsRoute;
use crate::sheets::Repeat;
use crate::submission::{Failure, JobId, NativeStatus, Receipt};

/// The end of the receipt of a job with grayscale pages that the driver prints in color mode.
pub(crate) const COLOR_MODE_KEPT: &str = " in grayscale; the driver kept color mode, so monochrome toner and charging are not guaranteed";

/// How an error names page `index` (counted from 0) of the file sent to Windows: the number, from
/// 1, of the page in the caller's document of `pages` pages, and the text that goes before the
/// message. The text names the copy when craft-print arranged the copies in the file (`repeat`),
/// and is empty otherwise. A blank back added between copies has the number of the page it is the
/// back of, and the text says that it is the back.
pub(crate) fn document_page(index: u32, pages: usize, repeat: Option<Repeat>) -> (u32, String) {
    let Some(repeat) = repeat else { return (index.saturating_add(1), String::new()) };
    let (page, copy) = repeat.source(pages, index as usize);
    let number = u32::try_from(page.saturating_add(1).min(pages)).unwrap_or(u32::MAX);
    let place = format!("Copy {} of {}", copy + 1, repeat.copies);
    if page < pages { (number, format!("{place}: ")) } else { (number, format!("{place}, the blank back of page {number}: ")) }
}

/// The page, counted from 0, that winprint prints after it reports `processed` of `total` pages, or
/// `None` once it has reported them all. It reports 0 pages before the first one, so an error that
/// comes between two reports is an error of this page.
pub(crate) fn page_after(processed: u32, total: u32) -> Option<u32> {
    (processed < total).then_some(processed)
}

/// The text that goes before an error that has no page number itself, for the page `printing`
/// ([`page_after`]) that was being printed when it came: "Page 2: ", after the copy as in
/// [`document_page`]. Empty when no page was being printed.
pub(crate) fn unnumbered_page(printing: Option<u32>, pages: usize, repeat: Option<Repeat>) -> String {
    let Some(index) = printing else { return String::new() };
    let (number, place) = document_page(index, pages, repeat);
    // The place of a blank back already has the number of its page.
    let blank_back = repeat.is_some_and(|r| r.source(pages, index as usize).0 >= pages);
    if blank_back { place } else { format!("{place}Page {number}: ") }
}

/// The path a Windows job takes to the driver, settled before anything is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Direct2D into the XPS print API.
    Xps,
    /// Bitmaps on a GDI printer DC.
    Gdi,
}

/// Whether the installed driver of the queue `name` renders XPS itself, as `read` answers for that
/// name. `read` gives `None` when the queue's driver is not installed on this computer. The answer
/// is `None` then, when `read` fails, and when `name` is not one of `queues`, which is settled
/// without calling `read`.
pub(crate) fn installed_xps_driver<'a>(
    name: &str,
    queues: impl IntoIterator<Item = &'a str>,
    read: impl FnOnce(&str) -> std::io::Result<Option<bool>>,
) -> Option<bool> {
    if !queues.into_iter().any(|queue| queue == name) {
        return None;
    }
    read(name).unwrap_or_else(|error| {
        log::debug!("printing: the driver of {name} can't be read: {error}");
        None
    })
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

    /// A driver that is not installed has no answer, and a name that is not listed exactly is not
    /// asked about.
    #[trial]
    fn only_the_installed_driver_of_a_listed_queue_is_read() {
        let queues = ["Office", r"\\server\Büro 2"];
        let unreadable = || Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        for name in queues {
            for (read, expected) in [(Ok(Some(true)), Some(true)), (Ok(Some(false)), Some(false)), (Ok(None), None), (unreadable(), None)] {
                let text = format!("{name}: {read:?}");
                let mut asked = Vec::new();
                let answer = installed_xps_driver(name, queues, |name| {
                    asked.push(name.to_owned());
                    read
                });
                assert_eq!(answer, expected, "{text}");
                assert_eq!(asked, [name], "{text}");
            }
        }
        for name in ["", " ", "office", "Office ", r"\\server\Other"] {
            assert_eq!(installed_xps_driver(name, queues, |name| panic!("{name:?} was asked about")), None, "{name:?}");
        }
        assert_eq!(installed_xps_driver("Office", [], |name| panic!("{name:?} was asked about")), None);
    }

    #[trial]
    fn a_page_of_arranged_copies_is_named_by_its_page_in_the_document_and_its_copy() {
        let named = |pages: usize, repeat: Repeat, total: u32| -> Vec<(u32, String)> {
            (0..total).map(|index| document_page(index, pages, Some(repeat))).collect()
        };
        let copy = |page: u32, copy: &str| (page, format!("Copy {copy}: "));
        let blank = |page: u32, copy: &str| (page, format!("Copy {copy}, the blank back of page {page}: "));

        // Three pages, two copies: 1 2 3 1 2 3, and 1 1 2 2 3 3 uncollated.
        let collated = Repeat { copies: 2, two_sided: false, collate: true };
        assert_eq!(
            named(3, collated, 6),
            [copy(1, "1 of 2"), copy(2, "1 of 2"), copy(3, "1 of 2"), copy(1, "2 of 2"), copy(2, "2 of 2"), copy(3, "2 of 2")]
        );
        assert_eq!(
            named(3, Repeat { collate: false, ..collated }, 6),
            [copy(1, "1 of 2"), copy(1, "2 of 2"), copy(2, "1 of 2"), copy(2, "2 of 2"), copy(3, "1 of 2"), copy(3, "2 of 2")]
        );

        // Two-sided, the odd last page has a blank back in every copy but the last.
        let two_sided = Repeat { two_sided: true, ..collated };
        assert_eq!(
            named(3, two_sided, 7),
            [copy(1, "1 of 2"), copy(2, "1 of 2"), copy(3, "1 of 2"), blank(3, "1 of 2"), copy(1, "2 of 2"), copy(2, "2 of 2"), copy(3, "2 of 2")]
        );
        assert_eq!(
            named(3, Repeat { collate: false, ..two_sided }, 7),
            [copy(1, "1 of 2"), copy(2, "1 of 2"), copy(1, "2 of 2"), copy(2, "2 of 2"), copy(3, "1 of 2"), blank(3, "1 of 2"), copy(3, "2 of 2")]
        );
    }

    #[trial]
    fn a_page_of_a_job_without_arranged_copies_keeps_its_number() {
        assert_eq!(document_page(0, 3, None), (1, String::new()));
        assert_eq!(document_page(2, 3, None), (3, String::new()));
    }

    #[trial]
    fn an_error_without_a_page_number_gets_the_page_that_was_being_printed() {
        assert_eq!(page_after(0, 2), Some(0));
        assert_eq!(page_after(1, 2), Some(1));
        assert_eq!(page_after(2, 2), None, "every page has been printed");

        let repeat = Some(Repeat { copies: 2, two_sided: true, collate: true });
        assert_eq!(unnumbered_page(Some(1), 3, None), "Page 2: ");
        assert_eq!(unnumbered_page(Some(3), 3, repeat), "Copy 1 of 2, the blank back of page 3: ");
        assert_eq!(unnumbered_page(Some(4), 3, repeat), "Copy 2 of 2: Page 1: ");
        assert_eq!(unnumbered_page(None, 3, repeat), "");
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
}
