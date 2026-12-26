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
    // Single-file export keeps the host file path unchanged when the tail matches its basename.
    assert_eq!(combine_host_path(Path::new("/mnt/data/report.docx"), Path::new("report.docx"), false), Some(PathBuf::from("/mnt/data/report.docx")));

    // Directory exports mount the exported directory's basename directly under `<doc-id>/`.
    assert_eq!(combine_host_path(Path::new("/mnt/Work"), Path::new("Work/report.docx"), true), Some(PathBuf::from("/mnt/Work/report.docx")));
    assert_eq!(combine_host_path(Path::new("/mnt/Work"), Path::new("Work/sub/report.docx"), true), Some(PathBuf::from("/mnt/Work/sub/report.docx")));
    assert_eq!(
        combine_host_path(Path::new("/mnt/Work"), Path::new("Work/Work/report.docx"), true),
        Some(PathBuf::from("/mnt/Work/Work/report.docx"))
    );
    assert_eq!(combine_host_path(Path::new("/mnt/Work"), Path::new("Work"), true), Some(PathBuf::from("/mnt/Work")));

    // A mismatched leading segment or missing basename must not produce a bogus joined path.
    assert_eq!(combine_host_path(Path::new("/mnt/Work"), Path::new("Other/report.docx"), true), None);
    assert_eq!(combine_host_path(Path::new("/mnt/Work"), Path::new("report.docx"), true), None);
}

#[trial]
fn resolve_with_respects_sandbox_lookup_and_accessibility() {
    let portal = Path::new("/run/user/1000/doc/abc123/report.docx");
    let host = PathBuf::from("/mnt/d/Work/report.docx");

    let resolved = resolve_with(portal, AccessMode::Open, false, |_| Some(host.clone()), |_| false, |_, _| true);
    assert_eq!(resolved, host);

    let dir_portal = Path::new("/run/user/1000/doc/abc123/Work/report.docx");
    let dir_host = PathBuf::from("/mnt/d/Work");
    let dir_resolved = resolve_with(dir_portal, AccessMode::Open, false, |_| Some(dir_host.clone()), |_| true, |_, _| true);
    assert_eq!(dir_resolved, PathBuf::from("/mnt/d/Work/report.docx"));

    let dir_mismatch = Path::new("/run/user/1000/doc/abc123/Other/report.docx");
    let dir_fallback = resolve_with(dir_mismatch, AccessMode::Open, false, |_| Some(dir_host), |_| true, |_, _| true);
    assert_eq!(dir_fallback, dir_mismatch);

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
    let tmp = craft_testkit::TempDir::new("craft-dialogs-portal-path").expect("create temp dir");
    let dir = tmp.path();

    let existing = dir.join("doc.docx");
    assert!(std::fs::write(&existing, b"hello").is_ok());
    assert!(host_accessible(&existing, AccessMode::Open));
    assert!(host_accessible(&existing, AccessMode::Save));

    let new_file = dir.join("new.docx");
    assert!(!host_accessible(&new_file, AccessMode::Open));
    assert!(host_accessible(&new_file, AccessMode::Save));

    let missing_parent = dir.join("no_such_dir").join("new.docx");
    assert!(!host_accessible(&missing_parent, AccessMode::Save));

    // A FIFO must be rejected without blocking on either Open or Save.
    let fifo = dir.join("pipe");
    assert!(rustix::fs::mknodat(rustix::fs::CWD, &fifo, rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).is_ok());
    assert!(!host_accessible(&fifo, AccessMode::Open));
    assert!(!host_accessible(&fifo, AccessMode::Save));
}

#[cfg(target_os = "linux")]
#[trial]
fn linux_portal_agrees_rejects_replaced_folder_and_allows_new_save() {
    let tmp = craft_testkit::TempDir::new("craft-dialogs-portal-agrees").expect("create temp dir");
    let dir = tmp.path();

    let existing_host = dir.join("report.docx");
    assert!(std::fs::write(&existing_host, b"other folder").is_ok());

    let missing_portal = dir.join("missing_portal_entry");
    assert!(!portal_agrees(&missing_portal, &existing_host));

    // Use a valid portal-shaped path that doesn't exist on disk for resolve_with.
    let portal = Path::new("/run/user/999999/doc/nonexistent-agrees-check/report.docx");
    assert_eq!(
        resolve_with(
            portal,
            AccessMode::Open,
            false,
            |_| Some(existing_host.clone()),
            |_| false,
            |host, mode| portal_agrees(portal, host) && host_accessible(host, mode),
        ),
        portal
    );
    assert_eq!(
        resolve_with(
            portal,
            AccessMode::Save,
            false,
            |_| Some(existing_host.clone()),
            |_| false,
            |host, mode| portal_agrees(portal, host) && host_accessible(host, mode),
        ),
        portal
    );

    let existing_portal = dir.join("visible_portal_entry");
    assert!(std::fs::write(&existing_portal, b"same file").is_ok());
    assert!(portal_agrees(&existing_portal, &existing_host));

    // A brand-new Save target does not exist on the host yet, so portal NotFound still resolves.
    let new_portal = Path::new("/run/user/999999/doc/nonexistent-agrees-check/brand_new.docx");
    let new_host = dir.join("brand_new.docx");
    assert!(portal_agrees(new_portal, &new_host));
    assert!(host_accessible(&new_host, AccessMode::Save));
    assert_eq!(
        resolve_with(
            new_portal,
            AccessMode::Save,
            false,
            |_| Some(new_host.clone()),
            |_| false,
            |host, mode| portal_agrees(new_portal, host) && host_accessible(host, mode),
        ),
        new_host
    );
}
