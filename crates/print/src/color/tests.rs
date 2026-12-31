use super::*;
use craft_cms::Curve;
use craft_ui::testing::trial;

/// A source longer than the limit is refused after reading one byte past it, not read whole.
#[trial]
fn a_profile_read_stops_one_byte_past_the_limit() {
    let source = [7u8; 100];
    assert_eq!(read_limited(&source[..], 100).map(|b| b.len()), Ok(100));
    let mut rest = &source[..];
    assert!(read_limited(&mut rest, 10).is_err());
    assert_eq!(rest.len(), 89, "read the limit and one byte more");
}

/// A FIFO named like a profile is neither listed nor opened: opening it for reading would wait
/// for a writer that never comes.
#[cfg(unix)]
#[trial]
fn a_fifo_named_like_a_profile_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("printer.icc");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success());
    if !made {
        eprintln!("mkfifo is unavailable; skipped");
        return;
    }
    // On a thread, so that a read which blocks fails the test instead of hanging it.
    let (tx, rx) = std::sync::mpsc::channel();
    let (folders, path) = (vec![dir.path().to_path_buf()], fifo);
    std::thread::spawn(move || {
        let _ = tx.send((installed_profiles_in(&folders).len(), PrinterProfile::read(&path).err()));
    });
    let outcome = rx.recv_timeout(std::time::Duration::from_secs(10));
    let (listed, refused) = outcome.expect("reading the FIFO blocked");
    assert_eq!(listed, 0, "the listing skipped the FIFO");
    assert!(refused.is_some_and(|e| e.contains("not a regular file")), "the FIFO was refused before it was opened");
}

/// A FIFO swapped in between the path check and the open is refused, without the open waiting
/// for a writer: the open is nonblocking and the opened handle is checked again.
#[cfg(unix)]
#[trial]
fn a_fifo_swapped_in_after_the_check_is_refused_without_blocking() {
    let dir = std::env::temp_dir().join(format!("craft-print-color-swap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("printer.icc");
    std::fs::write(&path, b"a regular file at the check").unwrap();
    let probe = dir.join("probe");
    if !std::process::Command::new("mkfifo").arg(&probe).status().is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!("mkfifo is unavailable; skipped");
        return;
    }
    // On a thread, so that an open which blocks fails the test instead of hanging it.
    let (tx, rx) = std::sync::mpsc::channel();
    let swap = path.clone();
    std::thread::spawn(move || {
        let read = PrinterProfile::read_checked(&swap, || {
            std::fs::remove_file(&swap).unwrap();
            assert!(std::process::Command::new("mkfifo").arg(&swap).status().unwrap().success());
        });
        let _ = tx.send(read.err());
    });
    let outcome = rx.recv_timeout(std::time::Duration::from_secs(10));
    let _ = std::fs::remove_dir_all(&dir);
    let refused = outcome.expect("opening the swapped-in FIFO blocked");
    assert!(refused.as_deref().is_some_and(|e| e.contains("not a regular file")), "{refused:?}");
}

/// A gray printer profile whose darkest black is a light charcoal (8% luminance, L* 34): what a
/// matte paper or a worn toner gives. Synthetic, from the built-in sGray.
fn lifted_black_gray() -> Vec<u8> {
    let mut p = Builtin::SGray.profile().clone();
    p.gray_trc = Some(Curve::Table((0..=255).map(|i| 0.08 + 0.92 * (i as f32 / 255.0)).collect()));
    p.black_point = None;
    p.description = "Lifted black gray".into();
    p.with_encoded_bytes().to_bytes().to_vec()
}

fn convert(profile: &[u8], bpc: bool, rgba: &[u8]) -> Vec<u8> {
    let color = ManagedColor::new(PrinterProfile::from_bytes(profile).unwrap(), Intent::RelativeColorimetric).black_point_compensation(bpc);
    let mut out = rgba.to_vec();
    color.convert(&mut out).unwrap();
    out
}

/// Dark sRGB grays below the printer's black: without compensation they all clip to its black;
/// with it they stay apart and in order.
#[trial]
fn black_point_compensation_keeps_dark_shadows_apart() {
    let profile = lifted_black_gray();
    let darks = [20u8, 40, 60].iter().flat_map(|&v| [v, v, v, 255]).collect::<Vec<u8>>();
    let clipped = convert(&profile, false, &darks);
    assert_eq!((clipped[0], clipped[4], clipped[8]), (0, 0, 0), "{clipped:?}");
    let kept = convert(&profile, true, &darks);
    assert!(kept[0] < kept[4] && kept[4] < kept[8], "{kept:?}");
    assert!(kept.as_chunks::<4>().0.iter().all(|&[r, g, b, a]| r == g && g == b && a == 255), "gray written to R, G and B: {kept:?}");
}

/// An RGB printer profile changes the values (sRGB's green is not the profile's green) and keeps
/// alpha.
#[trial]
fn rgb_profiles_convert_the_values_and_keep_alpha() {
    let wide = Builtin::AdobeRgbCompat.profile().to_bytes().to_vec();
    let out = convert(&wide, true, &[0, 255, 0, 128, 255, 255, 255, 255]);
    assert!(out[0] > 100 && out[1] > 240 && out[2] > 20, "sRGB green inside a wider gamut: {out:?}");
    assert_eq!(out[3], 128);
    assert!(out[4..7].iter().all(|&v| v >= 254), "white stays white: {out:?}");
    let same = convert(&Builtin::Srgb.profile().to_bytes(), true, &[10, 120, 230, 255]);
    assert!(same.iter().zip([10u8, 120, 230, 255]).all(|(a, b)| a.abs_diff(b) <= 1), "sRGB into sRGB: {same:?}");
}

#[trial]
fn cmyk_and_other_bytes_are_refused() {
    let cmyk = Builtin::CoatedCmyk.profile().to_bytes();
    assert!(PrinterProfile::from_bytes(&cmyk).is_err_and(|e| e.contains("RGB or grey")));
    assert!(PrinterProfile::from_bytes(b"not a profile").is_err());
    assert!(PrinterProfile::from_bytes(&[]).is_err());
}

/// The listing finds RGB and gray profiles one folder deep, by description, and skips CMYK
/// profiles, other files and broken ones; a name finds one by description or file name.
#[trial]
fn installed_profiles_are_rgb_and_gray_ones() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("vendor").join("deeper")).unwrap();
    std::fs::write(dir.join("office.ICC"), Builtin::Srgb.profile().to_bytes().as_slice()).unwrap();
    std::fs::write(dir.join("vendor").join("matte.icm"), lifted_black_gray()).unwrap();
    std::fs::write(dir.join("vendor").join("deeper").join("hidden.icc"), Builtin::Srgb.profile().to_bytes().as_slice()).unwrap();
    std::fs::write(dir.join("press.icc"), Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
    std::fs::write(dir.join("broken.icc"), b"acsp?").unwrap();
    std::fs::write(dir.join("notes.txt"), b"hello").unwrap();
    let found = installed_profiles_in(&[dir.to_path_buf()]);
    let names: Vec<(&str, bool)> = found.iter().map(|p| (p.name.as_str(), p.gray)).collect();
    assert_eq!(names.len(), 2, "{found:?}");
    assert!(names.contains(&("Lifted black gray", true)), "{names:?}");
    assert!(found.iter().any(|p| !p.gray && p.path.ends_with("office.ICC")), "{found:?}");
    assert!(find_installed(&found, "lifted BLACK gray").is_some_and(|p| p.gray));
    assert!(find_installed(&found, "matte").is_some_and(|p| p.gray), "by file stem");
    assert!(find_installed(&found, "office.icc").is_some_and(|p| !p.gray), "by file name");
    assert!(find_installed(&found, "press").is_none());
}

/// A name finds a profile whatever the case of its letters, accented ones too.
#[trial]
fn a_profile_is_found_ignoring_the_case_of_accented_letters() {
    let profile = |name: &str, file: &str| InstalledProfile::new(file, name, false);
    let profiles = [profile("Épreuve", "a.icc"), profile("Other", "Größe Ä.icc")];
    let found = |name: &str| find_installed(&profiles, name).map(|p| p.name.as_str());
    assert_eq!(found("épreuve"), Some("Épreuve"), "by description");
    assert_eq!(found("GRÖßE ä.ICC"), Some("Other"), "by file name");
    assert_eq!(found("größe ä"), Some("Other"), "by file stem");
    assert_eq!(found("GRÖSSE Ä.ICC"), Some("Other"), "in upper case, which writes ß as SS");
    assert_eq!(found("GRÖẞE Ä.ICC"), Some("Other"), "with a capital ß");
}

/// Names that fold alike (`Straße` and `STRASSE`), the wrong one listed first, are each found by
/// their own spelling: by description, by file name and by file stem.
#[trial]
fn a_profile_spelled_exactly_wins_over_one_that_folds_alike() {
    let profile = |name: &str, file: &str| InstalledProfile::new(file, name, false);
    let found = |profiles: &[InstalledProfile], name: &str| find_installed(profiles, name).map(|p| p.name.as_str()).map(str::to_owned);
    let by_description = [profile("STRASSE", "a.icc"), profile("Straße", "b.icc")];
    for name in ["Straße", "STRASSE"] {
        assert_eq!(found(&by_description, name).as_deref(), Some(name), "{name}");
    }
    let by_file = [profile("one", "Straße.icc"), profile("two", "STRASSE.icc")];
    for (name, want) in [("STRASSE.icc", "two"), ("Straße.icc", "one"), ("STRASSE", "two"), ("Straße", "one")] {
        assert_eq!(found(&by_file, name).as_deref(), Some(want), "{name}");
    }
}

/// A name in mixed case finds the profile that folds to it. Dotless and dotted i are different
/// letters: `Baskı` is not `BASKI`, which comes first.
#[trial]
fn a_dotless_i_is_not_folded_into_i() {
    let profile = |name: &str, file: &str| InstalledProfile::new(file, name, false);
    let profiles = [profile("BASKI", "a.icc"), profile("baskı", "b.icc")];
    let found = |name: &str| find_installed(&profiles, name).map(|p| p.name.as_str());
    assert_eq!(found("Baskı"), Some("baskı"));
    assert_eq!(found("Baski"), Some("BASKI"));
    assert_eq!(found("BASK\u{130}"), None, "dotted capital I folds to i with a dot above");
}

/// An exactly spelled file name beats a description that only folds alike, as an exactly spelled
/// description does.
#[trial]
fn an_exact_file_name_wins_over_a_description_that_folds_alike() {
    let profiles = [InstalledProfile::new("a.icc", "press.icc", false), InstalledProfile::new("PRESS.icc", "Other", false)];
    assert_eq!(find_installed(&profiles, "PRESS.icc").map(|p| p.name.as_str()), Some("Other"));
    assert_eq!(find_installed(&profiles, "Press.ICC").map(|p| p.name.as_str()), Some("press.icc"), "no exact spelling: the first that folds alike");
}

/// The user's own profile folders include the one colord reads, wherever the user data lives.
#[trial]
fn the_linux_folders_include_the_user_data_icc_folder() {
    let home = std::env::temp_dir().join("home");
    let data = std::env::temp_dir().join("data");
    let os = |p: &Path| Some(p.as_os_str().to_owned());
    let default = linux_folders(os(&home), None);
    assert!(default.contains(&home.join(".local/share").join("icc")), "{default:?}");
    assert!(default.contains(&home.join(".color").join("icc")), "{default:?}");
    let moved = linux_folders(os(&home), os(&data));
    assert!(moved.contains(&data.join("icc")) && !moved.contains(&home.join(".local/share").join("icc")), "{moved:?}");
    let relative = linux_folders(os(&home), Some("data".into()));
    assert!(relative.contains(&home.join(".local/share").join("icc")), "a relative XDG_DATA_HOME is ignored: {relative:?}");
}
