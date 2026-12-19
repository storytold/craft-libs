//! `SectionList`: a pick is reported once, the list stays where it is while the body scrolls, and another section
//! opens at the top.

use craft_behavior::{DisplayOrder, ItemSource};
use craft_ui::contract::Show as _;
use craft_ui::display::Text;
use craft_ui::list::ListRow;
use craft_ui::patterns::form_dialogs::SectionList;
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Rect, Vec2};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NAMES: [&str; 4] = ["General", "Compression", "Marks", "Output"];

/// The lines of a body: more than the room shows.
const LINES: usize = 60;

/// The list's rows, keyed by position.
struct Names;

impl DisplayOrder<usize> for Names {
    fn len(&self) -> usize {
        NAMES.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        NAMES.get(at).map(|name| Cow::Borrowed(*name))
    }
}

impl ItemSource<usize> for Names {}

/// The rect of the node named `label`.
fn rect_of(fixture: &Fixture, label: &str) -> Option<Rect> {
    fixture.by_label(label).map(|target| target.rect)
}

#[trial]
fn a_pick_returns_its_key_once_and_the_list_stays_put_while_the_body_scrolls() {
    let (shown, picks) = (Rc::new(Cell::new(0_usize)), Rc::new(RefCell::new(Vec::new())));
    let (at, picked) = (Rc::clone(&shown), Rc::clone(&picks));
    let mut fixture = Fixture::new(move |ui| {
        let section = at.get();
        let key = SectionList::new("Sections", &Names, section).show(
            ui,
            |key| ListRow::new(Label::from(NAMES.get(*key).copied().unwrap_or_default())),
            |ui| {
                for line in 1..=LINES {
                    Text::new(format!("{} line {line}", NAMES.get(section).copied().unwrap_or_default())).show(ui);
                }
            },
        );
        if let Some(key) = key {
            at.set(key);
            picked.borrow_mut().push(key);
        }
    });
    let room = Vec2::new(600.0, 300.0);
    fixture.room(room);
    fixture.settle();

    let list_before = rect_of(&fixture, "Compression").expect("the list shows its rows");
    let body_before = rect_of(&fixture, "General line 1");
    let over_body = Pos2::new(room.x - 60.0, room.y / 2.0);
    for _ in 0..6 {
        fixture.frame(vec![pointer::moved(over_body), pointer::wheel(-120.0)]);
    }
    fixture.settle();
    assert_ne!(rect_of(&fixture, "General line 1"), body_before, "the wheel scrolls the body");
    assert_eq!(rect_of(&fixture, "Compression"), Some(list_before), "the list stays put while the body scrolls");
    assert!(picks.borrow().is_empty(), "scrolling picks nothing");

    let row = fixture.by_label("Compression").expect("the Compression row");
    fixture.click(&row).settle();
    assert_eq!(*picks.borrow(), vec![1], "the pick is reported once, in the pass of the pick");
    assert_eq!(shown.get(), 1, "the caller keeps the picked section");
}

/// The passes a frame may run in the scroll trial.
const PASS_BUDGET: std::num::NonZeroUsize = std::num::NonZeroUsize::new(8).expect("a nonzero pass budget");

/// Whether the node named `label` lies inside the visible room.
fn in_view(fixture: &Fixture, label: &str, room: Vec2) -> bool {
    rect_of(fixture, label).is_some_and(|rect| rect.min.y >= 0.0 && rect.max.y <= room.y)
}

/// The section list of the scroll trial, with a body longer than the room; drawn only while `visible` is set.
fn scroll_fixture(shown: Rc<Cell<usize>>, visible: Rc<Cell<bool>>, room: Vec2) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        // Room for more passes than a change of section needs, so a reset repeated in every pass shows.
        ui.ctx().options_mut(|options| options.max_passes = PASS_BUDGET);
        if !visible.get() {
            return;
        }
        let section = shown.get();
        let key = SectionList::new("Sections", &Names, section).show(
            ui,
            |key| ListRow::new(Label::from(NAMES.get(*key).copied().unwrap_or_default())),
            |ui| {
                for line in 1..=LINES {
                    Text::new(format!("{} line {line}", NAMES.get(section).copied().unwrap_or_default())).show(ui);
                }
            },
        );
        if let Some(key) = key {
            shown.set(key);
        }
    });
    fixture.room(room).settle();
    fixture
}

/// Changing sections starts the new body at the top. Hiding the same section keeps its scroll position.
#[trial]
fn another_section_opens_at_the_top() {
    let shown = Rc::new(Cell::new(0_usize));
    let visible = Rc::new(Cell::new(true));
    let room = Vec2::new(600.0, 300.0);
    let mut fixture = scroll_fixture(Rc::clone(&shown), Rc::clone(&visible), room);
    let over_body = Pos2::new(room.x - 60.0, room.y / 2.0);
    let scroll_to_end = |fixture: &mut Fixture, name: &str| {
        for _ in 0..30 {
            fixture.frame(vec![pointer::moved(over_body), pointer::wheel(-240.0)]);
        }
        fixture.settle();
        assert!(!in_view(fixture, &format!("{name} line 1"), room), "the wheel scrolls {name} away from its first line");
    };

    scroll_to_end(&mut fixture, "General");
    visible.set(false);
    fixture.advance(1.0).idle(5);
    assert!(fixture.by_label("Compression").is_none(), "the list stayed hidden past the eviction grace");
    visible.set(true);
    fixture.settle();
    assert!(!in_view(&fixture, "General line 1", room), "showing the same section again keeps its scroll position");

    let row = fixture.by_label("Compression").expect("the Compression row");
    fixture.click(&row).settle();
    assert_eq!(shown.get(), 1, "the pick shows Compression");
    assert!(in_view(&fixture, "Compression line 1", room), "a picked section opens at the top");

    scroll_to_end(&mut fixture, "Compression");
    shown.set(2);
    fixture.frame(Vec::new());
    assert!(in_view(&fixture, "Marks line 1", room), "a section the caller shows opens at the top in its first frame");
    assert!(fixture.passes() < PASS_BUDGET.get(), "the change resets the scroll once, not in every pass the frame allows");

    shown.set(0);
    fixture.frame(Vec::new());
    assert!(in_view(&fixture, "General line 1", room), "a section shown again opens at the top, not where it was left");
}

/// The height of a section row under app sizes `sizes`.
fn section_row_height(sizes: &[u8]) -> f32 {
    let mut fixture = Fixture::new(|ui| {
        SectionList::new("Sections", &Names, 0).show(
            ui,
            |key| ListRow::new(NAMES[*key]),
            |ui| {
                Text::new("Body").show(ui);
            },
        );
    });
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes).expect("valid app sizes"));
    fixture.root(root).room(Vec2::new(500.0, 400.0)).settle();
    fixture.by_label("Marks").expect("the Marks row").rect.height()
}

/// A list of sections stands as compact as a tree: its rows take `size.row.tree` (a preferences window's page list
/// that an app draws shorter than its pick lists), which follows `size.row.item` unless the app sets it.
#[trial]
fn a_section_list_row_takes_the_tree_row_height() {
    let tree = section_row_height(br#"{ "all": { "size.row.item": 36, "size.row.tree": 22 } }"#);
    let item = section_row_height(br#"{ "all": { "size.row.item": 36 } }"#);
    assert!(tree < item - 0.5, "a section row takes the shorter tree height: {tree} against {item}");
}
