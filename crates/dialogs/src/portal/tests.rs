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

/// The save name sent to the portal ends in a space so GTK's completion, which runs when the
/// folder loads, finds no file to extend the stem with; a dialog that keeps the extension is
/// asked for the exact name the document portal grants.
#[trial]
fn the_portal_save_name_ends_in_a_space_unless_it_keeps_the_extension() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("PNG", &["png"]), Filter::new("SVG", &["svg"])];
    dialog.file_name = Some("poster.png".into());
    let hint = SaveHint { picked_type: true, ..SaveHint::default() };
    let stem = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!((stem.name.as_deref(), stem.keeps_extension), (Some("poster"), false));
    assert_eq!(options(&stem, "token").get("current_name"), Some(&Value::from("poster ")));
    let kept = SaveRequest::new(&dialog, SaveHint { keeps_extension: true, ..hint }, String::new());
    assert_eq!((kept.name.as_deref(), kept.keeps_extension), (Some("poster.png"), true));
    assert_eq!(options(&kept, "token").get("current_name"), Some(&Value::from("poster.png")));
}

/// A backend that hands the guard space back, or appends the picked extension after it, gets
/// trimmed before the name is compared and settled; the public answer keeps the raw path and the
/// normalized target travels beside it. A dotted stem is a stem, not an extension.
#[trial]
fn a_returned_guard_space_is_trimmed_before_the_name_is_settled() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("PNG", &["png"]), Filter::new("JPEG", &["jpg"])];
    let hint = SaveHint { picked_type: true, ..SaveHint::default() };
    let folder = Path::new("/run/user/1000/doc/a1b2c3d4");
    for (suggested, returned, chosen, raw, normalized, settled) in [
        ("poster.png", "poster ", 1, "poster ", None, Some("poster.jpg")),
        ("003.2.png", "003.2 ", 1, "003.2 ", None, Some("003.2.jpg")),
        ("poster.png", "poster .png", 0, "poster .png", Some("poster.png"), None),
    ] {
        dialog.file_name = Some(suggested.into());
        let request = SaveRequest::new(&dialog, hint, String::new());
        let uri = format!("file://{}", folder.join(returned).to_string_lossy().replace(' ', "%20"));
        let SaveOutcome::Saved(DialogAnswer { answer, normalized_portal_path, settled_portal_path }) =
            request.answer(portal_reply(&uri, dialog.filters.get(chosen)))
        else {
            panic!("the portal saved {suggested} as {returned}");
        };
        assert_eq!(answer, Answer::Saved { path: folder.join(raw), filter: Some(chosen) }, "{suggested} as {returned}");
        assert_eq!(normalized_portal_path, normalized.map(|name| folder.join(name)), "{suggested} as {returned}");
        assert_eq!(settled_portal_path, settled.map(|name| folder.join(name)), "{suggested} as {returned}");
    }
}

/// Only the guard space the request added is trimmed: a bare suggested name keeps its trimmed
/// target for the extension policy, a different answered name with spaces stays whole, and a
/// request without a suggested name (or a dialog that keeps the extension) sends no guard.
#[trial]
fn only_the_guard_space_of_the_request_is_trimmed() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("PNG", &["png"])];
    dialog.file_name = Some("poster".into());
    let hint = SaveHint { picked_type: true, ..SaveHint::default() };
    let request = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!(options(&request, "token").get("current_name"), Some(&Value::from("poster ")));
    let guarded = request.answer(portal_reply("file:///scratch/poster%20", dialog.filters.first()));
    assert_eq!(
        guarded,
        SaveOutcome::Saved(DialogAnswer {
            answer: Answer::Saved { path: "/scratch/poster ".into(), filter: Some(0) },
            normalized_portal_path: Some("/scratch/poster".into()),
            settled_portal_path: None,
        })
    );
    assert_eq!(
        request.answer(portal_reply("file:///scratch/quarter%201%20.png", dialog.filters.first())),
        SaveOutcome::Saved(Answer::Saved { path: "/scratch/quarter 1 .png".into(), filter: Some(0) }.into()),
        "a name the request did not guard stays as answered"
    );

    dialog.file_name = None;
    let unguarded = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!((unguarded.name.as_deref(), options(&unguarded, "token").get("current_name").is_some()), (None, false));
    assert_eq!(
        unguarded.answer(portal_reply("file:///scratch/quarter%201%20.png", dialog.filters.first())),
        SaveOutcome::Saved(Answer::Saved { path: "/scratch/quarter 1 .png".into(), filter: Some(0) }.into())
    );

    dialog.file_name = Some("poster.png".into());
    let kept = SaveRequest::new(&dialog, SaveHint { keeps_extension: true, ..hint }, String::new());
    assert_eq!(
        kept.answer(portal_reply("file:///scratch/poster%20.png", dialog.filters.first())),
        SaveOutcome::Saved(Answer::Saved { path: "/scratch/poster .png".into(), filter: Some(0) }.into()),
        "a dialog that keeps the extension sends no guard space"
    );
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
        let SaveOutcome::Saved(DialogAnswer { answer, normalized_portal_path, settled_portal_path }) = request.answer(reply) else {
            panic!("the portal selected a known type for {suggested}");
        };
        assert_eq!(normalized_portal_path, None, "the granted path is already whole");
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
            normalized_portal_path: None,
            settled_portal_path: Some("/scratch/drawing.svg.png".into()),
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
                    normalized_portal_path: None,
                    settled_portal_path: settled.map(PathBuf::from),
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
            normalized_portal_path: None,
            settled_portal_path: Some("/scratch/drawing.svg.png".into()),
        })
    );

    dialog.filters[1] = Filter::new("SVG", &["svg"]);
    let several = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!(several.answer(portal_reply(raw_uri, None)), SaveOutcome::Unavailable(AMBIGUOUS.into()));

    dialog.filters[1].name = "PNG".into();
    let duplicate = SaveRequest::new(&dialog, hint, String::new());
    assert_eq!(duplicate.answer(portal_reply(raw_uri, dialog.filters.first())), SaveOutcome::Unavailable(AMBIGUOUS.into()));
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
