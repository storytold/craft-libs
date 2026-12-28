//! `PanelRules`: the colors of the rules between the parts of a panel.

use craft_theme::{Contrast, ControlSize, Mode, Rgba, Variant, contrast_ratio, relative_luminance};
use craft_ui::contract::PanelRules;
use craft_ui::primitives::Rule;
use craft_ui::style::{RULE_GLOW_REACH, RuleKind, panel_rule_look};
use craft_ui::testing::style::{themes_at, tokens, with_cx};
use craft_ui::testing::trial;
use egui::{Context, Shape, pos2};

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
