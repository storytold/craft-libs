//! `BlendPair`: its two controls share a narrow cell in either arrangement, and its opacity edits reach the host.

use craft_layers::ui::blend_pair::{BlendArrangement, BlendPair, BlendPairStyle, BlendPairWords};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::rows::LayerPropertyEdit;
use craft_layers::ui::tree::LayerTree as _;
use craft_ui::contract::{Change, Props as _, Show as _};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A cell narrower than a panel row, so the two controls have little room to share.
const CELL: f32 = 160.0;

/// What the pair belongs to.
const OWNER: &str = "Layer 1";

/// The opacity the layer starts at.
const START: f64 = 80.0;

/// A mode whose name is long enough to elide ("Linear Dodge (Add)").
const LONG_MODE: &str = "linearDodge";

#[trial]
fn both_arrangements_keep_the_mode_and_the_opacity_apart_inside_the_cell() {
    for arrangement in [BlendArrangement::Stacked, BlendArrangement::Inline, BlendArrangement::StackedText] {
        let modes = FakeLayers::sample().blend_modes(false, "normal");
        let opacity = Rc::new(Cell::new(START));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let cell = Rc::new(Cell::new(Rect::NOTHING));
        let mut fixture = Fixture::new({
            let (opacity, edits, cell) = (Rc::clone(&opacity), Rc::clone(&edits), Rc::clone(&cell));
            move |ui| {
                ui.set_width(CELL);
                cell.set(ui.max_rect());
                let out = BlendPair::new(modes.clone(), "normal", opacity.get()).arrangement(arrangement).name(OWNER).show(ui);
                for event in &out.events {
                    if let LayerPropertyEdit::Opacity(edit) = event
                        && let Some(value) = edit.value()
                    {
                        opacity.set(*value);
                    }
                }
                edits.borrow_mut().extend(out.events);
            }
        });
        fixture.settle();
        let cell = cell.get();
        let words = BlendPairWords::default();
        let mode = fixture.by_label(&words.blend_mode_of.fill(&[("owner", OWNER)]).to_string()).expect("the select is named after its owner");
        let field = fixture.by_label(&words.opacity_of.fill(&[("owner", OWNER)]).to_string()).expect("the opacity field is named after its owner");
        let inside = |rect: Rect| rect.min.x >= cell.min.x - 0.5 && rect.max.x <= cell.max.x + 0.5;
        assert!(
            inside(mode.rect) && inside(field.rect),
            "{arrangement:?}: both controls stay in the cell {cell:?}: {:?}, {:?}",
            mode.rect,
            field.rect
        );
        assert!(!mode.rect.intersect(field.rect).is_positive(), "{arrangement:?}: the controls do not overlap: {:?}, {:?}", mode.rect, field.rect);
        match arrangement {
            BlendArrangement::Stacked | BlendArrangement::StackedText => {
                assert!(mode.rect.max.y <= field.rect.min.y + 0.5, "{arrangement:?}: the select sits above the field")
            }
            _ => assert!(mode.rect.max.x <= field.rect.min.x + 0.5, "the select sits before the field"),
        }

        // A click into the field's text, then an arrow step: a typed-kind `Set` the host applies.
        fixture.click_at(field.rect.left_center() + vec2(field.rect.height() / 2.0, 0.0));
        fixture.key(Key::ArrowUp, Modifiers::NONE);
        fixture.idle(2);
        let seen = edits.borrow();
        assert!(seen.iter().any(|edit| matches!(edit, LayerPropertyEdit::Opacity(_))), "{arrangement:?}: the step is an opacity edit: {seen:?}");
        assert!(
            !seen.iter().any(|edit| matches!(edit, LayerPropertyEdit::Blend(_))),
            "{arrangement:?}: the field's step leaves the mode alone: {seen:?}"
        );
        assert!(opacity.get() > START, "{arrangement:?}: the step raises the opacity: {}", opacity.get());
    }
}

/// Under a right-to-left interface an inline pair shows its field left of its select and a stacked one its field at the
/// right edge; a pair that keeps its axis left to right (`ltr_axis`) shows the select first, and the stacked field at
/// the left edge.
#[trial]
fn a_pair_places_its_controls_along_its_own_axis() {
    let words = BlendPairWords::default();
    for (arrangement, kept) in [BlendArrangement::Inline, BlendArrangement::Stacked].into_iter().flat_map(|at| [(at, false), (at, true)]) {
        let modes = FakeLayers::sample().blend_modes(false, "normal");
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(CELL);
            let pair = BlendPair::new(modes.clone(), "normal", START).arrangement(arrangement).name(OWNER);
            let _ = if kept { pair.ltr_axis() } else { pair }.show(ui);
        });
        fixture.direction(Direction::Rtl).settle();
        let mode = fixture.by_label(&words.blend_mode_of.fill(&[("owner", OWNER)]).to_string()).expect("the select").rect;
        let field = fixture.by_label(&words.opacity_of.fill(&[("owner", OWNER)]).to_string()).expect("the opacity field").rect;
        let (left, right) = match arrangement {
            // The select fills the cell, so the field stands toward one of its edges.
            BlendArrangement::Stacked => (field, mode),
            _ => (mode, field),
        };
        let (left, right) = if kept { (left, right) } else { (right, left) };
        assert!(left.center().x + 1.0 < right.center().x, "{arrangement:?}, kept: {kept}: the select at {mode:?}, the field at {field:?}");
    }
}

/// A stacked-text pair is a narrow column at the cell's end: its mode and its percent are each as wide as their text,
/// narrower than a stacked pair's boxes that fill the cell, and both end at the cell's end edge, so a row's name keeps
/// the rest of the row.
#[trial]
fn a_stacked_text_pair_is_a_narrow_column_at_the_cells_end() {
    let words = BlendPairWords::default();
    let spans = |arrangement: BlendArrangement| {
        let modes = FakeLayers::sample().blend_modes(false, "normal");
        let cell = Rc::new(Cell::new(Rect::NOTHING));
        let mut fixture = Fixture::new({
            let cell = Rc::clone(&cell);
            move |ui| {
                ui.set_width(CELL);
                cell.set(ui.max_rect());
                let _ = BlendPair::new(modes.clone(), "normal", START).arrangement(arrangement).name(OWNER).show(ui);
            }
        });
        fixture.settle();
        let mode = fixture.by_label(&words.blend_mode_of.fill(&[("owner", OWNER)]).to_string()).expect("the select").rect;
        let field = fixture.by_label(&words.opacity_of.fill(&[("owner", OWNER)]).to_string()).expect("the field").rect;
        (mode, field, cell.get())
    };
    let (boxed, _, _) = spans(BlendArrangement::Stacked);
    let (mode, field, cell) = spans(BlendArrangement::StackedText);

    assert!(mode.width() < boxed.width() - 0.5, "the mode is as wide as its text {mode:?}, not the cell's box {boxed:?}");
    assert!(field.width() < cell.width() - 0.5, "the percent is as wide as its text {field:?}, inside {cell:?}");
    let ends = |rect: Rect| (rect.max.x - cell.max.x).abs() <= 0.5;
    assert!(ends(mode) && ends(field), "both lines end at the cell's end edge {cell:?}: {mode:?}, {field:?}");
}

/// In a normal layer row the two full-height fields would extend into both adjacent rows.
#[trial]
fn a_stacked_text_pair_stays_inside_a_layer_row() {
    use craft_layers::ui::panel::LayersPanel;
    use craft_layers::ui::tree::{LayerInfo, LayerKind};
    use craft_ui::contract::{Role, Tracked};

    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new(OWNER, LayerKind::Pixel), false);
    let modes = tree.blend_modes(false, "normal");
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree)
            .trailing(|_, _| Some(BlendPair::new(modes.clone(), "normal", START).arrangement(BlendArrangement::StackedText).name(OWNER)), |_, _| {})
            .show(ui);
    });
    fixture.room(egui::vec2(320.0, 360.0)).settle();
    let row = fixture.by_role(Role::TREE_ITEM).first().expect("a layer row").rect;
    let words = BlendPairWords::default();
    let mode = fixture.by_label(&words.blend_mode_of.fill(&[("owner", OWNER)]).to_string()).expect("the select").rect;
    let field = fixture.by_label(&words.opacity_of.fill(&[("owner", OWNER)]).to_string()).expect("the field").rect;
    assert!(row.expand(0.5).contains_rect(mode.union(field)), "both controls fit in {row:?}: {mode:?} {field:?}");
    assert!(mode.bottom() <= field.top(), "the select and field stay apart");
}

/// An inline pair a panel's rows host as a cell that drops first narrows toward its least before it drops: across
/// panel widths, some width shows the pair narrower than at a wide panel, inside its row, its two controls apart. The
/// pair shows a mode with a long name, which its select can elide; a short one is already at its least.
#[trial]
fn an_inline_pair_in_a_drops_first_cell_narrows_before_it_drops() {
    use craft_layers::ui::panel::{LayersPanel, TrailingFit};
    use craft_layers::ui::tree::{LayerInfo, LayerKind};
    use craft_ui::contract::{Role, Tracked};

    let words = BlendPairWords::default();
    let (mode_name, field_name) = (words.blend_mode_of.fill(&[("owner", OWNER)]).to_string(), words.opacity_of.fill(&[("owner", OWNER)]).to_string());
    // The pair's span and its row at a panel `width` wide, while the row shows it.
    let shown = |width: f32| {
        let mut tree = FakeLayers::default();
        tree.add(None, LayerInfo::new(OWNER, LayerKind::Pixel), false);
        let modes = tree.blend_modes(false, LONG_MODE);
        let tree = Tracked::new(tree);
        let mut fixture = Fixture::new(move |ui| {
            let cell = |row: &craft_layers::ui::tree::LayerRowKey<u32>, _: &LayerInfo| {
                row.is_layer().then(|| BlendPair::new(modes.clone(), LONG_MODE, START).arrangement(BlendArrangement::Inline).name(OWNER))
            };
            let _ = LayersPanel::new(&tree).trailing(cell, |_, _| {}).trailing_fit(TrailingFit::DropsFirst).show(ui);
        });
        fixture.room(egui::vec2(width, 300.0)).settle();
        let row = fixture.by_role(Role::TREE_ITEM).first().map(|row| row.rect).expect("the layer's row");
        let mode = fixture.by_label(&mode_name).map(|mode| mode.rect);
        let field = fixture.by_label(&field_name).map(|field| field.rect);
        (mode.zip(field), row)
    };
    let (wide, _) = shown(700.0);
    let (wide_mode, wide_field) = wide.expect("a wide panel shows the pair");
    let wide_span = wide_mode.union(wide_field).width();
    let mut narrowed = false;
    for width in (8..=34).rev().map(|step| step as f32 * 20.0) {
        let (pair, row) = shown(width);
        let Some((mode, field)) = pair else { continue };
        let span = mode.union(field);
        assert!(span.min.x >= row.min.x - 0.5 && span.max.x <= row.max.x + 0.5, "at {width}: the pair stays in its row: {span:?} in {row:?}");
        assert!(!mode.intersect(field).is_positive(), "at {width}: the controls do not overlap: {mode:?}, {field:?}");
        narrowed |= span.width() < wide_span - 0.5;
    }
    assert!(narrowed, "some panel width shows the pair narrowed from its {wide_span} rather than dropped or whole");
    let (gone, _) = shown(160.0);
    assert!(gone.is_none(), "a panel too narrow for the pair at its least drops it");
}

/// The name of the effect whose row hosts an inline pair.
const EFFECT: &str = "Effect A";

/// The inline pair's select and field, the effect row they sit in and the node named after the effect, in a Layers
/// panel `panel` wide whose one layer shows its effect stack with one effect.
fn effect_row_pair(panel: f32) -> (Option<(Rect, Rect)>, Option<Rect>, Option<Rect>) {
    use craft_layers::ui::mock::sub_row;
    use craft_layers::ui::panel::{LayersPanel, TrailingFit};
    use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerRowKey, SubRow, SubRows};
    use craft_ui::contract::{Role, Tracked};

    let mut tree = FakeLayers::default();
    let mut info = LayerInfo::new(OWNER, LayerKind::Pixel);
    info.has_effects = true;
    let layer = tree.add(None, info, false);
    tree.layer_mut(layer).effects_open = true;
    tree.layer_mut(layer).effects = Some(SubRows::new(SubRow::new("Effects"), vec![sub_row(EFFECT)]));
    let modes = tree.blend_modes(false, "normal");
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let cell = |row: &LayerRowKey<u32>, _: &LayerInfo| {
            matches!(row, LayerRowKey::Effects(_, Some(_)))
                .then(|| BlendPair::new(modes.clone(), "normal", START).arrangement(BlendArrangement::Inline).name(EFFECT))
        };
        let _ = LayersPanel::new(&tree).trailing(cell, |_, _| {}).trailing_fit(TrailingFit::DropsFirst).show(ui);
    });
    fixture.room(egui::vec2(panel, 300.0)).settle();
    let words = BlendPairWords::default();
    let mode = fixture.by_label(&words.blend_mode_of.fill(&[("owner", EFFECT)]).to_string()).map(|mode| mode.rect);
    let field = fixture.by_label(&words.opacity_of.fill(&[("owner", EFFECT)]).to_string()).map(|field| field.rect);
    let pair = mode.zip(field);
    let row = pair.and_then(|(mode, _)| fixture.by_role(Role::TREE_ITEM).into_iter().map(|row| row.rect).find(|row| row.contains(mode.center())));
    let name = fixture.by_label(EFFECT).map(|name| name.rect);
    (pair, row, name)
}

/// An effect row no wider than a 294 pt panel keeps its inline pair whole beside its name, as the panel drops the
/// pair first for the name: the inline field is a plain drag field and the effect row lets its name narrow first. The
/// pair is as wide as its text, so it stays in the row's end half and the row's middle is on the name.
#[trial]
fn an_effect_row_of_a_narrow_panel_keeps_its_inline_pair() {
    const PANEL: f32 = 294.0;

    let (pair, row, name) = effect_row_pair(PANEL);
    let Some((mode, field)) = pair else {
        panic!("the effect row keeps its blend mode select and its opacity field: {pair:?}");
    };
    let row = row.expect("the pair sits in the effect's row");
    assert!(row.width() <= PANEL + 0.5, "the effect row is no wider than the panel: {row:?}");
    let span = mode.union(field);
    assert!(span.min.x >= row.min.x - 0.5 && span.max.x <= row.max.x + 0.5, "the pair stays in its row: {span:?} in {row:?}");
    assert!(mode.max.x <= field.min.x + 0.5, "the select sits before the field, apart from it: {mode:?}, {field:?}");
    assert!(mode.min.x > row.min.x + 0.5, "the name keeps room before the pair: {mode:?} in {row:?}");
    // A press on the row's middle selects the effect rather than opening its blend mode select.
    assert!(span.min.x > row.center().x + 0.5, "the pair stays in the row's end half, clear of its middle: {span:?} in {row:?}");
    let name = name.expect("the effect row is named after the effect");
    assert!(name.intersects(row), "the effect's name shows in its row: {name:?} in {row:?}");
}

/// The inline pair asks for its own width, not the row's room: a wider panel gives an effect row's extra width to its
/// name, and the pair keeps its span.
#[trial]
fn a_wider_panel_gives_an_effect_rows_extra_width_to_its_name() {
    let at = |panel: f32| {
        let (pair, row, _) = effect_row_pair(panel);
        let (mode, field) = pair.unwrap_or_else(|| panic!("at {panel}: the effect row shows its pair"));
        let row = row.unwrap_or_else(|| panic!("at {panel}: the pair sits in the effect's row"));
        (mode.union(field).width(), mode.min.x - row.min.x)
    };
    let (narrow_span, narrow_name) = at(360.0);
    let (wide_span, wide_name) = at(700.0);
    assert!(wide_span <= narrow_span + 0.5, "the pair keeps its span in a wider panel: {wide_span} against {narrow_span}");
    assert!(wide_name > narrow_name + 0.5, "the name's room before the pair grows with the panel: {wide_name} against {narrow_name}");
}

/// Further apart and further in from the cell's edges than the shared look.
static ROOMY: Adjust<BlendPairStyle> = Adjust::new("test.roomy-pair", |style, _| {
    style.metrics.gap += 20.0;
    style.metrics.padding.top += 10.0;
});

#[trial]
fn the_pairs_padding_and_gap_move_its_controls() {
    let places = |adjusted: bool| {
        let modes = FakeLayers::sample().blend_modes(false, "normal");
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(CELL);
            let pair = BlendPair::new(modes.clone(), "normal", START).name(OWNER);
            let _ = if adjusted { pair.adjust(&ROOMY).show(ui) } else { pair.show(ui) };
        });
        fixture.settle();
        let words = BlendPairWords::default();
        let names = [words.blend_mode_of.fill(&[("owner", OWNER)]).to_string(), words.opacity_of.fill(&[("owner", OWNER)]).to_string()];
        names.map(|name| fixture.by_label(&name).expect("the control is shown").rect)
    };
    let ([mode, field], [low, lower]) = (places(false), places(true));
    assert!((low.top() - mode.top() - 10.0).abs() < 1.0, "the padding moves the select down: {mode:?} then {low:?}");
    let (gap, wide) = (field.top() - mode.bottom(), lower.top() - low.bottom());
    assert!((wide - gap - 20.0).abs() < 1.0, "the gap between the two grows: {gap} then {wide}");
}

/// Opens the pair's mode list as tall as its modes.
const EVERY_MODE: Change<Select<'static, String>> = Select::change("test.every-mode", |select, _| select.lists_every_option());

/// How many mode names the pair's open list paints, with or without the change around the pair.
fn listed_modes(changed: bool) -> usize {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(CELL);
        let pair = |ui: &mut egui::Ui| drop(BlendPair::new(modes.clone(), "normal", START).name(OWNER).show(ui));
        if changed {
            with_env(ui, |scope| _ = scope.change(&EVERY_MODE), pair);
        } else {
            pair(ui);
        }
    });
    fixture.window(vec2(500.0, 1400.0)).settle();
    let name = BlendPairWords::default().blend_mode_of.fill(&[("owner", OWNER)]).to_string();
    let select = fixture.by_label(&name).expect("the select is named after its owner");
    fixture.click(&select);
    fixture.settle();
    fixture.texts().len()
}

/// `BlendPair` builds its select itself and has no option for the length of its list.
#[trial]
fn an_app_changes_an_option_of_the_select_a_blend_pair_builds() {
    let (shared, changed) = (listed_modes(false), listed_modes(true));
    assert!(changed > shared, "the list shows more of its modes: {changed} against {shared}");
}
