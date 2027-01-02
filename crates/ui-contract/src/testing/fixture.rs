//! `Fixture`: one story or closure shown over [`Frames`], with the env a test varies and input by AccessKit query or part.

use super::Frames;
use super::story::{Story, StoryData, StoryOutput};
use crate::contract::Tracked;
use crate::runtime::access::Role;
use crate::runtime::commands::{CommandGate, CommandInput, CommandRef, CommandState, CommandStates};
use crate::runtime::egui::access::{AccessTree, NodeKey};
use crate::runtime::egui::fixture::{self, AccessActionKind};
use crate::runtime::egui::injected;
use crate::runtime::egui::sizing::HELD_UPDATE_RERUN;
use crate::runtime::env::{Direction, Overrides, RootEnv, Scale, with_env};
use craft_behavior::{MotionMode, PartRef};
use craft_host::target::Os;
use craft_theme::{Contrast, Mode, Size, TextSize, ThemeId};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// The most frames [`Fixture::settle`] runs.
const SETTLE_FRAMES: usize = 4;

/// The most frames [`Fixture::run_injected`] runs.
const INJECTED_FRAMES: usize = 64;

/// A node of the AccessKit tree, as input addresses it.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    /// The node.
    pub node: NodeKey,
    /// Its bounds in points.
    pub rect: Rect,
}

impl Target {
    /// The middle of the node's bounds.
    pub fn center(&self) -> Pos2 {
        self.rect.center()
    }
}

/// The room of a trial, named by the kind of host the component sits in. A trial that needs another size gives it to
/// [`Fixture::room`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Room {
    /// A docked side panel.
    Panel,
    /// A dialog's window.
    Dialog,
    /// An application window.
    Window,
}

impl Room {
    /// The room's size in points.
    pub fn size(self) -> Vec2 {
        match self {
            Room::Panel => Vec2::new(360.0, 600.0),
            Room::Dialog => Vec2::new(800.0, 600.0),
            Room::Window => Vec2::new(1120.0, 720.0),
        }
    }
}

/// One `show` of a story, inside the env scope when there is one.
fn shown(ui: &mut Ui, scope: Option<fn(&mut Overrides)>, show: fn(&mut Ui, &mut StoryData) -> StoryOutput, data: &RefCell<StoryData>) -> StoryOutput {
    match scope {
        Some(scope) => with_env(ui, scope, |ui| show(ui, &mut data.borrow_mut())),
        None => show(ui, &mut data.borrow_mut()),
    }
}

/// Pass `number` of a story under the purity probe: a measuring run, which must change nothing and send nothing, then
/// the real run, which must change nothing in a rerun pass unless that pass delivers an update an earlier pass held.
/// The measuring run's ids differ from the real run's, which draws in `ui` itself.
fn probed_pass(
    ui: &mut Ui,
    number: usize,
    scope: Option<fn(&mut Overrides)>,
    show: fn(&mut Ui, &mut StoryData) -> StoryOutput,
    data: &RefCell<StoryData>,
    delivers: &Cell<bool>,
    impure: &RefCell<Vec<Impure>>,
) -> StoryOutput {
    let ctx = ui.ctx().clone();
    let before = data.borrow().snapshot();
    crate::testing::take_effects(&ctx);
    crate::testing::measuring_run(&ctx, || {
        let mut child = crate::runtime::egui::memory::sizing_child(ui, "measuring run");
        shown(&mut child, scope, show, data);
    });
    let (changed, effects) = (data.borrow().changed_values_since(&before), crate::testing::take_effects(&ctx));
    if !changed.is_empty() || !effects.is_empty() {
        impure.borrow_mut().push(Impure { pass: number, measuring: true, changed, effects });
    }
    let before = data.borrow().snapshot();
    let output = shown(ui, scope, show, data);
    // A pass that held an update for the next pass asks for that rerun, which delivers the update.
    let delivering = delivers.replace(ctx.output(|out| out.request_discard_reasons.iter().any(|cause| cause.reason == HELD_UPDATE_RERUN)));
    if number >= 2 && !delivering {
        let changed = data.borrow().changed_values_since(&before);
        if !changed.is_empty() {
            impure.borrow_mut().push(Impure { pass: number, measuring: false, changed, effects: Vec::new() });
        }
    }
    output
}

/// How well a node answers to a label, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    /// An interactive node that the label names and that labels no other node.
    Interactive,
    /// A disabled node that the label names and that labels no other node.
    Disabled,
    /// A node that carries the text.
    Text,
}

/// What the lookups of a [`Fixture`] read from the tree of one frame. Each part is built by the first lookup that needs
/// it and serves every later lookup in the same tree.
#[derive(Default)]
struct TreeIndex {
    /// The reported nodes in tree order.
    order: OnceCell<Vec<NodeKey>>,
    /// How each node answers to a label ([`label_of`]), sorted by the label, then the best match, then tree order.
    labels: OnceCell<Vec<(Match, NodeKey)>>,
}

/// The label that the node answers to with a match of `rank`.
fn label_of(tree: &AccessTree, (rank, key): (Match, NodeKey)) -> Option<&str> {
    match rank {
        Match::Interactive | Match::Disabled => super::access::name(tree, key),
        Match::Text => tree.name_of(key),
    }
}

impl TreeIndex {
    /// The nodes of `tree` in tree order: depth first from the root, children in their declared order.
    fn order(&self, tree: &AccessTree) -> &[NodeKey] {
        self.order.get_or_init(|| tree.keys())
    }

    /// The node of `tree` that `label` finds ([`Fixture::by_label`]).
    fn labelled(&self, tree: &AccessTree, label: &str) -> Option<NodeKey> {
        let labels = self.labels.get_or_init(|| self.sorted_labels(tree));
        let first = labels.partition_point(|entry| label_of(tree, *entry) < Some(label));
        labels.get(first).filter(|entry| label_of(tree, **entry) == Some(label)).map(|(_, key)| *key)
    }

    /// The matches of every label of `tree`, in the order of [`TreeIndex::labels`].
    fn sorted_labels(&self, tree: &AccessTree) -> Vec<(Match, NodeKey)> {
        let order = self.order(tree);
        let captions: HashSet<NodeKey> = order.iter().flat_map(|key| tree.labelled_by_key(*key)).collect();
        let mut matches: Vec<(&str, Match, NodeKey)> = Vec::with_capacity(order.len());
        let mut offer = |rank: Match, key: NodeKey| matches.extend(label_of(tree, (rank, key)).map(|label| (label, rank, key)));
        for &key in order {
            offer(Match::Text, key);
            if tree.role_of(key) == Some(Role::LABEL) || captions.contains(&key) {
                continue;
            }
            if super::access::is_interactive(tree, key) {
                offer(Match::Interactive, key);
            } else if tree.is_disabled_key(key) {
                offer(Match::Disabled, key);
            }
        }
        // A stable sort: equal matches stay in tree order.
        matches.sort_by_key(|(label, rank, _)| (*label, *rank));
        matches.into_iter().map(|(_, rank, key)| (rank, key)).collect()
    }
}

/// A closure or story shown frame by frame.
#[non_exhaustive]
pub struct Fixture {
    frames: Frames,
    show: Box<dyn FnMut(&mut Ui)>,
    root: RootEnv,
    commands: CommandInput,
    /// The app-scope command states, held as an app holds them.
    states: Tracked<CommandStates>,
    room: Vec2,
    tree: AccessTree,
    /// The lookups in `tree`.
    index: TreeIndex,
    platform_tree: AccessTree,
    shown: Rect,
    data: Rc<RefCell<StoryData>>,
    outputs: Rc<RefCell<Vec<StoryOutput>>>,
    /// The id of the latest output, which stays when the outputs are taken.
    root_id: Rc<Cell<Option<Id>>>,
    passes: usize,
    /// The passes of the current frame a story's closure has run.
    pass: Rc<Cell<usize>>,
    /// Whether the story's passes run under the purity probe ([`Fixture::probe_purity`]).
    probed: Rc<Cell<bool>>,
    impure: Rc<RefCell<Vec<Impure>>>,
}

/// A pass in which a story's drawing code changed state it must leave alone, as a fixture under
/// [`Fixture::probe_purity`] sees it: in the measuring run the probe adds before each real pass, or in a rerun pass
/// (the second and later pass of a frame), where nothing may change.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Impure {
    /// The pass of its frame, from 1.
    pub pass: usize,
    /// Whether it happened in the measuring run (`true`) or in the real run of a rerun pass (`false`).
    pub measuring: bool,
    /// The story values that changed.
    pub changed: Vec<&'static str>,
    /// The effects (commands, announcements, toasts, requests) the measuring run skipped. Empty for a rerun pass.
    pub effects: Vec<&'static str>,
}

impl Fixture {
    /// A fixture that shows `show` in a room of 400 by 300 points.
    pub fn new(show: impl FnMut(&mut Ui) + 'static) -> Self {
        Fixture {
            frames: Frames::new(),
            show: Box::new(show),
            root: RootEnv::default(),
            commands: CommandInput::new(),
            states: Tracked::default(),
            room: Vec2::new(400.0, 300.0),
            tree: AccessTree::none(),
            index: TreeIndex::default(),
            platform_tree: AccessTree::none(),
            shown: Rect::NOTHING,
            data: Rc::default(),
            outputs: Rc::default(),
            root_id: Rc::default(),
            passes: 0,
            pass: Rc::default(),
            probed: Rc::default(),
            impure: Rc::default(),
        }
    }

    /// A fixture that shows `story`; its data and outputs are read with [`Fixture::data`] and [`Fixture::take_outputs`].
    pub fn story(story: &Story) -> Self {
        Self::with_scope(story, None)
    }

    /// A fixture that shows `story` inside an env scope `scope` changes: disabled, read-only, or both.
    pub fn story_scoped(story: &Story, scope: fn(&mut Overrides)) -> Self {
        Self::with_scope(story, Some(scope))
    }

    fn with_scope(story: &Story, scope: Option<fn(&mut Overrides)>) -> Self {
        let data = Rc::new(RefCell::new(StoryData::of(story)));
        let outputs = Rc::new(RefCell::new(Vec::new()));
        let root_id = Rc::new(Cell::new(None));
        let (shared_data, shared_outputs, shared_root, show) = (data.clone(), outputs.clone(), root_id.clone(), story.show);
        let pass = Rc::new(Cell::new(0));
        let probed = Rc::new(Cell::new(false));
        let impure = Rc::new(RefCell::new(Vec::new()));
        let (shared_pass, shared_probed, shared_impure) = (pass.clone(), probed.clone(), impure.clone());
        let shared_delivers = Cell::new(false);
        let mut fixture = Fixture::new(move |ui| {
            let number = shared_pass.get() + 1;
            shared_pass.set(number);
            shared_data.borrow_mut().sync_commands(ui.ctx());
            // What fired before the story's code ran (a shortcut the input hook took) is not the story's.
            crate::runtime::commands::observe_fired(ui.ctx());
            let mut output = if shared_probed.get() {
                probed_pass(ui, number, scope, show, &shared_data, &shared_delivers, &shared_impure)
            } else {
                shown(ui, scope, show, &shared_data)
            };
            output.fired = crate::runtime::commands::observe_fired(ui.ctx());
            shared_root.set(output.id);
            shared_outputs.borrow_mut().push(output);
        });
        fixture.pass = pass;
        fixture.probed = probed;
        fixture.impure = impure;
        fixture.data = data;
        fixture.outputs = outputs;
        fixture.root_id = root_id;
        fixture.states = Tracked::new(Story::command_states([story]));
        fixture.commands = CommandInput::new().states(&fixture.states);
        fixture.frames.commands(fixture.commands.clone());
        fixture
    }

    /// A fixture that shows a story through `show`, which hosts it and keeps its values: a viewer's story body in its
    /// shell. `show` returns the story's output in a pass that ran the story, which [`Fixture::take_outputs`] and
    /// [`Fixture::root_id`] then give as for [`Fixture::story`], and `None` in a pass that did not. The values live
    /// with the host, so [`Fixture::data`] is empty; the host's command states come through [`Fixture::commands`].
    pub fn hosted(mut show: impl FnMut(&mut Ui) -> Option<StoryOutput> + 'static) -> Self {
        let outputs = Rc::new(RefCell::new(Vec::new()));
        let root_id = Rc::new(Cell::new(None));
        let (shared_outputs, shared_root) = (outputs.clone(), root_id.clone());
        let mut fixture = Fixture::new(move |ui| {
            if let Some(output) = show(ui) {
                shared_root.set(output.id);
                shared_outputs.borrow_mut().push(output);
            }
        });
        fixture.outputs = outputs;
        fixture.root_id = root_id;
        fixture
    }

    /// Runs every following pass of the story under the purity probe: a measuring run of the story before each real
    /// pass, and a comparison of the story's values around each rerun pass. [`Fixture::impure`] reports what it sees.
    /// Set before the first frame; a fixture that shows a closure has no story to probe.
    pub fn probe_purity(&mut self) -> &mut Self {
        self.probed.set(true);
        self
    }

    /// The impure passes the fixture has seen so far under [`Fixture::probe_purity`]; see [`Impure`].
    pub fn impure(&self) -> Vec<Impure> {
        self.impure.borrow().clone()
    }

    fn set_root(&mut self, change: impl FnOnce(&mut RootEnv)) -> &mut Self {
        change(&mut self.root);
        self.frames.root(self.root.clone());
        self
    }

    /// Every following frame takes its input from `app`, as an app's driver gives it (`embed::before_input`): `app`
    /// gets what the runtime accumulated since the last frame and returns the frame's input, in place of the root
    /// values, commands and host the fixture's own setters hold.
    pub fn app_input(
        &mut self,
        app: impl FnMut(&egui::Context, crate::runtime::frame::FrameOutput) -> crate::runtime::frame::FrameInput + 'static,
    ) -> &mut Self {
        self.frames.app_input(app);
        self
    }

    /// The root values of every following frame, whole: the env an app's settings restore.
    pub fn root(&mut self, root: RootEnv) -> &mut Self {
        self.set_root(|held| *held = root)
    }

    /// The command input of every following pass, whole, as an app's `FrameInput.commands` gives it: the states and
    /// gate a runner folds from the stories it shows ([`Story::command_states`]).
    pub fn commands(&mut self, commands: CommandInput) -> &mut Self {
        self.commands = commands;
        self.frames.commands(self.commands.clone());
        self
    }

    /// The pixels per point of every following frame.
    pub fn pixels_per_point(&mut self, pixels_per_point: f32) -> &mut Self {
        self.frames.pixels_per_point(pixels_per_point);
        self
    }

    /// Keeps what every following frame paints, for [`Fixture::take_paint`].
    pub fn record_paint(&mut self) -> &mut Self {
        self.frames.record_paint();
        self
    }

    /// The last frame's shapes and the texture changes since the last call, without the images of textures freed before
    /// the last frame. The ids of all freed textures are kept. `None` unless [`Fixture::record_paint`] was called.
    pub fn take_paint(&mut self) -> Option<fixture::FullOutput> {
        self.frames.take_paint()
    }

    /// Gives app-scope `command` this state in every following pass, as an app's `FrameInput.commands` does; a later
    /// call for the same command replaces the earlier one.
    pub fn command_state(&mut self, command: impl Into<CommandRef>, state: CommandState) -> &mut Self {
        self.states.set(command, state);
        self.commands = self.commands.clone().states(&self.states);
        self.frames.commands(self.commands.clone());
        self
    }

    /// Sets the app's one gate over commands for every following pass, as an app's `FrameInput.commands` does.
    pub fn gate(&mut self, gate: CommandGate) -> &mut Self {
        self.commands.gate = Some(gate);
        self.frames.commands(self.commands.clone());
        self
    }

    /// Sets the user's binding overrides for every following pass, as an app's `FrameInput.commands` does: the keymap is
    /// rebuilt when the `Arc` is another one.
    pub fn overrides(&mut self, overrides: std::sync::Arc<craft_keymap::Overrides>) -> &mut Self {
        self.commands = self.commands.clone().overrides(overrides);
        self.frames.commands(self.commands.clone());
        self
    }

    /// The room the story is shown in.
    pub fn room(&mut self, room: Vec2) -> &mut Self {
        self.room = room;
        self.frames.screen(room);
        self
    }

    /// A window of exactly `size` that the story is shown in, smaller than the default 800 by 600 too.
    pub fn window(&mut self, size: Vec2) -> &mut Self {
        self.room = size;
        self.frames.window(size);
        self
    }

    /// The room of a host kind: the same as [`Fixture::room`] with that kind's size.
    pub fn in_room(&mut self, room: Room) -> &mut Self {
        self.room(room.size())
    }

    /// The layout direction.
    pub fn direction(&mut self, direction: Direction) -> &mut Self {
        self.set_root(|root| root.direction = direction)
    }

    /// Light or dark, and standard or high contrast.
    pub fn theme(&mut self, mode: Mode, contrast: Contrast) -> &mut Self {
        self.set_root(|root| {
            root.mode = mode.into();
            root.contrast = contrast.into();
        })
    }

    /// The theme: one of the built-ins (`craft.adwaita`) or one a test registered.
    pub fn theme_id(&mut self, theme: ThemeId) -> &mut Self {
        self.set_root(|root| root.set_theme(theme))
    }

    /// The motion mode.
    pub fn motion(&mut self, motion: MotionMode) -> &mut Self {
        self.set_root(|root| *root = std::mem::take(root).motion(motion))
    }

    /// The text-size step.
    pub fn text_size(&mut self, text_size: TextSize) -> &mut Self {
        self.set_root(|root| root.text_size = text_size)
    }

    /// The density preset.
    pub fn density(&mut self, density: Size) -> &mut Self {
        self.set_root(|root| root.density = density)
    }

    /// The component set.
    pub fn set(&mut self, set: craft_theme::ComponentSet) -> &mut Self {
        self.root_value(set)
    }

    /// The interface scale.
    pub fn scale(&mut self, scale: Scale) -> &mut Self {
        self.set_root(|root| root.scale = scale)
    }

    /// Sets the root app value of type `T` for every following frame, as an app's `FrameInput.root.values` does.
    pub fn root_value<T: crate::runtime::env::EnvValue>(&mut self, value: T) -> &mut Self {
        self.set_root(|root| {
            root.values.set(value);
        })
    }

    /// The host every following frame is given: its language, catalogs and services.
    pub fn host(&mut self, host: std::sync::Arc<craft_host::Host>) -> &mut Self {
        self.frames.host(host);
        self
    }

    /// The operating system the keys and chrome follow: the shell's OS and capabilities, and egui's own OS for its
    /// text editing.
    pub fn os(&mut self, os: Os) -> &mut Self {
        crate::runtime::windows::set_os(&self.frames.ctx, os);
        self
    }

    /// Who draws the root window's frame. A native shell puts its menu bar in the window when the app draws the frame
    /// (`WindowChrome::Integrated`), as the app's shell does.
    pub fn chrome(&mut self, chrome: craft_host::target::WindowChrome) -> &mut Self {
        crate::runtime::windows::set_chrome(&self.frames.ctx, chrome);
        self
    }

    /// Files named `names` are dragged over the window from the OS until they drop or leave ([`Frames::hover_files`]).
    pub fn hover_files(&mut self, names: &[&str]) -> &mut Self {
        self.frames.hover_files(names);
        self
    }

    /// The hovering files drop in the next frame as `name` with its `bytes` at hand ([`Frames::drop_with_bytes`]).
    pub fn drop_with_bytes(&mut self, name: &str, bytes: &[u8]) -> &mut Self {
        self.frames.drop_with_bytes(name, bytes);
        self
    }

    /// The manual clock, moved on by `seconds` before the next frame.
    pub fn advance(&mut self, seconds: f64) -> &mut Self {
        self.frames.advance(seconds);
        self
    }

    /// The frames' context.
    pub fn ctx(&self) -> &egui::Context {
        &self.frames.ctx
    }

    /// The story's data.
    pub fn data(&self) -> std::cell::RefMut<'_, StoryData> {
        self.data.borrow_mut()
    }

    /// The outputs the story gave since the last call, one per pass.
    pub fn take_outputs(&mut self) -> Vec<StoryOutput> {
        std::mem::take(&mut *self.outputs.borrow_mut())
    }

    /// The component id of the latest shown output, kept when the outputs are taken.
    pub fn root_id(&self) -> Option<Id> {
        self.root_id.get()
    }

    /// The first part of the shown component that senses a drag.
    pub fn drag_part(&self) -> Option<PartRef> {
        crate::runtime::pointer::sensing_parts(self.ctx(), self.root_id()?, craft_behavior::Sense::DRAG).into_iter().next()
    }

    /// The first part of the shown component that senses a click: what a click activates when the component has
    /// parts of its own.
    pub fn click_part(&self) -> Option<PartRef> {
        crate::runtime::pointer::sensing_parts(self.ctx(), self.root_id()?, craft_behavior::Sense::CLICK).into_iter().next()
    }

    /// The styles the pipeline resolved for the component type `type_name` in this fixture.
    pub fn styles_of(&self, type_name: &str) -> Vec<std::sync::Arc<super::style::StyleSeen>> {
        super::style::styles_of(self.ctx(), type_name)
    }

    /// The text runs the latest frame painted.
    pub fn texts(&self) -> &[fixture::PaintedText] {
        self.frames.texts()
    }

    /// The texts the latest frame put on the clipboard.
    pub fn copied(&self) -> &[String] {
        self.frames.copied()
    }

    /// Every open request the fixture's frames made, in order.
    pub fn opened(&self) -> &[crate::runtime::open::OpenRequest] {
        self.frames.opened()
    }

    /// The visual bounds of the shapes the latest frame painted.
    pub fn shape_bounds(&self) -> &[Rect] {
        self.frames.shape_bounds()
    }

    /// Half the stroke width of the shape behind each of `shape_bounds`.
    pub fn shape_overshoot(&self) -> &[f32] {
        self.frames.shape_overshoot()
    }

    /// Whether anything asked for another pass since the latest frame ended.
    pub fn repaint_requested(&self) -> bool {
        self.frames.repaint_requested()
    }

    /// The wait the latest frame asked for before the next pass: `Duration::ZERO` for an immediate repaint, `None` when
    /// it asked for none.
    pub fn repaint_delay(&self) -> Option<std::time::Duration> {
        self.frames.repaint_delay()
    }

    /// Whether the latest frame asked for the next one: an immediate repaint, or a running animation's next frame.
    pub fn next_frame_asked(&self) -> bool {
        self.frames.next_frame_asked()
    }

    /// The system cursor the latest frame's output asked for.
    pub fn cursor_icon(&self) -> egui::CursorIcon {
        self.frames.cursor_icon()
    }

    /// The IME output of the latest frame.
    pub fn ime(&self) -> Option<&fixture::ImeSeen> {
        self.frames.ime()
    }

    /// The area the latest pass allocated.
    pub fn shown(&self) -> Rect {
        self.shown
    }

    /// The passes the latest frame ran.
    pub fn passes(&self) -> usize {
        self.passes
    }

    /// One frame with `events`.
    pub fn frame(&mut self, events: Vec<Event>) -> &mut Self {
        let room = Rect::from_min_size(Pos2::ZERO, self.room);
        self.pass.set(0);
        let (show, shown) = (&mut self.show, &mut self.shown);
        self.passes = self.frames.frame(events, |ui| {
            let used = super::layout::in_region(ui, room, |ui| {
                show(ui);
                fixture::used_rect(ui)
            });
            *shown = used;
        });
        self.tree = self.frames.tree();
        self.index = TreeIndex::default();
        self.platform_tree = self.frames.platform_tree();
        self
    }

    /// One frame whose pointer button events carry the modifiers held by the fixture.
    pub fn frame_held(&mut self, mut events: Vec<Event>) -> &mut Self {
        for event in &mut events {
            if let Event::PointerButton { modifiers, .. } = event {
                *modifiers = self.frames.held();
            }
        }
        self.frame(events)
    }

    /// One frame with no events; returns the shapes it painted, nested shapes flattened.
    pub fn frame_shapes(&mut self) -> Vec<egui::Shape> {
        self.frame_shapes_with(Vec::new())
    }

    /// What the latest frame painted, as egui got it, for a comparison with another frame. Empty unless
    /// [`Fixture::record_paint`] was called.
    #[cfg(feature = "suite")]
    pub(crate) fn picture(&mut self) -> Vec<egui::epaint::ClippedShape> {
        self.frames.take_paint().map_or_else(Vec::new, |mut paint| {
            paint.textures_delta.clear();
            paint.shapes
        })
    }

    /// One frame with no events; returns the shapes it painted, nested shapes flattened, each with the clip it paints under.
    pub fn frame_clipped_shapes(&mut self) -> Vec<(Rect, egui::Shape)> {
        self.frames.record_paint();
        self.frame(Vec::new());
        let mut out = Vec::new();
        let Some(mut paint) = self.frames.take_paint() else { return out };
        // Only the shapes are asked for: the texture changes since the first recorded frame go unrendered.
        paint.textures_delta.clear();
        let mut shapes = Vec::new();
        let options = self.ctx().tessellation_options(|options| *options);
        for clipped in paint.shapes {
            fixture::flatten(clipped, paint.pixels_per_point, options, &mut shapes);
        }
        out.extend(shapes.into_iter().map(|(shape, clip)| (clip, shape)));
        out
    }

    /// One frame with `events`; returns the shapes it painted, nested shapes flattened. What the frame that took the
    /// input paints, not the one after it.
    pub fn frame_shapes_with(&mut self, events: Vec<Event>) -> Vec<egui::Shape> {
        self.frames.record_paint();
        self.frame(events);
        let Some(mut paint) = self.frames.take_paint() else { return Vec::new() };
        // Only the shapes are asked for: the texture changes since the first recorded frame go unrendered.
        paint.textures_delta.clear();
        let mut shapes = Vec::new();
        let options = self.ctx().tessellation_options(|options| *options);
        for clipped in paint.shapes {
            fixture::flatten(clipped, paint.pixels_per_point, options, &mut shapes);
        }
        shapes.into_iter().map(|(shape, _)| shape).collect()
    }

    /// `n` frames with no events.
    pub fn idle(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.frame(Vec::new());
        }
        self
    }

    /// Frames with no events until every injected step has run its pass
    /// ([`WindowHost::injected_idle`](crate::runtime::windows::WindowHost::injected_idle)); injected input runs one
    /// step per pass. Panics when it has not after 64 frames.
    pub fn run_injected(&mut self) -> &mut Self {
        let host = crate::runtime::windows::WindowHost::of(self.ctx());
        for _ in 0..INJECTED_FRAMES {
            if host.injected_idle() {
                return self;
            }
            self.frame(Vec::new());
        }
        assert!(host.injected_idle(), "the injected input ran within {INJECTED_FRAMES} frames");
        self
    }

    /// Frames with no events until the latest one is stable, where an app stops painting: it ran one pass, asked for
    /// no repaint, and has the shown rect, root id and access node count of the frame before it. The frame before the
    /// first one counts when the fixture has run one, so a settle after input runs at least one frame and a settle of
    /// a fresh fixture at least two. A story that never comes to rest (a running animation) gets four frames.
    pub fn settle(&mut self) -> &mut Self {
        let mut before = (self.passes > 0).then(|| self.signature());
        for _ in 0..SETTLE_FRAMES {
            self.frame(Vec::new());
            let now = self.signature();
            if self.passes == 1 && !self.repaint_requested() && before == Some(now) {
                break;
            }
            before = Some(now);
        }
        self
    }

    /// What [`Fixture::settle`] compares between two frames.
    fn signature(&self) -> (Rect, Option<Id>, usize) {
        (self.shown, self.root_id(), self.tree.node_count())
    }

    /// The AccessKit tree of the latest frame.
    pub fn tree(&self) -> &AccessTree {
        &self.tree
    }

    /// The AccessKit tree of the latest frame as the platform got it: each node's bounds clamped into the clip it shows
    /// under, so a node a scrolling body hides has bounds only inside the body's view.
    pub fn platform_tree(&self) -> &AccessTree {
        &self.platform_tree
    }

    /// The node by key, with its bounds, when the latest tree has it.
    pub fn target(&self, node: NodeKey) -> Option<Target> {
        Some(Target { node, rect: self.tree.bounds_of(node)? })
    }

    /// The node named `label`: the interactive node whose name resolves to it (its own, or the node that labels it
    /// through `labelled_by`) and that labels no other node, so a field's control comes before its caption link;
    /// else such a node that is disabled; else the first node that carries the text.
    pub fn by_label(&self, label: &str) -> Option<Target> {
        self.target(self.index.labelled(&self.tree, label)?)
    }

    /// The nodes of `role` in tree order.
    pub fn by_role(&self, role: Role) -> Vec<Target> {
        let order = self.index.order(&self.tree).iter().copied();
        order.filter(|key| self.tree.role_of(*key) == Some(role)).filter_map(|node| self.target(node)).collect()
    }

    /// The sub-node of `part` below the component `component`.
    pub fn part(&self, component: Id, part: impl Into<PartRef>) -> Option<Target> {
        let id = crate::runtime::access::sub_node_id(component, part.into());
        self.target(NodeKey::of(id))
    }

    /// The rect of the part `part` of the component `owner` as the sensing step recorded it, for parts that have no
    /// access node (pointer-only ones). Callers assert how rects relate (inside, below), not their size.
    pub fn part_rect(&self, owner: Id, part: impl Into<PartRef>) -> Option<Rect> {
        crate::runtime::pointer::part_bounds(self.ctx(), owner, part.into())
    }

    /// The piece of `target` that can be seen (`target` ∩ the clip of the arena the shown component is in), where a
    /// press on it lands; `None` when none of it is visible. A part past the window's edge is pressed on its visible
    /// piece, and one wholly past it cannot be pressed.
    pub fn visible(&self, target: &Target) -> Option<Target> {
        let clip = self.root_id().and_then(|root| crate::runtime::pointer::arena_clip(self.ctx(), root));
        let rect = clip.map_or(target.rect, |clip| target.rect.intersect(clip));
        (rect.width() >= 0.0 && rect.height() >= 0.0).then_some(Target { node: target.node, rect })
    }

    /// The node of the component `component`; for a widget whose node is hidden because it folds into its owner's
    /// (a text part's widget), the owner's node.
    pub fn node_of(&self, component: Id) -> Option<Target> {
        let owner = crate::runtime::access::fold::owner_of(&self.frames.ctx, component);
        self.target(NodeKey::of(owner.unwrap_or(component)))
    }

    /// Hover, press and release on `target`, in separate frames, then one idle frame.
    pub fn click(&mut self, target: &Target) -> &mut Self {
        self.click_at(target.center())
    }

    /// Hover, press and release at `pos`, in separate frames, then one idle frame. The press and release carry the
    /// modifiers [`Fixture::hold`] keeps.
    pub fn click_at(&mut self, pos: Pos2) -> &mut Self {
        self.play(injected::click_frames(pos, egui::PointerButton::Primary, 1, self.frames.held()));
        self.frame(Vec::new())
    }

    /// The frames of `frames`, one pass each.
    fn play(&mut self, frames: Vec<injected::Frame>) -> &mut Self {
        for events in frames {
            self.frame(events);
        }
        self
    }

    /// The modifiers held in every following frame, until the next call. A key sent while they are held carries
    /// them ([`Fixture::key`]).
    pub fn hold(&mut self, modifiers: Modifiers) -> &mut Self {
        self.frames.hold(modifiers);
        self
    }

    /// The modifiers the app holds down for the user in every following frame, as a tablet's express key does: every
    /// press carries them, while egui's held keys do not.
    pub fn latched(&mut self, mods: craft_keymap::Mods) -> &mut Self {
        self.frames.latched(mods);
        self
    }

    /// The primary button going down or up at `pos`, with the modifiers [`Fixture::hold`] keeps.
    fn primary(&self, pos: Pos2, pressed: bool) -> egui::Event {
        injected::button(pos, egui::PointerButton::Primary, pressed, self.frames.held())
    }

    /// Press on `target`.
    pub fn press(&mut self, target: &Target) -> &mut Self {
        let at = target.center();
        self.frame(vec![super::pointer::moved(at)]);
        self.frame(vec![self.primary(at, true)])
    }

    /// Release at the middle of `target`.
    pub fn release(&mut self, target: &Target) -> &mut Self {
        self.frame(vec![self.primary(target.center(), false)])
    }

    /// Press on `target`, move by `by` in four steps, release. The press and release carry the modifiers
    /// [`Fixture::hold`] keeps, as do those of every press and release a fixture sends.
    pub fn drag(&mut self, target: &Target, by: Vec2) -> &mut Self {
        self.drag_at(target.center(), by)
    }

    /// A drag from the point `from` by `by`: the same frames as [`Fixture::drag`], for a point that is no target.
    pub fn drag_at(&mut self, from: Pos2, by: Vec2) -> &mut Self {
        self.frame(vec![super::pointer::moved(from)]);
        self.frame(vec![self.primary(from, true)]);
        for step in 1..=4 {
            self.frame(vec![super::pointer::moved(from + by * (step as f32 / 4.0))]);
        }
        self.frame(vec![self.primary(from + by, false)]);
        self.frame(Vec::new())
    }

    /// The first half of a drag that pauses: press at `from`, move by `by` in four steps, and one frame with the
    /// pointer still, button held. A trial reads the running gesture, presses Escape or checks a snap line, then ends
    /// it with [`Fixture::release_at`].
    pub fn drag_hold_at(&mut self, from: Pos2, by: Vec2) -> &mut Self {
        self.frame(vec![super::pointer::moved(from)]);
        self.frame(vec![self.primary(from, true)]);
        for step in 1..=4 {
            self.frame(vec![super::pointer::moved(from + by * (step as f32 / 4.0))]);
        }
        self.frame(Vec::new())
    }

    /// A slow, small drag: press at `from`, hold still past the longest click ([`MAX_CLICK_TIME`]), move by `by` in one
    /// step and release. With no movement it is a slow click.
    ///
    /// [`MAX_CLICK_TIME`]: craft_behavior::press::MAX_CLICK_TIME
    pub fn drag_slowly_at(&mut self, from: Pos2, by: Vec2) -> &mut Self {
        self.frame(vec![super::pointer::moved(from)]);
        self.frame(vec![self.primary(from, true)]);
        self.advance(craft_behavior::press::MAX_CLICK_TIME * 2.0).idle(1);
        self.frame(vec![super::pointer::moved(from + by)]);
        self.release_at(from + by)
    }

    /// Releases the button at `at`, then a frame with no input.
    pub fn release_at(&mut self, at: Pos2) -> &mut Self {
        self.frame(vec![self.primary(at, false)]);
        self.frame(Vec::new())
    }

    /// A drag from `from` by `by` that pauses before the release: [`Fixture::drag_hold_at`], `halt` with the gesture
    /// running, then [`Fixture::release_at`].
    pub fn drag_at_pausing(&mut self, from: Pos2, by: Vec2, halt: impl FnOnce(&mut Fixture)) -> &mut Self {
        self.drag_hold_at(from, by);
        halt(self);
        self.release_at(from + by)
    }

    /// Presses and releases a shortcut using the fixture's active platform, including any OS set by [`Fixture::os`].
    pub fn chord(&mut self, chord: craft_keymap::Chord) -> &mut Self {
        let (key, modifiers) = chord.to_egui_input(craft_keymap::egui::platform(self.ctx()));
        self.key(key, modifiers)
    }

    /// A raw egui key press and release. Use [`Fixture::chord`] for a platform-aware shortcut.
    ///
    /// The event carries `modifiers` and the ones [`Fixture::hold`] keeps, as a keyboard reports them:
    /// the modifiers `modifiers` adds go down in the press's frame, the key comes up in the next, and a last frame
    /// returns to the held ones when `modifiers` added any.
    pub fn key(&mut self, key: Key, modifiers: Modifiers) -> &mut Self {
        let held = self.frames.held();
        let pressed = held | modifiers;
        let added = pressed != held;
        let down = added.then(|| injected::modifiers_changed(pressed)).into_iter().chain([injected::key_press(key, pressed)]).collect();
        let mut frames = vec![down, vec![injected::key_release(key, pressed)]];
        if added {
            frames.push(vec![injected::modifiers_changed(held)]);
        }
        self.play(frames)
    }

    /// A press of `key` that types `text`, as a keyboard sends it: the key and its text in one frame, then the release.
    pub fn type_key(&mut self, key: Key, text: &str) -> &mut Self {
        let held = self.frames.held();
        self.play(vec![vec![injected::key_press(key, held), injected::text_event(text)], vec![injected::key_release(key, held)]])
    }

    /// Typed `text`.
    pub fn type_text(&mut self, text: &str) -> &mut Self {
        self.play(injected::text_frames(text))
    }

    /// An AccessKit action on `target`.
    pub fn access(&mut self, kind: AccessActionKind, target: &Target) -> &mut Self {
        self.frame(vec![fixture::access_request_node(kind, target.node)])
    }

    /// The stop that holds focus: the id of its component and the part when focus is on a part.
    pub fn focused_stop(&self) -> Option<(Id, Option<PartRef>)> {
        crate::runtime::focus::focused_stop(&self.frames.ctx)
    }

    /// Where the stops that only a press reaches sit (read-only text, selection parts), in stop order: the bounds of
    /// the egui widget that holds each one's focus.
    pub fn press_only_stops(&self) -> Vec<Rect> {
        let ctx = &self.frames.ctx;
        crate::runtime::focus::press_only_roots(ctx).into_iter().filter_map(|root| ctx.read_response(root).map(|response| response.rect)).collect()
    }

    /// The key role of the stop that holds focus: which key rows it takes (type-ahead, rename, reorder).
    pub fn focused_role(&self) -> Option<craft_behavior::KeyRole> {
        crate::runtime::focus::focused_rec(&self.frames.ctx).map(|rec| rec.stop.role)
    }

    /// The id of the widget egui has focused.
    pub fn focused(&self) -> Option<Id> {
        let id = crate::runtime::egui::focus::focused(&self.frames.ctx)?;
        // A folded text widget is the focus itself, though its node folds into the owner's.
        if crate::runtime::access::fold::is_text_widget(&self.frames.ctx, id) {
            return Some(id);
        }
        // Otherwise the id whose node the access tree reports as focused: the widget itself, or the owner it folds into.
        let focused = self.tree.focused_key();
        let owner = crate::runtime::access::fold::owner_of(&self.frames.ctx, id);
        Some(owner.filter(|owner| NodeKey::of(*owner) == focused).unwrap_or(id))
    }
}

impl Fixture {
    /// `events` as one OS frame, followed by the frames an app runs for it: one for each step of input the one-press
    /// rule held back, then the frame egui repaints for after the last frame that carried input (a release the press
    /// machine reports a pass after its drag started lands there).
    pub fn frame_through(&mut self, events: Vec<Event>) -> &mut Self {
        self.frame(events);
        while crate::runtime::frame::holds_input(self.ctx(), egui::ViewportId::ROOT) {
            self.frame(Vec::new());
        }
        self.frame(Vec::new())
    }
}

#[cfg(any(test, feature = "suite"))]
pub(crate) mod index_tests {
    use super::{Fixture, Role};
    use crate::runtime::egui::fixture::host_named_button;
    use crate::testing::trial;
    use std::cell::OnceCell;

    /// The lookups of one frame share one index, and the next frame starts without one.
    #[trial]
    fn the_lookups_of_one_frame_share_one_index() {
        let mut fixture = Fixture::new(|ui| {
            host_named_button(ui, "Open");
            host_named_button(ui, "Close");
        });
        fixture.settle();
        assert!(fixture.index.order.get().is_none() && fixture.index.labels.get().is_none(), "a frame without a lookup builds nothing");

        assert_eq!(fixture.by_role(Role::BUTTON).len(), 2);
        let order = fixture.index.order.get().map(|order| order.as_ptr());
        assert!(order.is_some(), "the lookup by role built the order");
        assert!(fixture.index.labels.get().is_none(), "a lookup by role needs no labels");
        let [open, close, save] = ["Open", "Close", "Save"].map(|label| fixture.by_label(label).map(|target| target.node));
        assert!(open.is_some() && close.is_some() && open != close && save.is_none(), "{open:?} {close:?} {save:?}");
        assert_eq!(fixture.index.order.get().map(|order| order.as_ptr()), order, "the labels read the same order");

        // Building the labels reads the order, so an order that stays empty shows that nothing built them again.
        fixture.index.order = OnceCell::new();
        assert_eq!(["Open", "Close", "Save"].map(|label| fixture.by_label(label).map(|target| target.node)), [open, close, save]);
        assert!(fixture.index.order.get().is_none(), "later lookups read the kept labels");

        fixture.frame(Vec::new());
        assert!(fixture.index.order.get().is_none() && fixture.index.labels.get().is_none(), "the next frame has a tree of its own");
    }
}
