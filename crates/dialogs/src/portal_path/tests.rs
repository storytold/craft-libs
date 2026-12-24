use super::*;
use craft_ui::testing::trial;

#[trial]
fn parses_valid_portal_paths_and_rejects_others() {
    assert_eq!(
        parse_portal_path(Path::new("/run/user/1000/doc/a1b2c3/report.docx")),
        Some(PortalPath { doc_id: "a1b2c3", tail: PathBuf::from("report.docx") })
    );
    assert_eq!(
        parse_portal_path(Path::new("/var/run/user/1000/doc/a1b2c3/sub/report.docx")),
        Some(PortalPath { doc_id: "a1b2c3", tail: PathBuf::from("sub/report.docx") })
    );
    assert_eq!(
        parse_portal_path(Path::new("/var/run/user/1000/doc/by-app/org.example.App/a1b2c3/poster.pdf")),
        Some(PortalPath { doc_id: "a1b2c3", tail: PathBuf::from("poster.pdf") })
    );
    assert_eq!(
        parse_portal_path(Path::new("/run/flatpak/doc/deadbeef/notes.docx")),
        Some(PortalPath { doc_id: "deadbeef", tail: PathBuf::from("notes.docx") })
    );
    assert_eq!(
        parse_portal_path(Path::new("/run/user/1000/doc/a1b2/./report.docx")),
        Some(PortalPath { doc_id: "a1b2", tail: PathBuf::from("report.docx") })
    );

    for non_portal in [
        "/home/alice/report.docx",
        "run/user/1000/doc/a1b2/report.docx",
        "/run/user/alice/doc/a1b2/report.docx",
        "/run/user/1000/doc/a1b2",
        "/run/user/1000/doc/by-app/org.example.App",
        "/run/user/1000/doc/by-app/org.example.App/a1b2",
        "/run/user/1000/doc/a1b2/../secret.docx",
        "/run/user/1000/documents/a1b2/report.docx",
    ] {
        assert_eq!(parse_portal_path(Path::new(non_portal)), None, "{non_portal}");
    }
}

#[trial]
fn sandbox_detection_matches_flatpak_and_snap() {
    assert!(!in_sandbox_with(false, None));
    assert!(!in_sandbox_with(false, Some(OsStr::new(""))));
    assert!(in_sandbox_with(true, None));
    assert!(in_sandbox_with(false, Some(OsStr::new("/snap/wordcraft/1"))));
}

#[trial]
fn combines_single_file_and_directory_portal_roots() {
    assert_eq!(combine_host_path(Path::new("/mnt/data/report.docx"), Path::new("report.docx"), false), PathBuf::from("/mnt/data/report.docx"));
    assert_eq!(combine_host_path(Path::new("/mnt/data"), Path::new("report.docx"), true), PathBuf::from("/mnt/data/report.docx"));
    assert_eq!(combine_host_path(Path::new("/mnt/data"), Path::new("sub/report.docx"), true), PathBuf::from("/mnt/data/sub/report.docx"));
}

#[trial]
fn resolve_with_respects_sandbox_lookup_and_accessibility() {
    let portal = Path::new("/run/user/1000/doc/abc123/report.docx");
    let host = PathBuf::from("/mnt/d/Work/report.docx");

    let resolved = resolve_with(portal, AccessMode::Open, false, |_| Some(host.clone()), |_| false, |_, _| true);
    assert_eq!(resolved, host);

    let sandboxed = resolve_with(portal, AccessMode::Open, true, |_| Some(host.clone()), |_| false, |_, _| true);
    assert_eq!(sandboxed, portal);

    let inaccessible = resolve_with(portal, AccessMode::Save, false, |_| Some(host.clone()), |_| false, |_, _| false);
    assert_eq!(inaccessible, portal);

    let missing_lookup = resolve_with(portal, AccessMode::Open, false, |_| None, |_| false, |_, _| true);
    assert_eq!(missing_lookup, portal);

    let regular = Path::new("/mnt/d/Work/report.docx");
    assert_eq!(resolve_with(regular, AccessMode::Open, false, |_| Some(host), |_| false, |_, _| true), regular);
}

#[cfg(unix)]
#[trial]
fn non_utf8_host_path_falls_back_to_original_portal_path() {
    use std::os::unix::ffi::OsStrExt;

    let portal = "/run/user/1000/doc/abc123/report.docx";
    let non_utf8 = Path::new(OsStr::from_bytes(b"/mnt/data/report-\xff.docx"));
    assert_eq!(lossless_or_original(portal, non_utf8), portal);

    let valid_utf8 = Path::new("/mnt/data/report.docx");
    assert_eq!(lossless_or_original(portal, valid_utf8), "/mnt/data/report.docx");
}

#[cfg(target_os = "linux")]
#[trial]
fn linux_host_accessible_checks_open_and_save_targets() {
    let dir = std::env::temp_dir().join(format!("craft-dialogs-portal-path-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(std::fs::create_dir_all(&dir).is_ok());

    let existing = dir.join("doc.docx");
    assert!(std::fs::write(&existing, b"hello").is_ok());
    assert!(host_accessible(&existing, AccessMode::Open));
    assert!(host_accessible(&existing, AccessMode::Save));

    let new_file = dir.join("new.docx");
    assert!(!host_accessible(&new_file, AccessMode::Open));
    assert!(host_accessible(&new_file, AccessMode::Save));

    let missing_parent = dir.join("no_such_dir").join("new.docx");
    assert!(!host_accessible(&missing_parent, AccessMode::Save));

    let _ = std::fs::remove_dir_all(&dir);
}
