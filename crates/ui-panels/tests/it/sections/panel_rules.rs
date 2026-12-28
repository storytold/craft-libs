//! `PanelRules`: the look of the rules between the parts of a panel, where it applies and what room it takes.

use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Bind, Gap, InBar, PanelRules, SectionRhythm, Show as _, ShowContainer as _};
use craft_ui::display::{Divider, Text};
use craft_ui::layout_components::Stack;
use craft_ui::menu::Menu;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Env, RootEnv, with_values};
use craft_ui::sections::Section;
use craft_ui::style::{RULE_GLOW_REACH, RuleKind, StyleCx, panel_rule_look};
use craft_ui::testing::{Fixture, Frames, trial};
use egui::{Color32, Rect, Shape, Stroke, Ui, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Shows a row, a divider, a row and a section in a spaced stack under `rules`. The rects of the three texts and the
/// shapes of the last frame.
fn panel(rules: PanelRules) -> ([Rect; 3], Vec<Shape>) {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(SectionRhythm::Spaced);
    frames.root(root);
    let mut texts = [Rect::NOTHING; 3];
    let mut show = |ui: &mut Ui| {
        with_values(
            ui,
            |values| {
                values.set(rules);
            },
            |ui| {
                Stack::new().show(ui, |ui, _| {
                    texts[0] = Text::new("Fill").show(ui).rect;
                    Divider::horizontal().show(ui);
                    texts[1] = Text::new("Opacity").show(ui).rect;
                    Section::fixed("Stroke").show(ui, |ui, _| texts[2] = Text::new("Width").show(ui).rect);
                });
            },
        );
    };
    frames.idle(2, &mut show);
    let shapes = frames.frame_shapes(&mut show);
    (texts, shapes)
}

/// Every look lays the panel out alike. The glow of the divider and of the section's rule stands above and below the
/// line, at most its reach far, and clear of the rows around it.
#[trial]
fn a_glow_takes_no_room_and_stays_clear_of_the_rows() {
    let (plain, _) = panel(PanelRules::Theme);
    for rules in [PanelRules::Neutral, PanelRules::Accent] {
        assert_eq!(panel(rules).0, plain, "{rules:?} moves no row");
    }
    let (texts, shapes) = panel(PanelRules::AccentGlow);
    assert_eq!(texts, plain, "the glow moves no row");
    let glows: Vec<Rect> = shapes.iter().filter(|shape| matches!(shape, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    assert_eq!(glows.len(), 2, "the divider and the section's rule glow: {glows:?}");
    for (glow, (above, below)) in glows.iter().zip([(texts[0], texts[1]), (texts[1], texts[2])]) {
        assert!(glow.height() > 2.0 && glow.height() <= 2.0 * RULE_GLOW_REACH + 2.0, "the glow reaches past its line: {glow:?}");
        assert!(glow.top() >= above.bottom() && glow.bottom() <= below.top(), "{glow:?} stands between {above:?} and {below:?}");
    }
}

/// A section in a stack whose gap is already a section's keeps the whole glow above its rule: the glow paints in the
/// stack's gap, outside the section's own rect.
#[trial]
fn a_glow_in_the_gap_before_a_section_is_not_cut() {
    let mut fixture = Fixture::new(|ui| {
        with_values(
            ui,
            |values| {
                values.set(PanelRules::AccentGlow);
                values.set(SectionRhythm::Spaced);
            },
            |ui| {
                Stack::new().gap(Gap::Section).show(ui, |ui, _| {
                    Text::new("Fill").show(ui);
                    Section::fixed("Stroke").show(ui, |ui, _| {
                        Text::new("Width").show(ui);
                    });
                });
            },
        );
    });
    fixture.settle();
    let glows: Vec<(Rect, Rect)> = fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter(|(_, shape)| matches!(shape, Shape::Mesh(_)))
        .map(|(clip, shape)| (clip, shape.visual_bounding_rect()))
        .collect();
    let [(clip, glow)] = glows[..] else { panic!("the section's rule glows: {glows:?}") };
    assert!(glow.height() > 2.0 * RULE_GLOW_REACH && clip.contains_rect(glow), "{glow:?} shows whole under {clip:?}");
}

/// A tight section under AccentGlow paints its rule without a glow beside it.
#[trial]
fn a_tight_section_has_no_glow_beside_its_rule() {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(SectionRhythm::Tight);
    root.values.set(PanelRules::AccentGlow);
    frames.root(root);
    let mut line_width = 0.0;
    let mut show = |ui: &mut Ui| {
        let env = Env::of(ui);
        line_width = StyleCx::of_env(ui.ctx(), &env).rule(RuleKind::Divider).width.points(ui.ctx().pixels_per_point());
        Stack::new().show(ui, |ui, _| {
            Text::new("Fill").show(ui);
            Section::fixed("Stroke").show(ui, |ui, _| {
                Text::new("Width").show(ui);
            });
        });
    };
    frames.idle(2, &mut show);
    let shapes = frames.frame_shapes(&mut show);
    let meshes: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(mesh.calc_bounds()),
            _ => None,
        })
        .collect();
    let [rule] = meshes.as_slice() else { panic!("one mesh for the section's rule, got {meshes:?}") };
    assert_eq!(rule.height(), line_width, "the section's rule bounds: {rule:?}");
}

/// A separator in an inline menu under AccentGlow keeps the theme's divider.
#[trial]
fn an_inline_menu_keeps_the_themes_divider() {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(PanelRules::AccentGlow);
    frames.root(root);
    let mut expected = Stroke::NONE;
    let mut show = |ui: &mut Ui| {
        Menu::inline("Options").show(ui, |ui, _| {
            let env = Env::of(ui);
            let look = StyleCx::of_env(ui.ctx(), &env).rule(RuleKind::Divider);
            expected = Stroke::new(look.width.points(ui.ctx().pixels_per_point()), look.color);
            Divider::horizontal().show(ui);
        });
    };
    frames.idle(2, &mut show);
    let shapes = frames.frame_shapes(&mut show);
    let strokes: Vec<_> = shapes
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { stroke, .. } => Some(stroke),
            _ => None,
        })
        .collect();
    assert_eq!(strokes, [expected], "the inline menu's separator uses the theme's divider");
}

/// The rule above a section's header keeps the theme's divider in an inline menu and in a bar's scope under AccentGlow.
#[trial]
fn a_section_in_a_menu_or_a_bar_keeps_the_themes_rule() {
    for in_menu in [true, false] {
        let mut frames = Frames::new();
        let mut root = RootEnv::default();
        root.values.set(PanelRules::AccentGlow);
        frames.root(root);
        let mut expected = Stroke::NONE;
        let mut show = |ui: &mut Ui| {
            let env = Env::of(ui);
            let look = StyleCx::of_env(ui.ctx(), &env).rule(RuleKind::Divider);
            expected = Stroke::new(look.width.points(ui.ctx().pixels_per_point()), look.color);
            let content = |ui: &mut Ui| {
                Stack::new().show(ui, |ui, _| {
                    Text::new("Fill").show(ui);
                    Section::fixed("Stroke").show(ui, |ui, _| {
                        Text::new("Width").show(ui);
                    });
                });
            };
            if in_menu {
                Menu::inline("Options").show(ui, |ui, _| content(ui));
            } else {
                with_values(
                    ui,
                    |values| {
                        values.set(InBar(true));
                    },
                    content,
                );
            }
        };
        frames.idle(2, &mut show);
        let shapes = frames.frame_shapes(&mut show);
        let strokes: Vec<_> = shapes
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { stroke, .. } => Some(stroke),
                _ => None,
            })
            .collect();
        assert_eq!(strokes, [expected], "in a menu {in_menu}: the section's rule is the theme's divider");
    }
}

/// A divider and a section that a stack's body places at rects against the text above them have no glow: the stack left
/// no gap before them.
#[trial]
fn a_rule_at_a_given_rect_has_no_glow() {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(SectionRhythm::Spaced);
    root.values.set(PanelRules::AccentGlow);
    frames.root(root);
    let mut line_width = 0.0;
    let mut show = |ui: &mut Ui| {
        let env = Env::of(ui);
        line_width = StyleCx::of_env(ui.ctx(), &env).rule(RuleKind::Divider).width.points(ui.ctx().pixels_per_point());
        Stack::new().gap(Gap::Section).show(ui, |ui, _| {
            let above = Text::new("Fill").show(ui).rect;
            Divider::horizontal().show_at(ui, Rect::from_min_size(above.left_bottom(), vec2(120.0, line_width)));
            let above = Text::new("Opacity").show(ui).rect;
            Section::fixed("Stroke").show_at(ui, Rect::from_min_size(above.left_bottom(), vec2(120.0, 80.0)), |ui, _| {
                Text::new("Width").show(ui);
            });
        });
    };
    frames.idle(2, &mut show);
    let shapes = frames.frame_shapes(&mut show);
    let heights: Vec<f32> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(mesh.calc_bounds().height()),
            _ => None,
        })
        .collect();
    assert_eq!(heights, [line_width; 2], "the divider's line and the section's rule");
}

/// Whether `shapes` hold a line of `color`.
fn has_line(shapes: &[Shape], color: Color32) -> bool {
    shapes.iter().any(|shape| matches!(shape, Shape::LineSegment { stroke, .. } if stroke.color == color))
}

/// A divider in a bar keeps the theme's line, and an upright one in the panel has the accent's line under a glow.
#[trial]
fn a_bar_in_the_panel_keeps_the_themes_divider() {
    let shown = |in_bar: bool| {
        let mut frames = Frames::new();
        let (mut theme, mut accent) = (Color32::TRANSPARENT, Color32::TRANSPARENT);
        let mut show = |ui: &mut Ui| {
            let tokens = Env::of(ui).tokens.clone();
            theme = panel_rule_look(&tokens, PanelRules::Theme).line.color;
            accent = panel_rule_look(&tokens, PanelRules::Accent).line.color;
            let row = |ui: &mut Ui| {
                Text::new("Fill").show(ui);
                Divider::vertical().show(ui);
                Text::new("Stroke").show(ui);
            };
            with_values(
                ui,
                |values| {
                    values.set(PanelRules::AccentGlow);
                },
                |ui| {
                    if in_bar {
                        Bar::new("Options", BarKind::Options).show(ui, |ui, _| row(ui));
                    } else {
                        ui.horizontal(row);
                    }
                },
            );
        };
        frames.idle(2, &mut show);
        let shapes = frames.frame_shapes(&mut show);
        (has_line(&shapes, theme), has_line(&shapes, accent))
    };
    assert_eq!(shown(true), (true, false), "a bar's divider has the theme's color");
    assert_eq!(shown(false), (false, true), "a panel's upright divider has the accent's color");
}

/// A popover opened from a panel starts with the theme's rules.
#[trial]
fn a_layer_opened_from_the_panel_starts_with_the_themes_rules() {
    let seen = Rc::new(Cell::new((PanelRules::Theme, PanelRules::AccentGlow)));
    let inside = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        with_values(
            ui,
            |values| {
                values.set(PanelRules::AccentGlow);
            },
            |ui| {
                let panel = Env::of(ui).get::<PanelRules>();
                Popover::new("Options", Bind::given(true)).show(ui, |ui, _| {
                    inside.set((panel, Env::of(ui).get::<PanelRules>()));
                    Text::new("Width").show(ui);
                });
            },
        );
    });
    fixture.settle();
    assert_eq!(seen.get(), (PanelRules::AccentGlow, PanelRules::Theme), "the panel's look, then the popover's");
}
