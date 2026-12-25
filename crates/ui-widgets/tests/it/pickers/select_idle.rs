//! A Select in a memoized view: once a pick has closed its list, the view runs only while the close animates, and
//! idle frames after it replay the view.

use craft_ui::contract::{Bind, Entry, MemoProps, MemoView, Outbox, Role, Show as _};
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use egui::Ui;
use std::cell::Cell;
use std::rc::Rc;

/// More frames than any close animation takes at the fixture's frame rate.
const REST_FRAMES: usize = 60;

#[derive(MemoProps)]
struct Picker<'a> {
    value: u8,
    picks: Outbox<'a, u8>,
}

fn picker(props: &mut Picker<'_>, ui: &mut Ui) {
    let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three")];
    let shown = Select::new("Pick", Bind::given(props.value), &entries).show(ui);
    if let Some(picked) = shown.events.committed() {
        props.picks.send(*picked);
    }
}

fn view_ran(fixture: &Fixture) -> bool {
    last_frame_memo_runs(fixture.ctx()).into_iter().any(|(name, _, run)| name.contains("Picker") && run == MemoRun::Ran)
}

#[trial]
fn after_a_pick_the_view_runs_only_while_something_asks_for_a_repaint() {
    let value = Rc::new(Cell::new(1u8));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut picks = Vec::new();
        let _ = MemoView::new("picker", Picker { value: shown.get(), picks: Outbox::new(&mut picks) }, picker).show(ui);
        if let Some(picked) = picks.last() {
            shown.set(*picked);
        }
    });
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    fixture.click(&field).settle();
    let two = fixture.by_label("Two").expect("the list opens");
    fixture.click(&two);
    assert_eq!(value.get(), 2, "the click picks Two");

    let mut frames = 0;
    while fixture.repaint_requested() {
        assert!(frames < REST_FRAMES, "the window comes to rest after the pick");
        fixture.frame(Vec::new());
        frames += 1;
    }
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "the pick closes the list");
    for frame in 0..3 {
        fixture.frame(Vec::new());
        assert!(!view_ran(&fixture), "idle frame {frame} after the window came to rest replays the view");
        assert!(!fixture.repaint_requested(), "and asks for no repaint");
    }
}
