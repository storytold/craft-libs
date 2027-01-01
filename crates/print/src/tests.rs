use super::*;
use crate as spool;
use craft_ui::testing::trial;

pub(crate) mod driver_settings;
// Its print-ready test PDFs serve the CUPS tests as well.
pub(crate) mod windows_native;

#[trial]
fn failed_submission_logs_the_error_returned_to_the_caller_once() {
    // Invalid PDF on Windows, pre-cancelled submission on CUPS: neither can send a job.
    let cancel = Cancel::new();
    assert!(cancel.cancel());
    let (result, warnings) = craft_testkit::log::warnings(|| submit_cancellable(&[], &Job::default(), &mut |_, _| {}, &cancel)).unwrap();
    let error = result.unwrap_err();
    assert_eq!(warnings, [format!("Print job failed: {error}")]);
}

/// Set on the child process when a test runs this test binary as a stand-in for `lp`.
const STAND_IN_LP: &str = "CRAFT_STAND_IN_LP";

/// Not a test of its own: [`stand_in_lp`] re-runs this binary with only this test selected, and it
/// then plays `lp`. It records its arguments and stdin in the folder named by [`STAND_IN_LP`], or,
/// when the folder is `refuse`, exits without reading stdin, the way `lp` refuses an unknown
/// printer.
#[trial]
fn stand_in_for_lp() {
    let Some(record) = std::env::var_os(STAND_IN_LP) else { return };
    if record == "refuse" {
        eprintln!("lp: The printer or class does not exist.");
        std::process::exit(1);
    }
    if record == "accepted-then-failed" {
        let mut pdf = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut pdf).unwrap();
        assert_eq!(pdf, b"print file");
        println!("\nrequest id is Office-37 (0 file(s))");
        eprintln!("lp: the connection failed after the request was queued");
        std::process::exit(17);
    }
    let record = std::path::PathBuf::from(record);
    let args: Vec<String> = std::env::args().skip_while(|a| a != "--").skip(1).collect();
    let mut stdin = Vec::new();
    std::io::Read::read_to_end(&mut std::io::stdin(), &mut stdin).unwrap();
    std::fs::write(record.join("args"), args.join(" ")).unwrap();
    std::fs::write(record.join("stdin"), stdin).unwrap();
}

/// A spooler command that runs [`stand_in_for_lp`] with `record` (see there).
fn stand_in_lp(record: &std::ffi::OsStr) -> std::process::Command {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "tests::stand_in_for_lp", "--nocapture", "--"]).env(STAND_IN_LP, record);
    c
}

#[trial]
fn lp_failure_after_acceptance_preserves_the_request_id_and_exit() {
    use crate::submission::{Failure, JobId, NativeStatus, Receipt};

    let command = stand_in_lp(std::ffi::OsStr::new("accepted-then-failed"));
    let outcome = spool::submit_via_with_receipt(command, b"print file", &Job::default(), &Cancel::new());
    assert!(matches!(outcome, Err(Failure::OutcomeUnknown {
        status: Some(NativeStatus::ProcessExit(17)),
        receipt: Some(Receipt { job_id: Some(JobId::Cups(id)), .. }),
        ..
    }) if id == "Office-37"));
}

#[trial]
fn unknown_outcome_reports_the_queue_acknowledgement_and_worker_failure() {
    use crate::submission::{Failure, JobId, NativeStatus, Receipt};

    let acknowledgement = NativeStatus::WindowsHResult(0);
    let diagnostic = |status| {
        Failure::OutcomeUnknown {
            message: "the print helper stopped".into(),
            receipt: Some(Receipt { job_id: Some(JobId::Windows(3)), message: "accepted".into(), status: Some(acknowledgement) }),
            status,
        }
        .to_string()
    };

    let failed = diagnostic(Some(NativeStatus::ProcessExit(-1)));
    assert!(failed.contains("queue job 3") && failed.contains("queue acknowledgement: Windows HRESULT 0x00000000"));
    assert!(failed.contains("process exit 0xffffffff") && failed.contains("Check the printer's queue"));
    assert!(diagnostic(None).contains("queue acknowledgement: Windows HRESULT 0x00000000"));
    assert_eq!(diagnostic(Some(acknowledgement)).matches("Windows HRESULT").count(), 1);
}

#[trial]
fn print_jobs_reach_lp_on_stdin_never_through_a_shared_temp_folder() {
    // The job used to be written to `<temp>/craft-print-<pid>/job-<time>.pdf` and handed to `lp`
    // by name. In a shared /tmp another local user can predict that folder, create it first (or
    // plant a symlink there) and so read every printed document or swap the file before `lp`
    // reads it. Piping the job to `lp` leaves nothing on disk.
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let record =
        std::env::temp_dir().join(format!("craft-print-test-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir(&record).unwrap();
    // Bigger than any pipe buffer, so the spooler must read while the job is still being written.
    let pdf: Vec<u8> = b"%PDF-1.7 synthetic print job\n".iter().copied().cycle().take(3 << 20).collect();
    let job = Job { title: "memo.pdf".into(), ..Job::default() };
    let sent = spool::submit_via(stand_in_lp(record.as_os_str()), &pdf, &job, &Cancel::new());
    let args = std::fs::read_to_string(record.join("args"));
    let stdin = std::fs::read(record.join("stdin"));
    let _ = std::fs::remove_dir_all(&record);
    assert!(sent.is_ok(), "{sent:?}");
    // On macOS the job, naming no tray, also asks for Auto Select (storytold/pdfcraft#3752).
    let auto = if cfg!(target_os = "macos") { " -o AP_D_InputSlot=" } else { "" };
    assert_eq!(
        args.unwrap(),
        format!("-n 1 -t memo.pdf -o collate=true -o fit-to-page=false -o print-scaling=none{auto}"),
        "no file argument: lp reads the job from stdin"
    );
    assert!(stdin.unwrap() == pdf, "lp receives the whole job on stdin");
    let predictable = std::env::temp_dir().join(format!("craft-print-{}", std::process::id()));
    assert!(!predictable.exists(), "nothing is created at {predictable:?}, a name other local users can predict");
}

#[trial]
fn a_job_cancels_until_it_starts_reaching_the_spooler() {
    // Pending: cancelling wins, and the job refuses to start sending; cancelling again agrees.
    let pending = Cancel::new();
    assert!(pending.cancel(), "a pending job is never sent");
    assert_eq!(pending.start_sending(), Err(Error::Spool(CANCELLED_MESSAGE.into())));
    assert!(pending.cancel(), "still cancelled");
    // Sending: too late to cancel; a job sent as several copies keeps sending.
    let sending = Cancel::new();
    assert_eq!(sending.start_sending(), Ok(()));
    assert!(!sending.cancel(), "a job being sent completes; the system's queue cancels it");
    assert_eq!(sending.start_sending(), Ok(()), "the next copy of the same job");
    // Nothing was sent after all: cancelling works again, and no cancelled job is reopened.
    sending.reopen();
    assert!(sending.cancel());
    sending.reopen();
    assert!(sending.start_sending().is_err());
    // A clone is the same token: the UI keeps one while the worker submits with the other.
    let worker = Cancel::new();
    let ui = worker.clone();
    assert!(ui.cancel());
    assert!(worker.start_sending().is_err());
}

/// A PPD shaped like a Fiery's: installable options, multi-line PostScript in the choices, Latin-1
/// labels, options the Print dialog sets itself.
const FIERY_PPD: &[u8] = b"*PPD-Adobe: \"4.3\"\n\
*LanguageEncoding: ISOLatin1\n\
*OpenGroup: InstallableOptions/Installable Options\n\
*OpenUI *EFFinisher/Finisher option: PickOne\n\
*DefaultEFFinisher: False\n\
*EFFinisher False/Not installed: \"\"\n\
*EFFinisher SingleStapler/Single stapler: \"\"\n\
*CloseUI: *EFFinisher\n\
*CloseGroup: InstallableOptions\n\
*OpenGroup: FPPaperSource/Media\n\
*OpenUI *InputSlot/Paper tray: PickOne\n\
*OrderDependency: 20.0 AnySetup *InputSlot\n\
*DefaultInputSlot: AutoSelect\n\
*InputSlot AutoSelect/Auto tray select: \"\n\
userdict /XJXEFIsetpageproperties known\n\
{ << /XJXsettrayselV2 [ 7 ] >> XJXEFIsetpageproperties } if\"\n\
*End\n\
*InputSlot ManualFeed/Bypass tray: \"\n\
{ pop 2 XJXsettrayselV2 } if\"\n\
*End\n\
*InputSlot Tray2/Tray 2: \"\"\n\
*fr.InputSlot Tray2/Bac 2: \"\"\n\
*CloseUI: *InputSlot\n\
*OpenUI *EFMediaType/Paper type: PickOne\n\
*DefaultEFMediaType: Plain\n\
*EFMediaType Plain/Plain: \"\"\n\
*EFMediaType Heavy1/Thick 1 (106\xad163 g/m\xb2): \"\"\n\
*CloseUI: *EFMediaType\n\
*CloseGroup: FPPaperSource\n\
*OpenUI *PageSize/Page size: PickOne\n\
*DefaultPageSize: A4\n\
*PageSize A4/A4: \"\"\n\
*CloseUI: *PageSize\n\
*OpenUI *EFRaster/Print queue action: PickOne\n\
*DefaultEFRaster: Bogus\n\
*EFRaster False/Print: \"\"\n\
*EFRaster Hold: \"\"\n\
*CloseUI: *EFRaster\n";

#[trial]
fn printer_options_come_from_the_ppd() {
    let options = spool::parse_ppd(&spool::ppd_text(FIERY_PPD));
    let keys: Vec<&str> = options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["InputSlot", "EFMediaType", "EFRaster"], "no installable options, no PageSize");
    let tray = &options[0];
    assert_eq!((tray.label.as_str(), tray.group.as_str(), tray.default.as_str()), ("Paper tray", "Media", "AutoSelect"));
    assert_eq!(
        tray.choices,
        [("AutoSelect".into(), "Auto tray select".into()), ("ManualFeed".into(), "Bypass tray".into()), ("Tray2".into(), "Tray 2".into())],
        "PostScript lines and translations (*fr.InputSlot) are not choices"
    );
    assert_eq!(options[1].choices[1].1, "Thick 1 (106\u{ad}163 g/m²)", "Latin-1 labels");
    // A default that isn't one of the choices falls back to the first; a choice without a label shows its keyword.
    assert_eq!((options[2].default.as_str(), options[2].choices[1].1.as_str()), ("False", "Hold"));
    assert!(spool::parse_ppd("*OpenUI *Broken\n*Broken A/B\n").is_empty(), "unclosed or malformed blocks are skipped");
}

/// Drivers for PCL and PDF printers open the options they send as PJL with `*JCLOpenUI`, beside or
/// instead of `*OpenUI`.
#[trial]
fn options_sent_as_printer_commands_are_read_from_the_ppd() {
    let options = spool::parse_ppd(
        "*OpenUI *Resolution/Print Quality: PickOne\n*DefaultResolution: 600dpi\n*Resolution 600dpi/Fine: \"\"\n*CloseUI: *Resolution\n\
         *JCLOpenUI *InputSlot/Paper Tray: PickOne\n*OrderDependency: 100 JCLSetup *InputSlot\n*DefaultInputSlot: Tray2\n\
         *InputSlot Bypass/Manual Feeder: \"@PJL SET MEDIASOURCE=SMH<0A>\"\n\
         *InputSlot Tray2/Tray 2: \"@PJL SET MEDIASOURCE=TRAY2<0A>\"\n*JCLCloseUI: *InputSlot\n\
         *JCLOpenUI *Duplex/Double-Sided: PickOne\n*DefaultDuplex: None\n*Duplex None/Off: \"\"\n*JCLCloseUI: *Duplex\n",
    );
    let keys: Vec<&str> = options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["Resolution", "InputSlot"], "Craft sets Duplex itself");
    let tray = &options[1];
    assert_eq!((tray.label.as_str(), tray.default.as_str()), ("Paper Tray", "Tray2"));
    assert_eq!(tray.choices, [("Bypass".into(), "Manual Feeder".into()), ("Tray2".into(), "Tray 2".into())]);
}

#[trial]
fn explicit_grayscale_wins_over_saved_cups_colour_options() {
    let mut job = Job { options: vec![("Print-Color-Mode".into(), "color".into()), ("InputSlot".into(), "Tray2".into())], ..Job::default() };
    for apple in [false, true] {
        for grayscale in [false, true] {
            job.grayscale = grayscale;
            let args = spool::lp_args_for(&job, apple);
            let modes: Vec<_> = args.iter().filter(|arg| arg.to_ascii_lowercase().starts_with("print-color-mode=")).map(String::as_str).collect();
            assert_eq!(modes, [if grayscale { "print-color-mode=monochrome" } else { "Print-Color-Mode=color" }]);
            assert!(args.iter().any(|arg| arg == "InputSlot=Tray2"));
        }
    }
}

#[trial]
fn a_tab_separates_a_ppd_choice_as_a_space_does() {
    let ppd = "*OpenUI *Quality/Print Quality: PickOne\n*DefaultQuality: Fine\n\
         *Quality Low/300 dpi: \"\"\n*Quality\tFine/1200 dpi: \"\"\n*QualityX Other: \"\"\n*CloseUI: *Quality\n";
    let options = spool::parse_ppd(ppd);
    assert_eq!(options[0].choices, [("Low".into(), "300 dpi".into()), ("Fine".into(), "1200 dpi".into())]);
    assert_eq!(options[0].default, "Fine");
}

#[trial]
fn a_job_naming_no_tray_asks_macos_for_auto_select() {
    // storytold/pdfcraft#3752: CUPS gives a job that names no tray the PPD's default tray. A Xerox
    // queue defaulting to an empty Tray 1 kept every job waiting at the printer ("Tray 1 is
    // empty") while CUPS reported it completed; Preview printed, because the macOS Print dialog's
    // Paper Feed: Auto Select sends `AP_D_InputSlot` empty, which drops the PPD's default tray.
    let auto = "-o AP_D_InputSlot=";
    let args = |options: &[(&str, &str)], apple: bool| {
        let job = Job { options: options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Job::default() };
        spool::lp_args_for(&job, apple).join(" ")
    };
    assert_eq!(args(&[], true), format!("-n 1 -t Craft -o collate=true -o fit-to-page=false -o print-scaling=none {auto}"));
    assert!(args(&[("EFMediaType", "Heavy1")], true).ends_with(&format!("-o EFMediaType=Heavy1 {auto}")), "other options are not a tray");
    // A tray the job names is the tray: CUPS would prefer it to Auto Select anyway.
    assert!(args(&[("InputSlot", "Tray3")], true).ends_with("-o fit-to-page=false -o print-scaling=none -o InputSlot=Tray3"));
    assert!(!args(&[("inputslot", "Tray3")], true).contains("AP_D_InputSlot"), "CUPS option names ignore case");
    assert_eq!(args(&[("AP_D_InputSlot", "Tray3")], true).matches("AP_D_InputSlot").count(), 1, "the caller's own is not doubled");
    // Auto Select is no tray at all, and neither is a value lp can't be given.
    for value in [AUTO_SELECT, "Tray 3"] {
        let a = args(&[("InputSlot", value)], true);
        assert!(a.ends_with(auto) && !a.contains("-o InputSlot="), "{value:?}: {a}");
    }
    // `AP_D_InputSlot` is Apple's: other CUPS gets nothing new.
    assert!(!args(&[], false).contains("AP_D_InputSlot"));
    assert!(!args(&[("InputSlot", AUTO_SELECT)], false).contains("InputSlot"));
    assert_eq!(lp_args(&Job::default()), spool::lp_args_for(&Job::default(), cfg!(target_os = "macos")));
}

/// One file with both kinds of option, choices after tabs, and coded, split and blank names.
#[trial]
fn a_ppd_that_mixes_every_way_to_write_an_option_is_read() {
    let options = spool::parse_ppd(
        "*LanguageEncoding: WindowsANSI\n\
         *OpenUI *Resolution/Aufl<F6>sung: PickOne\n*DefaultResolution:\t600dpi\n\
         *Resolution\t300dpi/Entwurf <96> 300: \"\"\n*Resolution\t600dpi/<20>: \"\"\n*CloseUI: *Resolution\n\
         *JCLOpenUI *InputSlot/<0A>: PickOne\n*DefaultInputSlot:\tTray2\n\
         *InputSlot\tBypass/<84><45>inzug<93>: \"@PJL SET MEDIASOURCE=SMH<0A>\"\n\
         *InputSlot\tTray2/Fach<A0><32>: \"@PJL SET MEDIASOURCE=TRAY2<0A>\"\n*JCLCloseUI: *InputSlot\n",
    );
    let read: Vec<_> = options.iter().map(|o| (o.key.as_str(), o.label.as_str(), o.default.as_str())).collect();
    assert_eq!(read, [("Resolution", "Auflösung", "600dpi"), ("InputSlot", "InputSlot", "Tray2")]);
    assert_eq!(options[0].choices, [("300dpi".into(), "Entwurf – 300".into()), ("600dpi".into(), "600dpi".into())]);
    assert_eq!(options[1].choices, [("Bypass".into(), "„Einzug“".into()), ("Tray2".into(), "Fach\u{a0}2".into())]);
}

/// The bytes 80 to 9F are letters and punctuation in a Windows ANSI file, as codes and as bytes.
#[trial]
fn windows_ansi_names_keep_their_punctuation() {
    let label = |encoding: &str, name: &[u8]| {
        let mut ppd = format!("*LanguageEncoding: {encoding}\n*OpenUI *K/").into_bytes();
        ppd.extend(name);
        ppd.extend(b": PickOne\n*K C: \"\"\n*CloseUI: *K\n");
        spool::parse_ppd(&spool::ppd_text(&ppd)).remove(0).label
    };
    assert_eq!(label("WindowsANSI", b"L<92>\xe9t\xe9 \x96 <80>"), "L’été – €");
    assert_eq!(label("WindowsANSI", b"A <81>"), "A <81>", "a code without a letter stays as written");
    assert_eq!(label("ISOLatin1", b"\xe9 <92>"), "é <92>", "Latin-1 has no letters there");
    assert_eq!(label("WindowsANSI", "café".as_bytes()), "café", "a file that is valid UTF-8 is read as UTF-8");
    assert_eq!(label("WindowsANSI", b"Fach<A0>2<0A> oben"), "Fach\u{a0}2 oben", "only line breaks become spaces");
}

/// A PPD may write any part of a name as hexadecimal codes in the encoding it states.
#[trial]
fn codes_in_a_ppd_name_are_read() {
    let names = |encoding: &str, name: &str| {
        let ppd = format!("{encoding}*OpenGroup: G/{name}\n*OpenUI *K/{name}: PickOne\n*K C/{name}: \"\"\n*CloseUI: *K\n*CloseGroup: G\n");
        let option = spool::parse_ppd(&ppd).remove(0);
        assert_eq!((&option.label, &option.group), (&option.choices[0].1, &option.label));
        option.label
    };
    let latin = "*LanguageEncoding: ISOLatin1\n";
    assert_eq!(names(latin, "Papierquelle ausw<E4>hlen"), "Papierquelle auswählen");
    assert_eq!(names("", "Tama<f1>o 50<25>"), "Tamaño 50%", "Latin-1 is the default");
    assert_eq!(names(latin, "A<20 2F\t20>B"), "A / B", "spaces between the digits don't count");
    assert_eq!(names("*LanguageEncoding: UTF-8\r\n", "<E7BA B8E5BC A0>"), "纸张");
    assert_eq!(names(latin, "User Id<0A> (up to 8)"), "User Id (up to 8)", "a name is one line");
    assert_eq!(names("*LanguageEncoding: UTF-8\n", "Tray<E280A8>One"), "Tray One", "whatever the line break is");
    assert_eq!(names("*LanguageEncoding: UTF-8\n", "Tama<C3><B1>o<zz>"), "Tamaño<zz>", "one letter in two parts");
    assert_eq!(names("*LanguageEncoding: UTF-8\n", "<C3><B1C3><B1C3><B1C3><B1>"), "ññññ");
    assert_eq!(names("*LanguageEncoding: UTF-8\n", "Tama<C3><B1><FF>o"), "Tamañ<FF>o", "only the bad part stays");
    assert_eq!(names(latin, "<E4><80>"), "ä<80>");
    assert_eq!(names(latin, &"é<E4>".repeat(2000)), "éä".repeat(128), "a very long name is cut");
    let bare = spool::parse_ppd("*OpenUI *K: PickOne\n*K C<32>: \"\"\n*CloseUI: *K\n").remove(0);
    assert_eq!(bare.choices, [("C<32>".into(), "C<32>".into())], "a keyword is not a coded name");
    let blank = spool::parse_ppd("*OpenUI *K/<0A>: PickOne\n*K C/<20>: \"\"\n*CloseUI: *K\n").remove(0);
    assert_eq!((blank.label.as_str(), blank.choices[0].1.as_str()), ("K", "C"), "a blank name shows the keyword");
    // Not codes, or codes without a letter here: as written.
    for as_written in ["Dense <thick>", "Weight <20", "<> none", "<E> odd"] {
        assert_eq!(names(latin, as_written), as_written);
    }
    assert_eq!(names("*LanguageEncoding: JIS83-RKSJ\n", "<8E86> 1<2F>2"), "<8E86> 1/2");
}

#[trial]
fn landscape_sheets_ask_apples_cups_to_turn_them_onto_the_paper() {
    // storytold/photocraft#7860, storytold/pdfcraft#2713: Apple's filter put a landscape sheet on
    // the job's portrait paper unturned, and its far side was cut off.
    use windows_native::{LETTER, LETTER_LANDSCAPE, TestPage, test_pdf};
    let turned =
        |pdf: &[u8], job: &Job, apple: bool| spool::lp_args_with_pdf(job, pdf, apple).windows(2).any(|a| a == ["-o", "orientation-requested=4"]);
    let job = Job::default();
    let quarter = |page: TestPage| TestPage { rotate: Some(90), ..page };
    for compressed in [false, true] {
        let pdf = |pages: &[TestPage]| test_pdf(pages, compressed);
        assert!(turned(&pdf(&[LETTER_LANDSCAPE, LETTER_LANDSCAPE]), &job, true), "every sheet landscape");
        assert!(!turned(&pdf(&[LETTER]), &job, true), "portrait");
        assert!(!turned(&pdf(&[LETTER_LANDSCAPE, LETTER]), &job, true), "the option is the whole job's: a mix gets none");
        // A sheet turned by `/Rotate` is left as it was, whichever way its box runs.
        assert!(!turned(&pdf(&[quarter(LETTER)]), &job, true));
        assert!(!turned(&pdf(&[quarter(LETTER_LANDSCAPE)]), &job, true));
    }
    // A PDF that can't be read prints as before.
    assert_eq!(spool::lp_args_with_pdf(&job, b"%PDF-1.7 not a print-ready PDF", true), spool::lp_args_for(&job, true));
    // An orientation the job already names stands, in any case, and lp isn't given another.
    let landscape = test_pdf(&[LETTER_LANDSCAPE], false);
    for key in ["orientation-requested", "Orientation-Requested", "landscape"] {
        let own = Job { options: vec![(key.into(), "5".into())], ..Job::default() };
        assert!(!turned(&landscape, &own, true), "{key}");
        assert!(spool::lp_args_with_pdf(&own, &landscape, true).contains(&format!("{key}=5")), "{key}");
    }
}

#[trial]
fn a_job_cancelled_while_its_pdf_is_read_is_not_sent() {
    let cancel = Cancel::new();
    let sent = spool::prepare_then_send(&cancel, || assert!(cancel.cancel(), "nothing is being sent yet"));
    assert!(sent.is_err());

    let cancel = Cancel::new();
    assert_eq!(spool::prepare_then_send(&cancel, || 7).ok(), Some(7));
    assert!(!cancel.cancel(), "the job is being sent");
}

#[trial]
fn landscape_sheets_name_their_paper_and_orientation_on_other_cups_builds() {
    // storytold/photocraft#17928: cups-filters left a landscape sheet unturned and cut off unless
    // the job named both.
    use windows_native::{LETTER, LETTER_LANDSCAPE, TestPage, test_pdf};
    let added = |pages: &[TestPage], job: &Job| {
        let args = spool::lp_args_with_pdf(job, &test_pdf(pages, false), false);
        let plain = spool::lp_args_for(job, false);
        assert_eq!(args[..plain.len()], plain);
        args[plain.len()..].iter().filter(|a| *a != "-o").cloned().collect::<Vec<_>>()
    };
    let job = Job::default();
    let wide = |w, h| TestPage { media: Some([0.0, 0.0, w, h]), ..LETTER };
    // The names carry the upright sheet's size, which CUPS matches to the queue's paper.
    assert_eq!(added(&[LETTER_LANDSCAPE, LETTER_LANDSCAPE], &job), ["media=custom_215.9x279.4mm_215.9x279.4mm", "orientation-requested=4"]);
    assert_eq!(added(&[wide(595.28, 419.53)], &job), ["media=custom_148x210mm_148x210mm", "orientation-requested=4"]);
    // Upright sheets name no paper: that would undo a queue's borderless default.
    let none: [&str; 0] = [];
    assert_eq!(added(&[LETTER], &job), none);
    assert_eq!(added(&[LETTER_LANDSCAPE, LETTER], &job), none, "the options are the whole job's");
    assert_eq!(added(&[LETTER_LANDSCAPE, wide(595.28, 419.53)], &job), none, "one paper can't name two sizes");
    assert_eq!(added(&[TestPage { rotate: Some(90), ..LETTER_LANDSCAPE }], &job), none);
    assert_eq!(added(&[LETTER_LANDSCAPE], &Job { scaling: Scaling::ShrinkToFit, ..Job::default() }), none, "fitted to the queue's paper");
    for key in ["Media", "orientation-requested"] {
        let own = Job { options: vec![(key.into(), "4".into())], ..Job::default() };
        assert_eq!(added(&[LETTER_LANDSCAPE], &own), none, "{key}");
    }
}

#[trial]
fn macos_offers_auto_select_where_the_driver_would_pick_its_default_tray() {
    // The Fiery PPD's own default tray is AutoSelect; its trays are AutoSelect, ManualFeed, Tray2.
    let options = || spool::parse_ppd(&spool::ppd_text(FIERY_PPD));
    let auto = (AUTO_SELECT.to_string(), "Auto Select".to_string());
    let applied = |current: &str, apple: bool| {
        let mut o = options();
        spool::apply_queue_defaults_for(&mut o, &spool::parse_lpoptions(current), apple);
        o
    };
    // The queue's tray is the driver's default: the job names none and lp_args asks for Auto
    // Select, so the dialog shows that, first, and Tray 2 or the driver's default stays a choice.
    for current in ["InputSlot/Paper tray: *AutoSelect ManualFeed Tray2\n", ""] {
        let o = applied(current, true);
        assert_eq!((o[0].default.as_str(), o[0].choices.first()), (AUTO_SELECT, Some(&auto)), "{current:?}");
        assert_eq!(o[0].choices.len(), 4);
    }
    // The user's own default tray (`lpoptions -o InputSlot=Tray2`): lp adds it to every job and it
    // beats Auto Select, so Auto Select would be a choice that does nothing.
    let o = applied("InputSlot/Paper tray: AutoSelect *Tray2 ManualFeed\nEFRaster/Print queue action: *Hold False\n", true);
    assert_eq!(o[0].default, "Tray2");
    assert!(!o[0].choices.contains(&auto));
    assert_eq!(o[2].default, "Hold", "the other options take the queue's defaults as before");
    // A current choice the driver doesn't offer is skipped, so the driver's default stands.
    assert_eq!(applied("InputSlot/Paper tray: *Tray9\n", true)[0].default, AUTO_SELECT);
    // CUPS reads option and choice names without regard to case: a user default spelled otherwise
    // is still Tray 2, kept in the driver's spelling, and still beats Auto Select.
    let o = applied("inputslot/Paper tray: AutoSelect *tray2\nefraster/Print queue action: *HOLD\n", true);
    assert_eq!((o[0].default.as_str(), o[0].choices.contains(&auto), o[2].default.as_str()), ("Tray2", false, "Hold"));
    // Other platforms: the queue's defaults, nothing more.
    assert_eq!(applied("", false)[0], options()[0]);
    assert_eq!(applied("InputSlot/Paper tray: AutoSelect *Tray2\n", false)[0].default, "Tray2");
    // Only the tray gets it, and a driver without one gets none.
    let mut no_tray = spool::parse_ppd(
        "*OpenUI *EFMediaType/Paper type: PickOne\n*DefaultEFMediaType: Plain\n*EFMediaType Plain/Plain: \"\"\n*CloseUI: *EFMediaType\n",
    );
    spool::apply_queue_defaults_for(&mut no_tray, &[], true);
    assert_eq!(no_tray[0].choices, [("Plain".to_string(), "Plain".to_string())]);
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
pub(crate) mod lpstat_limits {
    use super::*;
    use craft_ui::testing::trial;
    use std::cell::Cell;
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    /// Discovery that hangs only loses the driverless printers; the queues are listed. The limits
    /// are kept on a clock that moves 10 ms at each check on a command, so the hanging discovery
    /// is stopped at its 30th check however slowly the checks run, and its late answer is never
    /// read.
    #[trial]
    fn discovery_that_hangs_keeps_the_queues() {
        let mut queues =
            sh("printf 'printer Office_Laser is idle.  enabled since Mon\\n\\tDescription: Office\\nsystem default destination: Office_Laser\\n'");
        let now = Cell::new(Instant::now());
        let pause = || {
            // The queue listing needs real time to finish between checks.
            std::thread::sleep(Duration::from_millis(10));
            now.set(now.get() + Duration::from_millis(10));
        };
        let clock = Clock { now: &|| now.get(), pause: &pause };
        let mut hangs = sh("sleep 30; echo Late_Printer");
        let found = printers_via(&mut queues, Duration::from_secs(5), &mut hangs, Duration::from_millis(300), &clock);
        assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Office_Laser"], "the late answer is not waited for");
        assert!(found[0].default);
    }
}
/// Driver settings `len` bytes long whose header says `size` + `extra`, filled with `fill`.
fn dev_mode_bytes(size: u16, extra: u16, len: usize, fill: u8) -> Vec<u8> {
    let mut bytes = vec![fill; len];
    bytes[68..70].copy_from_slice(&size.to_le_bytes());
    bytes[70..72].copy_from_slice(&extra.to_le_bytes());
    bytes
}

fn dev_mode(fill: u8) -> rgb::DevMode {
    rgb::DevMode::from_bytes(dev_mode_bytes(220, 8, 228, fill)).unwrap()
}

fn seed(fill: u8) -> spool::Seed {
    spool::Seed { dev_mode: dev_mode(fill), replaces_unreadable: false }
}

#[trial]
fn job_diagnostics_do_not_include_driver_private_bytes() {
    let job = |fill| Job { driver_settings: Some(DriverSettings::new("Office", dev_mode(fill))), ..Job::default() };
    let first = job(37);
    let second = job(201);
    assert_ne!(first, second);
    let diagnostic = format!("{first:?}");
    assert!(diagnostic.contains("Office"));
    assert_eq!(diagnostic, format!("{second:?}"));
    assert_eq!(format!("{first:#?}"), format!("{second:#?}"));
}

#[trial]
fn canceling_the_drivers_dialog_leaves_the_job_unchanged() {
    let earlier = DriverSettings::new("Plotter", dev_mode(1));
    let mut job = Job { printer: Some("Plotter".into()), driver_settings: Some(earlier.clone()), ..Job::default() };
    let before = job.clone();
    let mut opened_on = None;
    let changed = spool::dialog_via(
        &mut job,
        None,
        |job, printer| {
            assert_eq!(printer, "Plotter");
            Ok(spool::Seed { dev_mode: job.driver_settings.as_ref().unwrap().dev_mode().clone(), replaces_unreadable: false })
        },
        |printer, seed| {
            opened_on = Some((printer.to_string(), seed.clone()));
            Ok(None)
        },
    );
    assert_eq!(changed, Ok(None));
    assert_eq!(job, before, "Cancel changes nothing");
    assert_eq!(opened_on, Some(("Plotter".to_string(), dev_mode(1))), "the dialog opened on the settings the seed gave");
}

#[trial]
fn settings_the_dialog_returns_unchanged_leave_the_job_unchanged() {
    // Some drivers return OK from Cancel with the settings they were given.
    let mut job = Job { printer: Some("Plotter".into()), driver_settings: Some(DriverSettings::new("Plotter", dev_mode(1))), ..Job::default() };
    let before = job.clone();
    let changed = spool::dialog_via(&mut job, None, |_, _| Ok(seed(3)), |_, seed| Ok(Some(seed.clone())));
    assert_eq!(changed, Ok(None));
    assert_eq!(job, before, "the earlier settings stay");

    let mut fresh = Job::default();
    assert_eq!(spool::dialog_via(&mut fresh, Some("Office".into()), |_, _| Ok(seed(3)), |_, seed| Ok(Some(seed.clone()))), Ok(None));
    assert_eq!(fresh, Job::default());

    // Earlier settings the driver can no longer read are replaced, even by unchanged ones, so the
    // job can print again.
    let mut unreadable = before.clone();
    let opened = spool::Seed { dev_mode: dev_mode(3), replaces_unreadable: true };
    let changed = spool::dialog_via(&mut unreadable, None, |_, _| Ok(opened.clone()), |_, seed| Ok(Some(seed.clone())));
    assert!(matches!(changed, Ok(Some(_))));
    assert_eq!(unreadable.driver_settings, Some(DriverSettings::new("Plotter", dev_mode(3))));
}

#[trial]
fn the_drivers_dialog_sets_the_jobs_settings_for_its_printer() {
    let mut job = Job { copies: 2, ..Job::default() };
    let mut opened_on = None;
    let changed = spool::dialog_via(
        &mut job,
        Some("Office".into()),
        |_, _| Ok(seed(1)),
        |printer, _| {
            opened_on = Some(printer.to_string());
            Ok(Some(dev_mode(2)))
        },
    );
    assert!(matches!(changed, Ok(Some(_))));
    assert_eq!(opened_on.as_deref(), Some("Office"));
    assert_eq!(job.driver_settings, Some(DriverSettings::new("Office", dev_mode(2))), "a job for the default printer names it");
    assert_eq!(job.printer, None, "the job still prints on the default printer");
    assert_eq!(job.copies, 2);

    let mut named = Job { printer: Some("Plotter".into()), ..Job::default() };
    assert!(matches!(spool::dialog_via(&mut named, Some("Office".into()), |_, _| Ok(seed(1)), |_, _| Ok(Some(dev_mode(2)))), Ok(Some(_))));
    assert_eq!(named.driver_settings, Some(DriverSettings::new("Plotter", dev_mode(2))), "the job's own printer, not the default");
}

#[trial]
fn a_failed_step_is_named_and_leaves_the_job_unchanged() {
    let job = Job { driver_settings: Some(DriverSettings::new("Office", dev_mode(1))), ..Job::default() };

    let mut no_printer = job.clone();
    let mut asked = false;
    let result = spool::dialog_via(
        &mut no_printer,
        None,
        |_, _| Ok(seed(1)),
        |_, _| {
            asked = true;
            Ok(None)
        },
    );
    assert_eq!(result, Err(Error::Spool("there is no default printer; choose a printer".into())));
    assert!(!asked, "no dialog without a printer");
    assert_eq!(no_printer, job);

    // An empty printer name is looked up as it is, as when the job is printed, not replaced by
    // the default printer.
    let mut unnamed = Job { printer: Some(String::new()), ..job.clone() };
    let mut looked_up = None;
    let result = spool::dialog_via(
        &mut unnamed,
        Some("Office".into()),
        |_, printer| {
            looked_up = Some(printer.to_string());
            Err(Error::Spool("the printer is not available".into()))
        },
        |_, _| Ok(None),
    );
    assert_eq!(result, Err(Error::Spool("the printer is not available".into())));
    assert_eq!(looked_up.as_deref(), Some(""));

    let mut unreadable = job.clone();
    let result = spool::dialog_via(
        &mut unreadable,
        Some("Office".into()),
        |_, _| Err(Error::Spool("settings unreadable".into())),
        |_, _| {
            asked = true;
            Ok(None)
        },
    );
    assert_eq!(result, Err(Error::Spool("settings unreadable".into())));
    assert!(!asked, "no dialog without settings to open it on");
    assert_eq!(unreadable, job);

    let mut no_dialog = job.clone();
    let result =
        spool::dialog_via(&mut no_dialog, Some("Office".into()), |_, _| Ok(seed(1)), |_, _| Err(rgb::PrintError::System("no dialog".into())));
    assert_eq!(result, Err(Error::Spool("the printer driver's settings dialog could not be shown: no dialog".into())));
    assert_eq!(no_dialog, job);
}

/// Driver settings that set these paper fields: the orientation, the paper's number, its width and
/// its length in tenths of a millimeter. `private` fills the driver's private part.
fn sheet_settings(turned: Option<i16>, number: Option<i16>, sides: Option<(i16, i16)>, private: u8) -> rgb::DevMode {
    let mut bytes = dev_mode_bytes(220, 8, 228, 0);
    let members = [(0x1u32, 76, turned), (0x2, 78, number), (0x4, 80, sides.map(|(_, length)| length)), (0x8, 82, sides.map(|(width, _)| width))];
    let mut fields = 0u32;
    for (flag, at, value) in members {
        if let Some(value) = value {
            fields |= flag;
            bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes[72..76].copy_from_slice(&fields.to_le_bytes());
    bytes[220..].fill(private);
    rgb::DevMode::from_bytes(bytes).unwrap()
}

/// What `sheet_via` reports for a dialog that opens on `before` and returns `after`, on a driver
/// that lists Letter (1), A4 (9), A4 again under a number of its own (300) and a custom size (256).
fn sheet_chosen(before: &rgb::DevMode, after: &rgb::DevMode) -> Option<DriverSheet> {
    let mut job = Job { printer: Some("Office".into()), ..Job::default() };
    let sheet = spool::sheet_via(
        &mut job,
        None,
        |_, _| Ok(spool::Seed { dev_mode: before.clone(), replaces_unreadable: false }),
        |_, _| Ok(Some(after.clone())),
        |printer| {
            assert_eq!(printer, "Office");
            [(1, (2159, 2794)), (9, (2100, 2970)), (300, (2100, 2970)), (256, (0, 0))].map(|(number, size)| rgb::Paper { number, size }).to_vec()
        },
    )
    .unwrap();
    assert_eq!(job.driver_settings.is_some(), sheet.is_some(), "the job takes the settings a sheet is reported for");
    sheet
}

#[trial]
fn the_driver_dialog_returns_the_paper_and_orientation_the_user_changed() {
    const LETTER: (i16, i16) = (2159, 2794);
    const A4: (i16, i16) = (2100, 2970);
    let paper = |size: (u32, u32), custom: bool| Some(DriverSheet { size: Some(size), custom, landscape: None });
    let turned_to = |landscape: bool| Some(DriverSheet { size: None, custom: false, landscape: Some(landscape) });
    let a4 = paper((210_000, 297_000), false);
    let unchanged = Some(DriverSheet::default());
    let letter = sheet_settings(Some(1), Some(1), Some(LETTER), 0);
    assert_eq!(sheet_chosen(&letter, &sheet_settings(Some(1), Some(9), Some(A4), 0)), a4);
    assert_eq!(sheet_chosen(&letter, &sheet_settings(Some(1), Some(9), None, 0)), a4, "by its number alone");
    assert_eq!(
        sheet_chosen(&letter, &sheet_settings(Some(1), Some(9), Some(LETTER), 0)),
        a4,
        "the sides of the paper before it are not the new one's"
    );
    let custom = sheet_settings(Some(1), Some(256), Some((1000, 1500)), 0);
    assert_eq!(sheet_chosen(&letter, &custom), paper((100_000, 150_000), true));
    let turned = sheet_settings(Some(2), Some(1), Some(LETTER), 0);
    assert_eq!(sheet_chosen(&letter, &turned), turned_to(true));
    assert_eq!(sheet_chosen(&turned, &letter), turned_to(false));
    let turned_custom = sheet_settings(Some(2), Some(256), Some((1000, 1500)), 0);
    assert_eq!(sheet_chosen(&custom, &turned_custom), turned_to(true), "a custom paper that keeps its size");

    // Another option changed: the app keeps its own paper.
    assert_eq!(sheet_chosen(&letter, &sheet_settings(Some(1), Some(1), Some(LETTER), 7)), unchanged);
    assert_eq!(sheet_chosen(&letter, &sheet_settings(Some(1), Some(1), None, 7)), unchanged, "the same paper without its sides");
    let by_number = sheet_settings(None, Some(9), None, 0);
    assert_eq!(sheet_chosen(&by_number, &sheet_settings(Some(1), Some(300), Some((2101, 2969)), 0)), unchanged, "the same size under another number");

    let edited = sheet_settings(Some(1), Some(256), Some((1001, 1500)), 0);
    assert_eq!(sheet_chosen(&custom, &edited), paper((100_100, 150_000), true), "a custom size edited a little");
    assert_eq!(
        sheet_chosen(&letter, &sheet_settings(Some(1), Some(9), Some((2101, 2970)), 0)),
        paper((210_100, 297_000), false),
        "a numbered paper whose sides the driver rounded"
    );
    let a4_sheet = sheet_settings(Some(1), Some(9), Some(A4), 0);
    let near_a4 = sheet_settings(Some(1), Some(256), Some((2101, 2970)), 0);
    let wider_a4 = paper((210_100, 297_000), true);
    for number in [None, Some(0)] {
        let sides = sheet_settings(Some(1), number, Some((2101, 2970)), 0);
        assert_eq!(sheet_chosen(&a4_sheet, &sides), wider_a4, "to sides under the number {number:?}");
        assert_eq!(sheet_chosen(&sides, &a4_sheet), a4, "from sides under the number {number:?}");
    }
    assert_eq!(sheet_chosen(&a4_sheet, &near_a4), wider_a4, "a listed paper changed to a custom one of nearly its size");
    assert_eq!(sheet_chosen(&by_number, &near_a4), wider_a4, "a paper given by its number alone");
    assert_eq!(sheet_chosen(&near_a4, &a4_sheet), a4, "and a custom one changed to the listed paper");
    assert_eq!(sheet_chosen(&a4_sheet, &sheet_settings(Some(1), Some(256), Some(A4), 0)), unchanged, "a custom size equal to the listed paper");
    // A paper of the driver's that it doesn't list, given its sides after another option changed.
    let unlisted = sheet_settings(Some(1), Some(700), None, 0);
    assert_eq!(sheet_chosen(&unlisted, &sheet_settings(Some(1), Some(700), Some((800, 1200)), 7)), unchanged, "the same number");
    assert_eq!(sheet_chosen(&unlisted, &sheet_settings(Some(1), Some(9), Some(A4), 0)), a4);
    let roll = sheet_settings(Some(1), Some(700), Some((800, 0)), 0);
    let wider = sheet_settings(Some(1), Some(700), Some((1000, 1200)), 0);
    assert_eq!(sheet_chosen(&roll, &wider), paper((100_000, 120_000), false), "another width");

    // Settings that don't give a size.
    assert_eq!(sheet_chosen(&letter, &sheet_settings(Some(1), Some(700), None, 0)), unchanged, "a paper the driver doesn't list");
    assert_eq!(sheet_chosen(&letter, &sheet_settings(Some(1), Some(256), Some((-1000, 0)), 0)), unchanged, "a custom size with no sides");
    assert_eq!(sheet_chosen(&letter, &letter), None, "settings returned as they were");
}

#[trial]
fn a_custom_paper_is_one_whose_sides_the_settings_give() {
    const LETTER: (i16, i16) = (2159, 2794);
    let letter = sheet_settings(Some(1), Some(1), Some(LETTER), 0);
    // The driver lists a size under the custom number (256) and a custom size under a number of its own (257).
    let papers =
        || [(1, (2159, 2794)), (256, (1000, 1500)), (257, (0, 0)), (258, (2100, 0))].map(|(number, size)| rgb::Paper { number, size }).to_vec();
    let sheet = |number, sides| crate::dev_mode::changed_sheet(&letter, &sheet_settings(Some(1), Some(number), sides, 0), papers);
    let paper = |size: (u32, u32), custom: bool| DriverSheet { size: Some(size), custom, landscape: None };
    assert_eq!(sheet(256, None), paper((100_000, 150_000), false), "by its number alone");
    assert_eq!(sheet(256, Some(LETTER)), paper((100_000, 150_000), false), "the sides are those of the paper before it");
    assert_eq!(sheet(256, Some((1001, 1500))), paper((100_100, 150_000), true));
    // The width stays as it was and is also that of the paper chosen from the list.
    let width_alone = |number| sheet_settings(Some(1), Some(number), Some((1000, 0)), 0);
    assert_eq!(crate::dev_mode::changed_sheet(&width_alone(1), &width_alone(256), papers), paper((100_000, 150_000), false), "one side left");
    // A side of zero is no side: the list gives it.
    assert_eq!(sheet(256, Some((1001, 0))), paper((100_100, 150_000), true), "a width alone");
    assert_eq!(sheet(256, Some((0, 1501))), paper((100_000, 150_100), true), "a length alone");
    for number in [257, 258] {
        assert_eq!(sheet(number, Some((2101, 2970))), paper((210_100, 297_000), true), "{number} is listed without a whole size");
    }
    assert_eq!(sheet(700, Some((2101, 2970))), paper((210_100, 297_000), false), "a number the driver doesn't list");
}

#[trial]
fn canceling_the_drivers_dialog_reports_no_sheet() {
    let mut job = Job { printer: Some("Office".into()), ..Job::default() };
    let before = job.clone();
    let sheet = spool::sheet_via(&mut job, None, |_, _| Ok(seed(1)), |_, _| Ok(None), |_| panic!("no paper to look up"));
    assert_eq!(sheet, Ok(None));
    assert_eq!(job, before);
}

#[cfg(not(windows))]
#[trial]
fn the_driver_settings_dialog_opens_only_on_windows() {
    let mut job = Job::default();
    const { assert!(!HAS_DRIVER_SETTINGS_DIALOG) };
    assert!(driver_settings_dialog(&mut job, None).is_err());
    assert!(driver_settings_dialog_sheet(&mut job, None).is_err());
    assert_eq!(job, Job::default());
}

#[trial]
fn driver_settings_apply_only_on_the_printer_they_were_chosen_for() {
    let job = Job { driver_settings: Some(DriverSettings::new("Plotter", dev_mode(1))), ..Job::default() };
    assert_eq!(spool::settings_for(&job, "Plotter"), job.driver_settings.as_ref());
    assert_eq!(spool::settings_for(&job, "Office"), None, "another printer prints without them");
    assert_eq!(spool::settings_for(&job, "plotter"), None, "printer names are matched exactly, as when a job picks its printer");
    assert_eq!(spool::settings_for(&Job::default(), "Plotter"), None);
}

#[trial]
fn a_drivers_output_buffer_is_cut_to_its_settings() {
    assert_eq!(spool::whole_dev_mode(dev_mode_bytes(220, 8, 9000, 0)).map(|b| b.len()), Some(228));
    assert_eq!(spool::whole_dev_mode(dev_mode_bytes(220, 0, 220, 0)).map(|b| b.len()), Some(220));
    assert_eq!(spool::whole_dev_mode(dev_mode_bytes(220, 8, 227, 0)), None, "shorter than it says");
    assert_eq!(spool::whole_dev_mode(vec![0; 71]), None);
}

#[trial]
fn driver_settings_reach_only_the_windows_job() {
    let job = Job { driver_settings: Some(DriverSettings::new("Office (east)", dev_mode(1))), ..Job::default() };
    assert_eq!(lp_args(&job), lp_args(&Job::default()), "CUPS ignores them");
    assert_eq!(
        spool::windows_preview(&job, Some("Office (east)")),
        [
            "xps-print",
            "printer=(default)",
            "copies=1",
            "collate=true",
            "duplex=(driver settings or queue default)",
            "scaling=exact",
            "color=(driver settings or driver default)",
            "driver-settings=Office (east)"
        ]
    );
    let set = Job { duplex: Some(Duplex::Off), grayscale: true, ..job.clone() };
    let preview = spool::windows_preview(&set, Some("Office (east)"));
    assert!(preview.contains(&"duplex=one-sided".to_string()) && preview.contains(&"color=monochrome".to_string()), "{preview:?}");
    let other = spool::windows_preview(&Job { printer: Some("Office (west)".into()), ..job.clone() }, Some("Office (east)"));
    assert_eq!(other[4], "duplex=(queue default)");
    assert_eq!(other[6], "color=(driver default)");
    assert_eq!(other[7], "driver-settings=Office (east) (another printer: not used)");
    // A job for the default printer prints on the printer that is the default now.
    let moved = spool::windows_preview(&job, Some("Office (west)"));
    assert_eq!(moved[4], "duplex=(queue default)");
    assert_eq!(moved[7], "driver-settings=Office (east) (another printer: not used)");
    let none = spool::windows_preview(&job, None);
    assert_eq!(none[7], "driver-settings=Office (east) (no default printer: not used)");
}

/// Driver settings whose public fields set `color` (`dmColor`) and `duplex` (`dmDuplex`) when
/// given, with a private part of `0xAB`.
fn dialog_settings(color: Option<i16>, duplex: Option<i16>) -> rgb::DevMode {
    let mut bytes = dev_mode_bytes(220, 8, 228, 0);
    let mut fields = 0u32;
    if let Some(color) = color {
        fields |= 0x800;
        bytes[92..94].copy_from_slice(&color.to_le_bytes());
    }
    if let Some(duplex) = duplex {
        fields |= 0x1000;
        bytes[94..96].copy_from_slice(&duplex.to_le_bytes());
    }
    bytes[72..76].copy_from_slice(&fields.to_le_bytes());
    bytes[220..].fill(0xAB);
    rgb::DevMode::from_bytes(bytes).unwrap()
}

/// storytold/pdfcraft#8986: the app learns the colour and two-sided choice made in the driver's
/// dialog, so its own Grayscale box and two-sided choice show what the job will print.
#[trial]
fn the_driver_dialog_returns_its_colour_and_two_sided_choice() {
    let mut job = Job { printer: Some("Office".into()), ..Job::default() };
    let chosen = spool::dialog_via(&mut job, None, |_, _| Ok(seed(3)), |_, _| Ok(Some(dialog_settings(Some(1), Some(2)))));
    assert_eq!(chosen, Ok(Some(DriverChoices { grayscale: Some(true), duplex: Some(Duplex::LongEdge) })));
    assert_eq!(
        job.driver_settings.as_ref().map(DriverSettings::choices),
        Some(DriverChoices { grayscale: Some(true), duplex: Some(Duplex::LongEdge) })
    );
    let choices = |color, duplex| DriverSettings::new("Office", dialog_settings(color, duplex)).choices();
    assert_eq!(choices(Some(2), Some(3)), DriverChoices { grayscale: Some(false), duplex: Some(Duplex::ShortEdge) });
    assert_eq!(choices(Some(2), Some(1)).duplex, Some(Duplex::Off));
    assert_eq!(choices(None, None), DriverChoices::default(), "fields the settings don't set are left to the driver");
    assert_eq!(choices(Some(7), Some(9)), DriverChoices::default(), "values Windows doesn't define say nothing");
}

/// storytold/pdfcraft#8986: a grayscale job's dialog settings reach the driver with their public
/// colour set to monochrome, the driver's private part and other fields as they were.
#[trial]
fn a_grayscale_jobs_dialog_settings_are_made_monochrome_and_nothing_else() {
    for color in [Some(2), None] {
        let chosen = dialog_settings(color, Some(2));
        let grey = crate::dev_mode::with_color(&chosen, crate::OutputColor::Monochrome);
        assert_eq!(crate::dev_mode::grey(&grey), Some(true));
        assert_eq!(crate::dev_mode::duplex(&grey), Some(Duplex::LongEdge));
        assert_eq!(grey.as_bytes().len(), chosen.as_bytes().len());
        let changed: Vec<usize> = (0..chosen.as_bytes().len()).filter(|&i| grey.as_bytes()[i] != chosen.as_bytes()[i]).collect();
        assert!(changed.iter().all(|i| (72..76).contains(i) || (92..94).contains(i)), "only dmFields and dmColor change: {changed:?}");
    }
}

#[trial]
fn explicit_color_replaces_grayscale_without_touching_private_settings() {
    let chosen = dialog_settings(Some(1), Some(2));
    let color = crate::dev_mode::with_color(&chosen, crate::OutputColor::Color);
    assert_eq!(crate::dev_mode::grey(&color), Some(false));
    assert_eq!(crate::dev_mode::duplex(&color), Some(Duplex::LongEdge));
    let changed: Vec<usize> = (0..chosen.as_bytes().len()).filter(|&i| color.as_bytes()[i] != chosen.as_bytes()[i]).collect();
    assert!(changed.iter().all(|i| (92..94).contains(i)), "only dmColor changes: {changed:?}");

    let mut job = Job { options: vec![("media".to_string(), "Letter".to_string())], ..Job::default() };
    job.set_output_color(Some(crate::OutputColor::Monochrome));
    assert!(lp_args(&job).contains(&"print-color-mode=monochrome".into()));
    job.set_output_color(Some(crate::OutputColor::Color));
    assert!(!job.grayscale);
    assert!(lp_args(&job).contains(&"print-color-mode=color".into()));
    assert!(!lp_args(&job).contains(&"print-color-mode=monochrome".into()));
    job.set_output_color(None);
    assert_eq!(job.options, [("media".to_string(), "Letter".to_string())]);
    assert_eq!(job.output_color(), None);
}

#[trial]
fn queue_duplex_defaults_reach_the_ticket_without_changing_the_original_job() {
    let original = Job { printer: None, copies: 3, grayscale: true, title: "report".into(), ..Job::default() };
    for (binding, expected) in [(1, Duplex::Off), (2, Duplex::LongEdge), (3, Duplex::ShortEdge)] {
        for support in [None, Some(false), Some(true)] {
            let job = dev_mode::with_queue_duplex(
                &original,
                "Office",
                || Ok(dialog_settings(None, Some(binding))),
                || {
                    assert_ne!(expected, Duplex::Off, "simplex needs no capabilities");
                    support
                },
            );
            let expected = (expected == Duplex::Off || support == Some(true)).then_some(expected);
            assert_eq!(job.as_ref(), &Job { duplex: expected, ..original.clone() });
        }
    }
    assert_eq!(original.duplex, None);
}

#[trial]
fn queue_duplex_respects_explicit_and_matching_driver_settings() {
    for explicit in [Duplex::Off, Duplex::LongEdge, Duplex::ShortEdge] {
        let job = Job { duplex: Some(explicit), ..Job::default() };
        assert!(matches!(
            dev_mode::with_queue_duplex(&job, "Office", || panic!("explicit setting"), || panic!("explicit setting")),
            std::borrow::Cow::Borrowed(_)
        ));
    }
    let job = Job { driver_settings: Some(DriverSettings::new("Office", dialog_settings(None, Some(3)))), ..Job::default() };
    assert!(matches!(
        dev_mode::with_queue_duplex(&job, "Office", || panic!("accepted Properties"), || panic!("accepted Properties")),
        std::borrow::Cow::Borrowed(_)
    ));
    let resolved = dev_mode::with_queue_duplex(&job, "Another queue", || Ok(dialog_settings(None, Some(1))), || panic!("simplex"));
    assert_eq!(resolved.duplex, Some(Duplex::Off));
    assert_eq!(resolved.driver_settings, job.driver_settings);
}

/// Settings whose public part ends at `dmFields` (`dmSize` 76) hold no colour or two-sided field,
/// even when `dmFields` names them: the private part after them is not read or written as those
/// fields.
#[trial]
fn settings_too_short_for_colour_and_two_sided_leave_both_to_the_driver() {
    let mut bytes = dev_mode_bytes(76, 24, 100, 0xAB);
    bytes[72..76].copy_from_slice(&(0x800u32 | 0x1000).to_le_bytes());
    // Private bytes at the offsets of dmColor (monochrome) and dmDuplex (long edge).
    bytes[92..94].copy_from_slice(&1i16.to_le_bytes());
    bytes[94..96].copy_from_slice(&2i16.to_le_bytes());
    let short = rgb::DevMode::from_bytes(bytes).unwrap();
    assert_eq!(DriverSettings::new("Office", short.clone()).choices(), DriverChoices::default());
    for color in [crate::OutputColor::Monochrome, crate::OutputColor::Color] {
        let changed = crate::dev_mode::with_color(&short, color);
        assert_eq!(changed.as_bytes(), short.as_bytes(), "the private part is not written");
    }
    let job = Job::default();
    let resolved = dev_mode::with_queue_duplex(&job, "Office", || Ok(short.clone()), || Some(true));
    assert_eq!(resolved.as_ref(), &job);
}

#[trial]
fn queue_duplex_leaves_missing_or_invalid_defaults_to_the_driver() {
    let job = Job::default();
    for mode in [Ok(dialog_settings(None, None)), Ok(dialog_settings(None, Some(9))), Err(Error::Spool("unavailable".into()))] {
        assert!(matches!(dev_mode::with_queue_duplex(&job, "Office", || mode, || panic!("no valid duplex field")), std::borrow::Cow::Borrowed(_)));
    }
}

/// Exact-size keeps legacy CUPS compatibility and overrides default IPP scaling; shrink-to-fit is unchanged.
#[trial]
fn each_scaling_reaches_cups_as_exactly_these_options() {
    let args = |scaling: Scaling, apple: bool| spool::lp_args_for(&Job { scaling, ..Job::default() }, apple).join(" ");
    for (apple, auto) in [(false, ""), (true, " -o AP_D_InputSlot=")] {
        assert_eq!(args(Scaling::Exact, apple), format!("-n 1 -t Craft -o collate=true -o fit-to-page=false -o print-scaling=none{auto}"));
        assert_eq!(args(Scaling::ShrinkToFit, apple), format!("-n 1 -t Craft -o collate=true -o print-scaling=auto-fit{auto}"));
    }
    // A job asks for one scaling only: CUPS keeps the last of a repeated option.
    for scaling in [Scaling::Exact, Scaling::ShrinkToFit] {
        assert_eq!(lp_args(&Job { scaling, ..Job::default() }).iter().filter(|a| a.starts_with("print-scaling=")).count(), 1);
    }
}

/// A saved printer preset can contain old scaling options. They must not override the job
/// after its explicit IPP option has been added; CUPS compares these names case-insensitively.
#[trial]
fn saved_driver_options_cannot_override_job_scaling() {
    for scaling in [Scaling::Exact, Scaling::ShrinkToFit] {
        let options = vec![("Print-Scaling".into(), "auto".into()), ("FIT-TO-PAGE".into(), "true".into()), ("MediaType".into(), "Glossy".into())];
        let args = lp_args(&Job { scaling, options, ..Job::default() });
        let scaling_options: Vec<_> = args.iter().filter(|a| a.to_ascii_lowercase().starts_with("print-scaling=")).collect();
        let wanted = if matches!(scaling, Scaling::Exact) { "print-scaling=none" } else { "print-scaling=auto-fit" };
        assert_eq!(scaling_options, [wanted]);
        assert!(!args.iter().any(|a| a.eq_ignore_ascii_case("fit-to-page=true")));
        assert!(args.iter().any(|a| a == "MediaType=Glossy"));
    }
}
