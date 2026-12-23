//! `EguiStyle::Theme`: an app's own egui code draws in the theme's colors and mode, whatever mode the OS is in.

use craft_host::target::Os;
use craft_theme::{Contrast, Mode, ModeChoice, Rgba, ThemeDef, ThemeId, contrast_ratio, extreme_ink, format, over, text_contrast_min};
use craft_ui::runtime::egui::style::EguiStyle;
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::{FrameInput, set_input};
use craft_ui::testing::style::report_os_theme;
use craft_ui::testing::windows::set_os;
use craft_ui::testing::{Fixture, Frames, trial};
use egui::{Color32, Context, Event, RawInput, Shape, SystemTheme, Theme, ThemePreference, ViewportCommand, Visuals};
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

/// A theme with the color pins `pins`, one mode's entry of a theme file.
fn theme_with(pins: &str) -> Arc<ThemeDef> {
    let theme = format!(
        r##"{{
            "schema": "craft-design-theme", "schema_version": 1,
            "id": "trial.pinned", "name": "Pinned",
            "seeds": {{
                "neutral": "#535353", "accent": "#78ADF6",
                "status": {{ "good": "#85DC6A", "warn": "#E8B046", "bad": "#FF8080", "info": "#78ADF6" }}
            }},
            {pins}
        }}"##
    );
    Arc::new(format::parse(theme.as_bytes()).expect("the trial's theme parses").theme)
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

/// In a theme whose text is egui's own strong white or black, a label is quieter than strong text and louder than weak
/// text, and still reads.
#[trial]
fn strong_text_stands_out_where_the_themes_text_is_white_or_black() {
    for (id, mode) in [("craft.adwaita", Mode::Dark), ("craft.classic", Mode::Light)] {
        let (mut fixture, seen) = app(EguiStyle::Theme, mode);
        fixture.theme_id(theme_id(id)).settle();
        let visuals = seen.borrow().clone();
        let on_panel = |ink: Color32| contrast_ratio(ink.into(), visuals.panel_fill.into());
        let [weak, label, strong] = [visuals.weak_text_color(), visuals.text_color(), visuals.strong_text_color()];
        assert!(contrast_ratio(label.into(), strong.into()) > 1.1, "{id}: strong {strong:?} stands out from a label {label:?}");
        assert!(on_panel(weak) < on_panel(label) && on_panel(label) < on_panel(strong), "{id}: {weak:?}, {label:?}, {strong:?} rise in that order");
        assert!(on_panel(label) >= text_contrast_min(Contrast::Standard), "{id}: a label {label:?} reads on the panel");
    }
}

/// Where a theme pins a text color below the text minimum, egui draws it moved to the minimum on the panel and the
/// window. Weak text stays quieter than a label, and an error stays red.
#[trial]
fn text_a_theme_pins_too_faint_reaches_the_text_minimum() {
    for id in ["craft.solarized-dark", "craft.pro"] {
        let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
        fixture.theme_id(theme_id(id)).settle();
        let visuals = seen.borrow().clone();
        for (what, ink) in inks(&visuals) {
            for (surface, fill) in [("panel", visuals.panel_fill), ("window", visuals.window_fill)] {
                let ratio = contrast_ratio(ink.into(), fill.into());
                assert!(ratio >= text_contrast_min(Contrast::Standard), "{id}: {what} text {ink:?} is {ratio:.2}:1 on the {surface} {fill:?}");
            }
        }
        let (weak, label) = (visuals.weak_text_color(), visuals.text_color());
        let on_panel = |ink: Color32| contrast_ratio(ink.into(), visuals.panel_fill.into());
        assert!(on_panel(label) > 1.05 * on_panel(weak), "{id}: weak text {weak:?} is quieter than a label {label:?}");
        let error = visuals.error_fg_color;
        assert!(error.r() > error.g() && error.r() > error.b(), "{id}: an error {error:?} is red");
    }
}

/// The text and the hint of an egui text edit, which are a resting widget's and weak text, read on the theme's well also
/// where the theme's text reads on the panel alone.
#[trial]
fn egui_text_edits_read_on_the_themes_well() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Light);
    let pins = r##""light": { "text.normal": "#595959", "text.muted": "#707070",
        "surface.panel": "#FFFFFF", "surface.raised": "#FFFFFF", "surface.sunken": "#B0B0B0" }"##;
    fixture.root(RootEnv::new().library_theme(theme_with(pins)).mode(ModeChoice::Light)).root_value(EguiStyle::Theme).settle();
    let visuals = seen.borrow().clone();
    for (what, ink) in [("text", visuals.widgets.inactive.text_color()), ("a hint", visuals.weak_text_color())] {
        let ratio = contrast_ratio(ink.into(), visuals.extreme_bg_color.into());
        assert!(ratio >= text_contrast_min(Contrast::Standard), "{what} {ink:?} is {ratio:.2}:1 on the well {:?}", visuals.extreme_bg_color);
    }
    let (weak, label) = (visuals.weak_text_color(), visuals.text_color());
    let on_panel = |ink: Color32| contrast_ratio(ink.into(), visuals.panel_fill.into());
    assert!(on_panel(weak) < on_panel(label), "weak text {weak:?} moved for the well stays quieter than a label {label:?}");
}

/// In a theme whose well is as light as its panel is dark, no ink reads on both: weak text and the text of widgets keep
/// reading on the panel and the plates.
#[trial]
fn a_well_no_ink_reads_on_leaves_text_reading_on_the_panel() {
    let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
    let pins = r##""dark": { "text.normal": "#EEEEEE", "text.muted": "#C8C8C8",
        "surface.panel": "#2B2B2B", "surface.raised": "#353535", "surface.sunken": "#FFFFFF" }"##;
    fixture.root(RootEnv::new().library_theme(theme_with(pins)).mode(ModeChoice::Dark)).root_value(EguiStyle::Theme).settle();
    let visuals = seen.borrow().clone();
    for (what, ink) in inks(&visuals) {
        let ratio = contrast_ratio(ink.into(), visuals.panel_fill.into());
        assert!(ratio >= text_contrast_min(Contrast::Standard), "{what} text {ink:?} is {ratio:.2}:1 on the panel");
    }
}

/// The text of a widget at rest, hovered and open reaches the text minimum on egui's plates for that state, and on the
/// panel and the window, in themes whose own text misses it on a plate: one in standard and one in high contrast.
#[trial]
fn egui_widget_text_reaches_the_text_minimum_on_the_widgets_plates() {
    for (id, contrast) in [("craft.solarized-dark", Contrast::Standard), ("craft.gruvbox", Contrast::High)] {
        let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
        fixture.theme_id(theme_id(id)).theme(Mode::Dark, contrast).settle();
        let visuals = seen.borrow().clone();
        let widgets = &visuals.widgets;
        for (state, widget) in [("inactive", &widgets.inactive), ("hovered", &widgets.hovered), ("open", &widgets.open)] {
            let ink = widget.text_color();
            for (what, fill) in
                [("button", widget.weak_bg_fill), ("plate", widget.bg_fill), ("panel", visuals.panel_fill), ("window", visuals.window_fill)]
            {
                let ratio = contrast_ratio(Rgba::from(ink), Rgba::from(fill));
                assert!(ratio >= text_contrast_min(contrast), "{id} {contrast:?}: {state} text {ink:?} is {ratio:.2}:1 on the {what} {fill:?}");
            }
        }
    }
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

/// Under a theme with translucent text, the text of labels and widgets is measured as it shows on what it is drawn on:
/// text that is too faint there turns opaque and reads, and text that reads stays the theme's color, alpha included.
#[trial]
fn egui_text_counts_the_alpha_of_the_themes_text() {
    for (text, alpha, stays) in [("#FFFFFF40", 0x40, false), ("#FFFFFFE0", 0xE0, true)] {
        let themes = Color32::from_white_alpha(alpha);
        let pins = format!(r##""dark": {{ "text.normal": "{text}", "surface.panel": "#000000", "surface.raised": "#000000" }}"##);
        let (mut fixture, seen) = app(EguiStyle::Theme, Mode::Dark);
        fixture.root(RootEnv::new().library_theme(theme_with(&pins)).mode(ModeChoice::Dark)).root_value(EguiStyle::Theme).settle();
        let visuals = seen.borrow().clone();
        let widget = &visuals.widgets.inactive;
        for (what, ink, fill) in [
            ("label", visuals.text_color(), visuals.panel_fill),
            ("widget", widget.text_color(), widget.weak_bg_fill),
            ("widget", widget.text_color(), widget.bg_fill),
        ] {
            assert_eq!(ink == themes, stays, "whether {what} text {ink:?} stays the theme's {text}");
            assert_eq!(ink.a() < u8::MAX, stays, "whether {what} text {ink:?} is translucent under {text}");
            let ratio = contrast_ratio(over(ink.into(), fill.into()), fill.into());
            assert!(ratio >= text_contrast_min(Contrast::Standard), "{what} text {text} shows at {ratio:.2}:1 on {fill:?}");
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

/// A root under `mode` whose egui style follows the theme.
fn themed_root(mode: ModeChoice) -> RootEnv {
    let mut root = RootEnv::new().mode(mode);
    root.values.set(EguiStyle::Theme);
    root
}

/// One frame of `root` whose integration reports `os` as the OS's mode: whether the app's egui code drew in dark, and the
/// themes the frame gave the native window.
fn os_frame(ctx: &Context, root: &RootEnv, os: Option<Theme>) -> (bool, Vec<SystemTheme>) {
    set_input(ctx, FrameInput::new(root.clone()));
    let input = RawInput { system_theme: os, events: os.map(Event::SystemTheme).into_iter().collect(), ..RawInput::default() };
    let mut dark = false;
    let mut output = ctx.run_ui(input, |ui| dark = ui.visuals().dark_mode);
    output.textures_delta.clear();
    let commands = output.viewport_output.values().flat_map(|viewport| &viewport.commands);
    let sent = commands.filter_map(|command| if let ViewportCommand::SetTheme(theme) = command { Some(*theme) } else { None }).collect();
    (dark, sent)
}

/// A context whose shell runs on `os`.
fn context_on(os: Os) -> Context {
    let ctx = Frames::new().ctx;
    set_os(&ctx, os);
    ctx
}

/// Under a `System` mode choice egui follows each OS mode change that a macOS or Windows window reports, and the window
/// is given no theme of its own: with one, a macOS window would no longer report the OS's mode.
#[trial]
fn a_system_choice_follows_the_os_and_gives_the_window_no_theme() {
    for system in [Os::Mac, Os::Windows] {
        let ctx = context_on(system);
        let root = themed_root(ModeChoice::System);
        let mut sent = Vec::new();
        for os in [Theme::Light, Theme::Dark, Theme::Light] {
            let (dark, themes) = os_frame(&ctx, &root, Some(os));
            assert_eq!(dark, os == Theme::Dark, "{system:?}: the app's egui code draws in the OS's mode, {os:?}");
            assert_eq!(ctx.theme(), os, "{system:?}: egui shows the OS's mode");
            sent.extend(themes);
        }
        assert_eq!(sent, [SystemTheme::SystemDefault], "{system:?}: the window follows the OS");
    }
}

/// Under a `System` mode choice egui shows the mode the theme does, not the OS's, where the theme has only the other one,
/// and the window still follows the OS.
#[trial]
fn a_system_choice_shows_the_one_mode_a_theme_has() {
    let ctx = context_on(Os::Mac);
    let root = themed_root(ModeChoice::System).theme(theme_id("craft.solarized-dark"));
    let (dark, sent) = os_frame(&ctx, &root, Some(Theme::Light));
    assert!(dark && ctx.theme() == Theme::Dark, "a dark theme shows egui's dark style under a light OS");
    assert_eq!(sent, [SystemTheme::SystemDefault]);
}

/// On Linux, where the window reports no mode, a `System` choice shows light until the desktop's settings report the OS's
/// mode, then that one, and gives the window the mode it shows: X11 shows a window without a theme in dark.
#[trial]
fn a_system_choice_gives_a_linux_window_the_resolved_mode() {
    let ctx = context_on(Os::Linux);
    let root = themed_root(ModeChoice::System);
    assert_eq!(os_frame(&ctx, &root, None), (false, vec![SystemTheme::Light]), "no source at all shows light");
    for (os_dark, theme) in [(true, SystemTheme::Dark), (false, SystemTheme::Light)] {
        report_os_theme(&ctx, os_dark);
        assert_eq!(os_frame(&ctx, &root, None), (os_dark, vec![theme]), "the desktop's settings decide the mode");
    }
}

/// A fixed mode choice gives the window that mode, and a change to `System` takes it away again and shows the mode the
/// window reports in the same pass.
#[trial]
fn a_change_from_a_fixed_mode_to_system_releases_the_window() {
    let ctx = context_on(Os::Mac);
    let os = Some(Theme::Light);
    assert_eq!(os_frame(&ctx, &themed_root(ModeChoice::Dark), os), (true, vec![SystemTheme::Dark]));
    assert_eq!(os_frame(&ctx, &themed_root(ModeChoice::System), os), (false, vec![SystemTheme::SystemDefault]));
}
