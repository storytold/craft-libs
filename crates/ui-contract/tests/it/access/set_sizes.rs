//! The size of a set is on the node that holds the set, where AccessKit's platform adapters read it: its items state
//! their place in the set and no size.

use craft_behavior::PartKey;
use craft_ui::contract::{Access, Common, Component, Cx, MeasureCx, Name, PaintUi, Props as _, Role, SetPosition, Show as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Rect, Response, Vec2};

/// A node of the outline: its name, its role, the name of the node it hangs under and its place in its set.
type Line = (&'static str, Role, Option<&'static str>, Option<SetPosition>);

const LINE: PartKey = PartKey::new("line");
const LIST: &str = "Outline";

/// A list whose nodes are the lines it is given.
#[derive(craft_ui::contract::Component)]
struct Outline {
    #[common]
    common: Common,
    lines: Vec<Line>,
}

impl Component for Outline {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: OutlineStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(300.0, 200.0)
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, _: &Cx<'_, Self>) {}

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for (at, (name, role, under, position)) in self.lines.iter().enumerate() {
            let top = cx.rect.min.y + 20.0 * at as f32;
            let node = access.node(LINE.at(at as u64), *role).bounds(Rect::from_min_size(Pos2::new(cx.rect.min.x, top), Vec2::new(300.0, 20.0)));
            if let Some(holder) = under.and_then(|under| self.lines.iter().position(|line| line.0 == under)) {
                node.under(LINE.at(holder as u64));
            }
            node.name = Name::Text((*name).to_owned());
            node.position = *position;
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Place `index` in a set of `size`.
fn place(index: usize, size: usize) -> Option<SetPosition> {
    Some(SetPosition::new(index).of(size))
}

/// The fixture of the outline of `lines`.
fn shown(lines: &[Line]) -> Fixture {
    let lines = lines.to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let _ = Outline { common: Common::new(), lines: lines.clone() }.label(LIST).show(ui);
    });
    fixture.settle();
    fixture
}

/// The node named `name`.
fn node(fixture: &Fixture, name: &str) -> NodeKey {
    let tree = fixture.tree();
    tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name)).unwrap_or_else(|| panic!("no node is named {name}"))
}

/// Each holder has the size of the set it holds, past a generic container, which AccessKit's adapters pass over. An item
/// that holds a set of its own has that set's size and is still counted in its own holder's.
#[trial]
fn a_holder_has_the_size_of_the_set_it_holds() {
    let fixture = shown(&[
        ("Plan", Role::LIST_ITEM, None, place(0, 3)),
        ("Build", Role::LIST_ITEM, None, place(1, 3)),
        ("Walls", Role::LIST_ITEM, Some("Build"), place(0, 2)),
        ("Roof", Role::LIST_ITEM, Some("Build"), place(1, 2)),
        ("Shell", Role::PASS_THROUGH, None, None),
        ("Move in", Role::LIST_ITEM, Some("Shell"), place(2, 3)),
    ]);
    let tree = fixture.tree();
    let sizes = [LIST, "Plan", "Build", "Walls", "Roof", "Move in"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [Some(3), None, Some(2), None, None, None], "the size is on the holders alone");
    let places = ["Plan", "Build", "Walls", "Roof", "Move in"].map(|name| tree.position_of(node(&fixture, name)));
    assert_eq!(places, [Some((0, 3)), Some((1, 3)), Some((0, 2)), Some((1, 2)), Some((2, 3))]);
}

/// One node has room for one size: the items of two sets that share a holder keep their sizes, and the holder has none
/// that would be wrong for one of the sets. So does an item beside one that states no size.
#[trial]
fn items_that_state_different_sizes_keep_them() {
    let fixture = shown(&[("Red", Role::LIST_ITEM, None, place(0, 2)), ("Small", Role::LIST_ITEM, None, place(0, 4))]);
    let tree = fixture.tree();
    let sizes = [LIST, "Red", "Small"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [None, Some(2), Some(4)]);
    assert_eq!(["Red", "Small"].map(|name| tree.position_of(node(&fixture, name))), [Some((0, 2)), Some((0, 4))]);

    let fixture = shown(&[("Red", Role::LIST_ITEM, None, place(0, 2)), ("Loose", Role::LIST_ITEM, None, Some(SetPosition::new(0)))]);
    let tree = fixture.tree();
    let sizes = [LIST, "Red", "Loose"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [None, Some(2), None]);
}

/// AccessKit's adapters look past a holder that has no size, so a set of an unknown size takes the sizes off all that
/// holds it: its items would be counted in the outer set. The outer set's other items keep their size.
#[trial]
fn a_set_of_an_unknown_size_is_not_given_the_outer_sets() {
    let fixture = shown(&[
        ("Plan", Role::LIST_ITEM, None, place(0, 2)),
        ("Build", Role::LIST_ITEM, None, place(1, 2)),
        ("Walls", Role::LIST_ITEM, Some("Build"), Some(SetPosition::new(0))),
    ]);
    let tree = fixture.tree();
    let sizes = [LIST, "Plan", "Build", "Walls"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [None, Some(2), None, None]);
}

/// A list whose size a host wrote keeps it. The runtime's items in it that state another size keep theirs and are
/// counted by it, and one that holds a set has that set's size. Items that state the host's size leave it to the list.
#[trial]
fn a_size_the_host_wrote_on_a_list_stays_beside_the_items_own() {
    let under_nine = |lines: Vec<Line>| {
        let mut fixture = Fixture::new(move |ui| {
            let list = Outline { common: Common::new(), lines: lines.clone() }.label(LIST).show(ui);
            ui.ctx().accesskit_node_builder(list.id, |node| node.set_size_of_set(9));
        });
        fixture.settle();
        fixture
    };
    for (red, small) in [(2, 4), (2, 2), (9, 9)] {
        let fixture = under_nine(vec![("Red", Role::LIST_ITEM, None, place(0, red)), ("Small", Role::LIST_ITEM, None, place(1, small))]);
        let tree = fixture.tree();
        let sizes = [LIST, "Red", "Small"].map(|name| tree.set_size_of(node(&fixture, name)));
        let kept = |size: usize| (size != 9).then_some(size);
        assert_eq!(sizes, [Some(9), kept(red), kept(small)], "items of {red} and {small}");
        let places = ["Red", "Small"].map(|name| tree.position_of(node(&fixture, name)));
        assert_eq!(places, [Some((0, red)), Some((1, small))], "items of {red} and {small}");
    }

    let fixture = under_nine(vec![("Build", Role::LIST_ITEM, None, place(0, 2)), ("Walls", Role::LIST_ITEM, Some("Build"), place(0, 3))]);
    let tree = fixture.tree();
    let sizes = [LIST, "Build", "Walls"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [Some(9), Some(3), None]);
    assert_eq!(["Build", "Walls"].map(|name| tree.position_of(node(&fixture, name))), [Some((0, 2)), Some((0, 3))]);

    // A set of an unknown size takes the size off the item that holds it, and not off the host's list.
    let fixture =
        under_nine(vec![("Build", Role::LIST_ITEM, None, place(0, 2)), ("Walls", Role::LIST_ITEM, Some("Build"), Some(SetPosition::new(0)))]);
    let tree = fixture.tree();
    let sizes = [LIST, "Build", "Walls"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [Some(9), None, None]);
    assert_eq!(["Build", "Walls"].map(|name| tree.position_of(node(&fixture, name))), [Some((0, 2)), None]);
}

/// AccessKit's adapters pass over a generic container that a host gave a size, so it does not keep the outer size from
/// the items of a set of an unknown size: the outer list has none either.
#[trial]
fn a_size_on_a_generic_container_does_not_stand_for_the_set_in_it() {
    let mut fixture = Fixture::new(|ui| {
        let lines = vec![
            ("Plan", Role::LIST_ITEM, None, place(0, 2)),
            ("Shell", Role::PASS_THROUGH, None, None),
            ("Build", Role::LIST_ITEM, Some("Shell"), place(1, 2)),
            ("Walls", Role::LIST_ITEM, Some("Build"), Some(SetPosition::new(0))),
        ];
        let list = Outline { common: Common::new(), lines }.label(LIST).show(ui);
        let shell = craft_ui::runtime::access::sub_node_id(list.id, LINE.at(1));
        ui.ctx().accesskit_node_builder(shell, |node| node.set_size_of_set(7));
    });
    fixture.settle();
    let tree = fixture.tree();
    let sizes = [LIST, "Plan", "Build", "Walls"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [None, Some(2), None, None], "no size above the unknown set");
}

/// A node a host writes itself has the size of what it holds, as AccessKit asks, also when it has a place in a set.
#[trial]
fn a_node_the_host_wrote_keeps_its_size() {
    let mut fixture = Fixture::new(|ui| {
        let list = ui.scope_id().with("list");
        let branch = list.with("branch");
        ui.ctx().register_accesskit_parent(branch, list);
        for (id, size) in [(list, 2), (branch, 3)] {
            ui.ctx().accesskit_node_builder(id, |node| {
                node.set_role(accesskit::Role::List);
                node.set_label(if id == list { "Host list" } else { "Host branch" });
                node.set_size_of_set(size);
                if id == branch {
                    node.set_position_in_set(0);
                }
            });
        }
    });
    fixture.settle();
    let sizes = ["Host list", "Host branch"].map(|name| fixture.tree().set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [Some(2), Some(3)]);
}

/// An item that has to keep its size and holds a set too has room for one of the two sizes: it states none, which reads
/// as an unknown size, and not the size of the wrong set. What it holds keeps its own.
#[trial]
fn an_item_never_states_the_size_of_what_it_holds_as_its_own() {
    let fixture = shown(&[
        ("Red", Role::LIST_ITEM, None, place(0, 2)),
        ("Small", Role::LIST_ITEM, None, place(2, 4)),
        ("Thin", Role::LIST_ITEM, Some("Small"), place(0, 3)),
    ]);
    let tree = fixture.tree();
    let sizes = [LIST, "Red", "Small", "Thin"].map(|name| tree.set_size_of(node(&fixture, name)));
    assert_eq!(sizes, [None, Some(2), None, Some(3)]);
    assert_eq!(tree.position_of(node(&fixture, "Small")), None, "its size is not known");
}
