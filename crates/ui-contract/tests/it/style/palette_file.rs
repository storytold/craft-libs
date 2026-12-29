//! The user palette file: what it applies, what it refuses, and when it reloads.

use std::path::Path;
use std::time::{Duration, Instant};

use craft_theme::{Rgba, contrast_ratio};
use craft_ui::style::palette_file::{ContrastPair, PaletteTokens, PaletteWatcher, Report, Set, Source, Value, WarningKind, apply};
use craft_ui::testing::trial;

/// A small token struct of the kind an app owns.
#[derive(Clone, Debug, PartialEq)]
struct Tokens {
    panel: Rgba,
    text: Rgba,
    accent: Rgba,
    radius: f64,
}

impl Tokens {
    fn preset() -> Self {
        Self { panel: Rgba([0x20, 0x20, 0x20, 255]), text: Rgba([0xee, 0xee, 0xee, 255]), accent: Rgba([0x40, 0x80, 0xff, 255]), radius: 4.0 }
    }
}

impl PaletteTokens for Tokens {
    fn set(&mut self, key: &str, value: Value) -> Set {
        match (key, value) {
            ("panel", Value::Color(c)) => self.panel = c,
            ("text", Value::Color(c)) => self.text = c,
            ("accent", Value::Color(c)) => self.accent = c,
            ("radius", Value::Number(n)) => self.radius = n,
            ("panel" | "text" | "accent" | "radius", _) => return Set::Invalid,
            _ => return Set::Unknown,
        }
        Set::Applied
    }

    fn color(&self, key: &str) -> Option<Rgba> {
        match key {
            "panel" => Some(self.panel),
            "text" => Some(self.text),
            "accent" => Some(self.accent),
            _ => None,
        }
    }
}

const PAIRS: &[ContrastPair] = &[ContrastPair::text("text", "panel"), ContrastPair::glyph("accent", "panel")];

fn applied(text: &str) -> (Tokens, craft_ui::style::palette_file::Report) {
    let mut tokens = Tokens::preset();
    let report = apply(&mut tokens, text, PAIRS);
    (tokens, report)
}

/// Colours in both forms and numbers land in the tokens; the report lists them.
#[trial]
fn palette_file_applies_colours_and_numbers() {
    let (tokens, report) = applied(r##"{ "accent": "#5DFFB0", "panel": "#050c0bcc", "radius": 9.5 }"##);
    assert_eq!(tokens.accent, Rgba([0x5d, 0xff, 0xb0, 255]));
    assert_eq!(tokens.panel, Rgba([0x05, 0x0c, 0x0b, 0xcc]));
    assert_eq!(tokens.radius, 9.5);
    assert!(!report.has_problems(), "{report:?}");
    assert_eq!(report.applied.len(), 3);
}

/// An empty object and an empty file change nothing and say nothing.
#[trial]
fn palette_file_empty_changes_nothing() {
    for text in ["{}", "  { }\n"] {
        let (tokens, report) = applied(text);
        assert_eq!(tokens, Tokens::preset());
        assert!(!report.has_problems() && report.applied.is_empty());
    }
}

/// Unknown keys and invalid values are reported by key, and the valid keys beside them still apply.
#[trial]
fn palette_file_ignores_what_it_cannot_apply() {
    let (tokens, report) =
        applied(r##"{ "bogus": "#ffffff", "accent": "#abc", "text": 5, "radius": "wide", "panel": true, "extra": null, "text2": 1, "radius2": 3 }"##);
    assert_eq!(tokens, Tokens::preset());
    let kind = |key: &str| report.warnings.iter().find(|w| w.key == key).map(|w| w.kind.clone());
    assert_eq!(kind("bogus"), Some(WarningKind::UnknownKey));
    assert_eq!(kind("text2"), Some(WarningKind::UnknownKey));
    for key in ["accent", "text", "radius", "panel", "extra"] {
        assert_eq!(kind(key), Some(WarningKind::InvalidValue), "{key}");
    }
    let (tokens, report) = applied(r##"{ "bogus": "#ffffff", "radius": 2, "accent": "oops" }"##);
    assert_eq!(tokens.radius, 2.0);
    assert_eq!(report.applied, ["radius"]);
    assert_eq!(report.warnings.len(), 2);
    // A signed byte is not a hex digit, even where the byte parser would read it as one.
    let (tokens, report) = applied(r##"{ "panel": "#+5+5+5" }"##);
    assert_eq!(tokens.panel, Tokens::preset().panel);
    assert_eq!(kind_of(&report, "panel"), Some(WarningKind::InvalidValue));
}

fn kind_of(report: &Report, key: &str) -> Option<WarningKind> {
    report.warnings.iter().find(|w| w.key == key).map(|w| w.kind.clone())
}

/// A file that is not a JSON object is ignored whole.
#[trial]
fn palette_file_not_an_object_is_ignored() {
    for text in ["", "[1]", "\"#ffffff\"", "{ \"accent\": ", "not json"] {
        let (tokens, report) = applied(text);
        assert_eq!(tokens, Tokens::preset(), "{text:?}");
        assert!(report.file_error.is_some() && report.applied.is_empty(), "{text:?}");
    }
}

/// An override that drops a pair below its ratio is refused, with both of the pair's overrides, and the app's own
/// value stays; the other keys still apply.
#[trial]
fn palette_file_refuses_unreadable_pairs() {
    let (tokens, report) = applied(r##"{ "text": "#303030", "radius": 8, "accent": "#40ff80" }"##);
    assert_eq!(tokens.text, Tokens::preset().text);
    assert_eq!(tokens.radius, 8.0);
    assert_eq!(tokens.accent, Rgba([0x40, 0xff, 0x80, 255]));
    assert_eq!(report.applied, ["accent", "radius"]);
    let warning = report.warnings.iter().find(|w| w.key == "text").expect("a warning for text");
    let WarningKind::Contrast { other, ratio, min } = &warning.kind else { panic!("{warning:?}") };
    assert_eq!(other, "panel");
    assert!(ratio < min);

    // Glyph pairs use the lower minimum: this accent reads at 3:1 but not at 4.5:1.
    let (tokens, _) = applied(r##"{ "accent": "#6a6a6a" }"##);
    let ratio = contrast_ratio(tokens.accent, tokens.panel);
    assert!((3.0..4.5).contains(&ratio), "{ratio}");
    assert_eq!(tokens.accent, Rgba([0x6a, 0x6a, 0x6a, 255]));

    // A new panel that the preset's text cannot sit on is refused, not the text.
    let (tokens, report) = applied(r##"{ "panel": "#f0f0f0" }"##);
    assert_eq!(tokens.panel, Tokens::preset().panel);
    assert!(report.applied.is_empty() && report.warnings.len() == 1);
}

/// A palette that changes both colours of a pair and keeps it readable is accepted, and a pair the preset already
/// misses only refuses an override that makes it worse.
#[trial]
fn palette_file_accepts_readable_pairs() {
    let (tokens, report) = applied(r##"{ "panel": "#f0f0f0", "text": "#101010" }"##);
    assert_eq!((tokens.panel, tokens.text), (Rgba([0xf0, 0xf0, 0xf0, 255]), Rgba([0x10, 0x10, 0x10, 255])));
    assert!(!report.has_problems());

    let mut tokens = Tokens { text: Rgba([0x30, 0x30, 0x30, 255]), ..Tokens::preset() };
    let report = apply(&mut tokens, r##"{ "text": "#282828" }"##, PAIRS);
    assert_eq!(tokens.text, Rgba([0x30, 0x30, 0x30, 255]), "a worse miss is refused");
    assert_eq!(report.warnings.len(), 1);
    let report = apply(&mut tokens, r##"{ "text": "#404040" }"##, PAIRS);
    assert_eq!(tokens.text, Rgba([0x40, 0x40, 0x40, 255]), "a better miss is kept");
    assert!(!report.has_problems());
}

fn write(path: &Path, text: &str, age: u64) {
    std::fs::write(path, text).expect("write");
    let file = std::fs::File::options().write(true).open(path).expect("open");
    file.set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + age)).expect("set mtime");
}

/// The watcher reports a file when it appears, when its modification time changes and when it goes; it checks at most
/// once per interval, and a file that never exists is never reported.
#[trial]
fn palette_file_watcher_reloads_on_change() {
    let dir = std::env::temp_dir().join(format!("craft-palette-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("theme.json");
    let _ = std::fs::remove_file(&path);
    let mut watcher = PaletteWatcher::new(&path);
    let mut now = Instant::now();
    let mut step = |watcher: &mut PaletteWatcher| {
        now += Duration::from_millis(1100);
        watcher.poll_at(now)
    };

    assert_eq!(step(&mut watcher), None, "no file, no change");
    write(&path, r##"{ "accent": "#112233" }"##, 0);
    assert!(matches!(step(&mut watcher), Some(Source::Text(t)) if t.contains("112233")));
    assert_eq!(step(&mut watcher), None, "unchanged");

    write(&path, r##"{ "accent": "#66ccaa" }"##, 5);
    let (tokens, report) = watcher.reload(now + Duration::from_millis(2200), Tokens::preset, PAIRS).expect("changed");
    assert_eq!(tokens.accent, Rgba([0x66, 0xcc, 0xaa, 255]));
    assert!(!report.has_problems());

    // Within the interval nothing is checked, even though the file changed.
    write(&path, "{}", 9);
    assert_eq!(watcher.poll_at(now + Duration::from_millis(2300)), None);
    let (tokens, _) = watcher.reload(now + Duration::from_millis(3400), Tokens::preset, PAIRS).expect("changed");
    assert_eq!(tokens, Tokens::preset(), "{{}} gives the preset back");

    std::fs::remove_file(&path).expect("remove");
    let (tokens, report) = watcher.reload(now + Duration::from_millis(4600), Tokens::preset, PAIRS).expect("removed");
    assert_eq!(tokens, Tokens::preset());
    assert!(!report.has_problems());
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// After a preset change, `reapply` makes the next reload rebuild from the new preset and re-apply the unchanged file
/// (or give the new preset alone without a file), without waiting for the interval; without it nothing is reported.
#[trial]
fn palette_file_reapply_after_preset_change() {
    let dir = std::env::temp_dir().join(format!("craft-palette-file-reapply-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("theme.json");
    write(&path, r##"{ "radius": 12 }"##, 0);
    let preset_a = Tokens::preset;
    let preset_b =
        || Tokens { panel: Rgba([0xf0, 0xf0, 0xf0, 255]), text: Rgba([0x10, 0x10, 0x10, 255]), accent: Rgba([0x00, 0x00, 0xff, 255]), radius: 8.0 };
    let mut watcher = PaletteWatcher::new(&path);
    let now = Instant::now();
    let (tokens, _) = watcher.reload(now, preset_a, PAIRS).expect("first load");
    assert_eq!(tokens.radius, 12.0);
    assert!(watcher.reload(now + Duration::from_millis(1100), preset_b, PAIRS).is_none(), "unchanged file is not reported without reapply");

    watcher.reapply();
    let (tokens, report) = watcher.reload(now + Duration::from_millis(1200), preset_b, PAIRS).expect("reapplied within the interval");
    assert_eq!(tokens, Tokens { radius: 12.0, ..preset_b() });
    assert!(!report.has_problems());
    assert!(watcher.reload(now + Duration::from_millis(2400), preset_a, PAIRS).is_none(), "reapply is one-shot");

    std::fs::remove_file(&path).expect("remove");
    let (tokens, _) = watcher.reload(now + Duration::from_millis(3600), preset_a, PAIRS).expect("removed");
    assert_eq!(tokens, Tokens::preset());
    watcher.reapply();
    let (tokens, report) = watcher.reload(now + Duration::from_millis(3700), preset_b, PAIRS).expect("reapplied without a file");
    assert_eq!(tokens, preset_b());
    assert!(!report.has_problems());
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// A file over the size limit is not read.
#[trial]
fn palette_file_too_large_is_unreadable() {
    let dir = std::env::temp_dir().join(format!("craft-palette-file-big-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("theme.json");
    write(&path, &format!("{{ \"radius\": 1 }}{}", " ".repeat(70_000)), 0);
    let mut watcher = PaletteWatcher::new(&path);
    let (tokens, report) = watcher.reload(Instant::now(), Tokens::preset, PAIRS).expect("changed");
    assert_eq!(tokens, Tokens::preset());
    assert!(report.file_error.is_some());
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// Sets the mode of `path`; returns false when the file is still readable (running as root), so the caller skips.
#[cfg(unix)]
fn deny_read(path: &Path, mode: u32) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    mode != 0 || std::fs::File::open(path).is_err()
}

#[cfg(unix)]
fn restore(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// A file known to be over the limit is rejected from its metadata length, without opening it.
#[cfg(unix)]
#[trial]
fn palette_file_too_large_is_not_opened() {
    let dir = std::env::temp_dir().join(format!("craft-palette-file-big-noopen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("theme.json");
    write(&path, &" ".repeat(70_000), 0);
    if deny_read(&path, 0) {
        let mut watcher = PaletteWatcher::new(&path);
        let source = watcher.poll_at(Instant::now()).expect("reported");
        assert!(matches!(&source, Source::Unreadable(m) if m.contains("larger than")), "{source:?}");
    }
    restore(&path);
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// A file that cannot be read is read again at the next check once it can be, although its stamp is unchanged.
#[cfg(unix)]
#[trial]
fn palette_file_read_failure_is_retried() {
    let dir = std::env::temp_dir().join(format!("craft-palette-file-retry-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("theme.json");
    write(&path, r##"{ "accent": "#112233" }"##, 0);
    if deny_read(&path, 0) {
        let mut watcher = PaletteWatcher::new(&path);
        let mut now = Instant::now();
        assert!(matches!(watcher.poll_at(now), Some(Source::Unreadable(_))));
        now += Duration::from_millis(1100);
        assert_eq!(watcher.poll_at(now), None, "the same failure is not reported again");
        deny_read(&path, 0o644);
        now += Duration::from_millis(1100);
        assert!(matches!(watcher.poll_at(now), Some(Source::Text(t)) if t.contains("112233")));
        now += Duration::from_millis(1100);
        assert_eq!(watcher.poll_at(now), None, "a successful read is not repeated");
    }
    restore(&path);
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

/// A stat failure other than "not found" is reported, on the first check and after a load, and recovers.
#[cfg(unix)]
#[trial]
fn palette_file_stat_failure_is_reported() {
    let dir = std::env::temp_dir().join(format!("craft-palette-file-stat-{}", std::process::id()));
    let inner = dir.join("app");
    std::fs::create_dir_all(&inner).expect("dir");
    let path = inner.join("theme.json");
    write(&path, "{}", 0);
    let mut watcher = PaletteWatcher::new(&path);
    let mut now = Instant::now();
    assert!(matches!(watcher.poll_at(now), Some(Source::Text(_))));
    if deny_read(&inner, 0) {
        now += Duration::from_millis(1100);
        assert!(matches!(watcher.poll_at(now), Some(Source::Unreadable(_))), "after a load");
        let mut first = PaletteWatcher::new(&path);
        assert!(matches!(first.poll_at(now), Some(Source::Unreadable(_))), "on the first check");
        deny_read(&inner, 0o755);
        now += Duration::from_millis(1100);
        assert!(matches!(watcher.poll_at(now), Some(Source::Text(_))), "recovers");
    }
    restore(&inner);
    std::fs::remove_dir_all(&dir).expect("cleanup");
}
