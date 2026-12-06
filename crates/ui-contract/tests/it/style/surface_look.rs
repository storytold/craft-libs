//! What a surface look shows in each state: its kind, its edges and its fill.

use craft_theme::{Contrast, ControlSize, Edge, Mode, Rgba, States, Variant};
use craft_ui::style::{Flags, State, StateMix, StateSet, Stateful, StyleColor, SurfaceEdge, SurfaceKind, SurfaceLook};
use craft_ui::testing::style::{tokens, tokens_named, with_cx};
use craft_ui::testing::trial;
use egui::Color32;

#[trial]
fn a_toggle_look_sinks_while_on_or_pressed_and_a_mixed_one_stays_raised() {
    let look = SurfaceLook::new(Stateful::new(StyleColor(Color32::GRAY)))
        .kind(SurfaceKind::Raised)
        .kind_down(SurfaceKind::Pressed)
        .kind_on(SurfaceKind::Pressed);
    let at = |state: State, flags: Flags| look.kind_in(&StateSet::new(state, flags, StateMix::REST));
    assert_eq!(at(State::Rest, Flags::empty()), Some(SurfaceKind::Raised));
    assert_eq!(at(State::Pressed, Flags::empty()), Some(SurfaceKind::Pressed), "a press sinks it");
    assert_eq!(at(State::Hover, Flags::CHECKED), Some(SurfaceKind::Pressed), "on sinks it");
    assert_eq!(at(State::Rest, Flags::CHECKED | Flags::MIXED), Some(SurfaceKind::Raised), "mixed shows the off look");
    let segment = SurfaceLook::new(Stateful::new(StyleColor(Color32::GRAY))).kind_on(SurfaceKind::Raised);
    let at = |state: State, flags: Flags| segment.kind_in(&StateSet::new(state, flags, StateMix::REST));
    assert_eq!(at(State::Pressed, Flags::empty()), None, "a pressed off segment draws no surface");
    assert_eq!(at(State::Rest, Flags::SELECTED), Some(SurfaceKind::Raised), "the selected segment rises");
}

#[trial]
fn a_focused_invalid_field_keeps_its_focus_edge_with_the_failure_line_inside() {
    let ctx = egui::Context::default();
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let look = cx.field();
        let (edge, inner) = (look.border.as_ref().expect("a field draws an edge"), look.inner.as_ref().expect("a field has an inner line"));
        let at = |flags: Flags| StateSet::new(State::Rest, flags, StateMix::REST);
        let (focused, invalid, both) = (at(Flags::FOCUSED), at(Flags::INVALID), at(Flags::FOCUSED | Flags::INVALID));
        assert_eq!(both.resolve(edge), focused.resolve(edge), "focus keeps its edge while the value is invalid");
        assert_eq!(both.resolve(inner), invalid.resolve(edge), "the failure colour shows inside the focus edge");
        assert_eq!(invalid.resolve(inner).egui().a(), 0, "an unfocused invalid field shows the failure colour on its edge alone");
    });
}

#[trial]
fn a_dropdown_box_fills_under_the_pointer_and_while_open() {
    let ctx = egui::Context::default();
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let look = cx.dropdown();
        let at = |state: State, flags: Flags| StateSet::new(state, flags, StateMix::REST).resolve(&look.fill);
        let rest = at(State::Rest, Flags::empty());
        let hover = StateSet::new(State::Hover, Flags::empty(), StateMix::new(1.0, 0.0, 0.0)).resolve(&look.fill);
        // An open popup counts as pressed (`StateSet::state`).
        let open = StateSet::new(State::Pressed, Flags::OPEN, StateMix::new(0.0, 1.0, 0.0)).resolve(&look.fill);
        assert_ne!(hover, rest, "the box lights under the pointer");
        assert_eq!(open, hover, "an open box keeps the hover fill");
    });
}

#[trial]
fn a_quiet_field_takes_the_background_fill_and_a_lighter_edge_at_rest_and_keeps_the_focus_edge() {
    let ctx = egui::Context::default();
    let tokens = tokens(Mode::Light, Contrast::Standard);
    with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let (plain, quiet) = (cx.field(), cx.quiet_field());
        let (plain_edge, quiet_edge) = (plain.border.as_ref().expect("a field draws an edge"), quiet.border.as_ref().expect("so does a quiet one"));
        let at = |state: State, flags: Flags| StateSet::new(state, flags, StateMix::REST);
        let rest = at(State::Rest, Flags::empty());
        let hover = StateSet::new(State::Hover, Flags::empty(), StateMix::new(1.0, 0.0, 0.0));
        assert_ne!(rest.resolve(&quiet.fill), rest.resolve(&plain.fill), "at rest the field takes the bar's fill, not the field fill");
        assert_eq!(rest.resolve(&quiet.fill), cx.color(cx.tokens.color.surface.background), "the bar's fill is surface.background");
        assert_eq!(hover.resolve(&quiet.fill), rest.resolve(&plain.fill), "under the pointer it takes the field fill");
        assert_eq!(at(State::Rest, Flags::FOCUSED).resolve(&quiet.fill), rest.resolve(&plain.fill), "so does a focused one");
        assert_ne!(rest.resolve(quiet_edge), rest.resolve(plain_edge), "the rest edge is quieter than the control edge");
        let focused = at(State::Rest, Flags::FOCUSED);
        assert_eq!(focused.resolve(quiet_edge), focused.resolve(plain_edge), "the focus edge is the field's own");
    });
}

/// A quiet field keeps the field's own edge where the quieter one would not show at rest: at high contrast, and in a
/// theme whose `line.border` is the window background (Artcraft dark), where the field would have no edge at all.
#[trial]
fn a_quiet_field_keeps_its_own_edge_where_the_quiet_one_would_not_show() {
    let ctx = egui::Context::default();
    for (mode, contrast) in [(Mode::Light, Contrast::High), (Mode::Dark, Contrast::High), (Mode::Dark, Contrast::Standard)] {
        let tokens = tokens(mode, contrast);
        with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
            let (plain, quiet) = (cx.field(), cx.quiet_field());
            let rest = StateSet::new(State::Rest, Flags::empty(), StateMix::REST);
            let edge = rest.resolve(quiet.border.as_ref().expect("a quiet field draws an edge"));
            assert_ne!(edge, rest.resolve(&quiet.fill), "{mode:?} {contrast:?}: the edge differs from the fill at rest");
            assert_eq!(edge, rest.resolve(plain.border.as_ref().expect("so does a field")), "{mode:?} {contrast:?}: the field's own edge");
        });
    }
}

#[trial]
fn icon_ink_on_reaches_non_text_contrast_minimum_under_standard_and_high_contrast() {
    let ctx = egui::Context::default();
    let white_paper = craft_ui::style::DataColor::new(Color32::WHITE);
    let dark_paper = craft_ui::style::DataColor::new(Color32::from_rgb(0x18, 0x18, 0x1b));

    // Standard contrast: at least 3.0:1
    let standard_tokens = tokens(Mode::Light, Contrast::Standard);
    with_cx(&ctx, &standard_tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let ink_white = cx.icon_ink_on(white_paper);
        let ratio_white = craft_theme::contrast_ratio(craft_theme::Rgba::from(ink_white.egui()), craft_theme::Rgba::from(white_paper.0));
        assert!(ratio_white >= 3.0, "standard contrast icon ink on white paper reaches 3:1: {ratio_white}");

        let ink_dark = cx.icon_ink_on(dark_paper);
        let ratio_dark = craft_theme::contrast_ratio(craft_theme::Rgba::from(ink_dark.egui()), craft_theme::Rgba::from(dark_paper.0));
        assert!(ratio_dark >= 3.0, "standard contrast icon ink on dark paper reaches 3:1: {ratio_dark}");
    });

    // High contrast: at least 4.5:1
    let high_tokens = tokens(Mode::Light, Contrast::High);
    with_cx(&ctx, &high_tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let ink_white = cx.icon_ink_on(white_paper);
        let ratio_white = craft_theme::contrast_ratio(craft_theme::Rgba::from(ink_white.egui()), craft_theme::Rgba::from(white_paper.0));
        assert!(ratio_white >= 4.5, "high contrast icon ink on white paper reaches 4.5:1: {ratio_white}");

        let ink_dark = cx.icon_ink_on(dark_paper);
        let ratio_dark = craft_theme::contrast_ratio(craft_theme::Rgba::from(ink_dark.egui()), craft_theme::Rgba::from(dark_paper.0));
        assert!(ratio_dark >= 4.5, "high contrast icon ink on dark paper reaches 4.5:1: {ratio_dark}");
    });
}

/// A small tool palette keeps its square corners and a shorter shadow than a floating window.
#[trial]
fn a_tool_palette_keeps_square_corners_and_a_close_shadow() {
    let ctx = egui::Context::default();
    let tokens = tokens(Mode::Light, Contrast::Standard);
    with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let palette = cx.surface(SurfaceKind::ToolPalette);
        let window = cx.surface(SurfaceKind::Floating);
        assert_eq!(palette.radius, egui::CornerRadius::ZERO);
        assert_ne!(window.radius, palette.radius);
        assert!(matches!((palette.shadow, window.shadow), (Some(p), Some(w)) if p.blur < w.blur && p.offset[1] < w.offset[1]));
        assert_eq!(palette.fill, window.fill);
    });
}

/// The surfaces a window draws: popups, dialogs, floating windows, tool palettes and frames.
const WINDOW_KINDS: [SurfaceKind; 5] = [SurfaceKind::Popup, SurfaceKind::Dialog, SurfaceKind::Floating, SurfaceKind::ToolPalette, SurfaceKind::Frame];

/// Under a bevel theme (Classic) every window surface draws the theme's bevel: popups, dialogs, floating windows and
/// tool palettes lit as a raised control, a frame as a sunken area. Under a flat theme (Graphite) each keeps the line a
/// raised control has.
#[trial]
fn window_surfaces_bevel_under_a_bevel_theme_and_keep_their_line_under_a_flat_one() {
    let ctx = egui::Context::default();
    let classic = tokens_named("classic", Mode::Light, Contrast::Standard);
    let Edge::Bevel { width: theme_width, .. } = classic.shape.edge else { panic!("Classic bevels") };
    with_cx(&ctx, &classic, Variant::SECONDARY, ControlSize::Md, |cx| {
        let bevel = |kind: SurfaceKind| match cx.surface(kind).edge {
            SurfaceEdge::Bevel { top_left, bottom_right, width, .. } => (top_left, bottom_right, width),
            other => panic!("{kind:?} bevels under Classic: {other:?}"),
        };
        let (raised, sunken) = (bevel(SurfaceKind::Raised), bevel(SurfaceKind::Sunken));
        assert_eq!(raised.2, theme_width, "a bevel is the theme's width");
        for kind in WINDOW_KINDS {
            let want = if kind == SurfaceKind::Frame { sunken } else { raised };
            assert_eq!(bevel(kind), want, "{kind:?} is lit as a {} control", if kind == SurfaceKind::Frame { "sunken" } else { "raised" });
        }
    });
    let graphite = tokens_named("graphite", Mode::Light, Contrast::Standard);
    assert_eq!(graphite.shape.edge, Edge::Flat, "Graphite is flat");
    with_cx(&ctx, &graphite, Variant::SECONDARY, ControlSize::Md, |cx| {
        let line = cx.surface(SurfaceKind::Raised).edge;
        assert!(
            matches!(line, SurfaceEdge::Border(stroke) if stroke.color == cx.color(cx.tokens.color.line.border).egui()),
            "a raised control's line: {line:?}"
        );
        for kind in WINDOW_KINDS {
            assert_eq!(cx.surface(kind).edge, line, "{kind:?} keeps the line under a flat theme");
        }
    });
}

/// A component's edge over a surface kind keeps the component's line on a flat theme, and on a bevelled one is clear at
/// rest and while on, so the kind's bevel shows; a flag look draws over the bevel too.
#[trial]
fn a_kind_edge_keeps_the_line_on_a_flat_theme_and_gives_way_to_a_bevel() {
    let ctx = egui::Context::default();
    let rest = StateSet::new(State::Rest, Flags::empty(), StateMix::REST);
    let on = StateSet::new(State::Rest, Flags::CHECKED, StateMix::new(0.0, 0.0, 1.0));
    for (name, flat) in [("graphite", true), ("classic", false)] {
        let tokens = tokens_named(name, Mode::Light, Contrast::Standard);
        with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
            let colors = &cx.tokens.color;
            let (line, lit, accent, clear) =
                (cx.color(colors.line.control_edge), cx.color(colors.text.normal), cx.color(colors.state.selected), cx.color(Rgba::TRANSPARENT));
            let edge = cx.kind_edge(SurfaceKind::Raised, Stateful::new(line).on(States::new(lit, lit, lit, lit))).when(Flags::FOCUSED, accent);
            let focused = StateSet::new(State::Rest, Flags::FOCUSED, StateMix::REST);
            assert_eq!(rest.resolve(&edge), if flat { line } else { clear }, "{name}: the edge at rest");
            assert_eq!(on.resolve(&edge), if flat { lit } else { clear }, "{name}: the edge while on");
            assert_eq!(focused.resolve(&edge), accent, "{name}: a flag look draws in any edge style");
        });
    }
}
