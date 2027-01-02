//! Tests that leave checks out for what the machine has or lacks, and print no line that says so.

use std::fs::{self, File};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;

const SAMPLES: &str = "SAMPLES";

#[test]
fn a_variable_is_missing() {
    let Some(folder) = std::env::var_os(SAMPLES) else { return };
    assert_eq!(samples(folder), 3);
}

#[test]
fn a_variable_of_the_build_is_missing() {
    let folder = option_env!("SAMPLES").map(PathBuf::from).filter(|folder| folder != Path::new(""));
    if folder.is_none() {
        return;
    }
    assert_eq!(samples(folder), 3);
}

#[test]
fn a_file_is_missing() {
    let path = Path::new("/usr/share/samples");
    if !path.exists() {
        return;
    }
    if let Ok(file) = File::open(path) {
        // The condition around this one depends on the file.
        if length(&file) == 0 {
            return;
        }
        assert_eq!(length(&file), 3);
    } else {
        return;
    }
}

#[test]
fn a_program_does_not_run() -> Result<(), Error> {
    let Ok(output) = Command::new("qpdf").arg("--version").output() else {
        return Ok(());
    };
    assert_eq!(output.stdout, b"12");
    // The program has started, and how it ended is open.
    let status = Command::new("qpdf").arg("--check").status().unwrap();
    if !status.success() {
        return Ok(());
    }
    assert_eq!(pages(), 3);
    Ok(())
}

#[test]
fn a_program_is_at_no_known_place() {
    let Some(qpdf) = ["/usr/bin/qpdf", "/bin/qpdf"].iter().map(Path::new).find(|path| path.is_file()) else { return };
    assert_eq!(version(qpdf), 12);
}

#[test]
fn the_user_may_read_everything() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    assert!(matches!(read(LOCKED), Err(Error::Access)));
}

#[test]
fn a_link_cannot_be_made() {
    match std::os::windows::fs::symlink_file("a", "b") {
        Ok(()) => {}
        Err(e) if e.raw_os_error() == Some(1314) => return,
        Err(e) => panic!("{e}"),
    }
    assert_eq!(fs::read("b").unwrap(), b"a");
}

#[test]
fn a_server_does_not_answer() {
    let Ok(stream) = TcpStream::connect("127.0.0.1:80") else { return };
    assert_eq!(ask(stream), "hello");
}

#[test]
fn no_adapter_is_there() {
    let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default())).ok();
    if adapter.is_none() {
        return;
    }
    assert_eq!(draw(adapter), 3);
}

/// The folder of the samples, when there is one.
fn folder() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os(SAMPLES)?);
    folder.is_dir().then_some(folder)
}

fn first_sample() -> Option<PathBuf> {
    let mut samples = folder()?.read_dir().ok()?;
    samples.next()?.ok().map(|entry| entry.path())
}

#[test]
fn a_helper_finds_nothing() {
    let Some(sample) = first_sample() else { return };
    assert_eq!(samples(sample), 3);
}

fn check_pages(path: &Path) {
    let Ok(output) = Command::new("qpdf").arg(path).output() else { return };
    assert_eq!(output.stdout, b"3");
}

#[test]
fn a_helper_checks_nothing() {
    check_pages(Path::new("a.pdf"));
}

#[test]
fn a_case_is_left_out() {
    for folder in ["a", "b"] {
        if std::os::unix::fs::symlink("file", folder).is_err() {
            continue;
        }
        assert_eq!(samples(folder), 3);
    }
}

#[test]
fn a_part_is_left_out() {
    let made = Command::new("mkfifo").arg("pipe").status().is_ok_and(|status| status.success());
    if made {
        assert_eq!(opened("pipe"), None);
    }
    assert_eq!(opened("file"), Some(3));
}

#[test]
fn the_line_has_no_word_of_the_list() {
    if std::env::var_os(SAMPLES).is_none() {
        println!("note: no samples");
        fs::remove_file("old").unwrap();
        return;
    }
    assert_eq!(samples("all"), 3);
}

#[test]
fn the_word_stands_beside_a_number() {
    if std::env::var_os(SAMPLES).is_none() {
        eprintln!("1 passed, 3 skipped");
        return;
    }
    assert_eq!(samples("all"), 3);
}

proptest! {
    #[test]
    fn a_property_is_left_out(count in 0..9) {
        if std::env::var_os(SAMPLES).is_none() {
            return Ok(());
        }
        prop_assert_eq!(samples(count), count);
    }
}

/// A tool of the machine. Without it, this prints the line.
fn tool() -> Option<PathBuf> {
    let tool = Some(PathBuf::from("/usr/bin/tool")).filter(|path| path.is_file());
    if tool.is_none() {
        eprintln!("SKIPPED: /usr/bin/tool is missing");
    }
    tool
}

/// The variable `tool` is no call of the function.
fn is_writable(folder: &Path) -> bool {
    let tool = folder.join("tool");
    fs::write(&tool, b"3").is_ok()
}

#[test]
fn a_variable_has_the_name_of_a_helper_that_prints() {
    if is_writable(Path::new("locked")) {
        return;
    }
    assert_eq!(version(&tool().unwrap()), 12);
}

#[test]
fn a_variable_has_the_name_of_the_helper_that_finds_nothing() {
    let folder = folder();
    if folder.is_none() {
        return;
    }
    assert_eq!(samples(folder), 3);
}
