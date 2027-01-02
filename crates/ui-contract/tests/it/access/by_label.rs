//! `Fixture::by_label` and `Fixture::by_role`: which node a label finds, in which order nodes come, and that a lookup
//! reads the latest frame.

use craft_ui::contract::Role as UiRole;
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::{Fixture, trial};
use egui::accesskit::{Action, Rect, Role};
use egui::{Id, Sense, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// An access node of the shown tree.
#[derive(Clone, Copy)]
struct Entry {
    role: Role,
    name: Option<&'static str>,
    clicks: bool,
    disabled: bool,
    hidden: bool,
    /// The entry that labels it.
    labelled_by: Option<usize>,
    /// The entry it is in.
    inside: Option<usize>,
}

impl Entry {
    /// A node that carries `name` and takes no action.
    fn text(role: Role, name: &'static str) -> Self {
        Entry { role, name: Some(name), clicks: false, disabled: false, hidden: false, labelled_by: None, inside: None }
    }

    /// A button that takes clicks.
    fn button(name: &'static str) -> Self {
        Entry { clicks: true, ..Entry::text(Role::Button, name) }
    }

    /// A button that is disabled.
    fn disabled(name: &'static str) -> Self {
        Entry { disabled: true, ..Entry::text(Role::Button, name) }
    }

    /// A field without a name of its own, labelled by the entry `caption`.
    fn field(caption: usize) -> Self {
        Entry { role: Role::TextInput, name: None, labelled_by: Some(caption), ..Entry::button("") }
    }

    fn inside(self, holder: usize) -> Self {
        Entry { inside: Some(holder), ..self }
    }
}

/// Writes the nodes of `entries` into the tree of the pass; returns the id of the node that holds them.
fn show(ui: &mut Ui, entries: &[Entry]) -> Id {
    let holder = ui.allocate_response(Vec2::new(200.0, 200.0), Sense::hover()).id;
    ui.ctx().accesskit_node_builder(holder, |node| node.set_role(Role::Group));
    for (n, entry) in entries.iter().enumerate() {
        let id = holder.with(n);
        ui.ctx().register_accesskit_parent(id, entry.inside.map_or(holder, |n| holder.with(n)));
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_role(entry.role);
            node.set_bounds(Rect::new(0.0, 20.0 * n as f64, 100.0, 20.0 * n as f64 + 20.0));
            if let Some(name) = entry.name {
                node.set_label(name);
            }
            if let Some(caption) = entry.labelled_by {
                node.set_labelled_by(vec![holder.with(caption).accesskit_id()]);
            }
            if entry.clicks {
                node.add_action(Action::Click);
            }
            if entry.disabled {
                node.set_disabled();
            }
            if entry.hidden {
                node.set_hidden();
            }
        });
    }
    holder
}

/// A fixture that shows entries a test can replace between frames.
struct Shown {
    fixture: Fixture,
    entries: Rc<RefCell<Vec<Entry>>>,
    holder: Rc<Cell<Id>>,
}

impl Shown {
    fn new(entries: Vec<Entry>) -> Self {
        let entries = Rc::new(RefCell::new(entries));
        let holder = Rc::new(Cell::new(Id::NULL));
        let (shared, held) = (entries.clone(), holder.clone());
        let mut fixture = Fixture::new(move |ui| held.set(show(ui, &shared.borrow())));
        fixture.settle();
        Shown { fixture, entries, holder }
    }

    /// The entry `label` finds.
    fn found(&self, label: &str) -> Option<usize> {
        let node = self.fixture.by_label(label)?.node;
        Some(self.entry_of(node))
    }

    fn entry_of(&self, node: NodeKey) -> usize {
        let count = self.entries.borrow().len();
        (0..count).find(|n| NodeKey::of(self.holder.get().with(*n)) == node).expect("the node is one of the entries")
    }
}

#[trial]
fn a_label_finds_the_control_before_a_disabled_one_and_before_plain_text() {
    let text = Entry::text(Role::Group, "Size");
    let button = Entry::button("Size");
    let disabled = Entry::disabled("Size");
    let caption = Entry::text(Role::Label, "Size");
    let link = Entry { role: Role::Link, ..button };
    let cases = [
        ("a field before its caption", vec![caption, Entry::field(0)], 1),
        ("a field before the link that labels it", vec![link, Entry::field(0)], 1),
        ("a field with a blank name before its caption", vec![caption, Entry { name: Some(" "), ..Entry::field(0) }], 1),
        ("the caption of a field with a name of its own", vec![caption, Entry { name: Some("Width"), ..Entry::field(0) }], 0),
        ("a control after plain text", vec![text, button], 1),
        ("a control after a disabled one", vec![disabled, button], 1),
        ("a disabled control after plain text", vec![text, disabled], 1),
        ("a disabled control after static text with an action", vec![Entry { clicks: true, ..caption }, disabled], 1),
        ("the first of two controls", vec![button, button], 0),
        ("the first of two disabled controls", vec![disabled, disabled], 0),
        ("the first of two texts", vec![text, text], 0),
        ("a control after a hidden one", vec![Entry { hidden: true, ..button }, button], 1),
        ("the first control in tree order", vec![Entry::text(Role::Group, "Tools"), button, button.inside(0)], 2),
    ];
    for (what, entries, expected) in cases {
        assert_eq!(Shown::new(entries).found("Size"), Some(expected), "{what}");
    }
}

#[trial]
fn each_label_of_one_frame_finds_its_own_node() {
    let names = ["Size", "size", "Größe", " ", "Line width"];
    let shown = Shown::new(names.into_iter().map(Entry::button).collect());
    for (n, name) in names.into_iter().enumerate() {
        assert_eq!(shown.found(name), Some(n), "{name:?}");
    }
    for missing in ["SIZE", "Line", "Line width "] {
        assert_eq!(shown.found(missing), None, "{missing:?}");
    }
}

#[trial]
fn a_lookup_after_a_frame_reads_the_new_tree() {
    let mut shown = Shown::new(vec![Entry::button("Show"), Entry::button("Size")]);
    assert_eq!((shown.found("Show"), shown.found("Hide"), shown.found("Size")), (Some(0), None, Some(1)));
    assert_eq!(shown.fixture.by_role(UiRole::BUTTON).len(), 2);

    shown.entries.replace(vec![Entry::button("Size"), Entry::button("Hide"), Entry::button("Apply")]);
    assert_eq!(shown.found("Show"), Some(0), "no frame has run, so the tree is the old one");
    shown.fixture.frame(Vec::new());
    assert_eq!((shown.found("Show"), shown.found("Hide"), shown.found("Size")), (None, Some(1), Some(0)));
    assert_eq!(shown.fixture.by_role(UiRole::BUTTON).len(), 3);
}

#[trial]
fn nodes_of_a_role_come_in_tree_order_without_hidden_ones() {
    let hidden = Entry { hidden: true, ..Entry::button("Hidden") };
    let group = Entry::text(Role::Group, "Tools");
    let shown = Shown::new(vec![group, Entry::button("Last"), Entry::button("First").inside(0), hidden, Entry::button("Below").inside(3)]);
    let buttons: Vec<usize> = shown.fixture.by_role(UiRole::BUTTON).iter().map(|target| shown.entry_of(target.node)).collect();
    assert_eq!(buttons, [2, 1]);
    assert!(shown.fixture.by_role(UiRole::SLIDER).is_empty());
}
