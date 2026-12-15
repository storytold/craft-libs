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

/// The portal's Save dialog gets the request's default-button label; a blank or missing one is not sent.
#[trial]
fn the_save_options_carry_the_accept_label() {
    let label = |dialog: FileDialog| {
        let req = SaveRequest::new(&dialog, SaveHint::default(), String::new());
        options(&req, "t").get("accept_label").and_then(|value| match value {
            Value::Str(text) => Some(text.as_str().to_owned()),
            _ => None,
        })
    };
    assert_eq!(label(FileDialog::save().accept_label("Export")), Some("Export".to_owned()));
    assert_eq!(label(FileDialog::save()), None);
    let mut blank = FileDialog::save();
    blank.accept_label = Some(" ".into());
    assert_eq!(label(blank), None, "a blank label set on the field is not sent");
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
    let again = SaveHint { keeps_extension: true, filter: Some(2) };
    let shown = SaveRequest::new(&dialog, again, String::new());
    assert_eq!((shown.name.as_deref(), shown.current), (Some("poster.pdf"), Some(2)));
    let out_of_range = SaveHint { keeps_extension: true, filter: Some(3) };
    assert_eq!(SaveRequest::new(&dialog, out_of_range, String::new()).current, Some(1));
}

/// An extension with a dot in it (`tar.gz`) picks the type that lists it whole, and a name ending
/// with it is not ambiguous.
#[trial]
fn a_compound_extension_is_compared_whole() {
    let mut dialog = FileDialog::save();
    dialog.filters = vec![Filter::new("Zip", &["zip"]), Filter::new("Archive", &["tar.gz"])];
    dialog.file_name = Some("backup.tar.gz".into());
    assert_eq!(SaveRequest::new(&dialog, SaveHint::default(), String::new()).current, Some(1));
    assert!(!is_ambiguous(&dialog.filters, Path::new("/s/backup.TAR.GZ")));
    assert!(is_ambiguous(&dialog.filters, Path::new("/s/backup.gz")));
}
