//! The primary role: a theme that sets `surface.primary` recolours primary buttons only. A theme that rings the default
//! button (Classic) draws its bevel inside the ring.

use craft_behavior::IconId;
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{ColorToken, Contrast, Mode, Rgba, ThemeDef, ThemeId, Variant, builtins};
use craft_ui::buttons::{ActiveLook, Button, DefaultRing, TextToggleLook, ToggleButton};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::display::{Badge, Progress};
use craft_ui::runtime::env::{RootEnv, with_env};
use craft_ui::testing::{Fixture, trial};
use egui::emath::GuiRounding as _;
use egui::{Color32, Rect, Shape, Ui};
use std::sync::Arc;

/// A primary fill no built-in accent comes near.
const GREEN: Rgba = Rgba::rgb(0x1e, 0x7a, 0x3c);

fn builtin(id: &str) -> ThemeDef {
    builtins().iter().find(|theme| theme.id.to_string() == id).unwrap_or_else(|| panic!("{id} is a built-in")).clone()
}

/// Graphite, with `surface.primary` set in light mode when `primary` is given.
fn graphite(primary: Option<Rgba>) -> Arc<ThemeDef> {
    let mut theme = builtin("craft.graphite");
    theme.id = ThemeId::parse("test.primary-role").expect("a theme id");
    if let Some(fill) = primary {
        theme.pins.light.colors.insert(ColorToken::SurfacePrimary, fill);
    }
    Arc::new(theme)
}

fn fills(shapes: &[Shape], out: &mut Vec<Color32>) {
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => fills(shapes, out),
            Shape::Rect(rect) if rect.fill.a() > 0 => out.push(rect.fill),
            _ => {}
        }
    }
}

/// A named control that draws on its own.
type Case = (&'static str, fn(&mut Ui));

/// The fills `show` paints under `theme` in light mode.
fn painted(theme: Arc<ThemeDef>, show: fn(&mut Ui)) -> Vec<Color32> {
    let mut fixture = Fixture::new(show);
    fixture.root(RootEnv::new().library_theme(theme)).theme(Mode::Light, Contrast::Standard);
    fixture.settle();
    let mut out = Vec::new();
    fills(&fixture.frame_shapes(), &mut out);
    out
}

#[trial]
fn a_theme_that_sets_the_primary_fill_recolours_primary_buttons_only() {
    let green = Color32::from_rgb(0x1e, 0x7a, 0x3c);
    let button: fn(&mut Ui) = |ui| {
        let _ = Button::new("Save").variant(Variant::PRIMARY).show(ui);
    };
    assert!(painted(graphite(Some(GREEN)), button).contains(&green), "the primary button takes the theme's fill");
    assert!(!painted(graphite(None), button).contains(&green), "and only because the theme sets it");
    let others: [Case; 3] = [
        ("a solid accent badge", |ui| {
            let _ = Badge::new("New").variant(Variant::look(Emphasis::Solid, Tone::Accent)).show(ui);
        }),
        ("a progress bar", |ui| {
            let _ = Progress::new(0.6).show(ui);
        }),
        ("a toggle that shows on in the solid look", |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(ActiveLook::Solid);
                    overrides.values.set(TextToggleLook::new(ActiveLook::Solid));
                },
                |ui| {
                    let _ = ToggleButton::new("Bold", Bind::given(true)).icon(IconId::new("text_bold")).show(ui);
                },
            );
        }),
    ];
    for (what, show) in others {
        let (set, unset) = (painted(graphite(Some(GREEN)), show), painted(graphite(None), show));
        assert!(!unset.is_empty(), "{what} paints a fill");
        assert_eq!(set, unset, "{what} keeps the accent fill");
    }
}

#[trial]
fn classic_frames_its_default_button_around_the_bevel() {
    let mut fixture = Fixture::new(|ui| {
        let _ = Button::new("OK").variant(Variant::PRIMARY).default_ring(DefaultRing::Always).show(ui);
    });
    fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::Standard).pixels_per_point(1.0);
    fixture.settle();
    let (mut rings, mut bevel) = (Vec::new(), Vec::new());
    fn walk(shapes: &[Shape], rings: &mut Vec<(Rect, f32)>, bevel: &mut Vec<egui::Pos2>) {
        for shape in shapes {
            match shape {
                Shape::Vec(shapes) => walk(shapes, rings, bevel),
                Shape::Rect(rect) if rect.stroke.color == Color32::BLACK && rect.stroke.width > 0.0 => rings.push((rect.rect, rect.stroke.width)),
                Shape::Mesh(mesh) => bevel.extend(mesh.vertices.iter().map(|v| v.pos)),
                _ => {}
            }
        }
    }
    walk(&fixture.frame_shapes(), &mut rings, &mut bevel);
    let [(ring, width)] = rings[..] else { panic!("one black ring: {rings:?}") };
    assert!(!bevel.is_empty(), "the button keeps its bevel");
    // The ring is snapped to whole pixels where it is drawn, as the bevel is where it is built.
    let inside = ring.round_to_pixels(1.0).shrink(width - 0.01);
    assert!(bevel.iter().all(|&p| inside.contains(p)), "the bevel lies inside the ring {ring:?}: {bevel:?}");
}
