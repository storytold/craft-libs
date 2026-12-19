//! Host availability is independent of the layer's stored values and the panel body.

use craft_behavior::EditEvent;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::rows::{BlendRows, LayerPropertyEdit};
use craft_layers::ui::tree::{LayerProperties, LayerTree as _};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, focus::AccessActionKind, trial};
use egui::{Color32, Key, Modifiers, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Room for the unchanged header and sample layer rows.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

fn disabled(fixture: &Fixture, name: &str) -> bool {
    fixture.tree().is_disabled_key(fixture.by_label(name).expect("the named control is present").node)
}

fn enter(fixture: &mut Fixture, name: &str, value: &str) {
    let field = fixture.by_label(name).expect("the named field is present");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(value).key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn fill_can_be_disabled_while_blend_opacity_and_locks_remain_editable() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("multiply");
    properties.opacity = 80.0;
    properties.fill = 65.0;
    let available = Rc::new(Cell::new(false));
    let policy = Rc::clone(&available);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(PANEL.x);
        seen.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).fill_enabled(policy.get()).show(ui).events);
    });
    fixture.room(PANEL).settle();
    assert!(disabled(&fixture, "Fill"));
    for name in ["Blend Mode", "Opacity", "Lock all"] {
        assert!(!disabled(&fixture, name), "{name} stays editable");
    }
    assert!(fixture.texts().iter().any(|run| run.text.starts_with("65")), "the stored Fill remains visible");
    enter(&mut fixture, "Fill", "30");
    assert!(events.borrow().is_empty(), "disabled Fill sends no edits");
    enter(&mut fixture, "Opacity", "30");
    assert!(events.borrow().iter().any(|edit| matches!(edit, LayerPropertyEdit::Opacity(EditEvent::Set { after, .. }) if *after == 30.0)));
    events.borrow_mut().clear();
    let blend = fixture.by_label("Blend Mode").unwrap();
    fixture.access(AccessActionKind::Focus, &blend).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), blend.node);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(events.borrow().iter().any(|edit| matches!(edit, LayerPropertyEdit::Blend(_))));
    events.borrow_mut().clear();
    let lock = fixture.by_label("Lock all").unwrap();
    fixture.click(&lock).settle();
    assert!(events.borrow().iter().any(|edit| matches!(edit, LayerPropertyEdit::Lock { .. })));
    events.borrow_mut().clear();
    available.set(true);
    fixture.settle();
    assert!(!disabled(&fixture, "Fill"));
    enter(&mut fixture, "Fill", "40");
    assert!(events.borrow().iter().any(|edit| matches!(edit, LayerPropertyEdit::Fill(EditEvent::Set { after, .. }) if *after == 40.0)));
}

/// Nontransparent glyph ink of the Lock caption, excluding icons and other captions.
fn lock_ink(fixture: &mut Fixture) -> (Rect, Vec<Color32>) {
    let rect = fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == "Lock").expect("the Lock caption is painted").rect;
    let mut ink: Vec<_> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text().trim_end_matches(':') == "Lock" && rect.contains(text.visual_bounding_rect().center()) => {
                Some(text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter().map(|vertex| vertex.color)).collect::<Vec<_>>())
            }
            _ => None,
        })
        .flatten()
        .filter(|color| color.a() > 0)
        .collect();
    ink.sort_by_key(|color| color.to_array());
    ink.dedup();
    (rect, ink)
}

#[trial]
fn the_host_lock_gate_greys_the_caption_without_moving_or_disabling_fill() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let properties = LayerProperties::new("normal");
    let available = Rc::new(Cell::new(true));
    let policy = Rc::clone(&available);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(PANEL.x);
        seen.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).lock_buttons_enabled(policy.get()).show(ui).events);
    });
    fixture.room(PANEL).settle();
    let (at, enabled_ink) = lock_ink(&mut fixture);
    assert!(!enabled_ink.is_empty());
    let fill_rect = fixture.by_label("Fill").unwrap().rect;
    available.set(false);
    fixture.settle();
    let (disabled_at, disabled_ink) = lock_ink(&mut fixture);
    assert_eq!(at, disabled_at, "greying the caption does not relayout the header");
    assert!(!disabled_ink.is_empty());
    assert_ne!(enabled_ink, disabled_ink, "the caption paints its disabled state");
    assert_eq!(fill_rect, fixture.by_label("Fill").unwrap().rect);
    assert!(!disabled(&fixture, "Fill"));
    for name in
        ["Lock transparent pixels", "Lock image pixels", "Lock position", "Prevent auto-nesting in and out of Artboards and Frames", "Lock all"]
    {
        assert!(disabled(&fixture, name), "{name} exposes disabled state");
        let button = fixture.by_label(name).unwrap();
        fixture.click(&button).settle();
    }
    assert!(events.borrow().is_empty());
    let lock = fixture.by_label("Lock all").unwrap();
    fixture.access(AccessActionKind::Focus, &lock).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), lock.node, "a disabled lock keeps its explanatory focus stop");
    fixture.key(Key::Space, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert!(events.borrow().is_empty(), "focused disabled locks refuse keyboard activation");
    fixture.frame(vec![craft_ui::testing::pointer::moved(lock.center())]).advance(craft_ui::contract::tooltip::DELAY).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "This control is unavailable"), "the existing disabled reason remains available");
    available.set(true);
    fixture.settle();
    assert_eq!(lock_ink(&mut fixture), (at, enabled_ink));
    let lock = fixture.by_label("Lock all").unwrap();
    fixture.access(AccessActionKind::Focus, &lock).key(Key::Space, Modifiers::NONE).settle();
    assert!(
        events.borrow().iter().any(|edit| matches!(edit, LayerPropertyEdit::Lock { on: true, .. })),
        "the same lock accepts keyboard activation after reenabling"
    );
}

#[trial]
fn changing_only_the_panel_fill_gate_updates_its_memoized_header_in_the_same_frame() {
    let tree = Tracked::new(FakeLayers::sample());
    let available = Rc::new(Cell::new(true));
    let policy = Rc::clone(&available);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&tree).fill_enabled(policy.get()).show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(PANEL).settle();
    assert!(!disabled(&fixture, "Fill"), "the default host permits Fill");
    let at = fixture.by_label("Fill").unwrap().rect;
    available.set(false);
    fixture.frame(Vec::new());
    assert!(disabled(&fixture, "Fill"), "the policy change invalidates the memoized header immediately");
    for name in ["Blend Mode", "Opacity", "Lock all", "Title"] {
        assert!(!disabled(&fixture, name), "{name} remains independent");
    }
    assert_eq!(at, fixture.by_label("Fill").unwrap().rect);
    let title = fixture.by_label("Title").unwrap();
    fixture.click(&title).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, LayersEvent::Select(_))));
    available.set(true);
    fixture.frame(Vec::new());
    assert!(!disabled(&fixture, "Fill"));
}
