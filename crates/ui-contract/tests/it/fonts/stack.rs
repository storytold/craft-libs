//! The font stack: chain order by UI language and scripts, app edits, families, CJK row fit and what an install does
//! to the context's providers, and what the installed stack covers.

use std::sync::Arc;

use craft_fonts_build::EmbeddedFace;
use craft_ui::fonts::{FaceList, FontRef, I18nScripts, RegularWeight, Stack, SystemFonts, UiFonts, covers_language, set_weight};
use craft_ui::testing::trial;
use egui::{FallbackRequest, FontData, FontFamily, FontInsert, FontPriority, FontProvider, InsertFontFamily};

const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");
const CJK: &[u8] = include_bytes!("../../fonts/NotoSansCJKsc-test.otf");
const NOTO_SANS: &[u8] = include_bytes!("../../fonts/NotoSans-test.ttf");

const OFFERED: &[&str] = &["en", "ar", "ja", "zh-CN", "zh-TW", "zh-HK", "ko", "th", "ka", "ru"];

const fn face(family: &'static str, style: &'static str, scripts: &'static [&'static str]) -> EmbeddedFace {
    EmbeddedFace { family, style, scripts, bytes: &[], index: 0, role: None }
}

/// craft-fonts' manifest today, plus the regional CJK faces and Georgian it is planned to have.
const CRAFT: &[EmbeddedFace] = &[
    face("Shippori Mincho", "Regular", &["Jpan", "Latn"]),
    face("BIZ UDPGothic", "Regular", &["Jpan", "Latn"]),
    face("BIZ UDPGothic", "Bold", &["Jpan", "Latn"]),
    face("Noto Sans CJK SC", "Regular", &["Hans", "Latn"]),
    face("Noto Sans CJK TC", "Regular", &["Hant", "Latn"]),
    face("Noto Sans CJK HK", "Regular", &["Hant-HK", "Latn"]),
    face("Noto Sans CJK KR", "Regular", &["Kore", "Latn"]),
    face("Noto Sans Arabic", "Regular", &["Arab"]),
    face("Noto Sans Hebrew", "Regular", &["Hebr"]),
    face("Noto Sans Thai", "Regular", &["Thai"]),
    face("Noto Sans Georgian", "Regular", &["Geor"]),
];

fn fonts(ui_language: &str) -> UiFonts<'static> {
    UiFonts::new(&I18nScripts)
        .app_face("ui", FontData::from_static(&[]), &[FontRef::proportional()])
        .app_face("mono", FontData::from_static(&[]), &[FontRef::monospace()])
        .craft_faces(CRAFT)
        .languages(OFFERED)
        .ui_language(ui_language)
        .system_fonts(SystemFonts::Off)
}

fn head(stack: &Stack, family: &FontRef, n: usize) -> Vec<String> {
    stack.chain(family).iter().take(n).cloned().collect()
}

fn egui_face(name: &str) -> FontData {
    (**craft_ui::fonts::deflated_default_definitions().font_data.get(name).expect("an egui default face")).clone()
}

#[trial]
fn ui_language_face_leads_when_the_app_face_lacks_its_script() {
    // CJK UIs keep the Latin face first: Han, kana and Hangul fit its rows.
    let cases: &[(&str, &[&str])] = &[
        ("ar", &["Noto Sans Arabic Regular", "ui"]),
        ("ja", &["ui", "BIZ UDPGothic Regular", "Shippori Mincho Regular", "Noto Sans CJK SC Regular"]),
        ("zh-TW", &["ui", "Noto Sans CJK TC Regular", "Noto Sans CJK HK Regular", "Noto Sans CJK SC Regular"]),
        ("zh-HK", &["ui", "Noto Sans CJK HK Regular", "Noto Sans CJK TC Regular", "Noto Sans CJK SC Regular"]),
        ("zh-CN", &["ui", "Noto Sans CJK SC Regular", "Noto Sans CJK TC Regular"]),
        // craft-fonts' preference for BIZ UDPGothic orders Japanese faces only where they are
        // the best region: for Korean they keep manifest order.
        ("ko", &["ui", "Noto Sans CJK KR Regular", "Shippori Mincho Regular", "BIZ UDPGothic Regular"]),
        ("th", &["Noto Sans Thai Regular", "ui"]),
        ("ka", &["Noto Sans Georgian Regular", "ui"]),
        ("ru", &["ui", "Noto Sans Arabic Regular", "BIZ UDPGothic Regular"]),
        ("en", &["ui", "Noto Sans Arabic Regular", "BIZ UDPGothic Regular"]),
    ];
    for (language, want) in cases {
        let stack = fonts(language).stack();
        assert_eq!(head(&stack, &FontRef::proportional(), want.len()), *want, "{language}");
        // Monospace keeps the app's face first, so code and numbers stay aligned.
        assert_eq!(stack.chain(&FontRef::monospace()).first().map(String::as_str), Some("mono"), "{language}");
    }
}

#[trial]
fn every_shipped_script_has_a_face_in_the_interface_chain() {
    let family = FontRef::proportional();
    let defaults = craft_ui::fonts::deflated_default_definitions();
    // Hebrew comes from craft-fonts like the other non-Latin scripts; the framework's default tail carries none.
    for language in OFFERED.iter().copied().chain(["he"]) {
        let stack = fonts(language).stack();
        let chain = head(&stack, &family, stack.chain(&family).len());
        let app = chain.iter().position(|name| name == "ui").expect("the app face stays in the chain");
        for script in ["Kore", "Hans", "Jpan", "Hebr"] {
            let positions: Vec<_> = CRAFT
                .iter()
                .filter(|face| face.style == "Regular" && face.scripts.contains(&script))
                .filter_map(|face| chain.iter().position(|name| name == &format!("{} {}", face.family, face.style)))
                .collect();
            assert!(!positions.is_empty(), "{language}: no embedded face for {script}");
            // The CJK faces also carry Latin, so they must not take the app's Latin rows.
            if script != "Hebr" {
                assert!(positions.iter().all(|&position| app < position), "{language}: CJK fallbacks preserve the app's Latin row face");
            }
        }

        let flat = stack.flat_definitions();
        let flat_chain = flat.families.get(&family.family()).expect("the proportional family");
        let app = flat_chain.iter().position(|name| name == "ui").expect("the app face precedes the default tail");
        for (position, name) in flat_chain.iter().enumerate() {
            if defaults.font_data.contains_key(name) {
                assert!(position > app, "{language}: default faces follow the configured app face");
                let data = flat.font_data.get(name).expect("the default face's shipped bytes");
                assert!(data.bytes() == defaults.font_data[name].bytes(), "{language}: the fallback holds the shipped default bytes");
            }
        }
    }
}

fn test_fonts(ui_language: &str) -> UiFonts<'static> {
    UiFonts::new(&I18nScripts)
        .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
        .craft_faces(&[
            EmbeddedFace { family: "Noto Sans Arabic", style: "Regular", scripts: &["Arab"], bytes: ARABIC, index: 0, role: None },
            EmbeddedFace { family: "Noto Sans CJK SC", style: "Regular", scripts: &["Hans", "Latn"], bytes: CJK, index: 0, role: None },
        ])
        .languages(&["en", "ar", "ja", "ka"])
        .ui_language(ui_language)
        .system_fonts(SystemFonts::Off)
}

fn test_stack(ui_language: &str) -> Stack {
    test_fonts(ui_language).stack()
}

#[trial]
fn face_list_prefers_a_face_with_the_whole_cluster() {
    let mut faces = FaceList::default();
    for name in ["Ubuntu-Light", "Hack"] {
        faces.insert(name, egui_face(name));
    }
    faces.set_chain(FontRef::proportional(), vec!["Ubuntu-Light".into(), "Hack".into()]);
    let face = |cluster| faces.font_for(&FallbackRequest { cluster, family: &FontFamily::Proportional }).map(|insert| insert.name);
    assert_eq!(face("a").as_deref(), Some("Ubuntu-Light"));
    // Only Hack has U+0301 COMBINING ACUTE ACCENT, and neither has U+0302.
    assert_eq!(face("a\u{0301}").as_deref(), Some("Hack"));
    assert_eq!(face("a\u{0302}").as_deref(), Some("Ubuntu-Light"));
}

/// craft-fonts' monospace face leads the Monospace family when the build embeds it, and only that family; without it
/// egui's default monospace face leads.
#[trial]
fn a_craft_face_with_the_mono_role_leads_the_monospace_family() {
    const MONO: EmbeddedFace = EmbeddedFace {
        family: "JetBrains Mono",
        style: "Regular",
        scripts: &["Latn"],
        bytes: &[],
        index: 0,
        role: Some(craft_fonts_build::MONO_ROLE),
    };
    let build = |faces: &[EmbeddedFace]| {
        UiFonts::new(&I18nScripts).craft_faces(faces).languages(&["en"]).ui_language("en").system_fonts(SystemFonts::Off).stack()
    };
    let defaults = craft_ui::fonts::deflated_default_definitions();
    let default_head = defaults.families.get(&FontFamily::Monospace).and_then(|chain| chain.first()).cloned();
    assert!(default_head.is_some(), "egui has a default monospace face");

    let with: Vec<EmbeddedFace> = CRAFT.iter().copied().chain([MONO]).collect();
    let stack = build(&with);
    let mono = head(&stack, &FontRef::monospace(), 2);
    assert_eq!(mono.first().map(String::as_str), Some("JetBrains Mono Regular"), "the mono face leads Monospace");
    assert_eq!(mono.get(1), default_head.as_ref(), "the default monospace face follows as the fallback");
    assert_ne!(
        stack.chain(&FontRef::proportional()).first().map(String::as_str),
        Some("JetBrains Mono Regular"),
        "the proportional family keeps its own head"
    );

    let without = build(CRAFT);
    assert_eq!(without.chain(&FontRef::monospace()).first(), default_head.as_ref(), "without the mono face the default monospace face leads");
}

/// craft-fonts' signature face leads the signature family and draws in no other; without it the signature family is
/// the proportional chain, so `FontRef::signature()` always names a family egui knows.
#[trial]
fn a_craft_face_with_the_signature_role_leads_only_the_signature_family() {
    const SIGNATURE: EmbeddedFace = EmbeddedFace {
        family: "Dancing Script",
        style: "Regular",
        scripts: &["Latn"],
        bytes: &[],
        index: 0,
        role: Some(craft_fonts_build::SIGNATURE_ROLE),
    };
    const MONO: EmbeddedFace = EmbeddedFace {
        family: "JetBrains Mono",
        style: "Regular",
        scripts: &["Latn"],
        bytes: &[],
        index: 0,
        role: Some(craft_fonts_build::MONO_ROLE),
    };
    let build = |faces: &[EmbeddedFace]| {
        UiFonts::new(&I18nScripts).craft_faces(faces).languages(&["en", "vi"]).ui_language("vi").system_fonts(SystemFonts::Off).stack()
    };
    let name = "Dancing Script Regular";

    let with: Vec<EmbeddedFace> = CRAFT.iter().copied().chain([SIGNATURE, MONO]).collect();
    let stack = build(&with);
    let signature = stack.chain(&FontRef::signature());
    assert_eq!(signature.first().map(String::as_str), Some(name), "the signature face leads the signature family");
    assert!(!signature.iter().any(|face| face == "JetBrains Mono Regular"), "the mono face doesn't lead the signature family");
    let proportional = stack.chain(&FontRef::proportional());
    assert!(signature.len() > 1 && signature[1..].iter().all(|face| proportional.contains(face)), "the proportional chain follows");
    for family in [FontRef::proportional(), FontRef::monospace()] {
        // A Vietnamese UI asks Latin faces for the letters its base faces lack: the signature face isn't one of them.
        assert!(!stack.chain(&family).iter().any(|face| face == name), "{family:?} has no signature face");
    }
    assert_eq!(stack.chain(&FontRef::monospace()).first().map(String::as_str), Some("JetBrains Mono Regular"), "the mono lead stays");

    let without = build(CRAFT);
    assert!(!without.chain(&FontRef::signature()).is_empty(), "the signature family is registered without its face");
    assert_eq!(without.chain(&FontRef::signature()), without.chain(&FontRef::proportional()), "without its face it is the proportional chain");
}

/// The x-height of `data` as drawn, in ems of the font size: its x-height at the instance its variation coordinates
/// set, times its scale.
fn drawn_x_height(data: &FontData) -> f32 {
    use skrifa::MetadataProvider as _;
    let font = skrifa::FontRef::from_index(data.bytes(), data.index).expect("a font");
    let location = font.axes().location(data.tweak.coords.as_ref());
    let metrics = font.metrics(skrifa::instance::Size::unscaled(), &location);
    data.tweak.scale * metrics.x_height.expect("an x-height") / f32::from(metrics.units_per_em)
}

/// craft-fonts' tab-title face leads the tab-title family, scaled to the semibold family's x-height and followed by
/// that family's chain, and draws in no other family. The app's own semibold faces follow it under names of their own.
/// Without the face, or with the OS's interface face, the stack has no tab-title family.
#[trial]
fn a_craft_face_with_the_tab_role_leads_the_tab_title_family() {
    const TAB: EmbeddedFace = EmbeddedFace {
        family: "Noto Sans",
        style: "Condensed SemiBold",
        scripts: &["Latn"],
        bytes: NOTO_SANS,
        index: 0,
        role: Some(craft_fonts_build::TAB_ROLE),
    };
    let build = |faces: &[EmbeddedFace], interface| {
        UiFonts::new(&I18nScripts)
            .craft_faces(faces)
            .languages(&["en", "vi"])
            .ui_language("vi")
            .system_fonts(SystemFonts::Off)
            .interface_font(interface)
            .stack()
    };
    let name = "Noto Sans Condensed SemiBold";
    let tab = FontRef::named(craft_ui::fonts::TAB_TITLE);
    let semibold = FontRef::named(craft_ui::fonts::SEMIBOLD);

    let with: Vec<EmbeddedFace> = CRAFT.iter().copied().chain([TAB]).collect();
    let stack = build(&with, craft_theme::InterfaceFont::Suite);
    let chain = stack.chain(&tab);
    assert_eq!(chain.first().map(String::as_str), Some(name), "the tab-title face leads the tab-title family");
    assert_eq!(&chain[1..], stack.chain(&semibold), "the semibold chain follows");
    for family in [FontRef::proportional(), FontRef::monospace(), FontRef::signature(), semibold.clone()] {
        // A Vietnamese UI asks Latin faces for the letters its base faces lack: the tab-title face isn't one of them.
        assert!(!stack.chain(&family).iter().any(|face| face == name), "{family:?} has no tab-title face");
    }
    let definitions = stack.flat_definitions();
    let lead = definitions.font_data.get(name).expect("the tab-title face's data");
    let reference = stack.chain(&semibold).first().and_then(|first| definitions.font_data.get(first)).expect("the semibold family's first face");
    assert!(lead.tweak.scale != 1.0, "the stand-in face is scaled: {}", lead.tweak.scale);
    assert!((drawn_x_height(lead) - drawn_x_height(reference)).abs() < 1e-4, "an x is as tall in a tab title as in semibold text");
    assert!(stack.weights().contains(&(tab.clone(), 600)), "{:?}", stack.weights());

    // The app's semibold face follows under its own name, and the face it names stays in the semibold family.
    let app = UiFonts::new(&I18nScripts)
        .app_face("ui-semibold", FontData::from_static(ARABIC), std::slice::from_ref(&semibold))
        .craft_faces(&[TAB])
        .languages(&["en"])
        .ui_language("en")
        .system_fonts(SystemFonts::Off)
        .stack();
    // The variable test face draws at 600 under the name `ui-semibold @600`.
    let own = app.chain(&semibold).first().cloned().unwrap_or_default();
    assert!(own.starts_with("ui-semibold"), "{:?}", app.chain(&semibold));
    assert_eq!(app.chain(&tab).get(1), Some(&format!("{own} (tab title)")), "{:?}", app.chain(&tab));
    let app_definitions = app.flat_definitions();
    assert!(app_definitions.font_data.contains_key(&format!("{own} (tab title)")), "the copy has its data");
    // The variable face's x-height grows with its weight: the tab-title face matches it at 600.
    let lead = app_definitions.font_data.get(name).expect("the tab-title face's data");
    let reference = app_definitions.font_data.get(&own).expect("the app's semibold face's data");
    assert!(!reference.tweak.coords.as_ref().is_empty(), "the app's semibold face is set to a weight");
    assert!((drawn_x_height(lead) - drawn_x_height(reference)).abs() < 1e-4, "an x is as tall in a tab title as in the app's semibold text");

    assert!(build(CRAFT, craft_theme::InterfaceFont::Suite).chain(&tab).is_empty(), "without the face there is no tab-title family");
    assert!(build(&with, craft_theme::InterfaceFont::System).chain(&tab).is_empty(), "the OS's interface face keeps tab titles");
}

#[trial]
fn variable_faces_draw_at_regular_weight() {
    // The Arabic test face's default instance is Thin (100), like many variable system fonts.
    let thin = || FontData::from_static(ARABIC);
    let wght = |data: &FontData| data.tweak.coords.as_ref().iter().find(|(t, _)| *t == egui::epaint::text::Tag::new(b"wght")).map(|(_, v)| *v);
    assert_eq!(wght(&thin()), None);

    let provider = move |request: &FallbackRequest<'_>| {
        Some(FontInsert::new("system:Arabic", thin(), vec![InsertFontFamily { family: request.family.clone(), priority: FontPriority::Lowest }]))
    };
    let wrapped = RegularWeight::new(Arc::new(provider)).with_weight(FontRef::named("bold"), 700);
    let regular = wrapped.font_for(&FallbackRequest { cluster: "ع", family: &FontFamily::Proportional }).expect("found");
    assert_eq!((regular.name.as_str(), wght(&regular.data)), ("system:Arabic", Some(400.0)));
    let bold = wrapped.font_for(&FallbackRequest { cluster: "ع", family: &FontFamily::Name("bold".into()) }).expect("found");
    assert_eq!((bold.name.as_str(), wght(&bold.data)), ("system:Arabic @700", Some(700.0)));

    // Craft faces get the same treatment, and a weight the app set stays.
    let flat = test_stack("ar").flat_definitions();
    assert_eq!(flat.font_data.get("Noto Sans Arabic Regular").map(|d| wght(d)), Some(Some(400.0)));
    let mut set = thin();
    set.tweak.coords.push(*b"wght", 300.0);
    assert!(!set_weight(&mut set, 400));
}

/// What a context can draw follows the stack installed in it last: nothing before an install, a language its system
/// provider lacks stays uncovered, and installing a stack whose system provider has the script covers it.
#[trial]
fn covers_language_follows_the_installed_stack() {
    let ctx = egui::Context::default();
    assert!(!covers_language(&ctx, "ja", true), "nothing is covered before an install");

    let install = |system: Arc<dyn FontProvider>| {
        UiFonts::new(&I18nScripts)
            .app_face("ui", egui_face("Ubuntu-Light"), &[FontRef::proportional()])
            .languages(&["en", "ja"])
            .ui_language("en")
            .system_provider(system)
            .install(&ctx);
    };
    let without_cjk = |_: &FallbackRequest<'_>| -> Option<FontInsert> { None };
    install(Arc::new(without_cjk));
    assert!(covers_language(&ctx, "en", true), "the app face draws English");
    assert!(!covers_language(&ctx, "ja", true), "a system provider without CJK leaves Japanese uncovered");

    let with_cjk = |request: &FallbackRequest<'_>| -> Option<FontInsert> {
        Some(FontInsert::new(
            "system:CJK",
            FontData::from_static(CJK),
            vec![InsertFontFamily { family: request.family.clone(), priority: FontPriority::Lowest }],
        ))
    };
    install(Arc::new(with_cjk));
    assert!(covers_language(&ctx, "ja", true), "a system provider with CJK covers Japanese");
    assert!(!covers_language(&ctx, "ja", false), "the stack's own faces still have no CJK face");
}

/// The embedded Inter subsets keep their TrueType hinting tables so skrifa runs Inter's native bytecode
/// interpreter (`Engine::AutoFallback`) instead of falling back to the generic autohinter, and retain
/// an outline on `.notdef` so missing characters show a visible tofu box.
#[trial]
fn the_default_inter_faces_keep_their_truetype_hinting() {
    use skrifa::MetadataProvider as _;

    struct CountingPen(usize);
    impl skrifa::outline::OutlinePen for CountingPen {
        fn move_to(&mut self, _x: f32, _y: f32) {
            self.0 += 1;
        }
        fn line_to(&mut self, _x: f32, _y: f32) {
            self.0 += 1;
        }
        fn quad_to(&mut self, _cx0: f32, _cy0: f32, _x: f32, _y: f32) {
            self.0 += 1;
        }
        fn curve_to(&mut self, _cx0: f32, _cy0: f32, _cx1: f32, _cy1: f32, _x: f32, _y: f32) {
            self.0 += 1;
        }
        fn close(&mut self) {}
    }

    let defaults = craft_ui::fonts::deflated_default_definitions();
    for name in ["Inter-Regular", "Inter-SemiBold"] {
        let data = defaults.font_data.get(name).unwrap_or_else(|| panic!("{name} is in the default fonts"));
        let face = skrifa::FontRef::from_index((*data.font).as_ref(), data.index).unwrap_or_else(|e| panic!("parse {name}: {e}"));
        let outlines = face.outline_glyphs();
        assert!(outlines.prefer_interpreter(), "{name} should retain TrueType hinting for skrifa's interpreter");
        let notdef = outlines.get(skrifa::GlyphId::NOTDEF).unwrap_or_else(|| panic!("{name} .notdef (glyph 0) should exist"));
        let mut pen = CountingPen(0);
        notdef
            .draw((skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()), &mut pen)
            .unwrap_or_else(|e| panic!("draw {name} .notdef: {e}"));
        assert!(pen.0 > 0, "{name} .notdef (glyph 0) should have a non-empty outline");
    }
}

#[trial]
fn face_list_skips_empty_outlines_while_allowing_mapped_whitespace_and_color_glyphs() {
    let mut faces = FaceList::default();
    let ghost_arabic = super::synthetic_ttf("GhostArabic", &[('ع', false)], false);
    let no_space = super::synthetic_ttf("NoSpace", &[('日', true)], false);
    let with_space = super::synthetic_ttf("WithSpace", &[('\u{3000}', false), ('\u{200B}', false), ('\u{2060}', false), ('\u{FEFF}', false)], false);
    let ghost_emoji = super::synthetic_ttf("GhostEmoji", &[('😀', false)], false);
    let color_emoji = super::synthetic_ttf("ColorEmoji", &[('😀', false)], true);
    let outline_emoji = super::synthetic_ttf("OutlineEmoji", &[('😀', true)], false);

    faces.insert("GhostArabic", FontData::from_owned(ghost_arabic));
    faces.insert("Arabic", FontData::from_static(ARABIC));
    faces.insert("NoSpace", FontData::from_owned(no_space));
    faces.insert("WithSpace", FontData::from_owned(with_space));
    faces.insert("GhostEmoji", FontData::from_owned(ghost_emoji));
    faces.insert("ColorEmoji", FontData::from_owned(color_emoji));
    faces.insert("OutlineEmoji", FontData::from_owned(outline_emoji));

    faces.set_chain(
        FontRef::proportional(),
        vec![
            "GhostArabic".into(),
            "Arabic".into(),
            "NoSpace".into(),
            "WithSpace".into(),
            "GhostEmoji".into(),
            "ColorEmoji".into(),
            "OutlineEmoji".into(),
        ],
    );
    let face = |cluster| faces.font_for(&FallbackRequest { cluster, family: &FontFamily::Proportional }).map(|insert| insert.name);
    assert_eq!(face("ع").as_deref(), Some("Arabic"));
    assert_eq!(face("\u{3000}").as_deref(), Some("WithSpace"));
    for format_char in ["\u{200B}", "\u{2060}", "\u{FEFF}"] {
        assert_eq!(face(format_char).as_deref(), Some("WithSpace"));
    }
    let expected_emoji = if cfg!(feature = "color_fonts") { "ColorEmoji" } else { "OutlineEmoji" };
    assert_eq!(face("😀").as_deref(), Some(expected_emoji));
}

#[trial]
fn face_list_rejects_unusable_colr_and_unsupported_svg_glyphs() {
    use skrifa::raw::TableProvider as _;

    let mut faces = FaceList::default();
    let bad_colr_offset = super::synthetic_bad_colr_ttf("BadColrOffset", '😀', false);
    let empty_colr_layer = super::synthetic_bad_colr_ttf("EmptyColrLayer", '😀', true);
    let good_colr = super::synthetic_ttf("GoodColr", &[('😀', false)], true);
    let empty_colrv1_layers = super::synthetic_colr_v1_ttf("EmptyColrV1Layers", '🎨', super::ColrV1Kind::EmptyLayers);
    let empty_colrv1_glyph = super::synthetic_colr_v1_ttf("EmptyColrV1Glyph", '🎨', super::ColrV1Kind::EmptyGlyph);
    let good_colrv1 = super::synthetic_colr_v1_ttf("GoodColrV1", '🎨', super::ColrV1Kind::Drawable);
    let valid_svg_doc = br#"<svg xmlns="http://www.w3.org/2000/svg"><path id="glyph1" d="M0 0 L10 0 L10 10 Z"/></svg>"#;
    let valid_svg = super::synthetic_svg_ttf("ValidSvg", '🚀', valid_svg_doc);
    let svg_font = skrifa::FontRef::new(&valid_svg).expect("svg font");
    assert_eq!(svg_font.svg().expect("svg table").glyph_data(skrifa::GlyphId::new(1)), Ok(Some(valid_svg_doc.as_slice())));
    let outline_rocket = super::synthetic_ttf("OutlineRocket", &[('🚀', true)], false);
    let bitmap_star = super::synthetic_bitmap_ttf("BitmapStar", '🌟');
    let outline_star = super::synthetic_ttf("OutlineStar", &[('🌟', true)], false);

    faces.insert("BadColrOffset", FontData::from_owned(bad_colr_offset));
    faces.insert("EmptyColrLayer", FontData::from_owned(empty_colr_layer));
    faces.insert("GoodColr", FontData::from_owned(good_colr));
    faces.insert("EmptyColrV1Layers", FontData::from_owned(empty_colrv1_layers));
    faces.insert("EmptyColrV1Glyph", FontData::from_owned(empty_colrv1_glyph));
    faces.insert("GoodColrV1", FontData::from_owned(good_colrv1));
    faces.insert("ValidSvg", FontData::from_owned(valid_svg));
    faces.insert("OutlineRocket", FontData::from_owned(outline_rocket));
    faces.insert("BitmapStar", FontData::from_owned(bitmap_star));
    faces.insert("OutlineStar", FontData::from_owned(outline_star));

    faces.set_chain(
        FontRef::proportional(),
        vec![
            "BadColrOffset".into(),
            "EmptyColrLayer".into(),
            "GoodColr".into(),
            "EmptyColrV1Layers".into(),
            "EmptyColrV1Glyph".into(),
            "GoodColrV1".into(),
            "ValidSvg".into(),
            "OutlineRocket".into(),
            "BitmapStar".into(),
            "OutlineStar".into(),
        ],
    );
    let face = |cluster| faces.font_for(&FallbackRequest { cluster, family: &FontFamily::Proportional }).map(|insert| insert.name);
    assert_eq!(face("😀").as_deref(), cfg!(feature = "color_fonts").then_some("GoodColr"));
    assert_eq!(face("🎨").as_deref(), cfg!(feature = "color_fonts").then_some("GoodColrV1"));
    assert_eq!(face("🚀").as_deref(), Some("OutlineRocket"));
    let expected_star = if cfg!(feature = "color_fonts") { "BitmapStar" } else { "OutlineStar" };
    assert_eq!(face("🌟").as_deref(), Some(expected_star));
}

#[trial]
fn face_list_checks_variable_outlines_at_effective_variation_location() {
    let expanding = super::synthetic_variable_wght_ttf("VarExpand", 'ع', 0, 100);
    let collapsing = super::synthetic_variable_wght_ttf("VarCollapse", 'ع', 100, -100);

    let mut expand_weighted = FontData::from_owned(expanding.clone());
    assert!(set_weight(&mut expand_weighted, 400));

    let mut collapse_weighted = FontData::from_owned(collapsing.clone());
    assert!(set_weight(&mut collapse_weighted, 400));

    let mut faces = FaceList::default();
    faces.insert("VarExpandDefault", FontData::from_owned(expanding));
    faces.insert("VarExpandWeighted", expand_weighted);
    faces.insert("VarCollapseDefault", FontData::from_owned(collapsing));
    faces.insert("VarCollapseWeighted", collapse_weighted);
    faces.insert("Arabic", FontData::from_static(ARABIC));

    let lookup = |faces: &mut FaceList, chain: Vec<&str>| {
        faces.set_chain(FontRef::proportional(), chain.into_iter().map(str::to_owned).collect());
        faces.font_for(&FallbackRequest { cluster: "ع", family: &FontFamily::Proportional }).map(|insert| insert.name)
    };

    assert_eq!(lookup(&mut faces, vec!["VarExpandDefault", "Arabic"]).as_deref(), Some("Arabic"));
    assert_eq!(lookup(&mut faces, vec!["VarExpandWeighted", "Arabic"]).as_deref(), Some("VarExpandWeighted"));
    assert_eq!(lookup(&mut faces, vec!["VarCollapseDefault", "Arabic"]).as_deref(), Some("VarCollapseDefault"));
    assert_eq!(lookup(&mut faces, vec!["VarCollapseWeighted", "Arabic"]).as_deref(), Some("Arabic"));
}
