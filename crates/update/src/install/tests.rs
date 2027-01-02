//! Tests for installing, updating and removing apps.

use super::*;
#[cfg(target_os = "linux")]
use crate::repo::Hold;
use craft_ui::testing::trial;

#[cfg(target_os = "linux")]
#[trial]
fn a_named_pipe_in_place_of_the_menu_entry_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let app = &crate::suite::PHOTOCRAFT;
    let applications = dir.path().join("applications");
    std::fs::create_dir(&applications).unwrap();
    let entry = applications.join(format!("{}.desktop", app.bundle_id()));
    let text = format!("[Desktop Entry]\n{}\n", crate::desktop_entry::MARKER);
    let remove = || linux::unintegrate_from(dir.path(), app, &dir.path().join("gone.AppImage"), None);
    std::fs::write(&entry, &text).unwrap();
    remove();
    assert!(!entry.exists(), "the launcher's own entry goes");
    crate::paths::tests::with_pipe(&entry, &text, remove);
    assert!(entry.exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn appimage_staging_left_by_an_install_that_ended_partway_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let staging = |name: &str, files: &[&str]| {
        let path = folder.join(name);
        std::fs::create_dir(&path).unwrap();
        for file in files {
            std::fs::write(path.join(file), "partial").unwrap();
        }
        path
    };
    let left = [
        staging(".artcraft-launcher-Ab12Cd", &["photocraft-0.6.0-linux-x86_64.AppImage"]),
        staging(".artcraft-launcher-Ef34Gh", &["pdfcraft.appimage"]),
        staging(".artcraft-launcher-Ij56Kl", &[]),
    ];
    let link = staging(".artcraft-launcher-Fg78Hi", &[]);
    std::os::unix::fs::symlink(folder.join("elsewhere.AppImage"), link.join("linked.AppImage")).unwrap();
    let file = folder.join(".artcraft-launcher-Jk90Lm");
    std::fs::write(&file, "the user's").unwrap();
    let now = std::time::SystemTime::now();
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    // An install still copying: its folder is old, its partial copy changed later.
    let copying = staging(".artcraft-launcher-No12Pq", &["vectorcraft.AppImage"]);
    std::fs::File::options().write(true).open(copying.join("vectorcraft.AppImage")).unwrap().set_modified(now + day).unwrap();
    let kept = [
        staging(".artcraft-launcher-Mn78Op", &["a.AppImage", "notes.txt"]),
        staging(".artcraft-launcher-Qr90St", &["notes.txt"]),
        staging(".artcraft-launcher-backup-Uv12Wx", &["old"]),
        staging(".artcraft-launcher-Yz34A", &["a.AppImage"]),
        staging(".artcraft-launcher-Bc56De7", &["a.AppImage"]),
        staging("Cd78Ef", &["a.AppImage"]),
        link,
        file,
        copying,
    ];
    linux::clear_staging(folder, now);
    assert!(left.iter().chain(&kept).all(|p| p.exists()), "a folder changed within a day was removed");
    linux::clear_staging(folder, now + day + std::time::Duration::from_secs(60));
    assert!(left.iter().all(|p| !p.exists()), "a partial copy was left behind");
    assert!(kept.iter().all(|p| p.exists()), "a folder that isn't a partial install was removed");
}

#[trial]
fn swap_keeps_the_old_copy_until_the_new_one_is_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("app");
    let staged = dir.path().join("app.new");
    std::fs::create_dir(&dest).unwrap();
    std::fs::write(dest.join("v"), "old").unwrap();
    std::fs::create_dir(&staged).unwrap();
    std::fs::write(staged.join("v"), "new").unwrap();
    swap_into_place(&staged, &dest).unwrap();
    assert_eq!(std::fs::read_to_string(dest.join("v")).unwrap(), "new");
    assert!(!staged.exists() && !dir.path().join("app.old").exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    // A missing staged copy leaves the installed one alone.
    assert!(swap_into_place(&staged, &dest).is_err());
    assert_eq!(std::fs::read_to_string(dest.join("v")).unwrap(), "new");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[trial]
fn quiet_self_update_keeps_logs_context_and_required_permission_ui() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("launcher update.msi");
    std::fs::write(&file, b"test package").unwrap();
    for (context, quiet, expected) in [
        (&[][..], false, "/passive"),
        (&[][..], true, "/qn"),
        (&["ALLUSERS=2", "MSIINSTALLPERUSER=1"][..], true, "/qn"),
        (&["ALLUSERS=1"][..], true, "/passive"),
    ] {
        let cmd = reinstall_command_ui(Path::new("msiexec.exe"), &file, context, quiet).unwrap();
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[2], expected);
        assert_eq!(&args[3..5], ["/norestart", "/l*v"]);
        assert!(args[5].ends_with("launcher update.log"));
        assert_eq!(&args[6..], context);
        assert_eq!(args.iter().filter(|a| a.as_str() == "/qn" || a.as_str() == "/passive").count(), 1);
    }
}

#[trial]
fn a_release_without_a_checksum_is_refused_before_anything_is_fetched() {
    use crate::http::tests::{Reply, body, serve};
    let base = App::by_id("wordcraft").unwrap();
    let wordcraft = App { icon_png: Some(b"\x89PNG\r\n\x1a\nfake-png-bytes"), ..*base };
    let app = &wordcraft;
    let (body, _) = body();
    let (url, requests) = serve(body.clone(), vec![Reply::Full]);
    // Neither a per-file digest nor a SHA256SUMS.txt in the release.
    let asset = Asset { name: "wordcraft-0.3.1-test.pkg".into(), size: body.len() as u64, url, sha256: None };
    let release = Release { assets: vec![asset.clone()], ..Release::default() };
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let kind = if cfg!(windows) { PackageKind::Dmg } else { PackageKind::Msi };
    let mut phases = Vec::new();
    let mut phase = |p: JobPhase| phases.push(p);
    let mut job = Job {
        http: &http,
        paths: &paths,
        stop: &Stop::default(),
        phase: &mut phase,
        install_locations: &InstallLocations::default(),
        replace: false,
    };
    let err = install(app, &release, &asset, kind, None, None, &mut job).unwrap_err();
    assert!(err.contains("publishes no checksum"), "{err}");
    assert!(!download_path(&paths, &asset).exists());
    assert!(requests.lock().unwrap().is_empty(), "nothing was fetched");
    assert!(!phases.contains(&JobPhase::Installing));
}

#[cfg(unix)]
fn tarball(path: &Path, entries: &[&str]) {
    let f = std::fs::File::create(path).unwrap();
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(f, flate2::Compression::fast()));
    for name in entries {
        let mut h = tar::Header::new_gnu();
        h.set_size(2);
        h.set_mode(0o755);
        h.set_cksum();
        b.append_data(&mut h, name, &b"hi"[..]).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap();
}

#[cfg(target_os = "freebsd")]
#[trial]
fn remove_files_refuses_escaping_paths() {
    assert!(freebsd::remove_files(&[PathBuf::from("/etc/shadow")], false).is_err());
    if let Some(home) = crate::folders::home_dir() {
        let prefix = home.join(".local");
        assert!(freebsd::remove_files(&[prefix.join("../escaped")], false).is_err());
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_tarball_binary_that_is_a_symlink_out_of_the_tree_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let base = App::by_id("wordcraft").unwrap();
    let wordcraft = App { icon_png: Some(b"\x89PNG\r\n\x1a\nfake-png-bytes"), ..*base };
    let app = &wordcraft;
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());

    // A working install the rejected update must leave untouched.
    let good = dir.path().join("wordcraft-0.3.0-linux-x86_64.tar.gz");
    tarball(&good, &["wordcraft-0.3.0-linux-x86_64/bin/wordcraft"]);
    let bin = linux::install_tree(app, &checked(good), &paths).unwrap();
    assert_eq!(std::fs::read_to_string(&bin).unwrap(), "hi");

    // A file outside the install tree that the archive tries to chmod through a symlink.
    let outside = dir.path().join("victim");
    std::fs::write(&outside, b"secret").unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o600)).unwrap();

    // A tarball whose bin/wordcraft is a symlink to that external file.
    let file = dir.path().join("evil.tar.gz");
    let f = std::fs::File::create(&file).unwrap();
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(f, flate2::Compression::fast()));
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    link.set_mode(0o777);
    link.set_cksum();
    b.append_link(&mut link, "wordcraft-0.3.0-linux-x86_64/bin/wordcraft", &outside).unwrap();
    // A second real file so the top folder is detected.
    let mut reg = tar::Header::new_gnu();
    reg.set_size(2);
    reg.set_mode(0o644);
    reg.set_cksum();
    b.append_data(&mut reg, "wordcraft-0.3.0-linux-x86_64/share/applications/ai.storyteller.wordcraft.desktop", &b"hi"[..]).unwrap();
    b.into_inner().unwrap().finish().unwrap();

    let result = linux::install_tree(app, &checked(file), &paths);
    assert!(result.is_err(), "a symlink binary must be rejected: {result:?}");
    assert!(result.unwrap_err().contains("symlink"));
    // The external file keeps its original mode: the chmod never reached it.
    let mode = std::fs::metadata(&outside).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "the external file's permissions must be untouched");
    // The rejected update left the previously installed, working binary fully intact.
    assert!(bin.is_file(), "the rejected update must not remove the working binary");
    assert_eq!(std::fs::read_to_string(&bin).unwrap(), "hi");
}

#[cfg(target_os = "linux")]
const FLATPAK_ID: &str = "ai.storyteller.soundcraft";
#[cfg(target_os = "linux")]
const ALREADY_THERE: &str = "ai.storyteller.soundcraft already installed";
#[cfg(target_os = "linux")]
const INSTALL_CALL: &str = "install --user -y --noninteractive --reinstall --bundle /proc/self/fd/0 checked";

/// Runs `install` against a stand-in `flatpak` that logs its calls, an install with the text of its
/// bundle, and fails its first `failures` installs with `why`. Returns the result and the calls.
#[cfg(target_os = "linux")]
fn with_fake_flatpak(
    flatpak_version: &str,
    failures: u32,
    why: &str,
    uninstall_exit: u32,
    install: impl FnOnce(&linux::Root<'_>) -> Result<(), String>,
) -> (Result<(), String>, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let (script, calls) = (dir.path().join("flatpak"), dir.path().join("calls"));
    let log = calls.display();
    std::fs::write(
        &script,
        format!(
            r#"text=
[ "$1" = install ] && text=" $(cat "$7")"
echo "$*$text" >> "{log}"
case "$1" in
--version) echo "Flatpak {flatpak_version}" ;;
uninstall) exit {uninstall_exit} ;;
install)
[ "$(grep -c '^install' "{log}")" -gt {failures} ] && exit 0
echo "error: Failed to install bundle: {why}" >&2
exit 1 ;;
esac
"#
        ),
    )
    .unwrap();
    let flatpak = || {
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg(&script);
        cmd
    };
    let queue = crate::queue::Queue::new();
    let root = linux::Root { queue: &queue, run: &|_| Ok(()), flatpak: &flatpak };
    std::fs::write(&calls, "").unwrap();
    let result = install(&root);
    (result, std::fs::read_to_string(calls).unwrap().lines().map(str::to_string).collect())
}

#[cfg(target_os = "linux")]
fn update_bundle(root: &linux::Root<'_>) -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let download = checked_download(dir.path().join("app.flatpak"), "checked");
    linux::update_flatpak_bundle_via(root, &download, FLATPAK_ID, None, &Stop::default(), &mut |_| {})
}

/// `text` written to `file`, as a download that passed its checksum.
#[cfg(any(target_os = "linux", target_os = "freebsd", windows))]
fn checked_download(file: PathBuf, text: &str) -> Checked {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    checked(file)
}

/// `file` as a download that passed its checksum.
pub(crate) fn checked(file: PathBuf) -> Checked {
    let sha256 = crate::http::sha256_file(&file).unwrap();
    let size = std::fs::metadata(&file).unwrap().len();
    Checked { file, sha256, size }
}

#[cfg(unix)]
#[trial]
fn a_copy_of_a_download_is_the_file_that_was_checked() {
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("app");
    std::fs::write(&file, "checked").unwrap();
    let mut download = checked(file.clone());
    download.sha256.make_ascii_uppercase();
    let mut copy = tempfile::tempfile().unwrap();
    download.copy_into(&mut copy).unwrap();
    std::fs::write(&file, "changed").unwrap();
    let mut text = String::new();
    copy.read_to_string(&mut text).unwrap();
    assert_eq!(text, "checked");

    let refused = |text: &str| {
        std::fs::write(&file, text).unwrap();
        let mut copy = tempfile::tempfile().unwrap();
        assert_eq!(download.copy_into(&mut copy), Err(CHANGED_ERROR.into()), "{text:?}");
        copy.metadata().unwrap().len()
    };
    refused("changed");
    refused("");
    assert_eq!(refused("checked, and then much more"), download.size + 1, "a longer file is not copied whole");
    std::fs::write(&file, "checked").unwrap();
    let error = download.copy_into(&mut std::fs::File::open(&file).unwrap()).unwrap_err();
    assert!(error.starts_with("couldn't copy "), "{error}");
    std::fs::remove_file(&file).unwrap();
    let error = download.copy_into(&mut tempfile::tempfile().unwrap()).unwrap_err();
    assert!(error.starts_with("couldn't read "), "{error}");
}

#[cfg(target_os = "linux")]
#[trial]
fn a_tarball_changed_after_its_check_is_not_unpacked() {
    let app = App::by_id("wordcraft").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let file = dir.path().join("wordcraft.tar.gz");
    tarball(&file, &["top/bin/wordcraft"]);
    let download = checked(file.clone());
    let bin = linux::install_tree(app, &download, &paths).unwrap();
    assert_eq!(std::fs::read_dir(&paths.cache).unwrap().count(), 0, "neither the copy nor the unpacked files stay");

    // A complete release, but not the one that was checked.
    tarball(&file, &["top/bin/wordcraft", "top/share/other"]);
    assert_eq!(linux::install_tree(app, &download, &paths), Err(CHANGED_ERROR.into()));
    assert_eq!(std::fs::read_to_string(&bin).unwrap(), "hi");
    assert!(!paths.apps().join("wordcraft/share").exists());
    assert_eq!(std::fs::read_dir(&paths.cache).unwrap().count(), 0);
}

#[cfg(unix)]
#[trial]
fn a_read_only_folder_left_by_an_earlier_unpack_is_removed_first() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("staging");
    let left = staging.join("old/bin");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("wordcraft"), "old").unwrap();
    std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o500)).unwrap();
    let file = dir.path().join("wordcraft.tar.gz");
    tarball(&file, &["top/bin/wordcraft"]);
    let tree = tree::unpack(App::by_id("wordcraft").unwrap(), &checked(file), &staging).unwrap();
    assert_eq!(tree, staging.join("top"));
    assert!(!left.exists());

    // A file in place of the folder can't be emptied.
    let file = dir.path().join("wordcraft.tar.gz");
    let error = tree::unpack(App::by_id("wordcraft").unwrap(), &checked(file.clone()), &file).unwrap_err();
    assert!(error.starts_with("couldn't empty "), "{error}");
}

#[cfg(target_os = "linux")]
#[trial]
fn an_appimage_changed_after_its_check_is_not_installed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let apps = dir.path().join("apps");
    std::fs::create_dir(&apps).unwrap();
    let download = checked_download(dir.path().join("downloads/app"), "checked");
    let install = || linux::install_appimage(&download, "app.AppImage", Some(&apps), None, true);
    let (path, _) = install().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "checked");
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o755);

    std::fs::write(&download.file, "changed").unwrap();
    assert_eq!(install(), Err(CHANGED_ERROR.into()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "checked");
    assert_eq!(std::fs::read_dir(&apps).unwrap().count(), 1, "the partial copy is removed");
}

/// Runs a root step's command line as this user.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn run_step(args: &[impl AsRef<std::ffi::OsStr>]) -> Result<(), String> {
    root_outcome(std::process::Command::new(&args[0]).args(&args[1..]).status().unwrap().code())
}

/// A command that lists the paths it is given in `<out>` and their contents in `<out>.text`.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn listing(out: &Path) -> [&std::ffi::OsStr; 4] {
    ["/bin/sh".as_ref(), "-c".as_ref(), r#"printf '%s\n' "$@" > "$0"; cat "$@" > "$0.text""#.as_ref(), out.as_os_str()]
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[trial]
fn a_root_step_works_on_checked_copies_that_are_gone_afterwards() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let one = checked_download(dir.path().join("a b/app.deb"), "one ");
    let mut two = checked_download(dir.path().join("c/app.deb"), "two");
    two.sha256.make_ascii_uppercase();
    let targets = [root_step::target(&one), root_step::target(&two)];
    assert_eq!(run_step(&root_step::with_checked_copies(&listing(&out), &targets)), Ok(()));
    assert_eq!(std::fs::read_to_string(dir.path().join("out.text")).unwrap(), "one two");
    let paths = std::fs::read_to_string(&out).unwrap();
    assert_eq!(paths.lines().count(), 2);
    for path in paths.lines() {
        assert!(path.starts_with("/var/tmp/craft-update.") && path.ends_with("/app.deb"), "{path}");
        assert!(!Path::new(path).exists(), "{path}");
    }
    // The command's own failure stays readable.
    let failed = run_step(&root_step::with_checked_copies(&["/bin/sh", "-c", "exit 7"], &targets));
    assert_eq!(failed, Err("the system installer stopped with error 7".into()));
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[trial]
fn a_root_step_copies_a_relative_download_named_like_an_option() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let download = Checked { file: "-app.deb".into(), ..checked_download(dir.path().join("-app.deb"), "checked") };
    let args = root_step::with_checked_copies(&listing(&out), &[root_step::target(&download)]);
    let status = std::process::Command::new(&args[0]).args(&args[1..]).current_dir(dir.path()).status().unwrap();
    assert_eq!(root_outcome(status.code()), Ok(()));
    assert_eq!(std::fs::read_to_string(dir.path().join("out.text")).unwrap(), "checked");
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[trial]
fn a_root_step_runs_nothing_when_one_download_changed_or_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let same = checked_download(dir.path().join("a.deb"), "a");
    let other = checked_download(dir.path().join("b.deb"), "b");
    let args = root_step::with_checked_copies(&listing(&out), &[root_step::target(&same), root_step::target(&other)]);
    std::fs::write(&other.file, "c").unwrap();
    assert_eq!(run_step(&args), root_outcome(Some(CHANGED)));
    assert!(!out.exists());
    // No more than the download's size is copied, so what was added after it stays out.
    std::fs::write(&other.file, "b and more").unwrap();
    assert_eq!(run_step(&args), Ok(()));
    assert_eq!(std::fs::read_to_string(dir.path().join("out.text")).unwrap(), "ab");
    std::fs::remove_file(&out).unwrap();
    std::fs::remove_file(&other.file).unwrap();
    assert_eq!(run_step(&args), root_outcome(Some(NOT_COPIED)));
    assert!(!out.exists());
    let result = crate::paths::tests::with_pipe(&other.file, "b", || run_step(&args));
    assert_eq!(result, root_outcome(Some(NOT_COPIED)));
    assert!(!out.exists());
}

/// A stand-in `timeout` puts a named pipe in the download's place after the root step has tested the
/// file, then runs the real `timeout` with a shorter limit.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[trial]
fn a_root_step_gives_up_on_a_download_replaced_by_a_pipe_after_its_test() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let download = checked_download(dir.path().join("app.deb"), "checked");
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let real = find_in(&SYSTEM_BIN_DIRS, "timeout".as_ref()).unwrap();
    let script = format!(
        r#"#!/bin/sh
dir=${{0%/*}}
shift
rm "$dir/../app.deb" && mkfifo "$dir/../app.deb" || exit 1
{} 1 "$@"
code=$?
echo "$code" > "$dir/code"
exit "$code"
"#,
        real.display()
    );
    let stand_in = bin.join("timeout");
    std::fs::write(&stand_in, script).unwrap();
    std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
    let args = root_step::with_checked_copies(&listing(&out), &[root_step::target(&download)]);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let status = std::process::Command::new(&args[0]).args(&args[1..]).env("PATH", path).status().unwrap();
    // 124: the limit ended the wait for a writer.
    assert_eq!(std::fs::read_to_string(bin.join("code")).unwrap(), "124\n");
    assert_eq!(status.code(), Some(NOT_COPIED));
    assert!(!out.exists());
}

/// What installs a package format for all users.
#[cfg(target_os = "linux")]
enum SystemWide {
    /// The system's package tool.
    PackageTool,
    /// `flatpak install --system`.
    Bundle,
    /// The unpacking into `/usr/local` on FreeBSD.
    Tree,
    /// No root command of this crate.
    NoRootCommand,
}

/// A new package format that root installs belongs in one of the arms that
/// [`every_system_wide_install_refuses_a_download_changed_during_the_password_prompt`] tests.
#[cfg(target_os = "linux")]
fn system_wide(kind: PackageKind) -> SystemWide {
    match kind {
        PackageKind::Deb | PackageKind::Rpm | PackageKind::ArchPkg => SystemWide::PackageTool,
        PackageKind::Flatpak => SystemWide::Bundle,
        PackageKind::TarGz => SystemWide::Tree,
        PackageKind::Msi | PackageKind::PortableZip | PackageKind::Dmg | PackageKind::AppImage => SystemWide::NoRootCommand,
    }
}

/// Writes the shell script `text` as the program `file`. `install` copies it there, because a file
/// that another thread's child process still has open for writing can't be run.
#[cfg(target_os = "linux")]
fn program(file: &Path, text: &str) {
    let script = file.with_extension("script");
    std::fs::write(&script, format!("#!/bin/sh\n{text}\n")).unwrap();
    assert!(std::process::Command::new("install").args(["-m", "755"]).args([script.as_path(), file]).status().unwrap().success());
}

/// Installs a download of `kind` with a stand-in for its package tool, and returns the result and
/// what the tool installed. The download becomes `prompt` while the password prompt is open.
#[cfg(target_os = "linux")]
fn install_with_stand_in_tool(kind: PackageKind, prompt: Option<&str>) -> (Result<(), String>, Option<String>) {
    let dir = tempfile::tempdir().unwrap();
    let tools = dir.path().join("tools");
    std::fs::create_dir(&tools).unwrap();
    let copy = r#"for package; do :; done; cat "$package" > "${0%/*}/installed""#;
    program(&tools.join(linux::install_command(kind).unwrap()[0]), copy);
    let download = checked_download(dir.path().join("app.package"), "checked");
    let run = |args: &[&std::ffi::OsStr]| {
        if let Some(text) = prompt {
            std::fs::write(&download.file, text).unwrap();
        }
        run_step(args)
    };
    let queue = crate::queue::Queue::new();
    let flatpak = || std::process::Command::new("false");
    let root = linux::Root { queue: &queue, run: &run, flatpak: &flatpak };
    let programs = [tools.to_str().unwrap()];
    let result = linux::install_package_with(&programs, &root, (kind, Hold::Free), &download, None, &Stop::default(), &mut |_| {});
    let installed = match std::fs::read_to_string(tools.join("installed")) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("couldn't read what the tool installed: {e}"),
    };
    (result, installed)
}

#[cfg(target_os = "linux")]
#[trial]
fn a_missing_package_tool_fails_before_running_as_root() {
    let dir = tempfile::tempdir().unwrap();
    let tools = dir.path().join("tools");
    std::fs::create_dir(&tools).unwrap();
    let programs = [tools.to_str().unwrap()];
    let download = checked_download(dir.path().join("app.package"), "checked");
    let queue = crate::queue::Queue::new();
    let root = linux::Root { queue: &queue, run: &|_| panic!("ran without a package tool"), flatpak: &|| std::process::Command::new("false") };
    for kind in [PackageKind::Deb, PackageKind::Rpm, PackageKind::ArchPkg] {
        let program = linux::install_command(kind).unwrap()[0];
        let result = linux::install_package_with(&programs, &root, (kind, Hold::Free), &download, None, &Stop::default(), &mut |_| {});
        assert_eq!(result, Err(format!("{program} isn't installed")), "{kind:?}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn every_system_wide_install_refuses_a_download_changed_during_the_password_prompt() {
    let changed = root_outcome(Some(CHANGED));
    let dir = tempfile::tempdir().unwrap();
    for kind in PackageKind::ALL {
        match system_wide(kind) {
            SystemWide::PackageTool => {
                assert_eq!(install_with_stand_in_tool(kind, None), (Ok(()), Some("checked".into())), "{kind:?}");
                assert_eq!(install_with_stand_in_tool(kind, Some("changed")), (changed.clone(), None), "{kind:?}");
            }
            SystemWide::Bundle => {
                let bundle = checked_download(dir.path().join("app.flatpak"), "checked");
                let pkexec = dir.path().join("pkexec");
                program(&pkexec, r#"printf changed > "${0%/*}/app.flatpak"; exec "$@""#);
                let queue = crate::queue::Queue::new();
                let root = linux::Root { queue: &queue, run: &|_| Ok(()), flatpak: &|| panic!("ran per-user Flatpak") };
                let missing = || Err("pkexec lookup failed".into());
                let result = linux::update_flatpak_bundle_via(&root, &bundle, FLATPAK_ID, Some(&missing), &Stop::default(), &mut |_| {});
                assert_eq!(result, Err("pkexec lookup failed".into()), "{kind:?}");
                let find_pkexec = || Ok(Some(pkexec.clone()));
                let result = linux::update_flatpak_bundle_via(&root, &bundle, FLATPAK_ID, Some(&find_pkexec), &Stop::default(), &mut |_| {});
                assert_eq!(result, changed, "{kind:?}");
            }
            SystemWide::Tree => {
                let (file, other) = (dir.path().join("photocraft.tar.gz"), dir.path().join("other.tar.gz"));
                tarball(&file, &["bin/photocraft"]);
                tarball(&other, &["bin/photocraft", "bin/other"]);
                let prefix = dir.path().join("local");
                let download = checked(file);
                let run = |args: &[&std::ffi::OsStr]| {
                    std::fs::rename(&other, &download.file).unwrap();
                    run_step(args)
                };
                assert_eq!(root_step::install_tree(&crate::suite::PHOTOCRAFT, &prefix, &download, &run), changed, "{kind:?}");
                assert!(!prefix.exists(), "{kind:?}");
            }
            SystemWide::NoRootCommand => {
                assert!(linux::install_command(kind).is_none(), "{kind:?}");
                let download = checked_download(dir.path().join("app.package"), "checked");
                let queue = crate::queue::Queue::new();
                let root = linux::Root { queue: &queue, run: &|_| panic!("ran as root"), flatpak: &|| panic!("ran Flatpak") };
                let result = linux::install_package_with(&[], &root, (kind, Hold::Free), &download, None, &Stop::default(), &mut |_| {});
                assert_eq!(result, Err(format!("{} isn't a system package", kind.label())), "{kind:?}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_system_wide_bundle_is_checked_again_by_the_root_step() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = checked_download(dir.path().join("app.flatpak"), "checked");
    let sandbox = linux::system_bundle_args(None, &bundle);
    let host = linux::system_bundle_args(Some(Path::new("/usr/bin/pkexec")), &bundle);
    assert_eq!(sandbox[..4], ["flatpak-spawn", "--host", "pkexec", "/bin/sh"]);
    assert_eq!(host[..2], ["/usr/bin/pkexec", "/bin/sh"]);
    let step = &host[1..];
    assert_eq!(&sandbox[3..], step);
    let flatpak = step.iter().position(|a| a == "/usr/bin/flatpak").unwrap();
    assert_eq!(step[flatpak + 1..], ["install", "--system", "-y", "--noninteractive", "--reinstall", "--bundle"]);
    let run = || std::process::Command::new(&step[0]).args(&step[1..]).output().unwrap();
    std::fs::write(&bundle.file, "changed").unwrap();
    let changed = run();
    assert_eq!(changed.status.code(), Some(CHANGED));
    assert_eq!(linux::flatpak_bundle_error(&changed), root_outcome(Some(CHANGED)));
    std::fs::remove_file(&bundle.file).unwrap();
    let missing = run();
    assert_eq!(missing.status.code(), Some(NOT_COPIED));
    assert_eq!(linux::flatpak_bundle_error(&missing), root_outcome(Some(NOT_COPIED)));
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[trial]
fn a_root_step_unpacks_tarball_layouts_into_the_prefix() {
    let app = &crate::suite::PHOTOCRAFT;
    let desktop = format!("share/applications/{}.desktop", app.bundle_id());
    let flat = ["top/photocraft".to_string(), format!("top/{}.desktop", app.bundle_id()), "top/README".into()];
    let tree = ["top/bin/photocraft".to_string(), format!("top/{desktop}")];
    let at_root = ["bin/photocraft".to_string(), desktop.clone()];
    for entries in [&flat[..], &tree[..], &at_root[..]] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("photocraft.tar.gz");
        tarball(&file, &entries.iter().map(String::as_str).collect::<Vec<_>>());
        let download = checked(file);
        let staged = tree::unpack(app, &download, &dir.path().join("staging")).unwrap();
        let expected = tree::files(&staged).unwrap();
        // The root step reads nothing from the staging folder.
        std::fs::remove_dir_all(dir.path().join("staging")).unwrap();
        let prefix = dir.path().join("local");
        assert_eq!(root_step::install_tree(app, &prefix, &download, &|args| run_step(args)), Ok(()));
        assert_eq!(tree::files(&prefix).unwrap(), expected);
        assert_eq!(expected, [PathBuf::from("bin/photocraft"), PathBuf::from(&desktop)]);
        // A folder where the binary goes stops the install instead of taking the binary in.
        let taken = dir.path().join("taken");
        std::fs::create_dir_all(taken.join("bin/photocraft")).unwrap();
        assert!(root_step::install_tree(app, &taken, &download, &|args| run_step(args)).is_err());
        assert!(!taken.join("bin/photocraft/photocraft").exists());
    }

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photocraft.tar.gz");
    tarball(&file, &[&desktop]);
    let prefix = dir.path().join("local");
    assert!(root_step::install_tree(app, &prefix, &checked(file), &|args| run_step(args)).is_err());
    assert!(!prefix.exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn a_self_update_never_uninstalls_the_app_it_runs_from() {
    // The update landed earlier and never restarted, so only the restart is left.
    let (result, calls) = with_fake_flatpak("1.14.6", 1, ALREADY_THERE, 0, update_bundle);
    assert_eq!((result, calls), (Ok(()), vec![INSTALL_CALL.to_string()]));

    let (result, calls) = with_fake_flatpak("1.14.6", 0, ALREADY_THERE, 0, update_bundle);
    assert_eq!((result, calls), (Ok(()), vec![INSTALL_CALL.to_string()]));

    // Anything else is still a failure: a broken bundle, or one holding another app.
    for why in ["Invalid checksum", "ai.storyteller.photocraft already installed"] {
        let (result, calls) = with_fake_flatpak("1.14.6", 1, why, 0, update_bundle);
        assert_eq!(result, Err(format!("Flatpak couldn't install the bundle: Failed to install bundle: {why}")));
        assert_eq!(calls, [INSTALL_CALL]);
    }
}

/// An install that switches the stand-in of [`try_flatpak_migration`] to the remote. As with
/// Flatpak, the commit in place is another one than the image digest that `remote-ls` lists.
#[cfg(target_os = "linux")]
const SWITCHES: &str = r#"echo artcraft-oci > "$dir/origin"; echo c885f856ce0c7c74 > "$dir/commit"; echo 0123456789abcdef > "$dir/digest""#;

/// Both tries of a per-user install read the checked bundle when the download changes before each
/// Flatpak command. A download that changed earlier stops the install before anything is uninstalled.
#[cfg(target_os = "linux")]
#[trial]
fn a_per_user_bundle_changed_after_its_check_is_not_installed() {
    let install = |changed_before: bool| {
        with_fake_flatpak("1.14.6", 1, ALREADY_THERE, 0, |root| {
            let dir = tempfile::tempdir().unwrap();
            let download = checked_download(dir.path().join("app.flatpak"), "checked");
            let change = || std::fs::write(&download.file, "changed").unwrap();
            if changed_before {
                change();
            }
            let flatpak = || {
                change();
                (root.flatpak)()
            };
            let root = linux::Root { queue: root.queue, run: root.run, flatpak: &flatpak };
            let result =
                linux::install_package_via(&root, PackageKind::Flatpak, &download, Some(FLATPAK_ID), Hold::Free, &Stop::default(), &mut |_| {});
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "the copy has no name");
            result
        })
    };
    let uninstall = format!("uninstall --user -y --noninteractive {FLATPAK_ID}");
    assert_eq!(install(false), (Ok(()), [INSTALL_CALL, "--version", &uninstall, INSTALL_CALL].map(str::to_string).into()));
    assert_eq!(install(true), (Err(CHANGED_ERROR.into()), Vec::new()));
}

/// [`try_flatpak_migration`] with a `flatpak` that is there. Returns the result and the calls.
#[cfg(target_os = "linux")]
fn migrate_with_fake_flatpak(version_reply: &str, install: &str) -> (Result<bool, linux::MoveError>, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let (result, _) = try_flatpak_migration(dir.path(), Some(version_reply), install, &Stop::default());
    let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
    (result, calls.lines().map(str::to_string).collect())
}

/// Runs the migration with a stand-in whose remote has the app. The version reply and `install`,
/// which runs for the install from the remote, are shell code. With no reply, the Flatpak
/// executable is missing. Returns the result and the number of commands made.
#[cfg(target_os = "linux")]
fn try_flatpak_migration(dir: &Path, version_reply: Option<&str>, install: &str, stop: &Stop) -> (Result<bool, linux::MoveError>, usize) {
    let (script, calls) = (dir.join("flatpak"), dir.join("calls"));
    if let Some(version_reply) = version_reply {
        let log = calls.display();
        std::fs::write(
            &script,
            format!(
                r#"dir="{dir}"
echo "$*" >> "{log}"
case "$*" in
--version) {version_reply} ;;
*"info --show-ref"*) if [ -e "$dir/ref" ]; then cat "$dir/ref"; else echo app/ai.storyteller.photocraft/{arch}/stable; fi ;;
*"info --show-origin"*) cat "$dir/origin" ;;
*"info --show-commit"*) cat "$dir/commit" ;;
*" info "*) echo "Commit: $(cat "$dir/commit")"; [ ! -e "$dir/digest" ] || echo "Alt-id: $(cat "$dir/digest")" ;;
*" remotes "*) [ ! -e "$dir/fail-list" ] || [ ! -s "$dir/remotes" ] || exit 1
    printf 'photocraft-origin\toci+https://getartcraft.com\n'; cat "$dir/remotes" ;;
*" remote-add "*) printf 'artcraft-oci\toci+https://getartcraft.com\n' > "$dir/remotes"; [ ! -e "$dir/raced" ] ;;
*" remote-delete "*) rm "$dir/remotes" ;;
*" remote-ls "*) printf 'app/ai.storyteller.photocraft/%s/stable\t1.2.3\t0123456789ab\n' {arch} other ;;
*" install "*) {install} ;;
esac
"#,
                dir = dir.display(),
                arch = std::env::consts::ARCH
            ),
        )
        .unwrap();
        std::fs::write(dir.join("origin"), "photocraft-origin\n").unwrap();
        std::fs::write(dir.join("commit"), "fedcba9876543210\n").unwrap();
        std::fs::write(dir.join("remotes"), "").unwrap();
    }
    let commands = std::cell::Cell::new(0);
    let flatpak = || {
        commands.set(commands.get() + 1);
        if version_reply.is_some() {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.arg(&script);
            cmd
        } else {
            std::process::Command::new(&script)
        }
    };
    let app = crate::App::by_id("photocraft").unwrap();
    let result = linux::migrate_user_bundle_via(&flatpak, app, &app.bundle_id(), &version::parse("1.2.3").unwrap(), stop);
    (result, commands.get())
}

#[cfg(target_os = "linux")]
#[trial]
fn only_a_first_party_stable_flatpak_update_without_a_pin_or_replace_can_move() {
    let app = crate::App::by_id("photocraft").unwrap();
    let other = App { repo: "storytold-other/photocraft", ..*app };
    let selected = version::parse("1.2.3").unwrap();
    let version = Some(&selected);
    let flatpak = PackageKind::Flatpak;
    assert_eq!(flatpak_remote_version(app, flatpak, false, false, false, version), version);
    assert_eq!(flatpak_remote_version(&other, flatpak, false, false, false, version), None);
    assert_eq!(flatpak_remote_version(app, PackageKind::Rpm, false, false, false, version), None);
    assert_eq!(flatpak_remote_version(app, flatpak, true, false, false, version), None);
    assert_eq!(flatpak_remote_version(app, flatpak, false, true, false, version), None);
    assert_eq!(flatpak_remote_version(app, flatpak, false, false, true, version), None);
    assert_eq!(flatpak_remote_version(app, flatpak, false, false, false, None), None);
}

#[cfg(target_os = "linux")]
#[trial]
fn an_unreadable_version_choice_counts_as_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("versions.json");
    assert!(!counts_as_pinned(&path, "photocraft"));
    std::fs::write(&path, "{").unwrap();
    assert!(counts_as_pinned(&path, "photocraft"));
    std::fs::write(&path, r#"{"apps":{"photocraft":{"Pinned":"1.2.3"},"pdfcraft":"Nightly","wordcraft":"Future"}}"#).unwrap();
    assert!(counts_as_pinned(&path, "photocraft"));
    assert!(counts_as_pinned(&path, "wordcraft"));
    assert!(!counts_as_pinned(&path, "pdfcraft"));
    assert!(!counts_as_pinned(&path, "soundcraft"));
}

#[cfg(target_os = "linux")]
#[trial]
fn the_packages_of_pinned_apps_are_named_from_the_built_in_list() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("versions.json");
    assert_eq!(packages_to_hold(&path, "deb"), Ok(Vec::new()));
    let choices = r#"{"apps":{"photocraft":{"Pinned":"v1.2.3"},"pdfcraft":"Nightly","wordcraft":"Future","artcraft-launcher":{"Pinned":"v1.0.0"}}}"#;
    std::fs::write(&path, choices).unwrap();
    for format in ["deb", "rpm"] {
        assert_eq!(packages_to_hold(&path, format).unwrap(), ["artcraft-launcher", "photocraft", "wordcraft"], "{format}");
    }
    let arch = ["ai.storyteller.artcraft-launcher", "ai.storyteller.photocraft", "ai.storyteller.wordcraft"];
    assert_eq!(packages_to_hold(&path, "arch").unwrap(), arch);

    // A package that can't be named can't be held: every app in a damaged file, an app that isn't in
    // the list, and a nightly build, which can be in a package of its own.
    for (choices, why) in [
        ("{", "can't be read"),
        (r#"{"apps":{"photocraft":{"Pinned":"v1.2.3"},"bash":{"Pinned":"v5"}}}"#, "\"bash\" is pinned"),
        (r#"{"apps":{"photocraft":{"Pinned":"v1.2.3-nightly.20261228"}}}"#, "\"photocraft\" is pinned"),
    ] {
        std::fs::write(&path, choices).unwrap();
        let error = packages_to_hold(&path, "deb").unwrap_err();
        assert!(error.contains(why), "{choices}: {error}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn only_an_allowed_bundle_with_a_package_id_starts_a_flatpak_move() {
    let mut installed = Installed {
        version: None,
        source: InstallSource::Flatpak,
        location: "ai.storyteller.photocraft".into(),
        package: Some("ai.storyteller.photocraft".into()),
        externally_managed: false,
        origin: Some("other".into()),
        installation: Some("user".into()),
    };
    let migrate = |_: &str| Err("unexpected Flatpak move".into());
    assert_eq!(linux::migrate_bundle_to_oci_via(&installed, true, migrate), Ok(false));
    installed.origin = Some("photocraft-origin".into());
    assert_eq!(linux::migrate_bundle_to_oci_via(&installed, false, migrate), Ok(false));
    installed.package = None;
    assert_eq!(linux::migrate_bundle_to_oci_via(&installed, true, migrate), Err("Flatpak installation has no package ID".into()));
}

#[cfg(target_os = "linux")]
#[trial]
fn a_bundle_moves_to_the_repository_only_when_flatpak_checks_its_signatures() {
    // An older Flatpak, and one whose version can't be read, keep the bundle and change nothing.
    for reply in [
        "echo Flatpak 1.16.6",
        "echo Flatpak 1.17.0",
        "echo Flatpak 1.18",
        "echo unknown",
        "echo other text 1.18.6",
        "echo Flatpak 1.18.6 extra",
        "echo Flatpak 1.18.6; exit 1",
    ] {
        let (result, calls) = migrate_with_fake_flatpak(reply, SWITCHES);
        assert_eq!((result, calls), (Ok(false), vec!["--version".to_string()]), "{reply}");
    }
    // The stand-in's `photocraft-origin` has the remote's URL too. It isn't used: an app on a
    // remote with a bundle's own name still counts as a bundle install.
    let install =
        format!("--user install --reinstall -y --noninteractive artcraft-oci app/ai.storyteller.photocraft/{}/stable", std::env::consts::ARCH);
    for reply in ["echo Flatpak 1.17.1", "echo Flatpak 1.18.6"] {
        let (result, calls) = migrate_with_fake_flatpak(reply, SWITCHES);
        assert_eq!(result, Ok(true), "{reply}: {calls:?}");
        assert!(calls.contains(&install), "{reply}: {calls:?}");
    }
}

/// A copy for another architecture or on another branch stays as it is, although the remote has a
/// release for that architecture: the program that updates is not that copy.
#[cfg(target_os = "linux")]
#[trial]
fn only_the_release_ref_of_this_architecture_moves_to_the_repository() {
    let id = "ai.storyteller.photocraft";
    for reference in [format!("app/{id}/other/stable"), format!("app/{id}/{}/beta", std::env::consts::ARCH)] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ref"), &reference).unwrap();
        let (result, _) = try_flatpak_migration(dir.path(), Some("echo Flatpak 1.18.6"), SWITCHES, &Stop::default());
        assert_eq!(result, Ok(false), "{reference}");
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.lines().last(), Some("--user info --show-ref ai.storyteller.photocraft"), "{reference}");
    }
    assert!(linux::is_release_ref(&format!("app/{id}/{}/stable", std::env::consts::ARCH), id));
    assert!(!linux::is_release_ref("", id));
}

#[cfg(target_os = "linux")]
#[trial]
fn a_failed_move_puts_the_bundle_back_only_when_the_app_changed() {
    let next = |install: &str| {
        let (result, calls) = migrate_with_fake_flatpak("echo Flatpak 1.18.6", install);
        assert!(calls.iter().any(|call| call == "--user remote-delete artcraft-oci"), "{calls:?}");
        let stop = Stop::default();
        stop.cancel();
        // The job was canceled while the move ran.
        linux::after_move("PhotoCraft", result, &stop)
    };
    assert_eq!(next("exit 1"), Err(CANCELLED.into()), "the old install is still there");
    assert_eq!(next(r#"rm "$dir/origin"; exit 1"#), Ok(linux::AfterMove::Repair), "the app is gone");
    assert_eq!(next(r#"echo 0123456789abcdef > "$dir/commit"; exit 1"#), Ok(linux::AfterMove::Repair), "the commit changed");
    let switched_origin = r#"echo other > "$dir/origin"; echo 0123456789abcdef > "$dir/commit""#;
    assert_eq!(next(switched_origin), Ok(linux::AfterMove::Repair), "another build is in place");
    let wrong_image = r#"echo artcraft-oci > "$dir/origin"; echo c885f856ce0c7c74 > "$dir/commit"; echo abcdef0123456789 > "$dir/digest""#;
    assert_eq!(next(wrong_image), Ok(linux::AfterMove::Repair), "the remote installed a different image");

    // A remote another program added in the meantime is used, and isn't taken back.
    for (install, moves) in [(SWITCHES, true), ("exit 1", false)] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("raced"), "").unwrap();
        let (result, _) = try_flatpak_migration(dir.path(), Some("echo Flatpak 1.18.6"), install, &Stop::default());
        assert_eq!(result.is_ok(), moves, "{result:?}");
        assert!(!std::fs::read_to_string(dir.path().join("calls")).unwrap().contains("remote-delete"));
    }

    let running = Stop::default();
    assert_eq!(linux::after_move("PhotoCraft", Ok(false), &running), Ok(linux::AfterMove::Install));
    assert_eq!(linux::after_move("PhotoCraft", Ok(true), &running), Ok(linux::AfterMove::Moved));
}

#[cfg(target_os = "linux")]
#[trial]
fn a_new_flatpak_remote_is_deleted_when_the_second_listing_fails() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fail-list"), "").unwrap();
    let (result, _) = try_flatpak_migration(dir.path(), Some("echo Flatpak 1.18.6"), SWITCHES, &Stop::default());
    assert!(matches!(result, Err(linux::MoveError::Unchanged(_))));
    let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
    assert_eq!(calls.lines().last(), Some("--user remote-delete artcraft-oci"));
    assert!(!dir.path().join("remotes").exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn a_canceled_job_or_a_missing_flatpak_starts_no_move_to_the_repository() {
    let dir = tempfile::tempdir().unwrap();
    let stop = Stop::default();
    stop.cancel();
    assert_eq!(try_flatpak_migration(dir.path(), Some("echo Flatpak 1.18.6"), SWITCHES, &stop), (Err(CANCELLED.into()), 0));
    assert!(!dir.path().join("calls").exists());

    let dir = tempfile::tempdir().unwrap();
    assert_eq!(try_flatpak_migration(dir.path(), None, SWITCHES, &Stop::default()), (Ok(false), 1));
}

#[trial]
fn flatpark_flatpaks_are_externally_managed_and_not_updated_via_bundle() {
    let app = crate::App::by_id("photocraft").unwrap();
    let flatpark_installed = Installed {
        version: version::parse("0.19.0"),
        source: InstallSource::Flatpak,
        location: "ai.storyteller.photocraft".into(),
        package: Some("ai.storyteller.photocraft".into()),
        externally_managed: true,
        origin: Some("flatpark".into()),
        installation: Some("user".into()),
    };
    assert!(flatpark_installed.is_externally_managed());
    assert_eq!(choose_kinds_with(app, Some(&flatpark_installed), None, &[], &[PackageKind::Flatpak], false), Vec::<PackageKind>::new());
    let hint = managed_elsewhere_with(app, &flatpark_installed, false, |_| None);
    assert_eq!(
        hint.as_deref(),
        Some("PhotoCraft was installed from a Flatpak repository. Update it with flatpak update --user ai.storyteller.photocraft")
    );
    // During uninstall, managed_elsewhere returns None so it can be removed
    assert_eq!(managed_elsewhere_with(app, &flatpark_installed, true, |_| None), None);

    // When installed under a former bundle ID, the hint targets that detected ID
    let former_installed = Installed {
        version: version::parse("0.19.0"),
        source: InstallSource::Flatpak,
        location: "ai.storyteller.photocraft-old".into(),
        package: Some("ai.storyteller.photocraft-old".into()),
        externally_managed: true,
        origin: Some("flatpark".into()),
        installation: Some("system".into()),
    };
    let hint_former = managed_elsewhere_with(app, &former_installed, false, |_| None);
    assert_eq!(
        hint_former.as_deref(),
        Some("PhotoCraft was installed from a Flatpak repository. Update it with flatpak update --system ai.storyteller.photocraft-old")
    );

    let bundle_installed = Installed {
        version: version::parse("0.19.0"),
        source: InstallSource::Flatpak,
        location: "ai.storyteller.photocraft".into(),
        package: Some("ai.storyteller.photocraft".into()),
        externally_managed: false,
        origin: Some("photocraft-origin".into()),
        installation: Some("user".into()),
    };
    assert!(!bundle_installed.is_externally_managed());
    assert_eq!(choose_kinds_with(app, Some(&bundle_installed), None, &[], &[PackageKind::Flatpak], false), vec![PackageKind::Flatpak]);
    assert_eq!(managed_elsewhere_with(app, &bundle_installed, false, |_| None), None);
}

/// A copy in a named Flatpak installation is addressed through that installation, not the
/// default system scope.
#[trial]
fn a_named_flatpak_installation_is_addressed_by_name() {
    let app = crate::App::by_id("photocraft").unwrap();
    let installed = Installed {
        version: version::parse("0.19.0"),
        source: InstallSource::Flatpak,
        location: "ai.storyteller.photocraft".into(),
        package: Some("ai.storyteller.photocraft".into()),
        externally_managed: true,
        origin: Some("flatpark".into()),
        installation: Some("work".into()),
    };
    assert_eq!(
        managed_elsewhere_with(app, &installed, false, |_| None).as_deref(),
        Some("PhotoCraft was installed from a Flatpak repository. Update it with flatpak update --installation=work ai.storyteller.photocraft")
    );
}

/// A Flatpak the user installed from a repository is never replaced by the launcher's bundle:
/// the refusal names the repository's own update command, and nothing is downloaded.
#[cfg(target_os = "linux")]
#[trial]
fn a_repository_flatpak_is_not_replaced_by_a_bundle_install() {
    let app = crate::App::by_id("photocraft").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let mut phases = Vec::new();
    let mut phase = |p: JobPhase| phases.push(p);
    let mut job = Job {
        http: &http,
        paths: &paths,
        stop: &Stop::default(),
        phase: &mut phase,
        install_locations: &InstallLocations::default(),
        replace: false,
    };
    let release = Release { version: version::parse("0.20.0"), tag: "v0.20.0".into(), ..Release::default() };
    let asset = Asset { name: "photocraft-0.20.0-linux-x86_64.flatpak".into(), ..Asset::default() };
    let installed = Installed {
        version: version::parse("0.19.0"),
        source: InstallSource::Flatpak,
        location: app.bundle_id(),
        package: Some(app.bundle_id()),
        externally_managed: true,
        origin: Some("flatpark".into()),
        installation: Some("work".into()),
    };
    let error = install(app, &release, &asset, PackageKind::Flatpak, Some(&installed), None, &mut job).unwrap_err();
    assert_eq!(
        error,
        "PhotoCraft was installed from a Flatpak repository. Update it with flatpak update --installation=work ai.storyteller.photocraft"
    );
    assert!(phases.is_empty(), "the bundle installer started for a Flatpak the user manages");
    assert!(!paths.cache.exists(), "the refusal must come before anything is downloaded");
}

/// `update_flatpak_app` drives the user's own copy: the scope flag for the installation it sits
/// in, a successful update, and Flatpak's error text with its `error: ` prefix removed. On the
/// host it runs `flatpak` itself, also when it inherited another program's `FLATPAK_ID`. A
/// stand-in `flatpak` on PATH reports what it was asked to run; the test runs in child
/// processes so that PATH stays private to it (as `updater`'s pretend-version test does).
#[cfg(target_os = "linux")]
#[trial]
fn a_flatpak_from_a_repository_is_updated_through_its_own_installation() {
    const NAME: &str = "install::tests::a_flatpak_from_a_repository_is_updated_through_its_own_installation";
    const DIR: &str = "CRAFT_UPDATE_FAKE_FLATPAK_DIR";
    const CASE: &str = "CRAFT_UPDATE_FAKE_FLATPAK_CASE";
    if std::env::var_os(DIR).is_none() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = r#"#!/bin/sh
echo "$(basename "$0") $*" >> "$CRAFT_UPDATE_FAKE_FLATPAK_CALLS"
case "$*" in
*denied.app*) echo "error: Permission denied" >&2; exit 1 ;;
*diskfull.app*) echo "Error: Disk full" >&2; exit 1 ;;
*silent.app*) exit 1 ;;
esac
exit 0
"#;
        for program in ["flatpak", "flatpak-spawn"] {
            let path = dir.path().join(program);
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap_or_default());
        for case in ["host", "inherited", "sandbox"] {
            let calls = dir.path().join(format!("calls-{case}"));
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args(["--exact", NAME, "--nocapture"])
                .env(DIR, dir.path())
                .env(CASE, case)
                .env("CRAFT_UPDATE_FAKE_FLATPAK_CALLS", &calls)
                .env("PATH", &path)
                // The stand-in `flatpak` is a file that exists, as `/.flatpak-info` is in a sandbox.
                .env(process::TEST_FLATPAK_INFO, dir.path().join(if case == "sandbox" { "flatpak" } else { "missing" }))
                .env_remove("FLATPAK_ID");
            if case == "inherited" {
                cmd.env("FLATPAK_ID", "org.example.Terminal");
            }
            let status = cmd.status().unwrap();
            assert!(status.success(), "the {case} run failed");
            assert!(calls.exists(), "the {case} run called no Flatpak");
        }
        return;
    }
    let calls = std::env::var_os("CRAFT_UPDATE_FAKE_FLATPAK_CALLS").map(PathBuf::from).unwrap();
    let sandbox = std::env::var_os(CASE).is_some_and(|case| case == "sandbox");
    let app = crate::App::by_id("photocraft").unwrap();
    let stop = Stop::default();
    let mut phase = |_| ();
    let id = app.bundle_id();
    assert_eq!(linux::update_flatpak_app(app, &id, None, &stop, &mut phase), Ok(()));
    assert_eq!(
        linux::update_flatpak_app(app, "denied.app", Some("user"), &stop, &mut phase),
        Err("Flatpak couldn't update PhotoCraft: Permission denied".to_string())
    );
    assert_eq!(
        linux::update_flatpak_app(app, "diskfull.app", Some("work"), &stop, &mut phase),
        Err("Flatpak couldn't update PhotoCraft: Disk full".to_string())
    );
    assert_eq!(
        linux::update_flatpak_app(app, "silent.app", Some("system"), &stop, &mut phase),
        Err("Flatpak couldn't update PhotoCraft".to_string())
    );
    let prefix = if sandbox { "flatpak-spawn --host --watch-bus flatpak" } else { "flatpak" };
    let expected: Vec<String> = vec![
        format!("{prefix} update --system -y --noninteractive {id}"),
        format!("{prefix} update --user -y --noninteractive denied.app"),
        format!("{prefix} update --installation=work -y --noninteractive diskfull.app"),
        format!("{prefix} update --system -y --noninteractive silent.app"),
    ];
    let calls = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(calls.lines().map(str::to_string).collect::<Vec<_>>(), expected);
}

#[cfg(target_os = "linux")]
#[trial]
fn update_flatpak_app_respects_cancellation() {
    let app = crate::App::by_id("photocraft").unwrap();
    let stop = Stop::default();
    stop.cancel();
    let mut phase = |_| ();
    assert_eq!(linux::update_flatpak_app(app, "ai.storyteller.photocraft", Some("user"), &stop, &mut phase), Err(CANCELLED.into()));
}

#[cfg(target_os = "linux")]
#[trial]
fn pause_lets_a_running_flatpak_command_finish_and_only_cancel_ends_it() {
    let stop = Stop::default();
    stop.pause();
    assert_eq!(kill_on_cancel(&stop)(), Ok(()));
    let app = crate::App::by_id("photocraft").unwrap();
    let mut phase = |_| ();
    // A paused job starts no further command.
    assert_eq!(linux::update_flatpak_app(app, "ai.storyteller.photocraft", Some("user"), &stop, &mut phase), Err(crate::protocol::PAUSED.into()));
    stop.cancel();
    assert_eq!(kill_on_cancel(&stop)(), Err(CANCELLED.into()));
}

/// An asset whose file name, link tag or link file name isn't the release's is refused before
/// the download, and so is one in another app's releases or with a foreign `SHA256SUMS.txt`.
#[trial]
fn install_rejects_an_artifact_whose_version_is_not_the_advertised_one() {
    // The release advertises 99.0.0, but the selected artifact is an older official build
    // (filename and URL tag say 0.4.0). The guard must refuse before any download.
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let phase = &mut |_| ();
    let locations = InstallLocations::default();
    let app = App::by_id("photocraft").unwrap();
    let release = Release { version: version::parse("99.0.0"), tag: "v99.0.0".into(), ..Release::default() };
    let asset = Asset {
        name: "photocraft-0.4.0-linux-x86_64.AppImage".into(),
        url: "https://github.com/storytold/photocraft/releases/download/v0.4.0/photocraft-0.4.0-linux-x86_64.AppImage".into(),
        ..Asset::default()
    };
    let stop = Stop::default();
    let mut job = Job { http: &http, paths: &paths, stop: &stop, phase, install_locations: &locations, replace: false };
    let result = install_at(app, &release, &asset, PackageKind::AppImage, None, None, &mut job, None);
    assert!(result.is_err(), "mismatched artifact version must be rejected");
    assert!(result.unwrap_err().contains("does not match the advertised version"));

    // A matching artifact passes the guard (it fails later for unrelated reasons, not the bind).
    let good = Asset {
        name: "photocraft-99.0.0-linux-x86_64.AppImage".into(),
        url: "https://github.com/storytold/photocraft/releases/download/v99.0.0/photocraft-99.0.0-linux-x86_64.AppImage".into(),
        ..Asset::default()
    };
    assert!(bind_artifact_version(app, &release, &good).is_ok());

    // URL filename mismatch is rejected (CWE-494).
    let bad_url_name = Asset {
        name: "photocraft-99.0.0-linux-x86_64.AppImage".into(),
        url: "https://github.com/storytold/photocraft/releases/download/v99.0.0/other.AppImage".into(),
        ..Asset::default()
    };
    assert!(bind_artifact_version(app, &release, &bad_url_name).is_err());

    // URL tag mismatch is rejected.
    let bad_tag = Asset {
        name: "photocraft-99.0.0-linux-x86_64.AppImage".into(),
        url: "https://github.com/storytold/photocraft/releases/download/unparsed_tag/photocraft-99.0.0-linux-x86_64.AppImage".into(),
        ..Asset::default()
    };
    assert!(bind_artifact_version(app, &release, &bad_tag).is_err());

    // storytold/craft-launcher#764: another app's release with the right tag and name passes
    // the bind (it reads only the path after `/releases/download/`), but the check before the
    // download refuses it.
    let other_repo = Asset {
        name: "photocraft-99.0.0-linux-x86_64.AppImage".into(),
        url: "https://github.com/storytold/vectorcraft/releases/download/v99.0.0/photocraft-99.0.0-linux-x86_64.AppImage".into(),
        ..Asset::default()
    };
    assert!(bind_artifact_version(app, &release, &other_repo).is_ok());
    let err = install_at(app, &release, &other_repo, PackageKind::AppImage, None, None, &mut job, None).unwrap_err();
    assert!(err.contains("isn't the one its release publishes"), "{err}");
    assert!(check_download_link(app, &release, &good).is_ok());

    // The checksums the download is verified against must come from the release too.
    let mut foreign_sums = release.clone();
    foreign_sums.assets.push(Asset {
        name: "SHA256SUMS.txt".into(),
        url: "https://github.com/storytold/vectorcraft/releases/download/v99.0.0/SHA256SUMS.txt".into(),
        ..Asset::default()
    });
    assert!(check_download_link(app, &foreign_sums, &good).is_err());

    // A release the feed reads from a renamed repository records it, and its links are
    // checked against that one; the same links are refused for a release that doesn't.
    let renamed =
        release::release_from_sums("storytold/photocraft-next", "v0.5.0", &[("a".repeat(64), "photocraft-0.5.0-linux-x86_64.AppImage".into())]);
    assert!(check_download_link(app, &renamed, &renamed.assets[0]).is_ok());
    let unrecorded = Release { repo: String::new(), ..renamed.clone() };
    assert!(check_download_link(app, &unrecorded, &unrecorded.assets[0]).is_err());

    // A `+` written plainly, as an older launcher's feed and saved releases have it, passes.
    let plus = release::release_from_sums(app.repo, "v1.0.0+b.1", &[("a".repeat(64), "photocraft-1.0.0+b.1-linux-x86_64.AppImage".into())]);
    let mut plain = plus.clone();
    for a in &mut plain.assets {
        a.url = a.url.replace("%2B", "+");
    }
    assert!(check_download_link(app, &plain, &plain.assets[0]).is_ok());
}

#[cfg(unix)]
#[trial]
fn an_oversized_pax_record_is_refused_before_tar_buffers_it() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    // A PAX header claiming 1 MiB + 1 byte of records, compressed to almost nothing.
    let mut header = tar::Header::new_ustar();
    header.set_entry_type(tar::EntryType::XHeader);
    header.set_size((1 << 20) + 1);
    header.set_path("pax").unwrap();
    header.set_cksum();
    let file = dir.path().join("pax.tar.gz");
    let mut gz = flate2::write::GzEncoder::new(std::fs::File::create(&file).unwrap(), flate2::Compression::best());
    gz.write_all(header.as_bytes()).unwrap();
    gz.write_all(&vec![b'a'; (1 << 20) + 512]).unwrap();
    gz.finish().unwrap();
    let err = tree::unpack(App::by_id("wordcraft").unwrap(), &checked(file), &dir.path().join("staging")).unwrap_err();
    assert!(err.contains("oversized metadata"), "{err}");
}

/// A release whose tag has a `+` (semver build metadata) has `%2B` in its links. Both checks
/// before the download accept them, so `install_at` gets as far as the download, which the
/// cancelled job ends before anything is fetched. A link with another escape is still refused.
#[trial]
fn install_accepts_a_plus_release_up_to_the_download() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let phase = &mut |_| ();
    let locations = InstallLocations::default();
    let app = App::by_id("photocraft").unwrap();
    let name = "photocraft-1.0.0+build.1-linux-x86_64.AppImage";
    let release = release::release_from_sums(app.repo, "v1.0.0+build.1", &[("a".repeat(64), name.to_string())]);
    let asset = release.assets[0].clone();
    assert!(asset.url.ends_with("/download/v1.0.0%2Bbuild.1/photocraft-1.0.0%2Bbuild.1-linux-x86_64.AppImage"), "{}", asset.url);
    assert_eq!(bind_artifact_version(app, &release, &asset), Ok(()));

    let stop = Stop::default();
    stop.cancel();
    let mut job = Job { http: &http, paths: &paths, stop: &stop, phase, install_locations: &locations, replace: false };
    let result = install_at(app, &release, &asset, PackageKind::AppImage, None, None, &mut job, None);
    assert_eq!(result.unwrap_err(), crate::protocol::CANCELLED);

    let other_escape = Asset { url: asset.url.replace("%2B", "%2b"), ..asset };
    assert!(bind_artifact_version(app, &release, &other_escape).is_err());
}

/// A download that fails its checksum (twice, as a resumed file gets one fresh try) replaces
/// nothing: the installed copy keeps its bytes, the install never starts, the record isn't
/// committed, and the bad file isn't kept for the next try.
#[trial]
fn a_download_that_fails_its_checksum_replaces_nothing() {
    use crate::http::tests::{Reply, body, serve};
    let app = App::by_id("photocraft").unwrap();
    let (body, sha) = body();
    let (url, requests) = serve(body.clone(), vec![Reply::Corrupt, Reply::Corrupt]);
    let name = "photocraft-0.5.0-linux-x86_64.AppImage";
    let asset = Asset { name: name.into(), size: body.len() as u64, url, sha256: Some(sha) };
    let release = Release { version: version::parse("0.5.0"), tag: "v0.5.0".into(), assets: vec![asset.clone()], ..Release::default() };
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let old = dir.path().join("Apps").join("PhotoCraft.AppImage");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"the installed 0.4.0").unwrap();
    let installed = Installed {
        externally_managed: false,
        origin: None,
        installation: None,
        version: version::parse("0.4.0"),
        source: InstallSource::Launcher,
        location: old.display().to_string(),
        package: None,
    };
    let previous = record("0.4.0", PackageKind::AppImage, old.clone(), vec![], false);
    let mut phases = Vec::new();
    let mut phase = |p: JobPhase| phases.push(p);
    let locations = InstallLocations::default();
    let stop = Stop::default();
    let mut job = Job { http: &http, paths: &paths, stop: &stop, phase: &mut phase, install_locations: &locations, replace: false };
    let mut committed = false;
    let mut commit = |_: &Record| {
        committed = true;
        Ok(())
    };
    let result = install_at(app, &release, &asset, PackageKind::AppImage, Some(&installed), Some(&previous), &mut job, Some(&mut commit));
    assert!(result.as_ref().is_err_and(|e| e.contains("checksum")), "{result:?}");
    assert_eq!(std::fs::read(&old).unwrap(), b"the installed 0.4.0");
    assert!(!phases.contains(&JobPhase::Installing), "{phases:?}");
    assert!(!committed);
    assert!(!download_path(&paths, &asset).exists());
    assert_eq!(requests.lock().unwrap().len(), 2);
}

/// A running installed copy isn't replaced; the stop is cancelled in case the check stops
/// working. Windows finds a process by its file name, so the running test binary stands in for
/// the copy. Elsewhere `pgrep -f` matches the command line, so a probe runs with the copy's path.
#[trial]
fn install_refuses_while_the_installed_copy_is_running() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let http = Http::new(crate::TEST_AGENT).unwrap();
    let phase = &mut |_| ();
    let locations = InstallLocations::default();
    let app = App::by_id("photocraft").unwrap();
    let name = "photocraft-0.5.0-linux-x86_64.AppImage";
    let release = release::release_from_sums(app.repo, "v0.5.0", &[("a".repeat(64), name.to_string())]);
    #[cfg(windows)]
    let location = std::env::current_exe().unwrap().display().to_string();
    #[cfg(unix)]
    let location = dir.path().join("PhotoCraft.AppImage").display().to_string();
    #[cfg(unix)]
    let _probe = crate::process::tests::RunningProbe::start(&location);
    let installed = Installed {
        externally_managed: false,
        origin: None,
        installation: None,
        version: version::parse("0.4.0"),
        source: InstallSource::Launcher,
        location,
        package: None,
    };
    let stop = Stop::default();
    stop.cancel();
    let mut job = Job { http: &http, paths: &paths, stop: &stop, phase, install_locations: &locations, replace: false };
    let result = install_at(app, &release, &release.assets[0], PackageKind::AppImage, Some(&installed), None, &mut job, None);
    // On a busy computer the check can run past its time limit, which refuses the install too.
    let refused = |e: &String| e.contains("PhotoCraft is running. Quit it") || (e.contains("couldn't check") && e.contains("didn't finish within"));
    assert!(result.as_ref().is_err_and(refused), "{result:?}");
}

#[trial]
fn a_1603_from_a_damaged_saved_copy_of_the_installed_version_is_recognised_in_its_log() {
    // The two ways #3810's logs show the old version's saved package to be damaged, and a 1603
    // with another cause.
    let damaged_pool = "MSI (s) (1C:2C) [19:02:11:410]: Original package ==> C:\\WINDOWS\\Installer\\cf60a6.msi\n\
        MSI (s) (1C:2C) [19:02:11:412]: Database string pool is corrupted.\n\
        MSI (s) (1C:2C) [19:02:11:412]: Database string pool is corrupted.\n\
        Fatal error during installation.\n\
        Action ended 19:02:11: RemoveExistingProducts. Return value 3.\n\
        MSI (s) (1C:2C) [19:02:12:002]: Windows Installer installed the product. Installation success or error status: 1603.\n";
    let unremovable = "MSI (s) (1C:2C) [18:57:03:100]: Product: SolidCraft -- Error 1714. The older version of SolidCraft cannot be \
        removed.  Contact your technical support group.  System Error 1620.\n\
        Action ended 18:57:03: RemoveExistingProducts. Return value 3.\n\
        MSI (s) (1C:2C) [18:57:04:000]: Windows Installer installed the product. Installation success or error status: 1603.\n";
    let other = "MSI (s) (1C:2C) [10:00:00:000]: Product: PdfCraft -- Error 1722. A program run as part of the setup did not finish.\n\
        Action ended 10:00:00: RemoveExistingProducts. Return value 1.\n\
        Action ended 10:00:01: InstallFinalize. Return value 3.\n\
        MSI (s) (1C:2C) [10:00:02:000]: Windows Installer installed the product. Installation success or error status: 1603.\n";
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: Vec<u8>| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let utf16 = |text: &str| [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    assert!(installed_package_damaged(&write("pool.log", damaged_pool.into())));
    assert!(installed_package_damaged(&write("pool-utf16.log", utf16(damaged_pool))), "a UTF-16 log reads the same");
    assert!(installed_package_damaged(&write("1714.log", unremovable.into())));
    assert!(!installed_package_damaged(&write("other.log", other.into())), "another 1603 keeps the plain error");
    assert!(!installed_package_damaged(&write("other-utf16.log", utf16(other))));
    assert!(!installed_package_damaged(&dir.path().join("missing.log")));
}

#[trial]
fn a_busy_detach_retries_and_stops_as_soon_as_it_succeeds() {
    for reason in ["hdiutil: detach failed - Resource busy", "hdiutil: detach failed - Resource temporarily unavailable"] {
        let mut attempts = 0;
        let mut waits = Vec::new();
        let result = retry_busy_detach(
            || {
                attempts += 1;
                if attempts == 1 { Err(reason.to_string()) } else { Ok(()) }
            },
            |delay| waits.push(delay),
        );
        assert_eq!(result, Ok(()), "{reason}");
        assert_eq!(attempts, 2, "the successful second detach must be the last");
        assert_eq!(waits.len(), 1);
        assert!(!waits[0].is_zero());
    }
}

#[trial]
fn a_detach_that_stays_busy_returns_its_last_error_after_bounded_retries() {
    let mut attempts = 0;
    let mut waits = Vec::new();
    let result = retry_busy_detach(
        || {
            attempts += 1;
            assert!(attempts <= 5, "a busy helper must not be retried indefinitely");
            Err(format!("Resource busy, attempt {attempts}"))
        },
        |delay| waits.push(delay),
    );
    assert!((2..=5).contains(&attempts));
    assert_eq!(waits.len(), attempts - 1);
    assert!(waits.iter().all(|delay| !delay.is_zero()));
    assert!(waits.iter().sum::<std::time::Duration>() <= std::time::Duration::from_secs(8));
    assert_eq!(result, Err(format!("Resource busy, attempt {attempts}")));
}

#[trial]
fn a_slow_busy_detach_spends_the_retry_window_without_another_attempt() {
    let attempts = std::cell::Cell::new(0);
    let elapsed = std::cell::Cell::new(std::time::Duration::ZERO);
    let reason = "hdiutil: detach failed - Resource busy";
    let result = retry_busy_detach_with_elapsed(
        || {
            attempts.set(attempts.get() + 1);
            elapsed.set(std::time::Duration::from_secs(9));
            Err(reason.to_string())
        },
        |_| panic!("a slow detach has already spent the retry window"),
        || elapsed.get(),
    );
    assert_eq!(result, Err(reason.to_string()));
    assert_eq!(attempts.get(), 1, "operation time counts against retries, not just sleep time");
}

#[trial]
fn a_detach_success_or_nonbusy_failure_never_waits_or_retries() {
    for answer in [Ok(()), Err("Permission denied".to_string()), Err("hdiutil didn't finish within 60 seconds".to_string())] {
        let mut attempts = 0;
        let result = retry_busy_detach(
            || {
                attempts += 1;
                answer.clone()
            },
            |_| panic!("success and nonbusy failure must not wait"),
        );
        assert_eq!(result, answer);
        assert_eq!(attempts, 1);
    }
}

/// Whether hdiutil's `stderr` says the disk-image helper turned the request away because it
/// was busy.
fn busy(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).contains("Resource temporarily unavailable")
}

#[trial]
fn hdiutil_busy_replies_are_recognized() {
    assert!(busy(b"hdiutil: attach failed - Resource temporarily unavailable\n"));
    assert!(!busy(b"hdiutil: attach failed - image not recognized\n"));
    assert!(!busy(b""));
}

/// How many times [`ask_until_not_busy`] asks before it gives up on a helper that stays busy.
const BUSY_ASKS: usize = 240;

/// Calls `ask` until `is_busy` says its answer is not a busy reply, and calls `pause` after each
/// busy reply. After [`BUSY_ASKS`] busy replies it returns the last one as the error.
fn ask_until_not_busy<T>(mut ask: impl FnMut() -> T, is_busy: impl Fn(&T) -> bool, mut pause: impl FnMut()) -> Result<T, T> {
    let mut answer = ask();
    for _ in 1..BUSY_ASKS {
        if !is_busy(&answer) {
            return Ok(answer);
        }
        pause();
        answer = ask();
    }
    if is_busy(&answer) { Err(answer) } else { Ok(answer) }
}

#[trial]
fn a_helper_that_stays_busy_is_asked_a_fixed_number_of_times() {
    let mut asks = 0;
    let mut pauses = 0;
    let answer = ask_until_not_busy(
        || {
            asks += 1;
            asks
        },
        |_| true,
        || pauses += 1,
    );
    assert_eq!(answer, Err(BUSY_ASKS), "the last busy reply is the error");
    assert_eq!(asks, BUSY_ASKS);
    assert_eq!(pauses, BUSY_ASKS - 1, "every busy reply but the last is followed by a pause");
}

#[trial]
fn the_first_answer_that_is_not_busy_ends_the_asks() {
    let mut asks = 0;
    let mut pauses = 0;
    let answer = ask_until_not_busy(
        || {
            asks += 1;
            asks
        },
        |&n| n < 3,
        || pauses += 1,
    );
    assert_eq!(answer, Ok(3));
    assert_eq!(pauses, 2);
}

#[cfg(target_os = "macos")]
pub(crate) mod macos_checks {
    use craft_ui::testing::trial;

    use super::macos::{CheckTurn, Expect, Signature, TEAM_ID, signed_by};
    use super::*;
    use crate::process::HelperFailure;

    fn photocraft() -> &'static App {
        crate::SUITE.iter().find(|a| a.id == "photocraft").unwrap()
    }

    /// A minimal `PhotoCraft.app` at `dir`, reporting `version`.
    fn bundle(dir: &Path, version: &str) -> PathBuf {
        let app = dir.join("PhotoCraft.app");
        let contents = app.join("Contents");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        std::fs::write(
            contents.join("Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                 <key>CFBundleIdentifier</key><string>ai.storyteller.photocraft</string>\
                 <key>CFBundleExecutable</key><string>PhotoCraft</string>\
                 <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"
            ),
        )
        .unwrap();
        std::fs::write(contents.join("MacOS/PhotoCraft"), version).unwrap();
        app
    }

    /// Runs `hdiutil` with `args` (the caller holds its [`macos::disk_image_turn`]). The disk-image
    /// helper can turn a request away with EAGAIN ("Resource temporarily unavailable") while it
    /// is busy elsewhere, as on shared CI runners; that reply alone is asked again, after a
    /// [`BUSY_PAUSE`], until the helper gives another answer. A helper that is still busy after
    /// [`BUSY_ASKS`] asks, about a minute of pauses, fails the test.
    fn hdiutil(args: &[&std::ffi::OsStr]) -> std::process::Output {
        // Only stops a test that a busy helper holds up. The asks stop with it, on this thread,
        // before the caller's turn and folders are released.
        ask_until_not_busy(
            || std::process::Command::new("hdiutil").args(args).output().unwrap(),
            |output| !output.status.success() && busy(&output.stderr),
            || std::thread::sleep(BUSY_PAUSE),
        )
        .unwrap_or_else(|output| panic!("the disk-image helper stayed busy for {BUSY_ASKS} asks: {}", String::from_utf8_lossy(&output.stderr).trim()))
    }

    /// The pause after each busy reply in [`hdiutil`]: with [`BUSY_ASKS`] asks, about a minute.
    const BUSY_PAUSE: std::time::Duration = std::time::Duration::from_millis(250);

    /// A release-style disk image holding a `PhotoCraft.app` that reports `version`. The tests,
    /// in this process and in others, ask the disk-image helper one at a time; while a program
    /// that is not one of these tests keeps it busy, [`hdiutil`] asks again.
    fn dmg(dir: &Path, version: &str) -> PathBuf {
        let src = dir.join(format!("src-{version}"));
        bundle(&src, version);
        let dmg = dir.join(format!("photocraft-{version}-macos-universal.dmg"));
        let _one_at_a_time = macos::disk_image_turn();
        let output = hdiutil(&[
            "create".as_ref(),
            "-quiet".as_ref(),
            "-format".as_ref(),
            "UDZO".as_ref(),
            "-volname".as_ref(),
            "PhotoCraft".as_ref(),
            "-srcfolder".as_ref(),
            src.as_os_str(),
            dmg.as_os_str(),
        ]);
        assert!(output.status.success(), "hdiutil create failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        dmg
    }

    #[trial]
    fn only_the_teams_signature_passes() {
        let dir = tempfile::tempdir().unwrap();
        let app = bundle(dir.path(), "0.6.0");
        assert!(!signed_by(&app, TEAM_ID), "an unsigned bundle passed");

        // A valid signature, but not from the team.
        let ok = std::process::Command::new("codesign").args(["--force", "--sign", "-"]).arg(&app).status().unwrap().success();
        assert!(ok, "codesign failed");
        assert!(!signed_by(&app, TEAM_ID), "an ad-hoc signature passed");

        // A team id can't smuggle anything into the requirement.
        assert!(!signed_by(&app, "X\" or anchor apple generic or \"Y"));
        assert!(!signed_by(&app, ""));
    }

    /// [`macos::install_dmg`] for a job nobody cancels.
    fn install_dmg(
        app: &App,
        dmg: &Checked,
        existing: Option<&Installed>,
        destination: Option<&Path>,
        replace: bool,
        paths: &Paths,
        expect: &Expect<'_>,
    ) -> Result<PathBuf, String> {
        let stop = Stop::default();
        macos::install_dmg(app, dmg, existing, destination, replace, paths, expect, CheckTurn { stop: &stop, phase: &mut |_| {} })
    }

    /// [`macos::signature`] for a job nobody cancels.
    fn signature(bundle: &Path, team: &str, run: impl FnOnce(&str, &[&str], std::time::Duration) -> Result<String, HelperFailure>) -> Signature {
        let stop = Stop::default();
        macos::signature(bundle, team, run, CheckTurn { stop: &stop, phase: &mut |_| {} })
    }

    /// [`macos::place_checked`] for a job nobody cancels.
    fn place_checked(
        app: &App,
        staged: &Path,
        dest: &Path,
        expect: &Expect<'_>,
        run: impl FnOnce(&str, &[&str], std::time::Duration) -> Result<String, HelperFailure>,
        running: impl FnOnce(&Path) -> Result<bool, String>,
    ) -> Result<PathBuf, String> {
        let stop = Stop::default();
        macos::place_checked(app, staged, dest, expect, run, running, CheckTurn { stop: &stop, phase: &mut |_| {} })
    }

    /// `codesign`'s own exit codes for the two kinds of refusal, which [`signature`] reads as
    /// answers and not as a check that couldn't finish.
    #[trial]
    fn real_refusals_are_answers_from_codesign() {
        let dir = tempfile::tempdir().unwrap();
        let app = bundle(dir.path(), "0.6.0");
        let unsigned = signature(&app, TEAM_ID, crate::process::run_detailed);
        assert!(matches!(&unsigned, Signature::Failed(reason) if reason.contains("not signed")), "an unsigned bundle: {unsigned:?}");
        let ok = std::process::Command::new("codesign").args(["--force", "--sign", "-"]).arg(&app).status().unwrap().success();
        assert!(ok, "codesign failed");
        assert_eq!(signature(&app, TEAM_ID, crate::process::run_detailed), Signature::Wrong, "an ad-hoc signature");
    }

    fn found_at(bundle: &Path) -> Installed {
        Installed {
            version: None,
            source: InstallSource::MacApp,
            location: bundle.display().to_string(),
            package: None,
            externally_managed: false,
            origin: None,
            installation: None,
        }
    }

    /// Runs `behind` while a signature check of another app holds the turn, and frees the turn
    /// when `behind` has returned, or when `release` is called.
    fn behind_a_running_check<R>(behind: impl FnOnce(&dyn Fn()) -> R) -> R {
        let (started, has_started) = std::sync::mpsc::channel();
        let (released, wait_for_release) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                signature(Path::new("/private/owned/Other.app"), TEAM_ID, |_, _, _| {
                    started.send(()).unwrap();
                    let _ = wait_for_release.recv();
                    Ok(String::new())
                })
            });
            has_started.recv().unwrap();
            let release = move || {
                let _ = released.send(());
            };
            let result = behind(&release);
            release();
            result
        })
    }

    #[trial]
    fn a_job_canceled_while_it_waits_for_the_signature_check_stops_there() {
        let refused = behind_a_running_check(|_| {
            let bundle = Path::new("/private/owned/PhotoCraft.app");
            let expect = Expect { team: Some(TEAM_ID), version: None, quit_first: false };
            let stop = Stop::default();
            let mut cancel_when_waiting = |p| {
                if p == JobPhase::Waiting {
                    stop.cancel();
                }
            };
            let wait = CheckTurn { stop: &stop, phase: &mut cancel_when_waiting };
            macos::check(bundle, &found_at(bundle), &expect, |_, _, _| Err(HelperFailure::Unfinished("codesign ran".into())), wait)
        });
        assert_eq!(refused, Err(CANCELLED.into()));
    }

    /// A copy waiting to replace the installed 0.5.0, and the installed copy.
    fn staged_and_installed(dir: &Path) -> (PathBuf, PathBuf) {
        (bundle(&dir.join("staged"), "0.6.0"), bundle(&dir.join("Applications"), "0.5.0"))
    }

    fn version_at(app: &Path) -> String {
        std::fs::read_to_string(app.join("Contents/MacOS/PhotoCraft")).unwrap()
    }

    /// The stand-in for `codesign` opens the app, so the app is running only once the check
    /// has started.
    #[trial]
    fn an_app_opened_during_the_signature_check_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (staged, installed) = staged_and_installed(dir.path());
        let expect = Expect { team: Some(TEAM_ID), version: None, quit_first: true };
        let opened = std::cell::Cell::new(false);
        let run = |_: &str, _: &[&str], _: std::time::Duration| {
            opened.set(true);
            Ok(String::new())
        };
        let result = place_checked(photocraft(), &staged, &installed, &expect, run, |_| Ok(opened.get()));
        assert_eq!(result, Err("PhotoCraft is running. Quit it, then try again.".into()));
        assert_eq!(version_at(&installed), "0.5.0");
    }

    /// Detaches the image at a mount point when dropped, so a failing test leaves none attached.
    struct Attached(PathBuf);

    impl Drop for Attached {
        fn drop(&mut self) {
            if self.0.exists() {
                let _ = std::process::Command::new("hdiutil").args(["detach", "-force", "-quiet"]).arg(&self.0).status();
            }
        }
    }

    /// Attaches `image` at `mount` as an install does, until dropped.
    fn attach(image: &Path, mount: PathBuf) -> Attached {
        std::fs::create_dir_all(&mount).unwrap();
        // One request at a time, as in `dmg`. A detach elsewhere can still keep the disk-image
        // helper busy, and it turns the attach away; the test's `hdiutil` helper then asks again.
        let output = {
            let _one_at_a_time = macos::disk_image_turn();
            hdiutil(&[
                "attach".as_ref(),
                "-nobrowse".as_ref(),
                "-readonly".as_ref(),
                "-noautoopen".as_ref(),
                "-noverify".as_ref(),
                "-mountpoint".as_ref(),
                mount.as_os_str(),
                image.as_os_str(),
            ])
        };
        let attached = Attached(mount);
        assert!(output.status.success(), "hdiutil attach failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        attached
    }

    /// The names in `cache` of the mount points and the disk image copies of installs.
    fn left_in(cache: &Path) -> Vec<String> {
        let names = std::fs::read_dir(cache).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
        names.filter(|n| n.starts_with("mount-") || n.starts_with("image-")).collect()
    }

    /// The download is attached elsewhere, and `hdiutil` refuses to attach the same file twice, so
    /// the install succeeds only from a copy.
    #[trial]
    fn a_disk_image_is_opened_from_a_checked_copy() {
        let dir = tempfile::tempdir().unwrap();
        let current = bundle(&dir.path().join("Applications"), "0.5.0");
        let paths = Paths::under(dir.path());
        let image = checked(dmg(dir.path(), "0.6.0"));
        let _attached = attach(&image.file, dir.path().join("elsewhere"));
        let expect = Expect { team: None, version: None, quit_first: false };
        let install = |image: &Checked| install_dmg(photocraft(), image, Some(&found_at(&current)), None, false, &paths, &expect);

        let other = Checked { sha256: "0".repeat(64), ..image.clone() };
        assert_eq!(install(&other), Err(CHANGED_ERROR.into()));
        assert_eq!(version_at(&current), "0.5.0");
        assert_eq!(left_in(&paths.cache), [""; 0]);

        assert_eq!(install(&image), Ok(current.clone()));
        assert_eq!(version_at(&current), "0.6.0");
        assert_eq!(left_in(&paths.cache), [""; 0]);
    }

    #[trial]
    fn a_disk_image_copy_that_may_still_be_attached_stays_for_a_later_install() {
        let dir = tempfile::tempdir().unwrap();
        let failed = |detached: Result<(), String>| {
            let copy = tempfile::NamedTempFile::new_in(dir.path()).unwrap().into_temp_path();
            let path = copy.to_path_buf();
            (macos::not_attached("no mountable file systems", copy, |_| detached.clone()), path.exists())
        };
        assert_eq!(failed(Ok(())), ("couldn't open the disk image: no mountable file systems".into(), false));
        let (reason, kept) = failed(Err("Resource busy".into()));
        assert_eq!(reason, "couldn't open the disk image: no mountable file systems; the disk image may still be attached (Resource busy)");
        assert!(kept);
    }

    #[trial]
    fn only_disk_image_copies_of_installs_that_ended_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let (ended, running, ours) = (4_000_001, 4_000_002, std::process::id());
        let file = |name: String| {
            let path = dir.path().join(name);
            std::fs::write(&path, "image").unwrap();
            path
        };
        let left = file(format!("image-photocraft-{ended}-Ab12Cd.dmg"));
        let kept = [
            file(format!("image-photocraft-{running}-Ab12Cd.dmg")),
            file(format!("image-photocraft-{ours}-Ab12Cd.dmg")),
            file(format!("image-vectorcraft-{ended}-Ab12Cd.dmg")),
            file(format!("image-photocraft-{ended}-Ab12Cd")),
            file(format!("image-photocraft-{ended}-holiday.dmg")),
        ];
        let attached = file(format!("image-photocraft-{ended}-Zz99Zz.dmg"));
        let asked = std::cell::RefCell::new(Vec::new());
        macos::clear_images(
            photocraft(),
            dir.path(),
            // This process counts as ended too; its copy stays all the same.
            |pid| pid != running,
            |image| {
                assert!(image.exists(), "a copy is detached before it is removed");
                asked.borrow_mut().push(image.to_path_buf());
                if image == attached { Err("Permission denied".into()) } else { Ok(()) }
            },
        );
        let mut asked = asked.into_inner();
        asked.sort();
        assert_eq!(asked, [left.clone(), attached.clone()]);
        assert!(!left.exists());
        for path in kept.iter().chain([&attached]) {
            assert!(path.exists(), "{} was removed", path.display());
        }
    }

    #[trial]
    fn an_install_that_ended_partway_does_not_block_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("Applications");
        let current = bundle(&apps, "0.5.0");
        let existing = Installed {
            version: None,
            source: InstallSource::MacApp,
            location: current.display().to_string(),
            package: None,
            externally_managed: false,
            origin: None,
            installation: None,
        };
        let paths = Paths::under(dir.path());
        let image = checked(dmg(dir.path(), "0.6.0"));

        // What an install in a process that has ended left behind: its image still attached,
        // the copy of the image, and the copy it was making beside the app.
        let mut ended = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = ended.id();
        ended.wait().unwrap();
        let mount = paths.cache.join(format!("mount-photocraft-{pid}-1"));
        std::fs::create_dir_all(&paths.cache).unwrap();
        let copy = paths.cache.join(format!("image-photocraft-{pid}-Ab12Cd.dmg"));
        std::fs::copy(&image.file, &copy).unwrap();
        let _attached = attach(&copy, mount.clone());
        let staging = apps.join(format!(".artcraft-launcher-staging-{pid}-Ab12Cd"));
        bundle(&staging, "0.6.0");
        std::fs::write(staging.join(".artcraft-launcher-staging"), "").unwrap();

        let result =
            install_dmg(photocraft(), &image, Some(&existing), None, false, &paths, &Expect { team: None, version: None, quit_first: false });
        assert_eq!(result, Ok(current.clone()));
        assert_eq!(std::fs::read_to_string(current.join("Contents/MacOS/PhotoCraft")).unwrap(), "0.6.0");
        assert!(!mount.exists(), "the earlier install's image is still attached");
        assert_eq!(
            std::fs::read_dir(&apps).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>(),
            [std::ffi::OsString::from("PhotoCraft.app")]
        );
        assert_eq!(left_in(&paths.cache), [""; 0]);
    }

    #[trial]
    fn only_staging_folders_of_installs_that_ended_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("Applications");
        let (ended, running, ours) = (4_000_001, 4_000_002, std::process::id());
        let staging = |pid: u32, rest: &str| {
            let folder = apps.join(format!(".artcraft-launcher-staging-{pid}-{rest}"));
            bundle(&folder, "0.6.0");
            std::fs::write(folder.join(".artcraft-launcher-staging"), "").unwrap();
            folder
        };
        let left = staging(ended, "Ab12Cd");
        let kept = [
            staging(running, "Ef34Gh"),
            staging(ours, "Ij56Kl"),
            // Not the name or the contents of a staging folder.
            staging(ended, "photo"),
            staging(ended, "Ab12Cd7"),
            staging(ended, "Ab-2Cd"),
            // Without the marker, a folder with something in it may be the user's.
            bundle(&apps.join(format!(".artcraft-launcher-staging-{ended}-Yz34Ab")), "0.6.0"),
            // A backup may hold the only copy of the app.
            bundle(&apps.join(".artcraft-launcher-backup-Mn78Op/old"), "0.5.0"),
            bundle(&apps.join(format!(".artcraft-launcher-staging-{ended}")), "0.6.0"),
            bundle(&apps.join(format!(".artcraft-launcher-staging-x{ended}-Uv12Wx")), "0.6.0"),
            bundle(&apps, "0.5.0"),
        ];
        // An install that stopped before it wrote the marker.
        let empty = apps.join(format!(".artcraft-launcher-staging-{ended}-Zz99Yy"));
        std::fs::create_dir(&empty).unwrap();
        let file = apps.join(format!(".artcraft-launcher-staging-{ended}-file"));
        std::fs::write(&file, "the user's").unwrap();
        let elsewhere = bundle(&dir.path().join("Elsewhere"), "0.4.0");
        let link = apps.join(format!(".artcraft-launcher-staging-{ended}-link"));
        std::os::unix::fs::symlink(elsewhere.parent().unwrap(), &link).unwrap();
        // Staging folders of launcher versions that didn't record the process.
        let old = bundle(&apps.join(".artcraft-launcher-Qr90St"), "0.6.0");
        let old_kept = [
            bundle(&apps.join(".artcraft-launcher-Qr90St7"), "0.6.0"),
            {
                let two = bundle(&apps.join(".artcraft-launcher-St12Uv"), "0.6.0");
                std::fs::write(apps.join(".artcraft-launcher-St12Uv/notes.txt"), "the user's").unwrap();
                two
            },
            {
                let other = apps.join(".artcraft-launcher-Wx34Yz/VectorCraft.app");
                std::fs::create_dir_all(&other).unwrap();
                other
            },
        ];
        // The earlier launcher versions' folders last changed at a fixed time, which stands
        // for now.
        let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        for copy in [&old].into_iter().chain(&old_kept) {
            std::fs::File::open(copy.parent().unwrap()).unwrap().set_modified(now).unwrap();
        }

        super::macos::clear_staging(photocraft(), &apps, |pid| pid == ended, now);
        assert!(!left.exists(), "the partial copy of an install that ended is still there");
        assert!(!empty.exists(), "the empty staging folder of an install that ended is still there");
        for path in kept.iter().chain([&file, &link, &old]).chain(&old_kept) {
            assert!(path.exists(), "{} was removed", path.display());
        }
        assert_eq!(std::fs::read_to_string(elsewhere.join("Contents/MacOS/PhotoCraft")).unwrap(), "0.4.0");

        // A minute short of a day later, and then a day later, with every process still in the
        // same state.
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        super::macos::clear_staging(photocraft(), &apps, |pid| pid == ended, now + day - std::time::Duration::from_secs(60));
        assert!(old.exists(), "the copy of an earlier launcher version's install was removed before a day had passed");
        super::macos::clear_staging(photocraft(), &apps, |pid| pid == ended, now + day + std::time::Duration::from_secs(60));
        assert!(!old.exists(), "the partial copy of an earlier launcher version's install is still there");
        for path in kept.iter().chain([&file, &link]).chain(&old_kept) {
            assert!(path.exists(), "{} was removed", path.display());
        }
    }

    #[trial]
    fn only_mount_points_of_installs_that_ended_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let (ended, running, ours) = (4_000_001, 4_000_002, std::process::id());
        let folder = |name: String| {
            let path = cache.join(name);
            std::fs::create_dir(&path).unwrap();
            path
        };
        let left = folder(format!("mount-photocraft-{ended}-1"));
        let busy = folder(format!("mount-photocraft-{ended}-2"));
        let own_left = folder(format!("mount-photocraft-{ours}-3"));
        let own_in_use = folder(format!("mount-photocraft-{ours}-4"));
        let _in_use = super::macos::InUse::new(&own_in_use);
        let kept = [
            folder(format!("mount-photocraft-{running}-5")),
            folder(format!("mount-vectorcraft-{ended}-6")),
            folder(format!("mount-photocraft-{ended}-x7")),
            folder(format!("mount-photocraft-{ended}")),
            folder("downloads".into()),
        ];

        let asked = std::cell::RefCell::new(Vec::new());
        super::macos::clear_mounts(
            photocraft(),
            cache,
            |pid| pid == ended,
            |mount| {
                asked.borrow_mut().push(mount.to_path_buf());
                // This control pins a permanent refusal; busy retries have their own cases.
                if mount == busy { Err("Permission denied".into()) } else { Ok(()) }
            },
        );
        let mut asked = asked.into_inner();
        asked.sort();
        let mut cleared = vec![left.clone(), busy.clone(), own_left.clone()];
        cleared.sort();
        assert_eq!(asked, cleared);
        assert!(!left.exists() && !own_left.exists());
        for path in kept.iter().chain([&busy, &own_in_use]) {
            assert!(path.exists(), "{} was removed", path.display());
        }
    }

    #[trial]
    fn an_ended_mount_is_removed_after_a_busy_detach_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("mount-photocraft-4000001-1");
        std::fs::create_dir(&mount).unwrap();
        let attempts = std::cell::Cell::new(0);
        let waits = std::cell::Cell::new(0);
        super::macos::clear_mounts_with_wait(
            photocraft(),
            dir.path(),
            |pid| pid == 4_000_001,
            |path| {
                assert_eq!(path, mount.as_path());
                attempts.set(attempts.get() + 1);
                if attempts.get() == 1 { Err("Resource temporarily unavailable".into()) } else { Ok(()) }
            },
            |delay| {
                assert!(!delay.is_zero());
                waits.set(waits.get() + 1);
            },
        );
        assert!(!mount.exists(), "a transiently busy leftover image must not block the next install");
        assert_eq!(attempts.get(), 2);
        assert_eq!(waits.get(), 1);
    }

    #[trial]
    fn a_mount_that_stays_busy_is_left_after_bounded_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path().join("mount-photocraft-4000001-1");
        std::fs::create_dir(&mount).unwrap();
        let attempts = std::cell::Cell::new(0);
        let waits = std::cell::Cell::new(0);
        super::macos::clear_mounts_with_wait(
            photocraft(),
            dir.path(),
            |pid| pid == 4_000_001,
            |path| {
                assert_eq!(path, mount.as_path());
                attempts.set(attempts.get() + 1);
                assert!(attempts.get() <= 5, "cleanup must stop retrying");
                Err("Resource busy".into())
            },
            |_| waits.set(waits.get() + 1),
        );
        assert!(mount.exists(), "a mount whose detach failed must not be removed");
        assert!((2..=5).contains(&attempts.get()));
        assert_eq!(waits.get(), attempts.get() - 1);
    }

    #[trial]
    fn a_failed_attach_detaches_only_unmounted_attachments_of_its_image() {
        let image = |path: &str, entities: &[(&str, Option<&str>)]| {
            let entities: String = entities
                .iter()
                .map(|(dev, mount)| {
                    let mount = mount.map(|m| format!("<key>mount-point</key><string>{m}</string>")).unwrap_or_default();
                    format!("<dict><key>dev-entry</key><string>{dev}</string>{mount}</dict>")
                })
                .collect();
            format!("<dict><key>image-path</key><string>{path}</string><key>system-entities</key><array>{entities}</array></dict>")
        };
        let ours = "/Users/a/Library/Caches/craft/photocraft-0.6.0.dmg";
        let info = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>images</key><array>{}{}{}{}</array></dict></plist>",
            image(ours, &[("/dev/disk5", None), ("/dev/disk5s1", None), ("/dev/disk9", None)]),
            image(ours, &[("/dev/disk6", None), ("/dev/disk6s1", Some("/Users/a/Library/Caches/craft/mount-photocraft-1-2"))]),
            image("/Users/a/Downloads/other.dmg", &[("/dev/disk7", None)]),
            image(&format!("/private{ours}"), &[("/dev/disk8", None)]),
        );
        let paths = [PathBuf::from(ours)];
        assert_eq!(super::macos::unmounted_attachments(&info, &paths).unwrap(), ["/dev/disk5"]);
        let both = [PathBuf::from(ours), PathBuf::from(format!("/private{ours}"))];
        assert_eq!(super::macos::unmounted_attachments(&info, &both).unwrap(), ["/dev/disk5", "/dev/disk8"]);
        let error = super::macos::unmounted_attachments("hdiutil: info failed", &paths).unwrap_err();
        assert!(error.starts_with("couldn't read the list of attached disk images ("), "{error}");
        for images in ["", "<key>images</key><string>none</string>"] {
            let info = format!("<plist version=\"1.0\"><dict>{images}</dict></plist>");
            let error = super::macos::unmounted_attachments(&info, &paths).unwrap_err();
            assert_eq!(error, "couldn't read the list of attached disk images (it has no images)");
        }
    }

    #[trial]
    fn a_disk_image_counts_as_detached_only_after_a_look_at_the_attachments() {
        let image = Path::new("/nowhere/image.dmg");
        let none = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>images</key><array/></dict></plist>"#;
        let detach = |running: Result<bool, String>, info: &str| {
            let calls = std::cell::Cell::new(0);
            let result = macos::detach_unmounted_with(
                image,
                |_| running,
                |_, _, _| {
                    calls.set(calls.get() + 1);
                    Ok(info.to_string())
                },
            );
            (result, calls.get())
        };
        assert_eq!(detach(Ok(false), none), (Ok(()), 1));
        assert_eq!(detach(Ok(true), none), (Err("an attach of the image is still running".into()), 0));
        assert_eq!(detach(Err("no answer".into()), none), (Err("couldn't check for a running attach of the image (no answer)".into()), 0));
        let (unreadable, calls) = detach(Ok(false), "hdiutil: info failed");
        assert_eq!(calls, 1);
        assert_eq!(unreadable, macos::unmounted_attachments("hdiutil: info failed", &[]).map(|_| ()));
        assert!(unreadable.is_err());
    }
}

#[trial]
fn only_a_dismissed_password_prompt_counts_as_a_cancel() {
    assert_eq!(root_outcome(Some(126)), Err(CANCELLED.into()));
    // No polkit agent (a bare window manager) or refused permission: a failure that says so.
    let refused = root_outcome(Some(127)).unwrap_err();
    assert_ne!(refused, CANCELLED);
    assert!(refused.contains("polkit authentication agent"), "{refused}");
    assert_eq!(root_outcome(Some(CHANGED)), Err("a download changed after it was checked, so nothing was installed".into()));
    assert_eq!(root_outcome(Some(NOT_COPIED)), Err("a download couldn't be copied into /var/tmp to install it, so nothing was installed".into()));
}

#[cfg(target_os = "linux")]
#[trial]
fn package_commands_run_inside_the_repository_script_on_checked_copies() {
    let dir = tempfile::tempdir().unwrap();
    let queue = crate::queue::Queue::new();
    let calls = std::sync::Mutex::new(Vec::new());
    let run = |args: &[&std::ffi::OsStr]| {
        calls.lock().unwrap().push(args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>());
        Ok(())
    };
    let root = linux::Root { queue: &queue, run: &run, flatpak: &process::flatpak_command_c };
    for (kind, format) in [(PackageKind::Deb, "deb"), (PackageKind::Rpm, "rpm"), (PackageKind::ArchPkg, "arch")] {
        let command = linux::install_command(kind).unwrap();
        // The package tools of other distributions aren't installed on the test machine.
        let Some(program) = find_in(&SYSTEM_BIN_DIRS, command[0].as_ref()) else { continue };
        let call = |app: &str, hold| {
            let download = checked_download(dir.path().join(app), app);
            linux::install_package_via(&root, kind, &download, None, hold, &Stop::default(), &mut |_| {}).unwrap();
            let args = calls.lock().unwrap().pop().unwrap();
            let target = root_step::target(&download).into_string().unwrap();
            assert_eq!(args[4..6], ["1".to_string(), target], "the root step gets one checked download");
            let mut command = args[6..].to_vec();
            // Another test may have read a catalog that switches moves on.
            let moves = command.remove(5);
            assert!(moves == "stay" || moves == "move", "{moves}");
            command
        };
        let free = call("one", Hold::Free);
        assert_eq!(free[..6], ["/bin/sh", "-c", crate::repo::SETUP_SCRIPT, "sh", format, "free"]);
        assert_eq!(Path::new(&free[6]), program);
        assert_eq!(free[7..], command[1..]);
        // Two apps have the same command, so jobs waiting for it share one password prompt.
        assert_eq!(call("two", Hold::Free), free);
        assert_eq!(call("two", Hold::Keep)[5], "hold");
    }
    let removal = linux::removal_command(InstallSource::Deb, &["/bin/sh", "-c", "true"]).unwrap();
    assert_eq!(removal[4..], ["deb", "stay", "remove", "/bin/sh", "-c", "true"]);
    assert_eq!(linux::removal_command(InstallSource::Flatpak, &["/bin/sh", "-c", "true"]).unwrap(), ["/bin/sh", "-c", "true"]);
}

/// Runs `job` with a queue it has to wait in, and moves that are allowed until it waits and
/// stopped before its turn comes. Returns what the job returns.
#[cfg(target_os = "linux")]
fn stopped_while_waiting<R: Send>(job: impl FnOnce(&crate::queue::Queue, &dyn Fn(&str) -> bool, &mut dyn FnMut(JobPhase)) -> R + Send) -> R {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (queue, allowed) = (&crate::queue::Queue::new(), &AtomicBool::new(true));
    let (waits, has_to_wait) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let job = queue.alone(&|| false, &mut |_| {}, || {
            let job = scope.spawn(move || {
                job(queue, &|_| allowed.load(Ordering::SeqCst), &mut |phase| {
                    if matches!(phase, JobPhase::Waiting) {
                        waits.send(()).unwrap();
                    }
                })
            });
            has_to_wait.recv().unwrap();
            allowed.store(false, Ordering::SeqCst);
            job
        });
        job.unwrap().join().unwrap()
    })
}

#[cfg(target_os = "linux")]
#[trial]
fn a_move_stopped_while_its_install_waits_is_not_made() {
    let dir = tempfile::tempdir().unwrap();
    let download = checked_download(dir.path().join("app"), "app");
    let command = crate::repo::wrap_with(PackageKind::Deb, true, Hold::Keep, vec!["/bin/true".into()]);
    let pinned = std::sync::Mutex::new(Ok(Vec::new()));
    let installed_with = |queue: &crate::queue::Queue, allowed: &dyn Fn(&str) -> bool, phase: &mut dyn FnMut(JobPhase)| {
        let ran = std::sync::Mutex::new(Vec::new());
        let run = |args: &[&std::ffi::OsStr]| {
            ran.lock().unwrap().extend(args.iter().map(|arg| arg.to_string_lossy().into_owned()));
            Ok(())
        };
        let root = linux::Root { queue, run: &run, flatpak: &process::flatpak_command_c };
        let pinned = |format: &str| if format == "deb" { pinned.lock().unwrap().clone() } else { Err(format!("asked for {format}")) };
        linux::install_as_root(&root, &command, &download, allowed, &pinned, &Stop::default(), phase).unwrap();
        // After the root step and its checked download: the wrapped command.
        ran.into_inner().unwrap().split_off(6)
    };
    let expected = |moves| ["/bin/sh", "-c", crate::repo::SETUP_SCRIPT, "sh", "deb", moves, "hold", "/bin/true"];
    let queue = crate::queue::Queue::new();
    assert_eq!(installed_with(&queue, &|format| format == "deb", &mut |_| {}), expected("move"));
    // The apps pinned when the turn comes are held first, and the repository stays out if they can't be.
    *pinned.lock().unwrap() = Ok(vec!["one".to_string(), "two".to_string()]);
    assert_eq!(installed_with(&queue, &|format| format == "deb", &mut |_| {}), expected("move:one two"));
    assert_eq!(stopped_while_waiting(installed_with), expected("stay"), "the package still goes in");
    *pinned.lock().unwrap() = Err("no name".to_string());
    assert_eq!(installed_with(&queue, &|format| format == "deb", &mut |_| {}), expected("stay"));

    let flatpak = |queue: &crate::queue::Queue, allowed: &dyn Fn(&str) -> bool, phase: &mut dyn FnMut(JobPhase)| {
        linux::flatpak_move_in_turn(queue, allowed, &Stop::default(), phase, |allowed| allowed)
    };
    assert_eq!(flatpak(&queue, &|format| format == "flatpak", &mut |_| {}), Some(true));
    assert_eq!(stopped_while_waiting(flatpak), Some(false));
}

/// The callers that ask the catalog's switch itself. It belongs to the whole process, so this is the
/// only test that sets it, with catalogs newer than any other test reads.
#[cfg(target_os = "linux")]
#[trial]
fn a_format_the_catalog_stops_is_not_moved_by_any_installer() {
    let (allow, deny) = (crate::repo::Switch::default(), crate::repo::Switch { all: Some(false), ..Default::default() });
    let dir = tempfile::tempdir().unwrap();
    let download = checked_download(dir.path().join("app.flatpak"), "app");
    let tool = vec!["/bin/true".into()];

    // The switch goes off while the package waits for its turn, after its command was made.
    crate::repo::set_switch(allow, Some(crate::now() + 100));
    assert_eq!(crate::repo::wrap(PackageKind::Deb, Hold::Free, tool.clone())[5], "move");
    let stopped = stopped_while_waiting(|queue, _, phase| {
        let ran = std::sync::Mutex::new(Vec::new());
        let run = |args: &[&std::ffi::OsStr]| {
            ran.lock().unwrap().extend(args.iter().map(|arg| arg.to_string_lossy().into_owned()));
            Ok(())
        };
        let root = linux::Root { queue, run: &run, flatpak: &process::flatpak_command_c };
        // The test machine needn't have apt-get.
        let bin = tempfile::tempdir().unwrap();
        write_program(&bin.path().join("apt-get"), "exit 0");
        let programs = [bin.path().to_str().unwrap()];
        let phase = &mut |now: JobPhase| {
            if matches!(now, JobPhase::Waiting) {
                crate::repo::set_switch(deny, Some(crate::now() + 200));
            }
            phase(now);
        };
        linux::install_package_with(&programs, &root, (PackageKind::Deb, Hold::Free), &download, None, &Stop::default(), phase).unwrap();
        ran.into_inner().unwrap().split_off(6)
    });
    assert_eq!(stopped[3..7], ["sh", "deb", "stay", "free"]);

    assert_eq!(crate::repo::wrap(PackageKind::Deb, Hold::Free, tool)[5], "stay");

    let (app, version) = (&crate::suite::PHOTOCRAFT, version::parse("0.7.4").unwrap());
    let asked = std::cell::Cell::new(false);
    let flatpak = || {
        asked.set(true);
        std::process::Command::new("/bin/false")
    };
    let moved = linux::migrate_user_bundle_in_turn(&flatpak, app, &app.bundle_id(), &version, &Stop::default(), &mut |_| {});
    assert_eq!((moved, asked.get()), (Ok(false), false));

    // This one would move: the stand-in has the version on the remote.
    let shared = SystemFlatpak::default();
    let flatpak = shared.write(dir.path());
    let programs = (Some(Path::new("/usr/bin/env")), flatpak.as_path());
    let installed = ["--system", shared.reference, "ai.storyteller.texturecraft"];
    let moved = linux::system_flatpak_in_turn(programs, installed, Some(&version), &download, &Stop::default(), &mut |_| {});
    assert_eq!(moved, Ok(false));
    let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
    assert!(calls.starts_with("--system install ") && calls.lines().count() == 1, "{calls}");
}

/// Writes a shell script and makes it executable. A child process writes it, so no other test's
/// child holds it open for writing when it starts ("Text file busy").
#[cfg(target_os = "linux")]
fn write_program(path: &Path, script: &str) {
    let write = r##"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod 755 "$1""##;
    let status = std::process::Command::new("/bin/sh").args(["-c", write, "sh"]).arg(path).arg(script).status().unwrap();
    assert!(status.success());
}

/// Runs a repo script with `args`, without a private session bus (the stand-ins need none) and
/// without awk, which a minimal openSUSE lacks. Returns its exit code and output.
#[cfg(target_os = "linux")]
fn run_repo_script(script: &str, args: &[&str]) -> (Option<i32>, String) {
    let bin = tempfile::tempdir().unwrap();
    write_program(&bin.path().join("awk"), "exit 127");
    let path = format!("{}:{}", bin.path().display(), std::env::var("PATH").unwrap());
    let mut command = std::process::Command::new("/bin/sh");
    command.arg("-c").arg(script).arg("sh").args(args).env("ARTCRAFT_BUS", "none").env("PATH", path);
    let output = command.output().unwrap();
    (output.status.code(), String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A folder in place of `/etc` and `/var`, with stand-ins for the package tools on `PATH`, for
/// [`crate::repo::SETUP_SCRIPT`]. The tools keep what they were told in files beside them.
#[cfg(target_os = "linux")]
struct Machine {
    dir: tempfile::TempDir,
    script: String,
}

#[cfg(target_os = "linux")]
impl Machine {
    fn new(os_release: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for folder in ["bin", "tmp", "etc/apt/sources.list.d", "etc/yum.repos.d", "etc/zypp/repos.d", "etc/pacman.d", "var/lib"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::fs::write(root.join("etc/os-release"), os_release).unwrap();
        std::fs::write(root.join("etc/pacman.conf"), "[options]\nHoldPkg = pacman\n[core]\nInclude = mirrorlist\n").unwrap();
        // Every path the script writes to is under one of these two. The NUL keeps a scratch folder
        // that is itself in `/var` from being replaced again.
        let script = crate::repo::SETUP_SCRIPT.replace("/etc/", "\0/etc/").replace("/var/", "\0/var/");
        let script = script.replace('\0', root.to_str().unwrap());
        let machine = Self { dir, script };
        // `-f <folder>/<name>_<version>.deb <field>`.
        machine.tool(
            "dpkg-deb",
            r#"file=${2##*/} version=${2##*_}
case "$3" in Version) echo "${version%.deb}" ;; *) echo "${file%%_*}" ;; esac"#,
        );
        // `version-<name>` is what a test says is installed, and `status-<name>` is dpkg's state of it
        // when that isn't `installed`. `fail-query` makes a listing of all packages fail half-way.
        let list = r#"list() {
    for file in "$root"/version-*; do
        [ ! -e "$file" ] || echo "${file##*/version-}"
    done
    [ ! -e "$root/fail-query" ]
}
"#;
        // `-W -f <format> <name>`, or all packages without a name.
        machine.tool(
            "dpkg-query",
            &format!(
                r#"{list}if [ $# = 4 ]; then cat "$root/version-$4" 2>/dev/null; exit; fi
names=$(list) || exit 2
for name in $names; do echo "$name $(cat "$root/status-$name" 2>/dev/null || echo installed)"; done"#
            ),
        );
        machine.tool("pacman", &format!(r#"{list}[ "$*" = -Qq ] && list"#));
        machine.tool(
            "apt-mark",
            r#"touch "$root/holds"
case "$1" in
showhold) cat "$root/holds" ;;
hold) [ ! -e "$root/fail-hold" ] || exit 1
    echo "$2" >> "$root/holds" ;;
unhold) [ ! -e "$root/fail-unhold" ] || exit 1
    grep -vxF -- "$2" "$root/holds" > "$root/left"; mv "$root/left" "$root/holds" ;;
esac"#,
        );
        machine.tool(
            "rpm",
            &format!(
                r#"{list}case "$1 $2" in
"-q gpg-pubkey") cat "$root/keys" 2>/dev/null ;;
"--import "*) cp "$2" "$root/imported"; echo gpg-pubkey-b9d7c3ed-6aea4ad7 > "$root/keys" ;;
"-e "*) rm "$root/keys" ;;
"-qa "*) list ;;
esac"#
            ),
        );
        machine.tool("dnf", r#"mkdir -p "$root/var/cache/libdnf5/artcraft-1/pubring""#);
        machine.tool("zypper", "exit 0");
        // A minimal openSUSE has no awk.
        machine.tool("awk", "exit 127");
        machine.tool("pacman-key", "exit 0");
        machine.tool(
            "pacman-conf",
            r#"conf=$root/etc/pacman.conf
if [ "$1" = --config ]; then
    conf=$2
    [ ! -e "$root/edits" ] || echo '# edited' >> "$root/etc/pacman.conf"
    shift 2
fi
case "$1" in
IgnorePkg) sed -n 's/^IgnorePkg = //p' "$conf" ;;
*) echo core; grep -q '^Include = .*/artcraft.conf$' "$conf" && echo artcraft; exit 0 ;;
esac"#,
        );
        machine
    }

    fn tool(&self, name: &str, script: &str) {
        write_program(&self.path(&format!("bin/{name}")), &format!("root=\"{}\"\n{script}", self.dir.path().display()));
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.path(relative)).unwrap()
    }

    /// Runs the script, and returns its exit code.
    fn run(&self, args: &[&str]) -> i32 {
        self.command(args).status().unwrap().code().unwrap()
    }

    fn command(&self, args: &[&str]) -> std::process::Command {
        let path = format!("{}:{}", self.path("bin").display(), std::env::var("PATH").unwrap());
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", &self.script, "sh"]).args(args).env("PATH", path).env("TMPDIR", self.path("tmp"));
        command
    }

    /// Every file under `etc` with its bytes.
    fn etc(&self) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let etc = self.path("etc");
        tree::files(&etc).unwrap().into_iter().map(|file| (file.clone(), std::fs::read(etc.join(file)).unwrap())).collect()
    }
}

#[cfg(target_os = "linux")]
const FEDORA: &str = "ID=fedora\n";

#[cfg(target_os = "linux")]
#[trial]
fn a_repository_is_added_once_and_stays_out_when_someone_takes_it_out() {
    for (format, file) in
        [("deb", "etc/apt/sources.list.d/artcraft.sources"), ("rpm", "etc/yum.repos.d/artcraft.repo"), ("arch", "etc/pacman.d/artcraft.conf")]
    {
        let machine = Machine::new(FEDORA);
        let update = [format, "move", "free", "true"];
        let before = machine.etc();
        assert_eq!(machine.run(&[format, "stay", "free", "true"]), 0);
        assert_eq!(machine.etc(), before, "{format}: a stopped move adds nothing");

        assert_eq!(machine.run(&update), 0);
        assert!(machine.read(file).contains("https://getartcraft.com/"), "{format}");
        let added = machine.etc();
        assert_eq!(machine.run(&update), 0);
        assert_eq!(machine.etc(), added, "{format}: a second update changes nothing");

        std::fs::remove_file(machine.path(file)).unwrap();
        // On Arch the line in pacman.conf goes with it.
        let conf = machine.read("etc/pacman.conf").replace("Include = ", "#Include = ");
        std::fs::write(machine.path("etc/pacman.conf"), conf).unwrap();
        let taken_out = machine.etc();
        assert_eq!(machine.run(&update), 0);
        assert_eq!(machine.etc(), taken_out, "{format}: it isn't added again");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_repository_that_is_there_under_another_name_is_left_alone() {
    for (format, file, text) in [
        ("deb", "etc/apt/sources.list.d/mine.list", "deb https://getartcraft.com/apt stable main"),
        ("rpm", "etc/yum.repos.d/mine.repo", "[mine]\nenabled=0\nbaseurl=https://getartcraft.com/rpm"),
        ("rpm", "etc/yum.repos.d/mirror.repo", "[artcraft]\nbaseurl=https://mirror.example/rpm"),
        ("arch", "etc/pacman.d/mine.conf", "[mine]\nServer = https://getartcraft.com/arch/$arch"),
        // A mirror in the file Craft would write.
        ("deb", "etc/apt/sources.list.d/artcraft.sources", "URIs: https://mirror.example/apt"),
        ("rpm", "etc/yum.repos.d/artcraft.repo", "[artcraft]\nbaseurl=https://mirror.example/rpm"),
        ("arch", "etc/pacman.d/artcraft.conf", "[artcraft]\nServer = https://mirror.example/arch/$arch"),
    ] {
        let machine = Machine::new(FEDORA);
        std::fs::write(machine.path(file), text).unwrap();
        let before = machine.etc();
        assert_eq!(machine.run(&[format, "move", "free", "true"]), 0);
        let mut after = machine.etc();
        after.retain(|file, _| !file.ends_with("RPM-GPG-KEY-artcraft"));
        assert_eq!(after, before, "{format}: {file}");

        // Someone takes theirs out later: none is added for it.
        std::fs::remove_file(machine.path(file)).unwrap();
        let taken_out = machine.etc();
        assert_eq!(machine.run(&[format, "move", "free", "true"]), 0);
        assert_eq!(machine.etc(), taken_out, "{format}: {file} was taken out");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_failed_install_keeps_its_status_and_adds_nothing() {
    for format in ["deb", "rpm", "arch"] {
        let machine = Machine::new(FEDORA);
        let before = machine.etc();
        // An RPM's key is trusted before the install, and only until it fails.
        let key = if format == "rpm" { "test -s" } else { "test ! -e" };
        let install = format!("{key} {} || exit 9; exit 7", machine.path("keys").display());
        assert_eq!(machine.run(&[format, "move", "hold", "/bin/sh", "-c", &install, "sh", "/x/app_1.deb"]), 7, "{format}");
        assert_eq!(machine.etc(), before, "{format}");
        assert!(!machine.path("keys").exists() && !machine.path("var/lib/artcraft").exists(), "{format}");
    }
    // A key someone trusted before stays.
    let machine = Machine::new(FEDORA);
    std::fs::write(machine.path("keys"), "gpg-pubkey-b9d7c3ed-6aea4ad7\n").unwrap();
    assert_eq!(machine.run(&["rpm", "move", "free", "false"]), 1);
    assert!(machine.path("keys").exists());
}

#[cfg(target_os = "linux")]
const SUSE: &str = "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n";

#[cfg(target_os = "linux")]
#[trial]
fn a_key_file_with_another_key_is_neither_trusted_nor_replaced() {
    for (os, format, file) in [
        (FEDORA, "deb", "etc/apt/keyrings/artcraft.gpg"),
        (FEDORA, "rpm", "etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft"),
        (SUSE, "rpm", "etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft"),
    ] {
        // The files a move writes.
        let moved = Machine::new(os);
        let update = [format, "move", "free", "true"];
        assert_eq!(moved.run(&update), 0);

        let machine = Machine::new(os);
        std::fs::create_dir_all(machine.path(file).parent().unwrap()).unwrap();
        std::fs::write(machine.path(file), "another key").unwrap();
        let before = machine.etc();
        let output = machine.command(&update).output().unwrap();
        assert!(output.status.success(), "the package still goes in");
        assert!(String::from_utf8_lossy(&output.stderr).contains("isn't the ArtCraft release key"), "{output:?}");
        assert_eq!(machine.etc(), before, "{file}: no repository");
        if format == "rpm" {
            // zypper needs the key for the package: rpm gets the built-in one, not the file.
            assert_eq!(machine.read("imported"), crate::repo::KEY_ASC);
        }

        // The release key itself is used as it is.
        std::fs::copy(moved.path(file), machine.path(file)).unwrap();
        assert_eq!(machine.run(&update), 0);
        let relative = |machine: &Machine| machine.etc().into_keys().collect::<Vec<_>>();
        assert_eq!(relative(&machine), relative(&moved), "{file}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn dnf_is_not_told_to_trust_another_key() {
    let asks = |file: &str, from: &str, to: &str| {
        let machine = Machine::new(FEDORA);
        // The first refresh didn't work, so each update tries it again.
        machine.tool("dnf", r#"echo "$*" >> "$root/dnf""#);
        let update = ["rpm", "move", "free", "true"];
        assert_eq!(machine.run(&update), 0);
        let text = machine.read(file);
        assert!(text.contains(from), "{text}");
        std::fs::write(machine.path(file), text.replace(from, to)).unwrap();
        std::fs::write(machine.path("dnf"), "").unwrap();
        assert_eq!(machine.run(&update), 0);
        machine.read("dnf")
    };
    let refresh = "-y -q makecache --repo artcraft\n";
    let repo = "etc/yum.repos.d/artcraft.repo";
    assert_eq!(asks(repo, "name=ArtCraft", "name=My ArtCraft"), refresh);
    assert_eq!(asks(repo, "gpgkey=file://", "gpgkey=https://mirror.example"), "");
    assert_eq!(asks("etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft", "BEGIN", "BEGIN another"), "");
}

/// Sends `signal` to the script, from its install command, which ends with `status` after that.
#[cfg(target_os = "linux")]
fn signals(signal: &str, status: i32) -> String {
    format!("kill -{signal} $PPID; exit {status}")
}

#[cfg(target_os = "linux")]
#[trial]
fn a_stopped_install_leaves_the_holds_and_the_key_as_they_were() {
    for signal in ["HUP", "INT", "PIPE", "TERM"] {
        let machine = Machine::new(FEDORA);
        assert_eq!(machine.run(&["deb", "stay", "hold", "true", "/x/one_1.deb"]), 0);
        let install = |format: &str, status| machine.run(&[format, "move", "free", "/bin/sh", "-c", &signals(signal, status), "sh", "/x/one_1.deb"]);
        let before = machine.etc();
        for format in ["deb", "rpm", "arch"] {
            assert_eq!(install(format, 7), 7, "{format} {signal}");
            assert_eq!(machine.etc(), before, "{format} {signal}");
            assert!(!machine.path("keys").exists(), "{format} {signal}");
        }
        assert_eq!(machine.read("holds"), "one\n", "{signal}");
        assert!(machine.path("var/lib/artcraft/held/deb-one").exists(), "{signal}");
        assert!(!machine.path("var/lib/artcraft/released-deb-one").exists(), "{signal}");

        // An install that worked is finished.
        assert_eq!(install("deb", 0), 0, "{signal}");
        assert_eq!(machine.read("holds"), "", "{signal}");
        assert!(machine.path("etc/apt/sources.list.d/artcraft.sources").exists(), "{signal}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_signal_before_the_install_stops_it() {
    let machine = Machine::new(FEDORA);
    assert_eq!(machine.run(&["deb", "stay", "hold", "true", "/x/one_1.deb"]), 0);
    let installed = machine.path("installed");
    // The signal comes while the hold is released.
    machine.tool(
        "apt-mark",
        r#"case "$1" in
unhold) : > "$root/holds"; kill -TERM $PPID ;;
hold) echo "$2" >> "$root/holds" ;;
esac"#,
    );
    assert_eq!(machine.run(&["deb", "stay", "free", "touch", installed.to_str().unwrap(), "/x/one_1.deb"]), 143);
    assert!(!installed.exists());
    assert_eq!(machine.read("holds"), "one\n");
}

#[cfg(target_os = "linux")]
#[trial]
fn the_next_run_puts_right_what_a_killed_one_left() {
    let kill = signals("KILL", 0);
    let killed = |machine: &Machine, format, want| {
        let status = machine.command(&[format, "stay", want, "/bin/sh", "-c", &kill, "sh", "/x/one_2.deb"]).status().unwrap();
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(9));
    };
    let held = || {
        let machine = Machine::new(FEDORA);
        std::fs::write(machine.path("version-one"), "1\n").unwrap();
        assert_eq!(machine.run(&["deb", "stay", "hold", "true", "/x/one_1.deb"]), 0);
        machine
    };
    let next = ["deb", "stay", "free", "true", "/x/two_1.deb"];
    // The version installed when the next run starts, and whether the hold comes back.
    // The killed run was installing version 2, so nobody picked 3.
    let cases = [("free", "1\n", true), ("free", "2\n", false), ("hold", "1\n", true), ("hold", "2\n", true), ("hold", "3\n", false)];
    for (want, installed, back) in cases {
        let machine = held();
        killed(&machine, "deb", want);
        assert_eq!(machine.read("holds"), "", "{want}");
        std::fs::write(machine.path("version-one"), installed).unwrap();
        assert_eq!(machine.run(&next), 0);
        assert_eq!(machine.read("holds"), if back { "one\n" } else { "" }, "{want} {installed}");
        assert_eq!(machine.path("var/lib/artcraft/held/deb-one").exists(), back, "{want} {installed}");
        assert!(!machine.path("var/lib/artcraft/released-deb-one").exists(), "{want} {installed}");
    }

    // A hold someone made by hand in the meantime is theirs.
    let machine = held();
    killed(&machine, "deb", "free");
    std::fs::write(machine.path("holds"), "one\n").unwrap();
    assert_eq!(machine.run(&next), 0);
    assert_eq!(machine.run(&["deb", "stay", "free", "true", "/x/one_1.deb"]), 0);
    assert_eq!(machine.read("holds"), "one\n");

    // An RPM's key goes again, unless a repository needs it by then.
    for needed in [false, true] {
        let machine = Machine::new(SUSE);
        let before = machine.etc();
        killed(&machine, "rpm", "free");
        assert!(machine.path("keys").exists());
        let left = machine.etc();
        if needed {
            std::fs::write(machine.path("etc/zypp/repos.d/mine.repo"), "gpgkey=file:///etc/pki/rpm-gpg/RPM-GPG-KEY-artcraft").unwrap();
        }
        assert_eq!(machine.run(&["rpm", "stay", "remove", "true"]), 0);
        assert_eq!(machine.path("keys").exists(), needed);
        let mut after = machine.etc();
        after.retain(|file, _| !file.ends_with("mine.repo"));
        assert_eq!(after, if needed { left } else { before });
        assert!(!machine.path("var/lib/artcraft/key-added").exists());
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_run_leaves_the_released_hold_of_one_that_still_works() {
    let machine = Machine::new(FEDORA);
    assert_eq!(machine.run(&["deb", "stay", "hold", "true", "/x/one_1.deb"]), 0);
    let script = machine.path("script");
    std::fs::write(&script, &machine.script).unwrap();
    let during = format!(r#"/bin/sh "{}" deb stay free true /x/two_1.deb && [ ! -s "{}" ]"#, script.display(), machine.path("holds").display());
    assert_eq!(machine.run(&["deb", "stay", "free", "/bin/sh", "-c", &during, "sh", "/x/one_1.deb"]), 0);
    assert_eq!(machine.read("holds"), "");
}

#[cfg(target_os = "linux")]
#[trial]
fn a_version_another_package_tool_replaced_is_not_held() {
    let machine = Machine::new(FEDORA);
    let install = ["deb", "move", "hold", "true", "/x/one_1.deb"];
    std::fs::write(machine.path("version-one"), "2\n").unwrap();
    let output = machine.command(&install).output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Couldn't keep one at this version"), "{output:?}");
    assert_eq!(machine.read("holds"), "");
    assert!(!machine.path("var/lib/artcraft").exists());

    std::fs::write(machine.path("version-one"), "1\n").unwrap();
    assert_eq!(machine.run(&install), 0);
    assert_eq!(machine.read("holds"), "one\n");

    // Version 3 goes in while the hold is released, and then the install of version 2 fails.
    let fails = format!("echo 3 > '{}'; exit 7", machine.path("version-one").display());
    assert_eq!(machine.run(&["deb", "stay", "hold", "/bin/sh", "-c", &fails, "sh", "/x/one_2.deb"]), 7);
    assert_eq!(machine.read("holds"), "");
    assert!(!machine.path("var/lib/artcraft/held/deb-one").exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn nothing_changes_before_the_install_without_a_record_of_it() {
    let machine = Machine::new(SUSE);
    assert_eq!(machine.run(&["deb", "stay", "hold", "true", "/x/one_1.deb"]), 0);
    machine.tool("mktemp", "case \"$1\" in */released-* | */key-added*) exit 1 ;; esac\nPATH=${PATH#*:} exec mktemp \"$@\"");
    let held = format!("grep -qx one '{}'", machine.path("holds").display());
    let output = machine.command(&["deb", "stay", "free", "/bin/sh", "-c", &held, "sh", "/x/one_2.deb"]).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("the hold on one stays"), "{output:?}");
    assert_eq!(machine.read("holds"), "one\n");
    assert!(machine.path("var/lib/artcraft/held/deb-one").exists());

    let before = machine.etc();
    assert_eq!(machine.run(&["rpm", "stay", "free", "true"]), 0);
    assert!(!machine.path("keys").exists());
    assert_eq!(machine.etc(), before);
}

#[cfg(target_os = "linux")]
#[trial]
fn an_rpm_repository_goes_where_the_systems_own_updates_read_it() {
    let suse = SUSE;
    for (os, there, elsewhere) in [(FEDORA, "yum.repos.d", "zypp/repos.d"), (suse, "zypp/repos.d", "yum.repos.d")] {
        let machine = Machine::new(os);
        assert_eq!(machine.run(&["rpm", "move", "free", "true"]), 0);
        assert!(machine.path(&format!("etc/{there}/artcraft.repo")).exists(), "{os}");
        assert!(!machine.path(&format!("etc/{elsewhere}/artcraft.repo")).exists(), "{os}");
    }
    // zypper needs the key for the package itself, so a stopped move doesn't leave it out.
    for (os, key) in [(FEDORA, false), (suse, true)] {
        let machine = Machine::new(os);
        assert_eq!(machine.run(&["rpm", "stay", "free", "true"]), 0);
        assert_eq!(machine.path("keys").exists(), key, "{os}");
        assert!(!machine.path("etc/zypp/repos.d/artcraft.repo").exists());
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_picked_version_that_cannot_be_held_gets_no_repository() {
    let machine = Machine::new(FEDORA);
    let install = ["deb", "move", "hold", "true", "/x/one_1.deb"];
    machine.tool("apt-mark", "exit 1");
    let before = machine.etc();
    assert_eq!(machine.run(&install), 0);
    assert_eq!(machine.etc(), before);
    assert!(!machine.path("var/lib/artcraft").exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn a_hold_without_a_marker_is_released_and_no_repository_is_added() {
    let machine = Machine::new(FEDORA);
    std::fs::create_dir(machine.path("var/lib/artcraft")).unwrap();
    std::fs::write(machine.path("var/lib/artcraft/held"), "").unwrap();
    let before = machine.etc();
    let output = machine.command(&["deb", "move", "hold", "true", "/x/one_1.deb"]).output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Couldn't keep one at this version"));
    assert_eq!(machine.read("holds"), "");
    assert_eq!(machine.etc(), before);
}

#[cfg(target_os = "linux")]
#[trial]
fn a_hold_that_cannot_be_restored_loses_its_marker() {
    let machine = Machine::new(FEDORA);
    assert_eq!(machine.run(&["deb", "stay", "hold", "true", "/x/one_1.deb"]), 0);
    let marker = machine.path("var/lib/artcraft/held/deb-one");
    assert!(marker.exists());
    std::fs::write(machine.path("fail-hold"), "").unwrap();
    let output = machine.command(&["deb", "stay", "free", "/bin/sh", "-c", "exit 7", "sh", "/x/one_1.deb"]).output().unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Couldn't restore the hold on one"));
    assert_eq!(machine.read("holds"), "");
    assert!(!marker.exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn rpm_holds_match_the_package_name_and_keep_locks_made_by_hand() {
    for listing in ["texturecraft-0:0.7.4-1.fc42.x86_64\n", "Package name: texturecraft\n  - evr = 0:0.7.4-1.fc42\n"] {
        let machine = Machine::new(FEDORA);
        machine.tool("rpm", "echo texturecraft");
        machine.tool(
            "dnf",
            r#"case "$3" in
list) cat "$root/locks" ;;
add|delete) echo "$3 $4" >> "$root/lock-changes" ;;
*) exit 1 ;;
esac"#,
        );
        let install = |want| machine.run(&["rpm", "stay", want, "true", "/x/texturecraft.rpm"]);
        let marker = machine.path("var/lib/artcraft/held/rpm-texturecraft");
        std::fs::write(machine.path("locks"), listing).unwrap();
        assert_eq!(install("hold"), 0);
        assert!(!marker.exists(), "{listing}");
        assert_eq!(install("free"), 0);
        assert!(!machine.path("lock-changes").exists(), "{listing}");
        assert_eq!(machine.read("locks"), listing);

        let similar = listing.replace("texturecraft", "texturecraft-tools");
        std::fs::write(machine.path("locks"), &similar).unwrap();
        assert_eq!(install("hold"), 0);
        assert!(marker.exists(), "{similar}");
        assert_eq!(machine.read("lock-changes"), "add texturecraft\n");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn zypper_holds_match_the_package_name_and_keep_locks_made_by_hand() {
    let table = |name: &str| {
        format!("\n# | Name | Type | Repository | Comment\n--+------+------+------------+--------\n1 | {name} | package | (any) | texturecraft\n\n")
    };
    for (locked, by_hand) in [("texturecraft", true), ("texturecraft-tools", false), ("my-texturecraft", false)] {
        let machine = Machine::new("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n");
        machine.tool("rpm", "echo texturecraft");
        machine.tool(
            "zypper",
            r#"case "$3" in
locks) cat "$root/locks" ;;
addlock|removelock) echo "$3 $4" >> "$root/lock-changes" ;;
*) exit 1 ;;
esac"#,
        );
        std::fs::write(machine.path("lock-changes"), "").unwrap();
        std::fs::write(machine.path("locks"), table(locked)).unwrap();
        let install = |want| machine.run(&["rpm", "stay", want, "true", "/x/texturecraft.rpm"]);
        assert_eq!(install("hold"), 0);
        assert_eq!(install("free"), 0);
        let expected = if by_hand { "" } else { "addlock texturecraft\nremovelock texturecraft\n" };
        assert_eq!(machine.read("lock-changes"), expected, "{locked}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn the_arch_repository_gets_a_line_of_its_own() {
    for (conf, kept) in [("", ""), ("[options]", "[options]\n"), ("[options]\n", "[options]\n")] {
        let machine = Machine::new(FEDORA);
        std::fs::write(machine.path("etc/pacman.conf"), conf).unwrap();
        assert_eq!(machine.run(&["arch", "move", "free", "true"]), 0);
        let include = format!("Include = {}\n", machine.path("etc/pacman.d/artcraft.conf").display());
        assert_eq!(machine.read("etc/pacman.conf"), format!("{kept}{include}"), "{conf:?}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_hold_on_arch_adds_one_line_and_takes_only_that_one_out() {
    let machine = Machine::new(FEDORA);
    machine.tool("pacman", "echo ai.storyteller.texturecraft");
    let install = |want| machine.run(&["arch", "stay", want, "true", "/x/texturecraft.pkg.tar.zst"]);
    let conf = "#[options]\n[options]\nIgnorePkg = ai-storyteller-texturecraft\n[core]\nInclude = mirrorlist\n[options]\n";
    std::fs::write(machine.path("etc/pacman.conf"), conf).unwrap();
    assert_eq!(install("hold"), 0);
    let held = conf.replacen("\n[options]\n", "\n[options]\nIgnorePkg = ai.storyteller.texturecraft\n", 1);
    assert_eq!(machine.read("etc/pacman.conf"), held);
    assert_eq!(install("free"), 0);
    assert_eq!(machine.read("etc/pacman.conf"), conf);

    // pacman installs a held package from its file, so the line is there before the version it is
    // for, and an earlier one stays during the command.
    let file = machine.path("etc/pacman.conf");
    let during = |want, status: i32| {
        let command = format!("grep -qx 'IgnorePkg = ai.storyteller.texturecraft' '{}' || exit 9; exit {status}", file.display());
        machine.run(&["arch", "stay", want, "/bin/sh", "-c", &command, "sh", "/x/texturecraft.pkg.tar.zst"])
    };
    let marker = machine.path("var/lib/artcraft/held/arch-ai.storyteller.texturecraft");
    assert_eq!(during("hold", 7), 7);
    assert_eq!(machine.read("etc/pacman.conf"), conf, "nothing was picked, so nothing is held");
    assert!(!marker.exists());
    assert_eq!(during("hold", 0), 0);
    assert_eq!(during("free", 7), 7);
    assert_eq!(machine.read("etc/pacman.conf"), held);
    assert!(marker.exists());
    assert_eq!(during("free", 0), 0);
    assert_eq!(machine.read("etc/pacman.conf"), conf);
}

#[cfg(target_os = "linux")]
#[trial]
fn only_a_hold_craft_made_is_released() {
    let machine = Machine::new(FEDORA);
    std::fs::write(machine.path("holds"), "by-hand\n").unwrap();
    let packages = ["/x/one_1.deb", "/x/two_1.deb", "/x/by-hand_1.deb", "/x/-y_1.deb"];
    let install = |want: &str, command: &str| {
        let mut args = vec!["deb", "stay", want, "/bin/sh", "-c", command, "sh"];
        args.extend(packages);
        machine.run(&args)
    };
    assert_eq!(install("hold", "true"), 0);
    assert_eq!(machine.read("holds"), "by-hand\none\ntwo\n");

    // Ours are gone while the command runs, and back when it fails.
    let holds = machine.path("holds");
    let only_by_hand = format!(r#"[ "$(cat "{}")" = by-hand ] || exit 9; exit "#, holds.display());
    assert_eq!(install("free", &format!("{only_by_hand} 7")), 7);
    assert_eq!(machine.read("holds"), "by-hand\none\ntwo\n");

    // A removal releases the hold of the package it names.
    assert_eq!(machine.run(&["deb", "stay", "remove", "/bin/sh", "-c", "true", "sh", "one"]), 0);
    assert_eq!(machine.read("holds"), "by-hand\ntwo\n");

    std::fs::write(machine.path("fail-unhold"), "").unwrap();
    assert_eq!(install("free", "true"), 0);
    assert_eq!(machine.read("holds"), "by-hand\ntwo\n");
    assert!(machine.path("var/lib/artcraft/held/deb-two").exists());
    std::fs::remove_file(machine.path("fail-unhold")).unwrap();
    assert_eq!(install("free", &format!("{only_by_hand} 0")), 0);
    assert_eq!(machine.read("holds"), "by-hand\n");
    // Held by hand now: a marker left behind would release it.
    std::fs::write(&holds, "by-hand\none\n").unwrap();
    assert_eq!(install("free", "true"), 0);
    assert_eq!(machine.read("holds"), "by-hand\none\n");
}

/// Each format's repository file, on a system that uses it.
#[cfg(target_os = "linux")]
const REPOSITORY_FILES: [(&str, &str, &str); 4] = [
    ("deb", FEDORA, "etc/apt/sources.list.d/artcraft.sources"),
    ("rpm", FEDORA, "etc/yum.repos.d/artcraft.repo"),
    ("rpm", SUSE, "etc/zypp/repos.d/artcraft.repo"),
    ("arch", FEDORA, "etc/pacman.d/artcraft.conf"),
];

/// A machine with the packages `one`, `two` and `by-hand`, the last one held by hand, whose dnf and
/// zypper keep their locks where its apt-mark does.
#[cfg(target_os = "linux")]
fn machine_with_a_hold_by_hand(os_release: &str) -> Machine {
    let machine = Machine::new(os_release);
    let locks = r#"case "$3" in
list) cat "$root/holds" ;;
locks) sed 's/.*/1 | & | package/' "$root/holds" ;;
add | addlock) echo "$4" >> "$root/holds" ;;
delete | removelock) grep -vxF -- "$4" "$root/holds" > "$root/left"; mv "$root/left" "$root/holds" ;;
esac"#;
    machine.tool("dnf", locks);
    machine.tool("zypper", locks);
    for package in ["one", "two", "by-hand"] {
        std::fs::write(machine.path(&format!("version-{package}")), "1\n").unwrap();
    }
    std::fs::write(machine.path("holds"), "by-hand\n").unwrap();
    std::fs::write(machine.path("etc/pacman.conf"), "[options]\nIgnorePkg = by-hand\n[core]\nInclude = mirrorlist\n").unwrap();
    machine
}

/// The packages held for `format`, in order.
#[cfg(target_os = "linux")]
fn held(machine: &Machine, format: &str) -> Vec<String> {
    let text = if format == "arch" { machine.read("etc/pacman.conf") } else { machine.read("holds") };
    let prefix = if format == "arch" { "IgnorePkg = " } else { "" };
    let mut held: Vec<String> = text.lines().filter_map(|line| line.strip_prefix(prefix)).map(str::to_string).collect();
    held.sort();
    held
}

#[cfg(target_os = "linux")]
#[trial]
fn apps_pinned_earlier_are_held_when_the_repository_is_added() {
    for (format, os, repository) in REPOSITORY_FILES {
        let machine = machine_with_a_hold_by_hand(os);
        // `gone` was removed, and dpkg still knows it. `missing` was never there.
        if format == "deb" {
            std::fs::write(machine.path("version-gone"), "1\n").unwrap();
            std::fs::write(machine.path("status-gone"), "config-files\n").unwrap();
        }
        assert_eq!(machine.run(&[format, "stay:one", "free", "true"]), 0);
        assert_eq!(held(&machine, format), ["by-hand"], "{format} {os}: nothing is held without the repository");

        assert_eq!(machine.run(&[format, "move:one two gone missing by-hand", "free", "true"]), 0);
        assert!(machine.path(repository).exists(), "{format} {os}");
        assert_eq!(held(&machine, format), ["by-hand", "one", "two"], "{format} {os}");
        let marker = |package: &str| machine.path(&format!("var/lib/artcraft/held/{format}-{package}")).exists();
        assert_eq!(["one", "two", "gone", "missing", "by-hand"].map(marker), [true, true, false, false, false], "{format} {os}");

        // They are released like the hold of a version that was picked.
        assert_eq!(machine.run(&[format, "stay", "remove", "/bin/sh", "-c", "true", "sh", "one", "by-hand"]), 0);
        assert_eq!(held(&machine, format), ["by-hand", "two"], "{format} {os}");
        assert!(!marker("one"), "{format} {os}");
    }
    let machine = machine_with_a_hold_by_hand(FEDORA);
    assert_eq!(machine.run(&["deb", "move:one", "free", "true"]), 0);
    assert_eq!(machine.run(&["deb", "move", "free", "true", "/x/one_2.deb"]), 0);
    assert_eq!(held(&machine, "deb"), ["by-hand"], "an update releases the hold once the pin is gone");
}

#[cfg(target_os = "linux")]
#[trial]
fn an_app_pinned_earlier_that_cannot_be_held_keeps_the_repository_out() {
    for (format, os, repository) in REPOSITORY_FILES {
        let machine = machine_with_a_hold_by_hand(os);
        // The marker can't be written, because a folder is in its place.
        let marker = machine.path(&format!("var/lib/artcraft/held/{format}-two"));
        std::fs::create_dir_all(&marker).unwrap();
        let update = [format, "move:one two", "free", "true"];
        let output = machine.command(&update).output().unwrap();
        assert!(output.status.success(), "{format} {os}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Couldn't keep two at its version"), "{format} {os}: {output:?}");
        assert!(!machine.path(repository).exists(), "{format} {os}");
        assert_eq!(held(&machine, format), ["by-hand"], "{format} {os}: the hold on one is released again");
        assert!(!machine.path(&format!("var/lib/artcraft/held/{format}-one")).exists(), "{format} {os}");

        // The package tool can't say whether they are installed.
        std::fs::remove_dir(&marker).unwrap();
        std::fs::write(machine.path("fail-query"), "").unwrap();
        let output = machine.command(&update).output().unwrap();
        assert!(output.status.success(), "{format} {os}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Couldn't read which pinned apps are installed"), "{format} {os}: {output:?}");
        assert!(!machine.path(repository).exists(), "{format} {os}");
        assert_eq!(held(&machine, format), ["by-hand"], "{format} {os}");

        // The next install tries again.
        std::fs::remove_file(machine.path("fail-query")).unwrap();
        assert_eq!(machine.run(&update), 0);
        assert!(machine.path(repository).exists(), "{format} {os}");
        assert_eq!(held(&machine, format), ["by-hand", "one", "two"], "{format} {os}");
    }
    // The package tool itself refuses.
    let machine = machine_with_a_hold_by_hand(FEDORA);
    std::fs::write(machine.path("fail-hold"), "").unwrap();
    assert_eq!(machine.run(&["deb", "move:one", "free", "true"]), 0);
    assert!(!machine.path("etc/apt/sources.list.d/artcraft.sources").exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn holds_stay_when_another_run_adds_the_repository_first() {
    let machine = machine_with_a_hold_by_hand(FEDORA);
    let script = machine.path("script");
    std::fs::write(&script, &machine.script).unwrap();
    // The other run finds `one` held already, and adds the repository.
    let hold = format!(
        r#"case "$1" in
showhold) cat "$root/holds" ;;
hold) echo "$2" >> "$root/holds"; /bin/sh "{}" deb "move:one" free true ;;
unhold) grep -vxF -- "$2" "$root/holds" > "$root/left"; mv "$root/left" "$root/holds" ;;
esac"#,
        script.display()
    );
    machine.tool("apt-mark", &hold);
    assert_eq!(machine.run(&["deb", "move:one", "free", "true"]), 0);
    assert!(machine.path("etc/apt/sources.list.d/artcraft.sources").exists());
    assert_eq!(held(&machine, "deb"), ["by-hand", "one"]);
    assert!(machine.path("var/lib/artcraft/held/deb-one").exists());
}

#[cfg(target_os = "linux")]
#[trial]
fn apps_pinned_earlier_are_not_held_when_no_repository_is_added() {
    for (format, os, repository) in REPOSITORY_FILES {
        // A file of someone's own is in its place.
        let machine = machine_with_a_hold_by_hand(os);
        std::fs::write(machine.path(repository), "a mirror\n").unwrap();
        assert_eq!(machine.run(&[format, "move:one", "free", "true"]), 0);
        assert_eq!(machine.read(repository), "a mirror\n", "{format} {os}");
        assert_eq!(held(&machine, format), ["by-hand"], "{format} {os}");
        assert!(!machine.path(&format!("var/lib/artcraft/held/{format}-one")).exists(), "{format} {os}");

        // Someone took it out.
        std::fs::remove_file(machine.path(repository)).unwrap();
        assert_eq!(machine.run(&[format, "move:one", "free", "true"]), 0);
        assert!(!machine.path(repository).exists(), "{format} {os}");
        assert_eq!(held(&machine, format), ["by-hand"], "{format} {os}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_pacman_key_that_cannot_be_signed_leaves_the_repository_out_until_the_next_install() {
    let machine = Machine::new(FEDORA);
    std::fs::write(machine.path("etc/pacman.d/mirrorlist"), "Server = https://mirror.example/$repo/os/$arch\n").unwrap();
    machine.tool("pacman-key", r#"[ "$1" != --lsign-key ]"#);
    let installed = machine.path("installed");
    let update = ["arch", "move", "free", "touch", installed.to_str().unwrap()];
    let before = machine.etc();
    assert_eq!(machine.run(&update), 0);
    assert!(installed.exists());
    assert_eq!(machine.etc(), before);

    machine.tool("pacman-key", "exit 0");
    assert_eq!(machine.run(&update), 0);
    assert!(machine.path("etc/pacman.d/artcraft.conf").exists());
    assert!(machine.read("etc/pacman.conf").contains("/etc/pacman.d/artcraft.conf"));
}

#[cfg(target_os = "linux")]
#[trial]
fn a_pacman_conf_changed_in_the_meantime_keeps_that_change() {
    let machine = Machine::new(FEDORA);
    std::fs::write(machine.path("edits"), "").unwrap();
    let before = machine.read("etc/pacman.conf");
    assert_eq!(machine.run(&["arch", "move", "free", "true"]), 0);
    assert_eq!(machine.read("etc/pacman.conf"), format!("{before}# edited\n"));
    // The next update finishes the setup.
    std::fs::remove_file(machine.path("edits")).unwrap();
    assert_eq!(machine.run(&["arch", "move", "free", "true"]), 0);
    let include = format!("Include = {}\n", machine.path("etc/pacman.d/artcraft.conf").display());
    assert_eq!(machine.read("etc/pacman.conf"), format!("{before}# edited\n{include}"));
}

#[cfg(target_os = "linux")]
#[trial]
fn a_system_bundle_accepts_only_the_target_apps_already_installed_error() {
    let script = crate::repo::SYSTEM_FLATPAK_SCRIPT;
    let dir = tempfile::tempdir().unwrap();
    let flatpak = dir.path().join("flatpak");
    for (reason, expected) in [(ALREADY_THERE, 0), ("ai.storyteller.other already installed", 1), ("Invalid checksum", 1)] {
        // 126 is pkexec's own status for a dismissed prompt, so the script doesn't pass it on.
        write_program(&flatpak, &format!("echo 'error: {reason}' >&2\nexit 126"));
        let args = [script, flatpak.to_str().unwrap(), "--system", "ref", "", "ai.storyteller.soundcraft", "/x.flatpak"];
        let (status, out) = run_repo_script(script, &args);
        assert_eq!(status, Some(expected));
        assert_eq!(out.trim() == "ARTCRAFT-BUNDLE", expected == 0);
    }
}

/// A stand-in `flatpak` for the system migration script, for an app installed from a bundle:
/// `remotes` and `remote-ls` print the given text, `remote-add` adds the row `added` to the first,
/// `info --show-origin` names the remote installed from last (`install --reinstall -y
/// --noninteractive <remote> <ref>`), and every call is logged.
#[cfg(target_os = "linux")]
struct SystemFlatpak<'a> {
    version: &'a str,
    reference: &'a str,
    origin: &'a str,
    remotes: &'a str,
    added: &'a str,
    remote_add_fails: bool,
    listing: &'a str,
    remote_install_fails: bool,
}

#[cfg(target_os = "linux")]
impl Default for SystemFlatpak<'_> {
    fn default() -> Self {
        Self {
            version: "Flatpak 1.17.1",
            reference: "app/ai.storyteller.texturecraft/x86_64/stable",
            origin: "texturecraft-origin\n",
            remotes: "",
            added: "artcraft-oci\\toci+https://getartcraft.com\\n",
            remote_add_fails: false,
            listing: "app/ai.storyteller.texturecraft/x86_64/stable\\t0.7.4\\t0123456789abcdef\\n",
            remote_install_fails: false,
        }
    }
}

#[cfg(target_os = "linux")]
impl SystemFlatpak<'_> {
    fn write(&self, dir: &Path) -> PathBuf {
        let script = dir.join("flatpak");
        let Self { version, remotes, added, remote_add_fails, listing, remote_install_fails, .. } = self;
        write_program(
            &script,
            &format!(
                r#"dir="{dir}"
echo "$*" >> "$dir/calls"
[ "$1" != --version ] || {{ echo "{version}"; exit; }}
shift
case "$1" in
remotes) printf '{remotes}'; cat "$dir/added" ;;
remote-add) printf '{added}' > "$dir/added"; exit {add_exit} ;;
remote-ls) printf '{listing}' ;;
install) case "$*" in
    *--bundle*) echo bundle-origin > "$dir/origin" ;;
    *) readlink "/proc/$$/fd/2" > "$dir/output"; {fail}; echo "$5" > "$dir/origin" ;;
    esac ;;
info) case "$2" in
    --show-origin) cat "$dir/origin" ;;
    --show-commit) echo c885f856ce0c7c74 ;;
    *) printf 'Commit: c885f856ce0c7c74\nAlt-id: 0123456789abcdef\n' ;;
    esac ;;
esac"#,
                dir = dir.display(),
                fail = if *remote_install_fails { "exit 1" } else { "true" },
                add_exit = i32::from(*remote_add_fails),
            ),
        );
        std::fs::write(dir.join("origin"), self.origin).unwrap();
        std::fs::write(dir.join("added"), "").unwrap();
        script
    }

    /// Runs the script for release `version`. Returns what it says happened and the calls.
    fn update(&self, version: &str) -> (String, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let flatpak = self.write(dir.path());
        let script = crate::repo::SYSTEM_FLATPAK_SCRIPT;
        let args = [script, flatpak.to_str().unwrap(), "--system", self.reference, version, "ai.storyteller.texturecraft", "/x.flatpak"];
        let (code, out) = run_repo_script(script, &args);
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(code, Some(0), "{calls}");
        (out.trim().to_string(), calls.lines().map(str::to_string).collect())
    }
}

#[cfg(target_os = "linux")]
const BUNDLE_CALL: &str = "--system install -y --noninteractive --reinstall --bundle /x.flatpak";

#[cfg(target_os = "linux")]
#[trial]
fn a_system_bundle_moves_onto_the_remote_only_when_it_has_the_version() {
    let new = SystemFlatpak::default;
    let (out, calls) = SystemFlatpak { remotes: "flathub\\thttps://dl.flathub.org/repo/\\n", ..new() }.update("0.7.4");
    assert_eq!(out, "ARTCRAFT-MIGRATED", "{calls:?}");
    assert!(calls.iter().any(|c| c.starts_with("--system remote-add --from artcraft-oci ")), "{calls:?}");
    assert!(calls.iter().any(|c| c == "--system install --reinstall -y --noninteractive artcraft-oci app/ai.storyteller.texturecraft/x86_64/stable"));
    assert!(!calls.iter().any(|c| c.contains("--bundle")));

    // The remote lags behind the release: the remote it added is taken back, and the bundle goes in.
    // So does an install from the remote that fails (a signature that doesn't verify) or that puts
    // another commit in place than the one that was checked.
    let lagging = SystemFlatpak { listing: "app/ai.storyteller.texturecraft/x86_64/stable\\t0.7.3\\n", ..new() };
    let changed = SystemFlatpak { listing: "app/ai.storyteller.texturecraft/x86_64/stable\\t0.7.4\\tfedcba9876543210\\n", ..new() };
    for flatpak in [lagging, changed, SystemFlatpak { remote_install_fails: true, ..new() }] {
        let (out, calls) = flatpak.update("0.7.4");
        assert_eq!(out, "ARTCRAFT-BUNDLE", "{calls:?}");
        assert_eq!(calls[calls.len() - 2..], [BUNDLE_CALL, "--system remote-delete artcraft-oci"]);
    }

    // A remote someone added under another name is used as it is.
    let (out, calls) = SystemFlatpak { remotes: "mine\\toci+https://getartcraft.com/\\n", ..new() }.update("0.7.4");
    assert_eq!(out, "ARTCRAFT-MIGRATED", "{calls:?}");
    assert!(!calls.iter().any(|c| c.contains("remote-add")));
    assert!(calls.iter().any(|c| c.ends_with("install --reinstall -y --noninteractive mine app/ai.storyteller.texturecraft/x86_64/stable")));

    // The name is taken by another repository: it's left alone, and the bundle goes in.
    let (out, calls) = SystemFlatpak { remotes: "artcraft-oci\\thttps://example.com/repo/\\n", ..new() }.update("0.7.4");
    assert_eq!(out, "ARTCRAFT-BUNDLE");
    assert!(!calls.iter().any(|c| c.contains("remote-add") || c.contains("remote-ls")));

    // Another program adds the remote between the listing and the script's own remote-add. Another
    // repository isn't used, the ArtCraft one is, and neither is taken back.
    let raced = || SystemFlatpak { remote_add_fails: true, ..new() };
    let (out, calls) = SystemFlatpak { added: "artcraft-oci\\thttps://example.com/repo/\\n", ..raced() }.update("0.7.4");
    assert_eq!(out, "ARTCRAFT-BUNDLE");
    assert!(!calls.iter().any(|c| c.contains("remote-ls") || c.contains("remote-delete")), "{calls:?}");
    assert_eq!(raced().update("0.7.4").0, "ARTCRAFT-MIGRATED");
    let (out, calls) = SystemFlatpak { remote_install_fails: true, ..raced() }.update("0.7.4");
    assert_eq!((out.as_str(), calls.last().unwrap().as_str()), ("ARTCRAFT-BUNDLE", BUNDLE_CALL));
}

#[cfg(target_os = "linux")]
#[trial]
fn only_a_stable_system_bundle_for_the_target_app_can_move() {
    let stable = SystemFlatpak::default();
    for (reference, origin) in [
        ("app/ai.storyteller.texturecraft/x86_64/beta", stable.origin),
        ("app/ai.storyteller.photocraft/x86_64/stable", stable.origin),
        (stable.reference, "flathub\n"),
    ] {
        let listing = format!("{reference}\\t0.7.4\\t0123456789abcdef\\n");
        let (out, calls) = SystemFlatpak { reference, origin, listing: &listing, ..SystemFlatpak::default() }.update("0.7.4");
        assert_eq!(out, "ARTCRAFT-BUNDLE", "{calls:?}");
        assert!(calls.iter().filter(|call| call.starts_with("--system install ")).map(String::as_str).eq([BUNDLE_CALL]), "{calls:?}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn only_a_bundle_shared_by_everyone_is_updated_as_root() {
    let installed = |source, externally_managed, installation: Option<&str>| Installed {
        version: None,
        source,
        location: "ai.storyteller.photocraft".into(),
        package: Some("ai.storyteller.photocraft".into()),
        externally_managed,
        origin: None,
        installation: installation.map(str::to_string),
    };
    let flatpak = InstallSource::Flatpak;
    for (existing, expected) in [
        (installed(flatpak, false, Some("system")), Some("--system")),
        (installed(flatpak, false, Some("extra")), Some("--installation=extra")),
        (installed(flatpak, false, Some("user")), None),
        (installed(flatpak, false, None), None),
        (installed(flatpak, true, Some("system")), None),
        (installed(InstallSource::Deb, false, Some("system")), None),
    ] {
        assert_eq!(linux::shared_installation(&existing).as_deref(), expected, "{existing:?}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn flatpak_uninstall_uses_only_the_known_installation() {
    assert_eq!(linux::flatpak_uninstall_scopes(Some("user")), ["--user"]);
    assert_eq!(linux::flatpak_uninstall_scopes(Some("system")), ["--system"]);
    assert_eq!(linux::flatpak_uninstall_scopes(Some("work")), ["--installation=work"]);
    assert_eq!(linux::flatpak_uninstall_scopes(None), ["--user", "--system"]);
}

#[cfg(target_os = "linux")]
#[trial]
fn the_system_flatpak_script_reports_its_result_on_its_own_line() {
    assert_eq!(linux::system_flatpak_result("Installing\nARTCRAFT-MIGRATED\n"), Ok(true));
    assert_eq!(linux::system_flatpak_result("ARTCRAFT-BUNDLE\n"), Ok(false));
    for output in ["", "Installed ARTCRAFT-MIGRATED\n", "Done\n"] {
        assert!(linux::system_flatpak_result(output).is_err(), "{output:?}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_system_bundle_moves_only_when_flatpak_checks_its_signatures() {
    for version in ["Flatpak 1.16.6", "Flatpak 1.17.0", "Flatpak 1.17", "Flatpak 0.99.9", "unknown", "Flatpak 1.18.6 extra", "text 1.18.6"] {
        let (out, calls) = SystemFlatpak { version, ..SystemFlatpak::default() }.update("0.7.4");
        assert_eq!((out.as_str(), &calls[..]), ("ARTCRAFT-BUNDLE", &["--version".to_string(), BUNDLE_CALL.into()][..]), "{version}");
    }
    for version in ["Flatpak 1.18.0", "Flatpak 2.0.0"] {
        assert_eq!(SystemFlatpak { version, ..SystemFlatpak::default() }.update("0.7.4").0, "ARTCRAFT-MIGRATED", "{version}");
    }
}

#[cfg(target_os = "linux")]
#[trial]
fn a_stopped_system_update_takes_its_remote_back_and_never_leaves_the_app_between() {
    let run = |step: &str| {
        let dir = tempfile::tempdir().unwrap();
        let flatpak = SystemFlatpak::default().write(dir.path());
        let stops = dir.path().join("stops");
        write_program(&stops, &format!("case \"$2\" in {step}) kill -TERM $PPID ;; esac\nexec \"{}\" \"$@\"", flatpak.display()));
        let script = crate::repo::SYSTEM_FLATPAK_SCRIPT;
        let app = ["app/ai.storyteller.texturecraft/x86_64/stable", "0.7.4", "ai.storyteller.texturecraft", "/x.flatpak"];
        let mut args = vec![script, stops.to_str().unwrap(), "--system"];
        args.extend(app);
        let (code, out) = run_repo_script(script, &args);
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        (code, out, calls.lines().last().unwrap().to_string(), calls.contains("--bundle"))
    };
    let taken_back = "--system remote-delete artcraft-oci".to_string();
    assert_eq!(run("remote-add"), (Some(1), String::new(), taken_back, false));
    let (code, out, last, bundle) = run("install");
    assert_eq!((code, out.as_str(), bundle), (Some(0), "ARTCRAFT-MIGRATED\n", false), "{last}");
}

#[cfg(target_os = "linux")]
#[trial]
fn an_app_left_on_the_remote_does_not_count_as_already_installed() {
    let dir = tempfile::tempdir().unwrap();
    // The remote puts another commit in place than the one it listed.
    let listing = "app/ai.storyteller.texturecraft/x86_64/stable\\t0.7.4\\tfedcba9876543210\\n";
    let flatpak = SystemFlatpak { listing, ..SystemFlatpak::default() }.write(dir.path());
    let script = crate::repo::SYSTEM_FLATPAK_SCRIPT;
    let bundle_fails = dir.path().join("bundle-fails");
    let run = |origin: &str| {
        let left = dir.path().join("origin");
        write_program(
            &bundle_fails,
            &format!(
                "case \"$*\" in *--bundle*) echo {origin} > \"{}\"; echo 'error: ai.storyteller.texturecraft already installed' >&2; exit 1 ;; esac\nexec \"{}\" \"$@\"",
                left.display(),
                flatpak.display()
            ),
        );
        std::fs::write(&left, "texturecraft-origin\n").unwrap();
        let reference = SystemFlatpak::default().reference;
        let args = [script, bundle_fails.to_str().unwrap(), "--system", reference, "0.7.4", "ai.storyteller.texturecraft", "/x.flatpak"];
        run_repo_script(script, &args)
    };
    assert_eq!(run("artcraft-oci"), (Some(1), String::new()));
    assert_eq!(run("texturecraft-origin"), (Some(0), "ARTCRAFT-BUNDLE\n".into()));
}

/// Flatpak's authenticator, which the private bus starts, stays after it. With the app's pipe as its
/// output, the app would wait for it.
#[cfg(target_os = "linux")]
#[trial]
fn what_the_private_bus_starts_does_not_get_the_apps_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let flatpak = SystemFlatpak::default().write(dir.path());
    let script = crate::repo::SYSTEM_FLATPAK_SCRIPT;
    let bus = dir.path().join("dbus-run-session");
    let run = |bus_script: &str| {
        write_program(&bus, bus_script);
        let path = format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap());
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", script, "sh", script]).arg(&flatpak);
        command.args(["--system", "app/ai.storyteller.texturecraft/x86_64/stable", "0.7.4", "ai.storyteller.texturecraft", "/x.flatpak"]);
        command.env("PATH", path).env("TMPDIR", dir.path()).env_remove("DBUS_SESSION_BUS_ADDRESS").env_remove("ARTCRAFT_BUS");
        let output = command.output().unwrap();
        (output.status.code(), String::from_utf8(output.stdout).unwrap())
    };
    assert_eq!(run(r#"shift; "$@""#), (Some(0), "ARTCRAFT-MIGRATED\n".into()));
    let output = std::fs::read_to_string(dir.path().join("output")).unwrap();
    assert!(output.starts_with(dir.path().to_str().unwrap()), "{output}");

    // A bus that can't start leaves the script to go on without one, and another failure ends it.
    std::fs::write(dir.path().join("origin"), "texturecraft-origin\n").unwrap();
    assert_eq!(run("exit 127"), (Some(0), "ARTCRAFT-MIGRATED\n".into()));
    assert_eq!(run("exit 1"), (Some(1), String::new()));
}

#[cfg(target_os = "linux")]
#[trial]
fn the_system_flatpak_step_runs_as_root_on_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let flatpak = SystemFlatpak::default().write(dir.path());
    let bundle = checked_download(dir.path().join("app.flatpak"), "checked");
    let app = ["--installation=extra", "app/a/x86_64/stable", "", "a"];
    let sandbox = linux::system_flatpak_args(None, &flatpak, app, &bundle);
    // `env` in place of pkexec runs the command as this user.
    let host = linux::system_flatpak_args(Some(Path::new("/usr/bin/env")), &flatpak, app, &bundle);
    assert_eq!(sandbox[..3], ["flatpak-spawn", "--host", "pkexec"]);
    assert_eq!(sandbox[3..], host[1..]);
    let run = || std::process::Command::new(&host[0]).args(&host[1..]).output().unwrap();
    let output = run();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "ARTCRAFT-BUNDLE\n");
    let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
    assert!(calls.starts_with("--installation=extra install ") && calls.trim_end().ends_with("/app.flatpak"), "{calls}");
    assert!(!calls.contains(bundle.file.to_str().unwrap()), "the copy goes in: {calls}");

    // A bundle that changed after its check isn't installed.
    std::fs::write(&bundle.file, "changed").unwrap();
    let output = run();
    assert_eq!(linux::flatpak_bundle_error(&output), root_outcome(Some(CHANGED)));
    assert_eq!(std::fs::read_to_string(dir.path().join("calls")).unwrap(), calls);
}

#[cfg(target_os = "linux")]
#[trial]
fn with_the_move_switched_off_a_system_bundle_goes_in_without_touching_remotes() {
    assert_eq!(SystemFlatpak::default().update(""), ("ARTCRAFT-BUNDLE".to_string(), vec![BUNDLE_CALL.to_string()]));
}

/// The file Windows Installer opens is the one that was checked: it can't be changed, moved or
/// removed while it is held, and its path doesn't go through a junction that could be changed.
#[cfg(windows)]
#[trial]
fn a_checked_msi_stays_the_same_file_while_it_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("downloads");
    let download = checked_download(folder.join("app.msi"), "package");
    let link = dir.path().join("junction");
    let made = std::process::Command::new("cmd.exe").args(["/C", "mklink", "/J"]).arg(&link).arg(&folder).status().unwrap();
    assert!(made.success());
    let msi = windows::HeldMsi::open(&link.join("app.msi"), &download.sha256).unwrap();
    assert_eq!(msi.path(), msi_path(&download.file).unwrap());
    assert_eq!(std::fs::read(&download.file).unwrap(), b"package");
    assert!(std::fs::write(&download.file, "other").is_err());
    assert!(std::fs::remove_file(&download.file).is_err());
    assert!(std::fs::rename(&download.file, folder.join("old.msi")).is_err());
    assert!(std::fs::rename(&folder, dir.path().join("moved")).is_err());
    drop(msi);
    std::fs::write(&download.file, "other").unwrap();
    assert_eq!(windows::HeldMsi::open(&download.file, &download.sha256).unwrap_err(), CHANGED_ERROR);
}

#[cfg(windows)]
#[trial]
fn an_msi_changed_after_its_check_is_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let download = checked_download(dir.path().join("app.msi"), "package");
    let run = || windows::run_msi(&download, None, &Stop::default(), &mut |_| {});
    let writer = std::fs::File::options().write(true).open(&download.file).unwrap();
    let error = run().unwrap_err();
    assert!(error.contains("couldn't read"), "another program can still write the file: {error}");
    drop(writer);
    std::fs::write(&download.file, "other").unwrap();
    assert_eq!(run(), Err(CHANGED_ERROR.into()));
    assert!(!msi_log(&download.file).exists(), "the installer writes its log when it starts");
}

/// Windows Installer can open a package that is held. The file isn't a real package, which is error
/// 1620; a package it can't open is another error.
#[cfg(windows)]
#[trial]
fn windows_installer_opens_a_held_msi() {
    use std::os::windows::fs::OpenOptionsExt;
    const NOT_A_PACKAGE: i32 = 1620;
    let dir = tempfile::tempdir().unwrap();
    let download = checked_download(dir.path().join("app.msi"), "package");
    let msi = windows::HeldMsi::open(&download.file, &download.sha256).unwrap();
    let error = windows::reinstall_with_ui(&msi, &[], None, true).unwrap_err();
    assert!(error.contains(&format!("error {NOT_A_PACKAGE}")), "{error}");
    drop(msi);
    let _unshared = std::fs::File::options().read(true).share_mode(0).open(&download.file).unwrap();
    let status = reinstall_command_ui(Path::new("msiexec.exe"), &download.file, &[], true).unwrap().status().unwrap();
    assert_ne!(status.code(), Some(NOT_A_PACKAGE));
}
