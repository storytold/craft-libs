//! Trials of what a preset does to the settings an app leaves out, and they to it.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::host::{PdfExportHost, hidden};
use super::{PdfExportWords, applied, differences, edited, reference_of};
use crate::testing::trial;
use craft_pdf::settings::{Choice as _, PdfSettings, Standard, builtin_presets};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PASSWORDS: [&str; 2] = ["security.openPassword", "security.permissionsPassword"];
/// The settings a standard changes to what its files can have.
const LIMITED: [&str; 6] = ["compatibility", "preserveEditing", "createLayers", "output.profiles", PASSWORDS[0], PASSWORDS[1]];

/// An app that leaves out the rows at these paths.
struct Without<'a>(&'a [&'a str]);

impl PdfExportHost for Without<'_> {
    fn shows(&self, path: &str) -> bool {
        !self.0.contains(&path)
    }
}

/// Every setting by its path, the passwords too: all that serde writes, whatever the dialog knows of.
type Flat = BTreeMap<String, Value>;

fn flat(settings: &PdfSettings) -> Flat {
    fn walk(value: &Value, at: &str, out: &mut Flat) {
        let Some(map) = value.as_object() else {
            out.insert(at.to_owned(), value.clone());
            return;
        };
        for (key, value) in map {
            walk(value, &if at.is_empty() { key.clone() } else { format!("{at}.{key}") }, out);
        }
    }
    let mut out = Flat::new();
    walk(&serde_json::to_value(settings).expect("the settings"), "", &mut out);
    for (path, password) in PASSWORDS.into_iter().zip([&settings.security.open_password, &settings.security.permissions_password]) {
        out.insert(path.to_owned(), json!(password));
    }
    out
}

fn unflat(flat: &Flat) -> PdfSettings {
    let mut tree = serde_json::to_value(PdfSettings::default()).expect("the default settings");
    for (path, value) in flat {
        if let Some(place) = tree.pointer_mut(&format!("/{}", path.replace('.', "/"))) {
            *place = value.clone();
        }
    }
    let mut settings: PdfSettings = serde_json::from_value(tree).expect("the settings");
    [settings.security.open_password, settings.security.permissions_password] = PASSWORDS.map(|path| text(flat, path).to_owned());
    settings
}

fn text<'a>(flat: &'a Flat, path: &str) -> &'a str {
    flat.get(path).and_then(Value::as_str).unwrap_or_default()
}

/// Settings that differ from the defaults in every one but the standard.
fn other() -> PdfSettings {
    serde_json::from_value(json!({
        "compatibility": "1.6", "preserveEditing": true, "thumbnails": true, "fastWebView": true, "viewAfterSaving": true,
        "createLayers": true, "includeNonPrinting": true, "longPagesInPoints": false, "flattenerPreset": "Low Resolution",
        "compression": {
            "color": { "downsample": "average", "ppi": 100.0, "abovePpi": 101.0, "compression": "zip", "quality": "low" },
            "gray": { "downsample": "subsample", "ppi": 102.0, "abovePpi": 103.0, "compression": "jpeg", "quality": "high" },
            "mono": { "downsample": "bicubic", "ppi": 104.0, "abovePpi": 105.0, "compression": "runLength" },
            "compressText": false
        },
        "marks": { "trim": true, "registration": true, "colorBars": true, "pageInfo": true, "kind": "japanese", "weight": 0.5, "offset": 7.0 },
        "bleed": { "useDocument": true, "top": 1.0, "bottom": 2.0, "left": 3.0, "right": 4.0 },
        "output": {
            "conversion": "destination", "destination": "Document CMYK", "profiles": "all", "outputIntent": "P", "outputCondition": "C",
            "outputConditionId": "I", "registry": "R", "trapped": true
        },
        "advanced": { "fontSubsetPercent": 50.0, "outlineText": true, "overprint": "discard" },
        "security": { "printing": "none", "changes": "forms", "copy": false, "screenReader": false, "plaintextMetadata": false }
    }))
    .expect("the settings")
}

/// The built-in presets, and one with each standard that keeps a profile choice of its own.
fn presets() -> Vec<(String, PdfSettings)> {
    let own = Standard::ALL.iter().map(|standard| {
        let mut settings = PdfSettings { standard: *standard, compatibility: standard.version(), ..other() };
        settings.preserve_editing = *standard == Standard::None;
        settings.create_layers = standard.allows_layers();
        (format!("own {}", standard.id()), settings)
    });
    builtin_presets("App").into_iter().map(|preset| (preset.name, preset.settings)).chain(own).collect()
}

/// The app's settings: `standard`, and in every other one a value that `preset` does not have.
fn held(standard: Standard, preset: &Flat) -> Flat {
    let (defaults, mut other) = (flat(&PdfSettings::default()), flat(&other()));
    other.extend([(PASSWORDS[0].to_owned(), json!("open")), (PASSWORDS[1].to_owned(), json!("owner"))]);
    for (path, value) in &mut other {
        if preset.get(path) == Some(&*value) {
            *value = defaults.get(path).cloned().unwrap_or_default();
        }
        assert!(path == "standard" || preset.get(path) != Some(&*value), "the app's {path} differs from the preset's");
    }
    other.insert("standard".to_owned(), json!(standard.id()));
    other
}

/// Whether leaving out the row at `row` leaves out the setting at `path`.
fn covers(row: &str, path: &str) -> bool {
    match row {
        "marks" => path.starts_with("marks.") || path.starts_with("bleed."),
        "bleed.top" => path.starts_with("bleed.") && path != "bleed.useDocument",
        _ => row == path,
    }
}

/// What a file of `standard` has of `value`, the setting at `path`.
fn allowed(standard: &str, path: &str, value: &Value) -> Value {
    let (versions, version): (&[&str], &str) = match standard {
        "none" => return value.clone(),
        "pdfA2b" => (&["1.4", "1.5", "1.6", "1.7"], "1.7"),
        "pdfX4" => (&["1.4", "1.5", "1.6"], "1.6"),
        _ => (&["1.3", "1.4"], "1.3"),
    };
    match path {
        "compatibility" if value.as_str().is_none_or(|id| !versions.contains(&id)) => json!(version),
        "preserveEditing" => json!(false),
        "createLayers" if matches!(standard, "pdfX1a" | "pdfX3") => json!(false),
        "output.profiles" if matches!(standard, "pdfX3" | "pdfX4") => Value::Null,
        _ if PASSWORDS.contains(&path) => json!(""),
        _ => value.clone(),
    }
}

/// The documented rule: a setting left out is the app's, as far as the standard allows it, and one that is shown is the
/// preset's, which only a standard left out can limit.
fn expected(left_out: &[&str], held: &Flat, preset: &Flat) -> Flat {
    let out = |path: &str| left_out.iter().any(|row| covers(row, path));
    let standard = text(if out("standard") { held } else { preset }, "standard");
    let of_preset = standard == text(preset, "standard");
    let value = |path: &String, own: &Value| match out(path) {
        true => allowed(standard, path, held.get(path).unwrap_or(own)),
        false if of_preset => own.clone(),
        false => allowed(standard, path, own),
    };
    preset.iter().map(|(path, own)| (path.clone(), value(path, own))).collect()
}

/// Picks `preset` over `held`, edits what the app shows, and puts the preset back.
fn check(left_out: &[&str], held: &Flat, preset: &PdfSettings, case: &str) {
    let hidden = hidden(&Without(left_out));
    let wanted = expected(left_out, held, &flat(preset));
    let unmodified = |work: &PdfSettings, when: &str| {
        assert!(!edited(&hidden, work, preset), "{when}, {case}: not modified");
        let listed = differences(&PdfExportWords::default(), work, &reference_of(&hidden, work, preset.clone()));
        assert!(listed.is_empty(), "{when}, {case}: {listed:?}");
    };
    let picked = applied(&hidden, &unflat(held), preset.clone());
    assert_eq!(flat(&picked), wanted, "picked, {case}");
    unmodified(&picked, "picked");

    let mut own = wanted.clone();
    own.extend(held.iter().filter(|(path, _)| left_out.iter().any(|row| covers(row, path))).map(|(path, value)| (path.clone(), value.clone())));
    unmodified(&unflat(&own), "with the app's values written back");

    let mut changed = picked;
    if !left_out.contains(&"thumbnails") {
        changed.thumbnails = !changed.thumbnails;
    } else if !left_out.contains(&"fastWebView") {
        changed.fast_web_view = !changed.fast_web_view;
    } else {
        return;
    }
    assert!(edited(&hidden, &changed, preset), "{case}: modified by a row the app shows");
    let reset = applied(&hidden, &changed, preset.clone());
    assert_eq!(flat(&reset), wanted, "Reset, {case}");
    unmodified(&reset, "Reset");
}

/// Every setting left out in turn, the whole of Marks, the standard with each setting it limits, and all at once: a preset
/// that differs in all of them gives what the docs of `PdfExportHost::shows` say, and is not modified by it.
#[trial]
fn a_setting_left_out_keeps_its_value_and_never_touches_the_preset() {
    let sides = ["bleed.bottom", "bleed.left", "bleed.right"];
    let paths = flat(&PdfSettings::default());
    let rows: Vec<&str> = paths.keys().map(String::as_str).filter(|path| !sides.contains(path)).collect();
    let mut cases: Vec<Vec<&str>> = rows.iter().map(|row| vec![*row]).collect();
    cases.push(vec!["marks"]);
    cases.extend(LIMITED.map(|path| vec!["standard", path]));
    cases.push(rows);
    for (name, preset) in presets() {
        for left_out in &cases {
            // The app's own standard counts only where it is left out.
            let standards = if left_out.contains(&"standard") { Standard::ALL } else { &[Standard::None] };
            for standard in standards {
                let case = format!("{name:?} over {} without {left_out:?}", standard.id());
                check(left_out, &held(*standard, &flat(&preset)), &preset, &case);
            }
        }
    }
}

/// An app can build a preset with a number that no file holds. It overwrites nothing the app leaves out.
#[trial]
fn a_preset_with_a_nan_keeps_what_an_app_leaves_out() {
    let mut held = PdfSettings { thumbnails: true, ..PdfSettings::default() };
    held.security.open_password = "open".to_owned();
    let mut preset = PdfSettings::default();
    preset.marks.offset = f64::NAN;
    let picked = applied(&hidden(&Without(&["thumbnails", "security.openPassword"])), &held, preset);
    assert!(picked.marks.offset.is_nan(), "the preset is applied");
    assert_eq!((picked.thumbnails, picked.security.open_password.as_str()), (true, "open"));
}
