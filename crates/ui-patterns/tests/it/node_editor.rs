//! kittest tests of the node-graph editor on a small host graph: the tree (roles, names,
//! states), keyboard linking and unlinking, moving and removing nodes, the node browser, the
//! limits, and undo through the host.

use craft_ui::testing::trial;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use craft_ui::node_editor::{Edit, English, Entry, GraphSource, Limits, Link, NodeEditor, NodeEditorText, NodeInfo, Part};

/// A host graph: nodes with one output and two inputs, and links that may not loop.
#[derive(Clone, Debug, Default, PartialEq)]
struct Toy {
    nodes: Vec<(u64, String, Option<[f32; 2]>)>,
    links: Vec<Link>,
    next: u64,
    /// Nodes the host has taken the output from.
    no_outputs: Vec<u64>,
}

impl Toy {
    fn add(&mut self, title: &str) -> u64 {
        let id = self.next;
        self.next += 1;
        self.nodes.push((id, title.to_string(), None));
        id
    }

    fn reaches(&self, from: u64, to: u64) -> bool {
        let mut stack = vec![from];
        let mut seen = std::collections::HashSet::new();
        while let Some(n) = stack.pop() {
            if n == to {
                return true;
            }
            if seen.insert(n) {
                stack.extend(self.links.iter().filter(|l| l.to == n).map(|l| l.from));
            }
        }
        false
    }

    fn apply(&mut self, e: &Edit) {
        match e {
            Edit::Add { kind, pos } => {
                let id = self.add(kind);
                if let Some(n) = self.nodes.iter_mut().find(|n| n.0 == id) {
                    n.2 = Some(*pos);
                }
            }
            Edit::Remove(id) => {
                self.nodes.retain(|n| n.0 != *id);
                self.links.retain(|l| l.from != *id && l.to != *id);
            }
            Edit::Link(l) => {
                self.links.retain(|x| !(x.to == l.to && x.input == l.input));
                self.links.push(*l);
            }
            Edit::Unlink { to, input } => self.links.retain(|x| !(x.to == *to && x.input == *input)),
            Edit::Move { node, pos } => {
                if let Some(n) = self.nodes.iter_mut().find(|n| n.0 == *node) {
                    n.2 = Some(*pos);
                }
            }
        }
    }
}

impl GraphSource for Toy {
    fn nodes(&self) -> Vec<NodeInfo> {
        self.nodes
            .iter()
            .map(|(id, title, pos)| NodeInfo {
                id: *id,
                title: title.clone(),
                kind: "Toy".into(),
                inputs: vec!["Left".into(), "Right".into()],
                outputs: if self.no_outputs.contains(id) { Vec::new() } else { vec!["Out".into()] },
                pos: *pos,
            })
            .collect()
    }

    fn links(&self) -> Vec<Link> {
        self.links.clone()
    }

    fn can_link(&self, l: &Link) -> bool {
        l.from != l.to && !self.reaches(l.from, l.to)
    }

    fn catalog(&self) -> Vec<Entry> {
        [("Wave", "Sources"), ("Noise", "Sources"), ("Clamp", "Maths"), ("Remap", "Maths")]
            .iter()
            .map(|(t, c)| Entry { id: t.to_string(), title: t.to_string(), category: c.to_string() })
            .collect()
    }
}

struct State {
    graph: Toy,
    editor: NodeEditor,
    limits: Limits,
    /// Whole graphs before each edit, as a host's undo keeps them.
    undo: Vec<Toy>,
}

fn harness(graph: Toy) -> Harness<'static, State> {
    let state = State { graph, editor: NodeEditor::default(), limits: Limits::default(), undo: Vec::new() };
    Harness::builder().with_size(egui::vec2(900.0, 600.0)).with_context_setup(install).build_ui_state(
        |ui, s: &mut State| {
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z))
                && let Some(g) = s.undo.pop()
            {
                s.graph = g;
            }
            for e in s.editor.show(ui, "toy", &s.graph, s.limits) {
                s.undo.push(s.graph.clone());
                s.graph.apply(&e);
            }
        },
        state,
    )
}

/// The faces egui starts from (the build does not bundle egui's own) on the harness's context
/// before its first frame.
fn install(ctx: &egui::Context) {
    ctx.set_fonts(craft_ui::fonts::deflated_default_definitions());
}

fn two() -> Toy {
    let mut g = Toy::default();
    g.add("Alpha");
    g.add("Beta");
    g
}

fn focus(h: &mut Harness<'static, State>, part: Part) {
    h.state_mut().editor.focus(part);
    h.run();
    h.run();
}

fn focused_label(h: &Harness<'static, State>) -> String {
    h.query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label()).unwrap_or_default()
}

fn press(h: &mut Harness<'static, State>, k: Key) {
    h.key_press(k);
    h.run();
    h.run();
}

#[trial]
fn nodes_and_ports_are_in_the_tree_with_roles_names_and_state() {
    let mut h = harness(two());
    h.run();
    h.get_by_role_and_label(Role::Canvas, "Node graph, 2 nodes and 0 links");
    h.get_by_role_and_label(Role::Group, "Alpha, Toy node");
    h.get_by_role_and_label(Role::Button, "Left input of Beta, not linked");
    h.get_by_role_and_label(Role::Button, "Out output of Alpha, 0 links");
    // Tab walks from a node into its ports.
    focus(&mut h, Part::Node(0));
    assert_eq!(focused_label(&h), "Alpha, Toy node");
    press(&mut h, Key::Tab);
    assert_eq!(focused_label(&h), "Left input of Alpha, not linked");
    // Enter on a node selects it, and the tree says so.
    focus(&mut h, Part::Node(0));
    press(&mut h, Key::Enter);
    assert!(h.get_by_role_and_label(Role::Group, "Alpha, Toy node").accesskit_node().is_selected() == Some(true));
    assert_eq!(h.state().editor.announcement, "Alpha selected");
}

#[trial]
fn a_link_is_made_and_removed_from_the_keyboard_and_undone() {
    let mut h = harness(two());
    h.run();
    // Enter on Alpha's output starts a link; Enter on Beta's Right input ends it.
    focus(&mut h, Part::Output(0, 0));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().editor.pending, Some((0, 0)));
    assert!(
        h.get_by_role_and_label(Role::Button, "Out output of Alpha, 0 links").accesskit_node().is_selected() == Some(true),
        "the start of the link shows"
    );
    assert!(h.state().editor.announcement.starts_with("Linking from Out of Alpha"));
    focus(&mut h, Part::Input(1, 1));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.links, vec![Link { from: 0, output: 0, to: 1, input: 1 }]);
    assert_eq!(h.state().editor.pending, None);
    h.get_by_role_and_label(Role::Button, "Right input of Beta, linked from Alpha");
    assert_eq!(h.state().editor.announcement, "Right of Beta linked from Alpha");
    // A link back the other way would loop: refused, and said so.
    focus(&mut h, Part::Output(1, 0));
    press(&mut h, Key::Enter);
    focus(&mut h, Part::Input(0, 0));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.links.len(), 1);
    assert!(h.state().editor.announcement.starts_with("Not linked"), "{}", h.state().editor.announcement);
    // Delete on the linked input removes the link; undo brings it back.
    focus(&mut h, Part::Input(1, 1));
    press(&mut h, Key::Delete);
    assert!(h.state().graph.links.is_empty());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().graph.links.len(), 1, "undo restores the link");
}

#[trial]
fn esc_cancels_a_link_being_made_and_keeps_the_focus() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Output(0, 0));
    press(&mut h, Key::Enter);
    press(&mut h, Key::Escape);
    assert_eq!(h.state().editor.pending, None);
    assert_eq!(h.state().editor.announcement, "Link cancelled");
    assert_eq!(focused_label(&h), "Out output of Alpha, 0 links");
    assert!(h.state().graph.links.is_empty());
}

#[trial]
fn nodes_move_and_go_from_the_keyboard() {
    let mut h = harness(two());
    h.run();
    let before = craft_ui::node_editor::layout(&h.state().graph.nodes(), &[])[&1];
    focus(&mut h, Part::Node(1));
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowDown);
    let pos = h.state().graph.nodes.iter().find(|n| n.0 == 1).and_then(|n| n.2).unwrap();
    assert_eq!(pos, [before[0] + craft_ui::node_editor::NUDGE, before[1] + craft_ui::node_editor::NUDGE]);
    assert_eq!(h.state().undo.len(), 2, "each move is a step");
    assert_eq!(focused_label(&h), "Beta, Toy node", "arrows move the node, not the focus");
    press(&mut h, Key::Delete);
    assert_eq!(h.state().graph.nodes.len(), 1);
    assert_eq!(h.state().editor.announcement, "Beta removed");
    assert!(focused_label(&h).starts_with("Node graph"), "the focus goes back to the canvas");
}

#[trial]
fn the_canvas_pans_and_zooms_from_the_keyboard() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Canvas);
    press(&mut h, Key::ArrowRight);
    assert!(h.state().editor.pan.x > 0.0);
    press(&mut h, Key::Plus);
    assert!(h.state().editor.zoom() > 1.0);
    press(&mut h, Key::Num0);
    assert_eq!((h.state().editor.pan, h.state().editor.zoom()), (egui::Vec2::ZERO, 1.0));
    assert!(h.state().undo.is_empty(), "the view is not an edit");
    assert!(focused_label(&h).starts_with("Node graph"));
}

#[trial]
fn the_node_browser_searches_chooses_with_arrows_and_adds_with_enter() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    assert!(h.state().editor.wants_escape());
    assert_eq!(focused_label(&h), "Search nodes");
    h.get_by_role_and_label(Role::ListBoxOption, "Wave, Sources");
    // Searching by category leaves Clamp and Remap; Down picks the second.
    h.event(egui::Event::Text("math".into()));
    h.run();
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "Wave, Sources").is_none());
    press(&mut h, Key::ArrowDown);
    assert!(h.get_by_role_and_label(Role::ListBoxOption, "Remap, Maths").accesskit_node().is_selected() == Some(true));
    assert_eq!(h.state().editor.announcement, "Remap, Maths");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.nodes.last().map(|n| n.1.clone()), Some("Remap".into()));
    assert!(!h.state().editor.wants_escape());
    assert!(focused_label(&h).starts_with("Node graph"));
    // Esc closes the browser without adding anything.
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    press(&mut h, Key::Escape);
    assert!(!h.state().editor.wants_escape());
    assert_eq!(h.state().graph.nodes.len(), 3);
}

#[trial]
fn limits_are_checked_before_an_edit_is_made() {
    let mut h = harness(two());
    h.state_mut().limits = Limits { max_nodes: 2, max_links: 1 };
    h.run();
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.nodes.len(), 2, "no third node");
    assert_eq!(h.state().editor.announcement, "Not added: a graph holds at most 2 nodes");
    // One link is allowed; a second new link is not, but replacing the first one is.
    for (from, to, input) in [(0, 1, 0), (0, 1, 1), (0, 1, 0)] {
        focus(&mut h, Part::Output(from, 0));
        press(&mut h, Key::Enter);
        focus(&mut h, Part::Input(to, input));
        press(&mut h, Key::Enter);
    }
    assert_eq!(h.state().graph.links, vec![Link { from: 0, output: 0, to: 1, input: 0 }]);
    assert_eq!(h.state().undo.len(), 2, "the first link, then the replacement; the second new link was refused");
}

#[trial]
fn the_layout_places_nodes_in_columns_and_survives_a_loop() {
    use craft_ui::node_editor::layout;
    let mut g = Toy::default();
    for t in ["A", "B", "C"] {
        g.add(t);
    }
    g.links = vec![Link { from: 0, output: 0, to: 1, input: 0 }, Link { from: 1, output: 0, to: 2, input: 0 }];
    let p = layout(&g.nodes(), &g.links());
    assert!(p[&0][0] < p[&1][0] && p[&1][0] < p[&2][0], "{p:?}");
    // A loop from a host that let one through still finishes.
    g.links.push(Link { from: 2, output: 0, to: 0, input: 1 });
    assert_eq!(layout(&g.nodes(), &g.links()).len(), 3);
}

/// A host's text: English with the canvas and node names in another wording.
struct Host;

impl NodeEditorText for Host {
    fn add_node(&self) -> String {
        English.add_node()
    }
    fn reset_view(&self) -> String {
        English.reset_view()
    }
    fn status(&self, nodes: usize, links: usize, zoom_percent: f32) -> String {
        English.status(nodes, links, zoom_percent)
    }
    fn canvas(&self, nodes: usize, links: usize) -> String {
        format!("Graphe, {nodes} nœuds, {links} liens")
    }
    fn node(&self, title: &str, kind: &str) -> String {
        format!("{title}, nœud {kind}")
    }
    fn selected(&self, title: &str) -> String {
        format!("{title} choisi")
    }
    fn removed(&self, title: &str) -> String {
        English.removed(title)
    }
    fn input_linked(&self, input: &str, title: &str, from: &str) -> String {
        English.input_linked(input, title, from)
    }
    fn input_not_linked(&self, input: &str, title: &str) -> String {
        English.input_not_linked(input, title)
    }
    fn output(&self, output: &str, title: &str, links: usize) -> String {
        English.output(output, title, links)
    }
    fn unlinked(&self, input: &str, title: &str) -> String {
        English.unlinked(input, title)
    }
    fn input_hint_linked(&self, input: &str, from: &str) -> String {
        English.input_hint_linked(input, from)
    }
    fn input_hint_not_linked(&self, input: &str) -> String {
        English.input_hint_not_linked(input)
    }
    fn linking_from(&self, output: &str, title: &str) -> String {
        English.linking_from(output, title)
    }
    fn link_cancelled(&self) -> String {
        English.link_cancelled()
    }
    fn too_many_links(&self, max: usize) -> String {
        English.too_many_links(max)
    }
    fn cannot_link(&self, from: &str, input: &str, to: &str) -> String {
        English.cannot_link(from, input, to)
    }
    fn linked(&self, input: &str, to: &str, from: &str) -> String {
        English.linked(input, to, from)
    }
    fn browser_title(&self) -> String {
        English.browser_title()
    }
    fn search_hint(&self) -> String {
        English.search_hint()
    }
    fn search_name(&self) -> String {
        English.search_name()
    }
    fn close_browser(&self) -> String {
        English.close_browser()
    }
    fn entry(&self, title: &str, category: &str) -> String {
        English.entry(title, category)
    }
    fn no_match(&self) -> String {
        English.no_match()
    }
    fn too_many_nodes(&self, max: usize) -> String {
        English.too_many_nodes(max)
    }
    fn added(&self, title: &str) -> String {
        English.added(title)
    }
}

#[trial]
fn the_host_text_names_the_tree_and_the_announcements() {
    let state = State { graph: two(), editor: NodeEditor::default(), limits: Limits::default(), undo: Vec::new() };
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 600.0)).with_context_setup(install).build_ui_state(
        |ui, s: &mut State| {
            for e in s.editor.show_with_text(ui, "toy", &s.graph, s.limits, &Host) {
                s.graph.apply(&e);
            }
        },
        state,
    );
    h.run();
    h.get_by_role_and_label(Role::Canvas, "Graphe, 2 nœuds, 0 liens");
    assert!(h.query_by_role_and_label(Role::Group, "Alpha, Toy node").is_none(), "no English name is left");
    focus(&mut h, Part::Node(0));
    assert_eq!(focused_label(&h), "Alpha, nœud Toy");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().editor.announcement, "Alpha choisi");
}

#[trial]
fn the_zoom_stays_in_range_and_a_broken_view_recovers() {
    let mut e = NodeEditor::default();
    e.set_zoom(0.0);
    assert!(e.zoom() > 0.0, "never zero: the canvas divides by it");
    e.set_zoom(f32::NAN);
    assert!(e.zoom().is_finite());
    e.set_zoom(1e9);
    assert!(e.zoom() <= craft_ui::node_editor::ZOOM_RANGE.1);
    // a pan that is not finite is reset on the next frame
    let mut h = harness(two());
    h.state_mut().editor.pan = egui::vec2(f32::NAN, f32::INFINITY);
    h.run();
    assert!(h.state().editor.pan.x.is_finite() && h.state().editor.pan.y.is_finite());
}

/// Where node `id` sits on screen, as a share of the 900-pixel-wide canvas (0: its left edge).
fn screen_x(h: &Harness<'static, State>, id: u64) -> f32 {
    let x = h.state().graph.nodes.iter().find(|n| n.0 == id).and_then(|n| n.2).map_or(0.0, |p| p[0]);
    (x - h.state().editor.pan.x) * h.state().editor.zoom() / 900.0
}

#[trial]
fn a_node_moved_from_the_keyboard_stays_in_sight_and_mouse_panning_is_left_alone() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Node(0));
    // 60 nudges right: far past the right edge of the canvas
    for _ in 0..60 {
        press(&mut h, Key::ArrowRight);
    }
    let x = screen_x(&h, 0);
    assert!((0.0..1.0).contains(&x), "the moved node is on screen: {x}");
    assert!(h.state().editor.pan.x > 0.0, "the view followed it");
    assert!(focused_label(&h).starts_with("Alpha"));
    // panning the view away (as a mouse drag does) is not undone while the focus stays put
    h.state_mut().editor.pan.x -= 2000.0;
    let panned = h.state().editor.pan;
    h.run();
    h.run();
    assert_eq!(h.state().editor.pan, panned, "no snap back");
    // focus moving to a port of a node out of sight brings that node in
    focus(&mut h, Part::Output(0, 0));
    assert!((0.0..1.0).contains(&screen_x(&h, 0)), "the port's node is on screen");
}

#[trial]
fn a_link_being_made_ends_when_its_node_goes() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Output(0, 0));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().editor.pending, Some((0, 0)));
    // the host removes the node (its own undo, a script): the link being made is dropped
    h.state_mut().graph.nodes.retain(|n| n.0 != 0);
    h.run();
    assert_eq!(h.state().editor.pending, None);
    // deleting the node from the keyboard drops it too
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Output(0, 0));
    press(&mut h, Key::Enter);
    focus(&mut h, Part::Node(0));
    press(&mut h, Key::Delete);
    assert_eq!(h.state().editor.pending, None);
    // so Enter on an input links nothing
    focus(&mut h, Part::Input(1, 0));
    press(&mut h, Key::Enter);
    assert!(h.state().graph.links.is_empty());
}

#[trial]
fn the_node_browser_closes_when_the_focus_leaves_it_and_a_click_on_an_entry_still_adds() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    assert!(h.state().editor.wants_escape());
    // a click on the canvas takes the focus: the browser closes
    h.get_by_role(Role::Canvas).click();
    h.run();
    h.run();
    assert!(!h.state().editor.wants_escape(), "closed");
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "Wave, Sources").is_none());
    // a click on an entry adds it
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "Wave, Sources").click();
    h.run();
    h.run();
    assert_eq!(h.state().graph.nodes.last().map(|n| n.1.clone()), Some("Wave".into()));
    assert!(!h.state().editor.wants_escape());
}

#[trial]
fn tab_out_of_the_node_browser_closes_it_with_the_pointer_over_it_and_its_close_button_closes_it() {
    let open = |h: &mut Harness<'static, State>| {
        focus(h, Part::Canvas);
        h.key_press_modifiers(Modifiers::SHIFT, Key::A);
        h.run();
        h.run();
        assert!(h.state().editor.wants_escape());
    };
    let mut h = harness(two());
    h.run();
    open(&mut h);
    // the pointer rests on an entry while Tab moves the focus: no click, so the browser closes
    h.get_by_role_and_label(Role::ListBoxOption, "Wave, Sources").hover();
    h.run();
    press(&mut h, Key::Tab);
    assert!(!h.state().editor.wants_escape(), "Tab left the browser");
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "Wave, Sources").is_none());
    // the close button closes it and adds nothing
    open(&mut h);
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run();
    h.run();
    assert!(!h.state().editor.wants_escape(), "closed");
    assert_eq!(h.state().graph.nodes.len(), 2);
}

#[trial]
fn the_layout_places_a_node_without_a_position_clear_of_the_placed_ones() {
    use craft_ui::node_editor::layout;
    // Alpha moved a little right of its column's slot; Beta has no position
    let mut g = two();
    g.nodes[0].2 = Some([40.0, 20.0]);
    let p = layout(&g.nodes(), &g.links());
    assert_eq!(p[&0], [40.0, 20.0], "the host's position stays");
    let alpha_bottom = 20.0 + 34.0 + 20.0 * 2.0 + 6.0;
    assert!(p[&1][1] >= alpha_bottom, "Beta is below Alpha: {p:?}");
    // a placed node out of the way leaves the slot free
    g.nodes[0].2 = Some([20.0, 500.0]);
    assert_eq!(layout(&g.nodes(), &g.links())[&1], [20.0, 20.0]);
    // so does one in another column
    g.nodes[0].2 = Some([400.0, 20.0]);
    assert_eq!(layout(&g.nodes(), &g.links())[&1], [20.0, 20.0]);
}

#[trial]
fn a_drag_of_a_node_that_goes_does_not_block_panning() {
    let mut h = harness(two());
    h.run();
    let alpha = h.get_by_role_and_label(Role::Group, &English.node("Alpha", "Toy")).rect().center();
    h.hover_at(alpha);
    h.run();
    h.drag_at(alpha);
    h.run();
    h.hover_at(alpha + egui::vec2(40.0, 0.0));
    h.run();
    h.run();
    // the host removes the node mid-drag
    h.state_mut().graph.nodes.retain(|n| n.0 != 0);
    h.run();
    h.drop_at(alpha + egui::vec2(40.0, 0.0));
    h.run();
    // a drag on the empty canvas pans
    let start = h.state().editor.pan;
    let empty = egui::pos2(800.0, 500.0);
    h.hover_at(empty);
    h.run();
    h.drag_at(empty);
    h.run();
    h.hover_at(empty - egui::vec2(60.0, 0.0));
    h.run();
    h.drop_at(empty - egui::vec2(60.0, 0.0));
    h.run();
    assert!(h.state().editor.pan.x > start.x, "panned: {:?} -> {:?}", start, h.state().editor.pan);
}

#[trial]
fn the_layout_keeps_every_position_past_its_cap() {
    use craft_ui::node_editor::layout;
    let mut g = Toy::default();
    for i in 0..4100 {
        g.add(&format!("N{i}"));
    }
    let last = g.nodes.len() - 1;
    g.nodes[last].2 = Some([1234.0, 5678.0]);
    let p = layout(&g.nodes(), &g.links());
    assert_eq!(p.len(), 4100, "every node is placed");
    assert_eq!(p[&(last as u64)], [1234.0, 5678.0]);
}

#[trial]
fn the_canvas_answers_to_its_part_id() {
    let mut h = harness(two());
    h.run();
    let canvas = NodeEditor::part_id("toy", Part::Canvas);
    h.ctx.memory_mut(|m| m.request_focus(canvas));
    h.run();
    h.run();
    assert!(h.ctx.memory(|m| m.has_focus(canvas)));
    let focused = h.query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).map(|n| n.accesskit_node().role());
    assert_eq!(focused, Some(Role::Canvas));
}

#[trial]
fn a_link_being_made_ends_when_its_output_goes() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Output(0, 0));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().editor.pending, Some((0, 0)));
    // the host takes the output away and keeps the node
    h.state_mut().graph.no_outputs.push(0);
    h.run();
    assert_eq!(h.state().editor.pending, None);
    focus(&mut h, Part::Input(1, 0));
    press(&mut h, Key::Enter);
    assert!(h.state().graph.links.is_empty(), "no link from the output that went");
}

#[trial]
fn typing_and_enter_in_one_frame_add_from_the_new_query() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    h.get_by_label("Search nodes").type_text("Clamp");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().graph.nodes.last().map(|n| n.1.clone()), Some("Clamp".into()));
}

#[trial]
fn enter_with_no_match_keeps_the_search_focused_and_esc_still_closes_the_browser() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    h.get_by_label("Search nodes").type_text("zzz");
    h.run();
    press(&mut h, Key::Enter);
    // nothing added; the browser stays open with the focus back in the search
    assert_eq!(h.state().graph.nodes.len(), 2);
    assert!(h.state().editor.wants_escape());
    assert_eq!(focused_label(&h), "Search nodes");
    assert_eq!(h.state().editor.announcement, "No node matches.");
    // so Esc still closes it, and the focus returns to the canvas
    press(&mut h, Key::Escape);
    assert!(!h.state().editor.wants_escape(), "Esc closed the browser");
    assert!(h.query_by_label("Search nodes").is_none());
    assert!(focused_label(&h).starts_with("Node graph"));
    assert_eq!(h.state().graph.nodes.len(), 2);
}
