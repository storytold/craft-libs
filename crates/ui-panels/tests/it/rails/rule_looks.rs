//! `Bar::rules` and `ToolRail::rules`: the look of the rules in a bar and a tool rail, and where it ends.

use super::{CUT, REDO, UNDO, tools};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Bind, ContainerProps, Mount, PanelRules, Scroll, ShellPane, Show as _, ShowContainer as _, Tracked};
use craft_ui::display::{Divider, Text};
use craft_ui::layout_components::Row;
use craft_ui::menu::Menu;
use craft_ui::popover::Popover;
use craft_ui::rails::{LastUsed, ToolRail, ToolSlot};
use craft_ui::runtime::env::{AppValues, Env, with_values};
use craft_ui::style::{SurfaceKind, bar_rule_look, panel_rule_look};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Color32, Rect, Shape, Ui, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The colors of the plain lines `show` paints, and how many meshes, which a glowing line is. `show` returns the color
/// expected of a line.
fn lines(mut show: impl FnMut(&mut Ui) -> Color32 + 'static) -> (Vec<Color32>, usize, Color32) {
    let expected = Rc::new(Cell::new(Color32::TRANSPARENT));
    let seen = expected.clone();
    let mut fixture = Fixture::new(move |ui| seen.set(show(ui)));
    fixture.settle();
    let (mut colors, mut meshes) = (Vec::new(), 0);
    for shape in fixture.frame_shapes() {
        match shape {
            Shape::LineSegment { stroke, .. } => colors.push(stroke.color),
            Shape::Mesh(_) => meshes += 1,
            _ => {}
        }
    }
    (colors, meshes, expected.get())
}

/// The color `rules` gives a line on `surface`.
fn look(ui: &Ui, rules: PanelRules, surface: SurfaceKind) -> Color32 {
    bar_rule_look(&Env::of(ui).tokens, rules, surface).color
}

/// The theme's divider color.
fn theme(ui: &Ui) -> Color32 {
    panel_rule_look(&Env::of(ui).tokens, PanelRules::Theme).line.color
}

/// Two members of a bar with an upright and a level divider between them.
fn members(ui: &mut Ui) {
    Text::new("Fill").show(ui);
    Divider::vertical().show(ui);
    Divider::horizontal().show(ui);
    Text::new("Stroke").show(ui);
}

/// A bar's upright and level dividers have the look the bar is given, on its own surface and without a glow, whatever
/// the look of the panel around it.
#[trial]
fn a_bars_dividers_have_the_look_the_bar_is_given() {
    for surface in [SurfaceKind::Chrome, SurfaceKind::Raised] {
        for (rules, plain) in [(PanelRules::Neutral, PanelRules::Neutral), (PanelRules::AccentGlow, PanelRules::Accent)] {
            let (colors, meshes, expected) = lines(move |ui| {
                with_values(
                    ui,
                    |values| {
                        values.set(PanelRules::AccentGlow);
                    },
                    |ui| Bar::new("Options", BarKind::Options).surface(surface).rules(rules).show(ui, |ui, _| members(ui)),
                );
                look(ui, plain, surface)
            });
            assert_eq!((colors, meshes), (vec![expected; 2], 0), "{rules:?} on {surface:?}");
        }
    }
}

/// A bar over a picture, a bar without a look of its own inside a bar that has one, and a menu shown in a bar keep the
/// theme's divider.
#[trial]
fn a_bars_look_ends_at_a_picture_a_bar_and_a_menu() {
    let bar = || Bar::new("Options", BarKind::Options).rules(PanelRules::Accent);
    let (colors, _, theme_color) = lines(move |ui| {
        bar().over_picture().show(ui, |ui, _| members(ui));
        theme(ui)
    });
    assert_eq!(colors, [theme_color; 2], "over a picture");
    let (colors, _, theme_color) = lines(move |ui| {
        bar().show(ui, |ui, _| {
            Bar::new("Inner", BarKind::Options).show(ui, |ui, _| members(ui));
        });
        theme(ui)
    });
    assert_eq!(colors, [theme_color; 2], "a bar in a bar");
    let (colors, _, theme_color) = lines(move |ui| {
        bar().show(ui, |ui, _| {
            Menu::inline("Options").show(ui, |ui, _| {
                Divider::horizontal().show(ui);
            });
        });
        theme(ui)
    });
    assert_eq!(colors, [theme_color], "a menu in a bar");
    let (colors, _, theme_color) = lines(move |ui| {
        bar().show(ui, |ui, _| {
            Menu::inline("Options").show(ui, |ui, _| {
                Row::new().scroll(Scroll::horizontal()).show(ui, |ui, _| {
                    Text::new("Fill").show(ui);
                    Divider::vertical().show(ui);
                    Text::new("Stroke").show(ui);
                });
            });
        });
        theme(ui)
    });
    assert_eq!(colors, [theme_color], "a scrolled row of a menu in a bar");
}

/// The rules of a bar that only has a frame stand out from the surface around the bar, which shows through it.
#[trial]
fn a_framed_bars_dividers_stand_on_the_surface_around_it() {
    let (colors, _, expected) = lines(|ui| {
        Bar::new("Outer", BarKind::Options).surface(SurfaceKind::Sunken).show(ui, |ui, _| {
            Bar::new("Inner", BarKind::Options).surface(SurfaceKind::Frame).rules(PanelRules::Neutral).show(ui, |ui, _| members(ui));
        });
        assert_ne!(look(ui, PanelRules::Neutral, SurfaceKind::Sunken), look(ui, PanelRules::Neutral, SurfaceKind::Frame));
        look(ui, PanelRules::Neutral, SurfaceKind::Sunken)
    });
    assert_eq!(colors, [expected; 2]);
}

/// A framed bar on a picture scrim uses the theme's divider. A bar with its own fill uses its own divider look.
#[trial]
fn a_framed_bar_on_a_picture_scrim_keeps_the_themes_divider() {
    for surface in [SurfaceKind::Frame, SurfaceKind::Raised] {
        let (colors, _, expected) = lines(move |ui| {
            Bar::new("Outer", BarKind::Options).over_picture().show(ui, |ui, _| {
                Bar::new("Inner", BarKind::Options).surface(surface).rules(PanelRules::Accent).show(ui, |ui, _| members(ui));
            });
            if surface == SurfaceKind::Frame { theme(ui) } else { look(ui, PanelRules::Accent, surface) }
        });
        assert_eq!(colors, [expected; 2], "{surface:?}");
    }
}

/// A pane at a fixed rect inside a tool rail keeps the theme's divider.
#[trial]
fn a_fixed_pane_in_a_rail_keeps_the_themes_divider() {
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO]))]);
    let last = Tracked::new(LastUsed::default());
    let (colors, _, theme_color) = lines(move |ui| {
        ToolRail::new("Tools", &slots, &UNDO, &last).rules(PanelRules::Accent).show_rail(ui, |ui, _| {
            let rect = Rect::from_min_size(ui.max_rect().min, vec2(120.0, 80.0));
            let props = ContainerProps::new().mount(Mount::Pane(ShellPane::new("stroke").at(rect))).fixed_extent();
            Slab::new(props).show(ui, |ui, _| {
                Text::new("Weight").show(ui);
                Divider::horizontal().show(ui);
                Text::new("Cap").show(ui);
            });
            Text::new("Fill").show(ui);
        });
        theme(ui)
    });
    assert_eq!(colors.iter().filter(|color| **color == theme_color).count(), 1, "{colors:?}");
}

/// A popover opened from a bar has the theme's divider.
#[trial]
fn a_popover_opened_from_a_bar_keeps_the_themes_divider() {
    let (colors, _, theme_color) = lines(|ui| {
        Bar::new("Options", BarKind::Options).rules(PanelRules::Accent).show(ui, |ui, _| {
            Text::new("Fill").show(ui);
            Popover::new("Stroke", Bind::given(true)).show(ui, |ui, _| {
                Text::new("Weight").show(ui);
                Divider::horizontal().show(ui);
                Text::new("Cap").show(ui);
            });
        });
        theme(ui)
    });
    assert_eq!(colors, [theme_color]);
}

/// The rule of a rail stands out from the surface the rail is given, and from the surface around a rail that only has a
/// frame. A rail on a picture scrim keeps the theme's divider.
#[trial]
fn a_rails_rule_stands_on_the_surface_the_rail_is_given() {
    let rail = |ui: &mut Ui, surface| {
        let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO]))]);
        let last = Tracked::new(LastUsed::default());
        ToolRail::new("Tools", &slots, &UNDO, &last).surface(surface).rules(PanelRules::Accent).show_rail(ui, |ui, _| {
            Text::new("Fill").show(ui);
        });
    };
    let ruled = |(colors, _, expected): (Vec<Color32>, usize, Color32)| colors.iter().filter(|color| **color == expected).count();
    let sunken = lines(move |ui| {
        rail(ui, SurfaceKind::Sunken);
        assert_ne!(look(ui, PanelRules::Accent, SurfaceKind::Sunken), look(ui, PanelRules::Accent, SurfaceKind::Chrome));
        look(ui, PanelRules::Accent, SurfaceKind::Sunken)
    });
    assert_eq!(ruled(sunken), 1, "the rail's own surface");
    let scrim = lines(move |ui| {
        rail(ui, SurfaceKind::Scrim);
        theme(ui)
    });
    assert_eq!(ruled(scrim), 1, "a scrim");
    let framed = lines(move |ui| {
        Bar::new("Outer", BarKind::Options).surface(SurfaceKind::Sunken).show(ui, |ui, _| rail(ui, SurfaceKind::Frame));
        look(ui, PanelRules::Accent, SurfaceKind::Sunken)
    });
    assert_eq!(ruled(framed), 1, "a frame on a sunken bar");
    let over_picture = lines(move |ui| {
        Bar::new("Outer", BarKind::Options).over_picture().show(ui, |ui, _| rail(ui, SurfaceKind::Frame));
        theme(ui)
    });
    assert_eq!(ruled(over_picture), 1, "a frame on a picture scrim");
}

/// The rule between a rail's tools and its footer has the look the rail is given, wherever the footer stands: in view
/// under the tools, scrolling with them, or as counted cells under them. Without a look it is the theme's, not the
/// look of the panel around the rail.
#[trial]
fn a_rails_rule_has_the_look_the_rail_is_given_wherever_its_footer_stands() {
    for (scrolls, cells) in [(false, 0), (true, 0), (true, 2)] {
        let mut theme_meshes = None;
        for rules in [PanelRules::Theme, PanelRules::Neutral, PanelRules::AccentGlow] {
            let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO])), ToolSlot::new(1, tools(&[REDO, CUT]))]);
            let last = Tracked::new(LastUsed::default());
            let (colors, meshes, [ruled, theme_color]) = {
                let theme_color = Rc::new(Cell::new(Color32::TRANSPARENT));
                let seen = theme_color.clone();
                let (colors, meshes, ruled) = lines(move |ui| {
                    let mut rail = ToolRail::new("Tools", &slots, &UNDO, &last).rules(rules).footer_cells(cells);
                    if scrolls {
                        rail = rail.footer_scrolls();
                    }
                    let in_panel = |values: &mut AppValues| {
                        values.set(PanelRules::AccentGlow);
                    };
                    with_values(ui, in_panel, |ui| {
                        rail.show_rail(ui, |ui, _| {
                            Text::new("Fill").show(ui);
                        })
                    });
                    seen.set(theme(ui));
                    look(ui, rules, SurfaceKind::Chrome)
                });
                (colors, meshes, [ruled, theme_color.get()])
            };
            assert_eq!(colors.iter().filter(|color| **color == ruled).count(), 1, "{rules:?}, scrolls {scrolls}, {cells} cells: {colors:?}");
            assert_eq!(ruled == theme_color, rules == PanelRules::Theme, "{rules:?} has a color of its own");
            // The buttons paint meshes of their own, as many with every look.
            assert_eq!(meshes, *theme_meshes.get_or_insert(meshes), "{rules:?}: no glow");
        }
    }
}
