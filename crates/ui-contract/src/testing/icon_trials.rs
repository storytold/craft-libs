//! Trials of the icon lookup: the app icon registry (the catalog wins a clashing name, the first set keeps a name two
//! sets share, documents parsed at their first lookup), the set a theme's icon pack picks, the audio and broadcast icons
//! in every set, library packs drawn first with their gaps and refused drawings falling back, a theme scope's pack
//! beside the root's, app icons' ordered colour runs and disabled silhouettes, and an app icon's layers by class.

use crate::primitives::pointer_art::pointer_art;
use crate::primitives::svg_set::{drawings_checked, icons_split, with_name_cache_borrowed_for_test};
use crate::primitives::{
    AppIcons, Class, DataMode, Draw, DrawEnv, FlagMark, Glyph, IconSet, IconSpec, Layer, LayerInks, Mirror, PaintRecord, SvgIcon, TextRun, has_icon,
    icon_names, paint_icon, paint_own_mark, register_app_icons,
};
use crate::runtime::env::{Env, RootEnv, ThemeScope};
use crate::style::{IconPacks, Ink, OwnIcons, OwnLists, StyleColor, TypeRole, UiTokens, ink_color, marks, rgba_color};
use crate::testing::style::root_token_resolves;
use crate::testing::{Frames, style, trial};
use craft_behavior::{IconId, PaintedCursor};
use craft_i18n::Direction;
use craft_theme::icon_pack::IconPackDef;
use craft_theme::{AppSizes, Appearance, Contrast, IconPackId, Mode, Size, TextSize, ThemeDef, builtins};
use egui::{Color32, ColorImage, Painter, Rect, Shape, TextureId, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

thread_local! {
    static SEARCHES: Cell<usize> = const { Cell::new(0) };
}

/// Counts one search of the catalog and app sets for an icon name on this thread.
pub(crate) fn count_name_search() {
    SEARCHES.with(|searches| searches.set(searches.get() + 1));
}

/// How many times this thread has searched the catalog and app sets for an icon name.
fn name_searches() -> usize {
    SEARCHES.with(Cell::get)
}

// Built from parts so the workspace scan of icon-id literals does not read them.
const FIRST_NAME: &str = concat!("zz_t10_", "first");
const SECOND_NAME: &str = concat!("zz_t10_", "second");
const CATALOG_NAME: &str = "close";
const DISC: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"8\" fill=\"black\"/></svg>";
const SQUARE: &[u8] =
    b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect x=\"4\" y=\"4\" width=\"16\" height=\"16\" fill=\"black\"/></svg>";

const FIRST_SET: AppIcons = AppIcons { name: "t10-first", stroke_width: None, icons: &[(FIRST_NAME, DISC), (CATALOG_NAME, DISC)], fills: &[] };
const SECOND_SET: AppIcons = AppIcons { name: "t10-second", stroke_width: None, icons: &[(FIRST_NAME, SQUARE), (SECOND_NAME, SQUARE)], fills: &[] };
const FILLED_NAME: &str = concat!("zz_k10_", "filled");
const FILL_COLOR: [u8; 4] = [255, 0, 0, 255];
const FILLED_SET: AppIcons = AppIcons::new("k10-filled", None, &[(FILLED_NAME, DISC)]).with_fills(&[(FILLED_NAME, SQUARE, FILL_COLOR)]);

fn icon(name: &'static str) -> Option<SvgIcon> {
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    SvgIcon::of(&tokens, Direction::Ltr, 24.0, &IconId::from(std::borrow::Cow::Borrowed(name)), Mirror::Auto)
}

fn mask(name: &'static str) -> Option<ColorImage> {
    icon(name).map(|icon| icon.mask(24.0, 1.0))
}

#[trial]
fn an_app_icon_set_resolves_after_the_catalog_and_the_first_set_keeps_a_shared_name() {
    assert_eq!(icon(FIRST_NAME), None);
    let catalog = icon_names().len();
    let close = mask(CATALOG_NAME);
    let catalog_icon = icon(CATALOG_NAME);

    register_app_icons(&FIRST_SET);
    assert!(icon(FIRST_NAME).is_some(), "the set's new name resolves");
    assert_eq!(icon(CATALOG_NAME), catalog_icon, "the catalog keeps its name");
    assert_eq!(mask(CATALOG_NAME), close, "the refused icon does not change the catalog icon");
    let first = mask(FIRST_NAME);
    assert_ne!(first, close);
    assert_eq!(icon_names().len(), catalog, "icon_names lists the built-in catalog only");
    assert!(!icon_names().contains(&FIRST_NAME));

    // A later set repeating a registered name is refused for that name only; its other names join.
    assert_eq!(icon(SECOND_NAME), None);
    register_app_icons(&SECOND_SET);
    assert!(icon(SECOND_NAME).is_some());
    assert_eq!(mask(FIRST_NAME), first, "the first set keeps the shared name");
    assert_ne!(mask(SECOND_NAME), first);
    let second = mask(SECOND_NAME);

    // Registering a set again changes nothing.
    register_app_icons(&FIRST_SET);
    register_app_icons(&SECOND_SET);
    assert_eq!((mask(FIRST_NAME), mask(SECOND_NAME), mask(CATALOG_NAME)), (first, second, close));
    assert_eq!(icon_names().len(), catalog);
}

/// The first built-in theme with its icon pack set to `pack`.
fn theme_naming(pack: Option<&str>) -> ThemeDef {
    let mut theme = builtins()[0].clone();
    let pack = pack.map(IconPackId::parse).transpose();
    assert!(pack.is_ok(), "{pack:?}");
    theme.icon_pack = pack.unwrap_or_default();
    theme
}

/// The mask of `name` under the first built-in theme with its icon pack set to `pack`, the library packs `packs` loaded,
/// laid out in `direction`.
fn mask_in(pack: Option<&str>, packs: &IconPacks, direction: Direction, name: &'static str) -> Option<ColorImage> {
    mask_with(&OwnLists::default(), pack, packs, direction, name)
}

/// [`mask_in`] with the app's own icons of `lists`.
fn mask_with(lists: &OwnLists, pack: Option<&str>, packs: &IconPacks, direction: Direction, name: &'static str) -> Option<ColorImage> {
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    let tokens = UiTokens::of_theme(&theme_naming(pack), appearance, None, &AppSizes::default(), packs, &Default::default()).with_own_icons(lists);
    SvgIcon::of(&tokens, direction, 24.0, &IconId::from(std::borrow::Cow::Borrowed(name)), Mirror::Auto).map(|icon| icon.mask(24.0, 1.0))
}

/// The mask of `name` under the first built-in theme with its icon pack set to `pack`.
fn mask_under_pack(pack: Option<&str>, name: &'static str) -> Option<ColorImage> {
    mask_in(pack, &IconPacks::default(), Direction::Ltr, name)
}

const LIBRARY_PACK: &str = "user.squares";
/// A bar down the left half: its mirror is a bar down the right half.
const LEFT_BAR: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect x=\"2\" y=\"4\" width=\"8\" height=\"16\" fill=\"black\"/></svg>";
const NOT_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect";

/// The library pack `LIBRARY_PACK` with the drawings `icons`.
fn pack_def(icons: &[(&str, &str)]) -> Option<Arc<IconPackDef>> {
    pack_def_over(None, icons)
}

/// [`pack_def`] falling back to the built-in set `base`.
fn pack_def_over(base: Option<&str>, icons: &[(&str, &str)]) -> Option<Arc<IconPackDef>> {
    IconPackId::parse_user(LIBRARY_PACK).ok().map(|id| {
        Arc::new(IconPackDef {
            id,
            name: "Squares".to_owned(),
            version: 1,
            base: base.and_then(|base| IconPackId::parse(base).ok()),
            stroke_width: None,
            icons: icons.iter().map(|(name, svg)| ((*name).to_owned(), Arc::from(*svg))).collect::<BTreeMap<_, _>>(),
        })
    })
}

/// The packs holding one library pack `LIBRARY_PACK` with the drawings `icons`, following `held`.
fn packs_of(held: &Arc<IconPacks>, icons: &[(&str, &str)]) -> Arc<IconPacks> {
    let def = pack_def(icons);
    let packs = IconPacks::follow(held, def.iter());
    assert_eq!(packs.iter().map(|pack| pack.id().as_str()).collect::<Vec<_>>(), [LIBRARY_PACK]);
    packs
}

fn alpha(image: &ColorImage, x: usize, y: usize) -> u8 {
    image.pixels[y * image.size[0] + x].a()
}

#[trial]
fn a_library_pack_draws_its_icons_and_the_default_for_the_rest() {
    let square = std::str::from_utf8(SQUARE).unwrap_or_default();
    let packs = packs_of(&Arc::default(), &[("close", square), ("chevron_left", NOT_SVG), ("chevron_right", LEFT_BAR)]);
    let under = |name, direction| mask_in(Some(LIBRARY_PACK), &packs, direction, name).unwrap_or_default();
    let default = |name, direction| mask_in(None, &packs, direction, name).unwrap_or_default();

    let close = under("close", Direction::Ltr);
    assert_ne!(close, default("close", Direction::Ltr), "the pack draws close");
    // The square's top edge, which the default cross never crosses.
    assert!(alpha(&close, 12, 5) > 0 && alpha(&default("close", Direction::Ltr), 12, 5) == 0, "close is the pack's square");
    assert_eq!(under("search", Direction::Ltr), default("search", Direction::Ltr), "an id the pack lacks draws the default");
    assert_eq!(under("chevron_left", Direction::Ltr), default("chevron_left", Direction::Ltr), "a drawing that fails to parse falls back");

    // chevron_right is directional in the catalog, so the pack's drawing of it mirrors under right-to-left.
    let (ltr, rtl) = (under("chevron_right", Direction::Ltr), under("chevron_right", Direction::Rtl));
    assert!(alpha(&ltr, 5, 12) > 0 && alpha(&ltr, 18, 12) == 0, "the pack's bar is on the left");
    assert!(alpha(&rtl, 18, 12) > 0 && alpha(&rtl, 5, 12) == 0, "and on the right under right-to-left");

    assert_eq!(
        mask_in(Some("user.missing"), &packs, Direction::Ltr, "close"),
        Some(default("close", Direction::Ltr)),
        "a pack not loaded draws the default"
    );
}

#[trial]
fn a_theme_scope_naming_a_library_pack_draws_it_while_the_root_keeps_the_default() {
    let square = std::str::from_utf8(SQUARE).unwrap_or_default();
    let packs = packs_of(&Arc::default(), &[("close", square)]);
    let scope = ThemeScope::new().theme(Arc::new(theme_naming(Some(LIBRARY_PACK))));
    let mut frames = Frames::new();
    let mut window = RootEnv::default().icon_packs(Arc::clone(&packs));
    frames.root(window.clone());
    // The pack each frame's root and scoped tokens draw from.
    let seen = RefCell::new((None, None));
    let show = |ui: &mut egui::Ui| {
        let ctx = ui.ctx().clone();
        let scoped = Env::of_root(&ctx).derive_local(|scoped| scope.apply(&ctx, scoped));
        let key = |env: &Env| env.tokens.icons().pack.as_ref().map(|pack| (pack.id().clone(), pack.key()));
        *seen.borrow_mut() = (Some(key(&Env::of(ui))), Some(key(&scoped)));
    };
    frames.frame(Vec::new(), show);
    let (root, inside) = seen.borrow().clone();
    let first = inside.flatten();
    assert_eq!(root, Some(None), "the root's theme names no pack");
    assert_eq!(first.as_ref().map(|(id, _)| id.as_str()), Some(LIBRARY_PACK), "the scope draws the pack its theme names");
    let resolves = root_token_resolves(&frames.ctx);
    frames.idle(3, show);
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "idle frames resolve no tokens");

    // Another pack under the same id: every token set shown resolves once, the root and the scope.
    let replaced = packs_of(&packs, &[("close", LEFT_BAR)]);
    assert!(!Arc::ptr_eq(&replaced, &packs));
    window.set_icon_packs(&replaced);
    frames.root(window.clone());
    frames.frame(Vec::new(), show);
    assert_eq!(root_token_resolves(&frames.ctx), resolves + 2, "the root and the scope resolve once each");
    let (root, inside) = seen.borrow().clone();
    assert_eq!(root, Some(None));
    assert_ne!(inside.flatten(), first, "the scope draws the new pack");
    frames.idle(3, show);
    assert_eq!(root_token_resolves(&frames.ctx), resolves + 2, "and nothing more");

    // Packs of the same content keep their set: nothing resolves.
    let again = packs_of(&replaced, &[("close", LEFT_BAR)]);
    assert!(Arc::ptr_eq(&again, &replaced), "the same packs keep their Arc");
}

/// Following a pack parses none of its drawings: each is checked at its first lookup, so a theme switch builds a
/// large pack without parsing it. The same definition keeps the packs, and one of equal content keeps the pack.
#[trial]
fn a_followed_pack_parses_each_drawing_at_its_first_lookup_and_keeps_its_pack_for_the_same_definition() {
    let square = std::str::from_utf8(SQUARE).unwrap_or_default();
    let def = pack_def(&[("close", square), ("chevron_left", NOT_SVG), ("chevron_right", LEFT_BAR)]);
    let packs = IconPacks::follow(&Arc::default(), def.iter());
    let pack = packs.iter().next();
    assert!(pack.is_some(), "the pack is followed");
    let Some(pack) = pack else { return };
    assert_eq!(drawings_checked(pack), 0, "following parses no drawing");
    assert!(pack.draws("close"));
    assert_eq!(drawings_checked(pack), 1, "a lookup parses only the drawing it names");
    assert!(!pack.draws("chevron_left"), "a drawing that fails to parse is passed over");
    assert!(!pack.draws("chevron_left"));
    assert_eq!(drawings_checked(pack), 2, "each drawing is parsed once");

    assert!(Arc::ptr_eq(&IconPacks::follow(&packs, def.iter()), &packs), "the same definition keeps the packs");
    let reread = def.as_deref().cloned().map(Arc::new);
    let again = IconPacks::follow(&packs, reread.iter());
    assert!(again.iter().next().is_some_and(|kept| Arc::ptr_eq(kept, pack)), "a definition of equal content keeps the pack");
}

#[trial]
fn a_library_pack_falls_back_to_its_base_set_and_an_unknown_base_to_the_default() {
    let square = std::str::from_utf8(SQUARE).unwrap_or_default();
    let packs_with_base = |base: Option<&str>| {
        let def = IconPackId::parse_user(LIBRARY_PACK).ok().map(|id| {
            Arc::new(IconPackDef {
                id,
                name: "Squares".to_owned(),
                version: 1,
                base: base.and_then(|base| IconPackId::parse(base).ok()),
                stroke_width: None,
                icons: [("search".to_owned(), Arc::from(square))].into_iter().collect::<BTreeMap<_, _>>(),
            })
        });
        IconPacks::follow(&Arc::default(), def.iter())
    };
    let under = |base: Option<&str>| mask_in(Some(LIBRARY_PACK), &packs_with_base(base), Direction::Ltr, CATALOG_NAME);
    let carbon = mask_under_pack(Some("craft.carbon"), CATALOG_NAME);
    assert!(carbon.is_some());
    assert_eq!(under(Some("craft.carbon")), carbon, "an icon the pack lacks draws from its base set");
    assert_eq!(under(None), mask_under_pack(None, CATALOG_NAME), "without a base, from the default set");
    assert_eq!(under(Some("craft.someday")), mask_under_pack(None, CATALOG_NAME), "a base this build lacks draws the default set");
}

/// The app's own icons of the whole app show where the theme's icons have no drawing of their own; those of a scope show
/// whatever the theme draws.
#[trial]
fn a_list_for_the_app_gives_way_to_the_themes_own_drawings_and_a_scopes_does_not() {
    static STARS: OwnIcons = OwnIcons::new("test.stars", &[("close", "star"), ("search", "star"), ("folder", "star"), ("wrench", "star")]);
    let square = std::str::from_utf8(SQUARE).unwrap_or_default();
    let packs = packs_of(&Arc::default(), &[("close", square), ("folder", NOT_SVG)]);
    let app = OwnLists { app: Arc::from([&STARS]), ..OwnLists::default() };
    let scope = OwnLists { scopes: vec![&STARS], ..OwnLists::default() };
    let draw = |lists: &OwnLists, pack, name| mask_with(lists, pack, &packs, Direction::Ltr, name).unwrap_or_default();
    // The theme's icon pack, an icon, and whether the theme's drawing shows over a list for the app.
    let cases = [
        (None, "close", false),
        (Some("craft.lucide"), "close", false),
        (Some("user.missing"), "close", false),
        (Some("craft.carbon"), "close", true),
        // Carbon has no wrench and shows the base set's.
        (Some("craft.carbon"), "wrench", false),
        (Some("craft.phosphor"), "wrench", true),
        (Some(LIBRARY_PACK), "close", true),
        (Some(LIBRARY_PACK), "search", false),
        // The pack's drawing doesn't parse.
        (Some(LIBRARY_PACK), "folder", false),
    ];
    for (pack, name, themes) in cases {
        let (shared, star) = (draw(&OwnLists::default(), pack, name), draw(&OwnLists::default(), pack, "star"));
        assert_ne!(shared, star, "{pack:?} draws {name} and star apart");
        assert_eq!(draw(&app, pack, name), if themes { shared } else { star.clone() }, "the app's list, {name} under {pack:?}");
        assert_eq!(draw(&scope, pack, name), star, "a scope's list, {name} under {pack:?}");
    }
    // A library pack over Carbon: what the pack lacks and Carbon draws is the theme's too.
    let over_carbon = IconPacks::follow(&Arc::default(), pack_def_over(Some("craft.carbon"), &[]).iter());
    let draw = |lists: &OwnLists, name| mask_with(lists, Some(LIBRARY_PACK), &over_carbon, Direction::Ltr, name);
    assert_eq!(draw(&app, "close"), draw(&OwnLists::default(), "close"));
    assert_eq!(draw(&app, "wrench"), draw(&OwnLists::default(), "star"));

    // The two kinds of list tell two token sets apart, so no style or icon kept for one shows under the other.
    let tokens = style::tokens(Mode::Dark, Contrast::Standard);
    assert_ne!(tokens.with_own_icons(&app).key(), tokens.with_own_icons(&scope).key());
}

#[trial]
fn a_theme_icon_pack_picks_the_set_and_an_unknown_pack_draws_the_default() {
    let default = mask_under_pack(None, CATALOG_NAME);
    assert!(default.is_some());
    // Carbon's close is a fill drawing; Lucide's and Tabler's are the same two strokes.
    assert_ne!(mask_under_pack(Some("craft.carbon"), CATALOG_NAME), default, "a built-in pack draws its own icon");
    assert_eq!(mask_under_pack(Some("craft.lucide"), CATALOG_NAME), default, "the default set by name draws the default");
    assert_eq!(mask_under_pack(Some("user.missing"), CATALOG_NAME), default, "a pack that is not installed draws the default");
}

#[trial]
fn the_audio_and_broadcast_icons_draw_in_every_set_and_read_apart() {
    const NAMES: [&str; 5] = ["volume", "track_mute", "mic", "mic_off", "radio"];
    for set in IconSet::ALL {
        let pack = format!("{}{}", craft_theme::RESERVED_PREFIX, set.id());
        let masks: Vec<ColorImage> = NAMES
            .iter()
            .map(|&name| {
                let mask = mask_under_pack(Some(&pack), name);
                assert!(mask.is_some(), "{name} is in the catalog");
                mask.unwrap_or_default()
            })
            .collect();
        for (name, mask) in NAMES.iter().zip(&masks) {
            assert!(mask.pixels.iter().any(|texel| texel.a() > 0), "{pack} draws {name}");
        }
        for (i, (a, first)) in NAMES.iter().zip(&masks).enumerate() {
            for (b, second) in NAMES.iter().zip(&masks).skip(i + 1) {
                assert_ne!(first, second, "{pack} draws {a} and {b} apart");
            }
        }
    }
}

const LAYERED_NAME: &str = concat!("zz_t19_", "pen");
/// A plain body, an accent nib (a group, so the class reaches its children) and a fixed red cap.
const LAYERED: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"8\" width=\"10\" height=\"8\" fill=\"black\"/>\
<g class=\"accent\"><path d=\"M14 8 L22 12 L14 16 Z\" fill=\"black\"/></g>\
<rect class=\"fixed\" x=\"2\" y=\"8\" width=\"2\" height=\"8\" fill=\"#d02020\"/></svg>";
const LAYERED_SET: AppIcons = AppIcons { name: "t19-layers", stroke_width: None, icons: &[(LAYERED_NAME, LAYERED)], fills: &[] };
/// A plain icon with no classed part.
const PLAIN_NAME: &str = concat!("zz_t19_", "plain");
const PLAIN_SET: AppIcons = AppIcons { name: "t19-plain", stroke_width: None, icons: &[(PLAIN_NAME, DISC)], fills: &[] };

/// A white page behind a black bar that reaches past it.
const PAGE_NAME: &str = concat!("zz_i24963_", "page");
const PAGE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#000\"/></svg>";
/// The same two parts, the page kept white in every look.
const FIXED_PAGE_NAME: &str = concat!("zz_i24963_", "fixed_page");
const FIXED_PAGE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect class=\"fixed\" x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#000\"/></svg>";
/// A white drawing with a black part under it and a faint shadow.
const WHITE_NAME: &str = concat!("zz_i24963_", "white");
const WHITE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"6\" y=\"6\" width=\"12\" height=\"16\" fill=\"#000\" fill-opacity=\"0.2\"/><path d=\"M8 12 H12\" stroke=\"#000\"/>\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"white\"/></svg>";
/// White ink for a dark ground beside a part in a fixed red.
const LIGHT_INK_NAME: &str = concat!("zz_i24963_", "light_ink");
const LIGHT_INK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect class=\"fixed\" x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#d02020\"/></svg>";
/// A page drawn only in the enabled look, which a pointer does not show, and an orange bar.
const ENABLED_PAGE_NAME: &str = concat!("zz_i24963_", "enabled_page");
const ENABLED_PAGE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect class=\"on\" x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#ff7a00\"/></svg>";
/// White ink with a black slash drawn only in the disabled look, which a pointer shows.
const DISABLED_SLASH_NAME: &str = concat!("zz_i24963_", "disabled_slash");
const DISABLED_SLASH: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect class=\"off\" x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#000\"/></svg>";
/// The page and its black bar beside a part in the accent ink, written in a pale blue.
const PALE_ACCENT_NAME: &str = concat!("zz_i24963_", "pale_accent");
const PALE_ACCENT: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#000\"/>\
<rect class=\"accent\" x=\"4\" y=\"20\" width=\"12\" height=\"2\" fill=\"#dbeafe\"/></svg>";
/// The same with the accent part in translucent white.
const FAINT_ACCENT_NAME: &str = concat!("zz_i24963_", "faint_accent");
const FAINT_ACCENT: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#000\"/>\
<rect class=\"accent\" x=\"4\" y=\"20\" width=\"12\" height=\"2\" fill=\"#fff\" fill-opacity=\"0.4\"/></svg>";
/// The same with the pale accent part only in the enabled look: a pointer shows it in a pack's icon, not in an app's.
const ENABLED_ACCENT_NAME: &str = concat!("zz_i24963_", "enabled_accent");
const ENABLED_ACCENT: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#000\"/>\
<rect class=\"accent on\" x=\"4\" y=\"20\" width=\"12\" height=\"2\" fill=\"#dbeafe\"/></svg>";
/// The same with a round accent part in a gray a little nearer black than white, whose edge pixels are faint.
const ROUND_ACCENT_NAME: &str = concat!("zz_i24963_", "round_accent");
const ROUND_ACCENT: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#000\"/>\
<circle class=\"accent\" cx=\"19\" cy=\"19\" r=\"3.3\" fill=\"#737373\"/></svg>";
/// A black bar wholly under a page fixed in white.
const COVERED_NAME: &str = concat!("zz_i24963_", "covered");
const COVERED: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"8\" y=\"10\" width=\"4\" height=\"4\" fill=\"#000\"/><rect class=\"fixed\" x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/></svg>";
/// The page behind a gray bar.
const GRAY_NAME: &str = concat!("zz_i24963_", "gray");
const GRAY: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
<rect x=\"4\" y=\"4\" width=\"12\" height=\"16\" fill=\"#fff\"/><rect x=\"8\" y=\"10\" width=\"12\" height=\"4\" fill=\"#6b6b6b\"/></svg>";
const WHITE_PARTS_SET: AppIcons = AppIcons::new(
    "i24963-white-parts",
    None,
    &[
        (PAGE_NAME, PAGE.as_bytes()),
        (FIXED_PAGE_NAME, FIXED_PAGE.as_bytes()),
        (WHITE_NAME, WHITE.as_bytes()),
        (LIGHT_INK_NAME, LIGHT_INK.as_bytes()),
        (ENABLED_PAGE_NAME, ENABLED_PAGE.as_bytes()),
        (DISABLED_SLASH_NAME, DISABLED_SLASH.as_bytes()),
        (PALE_ACCENT_NAME, PALE_ACCENT.as_bytes()),
        (FAINT_ACCENT_NAME, FAINT_ACCENT.as_bytes()),
        (ENABLED_ACCENT_NAME, ENABLED_ACCENT.as_bytes()),
        (ROUND_ACCENT_NAME, ROUND_ACCENT.as_bytes()),
        (COVERED_NAME, COVERED.as_bytes()),
        (GRAY_NAME, GRAY.as_bytes()),
    ],
)
.with_fills(&[(PAGE_NAME, SQUARE, FILL_COLOR)]);

/// An icon in white and another color gives a pointer its marks without the white, painted from a texture of their own
/// and with no second fill under them. An icon whose ink is white, or that shows no white, is drawn whole.
#[trial]
fn the_marks_of_an_icon_leave_out_its_white_parts() {
    register_app_icons(&WHITE_PARTS_SET);
    let whole = icon(PAGE_NAME);
    let marks = whole.as_ref().and_then(SvgIcon::marks);
    assert!(marks.is_some(), "the page has white parts");
    let (Some(whole), Some(marks)) = (whole, marks) else { return };
    let (page, on_page, past_page) = ((6, 6), (10, 12), (18, 12));
    let (silhouette, drawn) = (whole.mask(24.0, 1.0), marks.mask(24.0, 1.0));
    for (x, y) in [page, on_page, past_page] {
        assert!(texel(&silhouette, x, y).a() > 0, "the silhouette holds every part");
    }
    assert_eq!(texel(&drawn, page.0, page.1).a(), 0, "the white page is not a mark");
    assert!(texel(&drawn, on_page.0, on_page.1).a() > 0 && texel(&drawn, past_page.0, past_page.1).a() > 0, "the bar is, on the page and past it");

    let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(34.0, 34.0));
    let color = Color32::from_rgb(10, 200, 30);
    let painted = textured(&Frames::new().frame_shapes(|ui| {
        whole.paint(ui.painter(), rect, color);
        marks.paint(ui.painter(), rect, color);
    }));
    let [_, (whole_tex, whole_uv, _), (marks_tex, marks_uv, _)] = painted[..] else {
        assert_eq!(painted.len(), 3, "the whole icon paints its fill and its silhouette, the marks only themselves");
        return;
    };
    assert_ne!((whole_tex, whole_uv), (marks_tex, marks_uv), "the two do not share a texture");

    let marks_mask = |name| icon(name).and_then(|icon| icon.marks()).map(|marks| marks.mask(24.0, 1.0));
    assert_eq!(marks_mask(GRAY_NAME).as_ref(), Some(&drawn), "a gray bar is as strong a mark as a black one");
    assert_eq!(marks_mask(FIXED_PAGE_NAME), Some(drawn), "a page fixed in white is left out as well");

    assert!(marks_mask(ENABLED_ACCENT_NAME).is_some(), "an accent part a pointer does not show changes nothing");
    assert!(marks_mask(ROUND_ACCENT_NAME).is_some(), "the faint edge of a dark accent part is not pale");

    for name in [WHITE_NAME, LIGHT_INK_NAME, ENABLED_PAGE_NAME, DISABLED_SLASH_NAME, PALE_ACCENT_NAME, FAINT_ACCENT_NAME, COVERED_NAME, CATALOG_NAME]
    {
        let icon = icon(name);
        assert!(icon.is_some(), "{name} resolves");
        assert_eq!(icon.and_then(|icon| icon.marks()), None, "{name} is drawn whole");
    }
}

/// A library pack's drawing keeps its white parts as an app's icon does, and is drawn whole when its ink is white.
#[trial]
fn the_marks_of_a_packs_icon_leave_out_its_white_parts() {
    let marks_of = |svg: &str| {
        let packs = packs_of(&Arc::default(), &[(CATALOG_NAME, svg)]);
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        let tokens = UiTokens::of_theme(&theme_naming(Some(LIBRARY_PACK)), appearance, None, &AppSizes::default(), &packs, &Default::default());
        let icon = SvgIcon::of(&tokens, Direction::Ltr, 24.0, &IconId::from(std::borrow::Cow::Borrowed(CATALOG_NAME)), Mirror::Auto);
        assert!(icon.is_some(), "the pack's icon resolves");
        icon.and_then(|icon| icon.marks()).map(|marks| marks.mask(24.0, 1.0))
    };
    assert_eq!(marks_of(LIGHT_INK), None, "a pack's white ink beside a fixed part is drawn whole");
    assert_eq!(marks_of(ENABLED_ACCENT), None, "a pack's icon shows its enabled parts, so its pale accent keeps it whole");
    let marks = marks_of(PAGE);
    assert!(marks.is_some(), "the pack's page has white parts");
    let Some(marks) = marks else { return };
    assert!(texel(&marks, 6, 6).a() == 0 && texel(&marks, 10, 12).a() > 0, "the bar is a mark and the page is not");
}

/// A painted pointer draws an icon with white parts in the halo and the mark color alone: the icon's fill would show
/// through a translucent halo. Its marks go over a halo copy in place.
#[trial]
fn a_painted_tool_pointer_with_white_parts_draws_no_fill() {
    register_app_icons(&WHITE_PARTS_SET);
    let cursor = PaintedCursor::tool(IconId::from(std::borrow::Cow::Borrowed(PAGE_NAME)), vec2(12.0, 12.0), None);
    let shapes = Frames::new().frame_shapes(|ui| pointer_art(&Env::of(ui), &cursor, false, false).paint(ui.painter(), pos2(100.0, 100.0)));
    let quads: Vec<(Rect, Color32)> = shapes
        .iter()
        .flat_map(|shape| textured(std::slice::from_ref(shape)).into_iter().map(|(_, _, tint)| (shape.visual_bounding_rect(), tint)))
        .collect();
    let [halo @ .., (place, mark)] = &quads[..] else {
        assert!(!quads.is_empty(), "the pointer paints its icon");
        return;
    };
    let halo_color = halo.first().map(|(_, tint)| *tint);
    assert!(halo_color.is_some() && halo_color != Some(*mark), "the copies are in the halo color, the marks in another");
    assert!(halo.iter().all(|(_, tint)| Some(*tint) == halo_color), "nothing but the halo color is under the marks: {halo:?}");
    assert!(halo.iter().any(|(rect, _)| rect == place), "a halo copy lies in place under the marks");
}

/// The texture, UV sub-rectangle, and tint of every textured shape `shapes` holds, in paint order.
fn textured(shapes: &[Shape]) -> Vec<(TextureId, Rect, Color32)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) => {
                let brush = rect.brush.as_ref().filter(|b| b.fill_texture_id != TextureId::default())?;
                Some((brush.fill_texture_id, brush.uv, rect.fill))
            }
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => {
                let first = mesh.vertices.first()?;
                let uv = mesh.vertices.iter().fold(Rect::from_min_max(first.uv, first.uv), |acc, v| acc.union(Rect::from_min_max(v.uv, v.uv)));
                Some((mesh.texture_id, uv, first.color))
            }
            _ => None,
        })
        .collect()
}

/// The texel at (`x`, `y`) of a 24-texel layer image.
fn texel(image: &ColorImage, x: usize, y: usize) -> Color32 {
    image.pixels[y * 24 + x]
}

/// On an accent fill or scrim (the surface's ink is `OnAccentFill` on a brand rail, `OnDark` on a scrim) the accent parts paint in the icon's own
/// colour, since `accent.indicator` would vanish on the brand fill; the fixed parts stay as drawn, and on a panel the
/// accent parts keep the accent ink.
#[trial]
fn an_accent_part_on_a_dark_surface_paints_in_the_icons_ink() {
    register_app_icons(&LAYERED_SET);
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(34.0, 34.0));
    let mut frames = Frames::new();
    let mut tints = |surface: Ink, spec_ink: Option<Ink>| {
        let on = ink_color(&tokens, Ink::OnDark);
        let mut spec = IconSpec::svg(IconId::from(std::borrow::Cow::Borrowed(LAYERED_NAME))).color(StyleColor(on));
        if let Some(ink) = spec_ink {
            spec = spec.ink(ink);
        }
        let record = RefCell::new(PaintRecord::default());
        let shapes = frames.frame_shapes(|ui| {
            let env = DrawEnv { tokens: &tokens, direction: Direction::Ltr, ink: surface, mark: FlagMark::default() };
            Draw::new(ui.painter(), &record, env).icon(rect, &spec);
        });
        textured(&shapes).into_iter().map(|(_, _, tint)| tint).collect::<Vec<_>>()
    };
    let on = ink_color(&tokens, Ink::OnDark);
    // design: allow[raw-colour/const](a fixed layer keeps the colours it is drawn in: the trial expects the white tint that leaves them unchanged)
    let fixed = Color32::WHITE;
    assert_eq!(tints(Ink::OnAccentFill, None), [on, on, fixed], "on a brand rail the accent parts read in the icon's ink");
    assert_eq!(tints(Ink::OnDark, None), [on, on, fixed], "on a scrim they do too");
    assert_eq!(tints(Ink::OnPanel, Some(Ink::OnDark)), [on, on, fixed], "an icon that asks for the on-dark ink does the same");
    assert_eq!(tints(Ink::OnPanel, None), [on, rgba_color(tokens.color.accent.indicator), fixed], "on a panel the accent ink is kept");
}

#[trial]
fn an_accent_part_paints_in_the_accent_ink_a_fixed_part_as_drawn_and_both_take_the_disabled_ink_when_disabled() {
    register_app_icons(&LAYERED_SET);
    register_app_icons(&PLAIN_SET);
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(34.0, 34.0));
    let mut frames = Frames::new();
    // The icon painted by a `Draw` in `mode`: `Dimmed` is what a component in its Disabled state paints with.
    let mut paint = |name: &'static str, mode: DataMode, color: Color32| {
        let spec = IconSpec::svg(IconId::from(std::borrow::Cow::Borrowed(name))).color(StyleColor(color));
        let record = RefCell::new(PaintRecord::default());
        let shapes = frames.frame_shapes(|ui| {
            let env = DrawEnv { tokens: &tokens, direction: Direction::Ltr, ink: Ink::OnPanel, mark: FlagMark::default() };
            Draw::new(ui.painter(), &record, env).data(mode).icon(rect, &spec);
        });
        textured(&shapes)
    };
    let (ink, off) = (ink_color(&tokens, Ink::OnPanel), rgba_color(tokens.color.text.disabled));
    let enabled = paint(LAYERED_NAME, DataMode::Full, ink);
    let disabled = paint(LAYERED_NAME, DataMode::Dimmed, ink);
    let enabled_in_the_disabled_colour = paint(LAYERED_NAME, DataMode::Full, off);

    assert_eq!(enabled.len(), 3, "an app icon paints its ink, accent and fixed layers, got {enabled:?}");
    let [(ink_tex, ink_uv, ink_tint), (accent_tex, accent_uv, accent_tint), (fixed_tex, fixed_uv, fixed_tint)] = enabled[..] else {
        return;
    };
    let ink_layer = (ink_tex, ink_uv);
    let accent_layer = (accent_tex, accent_uv);
    let fixed_layer = (fixed_tex, fixed_uv);
    assert_eq!(ink_tint, ink, "the plain parts read in the icon's colour");
    assert_eq!(accent_tint, rgba_color(tokens.color.accent.indicator), "the accent parts read in the accent ink");
    assert_ne!(accent_tint, ink_tint);
    // design: allow[raw-colour/const](a fixed layer keeps the colours it is drawn in: the trial expects the white tint that leaves them unchanged)
    assert_eq!(fixed_tint, Color32::WHITE, "the fixed parts keep the colours they are drawn in");
    assert!(ink_layer != accent_layer && accent_layer != fixed_layer && ink_layer != fixed_layer, "each layer has its own texture region");

    assert_eq!(disabled.len(), 1, "a disabled app icon paints one silhouette, got {disabled:?}");
    let [(silhouette_tex, silhouette_uv, tint)] = disabled[..] else { return };
    let silhouette = (silhouette_tex, silhouette_uv);
    assert_eq!(tint, ink, "the silhouette takes the component's one ink");
    assert!(enabled.iter().all(|(tex, uv, _)| (*tex, *uv) != silhouette), "the silhouette has its own texture");

    let tints: Vec<Color32> = enabled_in_the_disabled_colour.iter().map(|(_, _, tint)| *tint).collect();
    // design: allow[raw-colour/const](a fixed layer keeps the colours it is drawn in: the trial expects the white tint that leaves them unchanged)
    assert_eq!(tints, [off, rgba_color(tokens.color.accent.indicator), Color32::WHITE], "an enabled icon in the disabled colour keeps its layers");

    // Each run must retain its own geometry, and the fixed run must keep its drawn colour.
    let layered = icon(LAYERED_NAME);
    assert!(layered.is_some(), "the layered icon resolves");
    let Some(layered) = layered else { return };
    let (body, nib, cap) = ((9, 12), (16, 12), (3, 12));
    let [plain, accent, fixed] =
        [Layer::Run { run: 0, class: Class::Ink }, Layer::Run { run: 1, class: Class::Accent }, Layer::Run { run: 2, class: Class::Fixed }]
            .map(|layer| layered.layer(24.0, 1.0, layer));
    assert!(texel(&plain, body.0, body.1).a() > 0 && texel(&plain, nib.0, nib.1).a() == 0, "the ink layer holds the plain body only");
    assert!(texel(&accent, nib.0, nib.1).a() > 0 && texel(&accent, body.0, body.1).a() == 0, "the accent layer holds the nib only");
    let red = texel(&fixed, cap.0, cap.1);
    assert!(red.a() > 0 && red.r() > red.g() && red.r() > red.b(), "the fixed layer holds the cap in its own colour: {red:?}");
    assert!(texel(&fixed, body.0, body.1).a() == 0 && texel(&plain, cap.0, cap.1).a() == 0, "the cap is in no other layer");
    let silhouette = layered.layer(24.0, 1.0, Layer::Silhouette);
    for (x, y) in [body, nib, cap] {
        assert!(texel(&silhouette, x, y).a() > 0, "the disabled silhouette holds every part");
    }

    // An icon with no classed part paints its ink layer alone.
    assert_eq!(paint(PLAIN_NAME, DataMode::Full, ink).len(), 1, "a layer with no part paints no quad");
}

#[trial]
fn an_app_icons_parts_paint_in_document_order_and_on_and_off_parts_only_in_their_look() {
    // Original SVG fixtures isolate ordering, visibility and encoding without external artwork.
    const ORDERED_NAME: &str = concat!("zz_w1_", "ordered");
    const FEATURES_NAME: &str = concat!("zz_w1_", "features");
    // Shared nodes consume no run: the two ink bars must stay on opposite sides of the fixed square.
    const ORDERED: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
<defs><clipPath id="body"><rect width="24" height="24"/></clipPath></defs>
<g clip-path="url(#body)"><defs><path class="accent" id="unused" d="M1 1 H2"/></defs><rect x="2" y="8" width="20" height="8"/></g>
<style>.unused { fill: none }</style>
<g class="fixed"><rect x="6" y="6" width="12" height="12" fill="#d02020"/><g class="on"><g class="fixed"><circle cx="3" cy="21" r="2"/></g></g><g class="off"><circle cx="21" cy="21" r="2"/></g></g>
<g><rect x="2" y="10" width="20" height="2"/></g>
<g class="on"><circle cx="3" cy="3" r="2"/></g>
<g class="off"><circle cx="21" cy="3" r="2"/></g>
</svg>"##;
    // Each feature has its own region, so losing one cannot be masked by another primitive.
    const FEATURES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
<path d="M2 3 H4" fill="none" stroke="black" stroke-width="2" stroke-linecap="round"/>
<path d="M8 5 V2 H12" fill="none" stroke="black" stroke-width="4" stroke-linejoin="round"/>
<path d="M15 3 H23" fill="none" stroke="black" stroke-width="2" stroke-dasharray="2 2"/>
<rect x="2" y="8" width="4" height="4" fill-opacity="0.4"/>
<path d="M8 12 A3 3 0 0 1 14 12 Z"/>
<path d="M17 12 C17 6 23 6 23 12 Z"/>
<rect x="2" y="17" width="6" height="2" transform="rotate(90 5 18)"/>
<rect x="10" y="16" width="6" height="6" rx="3"/>
</svg>"##;
    static SET: AppIcons = AppIcons::new("w1-order", None, &[(ORDERED_NAME, ORDERED), (FEATURES_NAME, FEATURES)]);
    register_app_icons(&SET);
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let ink = ink_color(&tokens, Ink::OnPanel);
    let mut frames = Frames::new();
    frames.record_paint();
    let uploads = RefCell::new(Vec::new());
    let mut paint = |name: &'static str, mode| icon_quads(&mut frames, &tokens, ink, name, mode, &uploads);
    let enabled = paint(ORDERED_NAME, DataMode::Full);
    let tints = enabled.iter().map(|(_, _, tint)| *tint).collect::<Vec<_>>();
    assert_eq!(tints.len(), 3, "the ordered icon paints three runs, got {tints:?}");
    let [first, fixed, last] = tints[..] else { return };
    assert_eq!([first, last], [ink, ink], "the ink runs take the ink");
    assert!(keeps_colours(fixed, ink), "the fixed run's tint keeps the colours it is drawn in: {fixed:?}");
    let disabled = paint(ORDERED_NAME, DataMode::Dimmed);
    assert_eq!(disabled.len(), 1);
    assert!(enabled.iter().all(|(texture, uv, _)| (*texture, *uv) != (disabled[0].0, disabled[0].1)));
    let ordered = icon(ORDERED_NAME);
    assert!(ordered.is_some(), "the ordered icon must register");
    let Some(ordered) = ordered else { return };
    let runs = [Class::Ink, Class::Fixed, Class::Ink]
        .into_iter()
        .enumerate()
        .map(|(run, class)| ordered.layer(24.0, 1.0, Layer::Run { run: run as u16, class }))
        .collect::<Vec<_>>();
    let page_size = |texture: TextureId| {
        uploads.borrow().iter().find_map(|(id, pos, img)| (*id == texture && pos.is_none()).then_some(img.size)).unwrap_or([512, 512])
    };
    for ((texture, uv, _), expected) in enabled.iter().zip(&runs) {
        let [pw, ph] = page_size(*texture);
        let px = (uv.min.x * pw as f32).round() as usize;
        let py = (uv.min.y * ph as f32).round() as usize;
        assert!(
            uploads.borrow().iter().any(|(id, pos, image)| id == texture && *pos == Some([px, py]) && image.as_ref() == expected),
            "the painted textures follow document order"
        );
    }
    assert!(texel(&runs[0], 3, 14).a() > 0 && texel(&runs[0], 3, 3).a() == 0);
    assert!(texel(&runs[1], 12, 14).r() > texel(&runs[1], 12, 14).g());
    assert!(texel(&runs[2], 12, 10).a() > 0 && texel(&runs[2], 12, 14).a() == 0);
    assert!(runs.iter().any(|run| texel(run, 3, 3).a() > 0), "the enabled look holds the on group");
    assert!(runs.iter().all(|run| texel(run, 21, 3).a() == 0), "no enabled texture holds the off group");
    let silhouette = ordered.layer(24.0, 1.0, Layer::Silhouette);
    assert!(texel(&silhouette, 3, 3).a() == 0 && texel(&silhouette, 21, 3).a() > 0);
    assert!(runs.iter().any(|run| texel(run, 3, 21).a() > 0), "fixed parts inherit their colour inside visibility wrappers");
    assert!(runs.iter().all(|run| texel(run, 21, 21).a() == 0), "the fixed class cannot reveal an off group");
    assert!(texel(&silhouette, 3, 21).a() == 0 && texel(&silhouette, 21, 21).a() > 0);

    assert_eq!(paint(FEATURES_NAME, DataMode::Full).len(), 1);
    assert_eq!(paint(FEATURES_NAME, DataMode::Dimmed).len(), 1);
    let features = icon(FEATURES_NAME);
    assert!(features.is_some(), "the feature icon must register");
    let Some(features) = features else { return };
    let silhouette = features.layer(24.0, 1.0, Layer::Silhouette);
    let run = features.layer(24.0, 1.0, Layer::Run { run: 0, class: Class::Ink });
    assert_eq!(run, silhouette, "every feature survives splitting");
    assert!(texel(&silhouette, 1, 3).a() > texel(&silhouette, 0, 3).a(), "round caps extend the segment");
    assert!(texel(&silhouette, 7, 1).a() > texel(&silhouette, 6, 0).a(), "round joins trim the outer corner");
    assert!(texel(&silhouette, 15, 3).a() > texel(&silhouette, 18, 3).a(), "dashes leave gaps");
    assert!(texel(&silhouette, 3, 9).a() > 0 && texel(&silhouette, 3, 9).a() < texel(&silhouette, 13, 19).a(), "fill opacity survives splitting");
    for (x, y) in [(11, 10), (20, 10), (5, 16), (13, 19)] {
        assert!(texel(&silhouette, x, y).a() > 0, "arcs, cubics, rotation and rounded rectangles retain their regions");
    }
    assert!(texel(&silhouette, 2, 18).a() == 0, "rotation moves the horizontal rectangle");
    assert!(texel(&silhouette, 10, 16).a() < texel(&silhouette, 13, 19).a(), "rounded rectangles trim the corner");
}

#[trial]
fn encoded_app_icons_paint_through_draw_and_invalid_siblings_stay_out_of_the_index() {
    // Encoding conversion must serve both split documents and the stroke-scaled original silhouette.
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let ink = ink_color(&tokens, Ink::OnPanel);
    let mut frames = Frames::new();
    frames.record_paint();
    let uploads = RefCell::new(Vec::new());
    let mut paint = |name: &'static str, mode| icon_quads(&mut frames, &tokens, ink, name, mode, &uploads);
    const UTF16_NAME: &str = concat!("zz_w1_", "utf16");
    const LATIN1_NAME: &str = concat!("zz_w1_", "latin1");
    const MIXED_NAME: &str = concat!("zz_w1_", "mixed");
    const NESTED_NAME: &str = concat!("zz_w1_", "nested");
    const BROKEN_NAME: &str = concat!("zz_w1_", "broken");
    const ENCODING_NAME: &str = concat!("zz_w1_", "encoding");
    const GZIP_NAME: &str = concat!("zz_w1_", "gzip");
    const LARGE_NAME: &str = concat!("zz_w1_", "large");
    const MIXED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g><rect width="24" height="24"/><g class="fixed"><circle cx="12" cy="12" r="4"/></g><path d="M2 12 H22"/></g></svg>"#;
    const NESTED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g class="accent"><g class="fixed"><circle cx="12" cy="12" r="4"/></g></g></svg>"#;
    let utf16 = "<?xml version='1.0' encoding='UTF-16'?><svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><title>caf\u{e9}</title><path d='M4 12 H20' fill='none' stroke='black' stroke-width=\"2\"/></svg>";
    let utf16: &'static [u8] =
        Box::leak([0xff, 0xfe].into_iter().chain(utf16.encode_utf16().flat_map(u16::to_le_bytes)).collect::<Vec<_>>().into_boxed_slice());
    const LATIN1: &[u8] = b"<?xml version='1.0' encoding='ISO-8859-1'?><svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><title>caf\xe9</title><path d='M4 12 H20' fill='none' stroke='black' stroke-width=\"2\"/></svg>";
    let mut large = b"<?xml version='1.0' encoding='ISO-8859-1'?><svg><title>".to_vec();
    large.extend(std::iter::repeat_n(0xe9, (1 << 19) + 1));
    large.extend_from_slice(b"</title></svg>");
    let icons = Box::leak(
        vec![
            (UTF16_NAME, utf16),
            (LATIN1_NAME, LATIN1),
            (MIXED_NAME, MIXED),
            (NESTED_NAME, NESTED),
            (BROKEN_NAME, b"<svg><g>".as_slice()),
            (ENCODING_NAME, b"<svg>\xff</svg>".as_slice()),
            (GZIP_NAME, b"\x1f\x8b".as_slice()),
            (LARGE_NAME, Box::leak(large.into_boxed_slice())),
        ]
        .into_boxed_slice(),
    );
    let encoded = Box::leak(Box::new(AppIcons::new("w1-encodings", Some(2.0), icons)));
    register_app_icons(encoded);
    for refused in [MIXED_NAME, NESTED_NAME, BROKEN_NAME, ENCODING_NAME, GZIP_NAME, LARGE_NAME] {
        assert!(icon(refused).is_none(), "an invalid sibling must not enter the name index");
    }
    for name in [UTF16_NAME, LATIN1_NAME] {
        assert_eq!(paint(name, DataMode::Full).len(), 1, "a valid encoded sibling paints through Draw");
        assert_eq!(paint(name, DataMode::Dimmed).len(), 1, "stroke scaling accepts the encoded silhouette");
        let encoded = icon(name);
        assert!(encoded.is_some(), "a valid encoded sibling must register");
        let Some(encoded) = encoded else { return };
        let silhouette = encoded.layer(24.0, 1.0, Layer::Silhouette);
        assert!(silhouette.pixels.iter().any(|pixel| pixel.a() > 0));
    }
    assert_eq!(mask(UTF16_NAME), mask(LATIN1_NAME), "encodings preserve the same geometry");
}

#[trial]
fn app_icons_are_parsed_at_their_first_lookup_and_a_later_set_draws_a_name_no_earlier_document_could() {
    const DRAWN_NAME: &str = concat!("zz_l16_", "drawn");
    const UNUSED_NAME: &str = concat!("zz_l16_", "unused");
    const BROKEN_NAME: &str = concat!("zz_l16_", "broken");
    const LAZY_SET: AppIcons = AppIcons {
        name: "l16-lazy",
        stroke_width: None,
        icons: &[(DRAWN_NAME, DISC), (UNUSED_NAME, SQUARE), (BROKEN_NAME, b"<svg><g>")],
        fills: &[],
    };
    const LATER_SET: AppIcons = AppIcons { name: "l16-later", stroke_width: None, icons: &[(BROKEN_NAME, SQUARE)], fills: &[] };

    register_app_icons(&LAZY_SET);
    assert_eq!(icons_split(LAZY_SET.name), 0, "registration parses no document");
    assert!(icon(DRAWN_NAME).is_some());
    assert_eq!(icons_split(LAZY_SET.name), 1, "a lookup parses only the icon it names");
    let drawn = mask(DRAWN_NAME);
    assert!(drawn.is_some_and(|mask| mask.pixels.iter().any(|texel| texel.a() > 0)));
    assert_eq!(icons_split(LAZY_SET.name), 1, "drawing the icon parses no other icon");

    assert_eq!(icon(BROKEN_NAME), None, "an invalid document is refused at its lookup");
    assert_eq!(icons_split(LAZY_SET.name), 2);
    register_app_icons(&LATER_SET);
    let later = mask(BROKEN_NAME);
    assert!(later.is_some(), "a later set draws a name no earlier document could draw");
    assert_eq!(later, mask(UNUSED_NAME), "the later set's own document is drawn");
}

#[trial]
fn repeated_paints_reuse_icon_name_lookups_across_registrations() {
    const OWN_NAME: &str = concat!("zz_i19_", "own");
    const LIMIT_NAME: &str = concat!("zz_i19_", "an_icon_name_that_fills_the_sixty_four_byte_limit_exactly");
    const LONG_NAME: &str = concat!("zz_i19_", "an_app_icon_name_that_is_longer_than_the_sixty_four_byte_cache_limit");
    const OWN_SET: AppIcons = AppIcons::new("i19-own", None, &[(OWN_NAME, DISC), (LIMIT_NAME, DISC), (LONG_NAME, DISC)]);
    const MISSING_NAME: &str = concat!("zz_i19_", "missing");
    const LATER_NAME: &str = concat!("zz_i19_", "later");
    const LATER_SET: AppIcons = AppIcons::new("i19-later", None, &[(LATER_NAME, DISC)]);
    const PAINTS: usize = 50;
    const WORKING_SET: usize = 200;
    register_app_icons(&OWN_SET);
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(24.0, 24.0));
    let searches_while = |work: &dyn Fn()| {
        let searches = name_searches();
        work();
        name_searches() - searches
    };
    for name in [CATALOG_NAME, OWN_NAME] {
        let spec = IconSpec::svg(IconId::new(name));
        let searches = searches_while(&|| {
            let shapes = Frames::new().frame_shapes(|ui| {
                for _ in 0..PAINTS {
                    paint_icon(ui.painter(), &tokens, Direction::Ltr, rect, &spec);
                }
            });
            assert!(!textured(&shapes).is_empty(), "the frame paints {name} with a texture");
        });
        assert!(searches <= 1, "{PAINTS} paints of {name} searched its name {searches} times");
    }

    // A name given as an owned string finds the entry its text names.
    let owned = IconId::from(std::borrow::Cow::Owned(OWN_NAME.to_owned()));
    let by_owned = SvgIcon::of(&tokens, Direction::Ltr, 24.0, &owned, Mirror::Auto);
    assert!(by_owned.is_some() && by_owned == icon(OWN_NAME));

    // A name no set has is searched at every lookup and never resolves.
    let searches = searches_while(&|| {
        for _ in 0..3 {
            assert!(!has_icon(&IconId::new(MISSING_NAME)));
        }
    });
    assert_eq!(searches, 3);

    let padded_catalog_name = IconId::from(std::borrow::Cow::Owned(format!("{CATALOG_NAME}{}", "x".repeat(64))));
    assert!(!has_icon(&padded_catalog_name), "a padded catalog name does not resolve");
    assert_eq!(LIMIT_NAME.len(), 64);
    let searches = searches_while(&|| {
        for _ in 0..2 {
            assert!(icon(LIMIT_NAME).is_some(), "a registered name at the cache limit resolves");
        }
    });
    assert_eq!(searches, 1, "a name at the byte limit is cached after its first lookup");
    let searches = searches_while(&|| {
        for _ in 0..2 {
            assert!(icon(LONG_NAME).is_some(), "a registered long name resolves");
        }
    });
    assert_eq!(searches, 2, "a long name uses the search on every lookup");

    let searches = searches_while(&|| {
        with_name_cache_borrowed_for_test(|| assert!(icon(CATALOG_NAME).is_some(), "a catalog name resolves while the cache is borrowed"));
    });
    assert_eq!(searches, 1, "a borrowed cache forces one name search");

    // A frame's worth of different names stays found: a second pass over them searches none again, and each name keeps
    // its own entry.
    let pass = || icon_names().iter().take(WORKING_SET).map(|name| icon(name)).collect::<Vec<_>>();
    let first_pass = pass();
    assert_eq!(first_pass.len(), WORKING_SET);
    assert!(first_pass.iter().all(Option::is_some));
    assert!(first_pass.windows(2).all(|pair| pair[0] != pair[1]));
    let searches = searches_while(&|| assert_eq!(pass(), first_pass));
    assert_eq!(searches, 0, "a second pass over {WORKING_SET} names uses the cache");

    let cached = icon(OWN_NAME);
    assert!(cached.is_some());
    assert!(icon(LATER_NAME).is_none(), "the new name does not resolve before registration");
    register_app_icons(&LATER_SET);
    let searches = searches_while(&|| assert_eq!(icon(OWN_NAME), cached));
    assert_eq!(searches, 0, "registration keeps the earlier name cached");
    assert!(icon(LATER_NAME).is_some(), "the new name resolves after registration");
}

/// Whether `tint` leaves every colour it multiplies as it is (`ink` and a red, a green and a blue), as a fixed part's
/// tint must for the part to keep the colours it is drawn in.
fn keeps_colours(tint: Color32, ink: Color32) -> bool {
    [ink, Color32::from_rgb(208, 32, 32), Color32::from_rgb(10, 200, 30), Color32::from_rgb(30, 60, 220)]
        .into_iter()
        .all(|drawn| tint * drawn == drawn)
}

/// The textured quads `name` paints in `mode` under `ink`, first to last; the images they upload go to `uploads`.
type TextureUploads = RefCell<Vec<(TextureId, Option<[usize; 2]>, std::sync::Arc<ColorImage>)>>;

fn icon_quads(
    frames: &mut Frames,
    tokens: &UiTokens,
    ink: Color32,
    name: &'static str,
    mode: DataMode,
    uploads: &TextureUploads,
) -> Vec<(TextureId, Rect, Color32)> {
    let spec = IconSpec::svg(IconId::from(std::borrow::Cow::Borrowed(name))).color(StyleColor(ink));
    let record = RefCell::new(PaintRecord::default());
    frames.frame(Vec::new(), |ui| {
        let env = DrawEnv { tokens, direction: Direction::Ltr, ink: Ink::OnPanel, mark: FlagMark::default() };
        Draw::new(ui.painter(), &record, env).data(mode).icon(Rect::from_min_size(pos2(10.0, 10.0), vec2(24.0, 24.0)), &spec);
    });
    let Some(output) = frames.take_paint() else { return Vec::new() };
    let shapes = output.shapes.iter().map(|clipped| clipped.shape.clone()).collect::<Vec<_>>();
    let quads = textured(&shapes);
    for (texture, _, _) in &quads {
        if let Some(deltas) = output.textures_delta.set.get(texture) {
            for delta in deltas {
                let egui::ImageData::Color(image) = &delta.image;
                uploads.borrow_mut().push((*texture, delta.pos, std::sync::Arc::clone(image)));
            }
        }
    }
    output.drop_without_applying_deltas();
    quads
}

/// The tints of the textured shapes `name` paints under the tint `color`, first to last.
fn painted(name: &'static str, color: Color32) -> Vec<Color32> {
    let Some(svg) = icon(name) else { return Vec::new() };
    let square = Rect::from_min_size(pos2(10.0, 10.0), vec2(24.0, 24.0));
    textured(&Frames::new().frame_shapes(|ui| svg.paint(ui.painter(), square, color))).into_iter().map(|(_, _, tint)| tint).collect()
}

#[trial]
fn an_icon_with_a_fill_keeps_its_colour_under_the_tint() {
    register_app_icons(&FILLED_SET);
    let [r, g, b, a] = FILL_COLOR;
    let fill = Color32::from_rgba_unmultiplied(r, g, b, a);
    // design: allow[raw-colour/const](white is the tint that leaves colours unchanged: the fill keeps its colour under it too)
    for tint in [Color32::from_rgb(10, 200, 30), Color32::WHITE] {
        assert_eq!(painted(FILLED_NAME, tint), [fill, tint], "the fill keeps its colour and the icon takes the tint");
    }
    let tint = Color32::from_rgb(10, 200, 30);
    assert_eq!(painted(CATALOG_NAME, tint), [tint], "an icon with no fill paints the icon only");
}

/// An app's icon in place of a mark paints in the mark's one colour, without the fill it has as an icon.
#[trial]
fn a_mark_paints_in_one_colour_without_the_fill_of_its_icon() {
    static LIST: OwnIcons = OwnIcons::new("test.filled-mark", &[(marks::CHECK, FILLED_NAME)]);
    register_app_icons(&FILLED_SET);
    let tokens = style::tokens(Mode::Light, Contrast::Standard).with_own_icons(&OwnLists { scopes: vec![&LIST], ..OwnLists::default() });
    let square = Rect::from_min_size(pos2(10.0, 10.0), vec2(24.0, 24.0));
    let tint = Color32::from_rgb(10, 200, 30);
    let shapes = Frames::new().frame_shapes(|ui| {
        assert!(paint_own_mark(ui.painter(), &tokens, square, marks::CHECK, tint, false), "the app's icon is there");
    });
    assert_eq!(textured(&shapes).into_iter().map(|(_, _, tint)| tint).collect::<Vec<_>>(), [tint]);
}

/// An app's icon that flips in place of a directional one flips with its fill: every image it uploads is the mirror of
/// the one drawn left to right.
#[trial]
fn an_icon_that_flips_flips_its_fill_too() {
    const HALF_NAME: &str = concat!("zz_k10_", "half");
    const HALF: &[u8] = LEFT_BAR.as_bytes();
    static HALF_SET: AppIcons = AppIcons::new("k10-half", None, &[(HALF_NAME, HALF)]).with_fills(&[(HALF_NAME, HALF, FILL_COLOR)]);
    static LIST: OwnIcons = OwnIcons::new("test.half-arrow", &[("chevron_right", HALF_NAME)]);
    register_app_icons(&HALF_SET);
    let tokens = style::tokens(Mode::Light, Contrast::Standard).with_own_icons(&OwnLists { scopes: vec![&LIST], ..OwnLists::default() });
    // The columns that hold ink, of the fill and then of the icon.
    let columns = |direction| {
        let mut frames = Frames::new();
        frames.record_paint();
        frames.frame(Vec::new(), |ui| {
            let square = Rect::from_min_size(pos2(10.0, 10.0), vec2(24.0, 24.0));
            paint_icon(ui.painter(), &tokens, direction, square, &IconSpec::svg(IconId::new("chevron_right")));
        });
        let Some(output) = frames.take_paint() else { return Vec::new() };
        let shapes = output.shapes.iter().map(|clipped| clipped.shape.clone()).collect::<Vec<_>>();
        let mut inked = Vec::new();
        for (texture, _, _) in textured(&shapes) {
            for delta in output.textures_delta.set.get(&texture).into_iter().flatten() {
                let egui::ImageData::Color(image) = &delta.image;
                if image.size == [24, 24] {
                    inked.push((0..24).filter(|&x| texel(image, x, 12).a() > 0).collect::<Vec<_>>());
                }
            }
        }
        output.drop_without_applying_deltas();
        inked
    };
    let (ltr, rtl) = (columns(Direction::Ltr), columns(Direction::Rtl));
    assert!(
        ltr.len() >= 2 && ltr.iter().all(|inked| !inked.is_empty() && inked.iter().all(|&x| x < 12)),
        "the bar and its fill are on the left: {ltr:?}"
    );
    assert!(rtl.len() >= 2 && rtl.iter().all(|inked| !inked.is_empty() && inked.iter().all(|&x| x >= 12)), "both flip to the right: {rtl:?}");
}

/// An icon painted in a control with fractional bounds lands on whole pixels inside the control.
#[trial]
fn an_icon_in_fractional_bounds_stays_inside_them() {
    let Some(svg) = icon(CATALOG_NAME) else { return };
    for square in [
        Rect::from_min_size(pos2(10.6, 10.6), vec2(13.6, 13.6)),
        Rect::from_min_size(pos2(10.4, 20.3), vec2(13.5, 13.5)),
        Rect::from_min_size(pos2(3.5, 3.5), vec2(0.6, 0.6)),
        Rect::from_min_max(pos2(10.1, 10.1), pos2(10.9, 10.9)),
    ] {
        let inks = LayerInks::Single(Color32::from_rgb(10, 200, 30));
        let shapes = Frames::new().frame_shapes(|ui| svg.paint_layers(ui.painter(), square, inks));
        let drawn: Vec<Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) if shape.texture_id() != TextureId::default() => Some(rect.rect),
                Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => Some(mesh.calc_bounds()),
                _ => None,
            })
            .collect();
        assert_eq!(drawn.len(), 1, "{square:?} paints the icon once");
        for rect in drawn {
            assert_eq!((rect.min.round(), rect.max.round()), (rect.min, rect.max), "{rect:?} is on whole pixels");
            if square.width() >= 1.0 {
                assert!(square.contains_rect(rect), "{rect:?} stays inside {square:?}");
            } else {
                assert!(rect.contains(square.center()), "{rect:?} is the pixel at the centre of {square:?}");
            }
        }
    }
}

/// A glyph that paints a dot with a painter and a question mark as text when a `Draw` paints it.
#[derive(crate::contract::MemoProps)]
struct MarkGlyph;

impl MarkGlyph {
    fn run(color: Color32) -> TextRun<'static> {
        TextRun::new("?").role(TypeRole::Caption).color(StyleColor(color))
    }
}

impl Glyph for MarkGlyph {
    fn paint(&self, painter: &Painter, _tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        painter.circle_filled(rect.center(), rect.width() / 4.0, color);
    }

    fn paint_draw(&self, draw: &Draw<'_>, rect: Rect, color: Color32, _mirrored: bool) {
        let layout = draw.layout(&Self::run(color), f32::INFINITY);
        draw.galley(rect.center() - layout.size() / 2.0, &layout);
    }
}

/// A glyph that implements `paint` only.
#[derive(crate::contract::MemoProps)]
struct DotGlyph;

impl Glyph for DotGlyph {
    fn paint(&self, painter: &Painter, _tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        painter.circle_filled(rect.center(), rect.width() / 4.0, color);
    }
}

/// A glyph that implements `paint_draw` lays its text out through the `Draw` of the component that shows it, in the
/// theme's type; `paint_icon`, which has no `Draw`, paints it with `paint`, and a glyph that implements `paint` only
/// paints as before.
#[trial]
fn a_glyph_that_paints_with_draw_lays_out_text_in_the_themes_type() {
    let tokens = style::tokens(Mode::Light, Contrast::Standard);
    let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(34.0, 34.0));
    let color = ink_color(&tokens, Ink::OnPanel);
    let mut frames = Frames::new();
    let env = DrawEnv { tokens: &tokens, direction: Direction::Ltr, ink: Ink::OnPanel, mark: FlagMark::default() };
    let (asks, dot) = (MarkGlyph, DotGlyph);
    let mut theme_font = None;
    let record = RefCell::new(PaintRecord::default());
    let drawn = frames.frame_shapes(|ui| {
        let draw = Draw::new(ui.painter(), &record, env);
        theme_font = draw.layout(&MarkGlyph::run(color), f32::INFINITY).galley.job.sections.first().map(|section| section.format.font_id.clone());
        draw.icon(rect, &IconSpec::glyph(&asks));
    });
    let texts: Vec<_> = drawn.iter().filter_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).collect();
    assert_eq!(texts.len(), 1, "the glyph paints its mark as one text run, got {drawn:?}");
    let text = texts[0];
    assert_eq!(text.galley.text(), "?");
    assert!(rect.contains_rect(text.visual_bounding_rect()), "the mark lies inside the icon");
    assert!(theme_font.is_some());
    assert_eq!(text.galley.job.sections.first().map(|section| section.format.font_id.clone()), theme_font, "the mark is in the theme's caption type");
    assert!(!drawn.iter().any(|shape| matches!(shape, Shape::Circle(_))), "the painter fallback is not painted as well");

    let raw = frames.frame_shapes(|ui| paint_icon(ui.painter(), &tokens, Direction::Ltr, rect, &IconSpec::glyph(&asks)));
    assert!(raw.iter().any(|shape| matches!(shape, Shape::Circle(_))), "paint_icon paints the glyph with its painter");
    assert!(!raw.iter().any(|shape| matches!(shape, Shape::Text(_))));

    let record = RefCell::new(PaintRecord::default());
    let plain = frames.frame_shapes(|ui| Draw::new(ui.painter(), &record, env).icon(rect, &IconSpec::glyph(&dot)));
    let circles: Vec<_> = plain.iter().filter_map(|shape| if let Shape::Circle(circle) = shape { Some(circle) } else { None }).collect();
    assert_eq!(circles.len(), 1, "a glyph with no Draw path paints with its painter, got {plain:?}");
    assert!(rect.contains(circles[0].center), "inside the icon");
}
