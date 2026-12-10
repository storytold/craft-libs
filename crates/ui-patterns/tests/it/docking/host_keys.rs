//! An app that hosts its own egui UI in the dock: its canvas is a group the host draws (`group_view`) and the window's
//! key target, and its other panels are its own egui code (`PanelSpec::host_body`). Keys its shortcut table reads reach
//! egui's input.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, SplitSize, Workspace};
use craft_keymap::{Chord, Key as KeyChord, Mods, Overrides};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PlainData, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, GroupAt, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::commands::{CommandSet as _, NavCommand};
use craft_ui::runtime::focus::{EditSet, KeepKeys, KeyUse, host_canvas};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_reached};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Key, Modifiers, Sense, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Panel 0 is the app's canvas; panels 1 and 2 are its own egui panels.
const CANVAS: usize = 0;

/// The Alt+digit chords the canvas claims.
const CLAIMS: [Chord; 2] = [Chord::new(Mods::ALT, KeyChord::Num1), Chord::new(Mods::ALT, KeyChord::Num2)];

/// The canvas's keys: Tab, the edit chords and its Alt+digit claims stay in egui's input for the app.
const KEYS: KeyUse = KeyUse::CANVAS.with_keep(KeepKeys::Tab).with_edits(EditSet::ALL).with_claims(&CLAIMS);

#[derive(PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}")).host_body();
        if *panel == CANVAS { spec.canvas() } else { spec }
    }
}

/// The app's panels; `f6` records whether an F6 press reached egui's input in a pass the canvas ran in.
struct Panels {
    f6: Rc<Cell<bool>>,
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        ui.label("rows");
    }

    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !panels.contains(&CANVAS) {
            return None;
        }
        let GroupAt::Show(rect) = at else { return Some(0.0) };
        let id = Id::unique("app canvas");
        ui.interact(rect, id, Sense::click_and_drag());
        host_canvas(ui.ctx(), id, KEYS);
        if key_reached(ui.ctx(), Key::F6) {
            self.f6.set(true);
        }
        Some(rect.height())
    }
}

/// With both pane moves unbound, F6 reaches the app's canvas in a dock of `host_body` panels.
#[trial]
fn an_unbound_f6_reaches_a_hosted_canvas_in_the_dock() {
    let f6 = Rc::new(Cell::new(false));
    let root = Node::split(
        Axis::X,
        SplitSize::Ratio(0.25),
        Node::tabs(vec![1], 0),
        Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![CANVAS], 0), Node::tabs(vec![2], 0)),
    );
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (mut panels, specs) = (Panels { f6: f6.clone() }, Tracked::new(Specs));
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    let mut unbound = Overrides::default();
    unbound.insert(NavCommand::NextPane.id(), Vec::new());
    unbound.insert(NavCommand::PreviousPane.id(), Vec::new());
    fixture.overrides(Arc::new(unbound)).room(Vec2::new(1200.0, 600.0)).settle();
    f6.set(false);
    fixture.frame(vec![key_press(Key::F6, Modifiers::NONE)]);
    assert!(f6.get(), "the app reads F6 from egui");
}

/// The labels of the buttons the panels' bodies show, by panel.
const BUTTONS: [&str; 3] = ["Button 0", "Button 1", "Button 2"];

/// Each panel's body is one button; `shown` holds each panel's button id as its body last showed it.
struct ButtonBodies {
    shown: Rc<RefCell<Vec<(usize, Id)>>>,
}

impl DockPanels<usize> for ButtonBodies {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let Some(label) = BUTTONS.get(*panel) else { return };
        let id = Button::new(*label).show(ui).response.id;
        let mut shown = self.shown.borrow_mut();
        shown.retain(|(known, _)| known != panel);
        shown.push((*panel, id));
    }
}

/// F6 through a dock of panel 0 beside a tab group with panel 2 shown in front of panel 1: the pane move into the tab
/// group lands in the shown tab's pane, on panel 2's button, and never in the hidden panel 1. The dock registers each
/// view's stops in the places it reserves for them (`focus::reserve_slot`), so the F6 order is the dock's.
#[trial]
fn f6_lands_on_the_shown_tab_of_a_tab_group() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1, 2], 1));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let shown = Rc::new(RefCell::new(Vec::new()));
    let (mut panels, specs) = (ButtonBodies { shown: Rc::clone(&shown) }, Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    // The panel whose pane F6 landed in: by its body's button, or by its tab where the move lands on the tab row.
    let panel_of = |fixture: &Fixture| -> Option<usize> {
        let button = fixture.focused().and_then(|focused| shown.borrow().iter().find(|(_, id)| *id == focused).map(|(panel, _)| *panel));
        button.or_else(|| {
            let node = fixture.tree().focused_key();
            (0..BUTTONS.len()).find(|panel| fixture.by_label(&format!("Panel {panel}")).is_some_and(|tab| tab.node == node))
        })
    };
    let mut landed = Vec::new();
    for _ in 0..4 {
        fixture.frame(vec![key_press(Key::F6, Modifiers::NONE)]).idle(1);
        landed.push(panel_of(&fixture));
        eprintln!(
            "DIAG f6_lands_on_the_shown_tab_of_a_tab_group: focused {:?} node {:?} landed {:?} shown {:?}",
            fixture.focused(),
            fixture.tree().focused_key(),
            landed.last(),
            shown.borrow()
        );
        // The release, so the next press is a fresh one.
        fixture.frame(vec![key_release(Key::F6, Modifiers::NONE)]);
    }
    assert!(landed.contains(&Some(2)), "F6 reaches the shown tab's button: {landed:?}");
    assert!(landed.contains(&Some(0)), "F6 reaches the other pane too: {landed:?}");
    assert!(!landed.contains(&Some(1)), "F6 never lands in the hidden tab: {landed:?}");
}
