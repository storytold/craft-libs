//! The facts from made-up answers of each system, and the time limit.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use super::computer::{Firmware, binary_flag, container, translated_flag, virtual_machine};
use super::desktop::{Answer, desktop, portal_error, portal_versions, session};
use super::displays::{flipped, intersection, merged, millihertz, mode_rate, percent};
use super::fact::Slot;
#[cfg(unix)]
use super::folder::resolved;
use super::folder::{Volume, file_system, folder_facts, linux_mount};
use super::package::{flatpak_permissions, kind, missing_programs};
use super::probe::{Os, Probe, read_limited, short_line};
use super::*;

/// Long enough for a thread that has an answer to give it, also on a busy computer.
const PATIENT: Duration = Duration::from_secs(120);

/// A made-up system.
#[derive(Default)]
struct Made {
    exe: &'static str,
    vars: &'static [(&'static str, &'static str)],
    files: &'static [(&'static str, &'static str)],
}

impl Probe for Made {
    fn var(&self, name: &str) -> Option<String> {
        self.vars.iter().find(|(var, _)| *var == name).map(|(_, value)| (*value).to_owned())
    }

    fn read(&self, path: &str) -> Option<String> {
        self.files.iter().find(|(file, _)| *file == path).map(|(_, text)| (*text).to_owned())
    }

    fn exists(&self, path: &str) -> bool {
        self.files.iter().any(|(file, _)| *file == path)
    }

    fn is_program(&self, path: &str) -> bool {
        self.read(path).is_some_and(|text| text == "program")
    }

    fn exe(&self) -> Option<String> {
        (!self.exe.is_empty()).then(|| self.exe.to_owned())
    }
}

fn local_folder() -> FolderFacts {
    FolderFacts {
        place: Some(Place::Local),
        file_system: Some("ext4"),
        read_only: Some(false),
        free_mib: Some(1),
        not_downloaded: None,
        access_denied: false,
    }
}

/// A folder that never answers holds one thread: the first question runs out of time, the second is not asked, and the
/// next one after the answer is asked again.
#[test]
fn a_folder_that_never_answers_is_asked_once() {
    let reader = FactReader::new().with_limit(Duration::from_millis(1));
    let (answer, waiting) = mpsc::channel::<()>();
    let (ended, end) = mpsc::channel::<()>();
    let stuck = move || {
        let _ended = ended;
        waiting.recv().ok().map(|()| local_folder())
    };
    assert_eq!(reader.folder_with(stuck), Fact::NotAnswered);

    let (asked, second) = mpsc::channel::<()>();
    let ask = move || {
        let _ = asked.send(());
        Some(local_folder())
    };
    assert_eq!(reader.clone().with_limit(PATIENT).folder_with(ask), Fact::NotChecked);
    assert!(second.recv().is_err(), "the second question ran");

    answer.send(()).unwrap();
    assert!(end.recv().is_err());
    let reader = reader.with_limit(PATIENT);
    // The slot is free a moment after the question ends.
    let third = loop {
        match reader.folder_with(|| Some(local_folder())) {
            Fact::NotChecked => std::thread::yield_now(),
            fact => break fact,
        }
    };
    assert_eq!(third, Fact::Known(local_folder()));
}

/// A limit beyond what the clock can add does not fail.
#[test]
fn the_longest_time_limit_is_usable() {
    let reader = FactReader::new().with_limit(Duration::MAX);
    assert_eq!(reader.folder_with(|| Some(local_folder())), Fact::Known(local_folder()));
}

#[test]
fn a_taken_slot_stays_busy_until_the_guard_is_dropped() {
    let slot = Slot::default();
    let busy = slot.take().unwrap();
    assert!(slot.take().is_none());
    drop(busy);
    assert!(slot.take().is_some());
}

/// A question that stays open leaves the other facts alone, and one that panics frees its place.
#[test]
fn a_stuck_or_failed_question_does_not_hold_up_the_others() {
    let reader = FactReader::new().with_limit(PATIENT);
    let (_open, waiting) = mpsc::channel::<()>();
    let stuck = reader.slots.package.ask(move || waiting.recv().ok().map(|()| PackageKind::Folder));
    let facts = reader.system(&AppFacts::default());
    if available() {
        assert_eq!(facts.package, Fact::NotChecked);
        assert!(facts.system.known().is_some_and(|system| !system.os.is_empty()));
    }
    let app = AppFacts { package: Some(PackageKind::Portable), ..AppFacts::default() };
    assert_eq!(reader.with_limit(Duration::ZERO).system(&app).package, Fact::Known(PackageKind::Portable));
    drop(stuck);

    let slot = Slot::default();
    let deadline = Instant::now() + PATIENT;
    assert_eq!(slot.ask(|| -> Option<u8> { panic!("a question that fails") }).wait(deadline), Fact::Unknown);
    assert_eq!(slot.ask(|| Some(1)).wait(deadline), Fact::Known(1));
}

#[test]
fn a_fact_without_an_answer_says_so_and_an_unknown_one_is_left_out() {
    let facts =
        SystemFacts { package: Fact::Known(PackageKind::AppImage), portal: Fact::NotAnswered, displays: Fact::NotChecked, ..SystemFacts::default() };
    let json = serde_json::to_value(&facts).unwrap();
    assert_eq!(json, serde_json::json!({ "package": "appImage", "portal": "did not answer", "displays": "not checked" }));
}

#[test]
fn the_package_kind_follows_the_place_of_the_executable() {
    let is = |os, made: Made| kind(os, &made);
    let linux = |exe, vars, files| is(Os::Linux, Made { exe, vars, files });
    assert_eq!(linux("/app/bin/draw", &[], &[("/.flatpak-info", "")]), Some(PackageKind::Flatpak));
    assert_eq!(linux("/snap/draw/12/bin/draw", &[], &[]), Some(PackageKind::Snap));
    assert_eq!(linux("/tmp/.mount_drawAb/usr/bin/draw", &[("APPDIR", "/tmp/.mount_drawAb")], &[]), Some(PackageKind::AppImage));
    // The variables of a terminal that is a Snap or an AppImage itself.
    let inherited = &[("SNAP", "/snap/terminal/3"), ("APPDIR", "/tmp/.mount_term")];
    assert_eq!(linux("/home/ada/draw/draw", inherited, &[]), Some(PackageKind::Folder));
    let release = |text| -> &'static [(&'static str, &'static str)] {
        match text {
            "deb" => &[("/etc/os-release", "NAME=\"Mint\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n")],
            "rpm" => &[("/etc/os-release", "ID=\"opensuse-tumbleweed\"\n")],
            "arch" => &[("/etc/os-release", "ID=cachyos\nID_LIKE=arch\n")],
            _ => &[],
        }
    };
    assert_eq!(linux("/usr/bin/draw", &[], release("deb")), Some(PackageKind::Deb));
    assert_eq!(linux("/usr/bin/draw", &[], release("rpm")), Some(PackageKind::Rpm));
    assert_eq!(linux("/usr/bin/draw", &[], &[("/usr/lib/os-release", "ID=fedora\n")]), Some(PackageKind::Rpm));
    let both = &[("/etc/os-release", "ID=debian\n"), ("/usr/lib/os-release", "ID=fedora\n")];
    assert_eq!(linux("/usr/bin/draw", &[], both), Some(PackageKind::Deb));
    assert_eq!(linux("/opt/draw/draw", &[], release("arch")), Some(PackageKind::ArchPackage));
    assert_eq!(linux("/usr/bin/draw", &[], release("")), Some(PackageKind::SystemPackage));
    assert_eq!(linux("/usr/local/bin/draw", &[], release("deb")), Some(PackageKind::Folder));
    assert_eq!(linux("/nix/store/abc-draw/bin/draw", &[], &[]), Some(PackageKind::Nix));
    assert_eq!(linux("/home/ada/src/target/x86_64-unknown-linux-gnu/release/draw", &[], &[]), Some(PackageKind::OwnBuild));
    assert_eq!(linux("/home/ada/release/draw", &[], &[]), Some(PackageKind::Folder));
    assert_eq!(linux("", &[], &[]), None);

    let mac = |exe, files| is(Os::Mac, Made { exe, files, ..Made::default() });
    let bundle = "/Applications/Draw.app/Contents/MacOS/draw";
    assert_eq!(mac(bundle, &[]), Some(PackageKind::AppBundle));
    assert_eq!(mac(bundle, &[("/Applications/Draw.app/Contents/_MASReceipt/receipt", "")]), Some(PackageKind::AppStore));
    let translocated = "/private/var/folders/x/T/AppTranslocation/1/d/Draw.app/Contents/MacOS/draw";
    assert_eq!(mac(translocated, &[]), Some(PackageKind::TranslocatedAppBundle));
    assert_eq!(mac("/opt/homebrew/bin/draw", &[]), Some(PackageKind::Homebrew));

    let vars = &[("ProgramFiles", r"C:\Program Files"), ("LOCALAPPDATA", r"C:\Users\ada\AppData\Local")];
    let windows = |exe, files| is(Os::Windows, Made { exe, vars, files });
    assert_eq!(windows(r"c:\program files\Draw\draw.exe", &[]), Some(PackageKind::Installer));
    assert_eq!(windows(r"C:\Program Files Extra\draw.exe", &[]), Some(PackageKind::Folder));
    assert_eq!(windows(r"C:\Users\ada\AppData\Local\Programs\Draw\draw.exe", &[]), Some(PackageKind::Installer));
    assert_eq!(windows(r"D:\Draw\draw.exe", &[("D:/Draw/portable.txt", "")]), Some(PackageKind::Portable));
    assert_eq!(windows(r"C:\Program Files\WindowsApps\Draw_1\draw.exe", &[]), Some(PackageKind::StorePackage));
    assert_eq!(windows(r"C:\Users\ada\scoop\apps\draw\current\draw.exe", &[]), Some(PackageKind::Scoop));
    assert_eq!(windows(r"C:\src\target\debug\draw.exe", &[]), Some(PackageKind::OwnBuild));
}

/// The permissions name well-known folders only.
#[test]
fn flatpak_permissions_hide_the_folders_of_the_user() {
    let info = "[Application]\nname=org.example.Draw\n[Context]\nshared=network;ipc;\nsockets=x11;wayland;made-up;\ndevices=dri;\n\
                filesystems=xdg-documents/Secret Client:ro;/home/ada/Work;home;!host;!xdg-documents/Secret Client;!/home/ada/Work;~/Private;/mnt/two;\n\
                [Instance]\napp-path=/home/ada/x\n";
    let permissions = flatpak_permissions(info);
    let expected = [
        "shared: network",
        "shared: ipc",
        "sockets: x11",
        "sockets: wayland",
        "devices: dri",
        "filesystems: part of xdg-documents (ro)",
        "filesystems: other folder",
        "filesystems: home",
        "filesystems: not host",
        "filesystems: not part of xdg-documents",
        "filesystems: not other folder",
        "filesystems: part of home",
    ];
    assert_eq!(permissions, expected);
    assert_eq!(flatpak_permissions("[Context]\nfilesystems=/a\\;home;\n"), ["filesystems: other folder"]);
    assert_eq!(flatpak_permissions("[Context]\nfilesystems=/a\\\\;home;\n"), ["filesystems: other folder", "filesystems: home"]);
}

#[test]
fn printing_programs_are_looked_for_in_absolute_folders_of_the_path() {
    let files = &[("/usr/bin/lp", "program"), ("bin/lpstat", "program"), ("/usr/bin/lpoptions", "a file that does not run")];
    let made = Made { vars: &[("PATH", "bin::/usr/bin")], files, ..Made::default() };
    assert_eq!(missing_programs(&made), ["lpstat", "lpoptions"]);
}

#[test]
fn a_system_file_over_the_limit_is_left_out() {
    assert_eq!(read_limited(&b"abc"[..], 3).as_deref(), Some("abc"));
    assert_eq!(read_limited(&b"abcd"[..], 3), None);
}

#[test]
fn the_mac_translation_flag_distinguishes_unknown_from_false() {
    assert_eq!([None, Some(0), Some(1), Some(2), Some(-1)].map(translated_flag), [Some(false), Some(false), Some(true), None, None]);
}

fn firmware(vendor: &str, name: &str, version: &str) -> Firmware {
    let text = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    Firmware { vendor: text(vendor), name: text(name), version: text(version) }
}

#[test]
fn the_computer_model_leaves_out_what_the_maker_did_not_fill_in() {
    let model = |vendor, name, version| firmware(vendor, name, version).model();
    assert_eq!(model("LENOVO", "20XW0026GE", "ThinkPad X1 Carbon Gen 9").as_deref(), Some("LENOVO ThinkPad X1 Carbon Gen 9 20XW0026GE"));
    assert_eq!(model("HP", "HP ZBook Studio G8", "SBKPF").as_deref(), Some("HP ZBook Studio G8"));
    assert_eq!(model("Dell Inc.", "XPS 15 9520", "").as_deref(), Some("Dell Inc. XPS 15 9520"));
    assert_eq!(model("", "Mac14,7", "").as_deref(), Some("Mac14,7"));
    assert_eq!(model("To Be Filled By O.E.M.", "To Be Filled By O.E.M.", ""), None);
    assert_eq!(short_line("a\n b\0c").as_deref(), Some("a b c"));
    assert!(short_line(&"x".repeat(500)).is_some_and(|line| line.len() < 500));
}

#[test]
fn a_virtual_machine_is_told_by_its_firmware_or_the_hypervisor_flag() {
    assert_eq!([0, 1, 2, -1].map(binary_flag), [Some(false), Some(true), None, None]);
    let none = Made::default();
    let named = |vendor, name| virtual_machine(Os::Windows, &firmware(vendor, name, ""), None, &none);
    assert_eq!(named("VMware, Inc.", "VMware Virtual Platform"), Some(VirtualMachine::VMware));
    assert_eq!(named("innotek GmbH", "VirtualBox"), Some(VirtualMachine::VirtualBox));
    assert_eq!(named("Microsoft Corporation", "Virtual Machine"), Some(VirtualMachine::HyperV));
    assert_eq!(named("Microsoft Corporation", "Surface Pro 9"), Some(VirtualMachine::NotDetected));
    assert_eq!(named("", ""), None);

    let mac = |present| virtual_machine(Os::Mac, &firmware("", "Mac14,7", ""), Some(present), &none);
    assert_eq!((mac(true), mac(false)), (Some(VirtualMachine::Other), Some(VirtualMachine::NotDetected)));

    let linux = |files| virtual_machine(Os::Linux, &firmware("Example", "Server", ""), None, &Made { files, ..Made::default() });
    assert_eq!(linux(&[("/proc/cpuinfo", "processor : 0\nflags\t\t: fpu hypervisor sse\n")]), Some(VirtualMachine::Other));
    assert_eq!(linux(&[("/proc/cpuinfo", "processor : 0\nflags\t\t: fpu sse\n")]), Some(VirtualMachine::NotDetected));
    assert_eq!(linux(&[("/proc/sys/kernel/osrelease", "5.15.90.1-microsoft-standard-WSL2\n")]), Some(VirtualMachine::Wsl));
}

#[test]
fn a_container_is_told_by_the_files_that_its_program_leaves() {
    let linux = |files| container(Os::Linux, &Made { files, ..Made::default() });
    assert_eq!(linux(&[("/run/.containerenv", "")]), Some(Container::Podman));
    assert_eq!(linux(&[("/.dockerenv", "")]), Some(Container::Docker));
    assert_eq!(linux(&[("/run/systemd/container", "lxc\n")]), Some(Container::Other));
    assert_eq!(linux(&[("/run/systemd/container", "flatpak\n")]), Some(Container::NotDetected));
    assert_eq!(linux(&[]), Some(Container::NotDetected));
    assert_eq!(container(Os::Mac, &Made::default()), None);
}

#[test]
fn the_app_fills_what_the_display_list_of_the_system_lacks() {
    let area = [0, 0, 1920, 1080];
    let system = DisplayFacts { primary: Some(true), refresh_millihertz: Some(60_000), ..DisplayFacts::new(area, [1920, 1080]) };
    let app = DisplayFacts { scale_percent: Some(150), refresh_millihertz: Some(59_940), ..DisplayFacts::new(area, [1920, 1080]) };
    let other = DisplayFacts::new([1920, 0, 800, 600], [800, 600]);
    let both = merged(Some(vec![system.clone()]), &[other.clone(), app.clone()]).unwrap();
    assert_eq!(both, [DisplayFacts { scale_percent: Some(150), ..system }]);
    assert_eq!(merged(None, std::slice::from_ref(&app)), Some(vec![app.clone()]));
    assert_eq!(merged(Some(Vec::new()), &[]), None);
    // The app's list also stands in for a system that did not answer.
    assert_eq!(with_app_displays(Fact::NotAnswered, std::slice::from_ref(&app)), Fact::Known(vec![app]));
    assert_eq!(with_app_displays(Fact::NotAnswered, &[]), Fact::NotAnswered);
}

/// AppKit measures up from the bottom of the primary screen, so the menu bar is cut from the top.
#[test]
fn the_usable_area_of_a_screen_is_inside_it_with_y_down() {
    let screen = flipped([0.0, 0.0, 1512.0, 982.0], 982.0);
    let usable = flipped([0.0, 70.0, 1512.0, 874.0], 982.0);
    assert_eq!((screen[1], usable[1]), (0, 38));
    assert_eq!(usable[1] + usable[3] + 70, screen[3]);
    // A screen above the primary one has a negative top.
    assert_eq!(flipped([0.0, 982.0, 1920.0, 1080.0], 982.0)[1], -1080);
    assert_eq!((millihertz(59.94), millihertz(0.0), millihertz(f64::NAN)), (Some(59_940), None, None));
    assert_eq!((percent(1.25), percent(0.0)), (Some(125), None));
    for (convert, units) in [(percent as fn(f64) -> Option<u32>, 100.0), (millihertz, 1000.0)] {
        let max = f64::from(u32::MAX);
        assert_eq!(convert(0.4 / units), None);
        assert_eq!(convert(max / units), Some(u32::MAX));
        assert_eq!(convert((max + 1.0) / units), None);
    }
}

#[test]
fn an_x11_mode_has_the_rate_of_its_pictures() {
    let rate = |interlaced, double_scan| mode_rate(148_500_000, [2200, 1125], interlaced, double_scan);
    assert_eq!((rate(false, false), rate(true, false), rate(false, true)), (Some(60_000), Some(120_000), Some(30_000)));
    assert_eq!(mode_rate(148_500_000, [0, 0], false, false), None);
}

#[test]
fn an_x11_work_area_is_clipped_to_the_monitor() {
    let monitor = [20, 10, 80, 60];
    assert_eq!(intersection(monitor, monitor), Some(monitor));
    assert_eq!(intersection(monitor, [0, 30, 90, 80]), Some([20, 30, 70, 40]));
    assert_eq!(intersection(monitor, [101, 10, 80, 60]), None);
}

/// A sandbox without the Wayland socket still sees the type of the session.
#[test]
fn the_session_type_counts_before_the_sockets() {
    let kind = |vars| session(&Made { vars, ..Made::default() });
    assert_eq!(kind(&[("XDG_SESSION_TYPE", "wayland"), ("DISPLAY", ":0")]), Some(SessionKind::Wayland));
    assert_eq!(kind(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")]), Some(SessionKind::Wayland));
    assert_eq!(kind(&[("XDG_SESSION_TYPE", "tty"), ("DISPLAY", ":0")]), Some(SessionKind::X11));
    assert_eq!(kind(&[]), None);
}

#[test]
fn the_desktop_has_a_known_name_and_a_version() {
    let made = |vars, files| desktop(Os::Linux, &Made { vars, files, ..Made::default() }, || Some("48.1".to_owned())).unwrap();
    let gnome = made(&[("XDG_CURRENT_DESKTOP", "ubuntu:GNOME"), ("XDG_SESSION_TYPE", "wayland")], &[]);
    assert_eq!((gnome.name, gnome.version.as_deref(), gnome.session), ("GNOME", Some("48.1"), Some(SessionKind::Wayland)));
    let xml = "<gnome-version>\n <platform>46</platform>\n <minor>2</minor>\n <micro></micro>\n</gnome-version>";
    let gnome = made(&[("XDG_CURRENT_DESKTOP", "GNOME")], Vec::leak(vec![("/usr/share/gnome/gnome-version.xml", xml)]));
    assert_eq!(gnome.version.as_deref(), Some("46.2"));
    let invalid = &[("/usr/share/gnome/gnome-version.xml", "<platform>123456789012345678901234567890123</platform>")];
    assert_eq!(made(&[("XDG_CURRENT_DESKTOP", "GNOME")], invalid).version.as_deref(), Some("48.1"));
    let plasma = &[("/usr/share/wayland-sessions/plasma.desktop", "[Desktop Entry]\nX-KDE-PluginInfo-Version=6.4.2\n")];
    let vars = &[("XDG_CURRENT_DESKTOP", "KDE"), ("KDE_SESSION_VERSION", "6"), ("DISPLAY", ":0")];
    let kde = made(vars, plasma);
    assert_eq!((kde.name, kde.version.as_deref(), kde.session), ("KDE Plasma", Some("6.4.2"), Some(SessionKind::X11)));
    assert_eq!(made(vars, &[]).version.as_deref(), Some("6"));
    // A name that a person chose, and a version that is none.
    assert_eq!(made(&[("XDG_CURRENT_DESKTOP", "ada-session")], &[]).name, "other");
    assert_eq!(made(&[("XDG_CURRENT_DESKTOP", "X-Cinnamon"), ("CINNAMON_VERSION", "/home/ada")], &[]).version, None);
    assert_eq!(desktop(Os::Linux, &Made::default(), || None), None);
}

#[test]
fn a_portal_lists_the_interfaces_it_has() {
    let versions = portal_versions(|interface| match interface {
        "FileChooser" => Answer::Version(4),
        "Settings" => Answer::Version(2),
        _ => Answer::Missing,
    });
    assert_eq!(versions, Some(PortalVersions::from([("FileChooser", 4), ("Settings", 2)])));
    // A bus that is gone is asked once.
    let mut asked = 0;
    let lost = portal_versions(|_| {
        asked += 1;
        Answer::Lost
    });
    assert_eq!((lost, asked), (None, 1));
}

#[test]
fn only_absence_errors_mean_the_portal_version_is_missing() {
    for error in ["ServiceUnknown", "NameHasNoOwner", "UnknownObject", "UnknownInterface", "UnknownMethod", "UnknownProperty", "InvalidArgs"] {
        assert!(matches!(portal_error(&format!("org.freedesktop.DBus.Error.{error}")), Answer::Missing), "{error}");
    }
    for error in ["org.freedesktop.DBus.Error.AccessDenied", "org.freedesktop.DBus.Error.NoReply", "org.example.Error.UnknownProperty"] {
        assert!(matches!(portal_error(error), Answer::Lost), "{error}");
    }
}

#[test]
fn a_linux_folder_belongs_to_the_innermost_and_last_mount() {
    let mounts = "22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n\
                  40 22 0:35 / /home/ada/Studio\\040Files rw shared:2 - nfs4 server:/art rw\n\
                  41 22 8:17 / /run/media/ada/STICK ro,nosuid - vfat /dev/sdb1 rw\n\
                  42 22 0:50 / /run/user/1000/doc rw - fuse.portal portal rw\n\
                  43 22 0:60 / /data rw - ext4 /dev/sdc1 rw\n\
                  44 22 0:62 / /data/sub rw - nfs server:/old rw\n\
                  45 43 0:61 / /data rw - fuse.ada-private x rw\n\
                  46 45 0:63 / /data/new rw - tmpfs tmpfs rw\n";
    let mount = |path| linux_mount(mounts, path).map(|(volume, device)| (volume.place, volume.file_system, volume.read_only, device)).unwrap();
    assert_eq!(mount("/home/ada/a.svg"), (Some(Place::Local), Some("ext4"), Some(false), "8:2".to_owned()));
    assert_eq!(mount("/home/ada/Studio Files/a").0, Some(Place::Network));
    assert_eq!(mount("/home/ada/Studio Files 2/a").0, Some(Place::Local));
    assert_eq!(mount("/run/media/ada/STICK/a"), (Some(Place::Removable), Some("vfat"), Some(true), "8:17".to_owned()));
    assert_eq!(mount("/run/user/1000/doc/1a2b/a.svg").0, Some(Place::Portal));
    // The later mount covers the earlier one, and its own name is not told.
    let (place, file_system, _, _) = mount("/data/a");
    assert_eq!((place, file_system), (None, Some("other")));
    // It hides the mounts below the folder that were there before, and has its own.
    assert_eq!(mount("/data/sub/a").1, Some("other"));
    assert_eq!(mount("/data/new/a").0, Some(Place::Memory));
    assert_eq!(linux_mount("", "/a"), None);
}

#[test]
fn a_folder_keeps_access_denial_and_download_state_when_its_volume_is_unknown() {
    let path = Path::new("/home/ada/drawings");
    let cloud = Path::new("/home/ada/Dropbox");
    assert_eq!(folder_facts(None, path, path, None, false), None);
    assert_eq!(folder_facts(None, path, cloud, None, false), None);

    let denied = folder_facts(None, path, path, None, true).unwrap();
    assert_eq!(serde_json::to_value(denied).unwrap(), serde_json::json!({ "accessDenied": true }));
    let denied_cloud = folder_facts(None, path, cloud, None, true).unwrap();
    assert_eq!(serde_json::to_value(denied_cloud).unwrap(), serde_json::json!({ "place": "cloud", "accessDenied": true }));
    for state in [true, false] {
        let facts = folder_facts(None, path, path, Some(state), false).unwrap();
        assert_eq!(serde_json::to_value(facts).unwrap(), serde_json::json!({ "notDownloaded": state, "accessDenied": false }));
    }
}

#[test]
fn a_cloud_folder_is_known_by_its_usual_name() {
    let local = Volume { place: Some(Place::Local), file_system: Some("ext4"), read_only: Some(false), free_bytes: Some(1 << 20) };
    let plain = Path::new("/home/ada/drawings/a");
    let place = |real, existing| folder_facts(Some(local), real, existing, None, false).and_then(|facts| facts.place);
    for path in [
        "/Users/ada/Library/CloudStorage/X/a",
        "/Users/ada/Library/Mobile Documents/a",
        "/home/ada/Dropbox (Personal)/a",
        "/home/ada/OneDrive - Company/a",
    ] {
        assert_eq!(place(Path::new(path), plain), Some(Place::Cloud), "{path}");
        assert_eq!(place(plain, Path::new(path)), Some(Place::Cloud), "{path}");
    }
    for path in ["/home/ada/Dropboxes/a", "/home/ada/Library/a", "/home/ada/drawings/a"] {
        assert_eq!(place(Path::new(path), plain), Some(Place::Local), "{path}");
    }
    let cloud = Path::new("/home/ada/Dropbox");
    for place in [None, Some(Place::Removable), Some(Place::Network)] {
        let volume = Volume { place, ..local };
        let facts = folder_facts(Some(volume), cloud, cloud, None, false).unwrap();
        assert_eq!(facts.place, if place == Some(Place::Network) { place } else { Some(Place::Cloud) });
    }
    assert_eq!(file_system("NTFS"), ("ntfs", Some(Place::Local)));
    assert_eq!(file_system("fuse.rclone").1, Some(Place::Cloud));
}

/// The name of a cloud service counts for a folder on the way to a file, and not for the file itself.
#[test]
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn a_file_with_the_name_of_a_cloud_service_is_not_in_a_cloud_folder() {
    let folder = crate::temp::TempDir::new("craft-facts").unwrap();
    let reader = FactReader::new().with_limit(PATIENT);
    let place = |path: &Path| reader.folder(path).known().unwrap().place;
    let plain = place(folder.path());
    assert_ne!(plain, Some(Place::Cloud), "the temporary folder is not a cloud folder");
    let file = folder.path().join("Dropbox");
    std::fs::write(&file, "a drawing").unwrap();
    assert_eq!(place(&file), plain);
    let cloud = folder.path().join("Nextcloud");
    std::fs::create_dir(&cloud).unwrap();
    // The name counts on a drive of this computer. A temporary folder in memory or on a share keeps that place.
    let named = match plain {
        None | Some(Place::Local | Place::Removable) => Some(Place::Cloud),
        other => other,
    };
    assert_eq!(place(&cloud), named);
    std::fs::write(cloud.join("a.svg"), "a drawing").unwrap();
    assert_eq!(place(&cloud.join("a.svg")), named);
}

/// A path is followed up to the part that the system does not show. A link whose target is out of reach leaves the volume
/// unknown.
#[test]
#[cfg(unix)]
fn a_link_that_cannot_be_followed_leaves_the_volume_unknown() {
    let folder = crate::temp::TempDir::new("craft-facts").unwrap();
    let real = std::fs::canonicalize(folder.path()).unwrap();
    std::fs::create_dir(real.join("target")).unwrap();
    std::os::unix::fs::symlink(real.join("target"), real.join("link")).unwrap();
    assert_eq!(resolved(&real.join("link")), Some(real.join("target")));
    assert_eq!(resolved(&real.join("link").join("hidden")), Some(real.join("target").join("hidden")));
    std::os::unix::fs::symlink(real.join("gone"), real.join("broken")).unwrap();
    assert_eq!(resolved(&real.join("broken")), None);
    assert_eq!(resolved(&real.join("broken").join("hidden")), None);
}

/// A link whose target is missing is not taken for a missing folder, whose place is that of the folder above it.
#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_dangling_link_does_not_get_the_facts_of_its_own_folder() {
    let folder = crate::temp::TempDir::new("craft-facts").unwrap();
    let reader = FactReader::new().with_limit(PATIENT);
    let broken = folder.path().join("broken");
    std::os::unix::fs::symlink(folder.path().join("gone"), &broken).unwrap();
    assert_eq!(reader.folder(&broken), Fact::Unknown);
    // The empty part ends the path with a separator.
    assert_eq!(reader.folder(&broken.join("")), Fact::Unknown);
    assert_eq!(reader.folder(&broken.join("child").join("a.svg")), Fact::Unknown);
    let above = reader.folder(folder.path()).known().unwrap().place;
    assert_eq!(reader.folder(&folder.path().join("missing").join("a.svg")).known().unwrap().place, above);
    // A link to a file that exists has the facts of the file, also with a separator after it.
    std::fs::write(folder.path().join("a.svg"), "a drawing").unwrap();
    let live = folder.path().join("live");
    std::os::unix::fs::symlink(folder.path().join("a.svg"), &live).unwrap();
    assert_eq!(reader.folder(&live).known().unwrap().place, above);
    assert_eq!(reader.folder(&live.join("")).known().unwrap().place, above);
}

/// The running system: a new file in a folder that exists gets the facts of the folder, and the facts hold no part of the path.
#[test]
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn a_real_folder_answers_without_its_name() {
    let folder = crate::temp::TempDir::new("craft-facts").unwrap();
    let reader = FactReader::new().with_limit(PATIENT);
    let facts = reader.folder(&folder.path().join("missing").join("secret-client.svg"));
    let known = facts.known().unwrap();
    assert_eq!(known.read_only, Some(false));
    assert_eq!(known.not_downloaded, None);
    assert!(known.free_mib.is_some() && !known.access_denied, "{known:?}");
    let json = serde_json::to_string(&facts).unwrap();
    assert!(!json.contains("craft-facts") && !json.contains("secret"), "{json}");
}
