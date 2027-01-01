//! With `DockConfig::flyout_collapse_button`, the flyout of a docked column has a double arrow that closes it.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const COLLAPSE: &str = "Collapse panel to icon";

#[derive(PlainData)]
struct Named;

impl PanelSpecs<usize> for Named {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }
}

struct Body;

impl DockPanels<usize> for Body {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Button::new("Inside").show(ui);
    }
}

fn rect_of(fixture: &Fixture, role: Role, name: &str) -> Rect {
    let node = fixture.by_role(role).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(name));
    node.unwrap_or_else(|| panic!("{name} shows")).rect
}

fn focus_rect(fixture: &Fixture) -> Option<Rect> {
    let (owner, part) = fixture.focused_stop()?;
    match part {
        Some(part) => fixture.part_rect(owner, part),
        None => fixture.node_of(owner).map(|target| target.rect),
    }
}

/// A body that records its room.
struct Roomy(Rc<Cell<Rect>>);

impl DockPanels<usize> for Roomy {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        self.0.set(ui.max_rect());
        Button::new("Inside").show(ui);
    }
}

/// The window's Size command resizes an open flyout by the arrow keys while the focus is inside it: Enter keeps the
/// size, and Escape gives the flyout the size it had back.
#[trial]
fn the_size_command_resizes_a_flyout_by_the_arrow_keys() {
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};
    for (end, keeps) in [(Key::Enter, true), (Key::Escape, false)] {
        let column = Column::new(vec![Group::new(vec![1], 0)]).with_width(240.0).with_iconic(true);
        let layout = Layout::new(Some(Node::dock(DockEdge::End, vec![column])), Vec::new());
        let mut workspace = Arc::new(Workspace::new(layout));
        let (room, specs) = (Rc::new(Cell::new(Rect::NOTHING)), Tracked::new(Named));
        let shown = Rc::clone(&room);
        let mut fixture = Fixture::new(move |ui| {
            DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Roomy(Rc::clone(&shown)), DockConfig::default()).show(ui);
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        let icon = rect_of(&fixture, Role::BUTTON, "Panel 1").center();
        fixture.click_at(icon).settle();
        let inside = fixture.by_label("Inside").expect("the flyout shows its body");
        fixture.click(&inside).settle();
        let before = room.get().size();
        assert!(fire(fixture.ctx(), WindowCommand::Size, FireSource::Menu), "{end:?}: the flyout takes the command");
        fixture.idle(2);
        let sizes = [(); 3].map(|()| {
            fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
            room.get().height()
        });
        assert!(before.y < sizes[0] && sizes[0] < sizes[1] && sizes[1] < sizes[2], "{end:?}: each arrow adds to {before:?}: {sizes:?}");
        fixture.key(end, Modifiers::NONE).settle();
        let after = room.get().height();
        let expected = if keeps { sizes[2] } else { before.y };
        assert!((after - expected).abs() < 0.5, "{end:?}: the body is {after} tall, not {expected}");
        assert!(fixture.by_label("Inside").is_some(), "{end:?}: the flyout stays open");
    }
}

/// The keyboard reaches the double arrow and Enter closes the flyout: the layout stays as it was, and the focus goes to
/// the icon of the tab picked in the flyout, not to the icon that opened it.
#[trial]
fn the_flyouts_double_arrow_closes_it_and_focuses_the_shown_panels_icon() {
    let column = Column::new(vec![Group::new(vec![1, 2], 0)]).with_width(240.0).with_iconic(true);
    let layout = Layout::new(Some(Node::dock(DockEdge::End, vec![column])), Vec::new());
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let (held, specs) = (Rc::clone(&workspace), Tracked::new(Named));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let config = DockConfig::default().panel_menu_always(true).flyout_collapse_button(true);
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Body, config).show(ui);
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let icons = [1, 2].map(|panel| rect_of(&fixture, Role::BUTTON, &format!("Panel {panel}")));
    fixture.click_at(icons[0].center()).settle();
    let tab = rect_of(&fixture, Role::TAB, "Panel 2").center();
    fixture.click_at(tab).settle();
    let button = rect_of(&fixture, Role::BUTTON, COLLAPSE);
    assert!(button.right() <= rect_of(&fixture, Role::BUTTON, "Panel Menu").left(), "the arrow stands before the panel menu button");

    let before = workspace.borrow().layout().clone();
    for _ in 0..16 {
        if focus_rect(&fixture).is_some_and(|rect| button.contains(rect.center())) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert!(focus_rect(&fixture).is_some_and(|rect| button.contains(rect.center())), "Tab reaches the arrow");
    fixture.key(Key::Enter, Modifiers::NONE).settle();

    assert!(fixture.by_label("Inside").is_none(), "the flyout closes");
    assert_eq!(*workspace.borrow().layout(), before, "the layout stays as it was");
    let focus = focus_rect(&fixture).expect("a stop holds the focus");
    assert!(icons[1].contains(focus.center()), "the focus is on the shown panel's icon {:?}, not at {focus:?}", icons[1]);
}
