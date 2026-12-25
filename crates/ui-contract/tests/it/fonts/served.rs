//! Served faces: ordered like embedded ones, fetched through a `FontFetcher` when the UI needs them.

use std::sync::{Arc, Mutex};

use craft_fonts_build::{EmbeddedFace, ServedFace};
use craft_ui::fonts::{CjkRows, Family, FetchDone, FetchWake, FontFetcher, FontRef, I18nScripts, SystemFonts, UiFonts};
use craft_ui::testing::{Frames, trial};
use egui::epaint::text::Blob;
use egui::{FontFamily, FontId};

const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");
/// Noto Sans with Vietnamese ổ but not ẫ.
const NOTO_SANS_LATIN: &[u8] = include_bytes!("../../fonts/NotoSans-test.ttf");
/// Noto Sans Symbols' ⌃ ⎋ and Noto Sans Symbols 2's ⌥ ⌫ ⏎: the keyboard keys are split between them.
const SYMBOLS: &[u8] = include_bytes!("../../fonts/NotoSansSymbols-test.ttf");
const SYMBOLS_2: &[u8] = include_bytes!("../../fonts/NotoSansSymbols2-test.ttf");

const OFFERED: &[&str] = &["en", "ar", "ja", "zh-CN", "zh-TW", "zh-HK", "ko", "th", "ka", "ru"];

/// Coverage of every character, for faces whose tests are about scripts.
const ALL: &[u8] = &[0, 0xFF, 0xFF, 0x43];

const fn served(family: &'static str, style: &'static str, scripts: &'static [&'static str], url: &'static str, index: u32) -> ServedFace {
    ServedFace { family, style, scripts, index, url, size: 1, integrity: "", coverage: ALL }
}

fn coverage_of(font: &[u8]) -> &'static [u8] {
    Box::leak(craft_fonts_build::coverage::of_face(font, 0).expect("a font").into_boxed_slice())
}

fn egui_face(name: &str) -> egui::FontData {
    (**craft_ui::fonts::deflated_default_definitions().font_data.get(name).expect("an egui default face")).clone()
}

fn web_fonts(ui_language: &str, served: &[ServedFace]) -> UiFonts<'static> {
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("mono", egui_face("Hack"), &[FontRef::monospace()])
        .family(Family::named("semibold").weight(600))
        .served_faces(served)
        .languages(OFFERED)
        .ui_language(ui_language)
        .system_fonts(SystemFonts::Off)
}

/// craft-fonts' faces for Latin, Greek and Cyrillic, symbols and emoji, as a web build serves them.
const SERVED_SYMBOLS: &[ServedFace] = &[
    served("Noto Sans", "Regular", &["Latn", "Cyrl", "Grek", "Deva"], "fonts/noto-sans/NotoSans.ttf", 0),
    served("Noto Color Emoji", "Regular", &["Zsye"], "fonts/noto-color-emoji/NotoColorEmoji.ttf", 0),
    served("Noto Sans Symbols", "Regular", &["Zsym"], "fonts/noto-sans-symbols/NotoSansSymbols.ttf", 0),
    served("Noto Sans Symbols 2", "Regular", &["Zsym"], "fonts/noto-sans-symbols-2/NotoSansSymbols2-Regular.ttf", 0),
    served("Noto Sans Math", "Regular", &["Zmth", "Zsym"], "fonts/noto-sans-math/NotoSansMath-Regular.ttf", 0),
];

/// Fetches nothing until the test answers, on a clock the test moves.
#[derive(Default)]
struct FakeFetch {
    pending: Mutex<Vec<(&'static str, &'static str, FetchDone)>>,
    requested: Mutex<Vec<&'static str>>,
    now: Mutex<f64>,
    timers: Mutex<Vec<(f64, FetchWake)>>,
}

impl FontFetcher for FakeFetch {
    fn fetch(&self, url: &'static str, integrity: &'static str, done: FetchDone) {
        self.requested.lock().expect("lock").push(url);
        self.pending.lock().expect("lock").push((url, integrity, done));
    }

    fn now(&self) -> f64 {
        *self.now.lock().expect("lock")
    }

    fn after(&self, seconds: f64, wake: FetchWake) {
        let at = self.now() + seconds;
        self.timers.lock().expect("lock").push((at, wake));
    }
}

impl FakeFetch {
    /// The URLs requested since the last call.
    fn requested(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.requested.lock().expect("lock"))
    }

    fn answer(&self, url: &str, result: Result<&[u8], &str>) {
        self.answer_checked(url, None, result);
    }

    /// Answers the request for `url` made with `integrity` (any, for `None`).
    fn answer_checked(&self, url: &str, integrity: Option<&str>, result: Result<&[u8], &str>) {
        let mut pending = self.pending.lock().expect("lock");
        let i = pending
            .iter()
            .position(|(u, checked, _)| *u == url && integrity.is_none_or(|wanted| wanted == *checked))
            .unwrap_or_else(|| panic!("{url} is not being fetched"));
        let (.., done) = pending.remove(i);
        drop(pending);
        done(result.map(<[u8]>::to_vec).map_err(str::to_owned));
    }

    fn wait(&self, seconds: f64) {
        let now = {
            let mut now = self.now.lock().expect("lock");
            *now += seconds;
            *now
        };
        let due: Vec<_> = {
            let mut timers = self.timers.lock().expect("lock");
            let (due, later) = std::mem::take(&mut *timers).into_iter().partition(|(at, _)| *at <= now);
            *timers = later;
            due
        };
        for (_, wake) in due {
            wake();
        }
    }
}

const NOTO_SANS_URL: &str = "fonts/noto-sans/NotoSans.ttf";
const SYMBOLS_2_URL: &str = "fonts/noto-sans-symbols-2/NotoSansSymbols2-Regular.ttf";
const MATH_URL: &str = "fonts/noto-sans-math/NotoSansMath-Regular.ttf";

/// An English UI on the web whose faces lack Vietnamese ổ and the keyboard keys, with `fetch`
/// fetching its served faces; and whether the context draws a character, as a pass would ask.
fn web_context(fetch: &Arc<FakeFetch>) -> (egui::Context, impl FnMut(char) -> bool) {
    let mut faces = SERVED_SYMBOLS.to_vec();
    faces[0].coverage = coverage_of(NOTO_SANS_LATIN);
    faces[2].coverage = coverage_of(SYMBOLS);
    faces[3].coverage = coverage_of(SYMBOLS_2);
    // Arrows and technical symbols, ⌥ and ⇥ among them; never served.
    faces[4].coverage = craft_fonts_build::coverage::encode(&[(0x2190, 0x21FF), (0x2300, 0x23FF)]).leak();
    web_context_with("en", &faces, fetch)
}

/// A web context in `ui_language` with these served faces, fetched by `fetch`; and whether the
/// context draws a character, as a pass would ask.
fn web_context_with(ui_language: &str, faces: &[ServedFace], fetch: &Arc<FakeFetch>) -> (egui::Context, impl FnMut(char) -> bool + use<>) {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    web_fonts(ui_language, faces).fetcher(Arc::clone(fetch) as Arc<dyn FontFetcher>).install(&ctx);
    let draws = {
        let ctx = ctx.clone();
        move |c: char| {
            frames.frame(vec![], |_| {});
            ctx.fonts_mut(|f| f.has_glyph(&FontId::proportional(14.0), c))
        }
    };
    (ctx, draws)
}

#[trial]
fn a_missing_character_fetches_only_the_face_that_draws_it() {
    let fetch = Arc::new(FakeFetch::default());
    let (_ctx, mut draws) = web_context(&fetch);
    assert!(fetch.requested().is_empty(), "English needs no served face up front");

    assert!(!draws('ổ'));
    assert_eq!(fetch.requested(), [NOTO_SANS_URL]);
    // While a face is on its way, characters it draws wait for it.
    assert!(!draws('ạ'));
    assert!(fetch.requested().is_empty());
    fetch.answer(NOTO_SANS_URL, Ok(NOTO_SANS_LATIN));
    assert!(draws('ổ') && draws('ạ'));

    // ⌥ is in the second symbol face only: the first is never fetched for it.
    assert!(!draws('⌥'));
    assert_eq!(fetch.requested(), [SYMBOLS_2_URL]);
    fetch.answer(SYMBOLS_2_URL, Ok(SYMBOLS_2));
    assert!(draws('⌥') && draws('⌫'));
    assert!(fetch.requested().is_empty());

    // A letter no served face has fetches nothing.
    assert!(!draws('ẫ'));
    assert!(fetch.requested().is_empty(), "the emoji face is never a candidate for letters or keys");
}

#[trial]
fn bytes_fetched_under_one_integrity_never_reach_a_face_requiring_another() {
    const URL: &str = "fonts/shared.ttf";
    const STRICT: &str = "sha256-strict";
    // Two faces of one file: one needs no integrity check, the other a strict one.
    let faces = [
        served("Noto Sans Arabic", "Regular", &["Arab"], URL, 0),
        ServedFace { integrity: STRICT, ..served("Noto Sans Thai", "Regular", &["Thai"], URL, 0) },
    ];
    let installed = |ctx: &egui::Context, name: &str| ctx.fonts(|f| f.definitions().font_data.contains_key(name));

    let fetch = Arc::new(FakeFetch::default());
    let (ctx, mut draws) = web_context_with("en", &faces, &fetch);
    assert!(!draws('ก'));
    assert_eq!(fetch.requested(), [URL]);
    fetch.answer_checked(URL, Some(STRICT), Ok(ARABIC));
    draws('ก');
    assert!(installed(&ctx, "Noto Sans Thai Regular"));
    assert!(!installed(&ctx, "Noto Sans Arabic Regular"), "fetched under a strict check: the unchecked face does not take it");

    let fetch = Arc::new(FakeFetch::default());
    let (ctx, mut draws) = web_context_with("en", &faces, &fetch);
    assert!(!draws('ع'));
    fetch.answer_checked(URL, Some(""), Ok(ARABIC));
    assert!(draws('ع'));
    assert!(!installed(&ctx, "Noto Sans Thai Regular"), "fetched without a check: the strict face does not take it");
}

#[trial]
fn a_failed_download_moves_on_and_is_retried_later() {
    let fetch = Arc::new(FakeFetch::default());
    let (_ctx, mut draws) = web_context(&fetch);

    assert!(!draws('⌥'));
    assert_eq!(fetch.requested(), [SYMBOLS_2_URL]);
    fetch.answer(SYMBOLS_2_URL, Err("HTTP 503"));
    // The next face that draws it is fetched at once.
    assert!(!draws('⌥'));
    assert_eq!(fetch.requested(), [MATH_URL]);
    fetch.answer(MATH_URL, Err("HTTP 503"));
    assert!(!draws('⌥'));
    assert!(fetch.requested().is_empty(), "failed faces wait for their retry time");

    // Failures of one script don't stop another's face.
    assert!(!draws('ổ'));
    assert_eq!(fetch.requested(), [NOTO_SANS_URL]);
    fetch.answer(NOTO_SANS_URL, Ok(NOTO_SANS_LATIN));
    assert!(draws('ổ'));

    // At their retry time the failed faces are fetched again, in order.
    fetch.wait(1.0);
    assert!(!draws('⌥'));
    assert!(fetch.requested().is_empty());
    fetch.wait(1.0);
    assert!(!draws('⌥'));
    assert_eq!(fetch.requested(), [SYMBOLS_2_URL]);
    fetch.answer(SYMBOLS_2_URL, Ok(SYMBOLS_2));
    assert!(draws('⌥'));

    // A face that fails again waits twice as long.
    assert!(!draws('⇥'));
    assert_eq!(fetch.requested(), [MATH_URL]);
    fetch.answer(MATH_URL, Err("HTTP 503"));
    fetch.wait(3.0);
    assert!(!draws('⇥'));
    assert!(fetch.requested().is_empty());
    fetch.wait(1.0);
    assert!(!draws('⇥'));
    assert_eq!(fetch.requested(), [MATH_URL]);
}

const ARABIC_URL: &str = "fonts/noto-sans-arabic/NotoSansArabic.ttf";

/// A fitted CJK fallback regains its original tweaks when it becomes a family lead.
#[trial]
fn a_configured_cjk_fallback_restores_its_tweak_when_promoted() {
    let proportional = FontRef::proportional();
    let monospace = FontRef::monospace();
    let cjk = EmbeddedFace {
        family: "Noto Sans CJK SC",
        style: "Regular",
        scripts: &["Hans"],
        bytes: include_bytes!("../../fonts/NotoSansCJKsc-test.otf"),
        index: 0,
        role: None,
    };
    let name = cjk.name();
    let mut primary = egui_face("Ubuntu-Light");
    primary.tweak.scale *= 0.25;
    primary.tweak.y_offset += 0.25;
    // The bold download backs up the proportional primary. The regular monospace family skips it.
    let latin = served("Served Latin", "Bold", &["Latn"], NOTO_SANS_URL, 0);
    let fonts = |rows| {
        UiFonts::new(&I18nScripts)
            .app_face("ui", primary.clone(), &[proportional.clone(), monospace.clone()])
            .family(Family::proportional().weight(600))
            .craft_faces(&[cjk])
            .served_faces(&[latin])
            .system_fonts(SystemFonts::Off)
            .cjk_rows(rows)
    };
    let original = fonts(CjkRows::Grow).stack().flat_definitions();
    let original = &original.font_data[&name].tweak;
    let mut stack = fonts(CjkRows::Fit).stack();
    assert_ne!(&stack.flat_definitions().font_data[&name].tweak, original, "the configured fallback starts out fitted");

    stack.remove("ui");
    assert_eq!(stack.chain(&monospace).first(), Some(&name), "the CJK face now leads the monospace family");
    assert_eq!(stack.chain(&proportional).first(), Some(&latin.name()), "the proportional family waits for its served lead");
    let bytes: Blob = Arc::new(NOTO_SANS_LATIN);
    stack.provide(latin.url, &bytes);
    assert_eq!(&stack.flat_definitions().font_data[&name].tweak, original, "the new monospace lead regains its original scale and offsets");
}

/// An embedded CJK fallback waits for the served lead and then fits the same rows as with an embedded lead.
#[trial]
fn an_embedded_cjk_fallback_waits_for_the_served_lead() {
    let arabic = served("Noto Sans Arabic", "Regular", &["Arab"], ARABIC_URL, 0);
    let embedded_arabic = EmbeddedFace { family: arabic.family, style: arabic.style, scripts: arabic.scripts, bytes: ARABIC, index: 0, role: None };
    let cjk = EmbeddedFace {
        family: "Noto Sans CJK SC",
        style: "Regular",
        scripts: &["Hans"],
        bytes: include_bytes!("../../fonts/NotoSansCJKsc-test.otf"),
        index: 0,
        role: None,
    };
    let mut latin = egui_face("Ubuntu-Light");
    latin.tweak.scale *= 0.25;
    let fonts = || {
        UiFonts::new(&I18nScripts)
            .app_face("ui", latin.clone(), &[FontRef::proportional()])
            .craft_faces(&[cjk])
            .ui_language("ar")
            .system_fonts(SystemFonts::Off)
    };
    let name = cjk.name();
    let baseline = fonts().cjk_rows(CjkRows::Grow).stack().flat_definitions();
    let mut stack = fonts().served_faces(&[arabic]).stack();
    assert_eq!(stack.chain(&FontRef::proportional()).first(), Some(&arabic.name()), "the pending Arabic face leads the chain");
    assert_eq!(stack.flat_definitions().font_data[&name].tweak, baseline.font_data[&name].tweak, "the fallback waits for the Arabic lead");

    let bytes: Blob = Arc::new(ARABIC);
    stack.provide(ARABIC_URL, &bytes);
    let fitted = stack.flat_definitions();
    let reference = fonts().craft_faces(&[embedded_arabic]).stack().flat_definitions();
    assert_ne!(fitted.font_data[&name].tweak, baseline.font_data[&name].tweak, "the fallback fits once the Arabic lead arrives");
    assert_eq!(fitted.font_data[&name].tweak, reference.font_data[&name].tweak, "the downloaded lead gives the same fit as the embedded lead");
}

/// A served CJK fallback downloaded before the lead fits when the lead arrives.
#[trial]
fn a_served_cjk_fallback_waits_for_the_served_lead() {
    let arabic = served("Noto Sans Arabic", "Regular", &["Arab"], ARABIC_URL, 0);
    let cjk = served("Noto Sans CJK SC", "Regular", &["Hans"], "fonts/cjk.otf", 0);
    let fonts = web_fonts("ar", &[arabic, cjk]);
    let arabic_bytes: Blob = Arc::new(ARABIC);
    let cjk_bytes: Blob = Arc::new(include_bytes!("../../fonts/NotoSansCJKsc-test.otf").as_slice());
    let name = cjk.name();
    let mut stack = fonts.stack();
    assert_eq!(stack.chain(&FontRef::proportional()).first(), Some(&arabic.name()), "the pending Arabic face leads the chain");
    stack.provide(cjk.url, &cjk_bytes);
    let waiting = stack.flat_definitions();
    let mut baseline = egui::FontData::from_blob(Arc::clone(&cjk_bytes), cjk.index).tweak;
    baseline.set_baseline_fallback(true);
    assert_eq!(waiting.font_data[&name].tweak, baseline, "the downloaded fallback waits with its baseline metrics");

    stack.provide(arabic.url, &arabic_bytes);
    let fitted = stack.flat_definitions();
    let mut reference = fonts.stack();
    reference.provide(arabic.url, &arabic_bytes);
    reference.provide(cjk.url, &cjk_bytes);
    assert_ne!(fitted.font_data[&name].tweak, baseline, "the fallback fits when the lead arrives");
    assert_eq!(fitted.font_data[&name].tweak, reference.flat_definitions().font_data[&name].tweak, "both download orders give the same fit");
}

/// Replacing a fitted served fallback preserves the replacement file's weight coordinates.
#[trial]
fn a_replaced_served_cjk_fallback_is_fitted_with_its_own_tweak() {
    const URL: &str = "fonts/cjk.otf";
    let face = served("Noto Sans CJK SC", "Regular", &["Hans"], URL, 0);
    let name = face.name();
    let cjk: Blob = Arc::new(include_bytes!("../../fonts/NotoSansCJKsc-test.otf").as_slice());
    let variable: Blob = Arc::new(ARABIC);
    for system in [SystemFonts::Off, SystemFonts::BeforeCraft] {
        let fonts = web_fonts("en", &[face]).system_fonts(system).cjk_rows(CjkRows::Fit);
        let mut stack = fonts.stack();
        stack.provide(URL, &cjk);
        let original = stack.flat_definitions();

        let mut fresh = fonts.stack();
        fresh.provide(URL, &variable);
        let fresh = fresh.flat_definitions();
        let expected = &fresh.font_data[&name].tweak;
        assert_ne!(original.font_data[&name].tweak.coords, expected.coords, "the replacement has different weight coordinates");

        stack.provide(URL, &variable);
        assert_eq!(&stack.flat_definitions().font_data[&name].tweak, expected, "the replacement fits like a fresh download");
    }
}

/// A language change installs the fonts anew in the same context: a face fetched before it stays, and is not fetched
/// again.
#[trial]
fn a_fetched_face_survives_a_reinstall() {
    let faces = [ServedFace { coverage: coverage_of(ARABIC), ..served("Noto Sans Arabic", "Regular", &["Arab"], ARABIC_URL, 0) }];
    let fetch = Arc::new(FakeFetch::default());
    let (ctx, mut draws) = web_context_with("en", &faces, &fetch);
    assert!(!draws('ع'));
    assert_eq!(fetch.requested(), [ARABIC_URL]);
    fetch.answer(ARABIC_URL, Ok(ARABIC));
    assert!(draws('ع'));

    web_fonts("ru", &faces).fetcher(Arc::clone(&fetch) as Arc<dyn FontFetcher>).install(&ctx);
    assert!(draws('ع'), "the fetched face is installed again");
    assert!(fetch.requested().is_empty(), "nothing is fetched again");
}

/// Of two served faces that draw Han, the interface language's comes first in the proportional chain, whichever was
/// fetched first.
#[trial]
fn the_interface_languages_served_face_leads() {
    const JP_URL: &str = "fonts/noto-sans-cjk-jp/NotoSansCJKjp.otf";
    const SC_URL: &str = "fonts/noto-sans-cjk-sc/NotoSansCJKsc.otf";
    let han = (0x4E00, 0x9FFF);
    let faces = [
        ServedFace {
            coverage: craft_fonts_build::coverage::encode(&[(0x3040, 0x30FF), han]).leak(),
            ..served("Noto Sans CJK JP", "Regular", &["Jpan"], JP_URL, 0)
        },
        ServedFace { coverage: craft_fonts_build::coverage::encode(&[han]).leak(), ..served("Noto Sans CJK SC", "Regular", &["Hans"], SC_URL, 0) },
    ];
    let fetch = Arc::new(FakeFetch::default());
    let (ctx, mut draws) = web_context_with("zh-CN", &faces, &fetch);
    // Kana only the Japanese face covers, and Han, which the Simplified Chinese face draws first in this UI.
    draws('あ');
    draws('中');
    let mut asked = fetch.requested();
    asked.sort_unstable();
    assert_eq!(asked, [JP_URL, SC_URL], "kana asks for the Japanese face, Han for the Simplified Chinese one");
    // The Japanese face arrives first.
    fetch.answer(JP_URL, Ok(NOTO_SANS_LATIN));
    draws('あ');
    fetch.answer(SC_URL, Ok(include_bytes!("../../fonts/NotoSansCJKsc-test.otf")));
    draws('中');
    let chain = ctx.fonts(|f| f.definitions().families[&FontFamily::Proportional].clone());
    let at = |name: &str| chain.iter().position(|face| face == name).unwrap_or_else(|| panic!("{name} is in the chain: {chain:?}"));
    assert!(at("Noto Sans CJK SC Regular") < at("Noto Sans CJK JP Regular"), "the interface language's face leads: {chain:?}");
}
