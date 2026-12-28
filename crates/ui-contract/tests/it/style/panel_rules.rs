//! `PanelRules`: the colors of the rules between the parts of a panel.

use craft_theme::{
    Appearance, Contrast, ControlSize, Mode, Rgba, Size, TextSize, Variant, contrast_ratio, format, over, relative_luminance, resolve,
};
use craft_ui::contract::{
    ContainerProps, Gap, HeaderRegion, InBar, InMenu, Mount, PanelRules, Props as _, SectionRhythm, ShellPane, ShowContainer as _,
};
use craft_ui::primitives::Rule;
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::style::{RULE_GLOW_REACH, RuleKind, StyleCx, SurfaceKind, UiTokens, bar_rule_look, panel_rule_look};
use craft_ui::testing::style::{themes_at, tokens, with_cx};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Context, Rect, Shape, Ui, pos2, vec2};
use std::sync::Arc;

const CHOICES: [PanelRules; 3] = [PanelRules::Neutral, PanelRules::Accent, PanelRules::AccentGlow];

/// In every built-in theme the lines stand out from the panel, the neutral one toward the text: lighter than a dark
/// panel and darker than a light one.
#[trial]
fn panel_rules_stand_out_from_the_panel_in_every_theme() {
    for (theme, tokens) in themes_at(Contrast::Standard) {
        let panel = tokens.color.surface.panel;
        for rules in CHOICES {
            let ratio = contrast_ratio(Rgba::from(panel_rule_look(&tokens, rules).line.color), panel);
            assert!(ratio >= 1.35, "{theme} {rules:?}: {ratio:.2}:1");
        }
        let glow = Rule::panel(&panel_rule_look(&tokens, PanelRules::AccentGlow), pos2(0.0, 10.5), pos2(200.0, 10.5), 3.0, 1.0);
        let [Shape::Mesh(mesh)] = &glow[..] else { panic!("{theme}: the glowing line is one mesh: {glow:?}") };
        let opaque = mesh.vertices.iter().map(|vertex| vertex.color).filter(egui::Color32::is_opaque);
        let strongest = opaque.map(|color| contrast_ratio(Rgba::from(color), panel)).fold(0.0, f64::max);
        assert!(strongest >= 1.35, "{theme}: the middle of the glowing line has {strongest:.2}:1");
        let line = Rgba::from(panel_rule_look(&tokens, PanelRules::Neutral).line.color);
        let dark = relative_luminance(panel) < relative_luminance(tokens.color.text.normal);
        assert_eq!(relative_luminance(line) > relative_luminance(panel), dark, "{theme}: the line goes toward the text");
    }
}

/// In every built-in theme the lines of a bar stand out from the surface the bar stands on, which can have another
/// color than the panel, and a glow is a plain line there. On a scrim, whose ground is not known, and with high contrast
/// they are the theme's.
#[trial]
fn bar_rules_stand_out_from_the_bars_own_surface_in_every_theme() {
    let surfaces = [SurfaceKind::Chrome, SurfaceKind::Floating, SurfaceKind::Background];
    for (theme, tokens) in themes_at(Contrast::Standard) {
        for surface in surfaces {
            let ground = tokens.color.get(surface.fill_token().expect("the surface has a fill"));
            for rules in CHOICES {
                let ratio = contrast_ratio(Rgba::from(bar_rule_look(&tokens, rules, surface).color), ground);
                assert!(ratio >= 1.35, "{theme} {rules:?} on {surface:?}: {ratio:.2}:1");
            }
            let glowing = bar_rule_look(&tokens, PanelRules::AccentGlow, surface);
            assert_eq!(glowing, bar_rule_look(&tokens, PanelRules::Accent, surface), "{theme} on {surface:?}");
        }
        let scrim = bar_rule_look(&tokens, PanelRules::Accent, SurfaceKind::Scrim);
        assert_eq!(scrim, panel_rule_look(&tokens, PanelRules::Theme).line, "{theme} on a scrim");
    }
    for (theme, tokens) in themes_at(Contrast::High) {
        let divider = panel_rule_look(&tokens, PanelRules::Theme).line;
        for rules in CHOICES {
            assert_eq!(bar_rule_look(&tokens, rules, SurfaceKind::Chrome), divider, "{theme} {rules:?} with high contrast");
        }
    }
}

/// Where a theme pins a panel and an accent whose mix is almost as light as the panel, the middle of the glowing line
/// still stands out from the panel.
#[trial]
fn the_middle_of_a_glowing_line_stands_out_where_the_mixed_color_does_not() {
    let theme = br##"{
        "schema": "craft-design-theme", "schema_version": 1,
        "id": "trial.pinned", "name": "Pinned",
        "seeds": {
            "neutral": "#535353", "accent": "#78ADF6",
            "status": { "good": "#85DC6A", "warn": "#E8B046", "bad": "#FF8080", "info": "#78ADF6" }
        },
        "dark": { "surface.panel": "#FF0000", "accent.indicator": "#00B9B9" }
    }"##;
    let theme = format::parse(theme).expect("the trial's theme parses").theme;
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    let tokens = UiTokens::new(Arc::new(resolve(&theme, appearance, None).tokens), Mode::Dark, Contrast::Standard, Size::Compact);
    let (panel, accent) = (tokens.color.surface.panel, tokens.color.accent.indicator);
    assert_eq!((panel, accent), (Rgba([255, 0, 0, 255]), Rgba([0, 185, 185, 255])), "the theme keeps its pins");
    let mixed = contrast_ratio(over(accent.with_alpha(204), panel), panel);
    assert!(mixed < 1.2, "80% of the accent over the panel has {mixed:.2}:1");
    let shapes = Rule::panel(&panel_rule_look(&tokens, PanelRules::AccentGlow), pos2(0.0, 10.5), pos2(200.0, 10.5), 0.0, 1.0);
    let [Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("one glowing mesh: {shapes:?}") };
    let middle: Vec<f64> =
        mesh.vertices.iter().filter(|vertex| vertex.pos.x == 100.0).map(|vertex| contrast_ratio(Rgba::from(vertex.color), panel)).collect();
    assert_eq!(middle.len(), 2, "the line's two edges at its middle");
    assert!(middle.iter().all(|ratio| *ratio >= 1.4), "the middle of the glowing line: {middle:?}");
}

/// A level rule's glow stays within the available room and its maximum reach.
#[trial]
fn a_glow_reaches_only_as_far_as_it_has_room() {
    let look = panel_rule_look(&tokens(Mode::Dark, Contrast::Standard), PanelRules::AccentGlow);
    let (from, to) = (pos2(0.0, 10.5), pos2(200.0, 10.5));
    let plain = Rule::shapes(&look.line, from, to, 1.0);
    let [Shape::LineSegment { points, stroke }] = plain.as_slice() else { panic!("one plain line: {plain:?}") };
    let half = stroke.width / 2.0;
    let line_top = points[0].y - half;
    let line_bottom = points[0].y + half;
    for (room, limit) in [(0.0, 0.0), (1.5, 1.5), (10.0, RULE_GLOW_REACH)] {
        let shapes = Rule::panel(&look, from, to, room, 1.0);
        let [Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("room {room}: one mesh, got {shapes:?}") };
        let bounds = mesh.calc_bounds();
        let (above, below) = (line_top - bounds.top(), bounds.bottom() - line_bottom);
        assert!(above <= limit && below <= limit, "room {room}: reaches {above} above and {below} below the line");
        assert_eq!(bounds.height() > stroke.width, room > 0.0, "room {room}: mesh height {}, line width {}", bounds.height(), stroke.width);
    }
}

/// Where a container with a rule above its header stands in the trial below.
#[derive(Clone, Copy, Debug)]
enum Stands {
    /// In the stack's flow, after the stack's gap.
    Flow,
    /// At a rect its caller gives.
    Rect,
    /// In a pane at a rect of the window.
    Pane,
    /// In the stack's flow, in a bar.
    Bar,
    /// In the stack's flow, in a menu.
    Menu,
}

/// The heights of the glowing lines, and the line's width, where a container that `stands` in a stack has a rule above
/// its header.
fn glowing_lines(stands: Stands) -> (Vec<f32>, f32) {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(SectionRhythm::Spaced);
    root.values.set(PanelRules::AccentGlow);
    root.values.set(InBar(matches!(stands, Stands::Bar)));
    root.values.set(InMenu(matches!(stands, Stands::Menu)));
    frames.root(root);
    let mut line_width = 0.0;
    let mut show = |ui: &mut Ui| {
        let env = Env::of(ui);
        line_width = StyleCx::of_env(ui.ctx(), &env).rule(RuleKind::Divider).width.points(ui.ctx().pixels_per_point());
        Slab::new(ContainerProps::new().body_gap(Gap::Section)).id_salt("stack").show(ui, |ui, _| {
            Slab::new(ContainerProps::new().header(HeaderRegion::new())).id_salt("first").show(ui, |_, _| ());
            let rect = Rect::from_min_size(pos2(40.0, 200.0), vec2(120.0, 80.0));
            let props = ContainerProps::new().header(HeaderRegion::new().rule_above(true));
            let props = if matches!(stands, Stands::Pane) { props.mount(Mount::Pane(ShellPane::new("side").at(rect))) } else { props };
            let second = Slab::new(props).id_salt("second");
            if matches!(stands, Stands::Rect) {
                second.show_at(ui, rect, |_, _| ());
            } else {
                second.show(ui, |_, _| ());
            }
        });
    };
    frames.idle(2, &mut show);
    let shapes = frames.frame_shapes(&mut show);
    let heights = shapes.iter().filter_map(|shape| match shape {
        Shape::Mesh(mesh) => Some(mesh.calc_bounds().height()),
        _ => None,
    });
    (heights.collect(), line_width)
}

/// The rule above a header glows only into a gap the container has: one at a given rect or in a pane does not take the
/// gap of the stack around it. In a bar and in a menu the rule is the theme's.
#[trial]
fn a_rule_above_a_header_glows_only_in_a_gap_of_its_own() {
    let (heights, line_width) = glowing_lines(Stands::Flow);
    let [height] = heights[..] else { panic!("one glowing rule in the flow: {heights:?}") };
    assert!(height > line_width, "the rule in the flow glows past its line: {height}");
    for stands in [Stands::Rect, Stands::Pane] {
        let (heights, line_width) = glowing_lines(stands);
        assert_eq!(heights, [line_width], "{stands:?}: only the line");
    }
    for stands in [Stands::Bar, Stands::Menu] {
        assert_eq!(glowing_lines(stands).0, [0.0; 0], "{stands:?}: the theme's line");
    }
}

/// The line is strongest in the middle, and its glow fades outward on both sides.
#[trial]
fn the_line_is_stronger_in_the_middle_and_the_glow_fades_outward() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let look = panel_rule_look(&tokens, PanelRules::AccentGlow);
    let (from, to) = (pos2(0.0, 10.5), pos2(200.0, 10.5));
    let shapes = Rule::panel(&look, from, to, RULE_GLOW_REACH, 1.0);
    let [Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("one glowing mesh: {shapes:?}") };
    let middle_x = (from.x + to.x) / 2.0;
    let line_strength = |x| {
        let vertex = mesh.vertices.iter().find(|v| v.pos.x == x && v.color.is_opaque());
        let Some(vertex) = vertex else { panic!("no opaque line vertex at x = {x}") };
        contrast_ratio(Rgba::from(vertex.color), tokens.color.surface.panel)
    };
    let middle = line_strength(middle_x);
    for x in [from.x, to.x] {
        let end = line_strength(x);
        assert!(middle > end, "middle contrast {middle:.2}, end contrast {end:.2} at x = {x}");
    }
    for side in [-1.0, 1.0] {
        let mut fade: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.pos.x == middle_x && !v.color.is_opaque() && (v.pos.y - from.y) * side > 0.0)
            .map(|v| ((v.pos.y - from.y).abs(), v.color.a()))
            .collect();
        fade.sort_by(|a, b| a.0.total_cmp(&b.0));
        fade.dedup();
        assert!(fade.len() >= 3, "side {side}: glow samples from the line outward: {fade:?}");
        assert!(fade.windows(2).all(|pair| pair[0].1 > pair[1].1), "side {side}: glow alpha should fall outward: {fade:?}");
        assert_eq!(fade.last().map(|&(_, alpha)| alpha), Some(0), "side {side}: outer glow samples: {fade:?}");
    }
}

/// Slanted and upright rules keep both endpoints and use the plain line.
#[trial]
fn a_slanted_or_upright_rule_keeps_its_endpoints_without_a_glow() {
    let look = panel_rule_look(&tokens(Mode::Dark, Contrast::Standard), PanelRules::AccentGlow);
    let stroke = look.line.width.pixels(1.0);
    let offset = if stroke % 2.0 == 1.0 { 0.5 } else { 0.0 };
    let from = pos2(10.0 + offset, 10.0 + offset);
    for to in [from + egui::vec2(20.0, 10.0), from + egui::vec2(0.0, 20.0)] {
        let shapes = Rule::panel(&look, from, to, RULE_GLOW_REACH, 1.0);
        assert_eq!(shapes, Rule::shapes(&look.line, from, to, 1.0), "plain line from {from:?} to {to:?}");
        let [Shape::LineSegment { points, .. }] = shapes.as_slice() else { panic!("one plain line: {shapes:?}") };
        assert_eq!(*points, [from, to], "endpoints of the plain line");
    }
}

/// The high contrast setting keeps the theme's own line, without a glow.
#[trial]
fn high_contrast_keeps_the_themes_line_under_every_panel_rule() {
    let ctx = Context::default();
    for (theme, tokens) in themes_at(Contrast::High) {
        let divider = with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| cx.rule(RuleKind::Divider));
        for rules in [PanelRules::Theme].into_iter().chain(CHOICES) {
            let look = panel_rule_look(&tokens, rules);
            assert_eq!(look.line, divider, "{theme} {rules:?}: the theme's divider color and width");
            assert_eq!(look.glow, None, "{theme} {rules:?}: glow in high contrast");
        }
    }
}
