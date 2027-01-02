//! Packed faces: ordered like embedded ones, and unpacked only when the interface needs their glyphs.

use std::sync::Arc;

use craft_fonts_build::{EmbeddedFace, PackedFace, PackedFont, ServedFace};
use craft_ui::fonts::{CjkRows, Family, FontRef, I18nScripts, Sample, SystemFonts, UiFonts, covers_language, missing_glyphs};
use craft_ui::testing::{Frames, trial};
use egui::{FallbackRequest, FontData, FontFamily, FontInsert, FontProvider};

use super::{row_and_ink, row_and_ink_in};

const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");
const CJK: &[u8] = include_bytes!("../../fonts/NotoSansCJKsc-test.otf");
const NOTO_SANS: &[u8] = include_bytes!("../../fonts/NotoSans-test.ttf");
const SYMBOLS2: &[u8] = include_bytes!("../../fonts/NotoSansSymbols2-test.ttf");

const OFFERED: &[&str] = &["en", "ar", "zh-CN"];

fn pack(font: &[u8]) -> PackedFont {
    PackedFont::leaked(font).expect("the font packs")
}

/// Arabic, Chinese and symbol faces, as a build packs them. Each test has its own, so it sees what it unpacks.
fn packed() -> &'static [PackedFace] {
    Box::leak(Box::new([
        PackedFace::new("Noto Sans Arabic", "Regular", &["Arab"], pack(ARABIC)),
        PackedFace::new("Noto Sans CJK SC", "Regular", &["Hans", "Latn"], pack(CJK)),
        PackedFace::new("Noto Sans Symbols 2", "Regular", &["Zsym"], pack(SYMBOLS2)),
    ]))
}

fn embedded(faces: &'static [PackedFace]) -> Vec<EmbeddedFace> {
    faces.iter().map(|face| face.embedded().expect("the face unpacks")).collect()
}

fn egui_face(name: &str) -> FontData {
    (**craft_ui::fonts::deflated_default_definitions().font_data.get(name).expect("an egui default face")).clone()
}

fn fonts(ui_language: &str) -> UiFonts<'static> {
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .app_face("mono", egui_face("Hack"), &[FontRef::monospace()])
        .family(Family::named("semibold").weight(600))
        .languages(OFFERED)
        .ui_language(ui_language)
        .system_fonts(SystemFonts::Off)
}

fn unpacked(faces: &[PackedFace]) -> Vec<&'static str> {
    faces.iter().filter(|face| face.font.is_unpacked()).map(|face| face.family).collect()
}

fn installed(fonts: &UiFonts<'_>) -> Frames {
    let frames = Frames::new();
    fonts.stack().install(&frames.ctx);
    frames.ctx.begin_pass(egui::RawInput::default());
    frames
}

/// The number of the text's glyphs that are drawn with some ink.
fn drawn(ctx: &egui::Context, text: &str) -> usize {
    let galley = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), egui::FontId::default(), egui::Color32::WHITE));
    galley.rows.iter().flat_map(|row| &row.row.glyphs).filter(|glyph| glyph.uv_rect.size.x > 0.0).count()
}

/// The scripts of an English interface's file names stay packed until one is drawn.
#[trial]
fn a_face_is_unpacked_when_text_first_needs_it() {
    let faces = packed();
    let frames = installed(&fonts("en").packed_faces(faces));
    let ctx = &frames.ctx;
    assert_eq!(drawn(ctx, "File"), 4);
    assert!(covers_language(ctx, "zh-CN", false) && covers_language(ctx, "ar", false));
    assert_eq!(unpacked(faces), Vec::<&str>::new(), "neither the start nor a coverage check unpacks a face");
    assert_eq!(drawn(ctx, "中国"), 2);
    assert_eq!(unpacked(faces), ["Noto Sans CJK SC"]);
}

/// The UI language's face leads the rows in Arabic, so the stack holds its metrics from the start.
#[trial]
fn the_ui_languages_faces_are_unpacked_with_the_stack() {
    for (language, want) in [("ar", "Noto Sans Arabic"), ("zh-CN", "Noto Sans CJK SC")] {
        let faces = packed();
        let _stack = fonts(language).packed_faces(faces).stack();
        assert_eq!(unpacked(faces), [want], "{language}");
    }
}

/// Packed faces take the places embedded ones would, and their text gets the same rows.
#[trial]
fn packed_faces_draw_as_embedded_ones_do() {
    let faces = packed();
    let embedded = Box::leak(embedded(faces).into_boxed_slice());
    let proportional = FontRef::proportional();
    for language in OFFERED {
        for rows in [CjkRows::Fit, CjkRows::Grow] {
            let packed = fonts(language).cjk_rows(rows).packed_faces(faces);
            let embedded = fonts(language).cjk_rows(rows).craft_faces(embedded);
            assert_eq!(packed.stack().chain(&proportional), embedded.stack().chain(&proportional), "{language}");
            assert!(packed.stack().flat_definitions() == embedded.stack().flat_definitions(), "{language} {rows:?}: one set of definitions");
            let (packed, embedded) = (installed(&packed), installed(&embedded));
            for text in ["中", "عربي", "File"] {
                for family in [FontFamily::Proportional, FontFamily::Name("semibold".into())] {
                    let row = |frames: &Frames| row_and_ink_in(&frames.ctx, text, family.clone());
                    assert_eq!(row(&packed), row(&embedded), "{language} {rows:?} {family}: {text}");
                }
            }
        }
    }
}

/// An embedded Chinese face fits the rows of a packed face that leads them.
#[trial]
fn an_embedded_face_fits_the_rows_of_a_packed_lead() {
    let faces = packed();
    let embedded = embedded(faces);
    let (arabic, chinese) = (&faces[..1], &embedded[1..2]);
    let mixed = installed(&fonts("ar").packed_faces(arabic).craft_faces(chinese));
    let all = installed(&fonts("ar").craft_faces(&embedded[..2]));
    assert_eq!(row_and_ink(&mixed.ctx, "中"), row_and_ink(&all.ctx, "中"));
}

/// Of two faces with one name the first is used, packed or not.
#[trial]
fn the_first_of_two_faces_with_one_name_is_used() {
    let faces = &packed()[..1];
    let other = EmbeddedFace::new("Noto Sans Arabic", "Regular", &["Arab"], NOTO_SANS);
    let data = |fonts: UiFonts<'static>| fonts.stack().flat_definitions().font_data["Noto Sans Arabic Regular"].bytes().len();
    assert_eq!(data(fonts("en").packed_faces(faces).craft_faces(&[other])), ARABIC.len());
    assert_eq!(data(fonts("en").craft_faces(&[other]).packed_faces(faces)), NOTO_SANS.len());
    let frames = installed(&fonts("en").packed_faces(faces).craft_faces(&[other]));
    assert!(frames.ctx.fonts_mut(|fonts| fonts.has_glyph(&egui::FontId::default(), 'ع')));
}

/// System fonts that have no character. The installed ones differ between computers, and a stack's lookup finds none of
/// them until a background thread has indexed them, so a test that asks them can get two answers.
struct NoSystemFonts;

impl FontProvider for NoSystemFonts {
    fn font_for(&self, _: &FallbackRequest<'_>) -> Option<FontInsert> {
        None
    }
}

type MakeFonts = fn() -> UiFonts<'static>;

/// English stacks with [`SystemFonts::AfterCraft`] that ask no installed font: one that replaces the context's
/// providers, and one that keeps them, which only a build without the `system_fonts` feature has.
fn stacks_after_craft() -> Vec<(&'static str, MakeFonts)> {
    let replaces: MakeFonts = || fonts("en").system_fonts(SystemFonts::AfterCraft).system_provider(Arc::new(NoSystemFonts));
    let keeps: MakeFonts = || fonts("en").system_fonts(SystemFonts::AfterCraft);
    let mut stacks = vec![("replaces the providers", replaces)];
    if cfg!(not(feature = "system_fonts")) {
        stacks.push(("keeps the providers", keeps));
    }
    stacks
}

/// Whether the context draws an Arabic letter once `fonts` is installed in it.
fn has_arabic(frames: &mut Frames, fonts: &UiFonts<'_>) -> bool {
    fonts.stack().install(&frames.ctx);
    for _ in 0..2 {
        frames.frame(vec![], |_| {});
    }
    frames.ctx.fonts_mut(|fonts| fonts.has_glyph(&egui::FontId::default(), 'ع'))
}

/// A stack that differs from the last one only in its packed faces takes effect.
#[trial]
fn a_reinstalled_stack_draws_with_its_own_packed_faces() {
    // Another font under the same name.
    let latin = Box::leak(Box::new([PackedFace::new("Noto Sans Arabic", "Regular", &["Arab"], pack(NOTO_SANS))]));
    for (stack, fonts) in stacks_after_craft() {
        let mut frames = Frames::new();
        assert!(!has_arabic(&mut frames, &fonts()), "{stack}: no face has Arabic");
        assert!(has_arabic(&mut frames, &fonts().packed_faces(&packed()[..1])), "{stack}: a packed face added");
        assert!(!has_arabic(&mut frames, &fonts()), "{stack}: the packed face removed");
        assert!(has_arabic(&mut frames, &fonts().packed_faces(&packed()[..1])), "{stack}: the packed face added again");
        assert!(!has_arabic(&mut frames, &fonts().packed_faces(latin)), "{stack}: replaced by a font without Arabic");
        assert!(has_arabic(&mut frames, &fonts().packed_faces(&packed()[..1])), "{stack}: replaced by one with Arabic");
    }
}

/// A Chinese face already drawn takes the row setting of a stack installed later with the same faces.
#[trial]
fn a_reinstalled_stack_draws_its_packed_faces_with_its_own_rows() {
    let faces = packed();
    for (stack, fonts) in stacks_after_craft() {
        let mut reused = Frames::new();
        let drawn_with = |frames: &mut Frames, rows: CjkRows| {
            fonts().cjk_rows(rows).packed_faces(faces).stack().install(&frames.ctx);
            let mut drawn = (0.0, 0.0);
            for _ in 0..3 {
                frames.frame(vec![], |ui| drawn = row_and_ink(ui.ctx(), "中"));
            }
            drawn
        };
        let fit = drawn_with(&mut reused, CjkRows::Fit);
        let grown = drawn_with(&mut reused, CjkRows::Grow);
        assert_ne!(fit, grown, "{stack}");
        assert_eq!(grown, drawn_with(&mut Frames::new(), CjkRows::Grow), "{stack}");
    }
}

/// A stack installed after one that replaced the context's providers doesn't draw with that one's packed faces.
#[trial]
fn a_stack_leaves_no_packed_faces_behind() {
    for (stack, after_craft) in stacks_after_craft() {
        let mut frames = Frames::new();
        assert!(has_arabic(&mut frames, &fonts("en").packed_faces(&packed()[..1])), "{stack}");
        assert!(!has_arabic(&mut frames, &fonts("en")), "{stack}: a stack without system fonts");
        assert!(has_arabic(&mut frames, &fonts("en").packed_faces(&packed()[..1])), "{stack}");
        assert!(!has_arabic(&mut frames, &after_craft()), "{stack}: a stack with them");
    }
}

/// Without a system font provider of its own, a stack keeps the last one's, whatever packed faces it has.
#[cfg(not(feature = "system_fonts"))]
#[trial]
fn a_stack_without_a_provider_keeps_the_last_ones() {
    struct SystemArabic;
    impl FontProvider for SystemArabic {
        fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
            let family = egui::InsertFontFamily { family: request.family.clone(), priority: egui::FontPriority::Lowest };
            Some(FontInsert::new("system-arabic", FontData::from_static(ARABIC), vec![family]))
        }
    }

    let mut frames = Frames::new();
    let stack = || fonts("en").system_fonts(SystemFonts::AfterCraft);
    assert!(has_arabic(&mut frames, &stack().system_provider(Arc::new(SystemArabic))), "a stack with a provider");
    assert!(has_arabic(&mut frames, &stack()), "one without");
    assert!(has_arabic(&mut frames, &stack().packed_faces(&packed()[2..])), "a packed face without Arabic added");
    assert!(has_arabic(&mut frames, &stack()), "the packed face removed");
    assert!(!has_arabic(&mut frames, &fonts("en")), "a stack without system fonts replaces them");
}

/// A served face that has not been fetched sets no rows, so the packed face after it is unpacked for them.
#[trial]
fn a_packed_face_leads_until_a_served_one_is_fetched() {
    let faces = &packed()[1..2];
    let coverage = craft_fonts_build::coverage::of_face(ARABIC, 0).expect("a font").leak();
    let arabic = ServedFace {
        family: "Noto Sans Arabic",
        style: "Regular",
        scripts: &["Arab"],
        index: 0,
        url: "fonts/arabic.ttf",
        size: 1,
        integrity: "",
        coverage,
    };
    let mut stack = fonts("ar").served_faces(&[arabic]).packed_faces(faces).stack();
    assert_eq!(unpacked(faces), Vec::<&str>::new(), "the app's own face sets the rows");
    let proportional = FontRef::proportional();
    for name in stack.chain(&proportional).to_vec() {
        if !name.starts_with("Noto Sans") {
            stack.remove(&name);
        }
    }
    assert_eq!(stack.chain(&proportional)[..2], ["Noto Sans Arabic Regular", "Noto Sans CJK SC Regular"]);
    assert_eq!(unpacked(faces), ["Noto Sans CJK SC"]);
}

/// A tab-title face that can't be used gives its place to the next one.
#[trial]
fn a_damaged_tab_title_face_is_passed_over() {
    let whole = pack(NOTO_SANS);
    let tab = |family, font| PackedFace::new(family, "Condensed", &["Latn"], font).with_role(Some(craft_fonts_build::TAB_ROLE));
    let faces: &'static [PackedFace] = Box::leak(Box::new([
        tab("Damaged Sans", PackedFont::new(whole.metadata(), b"\xff", &[], NOTO_SANS.len())),
        tab("Noto Sans", pack(NOTO_SANS)),
    ]));
    let stack = fonts("en").packed_faces(faces).stack();
    assert_eq!(stack.chain(&FontRef::named(craft_ui::fonts::TAB_TITLE)).first().map(String::as_str), Some("Noto Sans Condensed"));
}

/// Finds a Chinese face for every character, as the installed system fonts would.
struct SystemCjk;

impl FontProvider for SystemCjk {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let family = egui::InsertFontFamily { family: request.family.clone(), priority: egui::FontPriority::Lowest };
        Some(FontInsert::new("system-cjk", FontData::from_static(CJK), vec![family]))
    }
}

/// The app's own face draws a character before an installed font does, as an embedded face would.
#[trial]
fn packed_faces_come_before_the_system_fonts() {
    let faces = packed();
    let system = |fonts: UiFonts<'static>| fonts.system_fonts(SystemFonts::AfterCraft).system_provider(Arc::new(SystemCjk));
    let frames = installed(&system(fonts("en")).packed_faces(faces));
    assert_eq!(drawn(&frames.ctx, "中"), 1);
    assert_eq!(unpacked(faces), ["Noto Sans CJK SC"]);

    // Asked after them, the faces are unpacked with the stack.
    let faces = packed();
    let before = fonts("en").system_fonts(SystemFonts::BeforeCraft).system_provider(Arc::new(SystemCjk)).packed_faces(faces);
    let _stack = before.stack();
    assert_eq!(unpacked(faces).len(), faces.len());
}

/// A variable face draws at each family's weight from one unpacked copy.
#[trial]
fn a_packed_variable_face_follows_the_familys_weight() {
    let faces = packed();
    let frames = installed(&fonts("en").packed_faces(faces));
    let width = |family: FontFamily| {
        let font = egui::FontId::new(64.0, family);
        frames.ctx.fonts_mut(|fonts| fonts.layout_no_wrap("عععع".to_owned(), font, egui::Color32::WHITE)).size().x
    };
    assert!(width(FontFamily::Name("semibold".into())) > width(FontFamily::Proportional));
    assert_eq!(unpacked(faces), ["Noto Sans Arabic"]);
}

/// A font whose stored data is damaged is left out: the next face draws, and nothing panics.
#[trial]
fn a_damaged_packed_face_is_passed_over() {
    let whole = pack(ARABIC);
    let damaged = || PackedFont::new(whole.metadata(), b"\xff", &[], ARABIC.len());
    let faces: &'static [PackedFace] = Box::leak(Box::new([
        PackedFace::new("Damaged Arabic", "Regular", &["Arab"], damaged()),
        PackedFace::new("Noto Sans Arabic", "Regular", &["Arab"], pack(ARABIC)),
    ]));
    let frames = installed(&fonts("en").packed_faces(faces));
    assert_eq!(unpacked(faces), Vec::<&str>::new());
    assert!(drawn(&frames.ctx, "عربي") > 0);
    assert_eq!(unpacked(faces), ["Damaged Arabic", "Noto Sans Arabic"], "the damaged face is tried, then the intact one");
    // The box for a missing glyph has ink too, so the text is compared with the intact face's own.
    let intact = Box::leak(embedded(&faces[1..]).into_boxed_slice());
    let intact = installed(&fonts("en").craft_faces(intact));
    let row = |frames: &Frames| row_and_ink_in(&frames.ctx, "عربي", FontFamily::Proportional);
    assert_eq!(row(&frames), row(&intact), "the intact face supplies the glyphs");
    // A face found damaged no longer counts as covering its language.
    assert!(!covers_language(&installed(&fonts("en").packed_faces(&faces[..1])).ctx, "ar", false));
    // As the face that leads an Arabic interface.
    let stack = fonts("ar").packed_faces(faces).stack();
    assert_eq!(stack.chain(&FontRef::proportional())[0], "Noto Sans Arabic Regular");
}

/// The faces an app edits out or replaces are not unpacked behind its back.
#[trial]
fn stack_edits_apply_to_packed_faces() {
    let faces = packed();
    let mut stack = fonts("en").packed_faces(faces).stack();
    let sample = |text: &'static str| [Sample::new("und", "file", text)];
    assert!(missing_glyphs(&stack, &FontRef::proportional(), sample("中"), false).is_empty());
    stack.remove("Noto Sans CJK SC Regular");
    assert_eq!(missing_glyphs(&stack, &FontRef::proportional(), sample("中"), false).len(), 1);
    stack.replace("Noto Sans Arabic Regular", FontData::from_static(NOTO_SANS));
    assert!(!missing_glyphs(&stack, &FontRef::proportional(), sample("ع"), false).is_empty());
    assert_eq!(unpacked(faces), Vec::<&str>::new());

    // The first face sets the rows, so one that an edit puts first is unpacked.
    let mut stack = fonts("en").packed_faces(faces).stack();
    let chain = stack.chain(&FontRef::proportional()).to_vec();
    let first = chain.iter().position(|name| name.starts_with("Noto Sans")).expect("a packed face");
    for name in &chain[..first] {
        stack.remove(name);
    }
    assert!(!unpacked(faces).is_empty());
    let frames = Frames::new();
    stack.install(&frames.ctx);
    frames.ctx.begin_pass(egui::RawInput::default());
    assert!(row_and_ink(&frames.ctx, "中").0 > 0.0);

    // An embedded Chinese face is fitted into the rows of the packed face that an edit puts first.
    let faces = packed();
    let embedded = embedded(faces);
    let arabic_leads = |fonts: UiFonts<'static>| {
        let mut stack = fonts.stack();
        for name in stack.chain(&FontRef::proportional()).to_vec() {
            if !name.starts_with("Noto Sans") {
                stack.remove(&name);
            }
        }
        stack
    };
    let tweak = |stack: &craft_ui::fonts::Stack| stack.flat_definitions().font_data["Noto Sans CJK SC Regular"].tweak.clone();
    let edited = arabic_leads(fonts("en").packed_faces(&faces[..1]).craft_faces(&embedded[1..2]));
    let before = fonts("en").packed_faces(&faces[..1]).craft_faces(&embedded[1..2]).stack();
    assert_eq!(edited.chain(&FontRef::proportional())[0], "Noto Sans Arabic Regular");
    assert_ne!(tweak(&edited), tweak(&before));
}
