//! `MediaBin` drops from another list and the List view's status marks.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::ColumnKey;
use craft_behavior::keyed;
use craft_browse::ui::bin::{BinEntry, BinItem, BinModel, BinView, OpenHow};
use craft_browse::ui::{BinEvent, BinState, MediaBin};
use craft_ui::contract::{Bind, ListDrag, ShowCollection as _};
use craft_ui::list::{List, ListRow};
use craft_ui::testing::{Fixture, trial};
use craft_ui::tile_grid::{TileStatus, TileWords};
use egui::{Key, Modifiers, vec2};

/// Bin 1 holds the bin 3 and the item 10; bin 2 holds the item 20.
struct Project;

impl BinModel<u32> for Project {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        match parent {
            None => out.extend([BinEntry::Bin(1), BinEntry::Bin(2)]),
            Some(1) => out.extend([BinEntry::Bin(3), BinEntry::Item(10)]),
            Some(2) => out.push(BinEntry::Item(20)),
            _ => {}
        }
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        item.name = match key {
            1 => "Footage",
            2 => "Archive",
            3 => "Interviews",
            10 => "Beach.mov",
            _ => "Old beach.mov",
        }
        .to_owned();
    }

    fn cell(&self, _: &u32, _: &ColumnKey) -> String {
        String::new()
    }

    fn is_bin(&self, key: &u32) -> bool {
        *key < 10
    }

    fn parent(&self, key: &u32) -> Option<u32> {
        match key {
            3 | 10 => Some(1),
            20 => Some(2),
            _ => None,
        }
    }

    fn count(&self, bin: &u32) -> usize {
        usize::from(*bin != 3)
    }
}

/// The bin `into` the drop of item 20 reported, dropped from another list on the bin showing bin 1 in `view` at
/// `down` points under the Beach.mov row; `None` when it reported no drop.
fn dropped(view: BinView, down: f32) -> Option<Option<u32>> {
    let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
    let events = seen.clone();
    let mut state = BinState::<u32> { shown: Some(1), ..Default::default() };
    state.settings.view = view;
    let mut fixture = Fixture::new(move |ui| {
        let other = [20u32];
        let _ = List::<u32>::new("Other").natural_height(true).drag_payload(|drag: &ListDrag<u32>| Some(drag.clone())).show_items(
            ui,
            &keyed(&other, |n: &u32| *n),
            &mut |_, _| ListRow::new("Old beach.mov"),
        );
        events.borrow_mut().extend(MediaBin::new("Project", Bind::bound(&mut state), &Project).show(ui).events);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let from = fixture.by_label("Old beach.mov").expect("the other list's row").center();
    let to = fixture.by_label("Beach.mov").expect("the bin's item").center() + vec2(0.0, down);
    fixture.drag_at(from, to - from).settle();
    seen.borrow().iter().find_map(|event| match event {
        BinEvent::Drop { items, into } if items == &[20] => Some(*into),
        _ => None,
    })
}

/// A drag from another list dropped on an item or on the empty background of the List and Icon views goes into the
/// bin shown.
#[trial]
fn a_foreign_drop_off_the_bins_goes_into_the_shown_bin() {
    for view in [BinView::List, BinView::Icon] {
        for (down, place) in [(0.0, "an item"), (160.0, "the empty background")] {
            let into = dropped(view, down);
            assert!(matches!(into, Some(None | Some(1))), "{view:?}, a drop on {place}: {into:?}");
        }
    }
}

/// Three items at the root: one offline, one whose picture failed, one fine.
struct Statuses;

impl BinModel<u32> for Statuses {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        if parent.is_none() {
            out.extend([BinEntry::Item(1), BinEntry::Item(2), BinEntry::Item(3)]);
        }
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        (item.name, item.status) = match key {
            1 => ("Gone.mov".to_owned(), TileStatus::Offline(None)),
            2 => ("Broken.mov".to_owned(), TileStatus::Failed),
            _ => ("Fine.mov".to_owned(), TileStatus::Normal),
        };
        if *key == 1 {
            item.status_tip = Some("Media is unavailable".into());
        }
    }

    fn cell(&self, _: &u32, _: &ColumnKey) -> String {
        String::new()
    }

    fn is_bin(&self, _: &u32) -> bool {
        false
    }

    fn parent(&self, _: &u32) -> Option<u32> {
        None
    }

    fn count(&self, _: &u32) -> usize {
        0
    }
}

/// The List view names an item's status in words beside its colour, so an offline or failed item never reads as
/// colour alone.
#[trial]
fn the_list_view_names_an_items_status() {
    let mut fixture = Fixture::new(|ui| {
        let mut state = BinState::<u32>::default();
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Statuses).show(ui);
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let words = TileWords::default();
    let described = |name: &str| {
        let row = fixture.by_label(name).unwrap_or_else(|| panic!("the row {name}"));
        fixture.tree().description_of(row.node).unwrap_or_default().to_owned()
    };
    for (name, status) in [("Gone.mov", "Media is unavailable"), ("Broken.mov", words.failed.as_str())] {
        let text = described(name);
        assert!(text.contains(status), "{name} is described as {text:?}, without {status:?}");
    }
    let fine = described("Fine.mov");
    assert!(!fine.contains(words.offline.as_str()) && !fine.contains(words.failed.as_str()), "Fine.mov is described as {fine:?}");
}

/// Both activation paths use the host's rule, or the platform modifier rule when none is supplied.
#[trial]
fn a_bin_opens_as_the_host_rule_says() {
    for (view, enter, custom, mods, expected) in [
        (BinView::List, true, true, Modifiers::NONE, OpenHow::NewTab),
        (BinView::Icon, false, true, Modifiers::SHIFT, OpenHow::NewWindow),
        (BinView::Freeform, true, true, Modifiers::NONE, OpenHow::NewTab),
        (BinView::List, true, false, Modifiers::NONE, OpenHow::InPlace),
        (BinView::List, true, false, Modifiers::SHIFT, OpenHow::NewTab),
        (BinView::List, true, false, Modifiers::COMMAND, OpenHow::NewWindow),
    ] {
        let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
        let events = seen.clone();
        let mut state = BinState::<u32>::default();
        state.settings.view = view;
        let mut fixture = Fixture::new(move |ui| {
            let bin = MediaBin::new("Project", Bind::bound(&mut state), &Project);
            let bin = if custom { bin.open_how(|mods| if mods.shift { OpenHow::NewWindow } else { OpenHow::NewTab }) } else { bin };
            events.borrow_mut().extend(bin.show(ui).events);
        });
        fixture.room(vec2(600.0, 400.0)).settle();
        let at = fixture.by_label("Footage").expect("the bin").center();
        if enter {
            fixture.click_at(at);
            seen.borrow_mut().clear();
            fixture.key(Key::Enter, mods);
        } else {
            fixture.hold(mods).click_at(at).click_at(at);
        }
        assert!(
            seen.borrow().iter().any(|event| matches!(event, BinEvent::OpenBin { key: 1, how, .. } if *how == expected)),
            "{view:?}, enter={enter}, custom={custom}, {mods:?}: {:?}",
            seen.borrow()
        );
    }
}
