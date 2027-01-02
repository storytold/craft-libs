use super::*;
use craft_ui::testing::trial;

#[trial]
fn an_all_files_pattern_stays_a_bare_wildcard_on_the_portal() {
    let (_, patterns) = wire(&Filter::new("files", &["*", "png"]));
    assert!(patterns.iter().any(|(_, pattern)| pattern == "*"));
    assert!(patterns.iter().any(|(_, pattern)| pattern == "*.png"));
    assert!(!patterns.iter().any(|(_, pattern)| pattern == "*.*"));
}

/// A portal answer falls back to another dialog only when the portal failed: a quick code 2 is a
/// dialog that never showed, a slow one is Esc, a queued cancel wins over a late answer, and a
/// failed or empty answer is unavailable.
#[trial]
fn a_portal_answer_falls_back_only_when_it_failed() {
    let nothing: HashMap<String, OwnedValue> = HashMap::new();
    let file = HashMap::from([("uris".to_owned(), Value::from(vec!["file:///s/a.txt".to_owned()]).try_to_owned().expect("an owned value"))]);
    let (quick, slow) = (Duration::ZERO, TOO_QUICK);
    assert_eq!(classify(2, quick, false, false, &nothing), Decision::Retry, "a dialog that closed at once never showed");
    assert_eq!(classify(2, slow, false, false, &nothing), Decision::Cancelled, "Esc in GNOME's dialog is a cancel");
    assert_eq!(classify(1, quick, false, false, &nothing), Decision::Cancelled, "Cancel is never asked again");
    assert!(matches!(classify(0, slow, false, false, &file), Decision::Saved(saved) if saved.path == *"/s/a.txt"), "a save names its file");
    assert_eq!(classify(0, slow, true, false, &file), Decision::Cancelled, "an answer after a queued cancel is a cancel");
    assert!(matches!(classify(0, slow, false, true, &nothing), Decision::Unavailable(_)), "the portal left the bus");
    assert!(matches!(classify(3, slow, false, false, &file), Decision::Unavailable(_)), "another code is a failure");
    assert!(matches!(classify(0, slow, false, false, &nothing), Decision::Unavailable(_)), "a save without a file");
}

#[trial]
fn portal_save_failure_reasons_omit_private_details() {
    use zbus::Error;

    let path = "/home/example/private/drawing.svg";
    let address = Error::Address(format!("unix:path={path}"));
    let name = zbus::names::OwnedErrorName::try_from("org.example.Error.PrivateDetail").expect("a valid error name");
    let message = zbus::message::Message::method_call("/", "SaveFile").expect("a call").build(&()).expect("a message");
    let reply = Error::MethodError(name, Some(format!("access denied for {path}")), message);
    assert_eq!(bus_failure(address), "invalid D-Bus address");
    assert_eq!(bus_failure(reply), "D-Bus method call failed");
    assert_eq!(bus_failure(Error::Failure(path.into())), "D-Bus request failed");

    let malformed_uris = Value::from(path).try_to_owned().expect("an owned value");
    let results = HashMap::from([("uris".to_owned(), malformed_uris)]);
    assert_eq!(classify(0, TOO_QUICK, false, false, &results), Decision::Unavailable("invalid file list in the portal's answer".into()));
}

#[trial]
fn file_uris_become_local_paths() {
    assert_eq!(file_uri_path("file:///home/me/Untitled-1.psd"), Some(PathBuf::from("/home/me/Untitled-1.psd")));
    assert_eq!(file_uri_path("file:///home/me/A%20b%C3%A9.png"), Some(PathBuf::from("/home/me/A bé.png")));
    assert_eq!(file_uri_path("file://localhost/tmp/x.png"), Some(PathBuf::from("/tmp/x.png")));
    assert_eq!(file_uri_path("sftp://host/x.png"), None);
    assert_eq!(file_uri_path("file://host/x.png"), None);
}

/// A `current_filter` of another shape than `(sa(us))` (a structure with fewer, other or more fields, a string)
/// gives the path alone; `uris` of another shape is an error.
#[trial]
fn an_answer_of_another_shape_is_not_read() {
    let answer_with = |uris: Value<'_>, filter: Option<Value<'_>>| {
        let mut r = HashMap::new();
        r.insert("uris".to_string(), OwnedValue::try_from(uris).unwrap());
        if let Some(filter) = filter {
            r.insert("current_filter".to_string(), OwnedValue::try_from(filter).unwrap());
        }
        saved(&r)
    };
    let card = || Value::from(vec!["file:///tmp/card".to_string()]);
    let malformed = [
        Value::from(("PNG".to_string(),)),
        Value::from(("PNG".to_string(), vec![(0u32,)])),
        Value::from(("PNG".to_string(), vec![("*.png".to_string(), 0u32)])),
        Value::from((1u32, vec![(0u32, "*.png".to_string())])),
        Value::from(("PNG".to_string(), vec![(0u32, "*.png".to_string())], 1u32)),
        Value::from("PNG"),
    ];
    for filter in malformed {
        let shape = filter.value_signature().to_string();
        assert_eq!(answer_with(card(), Some(filter)), Ok(Saved { path: "/tmp/card".into(), filter: None }), "{shape}");
    }
    // The shape the portal defines is still read, and so is the one `options` sends.
    let png = Value::from(("PNG".to_string(), vec![(0u32, "*.png".to_string())]));
    assert_eq!(answer_with(card(), Some(png)), Ok(Saved { path: "/tmp/card".into(), filter: Some("PNG".into()) }));
    let sent = Value::from(wire(&Filter::new("Photoshop", &["psd", "psb"])));
    assert_eq!(filter_label(&sent), Some("Photoshop".into()));
    let malformed = [
        Value::from(vec![1u32]),
        Value::from(vec![("file:///tmp/card".to_string(),)]),
        Value::from(Vec::<String>::new()),
        Value::from("file:///tmp/card"),
    ];
    for uris in malformed {
        let shape = uris.value_signature().to_string();
        assert!(answer_with(uris, None).is_err(), "{shape}");
    }
    let remote = Value::from(vec!["smb://ann@nas/card".to_string()]);
    assert_eq!(answer_with(remote, None), Err("the portal's answer is not a local file".into()), "the address stays out of the log");
}

/// X11 windows identify themselves to the desktop portal as `x11:<xid>`, while Wayland (which
/// would require `unsafe` xdg-foreign handles) and unparented dialogs send an empty identifier.
#[trial]
fn x11_windows_are_named_to_the_portal() {
    use std::num::NonZeroU32;
    use std::ptr::NonNull;

    use raw_window_handle::{RawWindowHandle, WaylandWindowHandle, XcbWindowHandle, XlibWindowHandle};

    assert_eq!(parent_id(Some(RawWindowHandle::Xlib(XlibWindowHandle::new(0x3a0000f)))), "x11:3a0000f");
    let xcb_id = NonZeroU32::new(0x420000f).unwrap();
    assert_eq!(parent_id(Some(RawWindowHandle::Xcb(XcbWindowHandle::new(xcb_id)))), "x11:420000f");
    assert_eq!(parent_id(Some(RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::dangling())))), "");
    assert_eq!(parent_id(None), "");
}

/// In a Wayland session an X11 window, which runs through XWayland, is named to the portal only on
/// GNOME. X11 sessions name it on every desktop, and a Wayland window stays as it is.
#[trial]
fn an_xwayland_window_is_named_to_the_portal_only_on_gnome() {
    use std::num::NonZeroU32;
    use std::ptr::NonNull;

    use raw_window_handle::{WaylandWindowHandle, XcbWindowHandle, XlibWindowHandle};

    let xlib = RawWindowHandle::Xlib(XlibWindowHandle::new(0x3a0000f));
    let xcb = RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(0x3a0000f).unwrap()));
    let sessions: [(&[(&str, &str)], bool); 19] = [
        (&[], true),
        (&[("WAYLAND_DISPLAY", ""), ("WAYLAND_SOCKET", ""), ("NIRI_SOCKET", "")], true),
        (&[("XDG_SESSION_TYPE", "tty"), ("NIRI_SOCKET", "/run/niri.sock")], false),
        (&[("XDG_SESSION_TYPE", "tty"), ("SWAYSOCK", "/run/sway.sock")], false),
        (&[("WAYLAND_DISPLAY", "wayland-1"), ("GNOME_DESKTOP_SESSION_ID", "")], false),
        (&[("XDG_SESSION_TYPE", "x11"), ("XDG_CURRENT_DESKTOP", "KDE")], true),
        (&[("XDG_SESSION_TYPE", "x11"), ("XDG_CURRENT_DESKTOP", "i3")], true),
        (&[("WAYLAND_DISPLAY", "wayland-1")], false),
        (&[("WAYLAND_SOCKET", "5")], false),
        (&[("XDG_SESSION_TYPE", "wayland")], false),
        (&[("WAYLAND_DISPLAY", "wayland-1"), ("XDG_CURRENT_DESKTOP", "niri")], false),
        (&[("WAYLAND_DISPLAY", "wayland-1"), ("XDG_CURRENT_DESKTOP", "GNOME"), ("NIRI_SOCKET", "/run/niri.sock")], false),
        (&[("WAYLAND_DISPLAY", "wayland-0"), ("XDG_CURRENT_DESKTOP", "KDE")], false),
        (&[("WAYLAND_DISPLAY", "wayland-0"), ("XDG_CURRENT_DESKTOP", "X-Cinnamon")], false),
        (&[("WAYLAND_DISPLAY", "wayland-0"), ("XDG_CURRENT_DESKTOP", "Budgie:GNOME")], false),
        (&[("WAYLAND_DISPLAY", "wayland-0"), ("XDG_CURRENT_DESKTOP", "GNOME"), ("DESKTOP_SESSION", "budgie-desktop")], false),
        (&[("XDG_SESSION_TYPE", "x11"), ("XDG_CURRENT_DESKTOP", "Budgie:GNOME")], true),
        (&[("WAYLAND_DISPLAY", "wayland-0"), ("XDG_CURRENT_DESKTOP", "GNOME")], true),
        (&[("XDG_SESSION_TYPE", "wayland"), ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")], true),
    ];
    for (vars, named) in sessions {
        let var = |name: &str| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned());
        let expected = if named { "x11:3a0000f" } else { "" };
        for window in [xlib, xcb] {
            assert_eq!(parent_id(attachable(Some(window), &var)), expected, "{window:?} with {vars:?}");
        }
        let wayland = RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::dangling()));
        assert_eq!(attachable(Some(wayland), &var), Some(wayland), "{vars:?}");
        assert_eq!(attachable(None, &var), None, "{vars:?}");
    }
}

/// A Save dialog that ends with response 2 after a while leaves a line in the log. The user's Cancel
/// (response 1) and a Save the app cancelled leave none.
#[trial]
fn a_save_dialog_that_ends_without_an_answer_is_logged() {
    let nothing: HashMap<String, OwnedValue> = HashMap::new();
    let ended = format!("the portal's Save dialog ended without an answer (response 2) after {} ms", TOO_QUICK.as_millis());
    let endings: [(u32, bool, &[&str]); 3] = [(2, false, &[ended.as_str()]), (2, true, &[]), (1, false, &[])];
    for (code, cancel_queued, lines) in endings {
        let (decision, records) =
            craft_testkit::log::records(log::LevelFilter::Info, || classify(code, TOO_QUICK, cancel_queued, false, &nothing)).expect("the log");
        assert_eq!(decision, Decision::Cancelled, "response {code}");
        let logged: Vec<&str> = records.iter().map(|record| record.message.as_str()).collect();
        assert_eq!(logged, lines, "response {code}, cancel queued: {cancel_queued}");
    }
}

/// The Save dialog shows the suggested name's stem and starts on its type; a dialog that keeps the
/// extension (asked again for a name the document portal did not grant) shows the whole name and
/// starts on the type picked before, even where an earlier type lists the same extension.
#[trial]
fn a_save_dialog_shows_the_stem_unless_it_keeps_the_extension() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("PNG", &["png"]), Filter::new("PDF", &["pdf"]), Filter::new("PDF, print", &["pdf"])];
    dialog.file_name = Some("poster.pdf".into());
    let shown = SaveRequest::new(&dialog, SaveHint::default(), String::new());
    assert_eq!((shown.name.as_deref(), shown.current), (Some("poster"), Some(1)));
    let again = SaveHint { keeps_extension: true, filter: Some(2), ..SaveHint::default() };
    let shown = SaveRequest::new(&dialog, again, String::new());
    assert_eq!((shown.name.as_deref(), shown.current), (Some("poster.pdf"), Some(2)));
    let out_of_range = SaveHint { keeps_extension: true, filter: Some(3), ..SaveHint::default() };
    assert_eq!(SaveRequest::new(&dialog, out_of_range, String::new()).current, Some(1));
}

#[trial]
fn the_name_box_omits_an_offered_suffix_after_a_dotted_stem() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("SVG", &["svg"]), Filter::new("PNG", &["png"]), Filter::new("Archives", &["gz", "tar.gz"])];
    for (suggested, shown, current) in [
        ("Untitled-1.svg", "Untitled-1", Some(0)),
        ("v1.2 logo.svg", "v1.2 logo", Some(0)),
        ("notes.v2.png", "notes.v2", Some(1)),
        ("Logo.v2.SVG", "Logo.v2.SVG", Some(0)),
        ("archive.v2.tar.gz", "archive.v2", Some(2)),
        ("backup.TAR.gz", "backup.TAR.gz", Some(2)),
        ("backup.tar.GZ", "backup.tar.GZ", Some(2)),
        ("archive.v2.zip", "archive.v2.zip", Some(0)),
    ] {
        dialog.file_name = Some(suggested.into());
        let open = SaveRequest::new(&dialog, SaveHint { picked_type: true, ..SaveHint::default() }, String::new());
        assert_eq!((open.name.as_deref(), open.current), (Some(shown), current), "{suggested}");

        let hint = SaveHint { keeps_extension: true, ..SaveHint::default() };
        let portal_grant = SaveRequest::new(&dialog, hint, String::new());
        assert_eq!(portal_grant.name.as_deref(), Some(suggested), "the portal grant includes the exact name");
    }
}

fn portal_reply(uri: &str, filter: Option<&Filter>) -> Saved {
    let mut results = HashMap::from([("uris".to_owned(), OwnedValue::try_from(Value::from(vec![uri.to_owned()])).unwrap())]);
    if let Some(filter) = filter {
        results.insert("current_filter".to_owned(), OwnedValue::try_from(Value::from(wire(filter))).unwrap());
    }
    saved(&results).expect("a valid SaveFile response")
}

#[trial]
fn a_raw_portal_request_preserves_the_dotted_name_and_reports_the_raw_path() {
    let mut dialog = FileDialog::save();
    dialog.file_name = Some("report.v2.pdf".into());
    dialog.filters = vec![Filter::new("PDF", &["pdf"])];
    let request = SaveRequest::new(&dialog, SaveHint::default(), String::new());
    assert_eq!(request.name.as_deref(), Some("report.v2.pdf"));
    let reply = portal_reply("file:///scratch/report.v2.pdf", dialog.filters.first());
    assert_eq!(request.answer(reply), SaveOutcome::Saved(Answer::Saved { path: "/scratch/report.v2.pdf".into(), filter: Some(0) }.into()));
}

#[trial]
fn a_portal_reply_settles_only_the_unchanged_basename_it_showed_without_its_suffix() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![
        Filter::new("SVG", &["svg"]),
        Filter::new("PNG", &["*", "png"]),
        Filter::new("Gzip", &["gz"]),
        Filter::new("Archive", &["gz", "tar.gz"]),
        Filter::new("Photoshop", &["psd", "psb"]),
        Filter::new("All files", &["*"]),
    ];
    for (suggested, returned, chosen, expected) in [
        ("drawing.svg.png", "drawing.svg", 1, Some("drawing.svg.png")),
        ("drawing.svg.png", "drawing.svg", 0, Some("drawing.svg.svg")),
        ("drawing.svg.png", "edited.svg", 1, None),
        ("drawing.svg.png", "drawing.svg.png", 1, None),
        ("archive.v2.tar.gz", "archive.v2", 3, Some("archive.v2.tar.gz")),
        ("photo.v2.psb", "photo.v2", 4, Some("photo.v2.psb")),
        ("photo.v2.psb", "photo.v2", 1, Some("photo.v2.png")),
        ("drawing.svg.png", "drawing.svg", 5, Some("drawing.svg.png")),
        ("drawing.svg.png", "edited.svg", 5, None),
        ("Logo.v2.SVG", "Logo.v2.SVG", 0, None),
        ("backup.TAR.gz", "backup.TAR.gz", 3, None),
        ("archive.v2.zip", "archive.v2.zip", 3, None),
    ] {
        dialog.file_name = Some(suggested.to_owned());
        let request = SaveRequest::new(&dialog, SaveHint { picked_type: true, ..SaveHint::default() }, String::new());
        let folder = Path::new("/run/user/1000/doc/a1b2c3d4");
        let reply = portal_reply(&format!("file:///run/user/1000/doc/a1b2c3d4/{returned}"), dialog.filters.get(chosen));
        let SaveOutcome::Saved(DialogAnswer { answer, settled_portal_path, .. }) = request.answer(reply) else {
            panic!("the portal selected a known type for {suggested}");
        };
        assert_eq!(answer, Answer::Saved { path: folder.join(returned), filter: Some(chosen) }, "leave the granted path intact");
        assert_eq!(settled_portal_path, expected.map(|name| folder.join(name)), "{suggested} as {returned}");
    }
}

#[trial]
fn an_unchanged_portal_stem_does_not_imply_a_type_if_several_were_offered() {
    let mut dialog = FileDialog::save();
    dialog.file_name = Some("drawing.svg.png".into());
    dialog.filters = vec![Filter::new("PNG", &["png"])];
    let raw_uri = "file:///scratch/drawing.svg";
    let hint = SaveHint { picked_type: true, ..SaveHint::default() };
    let only = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!(
        only.answer(portal_reply(raw_uri, None)),
        SaveOutcome::Saved(DialogAnswer {
            answer: Answer::Saved { path: "/scratch/drawing.svg".into(), filter: None },
            settled_portal_path: Some("/scratch/drawing.svg.png".into()),
            given: None,
        })
    );

    // A suffix no type lists is hidden too, and returns under a type with no suffix of its own.
    for filters in [vec![Filter::new("All files", &["*"])], Vec::new()] {
        let unlisted = FileDialog { file_name: Some("report.txt".into()), filters, ..dialog.clone() };
        let request = SaveRequest::new(&unlisted, hint, String::new());
        assert_eq!(request.name.as_deref(), Some("report"));
        for (returned, settled) in [("report", Some("/scratch/report.txt")), ("edited", None)] {
            assert_eq!(
                request.answer(portal_reply(&format!("file:///scratch/{returned}"), None)),
                SaveOutcome::Saved(DialogAnswer {
                    answer: Answer::Saved { path: Path::new("/scratch").join(returned), filter: None },
                    settled_portal_path: settled.map(PathBuf::from),
                    given: None,
                }),
                "{:?}",
                unlisted.filters
            );
        }
    }

    dialog.filters.push(Filter::new("All files", &["*"]));
    let agreeing = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!(
        agreeing.answer(portal_reply(raw_uri, None)),
        SaveOutcome::Saved(DialogAnswer {
            answer: Answer::Saved { path: "/scratch/drawing.svg".into(), filter: None },
            settled_portal_path: Some("/scratch/drawing.svg.png".into()),
            given: None,
        })
    );

    dialog.filters[1] = Filter::new("SVG", &["svg"]);
    let several = SaveRequest::new(&dialog, hint, String::new());
    // The refusal has the whole suggested name when the user left it alone, else the one typed, and the type the
    // dialog started on.
    let ambiguous = |path: &str, started_on| SaveOutcome::Ambiguous { path: path.into(), started_on: Some(started_on) };
    let suggested = ambiguous("/scratch/drawing.svg.png", 0);
    assert_eq!(several.answer(portal_reply(raw_uri, None)), suggested);
    assert_eq!(several.answer(portal_reply("file:///scratch/logo", None)), ambiguous("/scratch/logo", 0));

    // A caller that keeps names as typed is shown the bare stem too.
    let bare = FileDialog { file_name: Some("drawing.svg".into()), ..dialog.clone() };
    let as_typed = SaveRequest::new(&bare, SaveHint::default(), String::new());
    assert_eq!(as_typed.name.as_deref(), Some("drawing"));
    assert_eq!(as_typed.answer(portal_reply("file:///scratch/drawing", None)), ambiguous("/scratch/drawing.svg", 1));

    dialog.filters[1].name = "PNG".into();
    let duplicate = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!(duplicate.answer(portal_reply(raw_uri, dialog.filters.first())), suggested);
}

/// An extension with a dot in it (`tar.gz`) picks the type that lists it whole, and a name ending
/// with it is not ambiguous.
#[trial]
fn a_compound_extension_is_compared_whole() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("Gzip", &["gz"]), Filter::new("Archive", &["tar.gz"])];
    dialog.file_name = Some("backup.tar.gz".into());
    assert_eq!(SaveRequest::new(&dialog, SaveHint::default(), String::new()).current, Some(0));
    let hint = SaveHint { picked_type: true, ..SaveHint::default() };
    assert_eq!(SaveRequest::new(&dialog, hint, String::new()).current, Some(1));
    let again = SaveHint { keeps_extension: true, ..hint };
    assert_eq!(SaveRequest::new(&dialog, again, String::new()).current, Some(1), "a panel asked again starts on the whole suffix too");
    dialog.file_name = Some("backup.TAR.gz".into());
    let capitals = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!((capitals.name.as_deref(), capitals.current), (Some("backup.TAR.gz"), Some(1)), "the shorter `gz` stays on the name");
    assert!(!is_ambiguous(&dialog.filters, Path::new("/s/backup.TAR.GZ")));
    assert!(is_ambiguous(&dialog.filters, Path::new("/s/backup.zip")));
}

/// A matching glob other than `*` keeps the whole suggestion under the picked-type hint.
#[trial]
fn a_glob_pattern_keeps_the_suggested_name_whole() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("Gzip", &["gz"]), Filter::new("Archive", &["t?r.gz"]), Filter::new("All files", &["*"])];
    dialog.file_name = Some("backup.tar.gz".into());
    let hint = SaveHint { picked_type: true, ..SaveHint::default() };
    let request = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!(request.name.as_deref(), Some("backup.tar.gz"));
    let reply = portal_reply("file:///scratch/backup.tar.gz", dialog.filters.get(1));
    assert_eq!(request.answer(reply), SaveOutcome::Saved(Answer::Saved { path: "/scratch/backup.tar.gz".into(), filter: Some(1) }.into()));

    // A name with one dot stays whole too, though a raw caller's panel leaves its suffix off.
    let single = FileDialog { file_name: Some("report.png".into()), filters: vec![Filter::new("PNG", &["p?g"])], ..dialog.clone() };
    let request = SaveRequest::new(&single, hint, String::new());
    assert_eq!((request.name.as_deref(), request.omitted_suffix.as_deref()), (Some("report.png"), None));
    assert_eq!(SaveRequest::new(&single, SaveHint::default(), String::new()).name.as_deref(), Some("report"));

    let images = FileDialog { filters: vec![Filter::new("PNG", &["png"]), Filter::new("JPEG", &["jpg", "jp?g"])], ..single };
    let request = SaveRequest::new(&images, hint, String::new());
    assert_eq!((request.name.as_deref(), request.current, request.omitted_suffix.as_deref()), (Some("report"), Some(0), Some("png")));

    // The match-all `*` leaves the usual suffix hiding in effect.
    dialog.filters.remove(1);
    assert_eq!(SaveRequest::new(&dialog, hint, String::new()).name.as_deref(), Some("backup.tar"));

    dialog.filters = vec![Filter::new("Gzip", &["gz"]), Filter::new("Archive", &["[ab].gz"])];
    dialog.file_name = Some("backup.[ab].gz".into());
    let request = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!((request.name.as_deref(), request.current, request.omitted_suffix.as_deref()), (Some("backup.[ab]"), Some(0), Some("gz")));

    dialog.file_name = Some("x.a.gz".into());
    let request = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!((request.name.as_deref(), request.omitted_suffix.as_deref()), (Some("x.a.gz"), None));
}
