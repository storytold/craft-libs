//! At most ten Strokes from the Layer Style dialog (storytold/photocraft#15004): with ten Stroke rows every Stroke `+`
//! is greyed and adds nothing, the `+` key and the fx menu's Stroke add none, and removing one lets one more in. A style
//! that already holds more than ten keeps them all, and the other kinds are not limited.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::testing::access::{is_interactive, name};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// The room the dialog is shown in: tall enough for the list with a dozen Strokes and the longest effect page.
const ROOM: Vec2 = Vec2::new(900.0, 1400.0);

/// A rig over the factory tables of every kind, with `effects` and the Styles page shown, that applies every change the
/// dialog reports to the draft.
fn rig(effects: Vec<EffectInstance>) -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = LayerStylePage::Styles;
    let draft = Rc::new(RefCell::new(draft));
    let shown = draft.clone();
    let specs: Vec<EffectSpec> = EffectKind::ALL.into_iter().map(EffectSpec::photoshop).collect();
    let channels = ["R", "G", "B"].map(String::from).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let mut draft = shown.borrow_mut();
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).show(ui);
        out.apply_view(&mut draft);
        for event in out.edit {
            if let Some(value) = event.value() {
                draft.style = value.clone();
            }
        }
    });
    fixture.room(ROOM).settle();
    (fixture, draft)
}

/// `count` Strokes, turned on, numbered `fx1`, `fx2`, …
fn strokes(count: u32) -> Vec<EffectInstance> {
    (1..=count).map(|id| EffectInstance { id: EffectId(id), kind: EffectKind::Stroke, on: true, params: StyleParams::default() }).collect()
}

/// The number of instances of `kind` in the draft.
fn count(draft: &Rc<RefCell<LayerStyleDraft>>, kind: EffectKind) -> usize {
    draft.borrow().style.instances(kind).count()
}

/// The nodes of `role` named `label`, top to bottom.
fn named(fixture: &Fixture, role: Role, label: &str) -> Vec<Target> {
    let mut found: Vec<Target> = fixture.by_role(role).into_iter().filter(|target| name(fixture.tree(), target.node) == Some(label)).collect();
    found.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    found
}

fn one(fixture: &Fixture, role: Role, label: &str) -> Target {
    named(fixture, role, label).into_iter().next().unwrap_or_else(|| panic!("a {role:?} named {label}"))
}

/// The `+` buttons of the Stroke rows, top to bottom.
fn stroke_pluses(fixture: &Fixture) -> Vec<Target> {
    let mut found: Vec<Target> = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|target| name(fixture.tree(), target.node).is_some_and(|label| label.starts_with("Add another Stroke")))
        .collect();
    found.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    found
}

/// With nine Strokes, the `+` of the first Stroke makes ten; from then on every Stroke `+` is greyed, and a click on
/// any of them adds nothing.
#[trial]
fn at_ten_strokes_every_stroke_plus_is_greyed_and_adds_nothing() {
    let (mut fixture, draft) = rig(strokes(9));
    fixture.click(&one(&fixture, Role::BUTTON, "Add another Stroke 1"));
    fixture.idle(2);
    assert_eq!(count(&draft, EffectKind::Stroke), 10, "the + of the first Stroke adds the tenth");

    let pluses = stroke_pluses(&fixture);
    assert_eq!(pluses.len(), 10, "every Stroke row keeps its + at ten");
    assert!(pluses.iter().all(|plus| !is_interactive(fixture.tree(), plus.node)), "no Stroke + is pressable at ten");
    for plus in &pluses {
        fixture.click(plus);
        fixture.idle(2);
    }
    assert_eq!(count(&draft, EffectKind::Stroke), 10, "a click on a greyed + adds no Stroke");
}

/// The `+` key on a Stroke row, which copies the selected Stroke, adds none at ten either.
#[trial]
fn at_ten_strokes_the_plus_key_adds_none() {
    let (mut fixture, draft) = rig(strokes(10));
    fixture.click(&one(&fixture, Role::LIST_ITEM, "Stroke 1"));
    fixture.idle(2);
    assert_eq!(draft.borrow().page, LayerStylePage::Effect(EffectId(1)), "the click selects the first Stroke");
    fixture.key(Key::Plus, Modifiers::NONE).idle(2);
    assert_eq!(count(&draft, EffectKind::Stroke), 10, "the + key adds no copy at ten");
}

/// The fx menu's Stroke is greyed at ten and its pick adds none, while the other kinds stay live.
#[trial]
fn at_ten_strokes_the_fx_menus_stroke_adds_none() {
    let (mut fixture, draft) = rig(strokes(10));
    fixture.click(&one(&fixture, Role::BUTTON, "Add a layer style"));
    fixture.idle(2);
    let stroke = one(&fixture, Role::MENU_ITEM, "Stroke");
    assert!(!is_interactive(fixture.tree(), stroke.node), "the fx menu's Stroke is greyed at ten");
    assert!(is_interactive(fixture.tree(), one(&fixture, Role::MENU_ITEM, "Drop Shadow").node), "the other kinds stay live");
    fixture.click(&stroke);
    fixture.idle(2);
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert_eq!(count(&draft, EffectKind::Stroke), 10, "the fx menu adds no eleventh Stroke");
}

/// Removing one of the ten enables `+` again: it adds one, and then the limit holds again.
#[trial]
fn removing_one_of_ten_strokes_lets_plus_add_one_more() {
    let (mut fixture, draft) = rig(strokes(10));
    fixture.click(&one(&fixture, Role::BUTTON, "Remove this Stroke 1"));
    fixture.idle(2);
    assert_eq!(count(&draft, EffectKind::Stroke), 9);
    let plus = one(&fixture, Role::BUTTON, "Add another Stroke 1");
    assert!(is_interactive(fixture.tree(), plus.node), "at nine the + is pressable again");
    fixture.click(&plus);
    fixture.idle(2);
    assert_eq!(count(&draft, EffectKind::Stroke), 10, "at nine + adds one");
    fixture.click(&one(&fixture, Role::BUTTON, "Add another Stroke 1"));
    fixture.idle(2);
    assert_eq!(count(&draft, EffectKind::Stroke), 10, "and at ten it adds none again");
}

/// A style with more than ten Strokes (from a file) keeps them all: the dialog adds none, and an edit reports every one
/// of them.
#[trial]
fn a_style_with_twelve_strokes_keeps_them_all() {
    let (mut fixture, draft) = rig(strokes(12));
    assert_eq!(stroke_pluses(&fixture).len(), 12, "every one of the twelve has a row");
    fixture.click(&one(&fixture, Role::BUTTON, "Add another Stroke 1"));
    fixture.idle(2);
    assert_eq!(count(&draft, EffectKind::Stroke), 12, "the + adds none over the limit");
    fixture.click(&one(&fixture, Role::CHECK_BOX, "Stroke 12"));
    fixture.idle(2);
    let draft = draft.borrow();
    assert_eq!(draft.style.instances(EffectKind::Stroke).count(), 12, "the edit keeps all twelve");
    assert_eq!(draft.style.effect(EffectId(12)).map(|stroke| stroke.on), Some(false), "and it is the edit of the twelfth's check");
}

/// Ten Strokes do not limit another kind: a Drop Shadow's `+` stays live and adds one.
#[trial]
fn ten_strokes_leave_the_other_kinds_plus_live() {
    let mut effects = strokes(10);
    effects.push(EffectInstance { id: EffectId(11), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() });
    let (mut fixture, draft) = rig(effects);
    let plus = one(&fixture, Role::BUTTON, "Add another Drop Shadow");
    assert!(is_interactive(fixture.tree(), plus.node), "the Drop Shadow + is pressable beside ten Strokes");
    fixture.click(&plus);
    fixture.idle(2);
    assert_eq!(count(&draft, EffectKind::DropShadow), 2, "it adds a Drop Shadow");
    assert_eq!(count(&draft, EffectKind::Stroke), 10, "and no Stroke");
}

/// The draft's add at ten Strokes: refused, the page stays, and Layer › Layer Style › Stroke… (`open_on`) adds none.
#[trial]
fn the_drafts_add_is_refused_at_ten_strokes_and_keeps_the_page() {
    let spec = EffectSpec::photoshop(EffectKind::Stroke);
    let mut draft = LayerStyleDraft::new(LayerStyle { effects: strokes(10), ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(3));
    assert!(!draft.can_add(&spec));
    assert_eq!(draft.try_add_instance(&spec), None, "the eleventh Stroke is refused");
    assert_eq!(draft.page, LayerStylePage::Effect(EffectId(3)), "a refused add keeps the page");
    draft.open_on(EffectKind::Stroke);
    assert_eq!(draft.style.instances(EffectKind::Stroke).count(), 10, "the menu entry adds none at ten");
}

/// The other kinds that take several keep adding past ten beside ten Strokes.
#[trial]
fn the_other_kinds_keep_adding_past_ten() {
    let mut draft = LayerStyleDraft::new(LayerStyle { effects: strokes(10), ..LayerStyle::default() });
    for kind in [EffectKind::DropShadow, EffectKind::InnerShadow, EffectKind::ColorOverlay, EffectKind::GradientOverlay] {
        let spec = EffectSpec::photoshop(kind);
        for _ in 0..12 {
            assert!(draft.try_add_instance(&spec).is_some(), "{kind:?} is not limited");
        }
        assert_eq!(draft.style.instances(kind).count(), 12);
    }
    assert_eq!(draft.style.instances(EffectKind::Stroke).count(), 10);
}
