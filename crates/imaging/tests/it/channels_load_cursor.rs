//! Cmd/Ctrl over a channel's thumbnail shows the load-selection cursor, with the mark of the operation a click makes.

use craft_behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
use craft_ui::list::ThumbTarget;
use craft_ui::testing::pointer::part_rect_of_node;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Vec2};

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsPanel};

fn panel() -> Fixture {
    let rows = [(0_u8, ChannelKind::Composite, "RGB"), (1, ChannelKind::Color, "Red")].map(|(key, kind, name)| ChannelRow::new(key, kind, name));
    let mut fixture = Fixture::new(move |ui| {
        let _ = ChannelsPanel::new(&rows).show(ui);
    });
    fixture.room(Vec2::new(900.0, 700.0)).idle(6);
    fixture
}

/// The middle of the thumbnail of the row named `name`.
fn thumb(fixture: &Fixture, name: &str) -> Pos2 {
    let row = fixture.by_label(name).unwrap_or_else(|| panic!("no row named {name:?}"));
    part_rect_of_node(fixture.ctx(), row.node.into(), ThumbTarget::First.part()).unwrap_or_else(|| panic!("no thumbnail in {name:?}")).center()
}

/// With Cmd/Ctrl held over a channel's thumbnail, the cursor is the pointing hand with the mark of the operation the
/// click makes: none for a new selection, a plus with Shift, a minus with Alt, a cross with both. Once Cmd/Ctrl is
/// released it is none of them, not even the cross the step before left.
#[trial]
fn cmd_over_a_channel_thumbnail_shows_the_load_cursor() {
    let mut fixture = panel();
    let at = thumb(&fixture, "RGB");
    let cursor_over = |fixture: &mut Fixture, mods: Modifiers| {
        fixture.hold(mods);
        fixture.frame(vec![pointer::moved(at)]).idle(2);
        let cursor = craft_ui::runtime::cursor::current(fixture.ctx());
        fixture.hold(Modifiers::NONE);
        cursor
    };
    let badged = |badge| Some(Cursor::Painted(PaintedCursor::badged(CursorIcon::PointingHand, badge)));
    assert_eq!(cursor_over(&mut fixture, Modifiers::COMMAND), Some(Cursor::System(CursorIcon::PointingHand)), "a new selection");
    assert_eq!(cursor_over(&mut fixture, Modifiers::COMMAND | Modifiers::SHIFT), badged(CursorBadge::Add), "Shift adds");
    assert_eq!(cursor_over(&mut fixture, Modifiers::COMMAND | Modifiers::ALT), badged(CursorBadge::Subtract), "Alt subtracts");
    assert_eq!(cursor_over(&mut fixture, Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT), badged(CursorBadge::Intersect), "both intersect");
    let loads =
        [Some(Cursor::System(CursorIcon::PointingHand)), badged(CursorBadge::Add), badged(CursorBadge::Subtract), badged(CursorBadge::Intersect)];
    let released = cursor_over(&mut fixture, Modifiers::NONE);
    assert!(!loads.contains(&released), "no Cmd, none of the load cursors: {released:?}");
}
