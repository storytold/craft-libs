//! Behaviour tests of `appearance::files`.
// Unwrapping and expecting on failure is fine in tests, unlike in shipped code.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::{GtkCaretFiles, reduced_motion_from_files};
use crate::appearance::CaretBlink;
use std::path::{Path, PathBuf};

fn temp_config(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("craft-motion-files-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("gtk-4.0")).expect("gtk-4.0");
    std::fs::create_dir_all(d.join("gtk-3.0")).expect("gtk-3.0");
    d
}

fn write(dir: &Path, file: &str, text: &str) {
    std::fs::write(dir.join(file), text).expect("write settings file");
}

fn clear(dir: &Path) {
    for file in ["kdeglobals", "gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        let _ = std::fs::remove_file(dir.join(file));
    }
}

#[test]
fn a_named_pipe_is_rejected_as_a_settings_file() {
    use craft_testkit::deadline::with_deadline;
    use std::time::Duration;

    let dir = temp_config("pipe");
    let path = dir.join("gtk-4.0/settings.ini");
    assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
    let answer = with_deadline(Duration::from_secs(60), "read of a named pipe", move || super::read_capped(&path));
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(answer, None);
}

// Without a portal, KDE's AnimationDurationFactor=0 and GTK's gtk-enable-animations=false each ask
// for reduced motion; the last value in a file wins, any file asking wins across files, and an
// absent, oversized or silent file says nothing.
#[test]
fn settings_files_answer_without_a_portal() {
    let dir = temp_config("answer");
    assert_eq!(reduced_motion_from_files(&dir), None, "no files say nothing");

    write(&dir, "kdeglobals", "[General]\nColorScheme=Breeze\n\n[KDE]\nAnimationDurationFactor=0\nSingleClick=false\n");
    assert_eq!(reduced_motion_from_files(&dir), Some(true), "KDE's factor 0 makes animations instant");
    write(&dir, "kdeglobals", "[KDE]\nAnimationDurationFactor = 0.5\n");
    assert_eq!(reduced_motion_from_files(&dir), Some(false), "a positive factor plays animations");
    write(&dir, "kdeglobals", "[KDE]\r\nAnimationDurationFactor=0\r\nAnimationDurationFactor=1\r\n");
    assert_eq!(reduced_motion_from_files(&dir), Some(false), "the last value in a file wins");
    write(&dir, "kdeglobals", "[KDE]\nAnimationDurationFactor=1\nAnimationDurationFactor=0\n");
    assert_eq!(reduced_motion_from_files(&dir), Some(true), "the last value in a file wins");
    for silent in [
        "[Other]\nAnimationDurationFactor=0\n",
        "[KDE]\n#AnimationDurationFactor=0\n;AnimationDurationFactor=0\n",
        "AnimationDurationFactor=0\n",
        "[KDE]\nAnimationDurationFactor=fast\n",
        "[KDE]\nAnimationDurationFactor=inf\n",
        "[KDE]\nAnimationDurationFactor=NaN\n",
    ] {
        write(&dir, "kdeglobals", silent);
        assert_eq!(reduced_motion_from_files(&dir), None, "{silent:?} says nothing");
    }

    clear(&dir);
    write(&dir, "gtk-3.0/settings.ini", "[Settings]\ngtk-theme-name=Adwaita\ngtk-enable-animations=false\n");
    assert_eq!(reduced_motion_from_files(&dir), Some(true), "GTK's switch off reduces motion");
    write(&dir, "gtk-4.0/settings.ini", "# written by hand\n[Settings]\ngtk-enable-animations=true\n");
    assert_eq!(reduced_motion_from_files(&dir), Some(true), "one file asking for reduced motion is enough");
    write(&dir, "gtk-3.0/settings.ini", "[Settings]\ngtk-enable-animations=0\ngtk-enable-animations=1\n");
    assert_eq!(reduced_motion_from_files(&dir), Some(false), "every file that answers plays animations");

    // A file over the 256 KiB cap is not a settings file the toolkit wrote: it says nothing.
    clear(&dir);
    let mut big = String::from("[KDE]\nAnimationDurationFactor=0\n");
    big.push_str(&"#".repeat(256 * 1024));
    write(&dir, "kdeglobals", &big);
    assert_eq!(reduced_motion_from_files(&dir), None, "an oversized file is ignored");

    let _ = std::fs::remove_dir_all(&dir);
}

/// The caret blink of a first read of the files.
fn caret_blink_from_files(dir: &Path) -> Option<CaretBlink> {
    GtkCaretFiles::default().reread(dir)
}

// GTK's two caret keys: each comes from the newest version's file that has a readable one, and silent
// or unreadable files are no answer.
#[test]
fn gtk_files_answer_the_caret_blink() {
    let dir = temp_config("caret");
    assert_eq!(caret_blink_from_files(&dir), None, "no files say nothing");

    write(&dir, "gtk-3.0/settings.ini", "[Settings]\ngtk-cursor-blink-time=1800\n");
    let slow = CaretBlink::from_millis(900, 900);
    assert_eq!(caret_blink_from_files(&dir), slow);
    write(&dir, "gtk-4.0/settings.ini", "[Settings]\ngtk-cursor-blink=1\ngtk-cursor-blink-time=soon\n");
    assert_eq!(caret_blink_from_files(&dir), slow, "an unreadable time leaves the older file's");
    write(&dir, "gtk-4.0/settings.ini", "[Settings]\ngtk-cursor-blink-time=1000\n");
    assert_eq!(caret_blink_from_files(&dir), CaretBlink::from_millis(500, 500), "the newest version's file wins");
    write(&dir, "gtk-4.0/settings.ini", "[Settings]\ngtk-cursor-blink=false\n");
    assert_eq!(caret_blink_from_files(&dir), Some(CaretBlink::STEADY));

    clear(&dir);
    write(&dir, "gtk-4.0/settings.ini", "[Other]\ngtk-cursor-blink=false\n");
    assert_eq!(caret_blink_from_files(&dir), None, "another section says nothing");

    let _ = std::fs::remove_dir_all(&dir);
}

// A file that can't be read keeps the values it last had, whatever the other file says, and a file that is
// gone or no longer has the keys clears them. A link to itself fails to open for every user, root included.
#[test]
fn a_gtk_file_that_cannot_be_read_keeps_its_caret_values() {
    let dir = temp_config("unreadable");
    let newest = dir.join("gtk-4.0/settings.ini");
    let break_newest = || {
        std::fs::remove_file(&newest).unwrap();
        std::os::unix::fs::symlink("settings.ini", &newest).unwrap();
        assert!(super::read_settings(&newest).is_err(), "the read fails");
    };
    let slow = CaretBlink::from_millis(900, 900);
    let mut files = GtkCaretFiles::default();

    write(&dir, "gtk-4.0/settings.ini", "[Settings]\ngtk-cursor-blink=false\n");
    assert_eq!(files.reread(&dir), Some(CaretBlink::STEADY));
    break_newest();
    assert_eq!(files.reread(&dir), Some(CaretBlink::STEADY), "the steady caret stays");
    write(&dir, "gtk-3.0/settings.ini", "[Settings]\ngtk-cursor-blink-time=1800\n");
    assert_eq!(files.reread(&dir), Some(CaretBlink::STEADY), "the older file does not replace it");
    assert_eq!(caret_blink_from_files(&dir), slow, "a first read takes the file it can read");

    std::fs::remove_file(&newest).unwrap();
    assert_eq!(files.reread(&dir), slow, "a removed file says nothing");
    write(&dir, "gtk-4.0/settings.ini", "[Settings]\ngtk-cursor-blink-time=1000\n");
    assert_eq!(files.reread(&dir), CaretBlink::from_millis(500, 500));
    write(&dir, "gtk-4.0/settings.ini", "[Settings]\n");
    assert_eq!(files.reread(&dir), slow, "a removed key says nothing");
    std::fs::remove_file(&newest).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(&newest).unwrap();
    assert_eq!(super::read_settings(&newest).unwrap(), None, "a socket is not a settings file");
    clear(&dir);
    assert_eq!(files.reread(&dir), None);

    let _ = std::fs::remove_dir_all(&dir);
}
