//! Rows that need Unix links: a symbolic link, a symlinked folder, a dangling link as a create target,
//! and a hard link. A platform with no links skips these rows by not compiling them.

use std::fs;
use std::os::unix::fs::symlink;

use super::{Layout, MARKER, refusal};
use craft_confine::Reason;

/// Checks the resolved outside-root refusal.
fn is_outside(reason: &Reason) -> bool {
    matches!(reason, Reason::OutsideRoots)
}

/// Checks the refusal for a file with more than one name.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
fn is_hard_link(reason: &Reason) -> bool {
    matches!(reason, Reason::HardLink { .. })
}

/// An outside symlink cannot expose or change its target.
#[test]
fn a_symlink_to_outside_is_refused_for_read_write_and_create_and_the_target_is_unchanged() {
    let layout = Layout::new();
    let link = layout.write.join("link.txt");
    symlink(layout.marker(), &link).expect("link");
    let confinement = layout.confinement();

    // The link is resolved before the containment check, so its target is what is compared.
    let read = refusal(confinement.open_read(&link));
    assert!(is_outside(read.reason()));
    let write = refusal(confinement.open_write(&link));
    assert!(is_outside(write.reason()));
    assert!(!write.to_string().contains(MARKER));

    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
}

/// A `..` after a name that is a link goes up from that link's target, so its lexical collapse names another file:
/// here `hop/../real.txt` is `deep/real.txt`, not `real.txt`. Such a link is refused, not guessed at.
#[test]
fn a_symlink_with_a_parent_step_after_a_name_is_refused_rather_than_collapsed() {
    let layout = Layout::new();
    fs::create_dir_all(layout.write.join("deep/er")).expect("folders");
    fs::write(layout.write.join("real.txt"), "other").expect("file the collapsed text names");
    symlink("deep/er", layout.write.join("hop")).expect("folder link");
    symlink("hop/../real.txt", layout.write.join("link.txt")).expect("link with a parent step after a link");

    let read = refusal(layout.confinement().open_read("link.txt"));
    assert!(matches!(read.reason(), Reason::Link), "{:?}", read.reason());
}

/// The parent steps a link starts with go up from the link's own folder. They may lead to another folder of the
/// root, and a root may itself be such a link, but they can't lead out of the root.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_symlink_that_starts_with_parent_steps_is_followed_inside_the_root_only() {
    let layout = Layout::new();
    for folder in ["media", "scenes/one"] {
        fs::create_dir_all(layout.write.join(folder)).expect("folder");
    }
    fs::write(layout.write.join("media/take.wav"), "inside").expect("file");
    symlink("../../media", layout.write.join("scenes/one/media")).expect("link to a folder of the root");
    symlink("../../../outside", layout.write.join("scenes/one/out")).expect("link out of the root");
    let confinement = layout.confinement();

    confinement.open_read("scenes/one/media/take.wav").expect("read through the link");
    confinement.create("scenes/one/media/new.wav").expect("create through the link");
    assert!(layout.write.join("media/new.wav").is_file());
    assert!(is_outside(refusal(confinement.open_read("scenes/one/out/secret.txt")).reason()));
    assert!(is_outside(refusal(confinement.create("scenes/one/out/new.txt")).reason()));
    assert!(!layout.outside.join("new.txt").exists());

    let root = layout.write.join("scenes/one/media");
    let linked = craft_confine::Confinement::new(std::slice::from_ref(&root), &[]).expect("a root that is such a link");
    linked.open_read(root.join("take.wav")).expect("read below the root's configured spelling");
}

/// A link in a read root cannot extend read access.
#[test]
fn a_symlink_in_the_read_root_to_outside_is_refused() {
    let layout = Layout::new();
    symlink(layout.marker(), layout.read.join("link.txt")).expect("link");
    let confinement = layout.confinement();
    let error = refusal(confinement.open_read(layout.read.join("link.txt")));
    assert!(is_outside(error.reason()));
}

/// A folder symlink cannot extend read or create access.
#[test]
fn a_symlinked_folder_pointing_outside_is_refused_for_reads_and_creates() {
    let layout = Layout::new();
    symlink(&layout.outside, layout.write.join("dir")).expect("link");
    let confinement = layout.confinement();

    let read = refusal(confinement.open_read(layout.write.join("dir/secret.txt")));
    assert!(is_outside(read.reason()));
    let create = refusal(confinement.create(layout.write.join("dir/new.txt")));
    assert!(is_outside(create.reason()));

    assert!(!layout.outside.join("new.txt").exists());
}

/// A dangling outside symlink cannot create its target.
#[test]
fn a_dangling_link_cannot_create_a_file_outside_the_roots() {
    let layout = Layout::new();
    symlink(layout.outside.join("new.txt"), layout.write.join("new-link")).expect("link");
    let confinement = layout.confinement();
    assert!(confinement.create(layout.write.join("new-link")).is_err());
    assert!(!layout.outside.join("new.txt").exists());
}

/// An outside hard link cannot read or change its target.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_hard_link_to_outside_is_refused_for_read_and_write_and_the_target_is_unchanged() {
    let layout = Layout::new();
    let hard = layout.write.join("hard.txt");
    fs::hard_link(layout.marker(), &hard).expect("hard link");
    let confinement = layout.confinement();

    let read = refusal(confinement.open_read(&hard));
    assert!(is_hard_link(read.reason()));
    let write = refusal(confinement.open_write(&hard));
    assert!(is_hard_link(write.reason()));

    assert_eq!(fs::read_to_string(layout.marker()).expect("marker"), MARKER);
}

/// Both local names of a hard-linked file are refused.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn two_names_inside_one_root_are_refused_because_the_file_has_two_links() {
    let layout = Layout::new();
    fs::write(layout.write.join("a.txt"), "x").expect("file");
    fs::hard_link(layout.write.join("a.txt"), layout.write.join("b.txt")).expect("hard link");
    let confinement = layout.confinement();
    let error = refusal(confinement.open_read(layout.write.join("a.txt")));
    assert!(is_hard_link(error.reason()));
}

/// Directories cannot be opened as file contents.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_directory_inside_a_root_is_not_opened_as_a_file() {
    let layout = Layout::new();
    fs::create_dir(layout.write.join("sub")).expect("folder");
    let confinement = layout.confinement();
    let error = refusal(confinement.open_read(layout.write.join("sub")));
    assert!(matches!(error.reason(), Reason::NotRegularFile));
}

/// A link to a local directory in the root is resolved for reading and creating.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_local_directory_link_stays_usable() {
    let layout = Layout::new();
    let dir = layout.write.join("dir");
    fs::create_dir(&dir).expect("directory");
    fs::write(dir.join("note.txt"), "inside").expect("file");
    symlink("dir", layout.write.join("alias")).expect("relative symlink");
    let confinement = layout.confinement();
    confinement.open_read("alias/note.txt").expect("read through a relative link");
    confinement.create("alias/new.txt").expect("create through a relative link");
    assert!(dir.join("new.txt").is_file());
}

/// Network text found in an unfollowed link is classified before lookup.
#[test]
fn a_link_with_network_text_is_refused_by_name() {
    let layout = Layout::new();
    symlink("//server/share/unreachable", layout.write.join("remote")).expect("symlink");
    let err = refusal(layout.confinement().open_read("remote"));
    assert!(matches!(err.reason(), Reason::NetworkPath));
}

/// A FIFO is refused even when no peer has opened the other end.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_fifo_is_never_opened_as_a_regular_file() {
    let layout = Layout::new();
    let status = std::process::Command::new("mkfifo").arg(layout.write.join("fifo")).status().expect("mkfifo");
    assert!(status.success());
    let confinement = layout.confinement();
    assert!(matches!(refusal(confinement.open_read("fifo")).reason(), Reason::NotRegularFile));
    assert!(matches!(refusal(confinement.open_write("fifo")).reason(), Reason::NotRegularFile));
}

/// Exclusive creation leaves an existing link and its missing destination alone.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn create_requires_the_requested_leaf_to_be_new() {
    let layout = Layout::new();
    let alias = layout.write.join("alias");
    symlink("missing.txt", &alias).expect("link to a missing file");
    let error = refusal(layout.confinement().create(&alias));
    assert!(matches!(error.reason(), Reason::Io(error) if error.kind() == std::io::ErrorKind::AlreadyExists));
    assert!(!layout.write.join("missing.txt").exists());
    assert!(fs::symlink_metadata(alias).expect("link remains").is_symlink());
}

/// A folder that may be searched but not read still lets a file inside it be read, because
/// looking up a name needs search permission only. Skipped when the process reads every folder
/// (root), since the permission would not be checked and the case would prove nothing. Only the
/// platforms with search-only opens reach this case; the fallback keeps read-only opens.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "macos"))]
#[test]
fn a_search_only_folder_still_lets_its_file_be_read() {
    use std::os::unix::fs::PermissionsExt as _;

    let layout = Layout::new();
    let locked = layout.read.join("locked");
    fs::create_dir(&locked).expect("folder");
    fs::write(locked.join("inside.txt"), "visible").expect("file");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o111)).expect("search-only mode");
    if fs::read_dir(&locked).is_ok() {
        eprintln!("skipped: this process can read a folder with mode 0111 (root)");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("restore mode");
        return;
    }

    let opened = layout.confinement().open_read(locked.join("inside.txt"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("restore mode");
    assert!(opened.is_ok(), "a search-only folder refused its file: {}", opened.err().map(|e| e.to_string()).unwrap_or_default());
}

/// Other Unix platforms have no beneath-root open that this crate verifies. Every confined open is refused as
/// `Unsupported`, so configuration can succeed while no file is opened.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "freebsd")))]
#[test]
fn other_unix_platforms_refuse_every_confined_open_as_unsupported() {
    let layout = Layout::new();
    fs::write(layout.read.join("note.txt"), "keep").expect("read file");
    fs::write(layout.write.join("note.txt"), "keep").expect("write file");
    let confinement = layout.confinement();
    assert!(matches!(refusal(confinement.open_read(layout.read.join("note.txt"))).reason(), Reason::Unsupported));
    assert!(matches!(refusal(confinement.open_write(layout.write.join("note.txt"))).reason(), Reason::Unsupported));
    assert_eq!(fs::read_to_string(layout.read.join("note.txt")).expect("read file"), "keep");
    assert_eq!(fs::read_to_string(layout.write.join("note.txt")).expect("write file"), "keep");
}

/// A root reached through two chained links accepts absolute paths under its configured spelling.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
#[test]
fn a_root_reached_through_two_chained_links_accepts_its_configured_spelling() {
    let layout = Layout::new();
    let real = layout.dir.path().join("real");
    fs::create_dir_all(real.join("project")).expect("real project folder");
    fs::write(real.join("project").join("f.txt"), "kept").expect("file");
    symlink(&real, layout.dir.path().join("l2")).expect("second link");
    symlink(layout.dir.path().join("l2"), layout.dir.path().join("l1")).expect("first link");
    let root = layout.dir.path().join("l1").join("project");
    let confinement = craft_confine::Confinement::new(std::slice::from_ref(&root), &[]).expect("root behind two links");
    let mut file = confinement.open_read(root.join("f.txt")).expect("absolute path under the configured spelling");
    let mut text = String::new();
    std::io::Read::read_to_string(&mut file, &mut text).expect("read");
    assert_eq!(text, "kept");
}
