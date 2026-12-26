//! designcraft#3813: `ZoomField::presets` adds a presets dropdown to the shared zoom field (chevron click and
//! Alt+Down, formatted in the env's zoom format, clamped to the zoom scheme, compatible with `status_bar` and
//! `stepper`), and `ZoomField::edit_target` discards an uncommitted draft when switching views or documents.

use craft_behavior::canvas::zoom::{self, ZoomFloor};
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use craft_host::{AppInfo, Host};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{ZoomField, ZoomScale};
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The document the field zooms, in document units.
const DOCUMENT: Size = Size::new(2000.0, 1500.0);

/// The field's label.
const ZOOM: &str = "Zoom";

/// Preset zoom percentages, including a fractional entry and a multi-digit entry.
const PRESETS: &[f64] = &[5.0, 12.5, 25.0, 50.0, 75.0, 100.0, 200.0, 400.0, 800.0, 1600.0];

/// A host whose locale writes the decimal separator as a comma.
fn decimal_comma() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("de"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// Clicking the Presets chevron opens the locale-formatted zoom list and picking a row updates the view without moving
/// its centre; presets outside the scheme range clamp cleanly.
#[trial]
fn picking_a_preset_updates_the_view_and_formats_for_the_locale() {
    let scheme = ZoomScheme::new(&[0.05, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0], ZoomFloor::Fixed(0.05), 40.0);
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let centre = Point::new(1000.0, 750.0);

    for (comma, fractional_label) in [(false, "12.5%"), (true, "12,5%")] {
        let view = Rc::new(Cell::new(CanvasView::new(canvas, centre, 1.0)));
        let invalid = Rc::new(Cell::new(false));
        let (app, bad) = (view.clone(), invalid.clone());
        let mut fixture = Fixture::new(move |ui| {
            let out = ZoomField::new(ZOOM, Some(app.get()), DOCUMENT)
                .scale(ZoomScale::Points)
                .presets(&[f64::NAN, -5.0, 0.0, 5.0, 12.5, 100.0, 200.0, 9999.0])
                .show(ui);
            if let Some(committed) = out.view.committed() {
                app.set(*committed);
            }
            if out.invalid_zoom.is_some() {
                bad.set(true);
            }
        });
        fixture.root_value(scheme);
        if comma {
            fixture.host(decimal_comma());
        }
        fixture.room(Vec2::new(600.0, 400.0)).settle();

        let chevron = fixture.by_label("Presets").expect("the presets chevron");
        fixture.click(&chevron).settle();
        let row = fixture.by_label(fractional_label).expect("locale-formatted fractional preset");
        fixture.click(&row).settle();

        let after = view.get();
        assert!((after.zoom - 0.125).abs() < 1e-6, "picked {fractional_label}: zoom {}", after.zoom);
        assert!((after.to_doc(canvas.center()) - centre).hypot() < 1e-6, "centre must stay put");
        assert!(!invalid.get(), "picking a preset must not report invalid_zoom");

        // A preset beyond the scheme's maximum clamps cleanly to the scheme's top (4000%).
        let chevron = fixture.by_label("Presets").expect("the presets chevron");
        fixture.click(&chevron).settle();
        let high = fixture.by_label("9999%").expect("high preset row");
        fixture.click(&high).settle();
        assert!((view.get().zoom - 40.0).abs() < 1e-6, "out-of-range preset clamps to scheme max: {}", view.get().zoom);
        assert!(!invalid.get(), "clamped preset pick does not report invalid_zoom");
    }
}

/// Alt+Down opens the presets dropdown from the keyboard, ArrowDown + Enter selects the next preset, and Escape closes
/// it without changing the zoom.
#[trial]
fn keyboard_alt_down_opens_presets_and_escape_closes_without_applying() {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0)));
    let app = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = ZoomField::new(ZOOM, Some(app.get()), DOCUMENT).scale(ZoomScale::Points).presets(PRESETS).show(ui);
        if let Some(committed) = out.view.committed() {
            app.set(*committed);
        }
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();

    // Focus the field via Tab and open presets with Alt+Down.
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(fixture.focused_stop().is_some(), "Tab focuses the zoom field");
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("200%").is_some(), "Alt+Down opens presets dropdown");

    // 100% is active, so ArrowDown + Enter selects 200%.
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!((view.get().zoom - 2.0).abs() < 1e-6, "ArrowDown + Enter selects 200%: {}", view.get().zoom);

    // Reopen and press Escape: dropdown closes and zoom stays at 200%.
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("200%").is_some(), "Alt+Down reopens presets dropdown");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("200%").is_none(), "Escape closes presets dropdown");
    assert!((view.get().zoom - 2.0).abs() < 1e-6, "Escape keeps zoom unchanged: {}", view.get().zoom);

    // Clicking the field text focuses without opening the presets dropdown.
    let field = fixture.by_label(ZOOM).expect("the zoom field");
    let chevron = fixture.by_label("Presets").expect("the presets chevron");
    let text_area = Pos2::new((field.rect.min.x + chevron.rect.min.x) * 0.5, field.rect.center().y);
    fixture.click_at(text_area).settle();
    assert!(fixture.by_label("200%").is_none(), "clicking the zoom number must not open presets");
}

/// In `status_bar()` mode with `stepper(true)` and `presets`, the value and chevron fit without clipping and ArrowUp
/// still steps along the zoom scheme's rungs rather than by 1%. Empty or non-positive preset lists show no chevron.
#[trial]
fn status_bar_and_stepper_work_with_presets() {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0)));
    let pixels_per_point = Rc::new(Cell::new(1.0f32));
    let (app, scale) = (view.clone(), pixels_per_point.clone());
    let mut fixture = Fixture::new(move |ui| {
        scale.set(Env::of(ui).scale.0);
        Bar::new("Status", BarKind::Status).show(ui, |ui, _| {
            let out = ZoomField::new(ZOOM, Some(app.get()), DOCUMENT).status_bar().stepper(true).presets(PRESETS).show(ui);
            if let Some(landed) = out.view.landed() {
                app.set(*landed);
            }
        });
    });
    fixture.room(Vec2::new(600.0, 200.0)).settle();

    let field = fixture.by_label(ZOOM).expect("the status zoom field");
    let chevron = fixture.by_label("Presets").expect("the presets chevron");
    assert!(field.rect.contains_rect(chevron.rect), "chevron {:?} sits inside field {:?}", chevron.rect, field.rect);
    let shown = fixture.texts().iter().find(|run| run.text == "100%").expect("100% text");
    assert!(!shown.elided && shown.clip.contains_rect(shown.rect), "100% must not clip: {shown:?}");

    // ArrowUp steps along ZoomScheme rungs (from 100% to 200% in PHOTOSHOP), not by a flat 1%.
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let stepped = zoom::device(&view.get(), pixels_per_point.get()) * 100.0;
    assert!(stepped > 105.0, "ArrowUp must step along zoom rungs, got {stepped}%");

    // Empty or invalid-only presets produce no chevron.
    for empty in [&[][..], &[f64::NAN, f64::INFINITY, -10.0, 0.0][..]] {
        let mut fixture = Fixture::new(move |ui| {
            ZoomField::new(ZOOM, Some(CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0)), DOCUMENT).presets(empty).show(ui);
        });
        fixture.settle();
        assert!(fixture.by_label("Presets").is_none(), "no chevron for empty/invalid presets {empty:?}");
    }
}

/// Changing `edit_target` discards an uncommitted zoom draft even when both targets share the same zoom, so a later
/// Enter does not apply the previous document's draft to the newly active document.
#[trial]
fn edit_target_discards_uncommitted_draft_across_targets() {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let target = Rc::new(Cell::new(1u64));
    let zooms = Rc::new(Cell::new([1.0f64, 1.0f64]));
    let (active, held) = (target.clone(), zooms.clone());
    let mut fixture = Fixture::new(move |ui| {
        let idx = usize::from(active.get() == 2);
        let cur = held.get()[idx];
        let view = CanvasView::new(canvas, Point::new(1000.0, 750.0), cur);
        let out = ZoomField::new(ZOOM, Some(view), DOCUMENT).scale(ZoomScale::Points).presets(PRESETS).edit_target(active.get()).show(ui);
        if let Some(committed) = out.view.committed() {
            let mut next = held.get();
            next[idx] = committed.zoom;
            held.set(next);
        }
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();

    // Start typing a draft on target 1 without committing.
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.type_text("250");
    fixture.settle();

    // Switch to target 2 (also at 100%) and press Enter: target 2 must stay at 100%.
    target.set(2);
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!((zooms.get()[0] - 1.0).abs() < 1e-6, "target 1 must remain uncommitted: {:?}", zooms.get());
    assert!((zooms.get()[1] - 1.0).abs() < 1e-6, "target 2 must not receive target 1's draft: {:?}", zooms.get());
}

/// Selecting a preset clears an uncommitted typed draft (such as `5/2`) even when the chosen preset equals the
/// current zoom, so a subsequent Enter or blur cannot apply the stale draft.
#[trial]
fn picking_the_current_zoom_preset_clears_a_typed_draft() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::layout_components::Row;

    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0)));
    let field_id = Rc::new(Cell::new(egui::Id::NULL));
    let (app, seen_id) = (view.clone(), field_id.clone());
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            let out = ZoomField::new(ZOOM, Some(app.get()), DOCUMENT).scale(ZoomScale::Points).presets(PRESETS).show(ui);
            seen_id.set(out.response.id);
            if let Some(landed) = out.view.landed() {
                app.set(*landed);
            }
            let _ = Button::new("Other").show(ui);
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();

    // Type an uncommitted ratio draft `5/2` (250%) while zoom is 100%, then pick `100%` via pointer.
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.type_text("5/2");
    fixture.settle();
    let shown = |f: &Fixture| f.tree().value(field_id.get()).unwrap_or_default().to_owned();
    assert!(shown(&fixture).contains("5/2"), "ratio draft is visible before picking preset, got {:?}", shown(&fixture));
    assert!((view.get().zoom - 1.0).abs() < 1e-6, "ratio draft stays uncommitted while typing");

    let chevron = fixture.by_label("Presets").expect("the presets chevron");
    fixture.click(&chevron).settle();
    let same = fixture.by_label("100%").expect("the 100% preset row");
    fixture.click(&same).settle();
    assert!(shown(&fixture).contains("100") && !shown(&fixture).contains("5/2"), "picking 100% clears the typed draft, got {:?}", shown(&fixture));
    assert!((view.get().zoom - 1.0).abs() < 1e-6, "zoom stays at 100%");

    // Neither Enter nor clicking away may apply the cleared `5/2` draft.
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!((view.get().zoom - 1.0).abs() < 1e-6, "Enter after picking 100% must not apply stale draft: {}", view.get().zoom);
    let other = fixture.by_label("Other").expect("the button beside the field");
    fixture.click(&other).settle();
    assert!((view.get().zoom - 1.0).abs() < 1e-6, "blur after picking 100% must not apply stale draft: {}", view.get().zoom);

    // Same check via keyboard Alt+Down + Enter (100% is active), followed by picking a different preset (200%).
    let field = fixture.by_label(ZOOM).expect("the zoom field");
    let chevron = fixture.by_label("Presets").expect("the presets chevron");
    let text_area = Pos2::new((field.rect.min.x + chevron.rect.min.x) * 0.5, field.rect.center().y);
    fixture.click_at(text_area).settle();
    fixture.type_text("5/2");
    fixture.settle();
    assert!(shown(&fixture).contains("5/2"), "ratio draft is visible before Alt+Down, got {:?}", shown(&fixture));
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(
        shown(&fixture).contains("100") && !shown(&fixture).contains("5/2"),
        "keyboard pick of 100% clears the typed draft, got {:?}",
        shown(&fixture)
    );
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!((view.get().zoom - 1.0).abs() < 1e-6, "Enter after keyboard pick of 100% keeps 100%: {}", view.get().zoom);

    fixture.key(Key::A, Modifiers::COMMAND).type_text("5/2").settle();
    let chevron = fixture.by_label("Presets").expect("the presets chevron");
    fixture.click(&chevron).settle();
    let two_hundred = fixture.by_label("200%").expect("the 200% preset row");
    fixture.click(&two_hundred).settle();
    assert!(shown(&fixture).contains("200") && !shown(&fixture).contains("5/2"), "picking 200% clears the typed draft, got {:?}", shown(&fixture));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!((view.get().zoom - 2.0).abs() < 1e-6, "picking 200% over draft sets and keeps 200%: {}", view.get().zoom);
}
