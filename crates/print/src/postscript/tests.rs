use super::*;
use craft_ui::testing::trial;

#[trial]
fn a_postscript_driver_is_known_by_its_files() {
    let folder = r"C:\Windows\System32\spool\DRIVERS\x64\3";
    for (driver, data, expected) in [
        ("PSCRIPT5.DLL", "OFFICE.BUD", true),
        ("pscript5.dll", "", true),
        ("RIPDRV.DLL", "Cutter.ppd", true),
        ("UNIDRV.DLL", "OFFICE.GPD", false),
        ("mxdwdrv.dll", "", false),
        // A folder's name does not count.
        (r"pscript5.dll\UNIDRV.DLL", r"cutter.ppd\OFFICE.GPD", false),
        ("", "", false),
    ] {
        let path = |file: &str| if file.is_empty() { String::new() } else { format!(r"{folder}\{file}") };
        assert_eq!(takes_postscript(&path(driver), &path(data)), expected, "{driver} {data}");
    }
}

/// An empty job is refused before the spooler is asked, on every system, so a page that failed to compose does not
/// become a blank sheet.
#[trial]
fn an_empty_job_is_refused() {
    let error = submit(Some("Office"), "Job", b"").expect_err("the job is empty");
    assert!(matches!(&error, Error::Spool(message) if message.contains("no data")), "{error:?}");
}

/// Only the Windows spooler is supported, so no printer elsewhere takes PostScript, and the answer is known.
#[cfg(not(windows))]
#[trial]
fn other_systems_have_no_postscript_printer() {
    assert_eq!(resolve(Some("Office")).as_deref(), Some("Office"));
    assert_eq!(resolve(None), None);
    prefetch(&["Office".to_owned()]);
    assert_eq!(is_postscript(Some("Office")), Some(false));
    assert_eq!(cached(Some("Office")), Some(false));
    let error = submit(Some("Office"), "Job", b"%!PS").expect_err("there is no transport");
    assert!(error.to_string().contains("only available on Windows"), "{error}");
}

/// The answers come from the real spooler. A printer that can't be read is "not known", never "no PostScript".
#[cfg(windows)]
#[trial]
fn a_printer_that_does_not_exist_is_not_known() {
    let printer = "craft-print test: no such printer";
    assert_eq!(resolve(Some(printer)).as_deref(), Some(printer));
    assert_eq!(is_postscript(Some(printer)), None);
    assert_eq!(cached(Some(printer)), None);
    let error = submit(Some(printer), "Job", b"%!PS").expect_err("there is no such printer");
    assert!(error.to_string().contains("was not sent"), "{error}");
}
