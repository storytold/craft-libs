//! `EguiStyle::Theme`: an app's own egui code draws in the theme's colors and mode, whatever mode the OS is in.

use craft_theme::{Contrast, Mode, ModeChoice, Rgba, ThemeId, builtins, contrast_ratio, extreme_ink, format, over, text_contrast_min};
use craft_ui::runtime::egui::style::EguiStyle;
use craft_ui::runtime::env::RootEnv;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape, Theme, ThemePreference, Visuals};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// A built-in theme with both modes, where egui's own label or weak text misses the text minimum on the panel.
const MEDIUM: &str = "craft.vectorcraft-modern-medium";

/// The visuals the app's egui code had in the latest pass.
type Seen = Rc<RefCell<Visuals>>;

/// An app that draws one egui label and records the visuals it drew with, with `style` at its root.
fn app(style: EguiStyle, mode: Mode) -> (Fixture, Seen) {
    let seen: Seen = Rc::default();
    let latest = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        *latest.borrow_mut() = ui.visuals().clone();
        ui.label("Plain");
    });
    fixture.root_value(style).theme(mode, Contrast::Standard);
    (fixture, seen)
}

fn theme_id(id: &str) -> ThemeId {
    ThemeId::parse(id).expect("a valid theme id")
}

/// The text colors egui draws in, by what they are for.
fn inks(visuals: &Visuals) -> [(&'static str, Color32); 9] {
    [
        ("label", visuals.text_color()),
        ("weak", visuals.weak_text_color()),
        ("strong", visuals.strong_text_color()),
        ("link", visuals.hyperlink_color),
        ("warning", visuals.warn_fg_color),
        ("error", visuals.error_fg_color),
        ("widget", visuals.widgets.inactive.text_color()),
        ("hovered widget", visuals.widgets.hovered.text_color()),
        ("open widget", visuals.widgets.open.text_color()),
    ]
}

/// The outline colors egui draws in.
fn outlines(visuals: &Visuals) -> [Color32; 4] {
    let widgets = &visuals.widgets;
    [visuals.window_stroke.color, widgets.noninteractive.bg_stroke.color, widgets.hovered.bg_stroke.color, widgets.open.bg_stroke.color]
}

/// From the first pass on, text an app draws with egui reaches the text minimum on the theme's panel in both modes, and
/// strong and weak text stay apart from a plain label.
#[trial]
fn egui_text_reaches_the_text_minimum_on_the_themes_panel() {
    for mode in [Mode::Light, Mode::Dark] {
        let (mut fixture, seen) = app(EguiStyle::Theme, mode);
        fixture.theme_id(theme_id(MEDIUM)).frame(Vec::new());
        let visuals = seen.borrow().clone();
        let minimum = text_contrast_min(Contrast::Standard);
        for (what, ink) in inks(&visuals) {
            let ratio = contrast_ratio(Rgba::from(ink), Rgba::from(visuals.panel_fill));
            assert!(ratio >= minimum, "{mode:?}: {what} text {ink:?} is {ratio:.2}:1 on the panel {:?}", visuals.panel_fill);
        }
        assert_ne!(visuals.weak_text_color(), visuals.text_color(), "{mode:?}: weak text is quieter than a label");
        assert_ne!(visuals.strong_text_color(), visuals.text_color(), "{mode:?}: strong text stands out from a label");
    }
}

/// The text of a widget at rest, hovered and open reaches the text minimum on egui's plates for that state, and on the
/// panel and the window, in every built-in theme, mode and contrast. A theme's own text can miss it on a plate.
#[trial]
fn egui_widget_text_reaches_the_text_minimum_on_the_widgets_plates() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
    let mut misses = Vec::new();
    for theme in builtins() {
        for (mode, contrast) in [Mode::Light, Mode::Dark].into_iter().flat_map(|mode| [(mode, Contrast::Standard), (mode, Contrast::High)]) {
            fixture.theme_id(theme.id.clone()).theme(mode, contrast).settle();
            let visuals = seen.borrow().clone();
            let widgets = &visuals.widgets;
            for (state, widget) in [("inactive", &widgets.inactive), ("hovered", &widgets.hovered), ("open", &widgets.open)] {
                let ink = widget.text_color();
                for (what, fill) in
                    [("button", widget.weak_bg_fill), ("plate", widget.bg_fill), ("panel", visuals.panel_fill), ("window", visuals.window_fill)]
                {
                    let ratio = contrast_ratio(Rgba::from(ink), Rgba::from(fill));
                    if ratio < text_contrast_min(contrast) {
                        misses.push(format!("{} {mode:?} {contrast:?}: {state} text {ink:?} is {ratio:.2}:1 on the {what} {fill:?}", theme.id));
                    }
                }
            }
        }
    }
    assert!(misses.is_empty(), "widget text is short of the text minimum:\n{}", misses.join("\n"));
}

/// Widget text that already reaches the minimum on egui's plates is the theme's own text color.
#[trial]
fn egui_widget_text_that_reads_on_its_plates_stays_the_themes() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Light);
    fixture.theme_id(theme_id(MEDIUM)).settle();
    let visuals = seen.borrow().clone();
    let widgets = &visuals.widgets;
    for (state, widget) in [("inactive", &widgets.inactive), ("hovered", &widgets.hovered), ("open", &widgets.open)] {
        assert_eq!(widget.text_color(), visuals.text_color(), "{state} text is the label's color");
    }
}

/// Plates an app gave egui's widgets before the theme reached egui decide their text: a transparent plate shows the panel,
/// and on plates no single color reads on, the text is black or white, whichever has the better worst contrast.
#[trial]
fn egui_widget_text_follows_the_plates_an_app_set() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Light);
    fixture.ctx().style_mut_of(Theme::Light, |style| {
        let widgets = &mut style.visuals.widgets;
        (widgets.inactive.weak_bg_fill, widgets.inactive.bg_fill) = (Color32::TRANSPARENT, Color32::TRANSPARENT);
        (widgets.hovered.weak_bg_fill, widgets.hovered.bg_fill) = (Color32::WHITE, Color32::from_gray(60));
    });
    fixture.theme_id(theme_id(MEDIUM)).settle();
    let visuals = seen.borrow().clone();
    let widgets = &visuals.widgets;
    assert_eq!(widgets.inactive.text_color(), visuals.text_color(), "a transparent plate shows the panel, where the label's color reads");
    let fills = [visuals.panel_fill, visuals.window_fill, widgets.hovered.weak_bg_fill, widgets.hovered.bg_fill];
    let best = extreme_ink(fills.map(Rgba::from));
    assert_eq!(Rgba::from(widgets.hovered.text_color()), best, "no color reads on both a white and a dark plate");
}

/// Widget text reaches the text minimum on a translucent plate over the panel and over the lighter window.
#[trial]
fn egui_widget_text_reads_on_a_translucent_plate_over_the_window() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
    let plate = Color32::from_white_alpha(40);
    fixture.ctx().style_mut_of(Theme::Dark, |style| {
        let inactive = &mut style.visuals.widgets.inactive;
        (inactive.weak_bg_fill, inactive.bg_fill) = (plate, plate);
    });
    fixture.theme_id(theme_id("craft.solarized-dark")).settle();
    let visuals = seen.borrow().clone();
    let ink = visuals.widgets.inactive.text_color();
    for (what, surface) in [("panel", visuals.panel_fill), ("window", visuals.window_fill)] {
        let shown = over(plate.into(), surface.into());
        let ratio = contrast_ratio(ink.into(), shown);
        assert!(ratio >= text_contrast_min(Contrast::Standard), "text {ink:?} is {ratio:.2}:1 on the plate over the {what}, {shown:?}");
    }
}

/// Under a theme with translucent text, widget text is measured as it shows on its plate: text that is too faint there
/// turns opaque and reads, and text that reads stays translucent. A label keeps the theme's text either way.
#[trial]
fn egui_widget_text_counts_the_alpha_of_the_themes_text() {
    for (text, stays) in [("#FFFFFF40", false), ("#FFFFFFE0", true)] {
        let theme = format!(
            r##"{{
                "schema": "craft-design-theme", "schema_version": 1,
                "id": "trial.translucent-text", "name": "Translucent text",
                "seeds": {{
                    "neutral": "#535353", "accent": "#78ADF6",
                    "status": {{ "good": "#85DC6A", "warn": "#E8B046", "bad": "#FF8080", "info": "#78ADF6" }}
                }},
                "dark": {{ "text.normal": "{text}", "surface.panel": "#000000", "surface.raised": "#000000" }}
            }}"##
        );
        let def = Arc::new(format::parse(theme.as_bytes()).expect("the trial's theme parses").theme);
        let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
        fixture.root(RootEnv::new().library_theme(def).mode(ModeChoice::Dark)).root_value(EguiStyle::Theme).settle();
        let visuals = seen.borrow().clone();
        let widget = &visuals.widgets.inactive;
        assert!(visuals.text_color().a() < u8::MAX, "a label keeps the theme's translucent text {text}");
        assert_eq!(widget.text_color() == visuals.text_color(), stays, "whether widget text is the theme's {text}");
        for plate in [widget.weak_bg_fill, widget.bg_fill].map(Rgba::from) {
            let ratio = contrast_ratio(over(widget.text_color().into(), plate), plate);
            assert!(ratio >= text_contrast_min(Contrast::Standard), "{text} text shows at {ratio:.2}:1 on {plate:?}");
        }
    }
}

/// A change to another theme of the same mode changes the colors an egui label and egui's outlines are painted in.
#[trial]
fn another_theme_of_the_same_mode_changes_eguis_text_and_outlines() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
    let mut painted = |id: &str| {
        fixture.theme_id(theme_id(id)).settle();
        let label = fixture
            .frame_shapes()
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == "Plain" => Some(text.fallback_color),
                _ => None,
            })
            .expect("the label is painted");
        (label, outlines(&seen.borrow()))
    };
    let (medium_label, medium_outlines) = painted(MEDIUM);
    let (label, outlines) = painted("craft.gruvbox");
    assert_ne!(label, medium_label, "the label takes the new theme's text color");
    for (medium, new) in medium_outlines.into_iter().zip(outlines) {
        assert_ne!(new, medium, "an outline takes the new theme's line color");
    }
}

/// An app that keeps its own egui style keeps egui's text and outline colors under any theme.
#[trial]
fn without_the_opt_in_egui_keeps_its_own_text_and_outlines() {
    let (mut fixture, seen) = app(EguiStyle::App, Mode::Dark);
    fixture.theme_id(theme_id(MEDIUM)).settle();
    let visuals = seen.borrow().clone();
    assert_eq!(inks(&visuals), inks(&Visuals::dark()));
    assert_eq!(outlines(&visuals), outlines(&Visuals::dark()));
}

/// Colors an app sets on egui's style after the theme reached it stay until the theme changes again.
#[trial]
fn an_apps_own_ink_stays_until_the_theme_changes() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
    fixture.theme_id(theme_id(MEDIUM)).settle();
    let own = Color32::from_rgb(3, 140, 7);
    fixture.ctx().style_mut_of(Theme::Dark, |style| style.visuals.hyperlink_color = own);
    fixture.idle(2);
    assert_eq!(seen.borrow().hyperlink_color, own, "the same theme leaves the app's color");
    fixture.theme_id(theme_id("craft.gruvbox")).settle();
    assert_ne!(seen.borrow().hyperlink_color, own, "another theme writes its own");
}

/// Makes `os` the mode egui falls back to under `ThemePreference::System`, as an OS mode change does.
fn os_mode(fixture: &Fixture, os: Theme) {
    fixture.ctx().options_mut(|options| options.fallback_theme = os);
}

/// The app starts in the mode the OS is in and the OS then changes its mode: egui keeps the theme's mode.
#[trial]
fn an_os_mode_change_leaves_egui_in_the_themes_mode() {
    for (mode, own, other) in [(Mode::Dark, Theme::Dark, Theme::Light), (Mode::Light, Theme::Light, Theme::Dark)] {
        let (mut fixture, seen) = app(EguiStyle::Theme, mode);
        os_mode(&fixture, own);
        fixture.settle();
        let before = seen.borrow().clone();
        os_mode(&fixture, other);
        fixture.settle();
        assert_eq!(fixture.ctx().theme(), own, "egui shows the theme's {mode:?} style");
        assert_eq!(*seen.borrow(), before, "the app's egui code draws as it did before the OS changed its mode");
    }
}

/// A theme preference set to `System` under an unchanged theme goes back to the theme's mode in the next pass, and that
/// pass already draws in it.
#[trial]
fn a_preference_reset_to_the_system_returns_to_the_themes_mode() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Light);
    fixture.settle();
    let before = seen.borrow().clone();
    os_mode(&fixture, Theme::Dark);
    fixture.ctx().set_theme(ThemePreference::System);
    fixture.frame(Vec::new());
    assert_eq!(fixture.ctx().options(|options| options.theme_preference), ThemePreference::Light);
    assert_eq!(*seen.borrow(), before, "the pass that finds the reset draws in the theme's style");
}
