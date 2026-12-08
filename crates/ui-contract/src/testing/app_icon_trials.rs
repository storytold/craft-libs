//! Trials of app icons: which drawing shows at a size and that each kind of drawing rasterises, and which icon an env
//! shows: the entry of the app-icon set its theme names for the host's app, else the app's shipped icon, in a theme
//! scope as at the root, with idle frames doing no icon work.
#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "trial code: clippy.toml allows panic and expect in tests, and trials are compiled into the library"
)]

use crate::primitives::app_icon_art::{icons_built, master_decodes};
use crate::runtime::env::{Env, RootEnv, ThemeScope};
use crate::style::{AppIconArt, AppIconDrawing, AppIconSets};
use crate::testing::style::root_token_resolves;
use crate::testing::{Frames, trial};
use craft_host::{AppIconSource, AppInfo, Host};
use craft_svg::tree::draw::tiny_skia;
use craft_theme::app_icons::{AppIcon, AppIconSetDef, Drawing, SmallSize};
use craft_theme::{AppIconSetId, AppId, ThemeDef, ThemeId, builtins};
use egui::{Color32, ColorImage};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

const APP: &str = "zz-icon-app";

/// A square filled with `fill`, as an SVG of view box side `side`.
fn square_svg(side: u32, fill: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}"><rect width="{side}" height="{side}" fill="{fill}"/></svg>"#)
}

fn leak(bytes: Vec<u8>) -> &'static [u8] {
    Box::leak(bytes.into_boxed_slice())
}

/// A `side` px square PNG of one colour.
fn png(side: u32, color: tiny_skia::Color) -> &'static [u8] {
    let mut pixmap = tiny_skia::Pixmap::new(side, side).unwrap_or_else(|| panic!("a {side} px pixmap"));
    pixmap.fill(color);
    leak(pixmap.encode_png().unwrap_or_else(|error| panic!("the PNG encodes: {error}")))
}

fn middle(image: &ColorImage) -> Color32 {
    let [w, h] = image.size;
    image.pixels[(h / 2) * w + w / 2]
}

/// A blue master, a green SVG 16 drawing, a red 2x PNG 32 drawing, a 24 drawing whose view box is not square and a
/// drawing for 48, which is no small size.
fn shipped() -> AppIconSource {
    let small: &'static [(u32, &'static [u8])] = Box::leak(Box::new([
        (16, leak(square_svg(16, "#00ff00").into_bytes())),
        (24, leak(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 12"><rect width="24" height="12"/></svg>"#.to_vec())),
        (32, png(64, tiny_skia::Color::from_rgba8(255, 0, 0, 255))),
        (48, leak(square_svg(48, "#000000").into_bytes())),
    ]));
    AppIconSource::new(leak(square_svg(64, "#0000ff").into_bytes())).small(small)
}

#[trial]
fn an_app_icon_picks_its_small_drawing_at_16_24_32_and_the_master_otherwise() {
    let art = AppIconArt::of_source(&shipped()).unwrap_or_else(|| panic!("the master passes its check"));
    assert_eq!(art.drawing_at(16.0), AppIconDrawing::Small(SmallSize::Px16));
    assert_eq!(art.drawing_at(15.8), AppIconDrawing::Small(SmallSize::Px16), "a side that rounds to 16");
    assert_eq!(art.drawing_at(32.0), AppIconDrawing::Small(SmallSize::Px32));
    assert!(!art.has_small(SmallSize::Px24), "a drawing whose view box is not square is left out");
    for side in [24.0, 20.0, 48.0, 128.0] {
        assert_eq!(art.drawing_at(side), AppIconDrawing::Master, "the master at {side}");
    }

    // Each drawing rasterises at the physical pixel size: SVG and PNG, the PNG scaled down from its 2x pixels.
    let drawn = |drawing, side| art.rasterise(drawing, side).unwrap_or_else(|| panic!("{drawing:?} draws at {side} px"));
    let small = drawn(AppIconDrawing::Small(SmallSize::Px16), 32);
    assert_eq!((small.size, middle(&small)), ([32, 32], Color32::from_rgb(0, 255, 0)), "the 16 drawing at 2x");
    let from_png = drawn(AppIconDrawing::Small(SmallSize::Px32), 32);
    assert_eq!((from_png.size, middle(&from_png)), ([32, 32], Color32::from_rgb(255, 0, 0)), "the PNG drawing at 1x");
    assert_eq!(middle(&drawn(AppIconDrawing::Master, 48)), Color32::from_rgb(0, 0, 255));

    let window = art.window_icon().unwrap_or_else(|| panic!("the window icon draws"));
    assert_eq!(&window.rgba[..4], &[0, 0, 255, 255], "the window icon is the master, unpremultiplied");
    assert!(art.window_icon().is_some_and(|again| Arc::ptr_eq(&again, &window)), "built once");

    // A master that fails its check gives no icon, so the app shows none (or its shipped one, for a set's entry).
    assert!(AppIconArt::of_source(&AppIconSource::new(b"not a drawing")).is_none());
    assert!(AppIconArt::of_source(&AppIconSource::new(png(2048, tiny_skia::Color::BLACK)).small(&[])).is_some(), "a PNG master");
}

/// A set holding `entries` (app id, master fill).
fn set(id: &str, entries: &[(&str, &str)]) -> Arc<AppIconSetDef> {
    let apps: BTreeMap<AppId, AppIcon> = entries
        .iter()
        .map(|(app, fill)| {
            let app = AppId::parse(app).unwrap_or_else(|error| panic!("{app}: {error}"));
            (app, AppIcon::new(Drawing::Svg(Arc::from(square_svg(64, fill)))))
        })
        .collect();
    Arc::new(AppIconSetDef { id: AppIconSetId::parse(id).unwrap_or_else(|error| panic!("{id}: {error}")), name: id.to_owned(), version: 1, apps })
}

/// Following a set builds no app's icon: each is built at its app's first lookup, so a theme switch checks no drawing.
/// A PNG master decodes once for every size it is drawn at, the window icon's included.
#[trial]
fn a_followed_set_builds_an_apps_icon_at_its_first_lookup_and_a_png_master_decodes_once() {
    let def = set("zz-lazy-icons", &[(APP, "#ff00ff"), ("zz-other-app", "#00ffff")]);
    let sets = AppIconSets::follow(&Arc::default(), [&def]);
    let Some(held) = sets.get(&def.id) else { panic!("the set is followed") };
    assert_eq!(icons_built(held), 0, "following builds no icon");
    assert!(held.get(APP).is_some());
    assert!(held.get(APP).is_some());
    assert_eq!(icons_built(held), 1, "a lookup builds only that app's icon, once");

    let source = AppIconSource::new(png(256, tiny_skia::Color::from_rgba8(255, 0, 0, 255))).small(&[]);
    let art = AppIconArt::of_source(&source).unwrap_or_else(|| panic!("a PNG master"));
    for side in [16, 32, 64, 128, 256] {
        let image = art.rasterise(AppIconDrawing::Master, side).unwrap_or_else(|| panic!("the master draws at {side} px"));
        assert_eq!(middle(&image), Color32::from_rgb(255, 0, 0));
    }
    assert!(art.window_icon().is_some());
    assert_eq!(master_decodes(&art), 1, "one decode for every size");
    assert!(art.rasterise(AppIconDrawing::Master, 512).is_some());
    assert_eq!(master_decodes(&art), 2, "a side past the held master decodes the file for that raster");
}

/// The first built-in theme as a library theme `id` naming the app-icon set `set`.
fn theme_naming(id: &str, set: &str) -> Arc<ThemeDef> {
    let mut theme = builtins()[0].clone();
    theme.id = ThemeId::parse(id).unwrap_or_else(|error| panic!("{id}: {error}"));
    theme.app_icons = AppIconSetId::parse(set).ok();
    Arc::new(theme)
}

#[trial]
fn a_theme_naming_an_app_icon_set_shows_its_entry_for_the_app() {
    let with_app = set("zz-with-app", &[(APP, "#ff00ff"), ("zz-other-app", "#00ffff")]);
    let without = set("zz-without-app", &[("zz-other-app", "#00ffff")]);
    let sets = AppIconSets::follow(&Arc::default(), [&with_app, &without]);
    let entry = sets.get(&with_app.id).and_then(|set| set.get(APP)).map(|art| art.key());
    let source = shipped();
    let shipped_key = AppIconArt::of_source(&source).map(|art| art.key());
    assert!(entry.is_some() && entry != shipped_key);

    let mut frames = Frames::new();
    frames.host(Arc::new(Host::builder(AppInfo { id: APP, name: "Icon app", version: "1.0" }).app_icon(source).build()));
    frames.root(RootEnv::default().library_theme(theme_naming("zz-icons-root", "zz-with-app")).app_icon_sets(Arc::clone(&sets)));
    let scope = ThemeScope::new().theme(theme_naming("zz-icons-scope", "zz-without-app"));
    // What each frame's root and scope show: the icon's key and the `Arc` itself.
    let seen = RefCell::new(None);
    let show = |ui: &mut egui::Ui| {
        let ctx = ui.ctx().clone();
        let scoped = Env::of_root(&ctx).derive_local(|scoped| scope.apply(&ctx, scoped));
        let root = Env::of(ui).view().app_icon();
        *seen.borrow_mut() = Some((root, scoped.view().app_icon(), scoped.view().app_icon_of("zz-other-app")));
    };
    frames.frame(Vec::new(), show);
    let Some((root, scoped, other)) = seen.borrow_mut().take() else { panic!("the frame ran") };
    assert_eq!(root.as_ref().map(|art| art.key()), entry, "the root's theme names a set with the app: its entry wins");
    assert_eq!(scoped.as_ref().map(|art| art.key()), shipped_key, "a scope whose set lacks the app shows the shipped icon");
    assert!(other.is_some(), "another app's entry in the scope's set");

    let resolves = root_token_resolves(&frames.ctx);
    frames.idle(3, show);
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "idle frames resolve no tokens");
    let Some((again, scoped_again, _)) = seen.borrow_mut().take() else { panic!("the frames ran") };
    let same = |a: &Option<Arc<AppIconArt>>, b: &Option<Arc<AppIconArt>>| matches!((a, b), (Some(a), Some(b)) if Arc::ptr_eq(a, b));
    assert!(same(&again, &root) && same(&scoped_again, &scoped), "idle frames build no icon");

    // The same sets rebuilt keep their `Arc`.
    assert!(Arc::ptr_eq(&AppIconSets::follow(&sets, [&with_app, &without]), &sets));
}

/// A theme editor's preview: a scope with its own app-icon sets (the library's with the draft of a set in place) shows
/// the draft's entry, while the root, which keeps the library sets, shows the library's; a non-square SVG is refused
/// by the check a theme editor runs on a picked file.
#[trial]
fn a_scope_with_its_own_app_icon_sets_shows_the_draft_while_the_root_keeps_the_library_set() {
    use crate::primitives::{AppIconSlot, check_app_icon_drawing};
    let library_def = set("zz-draft-set", &[(APP, "#ff00ff")]);
    let draft_def = set("zz-draft-set", &[(APP, "#00ff00")]);
    let library = AppIconSets::follow(&Arc::default(), [&library_def]);
    let draft = library.with_set(&draft_def);
    let key_in = |sets: &AppIconSets| sets.get(&library_def.id).and_then(|set| set.get(APP)).map(|art| art.key());
    assert_ne!(key_in(&library), key_in(&draft));

    let mut frames = Frames::new();
    frames.host(Arc::new(Host::builder(AppInfo { id: APP, name: "Icon app", version: "1.0" }).build()));
    let theme = theme_naming("zz-draft-theme", "zz-draft-set");
    frames.root(RootEnv::default().library_theme(Arc::clone(&theme)).app_icon_sets(Arc::clone(&library)));
    let scope = ThemeScope::new().theme(theme).app_icon_sets(Arc::clone(&draft));
    let seen = RefCell::new(None);
    let show = |ui: &mut egui::Ui| {
        let ctx = ui.ctx().clone();
        let scoped = Env::of_root(&ctx).derive_local(|scoped| scope.apply(&ctx, scoped));
        *seen.borrow_mut() = Some((Env::of(ui).view().app_icon().map(|art| art.key()), scoped.view().app_icon().map(|art| art.key())));
    };
    frames.frame(Vec::new(), show);
    let Some((root, scoped)) = seen.borrow_mut().take() else { panic!("the frame ran") };
    assert_eq!(root, key_in(&library), "the root shows the library set");
    assert_eq!(scoped, key_in(&draft), "the scope shows the draft");
    let resolves = root_token_resolves(&frames.ctx);
    frames.idle(3, show);
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "idle frames resolve no tokens");

    let wide = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 32"><rect width="64" height="32"/></svg>"#;
    let reason = check_app_icon_drawing(AppIconSlot::Master, wide.as_bytes()).expect_err("a wide view box is refused");
    assert!(reason.contains("not square"), "{reason}");
    assert!(check_app_icon_drawing(AppIconSlot::Master, square_svg(64, "#ff00ff").as_bytes()).is_ok());
}
