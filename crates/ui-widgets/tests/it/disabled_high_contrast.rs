//! A disabled control at high contrast differs from an enabled one by its shape, not by a small step of color alone: a
//! broken outline, a hollow knob or triangle, a link without its underline. Its label stays readable.

use craft_behavior::{ColumnKey, Mixed, keyed};
use craft_i18n::DateFormat;
use craft_theme::variant::Tone;
use craft_theme::{Contrast, Mode, Rgba, Srgba, ThemeId, Variant, contrast_ratio, non_text_contrast_min, over};
use craft_ui::buttons::{ActiveLook, Arrangement, Button, IconButton, Link, SplitButton, SplitMenuEnablement, ToggleButton};
use craft_ui::choice::{Checkbox, Rating, Segmented, Swatch, SwatchShape, Switch, SwitchLook};
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowCollection as _};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow, ToggleCell, ToggleFace, ToggleState, TrailingFace, TrailingPart};
use craft_ui::menu::{MenuFieldRow, MenuIcon, MenuIconRow, MenuItem};
use craft_ui::notices::{Notice, NoticeAction};
use craft_ui::pickers::{Anchor9, Calendar, CalendarView, DatePrecision, PickedDate, ReferencePoint, ReferencePointLook};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::style::SurfaceKind;
use craft_ui::tabs::{PanelTabLook, Tab, TabKind, TabStrip};
use craft_ui::testing::{Fixture, Registry, trial};
use craft_ui::text::TextField;
use craft_ui::value_drag::{AngleDial, DialLook, PointPicker, Slider};
use egui::epaint::ColorMode;
use egui::{Color32, Rect, Shape, Ui};

/// The least contrast of body text (WCAG 1.4.3).
const READS: f64 = 4.5;

fn flat(shapes: Vec<Shape>) -> Vec<Shape> {
    shapes
        .into_iter()
        .flat_map(|shape| match shape {
            Shape::Vec(inner) => flat(inner),
            shape => vec![shape],
        })
        .collect()
}

/// The dashes among `shapes` that lie in `within`: the bounds and color of each. An icon's open strokes are inside the
/// control, so only a line at the edge of `within` counts.
fn dashes(shapes: &[Shape], within: Rect) -> Vec<(Rect, Color32)> {
    let edge = within.shrink(4.0);
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if !path.closed && path.fill == Color32::TRANSPARENT => {
                let bounds = Rect::from_points(&path.points);
                let ColorMode::Solid(color) = path.stroke.color else { return None };
                (within.expand(0.5).contains_rect(bounds) && !edge.contains(bounds.center())).then_some((bounds, color))
            }
            _ => None,
        })
        .collect()
}

/// A settled frame of `show`, and the bounds of the control named `name` in it.
fn frame(mode: Mode, contrast: Contrast, name: &str, show: impl FnMut(&mut Ui) + 'static) -> (Fixture, Vec<Shape>, Rect) {
    let mut fixture = Fixture::new(show);
    fixture.theme(mode, contrast).settle();
    let rect = fixture.by_label(name).unwrap_or_else(|| panic!("a control named {name}")).rect;
    let shapes = flat(fixture.frame_shapes());
    (fixture, shapes, rect)
}

/// The story named `name` in the dark high contrast theme, settled.
fn story(name: &str) -> Fixture {
    let registry = Registry::of(&[crate::register, craft_ui::testing::register]);
    let _ = registry.install_story_sets();
    let entry = registry.stories().iter().find(|entry| entry.story.name == name).unwrap_or_else(|| panic!("a story named {name}"));
    let mut fixture = Fixture::story(&entry.story);
    fixture.theme(Mode::Dark, Contrast::High).settle();
    fixture
}

/// Whether the control named `name` has a broken outline in the latest frame.
fn outlined(fixture: &mut Fixture, name: &str) -> bool {
    let rect = fixture.by_label(name).unwrap_or_else(|| panic!("a control named {name}")).rect;
    let shapes = flat(fixture.frame_shapes());
    !dashes(&shapes, rect).is_empty()
}

/// The color of the last text `label` in paint order.
fn text_color(shapes: &[Shape], label: &str) -> Color32 {
    shapes
        .iter()
        .rev()
        .find_map(|shape| match shape {
            Shape::Text(text) if text.galley.job.text == label => {
                text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).map(|vertex| vertex.color).next()
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the text {label}"))
}

/// The opaque fills painted over all of `rect`.
fn fills(shapes: &[Shape], rect: Rect) -> Vec<Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(shape) if shape.fill.a() == 255 && (shape.rect.size() - rect.size()).length() < 1.0 && rect.contains(shape.rect.center()) => {
                Some(shape.fill)
            }
            _ => None,
        })
        .collect()
}

const NAME: &str = "Export";

fn button(variant: Variant, enabled: bool, mode: Mode, contrast: Contrast) -> (Fixture, Vec<Shape>, Rect) {
    frame(mode, contrast, NAME, move |ui| {
        let _ = Button::new(NAME).variant(variant).enabled(enabled).show(ui);
    })
}

/// A solid, an outlined and an edgeless button, each measured against its enabled look.
#[trial]
fn a_disabled_button_has_a_broken_outline_no_solid_fill_and_a_readable_label() {
    for (variant, mode) in
        [(Variant::PRIMARY, Mode::Dark), (Variant::DANGER, Mode::Light), (Variant::SECONDARY, Mode::Dark), (Variant::GHOST, Mode::Light)]
    {
        let who = format!("{variant:?} {mode:?}");
        let (_, on, rect) = button(variant, true, mode, Contrast::High);
        assert!(dashes(&on, rect).is_empty(), "{who}: an enabled button's edge is not broken");
        let (fixture, off, rect) = button(variant, false, mode, Contrast::High);
        let outline = dashes(&off, rect);
        let around = outline.iter().fold(Rect::NOTHING, |all, (dash, _)| all.union(*dash));
        assert!((around.size() - rect.size()).length() < 3.0, "{who}: the outline goes around the button: {around:?} in {rect:?}");
        let panel = Env::of_root(fixture.ctx()).tokens.color.surface.panel;
        assert!(fills(&off, rect).into_iter().all(|fill| Rgba::from(fill) == panel), "{who}: no fill of its own");
        let label = Rgba::from(text_color(&off, NAME));
        assert!(contrast_ratio(label, panel) >= READS, "{who}: the label reads at {:.2}:1", contrast_ratio(label, panel));
        let line = Rgba::from(outline[0].1);
        assert!(contrast_ratio(line, panel) >= non_text_contrast_min(Contrast::High), "{who}: the outline shows");
    }
}

#[trial]
fn standard_contrast_draws_no_broken_outline() {
    let (_, shapes, rect) = button(Variant::PRIMARY, false, Mode::Dark, Contrast::Standard);
    assert!(dashes(&shapes, rect).is_empty());
}

/// Controls whose own parts carry the outline (a field's box, a lamp's face), and controls that show data (a color, a
/// plot) or take their presses in parts (a rating).
#[trial]
fn a_disabled_control_of_each_shape_has_the_outline_and_an_enabled_one_does_not() {
    /// Shows one control, enabled or not.
    type ShowControl = fn(&mut Ui, bool);
    let shows: [(&str, ShowControl); 8] = [
        ("swatch", |ui, enabled| {
            let _ = Swatch::new(NAME, Srgba::rgb(0.2, 0.4, 0.8)).enabled(enabled).show(ui);
        }),
        ("point picker", |ui, enabled| {
            let point = [Mixed::Same(0.5), Mixed::Same(0.5)];
            let _ = PointPicker::new(Bind::given(point), 0.0..=1.0, 0.0..=1.0).label(NAME).enabled(enabled).show(ui);
        }),
        ("rating", |ui, enabled| {
            let _ = Rating::new(Bind::given(3_u8), 5).label(NAME).enabled(enabled).show(ui);
        }),
        ("icon button", |ui, enabled| {
            let _ = IconButton::new(craft_behavior::IconId::new("close")).label(NAME).enabled(enabled).show(ui);
        }),
        ("field", |ui, enabled| {
            let _ = TextField::new(NAME, Bind::given("poster".to_owned())).enabled(enabled).show(ui);
        }),
        ("lamp", |ui, enabled| {
            let _ = Switch::new(Bind::given(true)).look(SwitchLook::FieldLamp).label(NAME).enabled(enabled).show(ui);
        }),
        ("menu row", |ui, enabled| {
            use craft_ui::contract::ShowContainer as _;
            let _ = craft_ui::menu::Menu::inline("File").show(ui, |ui, _| MenuItem::new(NAME).enabled(enabled).show(ui).ran);
        }),
        ("tab", |ui, enabled| {
            let titles = ["General", NAME];
            let source = keyed(&[0_usize, 1], |key: &usize| *key);
            let _ = TabStrip::new("Pages").shown(0).show_items(ui, &source, &mut |key, _| Tab::new(titles[*key]).enabled(*key == 0 || enabled));
        }),
    ];
    for (who, show) in shows {
        let count = |enabled: bool| {
            let (_, shapes, rect) = frame(Mode::Dark, Contrast::High, NAME, move |ui| show(ui, enabled));
            dashes(&shapes, rect.expand(1.0)).len()
        };
        assert_eq!(count(true), 0, "{who}: enabled");
        assert!(count(false) > 0, "{who}: disabled");
    }
}

/// The line that joins the squares of a reference point picker is broken while it is disabled, and crosses no square.
#[trial]
fn a_disabled_picker_of_squares_has_a_broken_ring() {
    let lines = |enabled: bool| {
        let (_, shapes, rect) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
            let picker = ReferencePoint::new(NAME, Bind::given(Some(Anchor9::Centre))).look(ReferencePointLook::Squares);
            let _ = picker.enabled(enabled).show(ui);
        });
        let hollow = |shape: &Shape| match shape {
            Shape::Rect(shape) if shape.fill.a() == 0 && shape.stroke.width > 0.0 && rect.expand(0.5).contains_rect(shape.rect) => Some(shape.rect),
            _ => None,
        };
        let squares: Vec<Rect> = shapes.iter().filter_map(hollow).filter(|square| square.width() < rect.width() / 2.0).collect();
        assert!(!squares.is_empty(), "the squares that are not picked are hollow");
        let ring = dashes(&shapes, rect);
        assert!(ring.iter().all(|(piece, _)| squares.iter().all(|square| !square.shrink(0.5).contains(piece.center()))), "none in a square");
        ring.len()
    };
    let sides = lines(true);
    assert!(sides > 0, "an enabled ring runs from square to square");
    assert!(lines(false) > sides, "a disabled one in shorter pieces");
}

/// A check box keeps its mark: checked and unchecked still differ while disabled.
#[trial]
fn a_disabled_check_box_has_a_broken_well_and_keeps_its_mark() {
    let shown = |enabled: bool, on: bool| {
        let (_, shapes, rect) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
            let _ = Checkbox::new(Bind::given(on)).label(NAME).enabled(enabled).show(ui);
        });
        let open = |shape: &&Shape| matches!(shape, Shape::Path(path) if !path.closed && rect.intersects(Rect::from_points(&path.points)));
        shapes.iter().filter(open).count()
    };
    let unchecked = shown(false, false);
    assert!(unchecked > shown(true, false), "the well's edge is broken");
    assert!(shown(false, true) > unchecked, "the mark shows over it");
}

/// The knob of a disabled slider is the disabled fill in a line; an enabled knob is solid.
#[trial]
fn a_disabled_slider_has_a_hollow_knob() {
    let knob = |enabled: bool, contrast: Contrast| {
        let (fixture, shapes, rect) = frame(Mode::Dark, contrast, NAME, move |ui| {
            let _ = Slider::new(Bind::given(50.0), 0.0..=100.0).label(NAME).enabled(enabled).show(ui);
        });
        let square = |rect: Rect| rect.width() > 4.0 && (rect.width() - rect.height()).abs() < 0.5;
        let faces: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(shape) if square(shape.rect) && rect.contains(shape.rect.center()) => Some(shape),
                _ => None,
            })
            .collect();
        let colors = Env::of_root(fixture.ctx()).tokens.color;
        let filled = faces.iter().rev().find(|face| face.fill.a() > 0).expect("a knob");
        let ringed = faces.iter().any(|face| face.stroke.width > 0.0 && Rgba::from(face.stroke.color) == colors.text.disabled);
        Rgba::from(filled.fill) == colors.state.disabled_fill && ringed
    };
    assert!(!knob(true, Contrast::High), "an enabled knob is solid");
    assert!(knob(false, Contrast::High), "a disabled knob is hollow, in a line of the disabled ink");
}

/// A split button whose command alone is disabled keeps its solid edge around the menu half and outlines the main half.
#[trial]
fn the_disabled_half_of_a_split_button_has_its_own_outline() {
    let mut fixture = story("split_button_independent_menu");
    let whole = fixture.by_label("Cut").expect("the split button").rect;
    let arrow = fixture.by_label("Cut options").expect("the menu half").rect;
    let shapes = flat(fixture.frame_shapes());
    let half: Vec<Rect> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if !path.closed && path.points.len() == 2 => Some(Rect::from_points(&path.points)),
            _ => None,
        })
        .filter(|dash| whole.shrink(1.0).contains_rect(*dash) && dash.max.x < arrow.min.x + 0.5)
        .collect();
    assert!(half.len() > 4, "dashes around the main half: {half:?}");
    let (_, on, rect) = frame(Mode::Dark, Contrast::High, NAME, |ui| {
        let _ = SplitButton::new(NAME, &[Entry::new(0_u8, "PNG")]).show(ui);
    });
    assert!(dashes(&on, rect.shrink(2.0)).is_empty(), "an enabled one has none");
}

/// A split button whose menu has nothing to pick outlines the menu half while its command stays enabled, beside the
/// label and under it.
#[trial]
fn the_menu_half_of_a_split_button_with_nothing_to_pick_has_its_own_outline() {
    for arrangement in [Arrangement::Inline, Arrangement::Stacked] {
        let lines = |enabled: bool| {
            let (fixture, shapes, _) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
                let entries = [Entry::new(0_u8, "PNG").enabled(enabled)];
                let button = SplitButton::new(NAME, &entries).menu_enablement(SplitMenuEnablement::Independent);
                let _ = button.arrangement(arrangement).icon(craft_behavior::IconId::new("save")).arrow_label("Formats").show(ui);
            });
            let arrow = fixture.by_label("Formats").expect("the menu half").rect;
            let line = |shape: &&Shape| matches!(shape, Shape::Path(path) if !path.closed && arrow.contains_rect(Rect::from_points(&path.points)));
            shapes.iter().filter(line).count()
        };
        assert!(lines(false) > lines(true) + 4, "{arrangement:?}: dashes around the menu half");
    }
}

/// A toggle that is on loses its plate while disabled, its label reads, and a whole line inside the broken one tells it
/// from one that is off.
#[trial]
fn a_disabled_toggle_has_no_plate_and_still_shows_whether_it_is_on() {
    for look in [ActiveLook::Accent, ActiveLook::Inverted, ActiveLook::Solid, ActiveLook::Ink] {
        let toggle = |on: Mixed<bool>| {
            frame(Mode::Dark, Contrast::High, NAME, move |ui| {
                let _ = ToggleButton::new(NAME, Bind::given(on)).active_look(look).enabled(false).show(ui);
            })
        };
        let whole = |shapes: &[Shape], rect: Rect| {
            let shown = |stroke: &egui::Stroke| stroke.width > 0.0 && stroke.color.a() > 0;
            let line =
                |shape: &&Shape| matches!(shape, Shape::Rect(shape) if shape.fill.a() == 0 && shown(&shape.stroke) && rect.contains_rect(shape.rect));
            shapes.iter().filter(line).count()
        };
        let (fixture, on, rect) = toggle(Mixed::Same(true));
        let colors = &Env::of_root(fixture.ctx()).tokens.color;
        assert!(!dashes(&on, rect).is_empty(), "{look:?}: the broken outline");
        let plates = [colors.surface.panel, colors.state.disabled_fill];
        assert!(fills(&on, rect).into_iter().all(|fill| plates.contains(&Rgba::from(fill))), "{look:?}: no plate of its own");
        let label = Rgba::from(text_color(&on, NAME));
        assert!(plates.into_iter().all(|ground| contrast_ratio(label, ground) >= READS), "{look:?}: the label reads");
        assert_eq!(whole(&on, rect), 1, "{look:?}: a whole line while on");
        for value in [Mixed::Same(false), Mixed::Mixed] {
            let (_, off, rect) = toggle(value);
            assert!(!dashes(&off, rect).is_empty(), "{look:?}: the broken outline while {value:?}");
            assert_eq!(whole(&off, rect), 0, "{look:?}: none while {value:?}");
        }
    }
}

/// A round and a six-sided swatch keep their shape: no dash lies in the corners of the square around them.
#[trial]
fn the_outline_follows_a_control_that_is_not_a_rect() {
    for shape in [SwatchShape::Round, SwatchShape::Hexagon] {
        let (_, shapes, rect) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
            let _ = Swatch::new(NAME, Srgba::rgb(0.2, 0.4, 0.8)).shape(shape).enabled(false).show(ui);
        });
        let all = dashes(&shapes, rect);
        assert!(!all.is_empty(), "{shape:?}: a broken outline");
        let reach = rect.size().max_elem() / 2.0 + 0.5;
        assert!(all.iter().all(|(dash, _)| dash.center().distance(rect.center()) <= reach), "{shape:?}: on the shape's edge: {all:?} in {rect:?}");
    }
}

/// The disabled half of a split button stands on the fill its enabled half keeps, here the accent: the outline and the
/// label of a menu half with nothing to pick read there, in the theme whose disabled ink does not.
#[trial]
fn the_disabled_half_of_a_primary_split_button_reads_on_the_accent() {
    let (fixture, shapes, rect) = frame(Mode::Light, Contrast::High, NAME, |ui| {
        let entries = [Entry::new(0_u8, "PNG").enabled(false)];
        let button = SplitButton::new(NAME, &entries).menu_enablement(SplitMenuEnablement::Independent);
        let _ = button.arrangement(Arrangement::Stacked).variant(Variant::PRIMARY).show(ui);
    });
    let accent = Env::of_root(fixture.ctx()).tokens.color.accent.fill;
    let least = non_text_contrast_min(Contrast::High);
    let line = |shape: &Shape| match shape {
        Shape::Path(path) if !path.closed && path.points.len() == 2 && rect.contains_rect(Rect::from_points(&path.points)) => {
            let ColorMode::Solid(color) = path.stroke.color else { return None };
            Some(color)
        }
        _ => None,
    };
    let lines: Vec<Color32> = shapes.iter().filter_map(line).collect();
    assert!(lines.len() > 4, "dashes around the menu half");
    assert!(lines.iter().all(|line| contrast_ratio(Rgba::from(*line), accent) >= least), "they show on the accent");
    assert!(contrast_ratio(Rgba::from(text_color(&shapes, NAME)), accent) >= READS, "the label reads on the accent");
}

/// A row of icons in a menu keeps the size of its icons at high contrast: the row is never on, so it leaves no room for
/// the line that marks a button that is.
#[trial]
fn the_icons_of_a_menu_row_are_as_tall_at_high_contrast() {
    use craft_ui::contract::ShowContainer as _;
    let height = |contrast: Contrast| {
        let (_, _, icon) = frame(Mode::Dark, contrast, "Align Left Edges", |ui| {
            let icons = [MenuIcon::new(craft_behavior::IconId::new("align_edge_left"), "Align Left Edges")];
            let _ = craft_ui::menu::Menu::inline("Object").show(ui, |ui, _| MenuIconRow::new("Align", &icons).show(ui).picked);
        });
        icon.height()
    };
    let (standard, high) = (height(Contrast::Standard), height(Contrast::High));
    assert!((standard - high).abs() < 0.1, "{high} at high contrast, {standard} at standard");
}

/// A clear control on a brand surface has its outline in the surface's ink: an icon button, which has no label to take an
/// ink from, and a toggle that is on, whose own disabled ink is the panel's.
#[trial]
fn the_outline_of_a_disabled_clear_button_reads_on_a_brand_surface() {
    /// Shows one control.
    type ShowControl = fn(&mut Ui);
    let shows: [(&str, ShowControl); 2] = [
        ("icon button", |ui| {
            let _ = IconButton::new(craft_behavior::IconId::new("close")).label(NAME).enabled(false).show(ui);
        }),
        ("toggle", |ui| {
            let _ = ToggleButton::new(NAME, Bind::given(true)).active_look(ActiveLook::Ink).enabled(false).show(ui);
        }),
    ];
    for (who, show) in shows {
        for mode in [Mode::Dark, Mode::Light] {
            let (fixture, shapes, rect) = frame(mode, Contrast::High, NAME, move |ui| {
                use craft_ui::contract::ShowContainer as _;
                let _ = Stack::new().surface(SurfaceKind::Brand).show(ui, |ui, _| show(ui));
            });
            let brand = Env::of_root(fixture.ctx()).tokens.color.accent.fill;
            let outline = dashes(&shapes, rect);
            assert!(!outline.is_empty(), "{who} {mode:?}: a broken outline");
            let least = non_text_contrast_min(Contrast::High);
            let reads = |line: &Color32| contrast_ratio(Rgba::from(*line), brand) >= least;
            assert!(outline.iter().all(|(_, line)| reads(line)), "{who} {mode:?}: it reads on the brand surface");
        }
    }
}

/// The disabled one among the parts a component paints itself: an icon of a menu row, a row's text button, a day of a
/// calendar, an item of a radial menu.
#[trial]
fn one_disabled_part_among_enabled_ones_has_the_outline() {
    let mut icons = story("menu_icon_row");
    assert!(outlined(&mut icons, "Align Centres") && !outlined(&mut icons, "Align Left Edges"), "a menu's row of icons");
    let mut row = story("list_row_move_buttons");
    assert!(outlined(&mut row, "Move up") && !outlined(&mut row, "Move down"), "the text buttons of a list row");
    let mut ring = story("radial_menu");
    let opener = ring.by_label("Open the menu").expect("the opener");
    ring.click(&opener).settle();
    assert!(outlined(&mut ring, "Lock") && !outlined(&mut ring, "Paste"), "a radial menu");
}

/// A menu row that hosts a field leaves the outline to the field: two broken lines over each other read as a solid one.
#[trial]
fn a_menu_row_with_a_disabled_field_outlines_the_field_alone() {
    let (_, shapes, row) = frame(Mode::Dark, Contrast::High, "Suffix", |ui| {
        let field = TextField::new("File suffix", Bind::given("_basecolor".to_owned()));
        let _ = MenuFieldRow::new("Suffix", field, |_| {}).enabled(false).show(ui);
    });
    let all = dashes(&shapes, row);
    assert!(!all.is_empty(), "the field has the outline");
    let label_side = Rect::from_min_max(row.min, egui::pos2(row.center().x, row.max.y)).shrink2(egui::vec2(row.width() / 8.0, 0.0));
    assert!(all.iter().all(|(dash, _)| !label_side.contains(dash.center())), "none around the label");
}

/// On a brand surface the disabled ink of the panel would not read, so the outline takes the label's own ink.
#[trial]
fn a_disabled_page_of_a_side_menu_reads_on_its_surface_with_the_outline_in_its_ink() {
    let mut fixture = story("button_in_side_menu");
    let shapes = flat(fixture.frame_shapes());
    let last = |label: &str| {
        shapes.iter().rev().find_map(|shape| match shape {
            Shape::Text(text) if text.galley.job.text == label => Some(Rect::from_min_size(text.pos, text.galley.size())),
            _ => None,
        })
    };
    let page = last("Save").expect("the last, disabled page");
    let ink = text_color(&shapes, "Save");
    let brand = Env::of_root(fixture.ctx()).tokens.color.accent.fill;
    assert!(contrast_ratio(Rgba::from(ink), brand) >= READS, "the label reads");
    let beside = |rect: Rect| (rect.center().y - page.center().y).abs() < page.height();
    let line = shapes.iter().find_map(|shape| match shape {
        Shape::Path(path) if !path.closed && path.points.len() == 2 && beside(Rect::from_points(&path.points)) => Some(path.stroke.color.clone()),
        _ => None,
    });
    assert_eq!(line, Some(ColorMode::Solid(ink)), "the outline is in the label's ink");
}

/// A disabled segmented row outlines each segment, picked or not, and a disabled calendar has one outline around it.
#[trial]
fn a_disabled_row_of_segments_and_a_disabled_calendar_have_outlines() {
    let segments = |enabled: bool| {
        let (fixture, shapes, _) = frame(Mode::Dark, Contrast::High, "Add", move |ui| {
            let entries = [Entry::new(0_u8, "Add"), Entry::new(1, "Subtract")];
            let _ = Segmented::new(NAME, Bind::given(0_u8), &entries).enabled(enabled).show(ui);
        });
        ["Add", "Subtract"].map(|name| !dashes(&shapes, fixture.by_label(name).expect("a segment").rect).is_empty())
    };
    assert_eq!((segments(true), segments(false)), ([false, false], [true, true]), "segments");
    let whole_lines = |picked: u8| {
        let (fixture, shapes, rect) = frame(Mode::Dark, Contrast::High, "Add", move |ui| {
            let entries = [Entry::new(0_u8, "Add"), Entry::new(1, "Subtract")];
            let _ = Segmented::new(NAME, Bind::given(picked), &entries).enabled(false).show(ui);
        });
        let ink = Env::of_root(fixture.ctx()).tokens.color.text.disabled;
        let line = |shape: &&Shape| matches!(shape, Shape::Rect(line) if Rgba::from(line.stroke.color) == ink && rect.contains_rect(line.rect));
        shapes.iter().filter(line).count()
    };
    assert_eq!((whole_lines(0), whole_lines(1)), (1, 0), "a whole line inside the picked segment alone");
    let calendar = |enabled: bool| {
        let (_, shapes, rect) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
            let _ = february(None).enabled(enabled).show(ui);
        });
        dashes(&shapes, rect).len()
    };
    assert_eq!(calendar(true), 0, "an enabled calendar");
    assert!(calendar(false) > 0, "a disabled calendar");
}

/// The page of February 2026 with the 10th as today, and no day after `max` to pick.
fn february(max: Option<PickedDate>) -> Calendar {
    let day = |day: u8| PickedDate::day(2026, 2, day);
    let view = CalendarView::open(Some(day(1)), None, &[DatePrecision::Day], &DateFormat::from_tag("en-US"));
    let page = Calendar::new(NAME, view, None).today(day(10));
    if let Some(max) = max { page.max(max) } else { page }
}

/// The ring around today is broken while today cannot be picked.
#[trial]
fn the_ring_around_today_is_broken_on_a_day_that_cannot_be_picked() {
    let ring = |max: Option<PickedDate>| {
        let (fixture, shapes, _) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
            let _ = february(max).show(ui);
        });
        let today = fixture.texts().iter().find(|run| run.text == "10").expect("the 10th").rect.center();
        let accent = Env::of_root(fixture.ctx()).tokens.color.accent.indicator;
        let whole = shapes.iter().any(|shape| match shape {
            Shape::Rect(shape) => shape.rect.contains(today) && shape.stroke.width > 0.0 && Rgba::from(shape.stroke.color) == accent,
            _ => false,
        });
        let line = ColorMode::Solid(Color32::from(Srgba::from(accent)));
        let dash = |shape: &&Shape| matches!(shape, Shape::Path(path) if !path.closed && path.stroke.color == line);
        (whole, shapes.iter().filter(dash).count() > 0)
    };
    assert_eq!(ring(None), (true, false), "today can be picked");
    assert_eq!(ring(Some(PickedDate::day(2026, 2, 5))), (false, true), "today is out of range");
}

/// Every row of a disabled list has a broken outline, as a row that is disabled itself does.
#[trial]
fn a_row_of_a_disabled_list_has_a_broken_outline() {
    for enabled in [true, false] {
        let (_, shapes, rect) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
            let source = keyed(&[0_usize], |key: &usize| *key);
            let _ = List::new("Presets").enabled(enabled).show_items(ui, &source, &mut |_, _| ListRow::new(NAME));
        });
        assert_eq!(dashes(&shapes, rect).is_empty(), enabled, "a row of a list that is enabled: {enabled}");
    }
}

/// The disabled parts of a selected row read on the selection's fill, also in the theme whose fill is nearly as dark as
/// its disabled ink.
#[trial]
fn a_disabled_part_of_a_selected_row_reads_on_the_selection() {
    let mut fixture = Fixture::new(|ui| {
        let (strong, icon) = (TrailingPart::new(0), TrailingPart::new(1));
        let row = ListRow::new("Track").selected(true);
        let row = row.trailing_part(strong, TrailingFace::Strong("Up".into()), "Move up").part_enabled(strong, false);
        let glyph = IconSpec::svg(craft_behavior::IconId::new("close"));
        let row = row.trailing_part(icon, TrailingFace::Icon(glyph), "Remove").part_enabled(icon, false);
        craft_ui::testing::show_as_only_item(ui, row);
    });
    fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
    let shapes = flat(fixture.frame_shapes());
    let colors = Env::of_root(fixture.ctx()).tokens.color;
    let selected = over(colors.state.selected, colors.surface.panel);
    assert!(contrast_ratio(colors.text.disabled, selected) < READS, "premise: the panel's disabled ink does not read there");
    let reads = |ink: Color32| contrast_ratio(Rgba::from(ink), selected) >= READS;
    assert!(reads(text_color(&shapes, "Up")), "the text part");
    for part in ["Move up", "Remove"] {
        let rect = fixture.by_label(part).expect("the part").rect;
        let outline = dashes(&shapes, rect.expand(2.0));
        assert!(!outline.is_empty() && outline.iter().all(|(_, line)| reads(*line)), "{part}: {outline:?}");
    }
}

/// Classic at light high contrast, whose selection and canvas are nearly as dark as its disabled ink, showing `show`.
fn classic(show: impl FnMut(&mut Ui) + 'static) -> (Fixture, Vec<Shape>) {
    let mut fixture = Fixture::new(show);
    fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
    let shapes = flat(fixture.frame_shapes());
    (fixture, shapes)
}

/// A disabled row that is selected, and its lamp, read on the selection's fill.
#[trial]
fn a_disabled_selected_row_and_its_lamp_read_on_the_selection() {
    const LAMP: ColumnKey = ColumnKey::new("lamp");
    let cell = Rect::from_min_size(egui::pos2(20.0, 8.0), egui::vec2(24.0, 24.0));
    let (fixture, shapes) = classic(move |ui| {
        let lamp = ToggleCell::new(LAMP, ToggleFace::Lamp, ToggleState::On, "Offer {row}");
        craft_ui::testing::show_as_only_item(ui, ListRow::new("Track").selected(true).enabled(false).cells(&[(LAMP, cell)]).toggle(lamp));
    });
    let colors = Env::of_root(fixture.ctx()).tokens.color;
    let selected = over(colors.state.selected, colors.surface.panel);
    let reads = |ink: Color32| contrast_ratio(Rgba::from(ink), selected) >= READS;
    assert!(reads(text_color(&shapes, "Track")), "the label");
    let outline: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if !path.closed && cell.contains_rect(Rect::from_points(&path.points)) => Some(path.stroke.color.clone()),
            _ => None,
        })
        .collect();
    assert!(!outline.is_empty() && outline.iter().all(|line| matches!(line, ColorMode::Solid(line) if reads(*line))), "the lamp: {outline:?}");
    let lit = shapes.iter().rev().find_map(|shape| match shape {
        Shape::Rect(lit) if cell.contains_rect(lit.rect) && lit.fill.a() == 255 => Some(lit.fill),
        _ => None,
    });
    assert!(reads(lit.expect("the lit face")), "the lit face");
}

/// A disabled tab reads on what it stands on: a filled one on its chosen fill, a block one on the canvas.
#[trial]
fn a_disabled_tab_reads_on_its_fill_and_on_the_canvas() {
    let label = |kind: TabKind, look: PanelTabLook, shown: usize| {
        let (fixture, shapes) = classic(move |ui| {
            let source = keyed(&[0_usize, 1], |key: &usize| *key);
            let titles = ["General", "Paths"];
            let strip = TabStrip::new("Pages").kind(kind).panel_look(look).shown(shown);
            let _ = strip.show_items(ui, &source, &mut |key, _| Tab::new(titles[*key]).enabled(*key == 1));
        });
        (Rgba::from(text_color(&shapes, "General")), Env::of_root(fixture.ctx()).tokens.color)
    };
    let (ink, colors) = label(TabKind::Filled, PanelTabLook::Plain, 0);
    let selected = over(colors.state.selected, colors.surface.panel);
    assert!(contrast_ratio(ink, selected) >= READS, "the chosen filled tab: {:.2}:1", contrast_ratio(ink, selected));
    let (ink, colors) = label(TabKind::Panel, PanelTabLook::Block, 1);
    let canvas = colors.surface.canvas;
    assert!(contrast_ratio(ink, canvas) >= READS, "a block tab: {:.2}:1", contrast_ratio(ink, canvas));
}

/// The outline and the lit face of a disabled lamp read on a brand surface.
#[trial]
fn a_disabled_lamp_reads_on_a_brand_surface() {
    use craft_ui::contract::ShowContainer as _;
    let (fixture, shapes) = classic(|ui| {
        let _ = Stack::new().surface(SurfaceKind::Brand).show(ui, |ui, _| {
            let _ = Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label(NAME).enabled(false).show(ui);
        });
    });
    let lamp = fixture.by_label(NAME).expect("the lamp").rect;
    let brand = Env::of_root(fixture.ctx()).tokens.color.accent.fill;
    let lit = shapes.iter().rev().find_map(|shape| match shape {
        Shape::Rect(lit) if lamp.contains_rect(lit.rect) && lit.fill.a() == 255 => Some(Rgba::from(lit.fill)),
        _ => None,
    });
    assert!(contrast_ratio(lit.expect("the lit face"), brand) >= READS, "the lit face");
    let outline = dashes(&shapes, lamp);
    assert!(outline.iter().all(|(_, line)| contrast_ratio(Rgba::from(*line), brand) >= READS), "the outline: {outline:?}");
}

/// A disabled knob, which has no edge of its own, is outlined around its disc.
#[trial]
fn a_disabled_knob_has_the_outline() {
    let count = |enabled: bool| {
        let (_, shapes, rect) = frame(Mode::Dark, Contrast::High, NAME, move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(DialLook::Knob);
                },
                |ui| {
                    let _ = AngleDial::new(Bind::given(0.5)).label(NAME).range(0.0..=1.0).enabled(enabled).show(ui);
                },
            );
        });
        let short = |shape: &&Shape| match shape {
            Shape::Path(path) if !path.closed => {
                let bounds = Rect::from_points(&path.points);
                bounds.size().max_elem() < 6.0 && rect.contains_rect(bounds)
            }
            _ => false,
        };
        shapes.iter().filter(short).count()
    };
    assert!(count(false) > count(true) + 4, "{} dashes, {} while enabled", count(false), count(true));
}

/// A tinted button loses its tint while disabled at high contrast, and only dims it at standard contrast.
#[trial]
fn a_disabled_tinted_button_loses_its_tint_at_high_contrast() {
    let tint = Rgba::rgb(84, 56, 42);
    let look = |enabled: bool, contrast: Contrast| {
        let (fixture, shapes, rect) = frame(Mode::Dark, contrast, NAME, move |ui| {
            let _ = Button::new(NAME).tint(tint).enabled(enabled).show(ui);
        });
        let tokens = &Env::of_root(fixture.ctx()).tokens;
        // The tint is close to the panel, so at high contrast it lies inside the button's edge.
        let face = if contrast == Contrast::High { rect.shrink(tokens.stroke.thin) } else { rect };
        let tinted = fills(&shapes, face).into_iter().any(|fill| Rgba::from(fill) == tint);
        let panel = tokens.color.surface.panel;
        let reads = contrast_ratio(Rgba::from(text_color(&shapes, NAME)), if tinted { tint } else { panel }) >= READS;
        (tinted, reads, !dashes(&shapes, rect).is_empty())
    };
    assert_eq!(look(true, Contrast::High), (true, true, false), "enabled");
    assert_eq!(look(false, Contrast::High), (false, true, true), "disabled");
    let (_, shapes, rect) = frame(Mode::Dark, Contrast::Standard, NAME, move |ui| {
        let _ = Button::new(NAME).tint(tint).enabled(false).show(ui);
    });
    let dimmed =
        |shape: &Shape| matches!(shape, Shape::Rect(shape) if (1..255).contains(&shape.fill.a()) && shape.rect.contains_rect(rect.shrink(1.0)));
    assert!(shapes.iter().any(dimmed), "disabled at standard contrast");
}

/// A disabled link drops the underline that marks a link, at high contrast only.
#[trial]
fn a_disabled_link_is_not_underlined_at_high_contrast() {
    /// Shows a link that is enabled or not.
    type ShowLink = fn(&mut Ui, bool);
    let shows: [(&str, ShowLink); 2] = [
        ("a link", |ui, enabled| {
            let _ = Link::new(NAME).enabled(enabled).show(ui);
        }),
        ("the action of a notice", |ui, enabled| {
            let _ = Notice::new(Tone::Info, "Secured.").action(NoticeAction::new(NAME)).enabled(enabled).show(ui);
        }),
    ];
    for (who, show) in shows {
        let underlined = |enabled: bool, contrast: Contrast| {
            let (_, shapes, _) = frame(Mode::Dark, contrast, NAME, move |ui| show(ui, enabled));
            shapes.iter().any(|shape| match shape {
                Shape::Text(text) => text.galley.job.sections.iter().any(|section| section.format.underline.width > 0.0),
                _ => false,
            })
        };
        assert!(underlined(true, Contrast::High), "{who}, enabled");
        assert!(!underlined(false, Contrast::High), "{who}, disabled");
        assert!(underlined(false, Contrast::Standard), "{who}: standard contrast keeps it");
    }
}

/// A disabled disclosure's triangle is an outline.
#[trial]
fn a_disabled_disclosure_is_hollow_at_high_contrast() {
    let solid = |enabled: bool, contrast: Contrast| {
        let (_, shapes, rect) = frame(Mode::Dark, contrast, NAME, move |ui| {
            let _ = Disclosure::new(Bind::given(false)).label(NAME).enabled(enabled).show(ui);
        });
        let glyph: Vec<&Shape> = shapes.iter().filter(|shape| rect.expand(1.0).contains_rect(shape.visual_bounding_rect())).collect();
        assert!(!glyph.is_empty(), "the triangle is painted");
        !glyph.iter().any(|shape| matches!(shape, Shape::Path(path) if path.fill.a() == 0 && path.stroke.width > 0.0))
    };
    assert!(solid(true, Contrast::High), "an enabled triangle is filled");
    assert!(!solid(false, Contrast::High), "a disabled one is not");
    assert!(solid(false, Contrast::Standard), "standard contrast keeps it filled");
}
