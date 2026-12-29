//! Ctrl+F6 (`window.nextToolWindow`) in a dock of two docked panes: with no tool window open it moves to the next pane,
//! as F6 does; with a panel floating in a tool window of its own it focuses that window.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Column, Floating, Group, Layout, Node, SplitSize, Workspace};
use craft_host::target::{Caps, Os, ShellInfo};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::InstallSpec;
use craft_ui::testing::access::{AccessTree, focused_key, name};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, ViewportCommand, ViewportId, ViewportInfo};
use std::sync::Arc;

/// The main window on the desktop.
const MAIN_AT: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(1100.0, 700.0) };
/// Where a floating panel's window sits, in the main window's points and on the desktop.
const FLOAT_AT: Rect = Rect { min: Pos2::new(300.0, 200.0), max: Pos2::new(540.0, 480.0) };
/// The panel that floats in the second workspace.
const FLOATED: usize = 2;
/// The frames a focus move may take.
const SETTLED: usize = 30;

/// Each panel's body is one button named for its panel; each panel's tab is keyed `panel.<panel>.tab`.
struct ButtonBodies;

impl DockPanels<usize> for ButtonBodies {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        Button::new(format!("Button {panel}")).show(ui);
    }

    fn source_key(&self, source: &SourceKind<usize>) -> Option<Arc<str>> {
        match source {
            SourceKind::Tab(panel) => Some(format!("panel.{panel}.tab").into()),
            _ => None,
        }
    }
}

fn info(rect: Rect, focused: bool) -> ViewportInfo {
    ViewportInfo {
        focused: Some(focused),
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    }
}

/// A dock of panels 0 and 1 side by side, with panel 2 floating when `floating`, in a host whose floats are OS windows.
struct Host {
    windows: Windows,
    workspace: Arc<Workspace<usize>>,
    specs: Tracked<Numbered>,
    config: DockConfig,
    /// What the main window's last pass produced.
    tree: Option<AccessTree>,
    /// Every OS window other than the main one that asked to open.
    opened: Vec<ViewportId>,
    /// The windows the frames since the last `take_focused` asked to focus.
    focused: Vec<ViewportId>,
}

impl Host {
    fn new(floating: bool) -> Self {
        Host::with(floating, DockConfig::default())
    }

    /// The dock of `new`, laid out with `config`.
    fn with(floating: bool, config: DockConfig) -> Self {
        let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        windows.root_info(info(MAIN_AT, true));
        windows.child_info(info(FLOAT_AT, false));
        let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
        let floats = if floating { vec![Floating::new(100, Column::new(vec![Group::new(vec![FLOATED], 0)]), FLOAT_AT)] } else { Vec::new() };
        let workspace = Arc::new(Workspace::new(Layout::new(Some(root), floats)));
        let mut host = Host { windows, workspace, specs: Tracked::new(Numbered), config, tree: None, opened: Vec::new(), focused: Vec::new() };
        for _ in 0..SETTLED {
            host.frame(vec![]);
        }
        host
    }

    /// One frame with `events`, after which the app takes the frame's output, as an app does before its next frame.
    fn frame(&mut self, events: Vec<Event>) {
        let shown = Arc::clone(&self.workspace);
        let (specs, config) = (&self.specs, &self.config);
        let out = self.windows.frame(events, vec![], |ui| {
            DockArea::new("Dock", Bind::given(Arc::clone(&shown)), specs, &mut ButtonBodies, config.clone()).show(ui);
        });
        craft_ui::runtime::frame::take_output(&self.windows.ctx);
        for (viewport, _) in &out.builders {
            if *viewport != ViewportId::ROOT && !self.opened.contains(viewport) {
                self.opened.push(*viewport);
            }
        }
        self.focused.extend(out.commands.iter().filter(|(_, command)| *command == ViewportCommand::Focus).map(|(viewport, _)| *viewport));
        self.tree = out.trees.into_iter().find(|(viewport, _)| *viewport == ViewportId::ROOT).map(|(_, tree)| tree);
    }

    /// A press and release of `key` with `mods`, then the frames it takes to settle.
    fn key(&mut self, key: Key, mods: Modifiers) {
        self.focused.clear();
        self.frame(vec![key_press(key, mods)]);
        self.frame(vec![key_release(key, mods)]);
        for _ in 0..SETTLED {
            self.frame(vec![]);
        }
    }

    /// The docked panel whose button or tab has the focus in the main window.
    fn focused_panel(&self) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        let focused = name(tree, focused_key(tree))?;
        (0..2).find(|panel| focused == format!("Button {panel}") || focused == format!("Panel {panel}"))
    }

    /// The docked panel whose tab, found by the host's key `panel.<panel>.tab`, has the focus in the main window.
    fn focused_tab(&self) -> Option<usize> {
        let tree = self.tree.as_ref()?;
        let focused = focused_key(tree);
        (0..2).find(|panel| tree.find_key(&format!("panel.{panel}.tab")).contains(&focused))
    }
}

/// Under titled headers F6 and Ctrl+F6 land on the shown panel's title, the node keyed with the host's tab key, and
/// Ctrl+F6 moves to the other pane's. Guards against a titled group whose stop was its drag band, a node no panel's
/// key names, so a script could not tell which pane held the focus (L-233).
#[trial]
fn ctrl_f6_in_titled_groups_focuses_the_next_panels_keyed_title() {
    let mut host = Host::with(false, DockConfig::default().titled_headers(true));
    host.key(Key::F6, Modifiers::NONE);
    let start = host.focused_tab().expect("F6 lands on a docked panel's keyed title");
    host.key(Key::F6, Modifiers::CTRL);
    let next = host.focused_tab();
    assert!(next.is_some_and(|next| next != start), "Ctrl+F6 moves from panel {start}'s title to the other panel's: {next:?}");
}

/// With no tool window open, Ctrl+F6 moves the focus to the next docked pane, as F6 does, and on to the first again;
/// with a panel floating in a tool window, Ctrl+F6 focuses that window and leaves the main window's panes alone.
#[trial]
fn ctrl_f6_moves_to_the_next_pane_without_a_tool_window_and_to_the_tool_window_with_one() {
    let mut host = Host::new(false);
    host.key(Key::F6, Modifiers::NONE);
    let start = host.focused_panel().expect("F6 lands in a docked pane");
    host.key(Key::F6, Modifiers::CTRL);
    let next = host.focused_panel();
    assert!(next.is_some_and(|next| next != start), "Ctrl+F6 moves from pane {start} to the other pane: {next:?}");
    host.key(Key::F6, Modifiers::CTRL);
    assert_eq!(host.focused_panel(), Some(start), "Ctrl+F6 cycles back to the first pane");

    let mut host = Host::new(true);
    assert!(!host.opened.is_empty(), "the floating panel opens in an OS window of its own");
    host.key(Key::F6, Modifiers::NONE);
    let start = host.focused_panel().expect("F6 lands in a docked pane");
    host.key(Key::F6, Modifiers::CTRL);
    let float = host.opened.clone();
    assert!(host.focused.iter().any(|viewport| float.contains(viewport)), "Ctrl+F6 focuses the tool window: {:?} of {float:?}", host.focused);
    assert_eq!(host.focused_panel(), Some(start), "with a tool window open, Ctrl+F6 moves no pane in the main window");
}
