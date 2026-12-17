//! Which Windows print path a job takes ([`WindowsRoute`]), and how a failed job on the GDI path
//! is reported. The module compiles under `cfg(any(windows, test))`, so these rules are tested on
//! every platform; `windows.rs` holds the calls into the spooler.

use crate::WindowsRoute;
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
}
