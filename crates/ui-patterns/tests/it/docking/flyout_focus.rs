//! A collapsed column's flyout takes the key focus only when the keyboard opens it: a pointer that opens it leaves the
//! focus where its press put it, so a bare Tab after the click is not a move inside the flyout.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PlainData, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::sync::Arc;

const PANEL: usize = 21;

#[derive(PlainData)]
struct Named;

impl PanelSpecs<usize> for Named {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

/// The flyout's body: one button, a stop the flyout's focus can take.
struct Body;

impl DockPanels<usize> for Body {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Button::new("Inside").show(ui);
    }
}

/// A dock whose end column, collapsed to icons, holds one panel, settled with its flyout closed; and the centre of the
/// panel's icon.
fn dock() -> (Fixture, Pos2) {
    let mut iconic = Column::new(vec![Group::new(vec![PANEL], 0)]).with_width(240.0);
    iconic.iconic = true;
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::dock(DockEdge::End, vec![iconic])), Vec::new())));
    let specs = Tracked::new(Named);
    let mut panels = Body;
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let icon = fixture.by_label(&format!("Panel {PANEL}")).expect("the iconic column's icon").rect.center();
    (fixture, icon)
}

/// The rect of the stop that holds the key focus.
fn focus_rect(fixture: &Fixture) -> Option<Rect> {
    let (owner, part) = fixture.focused_stop()?;
    match part {
        Some(part) => fixture.part_rect(owner, part),
        None => fixture.node_of(owner).map(|target| target.rect),
    }
}

/// Whether the key focus is on the icon at `icon`: a part stop of the column there, not a stop around it (a whole
/// column or area also holds the icon's centre).
fn on_icon(fixture: &Fixture, icon: Pos2) -> bool {
    let part = fixture.focused_stop().is_some_and(|(_, part)| part.is_some());
    part && focus_rect(fixture).is_some_and(|rect| rect.contains(icon))
}

/// A click on an icon opens its flyout and leaves the key focus on the icon the press focused; Enter on the focused
/// icon opens the flyout with the focus moved into it.
#[trial]
fn a_flyout_takes_the_key_focus_only_when_the_keyboard_opens_it() {
    let (mut fixture, icon) = dock();
    fixture.click_at(icon).settle();
    assert!(fixture.by_label("Inside").is_some(), "the click opens the flyout");
    let focus = focus_rect(&fixture);
    assert!(on_icon(&fixture, icon), "the click leaves the focus on the icon, not at {focus:?}");

    let (mut fixture, icon) = dock();
    for _ in 0..16 {
        eprintln!(
            "DIAG a_flyout_takes_the_key_focus_only_when_the_keyboard_opens_it: focus {:?} at {:?}, icon {icon:?}",
            fixture.focused_stop(),
            focus_rect(&fixture)
        );
        if on_icon(&fixture, icon) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert!(on_icon(&fixture, icon), "Tab reaches the icon");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    eprintln!(
        "DIAG a_flyout_takes_the_key_focus_only_when_the_keyboard_opens_it: after Enter focus {:?}, flyout open {}",
        fixture.focused_stop(),
        fixture.by_label("Inside").is_some()
    );
    let inside = fixture.by_label("Inside").expect("Enter opens the flyout").rect;
    let focus = focus_rect(&fixture);
    assert!(
        focus.is_some_and(|rect| !rect.contains(icon)),
        "Enter moves the focus from the icon into the flyout around {inside:?}, not at {focus:?}"
    );
}
