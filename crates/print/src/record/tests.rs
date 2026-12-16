use std::sync::Arc;

use craft_host::InlineJobs;
use craft_ui::testing::trial;

use super::*;
use crate::spool::Spool;
use crate::tests::windows_native::{LETTER, TestPage, test_pdf};

fn sheets(plan: SheetPlan) -> Vec<Sheet> {
    match plan {
        SheetPlan::Planned(sheets) => sheets,
        SheetPlan::Unknown(why) => panic!("no sheet plan: {why}"),
    }
}

fn two_sided(job_sides: Duplex, copies: u32, collate: bool) -> Job {
    Job { duplex: Some(job_sides), copies, collate, ..Job::default() }
}

#[trial]
fn an_odd_two_sided_set_ends_on_a_blank_back_so_no_copy_starts_on_a_back() {
    let pdf = test_pdf(&[LETTER; 3], false);
    for collate in [true, false] {
        let recording = Recording::of(&pdf, &two_sided(Duplex::LongEdge, 2, collate)).unwrap();
        let sheets = sheets(recording.sheets);
        // Every page of every copy is on a front or a back exactly once, and the blank backs are
        // one per copy, after the last page.
        for copy in 1..=2 {
            let mut printed: Vec<usize> = sheets
                .iter()
                .filter(|s| s.copy == copy)
                .flat_map(|s| [Some(s.front), if let Back::Page(p) = s.back { Some(p) } else { None }])
                .flatten()
                .collect();
            printed.sort_unstable();
            assert_eq!(printed, [0, 1, 2], "copy {copy}, collate {collate}");
            let blanks: Vec<&Sheet> = sheets.iter().filter(|s| s.copy == copy && s.back == Back::Blank).collect();
            assert_eq!(blanks.len(), 1);
            assert!(blanks.iter().all(|s| s.front == 2));
        }
        // No sheet carries pages of two copies, so page 1 of copy 2 is always on a front.
        assert!(sheets.iter().all(|s| s.back != Back::Page(0)));
    }
    // Collated: the whole first set comes out before the second. Uncollated: each sheet's copies together.
    let collated = sheets(Recording::of(&pdf, &two_sided(Duplex::LongEdge, 2, true)).unwrap().sheets);
    assert!(collated.windows(2).all(|w| w[0].copy <= w[1].copy));
    let uncollated = sheets(Recording::of(&pdf, &two_sided(Duplex::LongEdge, 2, false)).unwrap().sheets);
    assert!(uncollated.windows(2).all(|w| w[0].front <= w[1].front));
}

#[trial]
fn the_flip_edge_is_recorded_as_asked_and_a_printer_default_is_not_guessed() {
    let pdf = test_pdf(&[LETTER; 2], false);
    let long = Recording::of(&pdf, &two_sided(Duplex::LongEdge, 1, true)).unwrap();
    let short = Recording::of(&pdf, &two_sided(Duplex::ShortEdge, 1, true)).unwrap();
    assert_eq!(long.settings.sides, Sides::LongEdge);
    assert_eq!(short.settings.sides, Sides::ShortEdge);
    // The edge changes how the back is turned, not which pages share a sheet; an even set has no blank back.
    assert_eq!(long.sheets, short.sheets);
    assert!(sheets(long.sheets).iter().all(|s| matches!(s.back, Back::Page(_))));
    let one_sided = Recording::of(&pdf, &two_sided(Duplex::Off, 1, true)).unwrap();
    assert!(sheets(one_sided.sheets).iter().all(|s| s.back == Back::OneSided));
    let default = Recording::of(&pdf, &Job::default()).unwrap();
    assert_eq!(default.settings.sides, Sides::PrinterDefault);
    assert!(matches!(default.sheets, SheetPlan::Unknown(_)));
}

#[trial]
fn actual_size_records_each_page_at_its_physical_size() {
    let landscape = TestPage { media: Some([0.0, 0.0, 612.0, 792.0]), crop: None, rotate: Some(90) };
    let cropped = TestPage { media: Some([0.0, 0.0, 612.0, 792.0]), crop: Some([36.0, 36.0, 576.0, 756.0]), rotate: None };
    let pdf = test_pdf(&[LETTER, landscape, cropped], true);
    let exact = Recording::of(&pdf, &Job::default()).unwrap();
    assert_eq!(exact.settings.scaling, Fit::ActualSize);
    let Pages::Read(pages) = &exact.pages else { panic!("pages unread: {:?}", exact.pages) };
    assert_eq!(pages.len(), 3);
    // A portrait sheet is taller than wide; the turned one wider than tall; the cropped one smaller.
    assert!(pages[0].height_pt > pages[0].width_pt);
    assert!(pages[1].width_pt > pages[1].height_pt);
    assert_eq!((pages[1].width_pt, pages[1].height_pt), (pages[0].height_pt, pages[0].width_pt));
    assert!(pages[2].width_pt < pages[0].width_pt && pages[2].height_pt < pages[0].height_pt);
    // Millimetres and points describe the same sheet: Letter is 215.9 mm wide.
    assert!((pages[0].width_mm - 215.9).abs() < 0.01);
    let fitted = Recording::of(&pdf, &Job { scaling: Scaling::ShrinkToFit, ..Job::default() }).unwrap();
    assert_eq!(fitted.settings.scaling, Fit::ShrinkToFit);
    assert_eq!(fitted.pages, exact.pages);
}

#[trial]
fn a_spool_over_the_recorder_records_the_job_and_prints_nothing() {
    let recorder = Recorder::new();
    let spool = Spool::with_backend(Arc::new(InlineJobs), Arc::new(recorder.clone()));
    let pdf = test_pdf(&[LETTER; 3], false);
    let options = [("media", "Letter"), ("SecurePrintPIN", "4321"), ("printer-uri", "ipp://192.0.2.7/queue")];
    let options = options.map(|(k, v)| (k.to_string(), v.to_string())).to_vec();
    let job = Job { printer: Some("Office queue".into()), title: "Quarterly report".into(), options, ..two_sided(Duplex::ShortEdge, 2, true) };
    let receipt = spool.submit_with_receipt(pdf.clone(), job).recv().unwrap().unwrap();
    assert!(receipt.message.contains("nothing was sent to a printer"), "{}", receipt.message);
    let recordings = recorder.recordings();
    assert_eq!(recordings.len(), 1);
    assert_eq!(recordings[0].pdf, pdf);
    let summary = recordings[0].summary_json();
    assert!(summary.contains(SUBMITTED_ONLY));
    assert!(summary.contains("short_edge"));
    // The queue name and the title stay out of a recording that may be attached to a report.
    assert!(!summary.contains("Office queue") && !summary.contains("Quarterly report"));
    // A layout option keeps its value; a PIN or an address does not, though its name is kept.
    assert!(summary.contains("Letter") && summary.contains("SecurePrintPIN"));
    assert!(!summary.contains("4321") && !summary.contains("192.0.2.7"));
    assert!(!format!("{:?}", recordings[0]).contains("%PDF"));

    let dir = tempfile::tempdir().unwrap();
    let written = recorder.save(dir.path()).unwrap();
    assert_eq!(std::fs::read(dir.path().join("job-1.pdf")).unwrap(), pdf);
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.path().join("recording.json")).unwrap()).unwrap();
    assert_eq!(saved["what"], SUBMITTED_ONLY);
    assert_eq!(saved["jobs"][0]["pdf"], "job-1.pdf");
    assert_eq!(saved["jobs"][0]["job"]["settings"]["copies"], 2);
    assert_eq!(written.len(), 2);
}

#[trial]
fn a_cancelled_or_over_budget_job_is_not_recorded() {
    let recorder = Recorder::with_limits(2, 64);
    let cancel = Cancel::new();
    assert!(cancel.cancel());
    assert!(matches!(recorder.submit(b"%PDF", &Job::default(), &cancel), Err(Failure::NotSubmitted { .. })));
    assert!(recorder.recordings().is_empty());
    let go = Cancel::new;
    assert!(recorder.submit(&[b'x'; 40], &Job::default(), &go()).is_ok());
    // 40 + 40 bytes is past the 64-byte budget; the third job is past the job cap.
    assert!(matches!(recorder.submit(&[b'x'; 40], &Job::default(), &go()), Err(Failure::NotSubmitted { .. })));
    assert!(recorder.submit(&[b'x'; 10], &Job::default(), &go()).is_ok());
    assert!(matches!(recorder.submit(b"", &Job::default(), &go()), Err(Failure::NotSubmitted { .. })));
    assert_eq!(recorder.recordings().len(), 2);
    // What can't be read is recorded as unread, with no sheet plan made up for it.
    assert!(matches!(recorder.recordings()[0].pages, Pages::Unread(_)));
    assert!(matches!(recorder.recordings()[0].sheets, SheetPlan::Unknown(_)));
}

#[trial]
fn a_sheet_plan_past_its_cap_is_unknown_not_allocated() {
    // Twice the cap: small enough that a plan made without the cap is cheap.
    assert!(matches!(plan(MAX_SHEETS, Sides::OneSided, 2, true), SheetPlan::Unknown(_)));
    assert!(matches!(plan(MAX_SHEETS, Sides::OneSided, 1, true), SheetPlan::Planned(_)));
    assert!(matches!(plan(usize::MAX, Sides::LongEdge, 999, false), SheetPlan::Unknown(_)));
}
