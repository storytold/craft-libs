//! `PaintChip`'s menu mark, the arrow after the well that is part of the chip, its swatch size, its ring and the
//! mark of a mixed paint.

use craft_behavior::{EditEvent, Mixed};
use craft_color_ui::ui::{GradientPreview, Paint, PaintChip, PaintChipSize};
use craft_theme::{AppSizes, ControlSize, Size, Srgba};
use craft_ui::buttons::PopupMark;
use craft_ui::contract::{Bind, Gap, Props as _, Role, Show as _, ShowContainer as _, Tracked};
use craft_ui::controls::disclosure::DropdownArrow;
use craft_ui::docking::{DockGrid, DockSizes};
use craft_ui::layout_components::Row;
use craft_ui::primitives::MixedMark;
use craft_ui::rails::{LastUsed, RailDensity, RailTool, ToolRail, ToolSlot};
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Every shape of the frame, groups opened.
fn flat(shapes: Vec<Shape>) -> Vec<Shape> {
    shapes.into_iter().flat_map(|shape| if let Shape::Vec(inner) = shape { flat(inner) } else { vec![shape] }).collect()
}

/// A ring chip wider than it is high keeps an open middle: the hole inside the band is at least a third of the chip's
/// height, and the band is as thick at the sides as at the top and bottom. Checked for a solid paint, drawn as a band
/// of the colour, and for a gradient, whose middle is covered by the surface the chip sits on.
#[trial]
fn a_wide_ring_chip_keeps_an_open_middle() {
    let gradient = GradientPreview::new(vec![(0.0, Srgba::rgb(0.2, 0.4, 0.8)), (1.0, Srgba::WHITE)]);
    for paint in [Paint::Solid(Srgba::rgb(0.2, 0.4, 0.8)), Paint::Gradient(gradient)] {
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = paint.clone();
            let _ = PaintChip::new("Stroke", Bind::bound(&mut paint), Srgba::BLACK).ring(true).show(ui);
        });
        fixture.settle();
        let well = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well").rect;
        assert!(well.width() > well.height(), "the chip is wider than it is high");
        // The hole is the smallest rect drawn round the well's centre.
        let hole = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) => Some(rect.rect),
                _ => None,
            })
            .filter(|rect: &Rect| rect.center().distance(well.center()) < 0.5 && rect.width() < well.width() - 2.0)
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .expect("a hole inside the band");
        assert!(hole.height() >= well.height() / 3.0, "the hole is {:?} in a {:?} well", hole.size(), well.size());
        let (side, top) = (hole.left() - well.left(), hole.top() - well.top());
        assert!((side - top).abs() < 0.5, "the band is {side} at the sides and {top} at the top");
    }
}

/// A compact chip is as high as its control, also where an app's `sizes.json` makes the well in it higher: only an
/// adjustment that enlarges the well makes the chip higher.
#[trial]
fn a_compact_chip_is_as_high_as_its_control_under_an_apps_sizes() {
    let rows: [(&str, ControlSize, Vec2); 2] = [
        (r#""size.icon.md": 28, "size.icon.lg": 28"#, ControlSize::Md, vec2(36.0, 24.0)),
        (r#""size.icon.md": 24, "size.icon.lg": 24"#, ControlSize::Sm, vec2(32.0, 20.0)),
    ];
    for (sizes, size, expected) in rows {
        let seen = Rc::new(Cell::new(Vec2::ZERO));
        let out = seen.clone();
        let mut root = RootEnv::new();
        root.sizes = Arc::new(AppSizes::parse(format!("{{ \"all\": {{ {sizes} }} }}").as_bytes()).expect("valid app sizes"));
        let mut fixture = Fixture::new(move |ui| {
            Row::new().show(ui, |ui, _| {
                let chip = PaintChip::new("Fill", Bind::given(Paint::None), Srgba::BLACK).chip_size(PaintChipSize::Compact).size(size);
                seen.set(chip.show(ui).edit.response.rect.size());
            });
        });
        fixture.root(root).density(Size::Compact);
        for scale in [1.0, 1.25, 1.75] {
            fixture.pixels_per_point(scale).settle();
            assert!((out.get() - expected).abs().max_elem() < 0.01, "{sizes} at {scale}: {:?}, not {expected:?}", out.get());
        }
    }
}

/// The ground that fills a ring chip's open middle ends at the outline round it on every side, at a scale where the
/// chip's height and lines are not whole pixels: for No Color, filled as one color, and for a gradient, a ramp under
/// the ground.
#[trial]
fn a_ring_chips_open_middle_meets_its_outline_at_a_fractional_scale() {
    let gradient = GradientPreview::new(vec![(0.0, Srgba::rgb(0.2, 0.4, 0.8)), (1.0, Srgba::WHITE)]);
    for (paint, scale) in [(Paint::None, 1.25), (Paint::Gradient(gradient.clone()), 1.25), (Paint::None, 1.5), (Paint::Gradient(gradient), 1.5)] {
        let shown = paint.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = PaintChip::new("Stroke", Bind::given(shown.clone()), Srgba::BLACK).chip_size(PaintChipSize::Compact).ring(true).show(ui);
        });
        fixture.pixels_per_point(scale).settle();
        let center = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well").rect.center();
        let rects: Vec<_> = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) if rect.rect.center().distance(center) < 1.0 => Some(rect),
                _ => None,
            })
            .collect();
        let smallest = |of: &dyn Fn(&egui::epaint::RectShape) -> bool| {
            rects.iter().filter(|rect| of(rect)).min_by(|a, b| a.rect.area().total_cmp(&b.rect.area())).cloned()
        };
        let ground = smallest(&|rect| rect.fill.a() > 0).expect("the open middle's fill").rect;
        let outline = smallest(&|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0).expect("the outline round the open middle");
        let inside = outline.rect.shrink(outline.stroke.width);
        let gaps = [inside.left() - ground.left(), inside.top() - ground.top(), ground.right() - inside.right(), ground.bottom() - inside.bottom()];
        assert!(gaps.iter().all(|gap| gap.abs() < 0.01), "{paint:?} at {scale}: the fill {ground:?} and the outline's inside {inside:?}");
        let on_grid = |v: f32| ((v * scale).round() - v * scale).abs() < 0.01;
        assert!([outline.rect.min, outline.rect.max].iter().all(|at| on_grid(at.x) && on_grid(at.y)), "{paint:?} at {scale}: {:?}", outline.rect);
    }
}

/// A click on the menu mark, past the well, opens the chip's popover, as a click on the well does.
#[trial]
fn a_click_on_the_menu_mark_opens_the_popover() {
    let mut fixture = Fixture::new(|ui| {
        let mut paint = Paint::Solid(Srgba::rgb(0.2, 0.4, 0.8));
        let _ = PaintChip::new("Fill", Bind::bound(&mut paint), Srgba::BLACK).popup_mark(PopupMark::Menu).show(ui);
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well");
    // The mark's room is at the chip's end edge, past the well.
    fixture.click_at(egui::pos2(chip.rect.right() - 2.0, chip.rect.center().y)).idle(4);
    assert!(!fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the popover's kind switch shows");
}

/// A host that stores only the chip's sRGB paint can echo each preview without interrupting the drag.
#[trial]
fn a_solid_paint_drag_survives_srgb_host_echoes() {
    let color = Rc::new(Cell::new(Srgba::BLACK));
    let updates = Rc::new(Cell::new(0));
    let (host, seen) = (Rc::clone(&color), Rc::clone(&updates));
    let (committed, canceled) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
    let (commit_seen, cancel_seen) = (Rc::clone(&committed), Rc::clone(&canceled));
    let mut fixture = Fixture::new(move |ui| {
        let out = PaintChip::new("Fill", Bind::given(Paint::Solid(host.get())), Srgba::BLACK).show(ui);
        for event in &out.edit.events {
            match event {
                EditEvent::Commit { .. } => commit_seen.set(true),
                EditEvent::Cancel { reason, .. } => cancel_seen.set(Some(*reason)),
                _ => {}
            }
            if let Some(Paint::Solid(next)) = event.landed()
                && *next != host.get()
            {
                host.set(*next);
                if matches!(event, EditEvent::Update { .. }) {
                    seen.set(seen.get() + 1);
                }
            }
        }
    });
    fixture.room(egui::vec2(600.0, 700.0));
    fixture.settle();
    let chip = fixture.by_label("Fill").expect("the paint chip");
    fixture.click(&chip).idle(4);
    let area = fixture.by_label("Saturation and brightness").expect("the colour field").rect;
    let start = area.min + area.size() * 0.2;
    fixture.drag_at_pausing(start, area.size() * 0.6, |_| {
        assert!(updates.get() > 1, "the host received multiple colour changes before release");
    });
    assert_eq!(canceled.get(), None, "the drag is not canceled");
    assert!(committed.get(), "the drag reaches its commit");
}

/// A tool rail's three swatch chips, shown a tight gap apart in a wrapping row in the footer of a `ToolRail` at
/// `density` that is `columns` columns wide, at UI scale `pixels_per_point`.
struct RailSwatches {
    /// The chips' rects.
    chips: Vec<Rect>,
    /// The span the footer's row offers: the rail less the control padding on both sides.
    row: egui::Rangef,
    /// A rail button's side at the rail's density.
    button: f32,
}

fn rail_swatches(columns: u16, density: RailDensity, pixels_per_point: f32) -> RailSwatches {
    let sizes = DockSizes::of(Fixture::new(|_| {}).ctx());
    let width = DockGrid::rail(usize::from(columns)).density(density).resolved(&sizes).width(columns);
    let read = Rc::new(Cell::new((egui::Rangef::point(0.0), 0.0_f32)));
    let seen = Rc::clone(&read);
    let tools = [RailTool::new(0_u8, "tool.move"), RailTool::new(1_u8, "tool.select")];
    let slots: Vec<_> = (0_u32..).zip(tools).take(usize::from(columns)).map(|(id, tool)| ToolSlot::new(id, vec![tool])).collect();
    let slots = Tracked::new(slots);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let tokens = env.tokens.tokens();
        let pad = tokens.space.pad.control;
        seen.set((egui::Rangef::new(pad, width - pad), density.button(&env.tokens)));
        ToolRail::new("Tools", &slots, &0, &last).density(density).footer_scrolls().show_rail(ui, |ui, _| {
            Row::new().gap(Gap::Tight).wrap(true).show(ui, |ui, _| {
                for label in ["Color", "Gradient", "None"] {
                    let mut paint = Paint::None;
                    let _ = PaintChip::new(label, Bind::bound(&mut paint), Srgba::BLACK).chip_size(PaintChipSize::Swatch).show(ui);
                }
            });
        });
    });
    fixture.pixels_per_point(pixels_per_point).room(egui::vec2(width, 800.0)).settle();
    let (row, button) = read.get();
    RailSwatches { chips: fixture.by_role(Role::COLOR_WELL).iter().map(|n| n.rect).collect(), row, button }
}

/// Three swatch chips on one line, in order and apart, each inside the span `row`.
fn assert_one_line_within(chips: &[Rect], row: egui::Rangef) {
    assert_eq!(chips.len(), 3, "three chips: {chips:?}");
    assert!(chips.iter().all(|chip| (chip.top() - chips[0].top()).abs() < 0.01), "one line: {chips:?}");
    assert!(chips.windows(2).all(|w| w[0].right() <= w[1].left()), "in order and apart: {chips:?}");
    assert!(chips.iter().all(|chip| chip.left() >= row.min - 0.01 && chip.right() <= row.max + 0.01), "inside the row {row:?}: {chips:?}");
}

/// Three swatch chips all the same size and square.
fn assert_square_and_one_size(chips: &[Rect], at: &str) {
    assert!(chips.iter().all(|chip| (chip.width() - chip.height()).abs() < 0.01), "{at}: square: {chips:?}");
    assert!(chips.iter().all(|chip| (chip.width() - chips[0].width()).abs() < 0.01), "{at}: one size: {chips:?}");
}

/// The rects of three swatch chips a tight gap apart in a row, wrapping or not, outside a rail, in a room `width` wide.
fn row_swatches(wrap: bool, width: f32) -> Vec<Rect> {
    let mut fixture = Fixture::new(move |ui| {
        Row::new().gap(Gap::Tight).wrap(wrap).show(ui, |ui, _| {
            for label in ["Color", "Gradient", "None"] {
                let mut paint = Paint::None;
                let _ = PaintChip::new(label, Bind::bound(&mut paint), Srgba::BLACK).chip_size(PaintChipSize::Swatch).show(ui);
            }
        });
    });
    fixture.room(egui::vec2(width, 400.0)).settle();
    fixture.by_role(Role::COLOR_WELL).iter().map(|n| n.rect).collect()
}

/// Three swatch chips a tight gap apart share one line under a one-column tool rail's tools and fit across its row, at
/// either density, unscaled and at 150 percent, and at UI scales 1 and 2.
#[trial]
fn three_swatch_chips_a_tight_gap_apart_fit_a_rail_cell() {
    let large = [RailDensity::Regular.scaled(150), RailDensity::Dense.scaled(150)];
    for density in [RailDensity::Regular, RailDensity::Dense].into_iter().chain(large) {
        for scale in [1.0, 2.0] {
            let rail = rail_swatches(1, density, scale);
            assert_one_line_within(&rail.chips, rail.row);
        }
    }
}

/// A two-column rail draws larger swatch chips than a one-column rail, all the same size and square, still three to a
/// line, and the three take the row's width but for less than a point each. At either density and at UI scales 1 and 2.
#[trial]
fn swatch_chips_grow_with_a_two_column_rail() {
    for density in [RailDensity::Regular, RailDensity::Dense] {
        for scale in [1.0, 2.0] {
            let (narrow, wide) = (rail_swatches(1, density, scale), rail_swatches(2, density, scale));
            let at = format!("{density:?} at scale {scale}");
            assert_one_line_within(&wide.chips, wide.row);
            assert!(wide.chips[0].width() > narrow.chips[0].width() + 1.0, "{at}: {:?} in two columns, {:?} in one", wide.chips, narrow.chips);
            assert_square_and_one_size(&wide.chips, &at);
            let span = wide.chips[2].right() - wide.chips[0].left();
            assert!(span > wide.row.span() - CHIPS_IN_A_ROW, "{at}: the chips {span} take the row {:?}: {:?}", wide.row, wide.chips);
            assert!(wide.chips[0].width() <= wide.button + 0.01, "{at}: at most a rail button {}: {:?}", wide.button, wide.chips);
        }
    }
}

/// A scaled rail draws larger swatch chips than the unscaled one at the same number of columns.
#[trial]
fn swatch_chips_grow_with_a_scaled_rail() {
    for columns in [1, 2] {
        let (regular, large) = (rail_swatches(columns, RailDensity::Regular, 1.0), rail_swatches(columns, RailDensity::Regular.scaled(150), 1.0));
        assert_one_line_within(&large.chips, large.row);
        assert_square_and_one_size(&large.chips, "a scaled rail");
        assert!(large.chips[0].width() > regular.chips[0].width(), "{columns} columns: {:?} against {:?}", large.chips, regular.chips);
    }
}

/// In a wrapping row far wider than a rail, swatch chips stop at a rail button's size and stay three to a line.
#[trial]
fn swatch_chips_in_a_wide_row_stop_at_a_rail_button() {
    let button = rail_swatches(2, RailDensity::Regular, 1.0).button;
    let chips = row_swatches(true, 800.0);
    assert_one_line_within(&chips, egui::Rangef::new(0.0, 800.0));
    assert_square_and_one_size(&chips, "a wide row");
    assert!((chips[0].width() - button).abs() < 0.01, "a rail button {button}: {chips:?}");
}

/// In a start-aligned row that does not wrap, swatch chips keep the least side, the one a one-column rail's cell gives, square and
/// three to a line.
#[trial]
fn swatch_chips_in_a_row_that_does_not_wrap_keep_the_least_side() {
    let least = rail_swatches(1, RailDensity::Regular, 1.0).chips[0].width();
    let chips = row_swatches(false, 800.0);
    assert_one_line_within(&chips, egui::Rangef::new(0.0, 800.0));
    assert_square_and_one_size(&chips, "a row that does not wrap");
    assert!((chips[0].width() - least).abs() < 0.01, "the least side {least}: {chips:?}");
}

/// A wrapping row narrower than three chips at their least side does not shrink them below it: each keeps the least
/// side and the row wraps.
#[trial]
fn swatch_chips_in_a_narrow_row_keep_the_least_side() {
    let least = rail_swatches(1, RailDensity::Regular, 1.0).chips[0].width();
    let chips = row_swatches(true, least * 2.0);
    assert_eq!(chips.len(), 3, "three chips: {chips:?}");
    assert_square_and_one_size(&chips, "a narrow row");
    assert!((chips[0].width() - least).abs() < 0.01, "the least side {least}: {chips:?}");
    assert!(chips[2].top() > chips[0].top(), "the row wraps: {chips:?}");
}

/// The None diagonal of a swatch chip that grew with its row keeps the same inset, in proportion to the chip, as one at
/// the least side.
#[trial]
fn a_grown_swatch_chips_none_diagonal_keeps_its_inset() {
    let least = rail_swatches(1, RailDensity::Regular, 1.0).chips[0].width();
    // The inset of the None diagonal from the chip's start edge, over the chip's side, for chips in a row `width` wide.
    let inset = |width: f32| {
        let mut fixture = Fixture::new(move |ui| {
            Row::new().gap(Gap::Tight).wrap(true).show(ui, |ui, _| {
                for label in ["Color", "Gradient", "None"] {
                    let mut paint = Paint::None;
                    let _ = PaintChip::new(label, Bind::bound(&mut paint), Srgba::BLACK).chip_size(PaintChipSize::Swatch).show(ui);
                }
            });
        });
        fixture.room(egui::vec2(width, 400.0)).settle();
        let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well").rect;
        let points: Vec<egui::Pos2> = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::LineSegment { points, .. } => Some(points.to_vec()),
                Shape::Path(path) if path.points.len() == 2 => Some(path.points),
                _ => None,
            })
            .find(|points| points.iter().all(|point| chip.contains(*point)))
            .expect("the None diagonal inside the first chip");
        let left = points.iter().map(|point| point.x).fold(f32::INFINITY, f32::min);
        (chip.width(), (left - chip.left()) / chip.width())
    };
    let ((small, small_inset), (grown, grown_inset)) = (inset(least * 2.0), inset(800.0));
    assert!(grown > small + 1.0, "the chip grew: {small} to {grown}");
    assert!(small_inset > 0.01 && grown_inset > 0.01, "the diagonal stands inside the well: {small_inset}, {grown_inset}");
    assert!((grown_inset - small_inset).abs() < 0.03, "the inset is {small_inset} of {small} and {grown_inset} of {grown}");
}

/// The swatch chips in a row; a row they fill loses less than a point to each.
const CHIPS_IN_A_ROW: f32 = 3.0;

/// A display-only chip offers no click or focus, opens nothing on a click and reports no click, and keeps its name and
/// value.
#[trial]
fn a_display_only_chip_offers_no_click_or_focus_and_keeps_its_value() {
    use craft_ui::testing::access::Declared;
    let clicked = Rc::new(Cell::new(false));
    let seen = Rc::clone(&clicked);
    let mut fixture = Fixture::new(move |ui| {
        let mut paint = Paint::Solid(Srgba::WHITE);
        let out = PaintChip::new("Background", Bind::bound(&mut paint), Srgba::BLACK).popover(false).display_only().show(ui);
        seen.set(seen.get() || out.clicked.is_some());
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well");
    let tree = fixture.tree();
    assert!(!tree.declares_key(chip.node, Declared::Click), "no click is offered");
    assert!(!tree.declares_key(chip.node, Declared::Focus), "no focus is offered");
    assert!(!tree.is_disabled_key(chip.node), "the chip is not disabled");
    assert_eq!(tree.name_of(chip.node), Some("Background"));
    assert_eq!(tree.value_of(chip.node), Some(Srgba::WHITE.to_hex().as_str()));
    fixture.click(&chip).idle(4);
    assert!(!clicked.get(), "no click is reported");
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "no popover opens");
}

/// A display-only chip with the popover left on advertises no popup and opens none on a click. It reports no open state,
/// also when the host gives one.
#[trial]
fn a_display_only_chip_with_the_default_popover_advertises_no_popup() {
    let mut fixture = Fixture::new(|ui| {
        let chip = PaintChip::new("Background", Bind::given(Paint::Solid(Srgba::WHITE)), Srgba::BLACK);
        let _ = chip.expanded(true).display_only().show(ui);
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well");
    assert_eq!(fixture.tree().has_popup_of(chip.node), None);
    assert_eq!(fixture.tree().expanded_of(chip.node), None);
    fixture.click(&chip).idle(4);
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "no popover opens");
}

/// A chip that becomes display-only during a picker drag reports the drag canceled and closes the picker, which does
/// not come back when the chip opens one again.
#[trial]
fn switching_to_display_only_cancels_a_picker_drag() {
    let original = Paint::Solid(Srgba::rgb(0.2, 0.4, 0.8));
    let paint = Rc::new(RefCell::new(original.clone()));
    let bound = Rc::clone(&paint);
    let display_only = Rc::new(Cell::new(false));
    let mode = Rc::clone(&display_only);
    let canceled = Rc::new(Cell::new(false));
    let seen = Rc::clone(&canceled);
    let mut fixture = Fixture::new(move |ui| {
        let mut paint = bound.borrow_mut();
        let chip = PaintChip::new("Fill", Bind::bound(&mut *paint), Srgba::BLACK);
        let out = if mode.get() { chip.display_only() } else { chip }.show(ui);
        seen.set(seen.get() || out.edit.events.iter().any(|event| matches!(event, craft_behavior::EditEvent::Cancel { .. })));
    });
    fixture.room(egui::vec2(700.0, 700.0)).settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well");
    fixture.click(&chip).idle(4);
    let area = fixture.by_label("Saturation and brightness").expect("the picker area").rect;
    fixture.drag_hold_at(area.center(), egui::vec2(area.width() * 0.2, 0.0));
    assert_ne!(*paint.borrow(), original, "the drag writes a preview to the binding");
    display_only.set(true);
    fixture.idle(1);
    assert!(canceled.get(), "the drag reports a cancellation");
    assert_eq!(*paint.borrow(), original, "the canceled drag leaves no preview in the binding");
    fixture.release_at(area.center()).idle(4);
    assert_eq!(*paint.borrow(), original, "the release writes nothing");
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the picker closes");
    display_only.set(false);
    fixture.idle(4);
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the picker stays closed once the chip opens one again");
}

/// A display-only chip draws the same shapes as an enabled chip of the same paint, not the faded disabled look.
#[trial]
fn a_display_only_chip_draws_as_an_enabled_chip() {
    let draw = |display_only: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = Paint::Solid(Srgba::WHITE);
            let chip = PaintChip::new("Background", Bind::bound(&mut paint), Srgba::BLACK).popover(false);
            let _ = if display_only { chip.display_only() } else { chip }.show(ui);
        });
        fixture.settle();
        format!("{:?}", flat(fixture.frame_shapes()))
    };
    assert_eq!(draw(true), draw(false), "the display-only chip draws as the enabled one");
}

/// The arrow of a chip's menu mark points up while the host says that what it opens is open, as the chevron and as the
/// filled triangle, and down when it is closed or the host says nothing. The chip reports the state it is given, and its
/// size stays the same. A swatch chip, which has no mark, draws none when it is open.
#[trial]
fn a_chips_arrow_points_up_while_the_host_has_it_open() {
    let shown = |expanded: Option<bool>, size: PaintChipSize, form: DropdownArrow| {
        let mut fixture = Fixture::new(move |ui| {
            let chip = PaintChip::new("Fill", Bind::given(Paint::Solid(Srgba::WHITE)), Srgba::BLACK).popover(false).chip_size(size);
            let chip = chip.popup_mark(PopupMark::Menu);
            let _ = match expanded {
                Some(open) => chip.expanded(open).show(ui),
                None => chip.show(ui),
            };
        });
        fixture.root_value(form).settle();
        let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well");
        // The arrow's path is its three corners with the tip in the middle; `true` when the tip is above the other two.
        let up: Vec<bool> = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Path(path) if path.points.len() == 3 && path.points.iter().all(|point| chip.rect.contains(*point)) => {
                    Some(path.points[1].y < path.points[0].y && path.points[1].y < path.points[2].y)
                }
                _ => None,
            })
            .collect();
        (up, fixture.tree().expanded_of(chip.node), chip.rect.size())
    };
    for form in [DropdownArrow::Chevron, DropdownArrow::Triangle] {
        let (up, state, size) = shown(None, PaintChipSize::Regular, form);
        assert_eq!((up, state), (vec![false], None), "{form:?}: without a state the arrow points down");
        for open in [false, true] {
            let (up, state, held) = shown(Some(open), PaintChipSize::Regular, form);
            assert_eq!((up, state), (vec![open], Some(open)), "{form:?}: the arrow follows the state, open {open}");
            assert_eq!(held, size, "{form:?}: the chip keeps its size, open {open}");
        }
        assert!(shown(Some(true), PaintChipSize::Swatch, form).0.is_empty(), "{form:?}: a swatch chip draws no arrow");
    }
}

/// A display-only chip with a menu mark draws no mark and keeps no room for it: it is as wide as a chip without one.
#[trial]
fn a_display_only_chip_draws_no_menu_mark() {
    let width = |mark: PopupMark, display_only: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = Paint::Solid(Srgba::WHITE);
            let chip = PaintChip::new("Background", Bind::bound(&mut paint), Srgba::BLACK).popup_mark(mark);
            let _ = if display_only { chip.display_only() } else { chip }.show(ui);
        });
        fixture.settle();
        fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well").rect.width()
    };
    assert!(width(PopupMark::Menu, false) > width(PopupMark::None, false), "an interactive chip keeps room for its mark");
    assert_eq!(width(PopupMark::Menu, true), width(PopupMark::None, true), "a display-only chip keeps none");
}

/// A swatch chip with a menu mark draws no mark and keeps no room for it, as it opens nothing: it draws as one without,
/// and stays square.
#[trial]
fn a_swatch_chip_draws_no_menu_mark() {
    let draw = |mark: PopupMark| {
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = Paint::None;
            let _ = PaintChip::new("None", Bind::bound(&mut paint), Srgba::BLACK).chip_size(PaintChipSize::Swatch).popup_mark(mark).show(ui);
        });
        fixture.settle();
        let rect = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well").rect;
        (rect, format!("{:?}", flat(fixture.frame_shapes())))
    };
    let ((marked, marked_shapes), (plain, plain_shapes)) = (draw(PopupMark::Menu), draw(PopupMark::None));
    assert_eq!(marked.width(), plain.width(), "a swatch chip keeps no room for a mark");
    assert_eq!(marked.width(), marked.height(), "and stays square: {marked:?}");
    assert_eq!(marked_shapes, plain_shapes, "and draws no mark");
}

/// A swatch chip opens no popover: a click reports its modifiers for the host's command.
#[trial]
fn a_click_on_a_swatch_chip_opens_nothing_and_reports_the_click() {
    let clicked = Rc::new(Cell::new(false));
    let seen = Rc::clone(&clicked);
    let mut fixture = Fixture::new(move |ui| {
        let mut paint = Paint::None;
        let out = PaintChip::new("None", Bind::bound(&mut paint), Srgba::BLACK).chip_size(PaintChipSize::Swatch).show(ui);
        seen.set(seen.get() || out.clicked.is_some());
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well");
    fixture.click(&chip).idle(4);
    assert!(clicked.get(), "the click is reported");
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "no popover opens");
}

/// A None swatch in the popover's swatch list sets No Color. A chip that offers no No Color leaves None swatches
/// out of its list, so a color swatch with the same name can be picked. Picking None closes the popover and returns focus to the chip.
#[trial]
fn a_none_swatch_in_the_popover_sets_no_color_where_it_is_offered() {
    use craft_color_ui::palette::{SwatchColor, SwatchEntry, SwatchGroup, SwatchPaint};
    use craft_color_ui::ui::SwatchKey;
    use craft_ui::patterns::presets::PresetState;
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    for allowed in [true, false] {
        let none_name = if allowed { "Knockout" } else { "Red" };
        let entries = vec![SwatchEntry::with_paint(none_name, SwatchPaint::None), SwatchEntry::new("Red", SwatchColor::Rgb([1.0, 0.0, 0.0]))];
        let groups = vec![SwatchGroup { name: String::new(), entries }];
        let host = Rc::new(RefCell::new(Paint::Solid(Srgba::WHITE)));
        let held = Rc::clone(&host);
        let mut state = PresetState::<SwatchKey>::default();
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = held.borrow().clone();
            let _ = PaintChip::new("Fill", Bind::bound(&mut paint), Srgba::BLACK)
                .none_allowed(allowed)
                .swatches(&groups, Bind::bound(&mut state))
                .show(ui);
            *held.borrow_mut() = paint;
        });
        fixture.room(egui::vec2(480.0, 720.0)).settle();
        let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(fixture.tree().focused_key(), chip.node, "Tab focuses the chip");
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        let red = fixture.by_label("Red, #ff0000").expect("the list shows the color swatch");
        let none = fixture.by_label(&format!("{none_name}, No Color"));
        assert_eq!(none.is_some(), allowed, "No Color {allowed}: the list shows the None swatch only where No Color is offered");
        if let Some(none) = none {
            fixture.access(AccessActionKind::Focus, &none).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert!(matches!(*host.borrow(), Paint::None), "picking the None swatch sets No Color: {:?}", host.borrow());
            assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "picking the None swatch closes the popover");
            assert_eq!(fixture.tree().focused_key(), chip.node, "closing the popover returns focus to the chip");
        } else {
            fixture.access(AccessActionKind::Focus, &red).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(*host.borrow(), Paint::Solid(Srgba::rgb(1.0, 0.0, 0.0)), "picking the visible Red swatch sets red");
        }
    }
}

/// The popover of a No Color chip lists the recent colors and the swatches, and picking one sets that color and keeps
/// the popover open with the focus in it (photocraft#33937).
#[trial]
fn a_no_color_chip_offers_the_recent_colors_and_swatches() {
    use craft_color_ui::palette::{SwatchColor, SwatchEntry, SwatchGroup};
    use craft_color_ui::ui::SwatchKey;
    use craft_ui::patterns::presets::PresetState;
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    for (pick, expected) in [("Red, #ff0000", Srgba::rgb(1.0, 0.0, 0.0)), ("#0000ff", Srgba::rgb(0.0, 0.0, 1.0))] {
        let groups = vec![SwatchGroup { name: String::new(), entries: vec![SwatchEntry::new("Red", SwatchColor::Rgb([1.0, 0.0, 0.0]))] }];
        let host = Rc::new(RefCell::new(Paint::None));
        let held = Rc::clone(&host);
        let mut state = PresetState::<SwatchKey>::default();
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = held.borrow().clone();
            let _ = PaintChip::new("Stroke", Bind::bound(&mut paint), Srgba::WHITE)
                .recent(&[Srgba::rgb(0.0, 0.0, 1.0)])
                .swatches(&groups, Bind::bound(&mut state))
                .show(ui);
            *held.borrow_mut() = paint;
        });
        fixture.room(egui::vec2(480.0, 720.0)).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        let cell = fixture.by_label(pick).unwrap_or_else(|| panic!("the No Color page lists {pick}"));
        fixture.access(AccessActionKind::Focus, &cell).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*host.borrow(), Paint::Solid(expected), "picking {pick} sets its color");
        assert!(!fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the popover stays open");
        // The chip and its popover are all there is: focus on neither the root nor the chip is in the popover.
        let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well");
        let focused = fixture.tree().focused_key();
        assert!(Some(focused) != fixture.tree().root_key() && focused != chip.node, "the focus stays in the popover");
    }
}

/// A None swatch pick leaves the popover open if the binding refuses No Color or substitutes a solid paint.
#[trial]
fn a_none_swatch_pick_keeps_the_popover_open_when_the_binding_requires_a_solid() {
    use craft_color_ui::palette::{SwatchEntry, SwatchGroup, SwatchPaint};
    use craft_color_ui::ui::SwatchKey;
    use craft_ui::contract::Validity;
    use craft_ui::patterns::presets::PresetState;
    use craft_ui::runtime::env::Message;
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    for fix_none in [false, true] {
        let groups = vec![SwatchGroup { name: String::new(), entries: vec![SwatchEntry::with_paint("Knockout", SwatchPaint::None)] }];
        let host = Rc::new(RefCell::new(Paint::Solid(Srgba::WHITE)));
        let held = Rc::clone(&host);
        let refused = Rc::new(Cell::new(false));
        let seen = Rc::clone(&refused);
        let mut state = PresetState::<SwatchKey>::default();
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = held.borrow().clone();
            let binding = Bind::bound(&mut paint).check_with(fix_none, |fix_none, paint| match paint {
                Paint::None if *fix_none => Validity::Fix(Paint::Solid(Srgba::BLACK)),
                Paint::None => Validity::Refuse(Message::new("A fill is required")),
                _ => Validity::Ok,
            });
            let out = PaintChip::new("Fill", binding, Srgba::BLACK).swatches(&groups, Bind::bound(&mut state)).show(ui);
            seen.set(seen.get() || matches!(out.edit.validity, Validity::Refuse(_)));
            *held.borrow_mut() = paint;
        });
        fixture.room(egui::vec2(480.0, 720.0)).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        let none = fixture.by_label("Knockout, No Color").expect("the list shows the None swatch");
        fixture.access(AccessActionKind::Focus, &none).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(refused.get(), !fix_none, "the chip reports whether the binding refused the pick");
        let expected = if fix_none { Srgba::BLACK } else { Srgba::WHITE };
        assert_eq!(*host.borrow(), Paint::Solid(expected), "the chip keeps the paint chosen by the binding");
        assert!(!fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the popover's kind switch still shows");
    }
}

/// A None swatch pick that the binding accepts with a warning lands No Color, closes the popover and returns focus
/// to the chip.
#[trial]
fn a_none_swatch_pick_closes_the_popover_when_the_binding_warns() {
    use craft_color_ui::palette::{SwatchEntry, SwatchGroup, SwatchPaint};
    use craft_color_ui::ui::SwatchKey;
    use craft_ui::contract::Validity;
    use craft_ui::patterns::presets::PresetState;
    use craft_ui::runtime::env::Message;
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};

    let groups = vec![SwatchGroup { name: String::new(), entries: vec![SwatchEntry::with_paint("Knockout", SwatchPaint::None)] }];
    let host = Rc::new(RefCell::new(Paint::Solid(Srgba::WHITE)));
    let held = Rc::clone(&host);
    let mut state = PresetState::<SwatchKey>::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut paint = held.borrow().clone();
        let binding = Bind::bound(&mut paint).check(|paint| match paint {
            Paint::None => Validity::Warn(Message::new("The fill will be invisible")),
            _ => Validity::Ok,
        });
        let _ = PaintChip::new("Fill", binding, Srgba::BLACK).swatches(&groups, Bind::bound(&mut state)).show(ui);
        *held.borrow_mut() = paint;
    });
    fixture.room(egui::vec2(480.0, 720.0)).settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    let none = fixture.by_label("Knockout, No Color").expect("the list shows the None swatch");
    fixture.access(AccessActionKind::Focus, &none).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*host.borrow(), Paint::None, "the warning allows No Color to land");
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "picking the None swatch closes the popover");
    assert_eq!(fixture.tree().focused_key(), chip.node, "closing the popover returns focus to the chip");
}

/// A chip of a mixed paint shows the dash unless `mixed_mark` asks for the question mark, which it draws inside its
/// well.
#[trial]
fn a_mixed_chip_shows_the_mark_it_is_given() {
    for (mark, expected) in [(MixedMark::Dash, 0), (MixedMark::Question, 1)] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = PaintChip::new("Fill", Bind::given(Mixed::<Paint>::Mixed), Srgba::BLACK).popover(false).mixed_mark(mark).show(ui);
        });
        fixture.settle();
        let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well").rect;
        let marks = flat(fixture.frame_shapes())
            .into_iter()
            .filter(|shape| {
                matches!(shape, Shape::Text(text) if text.galley.text() == "?"
                    && chip.contains(Rect::from_min_size(text.pos, text.galley.size()).center()))
            })
            .count();
        assert_eq!(marks, expected, "{mark:?}: the question marks inside the chip");
    }
}
