//! Tests that say what they leave out, and tests that end early for another reason.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

const SAMPLES: &str = "SAMPLES";
const CHILD: &str = "CHILD";

#[test]
fn the_line_names_what_is_missing() {
    let Some(folder) = std::env::var_os(SAMPLES) else {
        eprintln!("SKIPPED: SAMPLES is not set");
        return;
    };
    assert_eq!(samples(folder), 3);
}

#[test]
fn the_test_kit_prints_the_line() {
    if rustix::process::geteuid().is_root() {
        let _ = craft_testkit::skip::skip("this user may read everything", craft_testkit::skip::REQUIRED_VAR);
        return;
    }
    assert!(matches!(read(LOCKED), Err(Error::Access)));
}

/// The folder of the samples. Without one it prints the line.
fn folder() -> Option<PathBuf> {
    let folder = std::env::var_os(SAMPLES).map(PathBuf::from);
    if folder.is_none() {
        skipped("SAMPLES is not set");
    }
    folder
}

fn skipped(what: &str) {
    eprintln!("SKIPPED: {what}");
}

#[test]
fn a_helper_prints_the_line() {
    let Some(folder) = folder() else { return };
    assert_eq!(samples(folder), 3);
    if !Path::new("more").exists() {
        skipped("there are no more samples");
        return;
    }
    assert_eq!(samples("more"), 4);
}

#[test]
fn a_variable_has_the_name_of_the_helper_that_prints() {
    let folder = folder();
    if folder.is_none() {
        return;
    }
    assert_eq!(samples(folder), 3);
}

#[test]
fn the_target_decides() {
    if cfg!(windows) {
        return;
    }
    assert_eq!(separator(), '/');
}

#[test]
fn the_data_decide() {
    let text = fs::read_to_string("list").unwrap();
    let shown = Command::new("list").output().expect("list runs").stdout;
    let Some(line) = text.lines().next() else { return };
    assert_eq!(shown, line.as_bytes());
}

#[test]
fn an_error_fails_the_test() -> Result<(), Error> {
    let file = File::open("list")?;
    let Some(first) = lines(&file).next() else { return Ok(()) };
    assert_eq!(first, "a");
    Ok(())
}

#[test]
fn a_part_of_another_test_runs_in_a_child_process() {
    if std::env::var_os(CHILD).is_some() {
        lock();
        return;
    }
    let child = Command::new(std::env::current_exe().unwrap()).env(CHILD, "1").output().unwrap();
    assert!(child.status.success(), "{child:?}");
}

const SERVER: &str = "SERVER";

#[test]
fn another_program_starts_the_child_process() {
    if let Ok(folder) = std::env::var(SERVER) {
        serve(Path::new(&folder));
        return;
    }
    let server = Server::start(Program { path: std::env::current_exe().unwrap(), env: vec![(SERVER.into(), "a".into())] });
    assert_eq!(server.answer(), "hello");
}

#[test]
fn a_child_checks_something_first() {
    if std::env::var_os("LOCKED_BY_THE_PARENT").is_some() {
        assert_eq!(locked(), Some(1));
        return;
    }
    assert_eq!(locked(), None);
}

#[test]
fn a_closure_and_a_function_end_for_themselves() {
    fn size(path: &Path) {
        let Ok(file) = File::open(path) else { return };
        note(file);
    }
    size(Path::new("a"));
    let clear = || {
        if Path::new("b").exists() {
            return;
        }
        note("b");
    };
    clear();
    assert_eq!(noted(), 2);
}

/// A call of `folder` here calls the parameter.
fn first(folder: impl Fn() -> Option<u8>) -> Option<u8> {
    folder()
}

#[test]
fn a_parameter_has_the_name_of_a_helper() {
    let Some(first) = first(|| counted(3)) else { return };
    assert_eq!(first, 3);
}

/// This returns early when all is well.
fn check_pages(path: &Path) {
    let output = Command::new("qpdf").arg(path).output();
    if output.is_ok_and(|output| output.status.success()) {
        return;
    }
    panic!("qpdf refuses {path:?}");
}

/// The test that calls this one has the checks.
fn remove(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    entries.for_each(|entry| fs::remove_file(entry.unwrap().path()).unwrap());
}

#[test]
fn files_and_variables_choose_the_data() {
    check_pages(Path::new("a.pdf"));
    for folder in ["a", "b"] {
        if !Path::new(folder).exists() {
            continue;
        }
        remove(Path::new(folder));
        assert_eq!(samples(folder), 0);
    }
    if let Some(more) = std::env::var_os("MORE_SAMPLES") {
        assert_eq!(samples(more), 3);
    }
}

#[test]
fn the_part_that_is_left_out_has_a_line() {
    if Command::new("mkfifo").arg("pipe").status().is_ok_and(|status| status.success()) {
        assert_eq!(opened("pipe"), None);
    } else {
        eprintln!("SKIPPED: mkfifo does not run");
    }
    for folder in ["a", "b"] {
        if let Err(e) = std::os::unix::fs::symlink("file", folder) {
            eprintln!("{folder}: skipped, a link cannot be made: {e}");
            continue;
        }
        assert_eq!(samples(folder), 3);
    }
}

#[test]
fn the_parent_reads_the_output() {
    // test/silent-skip: allow(the test that starts this one compares everything that it prints)
    let Some(name) = std::env::var_os("PRINTED_BY_THE_CHILD") else { return };
    assert_eq!(name, "b");
}

proptest! {
    #[test]
    fn a_property_says_what_it_leaves_out(count in 0..9) {
        if std::env::var_os(SAMPLES).is_none() {
            eprintln!("SKIPPED: SAMPLES is not set");
            return Ok(());
        }
        prop_assert_eq!(samples(count), count);
    }

    // test/silent-skip: allow(another property has the same checks with no samples)
    #[test]
    fn a_marker_covers_a_property(count in 0..9) {
        if std::env::var_os(SAMPLES).is_none() {
            return Ok(());
        }
        prop_assert_eq!(samples(count), count);
    }
}
