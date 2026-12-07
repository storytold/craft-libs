//! A component with many parts reports each part's sub-node with work that grows with its parts, not with their
//! square: an overlay that declares a node for every anchor of a large path reports them every frame.

use craft_behavior::PartKey;
use craft_ui::contract::{Access, Common, Component, Cx, MeasureCx, Name, PartsCx, Props as _, Role, Show as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, last_pass_part_reads, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;

const DOT: PartKey = PartKey::new("dot");
/// The side of a dot's square and the number of dots in a row.
const CELL: f32 = 4.0;
const COLUMNS: u64 = 40;

/// `count` dots in rows of `COLUMNS`. The even dots get their node from `access`; the odd ones declare theirs on the
/// part, so both of the report's sources of nodes are read.
#[derive(craft_ui::contract::Component)]
struct Dots {
    #[common]
    common: Common,
    count: u64,
}

impl Component for Dots {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: DotsStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        vec2(CELL * COLUMNS as f32, CELL * self.count.div_ceil(COLUMNS) as f32)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        for at in 0..self.count {
            let min = rect.min + vec2((at % COLUMNS) as f32 * CELL, (at / COLUMNS) as f32 * CELL);
            let part = cx.part(DOT.at(at), Rect::from_min_size(min, Vec2::splat(CELL)));
            if at % 2 == 1 {
                let _ = part.node(Role::BUTTON, format!("Dot {at}"));
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        for at in (0..self.count).step_by(2) {
            access.node(DOT.at(at), Role::BUTTON).name = Name::Text(format!("Dot {at}"));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// The settled fixture showing `count` dots, and the id of their component's node.
fn dots(count: u64) -> (Fixture, Id) {
    let root = Rc::new(Cell::new(Id::NULL));
    let shown = Rc::clone(&root);
    let mut fixture = Fixture::new(move |ui| {
        shown.set(Dots { common: Common::new(), count }.label("Dots").show(ui).id);
    });
    fixture.room(vec2(CELL * COLUMNS as f32 + 40.0, CELL * count.div_ceil(COLUMNS) as f32 + 40.0));
    fixture.settle();
    let root = root.get();
    (fixture, root)
}

/// Count relation: the declarations and faces one pass's part report reads stay within a few per part, and doubling
/// the parts at most doubles them. A search of every declaration for every part reads about the square of the count.
#[trial]
fn a_part_report_reads_each_part_a_bounded_number_of_times() {
    let mut reads = Vec::new();
    for count in [400, 800] {
        let (fixture, root) = dots(count);
        for at in [0, 1, count - 1] {
            assert!(fixture.part(root, DOT.at(at)).is_some(), "dot {at} of {count} has its sub-node");
        }
        let read = last_pass_part_reads(fixture.ctx());
        assert!(read > 0, "the report of {count} dots reads their declarations");
        assert!(read <= 4 * count as u32, "the report of {count} dots reads {read} declarations and faces, more than 4 per dot");
        reads.push(read);
    }
    assert!(reads[1] <= 2 * reads[0] + 8, "twice the dots read {} declarations and faces against {}: more than twice", reads[1], reads[0]);
}
