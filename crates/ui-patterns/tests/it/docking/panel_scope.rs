//! A panel whose spec names a command scope (`PanelSpec::command_scope`): the dock shows its body as an instance of
//! the scope, so the scope's binding matches while focus is in that panel, and an app binding of the same chord
//! matches everywhere else.

use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, SplitSize, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, CommandSet, PlainData, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, HeaderPlace, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::commands::{CommandRef, Commands as _};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Key, Modifiers, Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The scoped panel's command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "dockScopeTrial", scope = "trial.dockPanel")]
#[non_exhaustive]
enum PanelCommand {
    #[command(label = "Mark", default = "Cmd+Alt+P")]
    Mark,
}

/// The app's command on the same chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "dockAppTrial")]
#[non_exhaustive]
enum AppCommand {
    #[command(label = "Publish", default = "Cmd+Alt+P")]
    Publish,
}

/// Panel 1 names the scope; panel 2 names none.
const SCOPED: usize = 1;

#[derive(PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if *panel == SCOPED { spec.command_scope(Some(<PanelCommand as CommandSet>::SCOPE)) } else { spec }
    }
}

/// What the scoped panel took, in its body and in its header tools, and the buttons focus is put on.
#[derive(Clone, Default)]
struct Seen {
    panel: Rc<Cell<usize>>,
    header: Rc<Cell<usize>>,
    buttons: [Rc<Cell<Option<Id>>>; 2],
    tool: Rc<Cell<Option<Id>>>,
}

struct Panels(Seen);

impl DockPanels<usize> for Panels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let seen = &self.0;
        if *panel == SCOPED {
            while cx.take_command::<PanelCommand>().is_some() {
                seen.panel.set(seen.panel.get() + 1);
            }
        }
        seen.buttons[*panel - 1].set(Some(Button::new(format!("Button {panel}")).show(ui).id));
    }

    fn group_header(&mut self, panels: &[usize], active: usize, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if panels[active] == SCOPED {
            while cx.take_command::<PanelCommand>().is_some() {
                self.0.header.set(self.0.header.get() + 1);
            }
            self.0.tool.set(Some(Button::new("Tool").show(ui).id));
        }
    }
}

/// The scoped panel's binding fires only with focus in that panel; the app's binding of the same chord fires with
/// focus in the other panel.
#[trial]
fn a_panel_scoped_binding_fires_only_with_focus_in_its_panel() {
    let seen = Seen::default();
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![1], 0), Node::tabs(vec![2], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (mut panels, specs) = (Panels(seen.clone()), Tracked::new(Specs));
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    // The chord pressed with focus in `panel`: whether the app's command fired.
    let press = |fixture: &mut Fixture, panel: usize| {
        request(fixture.ctx(), FocusTarget::Id(seen.buttons[panel - 1].get().expect("the panel's button ran")));
        fixture.settle();
        let _ = take_output(fixture.ctx());
        fixture.key(Key::P, Modifiers::COMMAND | Modifiers::ALT);
        fixture.settle();
        take_output(fixture.ctx()).fired.iter().any(|fired| fired.command == CommandRef::from(AppCommand::Publish))
    };
    let app = press(&mut fixture, SCOPED);
    assert!(seen.panel.get() == 1 && !app, "with focus in the scoped panel its binding fires, not the app's: app fired {app}");
    let app = press(&mut fixture, 2);
    assert!(seen.panel.get() == 1 && app, "with focus elsewhere the app's binding fires, not the panel's: app fired {app}");
}

/// Panels whose header tools sit after the tab strip, with the room each group's tools had in the last shown pass.
struct EndTools {
    count: Rc<Cell<usize>>,
    room: [Rc<Cell<Rect>>; 2],
}

impl DockPanels<usize> for EndTools {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn header_place(&self, _: &[usize], _: usize) -> HeaderPlace {
        HeaderPlace::end(0.5)
    }

    fn group_header(&mut self, panels: &[usize], active: usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if !ui.is_sizing_pass() {
            self.room[panels[active] - 1].set(ui.available_rect_before_wrap());
        }
        for tool in 0..self.count.get() {
            Button::new(format!("Tool {}.{tool}", panels[active])).show(ui);
        }
    }
}

/// Tools after the tab strip have the rest of the line whether or not the panel names a scope, also when the host adds
/// tools later, and a drag from the empty part of their room still moves the group.
#[trial]
fn a_scoped_panels_tools_after_the_tabs_have_the_rest_of_the_line() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![1], 0), Node::tabs(vec![2], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (count, room) = (Rc::new(Cell::new(1)), [(); 2].map(|()| Rc::new(Cell::new(Rect::NOTHING))));
    let (mut panels, specs) = (EndTools { count: Rc::clone(&count), room: room.clone() }, Tracked::new(Specs));
    let order = Rc::new(Cell::new(Vec::new()));
    let shown = Rc::clone(&order);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
        shown.set(workspace.layout().panels().into_iter().copied().collect());
    });
    fixture.room(Vec2::new(1000.0, 500.0)).settle();
    for tools in 1..4 {
        count.set(tools);
        fixture.idle(3);
        let [scoped, plain] = [&room[SCOPED - 1], &room[1]].map(|room| room.get().width());
        // The two tab names differ by a digit's width.
        assert!((scoped - plain).abs() < 8.0, "{tools} tools: {scoped} with a scope against {plain} with none");
        let last = fixture.by_label(&format!("Tool {SCOPED}.{}", tools - 1)).expect("the last tool shows");
        assert!(room[SCOPED - 1].get().contains_rect(last.rect), "{tools} tools: the last one is in the room: {:?}", last.rect);
    }
    let from = room[SCOPED - 1].get().right_center() - Vec2::new(12.0, 0.0);
    let to = room[1].get().right_center() + Vec2::new(0.0, 200.0);
    fixture.drag_at(from, to - from).settle();
    assert_eq!(order.take(), [2, SCOPED], "the drag from the empty room moved the scoped panel's group");
}

/// In a centered titled header a scoped panel's tools take their content's width, so the title stays on their line.
#[trial]
fn a_scoped_panels_tools_leave_a_centered_title_on_their_line() {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![SCOPED], 0)), Vec::new())));
    let room = [(); 2].map(|()| Rc::new(Cell::new(Rect::NOTHING)));
    let (mut panels, specs) = (EndTools { count: Rc::new(Cell::new(1)), room }, Tracked::new(Specs));
    let mut fixture = Fixture::new(move |ui| {
        let config = DockConfig::default().titled_headers(true).centered_titled_headers(true);
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config).show(ui);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let tool = fixture.by_label(&format!("Tool {SCOPED}.0")).expect("the tool shows").rect;
    let title = fixture.by_label(&format!("Panel {SCOPED}")).expect("the title shows").rect;
    assert!(title.y_range().contains(tool.center().y), "the title {title:?} beside the tool {tool:?}");
}

/// A tool the scoped panel shows in its group's header is inside the panel's scope: with key focus on it the panel's
/// binding fires and reaches the header, not the app's binding of the same chord.
#[trial]
fn a_panel_scoped_binding_fires_with_focus_on_its_header_tool() {
    let seen = Seen::default();
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![1], 0), Node::tabs(vec![2], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (mut panels, specs) = (Panels(seen.clone()), Tracked::new(Specs));
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(900.0, 500.0)).settle();
    request(fixture.ctx(), FocusTarget::Id(seen.tool.get().expect("the scoped panel's header tool ran")));
    fixture.settle();
    let _ = take_output(fixture.ctx());
    fixture.key(Key::P, Modifiers::COMMAND | Modifiers::ALT);
    fixture.settle();
    let app = take_output(fixture.ctx()).fired.iter().any(|fired| fired.command == CommandRef::from(AppCommand::Publish));
    assert!(seen.header.get() == 1 && !app, "with focus on the header tool the panel's binding fires there: app fired {app}");
}
