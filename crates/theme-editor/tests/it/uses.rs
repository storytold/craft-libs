//! Where the roles show: the uses collected from traced records, the seed's union, the line the Inspector shows, and
//! that a value edit builds no new uses.

use craft_theme::edit::Seed;
use craft_theme::graph::DependencyGraph;
use craft_theme::{ColorToken, Variant, Variants, explain};
use craft_theme_editor::{RoleUses, Selection, highlighted_roles};
use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, ThemeScope};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::runtime::inspect::{self, RegionTraces};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Ui, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

fn scene(ui: &mut Ui) {
    Stack::new().show(ui, |ui, _| {
        Button::new("Copy").variant(Variant::PRIMARY).show(ui);
        Button::new("Paste").show(ui);
        Text::new("Clipboard").show(ui);
    });
}

fn both() -> Vec<craft_theme::ThemeDef> {
    craft_theme::builtins().iter().filter(|theme| theme.variants == Variants::Both).cloned().collect()
}

/// A traced region of the scene under `theme`, its uses read each frame before the region shows, as a host reads them.
fn host(theme: &Rc<RefCell<Arc<craft_theme::ThemeDef>>>, seen: &Rc<RefCell<Option<Arc<RoleUses>>>>) -> Fixture {
    let (theme, seen) = (Rc::clone(theme), Rc::clone(seen));
    let mut fixture = Fixture::new(move |ui| {
        let scope = ThemeScope::new().theme(Arc::clone(&theme.borrow()));
        let key = Id::NULL.with("uses.region");
        let traces: Vec<Arc<RegionTraces>> = inspect::traces(ui.ctx(), key).into_iter().collect();
        *seen.borrow_mut() = Some(RoleUses::derive(ui.ctx(), &traces));
        Stack::new().fill().theme(scope).show(ui, |ui, _| {
            let _ = inspect::record_traced(ui, key, scene);
        });
    });
    fixture.room(vec2(400.0, 200.0)).settle();
    fixture
}

type Shown = (Rc<RefCell<Arc<craft_theme::ThemeDef>>>, Rc<RefCell<Option<Arc<RoleUses>>>>);

fn state() -> Shown {
    (Rc::new(RefCell::new(Arc::new(both().remove(0)))), Rc::new(RefCell::new(None)))
}

/// A primary Button's fill is `accent.strong`: the role is used once, by the Button, and the plain Button and the text
/// do not take it.
#[trial]
fn a_primary_button_uses_accent_strong_once() {
    let (theme, seen) = state();
    let _fixture = host(&theme, &seen);
    let uses = seen.borrow().clone().expect("uses");
    let used = uses.of_role(ColorToken::AccentStrong);
    assert!(used.iter().all(|used| used.component == "Button"), "{used:?}");
    let summary = uses.summary(&[ColorToken::AccentStrong]);
    assert_eq!((summary.places, summary.components), (1, 1), "{summary:?}");
    assert!(summary.uses >= 1);
}

/// The accent seed's places are the union of its roles': each place counts once, and every driven role's places are in.
#[trial]
fn a_seed_counts_the_places_of_every_role_it_drives() {
    let (theme, seen) = state();
    let _fixture = host(&theme, &seen);
    let uses = seen.borrow().clone().expect("uses");
    let definition = theme.borrow().clone();
    let appearance = craft_theme::Appearance {
        mode: craft_theme::Mode::Light,
        contrast: craft_theme::Contrast::Standard,
        size: craft_theme::Size::default(),
        text_size: craft_theme::TextSize::default(),
        reduced_motion: false,
    };
    let graph = DependencyGraph::from_explained(&explain(&definition, appearance, None));
    let roles = highlighted_roles(&Selection::Seed(Seed::Accent), Some(&graph));
    assert!(!roles.is_empty(), "the accent seed drives roles");
    let union = uses.summary(&roles);
    assert!(roles.iter().all(|role| union.places >= uses.summary(&[*role]).places), "the union holds every role's places");
    let sum: u32 = roles.iter().map(|role| uses.summary(&[*role]).places).sum();
    assert!(union.places <= sum, "a place that takes two roles counts once");
    assert!(highlighted_roles(&Selection::Seed(Seed::Accent), None).is_empty());
}

/// Another theme makes new records with other colours but the same traces, read before the region shows: the frame
/// runs one pass, builds no uses, and keeps the same value.
#[trial]
fn a_value_edit_runs_one_pass_and_builds_no_new_uses() {
    let (theme, seen) = state();
    let mut fixture = host(&theme, &seen);
    let first = seen.borrow().clone().expect("uses");
    *theme.borrow_mut() = Arc::new(both().remove(1));
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 1, "nothing read before the region was edited by it");
    assert!(Arc::ptr_eq(&first, seen.borrow().as_ref().expect("uses")), "no uses were built: the same value is kept");
}
