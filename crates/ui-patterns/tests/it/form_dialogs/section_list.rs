//! `SectionList`: a pick is reported once, the list stays where it is while the body scrolls, and another section
//! opens at the top, and a list longer than the room scrolls on its own.

use craft_behavior::{DisplayOrder, ItemSource};
use craft_ui::contract::{Props as _, Role, Scroll, Show as _, ShowContainer as _, scroll_position};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::list::ListRow;
use craft_ui::patterns::form_dialogs::SectionList;
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Key, Modifiers, Pos2, Rect, Vec2};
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

/// `Names` with "Marks" a header over the entry after it and "Output" disabled.
struct Grouped;

impl DisplayOrder<usize> for Grouped {
    fn len(&self) -> usize {
        NAMES.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn is_section(&self, at: usize) -> bool {
        at == 2
    }

    fn enabled(&self, at: usize) -> bool {
        at != 3
    }
}

impl ItemSource<usize> for Grouped {}

/// Where the list leaves the body too little width, `select_when_narrow` shows a select over the body, with the foot
/// between them; a pick in it is reported once, and a header or a disabled entry takes none. A wide room brings the list
/// back.
#[trial]
fn a_narrow_room_shows_the_sections_as_a_select() {
    let picks = Rc::new(RefCell::new(Vec::new()));
    let picked = Rc::clone(&picks);
    let mut fixture = Fixture::new(move |ui| {
        let section = picked.borrow().last().copied().unwrap_or(0);
        Stack::new().show(ui, |ui, _| {
            let key = SectionList::new("Sections", &Grouped, section)
                .foot(|ui| {
                    Text::new("Foot").show(ui);
                })
                .select_when_narrow(|key| Label::from(NAMES[*key]))
                .show(
                    ui,
                    |key| ListRow::new(NAMES[*key]),
                    |ui| {
                        Text::new(format!("{} body", NAMES[section])).show(ui);
                    },
                );
            picked.borrow_mut().extend(key);
        });
    });
    fixture.room(Vec2::new(360.0, 300.0)).settle();
    assert!(rect_of(&fixture, "Compression").is_none(), "the other sections wait in the select's menu");
    let select = fixture.by_label("Sections").expect("the select takes the list's name");
    let (foot, body) = (rect_of(&fixture, "Foot").expect("the foot"), rect_of(&fixture, "General body").expect("the body"));
    assert!(select.rect.bottom() <= foot.top() && foot.bottom() <= body.top(), "select, foot, body: {:?}, {foot:?}, {body:?}", select.rect);

    fixture.click(&select).settle();
    for closed in ["Marks", "Output"] {
        let row = fixture.by_label(closed).expect("the menu shows every entry");
        fixture.click(&row).settle();
        assert!(picks.borrow().is_empty(), "{closed} takes no pick");
    }
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(picks.borrow().is_empty(), "a move through the menu picks nothing");
    let row = fixture.by_label("Compression").expect("the menu lists the sections");
    fixture.click(&row).settle();
    assert_eq!(*picks.borrow(), vec![1], "the pick is reported once");
    assert!(rect_of(&fixture, "Compression body").is_some(), "the picked section shows");

    let select = fixture.by_label("Sections").expect("the select still shows");
    fixture.click(&select).settle();
    let row = fixture.by_label("Compression").expect("the menu lists the shown section");
    fixture.click(&row).settle();
    assert_eq!(*picks.borrow(), vec![1], "picking the shown section reports no pick");

    let select = fixture.by_label("Sections").expect("the select still shows");
    fixture.frame(vec![pointer::moved(select.rect.center()), pointer::wheel(120.0)]);
    fixture.advance(1.0).settle();
    assert_eq!(*picks.borrow(), vec![1], "the wheel over the select picks nothing");

    let focused = fixture.focused().expect("the select keeps the keyboard focus");
    fixture.room(Vec2::new(700.0, 300.0)).settle();
    assert_eq!(fixture.focused(), Some(focused), "the list takes the focus over");
    let (row, body) = (rect_of(&fixture, "Marks").expect("the list's rows"), rect_of(&fixture, "Compression body").expect("the body"));
    assert!(row.right() <= body.left(), "the list stands beside the body again: {row:?}, {body:?}");
    assert_eq!(*picks.borrow(), vec![1], "a change of room picks nothing");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*picks.borrow(), vec![1, 0], "the arrow keys move in the list");
}

#[trial]
fn the_select_takes_keyboard_focus_when_it_replaces_the_list() {
    let shown = Rc::new(Cell::new(0_usize));
    let at = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let key = SectionList::new("Sections", &Names, at.get()).select_when_narrow(|key| Label::from(NAMES[*key])).show(
            ui,
            |key| ListRow::new(NAMES[*key]),
            |ui| {
                Text::new("Body").show(ui);
            },
        );
        if let Some(key) = key {
            at.set(key);
        }
    });
    fixture.room(Vec2::new(700.0, 300.0)).settle();
    let list = fixture.by_label("Sections").expect("the list shows in the wide room");
    assert_eq!(fixture.tree().role_of(list.node), Some(Role::LIST));
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let row = fixture.by_label("General").expect("the shown row in the list");
    assert!([list.node, row.node].contains(&fixture.tree().focused_key()), "Tab focuses the list");

    fixture.room(Vec2::new(360.0, 300.0)).settle();
    let select = fixture.by_label("Sections").expect("the select shows in the narrow room");
    assert_eq!(fixture.tree().role_of(select.node), Some(Role::COMBO_BOX));
    assert_eq!(fixture.tree().focused_key(), select.node, "the select takes the keyboard focus");
    assert!(fixture.by_label("Compression").is_none(), "the menu starts closed");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_label("Compression").is_some(), "Enter opens the section menu");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(shown.get(), 0, "Escape leaves the section");
    for key in [Key::Enter, Key::ArrowDown, Key::Enter] {
        fixture.key(key, Modifiers::NONE).settle();
    }
    assert_eq!(shown.get(), 1, "Enter picks the section the arrow moved to");
}

/// `NAMES` with the entries from an index on disabled; the index changes while the list shows.
struct EnabledBelow(Rc<Cell<usize>>);

impl DisplayOrder<usize> for EnabledBelow {
    fn len(&self) -> usize {
        NAMES.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn enabled(&self, at: usize) -> bool {
        at < self.0.get()
    }
}

impl ItemSource<usize> for EnabledBelow {}

#[trial]
fn a_section_disabled_while_the_menu_previews_it_is_not_picked() {
    for disabled in [false, true] {
        let enabled = Rc::new(Cell::new(NAMES.len()));
        let source = EnabledBelow(Rc::clone(&enabled));
        let picks = Rc::new(RefCell::new(Vec::new()));
        let picked = Rc::clone(&picks);
        let mut fixture = Fixture::new(move |ui| {
            let key = SectionList::new("Sections", &source, 0).select_when_narrow(|key| Label::from(NAMES[*key])).show(
                ui,
                |key| ListRow::new(NAMES[*key]),
                |ui| {
                    craft_ui::buttons::Button::new("Body").show(ui);
                },
            );
            picked.borrow_mut().extend(key);
        });
        fixture.room(Vec2::new(360.0, 300.0)).settle();
        let select = fixture.by_label("Sections").expect("the select shows in the narrow room");
        fixture.click(&select).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        if disabled {
            enabled.set(1);
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let expected = if disabled { vec![] } else { vec![1] };
        assert_eq!(*picks.borrow(), expected, "disabled {disabled}");
    }
}

#[trial]
fn a_framed_section_list_moves_its_foot_between_the_select_and_the_body() {
    let mut fixture = Fixture::new(|ui| {
        let _ = SectionList::new("Sections", &Names, 0)
            .framed()
            .foot(|ui| {
                Text::new("Foot").show(ui);
            })
            .select_when_narrow(|key| Label::from(NAMES[*key]))
            .show(
                ui,
                |key| ListRow::new(NAMES[*key]),
                |ui| {
                    Text::new("Body").show(ui);
                },
            );
    });
    fixture.room(Vec2::new(700.0, 300.0)).settle();
    let row = rect_of(&fixture, "Output").expect("the framed list shows its last row");
    let (foot, body) = (rect_of(&fixture, "Foot").expect("the foot"), rect_of(&fixture, "Body").expect("the body"));
    assert!(row.right().max(foot.right()) <= body.left(), "the framed column stands beside the body: {row:?}, {foot:?}, {body:?}");
    assert!(row.bottom() <= foot.top() && body.top() < foot.top(), "the foot stands below the list in the column: {row:?}, {foot:?}, {body:?}");

    fixture.room(Vec2::new(360.0, 300.0)).settle();
    assert!(rect_of(&fixture, "Output").is_none(), "the list gives way to the select");
    let select = fixture.by_label("Sections").expect("the section select");
    assert_eq!(fixture.tree().role_of(select.node), Some(Role::COMBO_BOX));
    let (foot, body) = (rect_of(&fixture, "Foot").expect("the foot"), rect_of(&fixture, "Body").expect("the body"));
    assert!(select.rect.bottom() <= foot.top() && foot.bottom() <= body.top(), "select, foot, body: {:?}, {foot:?}, {body:?}", select.rect);
}

/// The rows decide how wide the list is, also while the select stands in its place and shows other labels. At one width
/// of the room, a longer row brings the select, and a shorter one brings the list back.
#[trial]
fn a_new_section_label_picks_the_arrangement_again_at_the_same_width() {
    let long = "A section with a long name ".repeat(6);
    let label = Rc::new(RefCell::new(long.clone()));
    let named = Rc::clone(&label);
    let mut fixture = Fixture::new(move |ui| {
        let title = |key: &usize| if *key == 2 { Label::from(named.borrow().clone()) } else { Label::from(NAMES[*key]) };
        let _ = SectionList::new("Sections", &Names, 0).select_when_narrow(|key| Label::from(NAMES[*key])).show(
            ui,
            |key| ListRow::new(title(key)),
            |ui| {
                Text::new("Body").show(ui);
            },
        );
    });
    fixture.room(Vec2::new(700.0, 300.0)).settle();
    let role = |fixture: &Fixture| fixture.tree().role_of(fixture.by_label("Sections").expect("the list or the select").node);
    assert_eq!(role(&fixture), Some(Role::COMBO_BOX), "the long label leaves the body too little room");
    for (text, expected) in [("Marks".to_owned(), Role::LIST), (long, Role::COMBO_BOX), ("Marks".to_owned(), Role::LIST)] {
        label.replace(text.clone());
        fixture.settle();
        assert_eq!(role(&fixture), Some(expected), "with the label {text:?}");
    }
}

/// A section picked in the select while the list was away has its row in view when a wide room brings the list back.
#[trial]
fn the_list_returns_with_the_shown_row_in_view() {
    let shown = Rc::new(Cell::new(0_usize));
    let at = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show(ui, |ui, _| {
            let _ = SectionList::new("Sections", &Many, at.get()).select_when_narrow(|key| Label::from(format!("Section {}", key + 1))).show(
                ui,
                |key| ListRow::new(Label::from(format!("Section {}", key + 1))),
                |ui| {
                    Text::new("Body").show(ui);
                },
            );
        });
    });
    let (wide, narrow) = (Vec2::new(700.0, 300.0), Vec2::new(360.0, 300.0));
    let last = format!("Section {MANY}");
    fixture.room(wide).settle();
    assert!(!in_view(&fixture, &last, wide), "the last row starts out of view");
    fixture.room(narrow).settle();
    assert!(rect_of(&fixture, "Section 2").is_none(), "the select shows in the narrow room");
    shown.set(MANY - 1);
    fixture.settle();
    fixture.room(wide).settle();
    assert!(in_view(&fixture, &last, wide), "the shown row is in view: {:?}", rect_of(&fixture, &last));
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

/// The arrow keys start from the section the caller shows, also in a body that scrolls, where the list reveals no row.
#[trial]
fn the_arrow_keys_start_from_a_section_the_caller_shows() {
    for scrolls in [false, true] {
        let shown = Rc::new(Cell::new(0_usize));
        let at = Rc::clone(&shown);
        let owner = Id::unique("sections scroll");
        let mut fixture = Fixture::new(move |ui| {
            let around = if scrolls { Stack::new().id(owner).fill().scroll(Scroll::vertical()) } else { Stack::new().fill() };
            let source: &dyn ItemSource<usize> = if scrolls { &Many } else { &Names };
            around.show(ui, |ui, _| {
                // In a content-sized stack the list has no height to fill, so the body around it scrolls its rows.
                let within = if scrolls { Stack::new() } else { Stack::new().fill() };
                within.show(ui, |ui, _| {
                    let key = SectionList::new("Sections", source, at.get()).show(
                        ui,
                        |key| ListRow::new(Label::from(source.text(*key).expect("the section name").into_owned())),
                        |ui| {
                            Text::new("Body").show(ui);
                        },
                    );
                    if let Some(key) = key {
                        at.set(key);
                    }
                });
            });
        });
        let room = Vec2::new(700.0, 300.0);
        fixture.window(room).settle();
        let row = fixture.by_label(if scrolls { "Section 1" } else { "General" }).expect("the first row");
        fixture.click(&row).settle();
        let next = if scrolls { MANY - 2 } else { 2 };
        let offscreen = format!("Section {}", next + 1);
        let before = scroll_position(fixture.ctx(), owner);
        if scrolls {
            assert!(!in_view(&fixture, &offscreen, room), "the target section starts outside the view");
        }
        shown.set(next);
        fixture.settle();
        if scrolls {
            assert_eq!(scroll_position(fixture.ctx(), owner), before, "the caller's section change leaves the outer offset");
            assert!(!in_view(&fixture, &offscreen, room), "the target stays outside the view until the arrow key");
        }
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(shown.get(), next + 1, "scrolling body {scrolls}: the arrow key goes to the section after the shown one");
    }
}

/// Changing the arrangement keeps the body's scroll position. Picking another section in the select resets it.
#[trial]
fn the_body_keeps_its_scroll_when_the_select_replaces_the_list() {
    let shown = Rc::new(Cell::new(0_usize));
    let at = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show(ui, |ui, _| {
            let section = at.get();
            let key = SectionList::new("Sections", &Names, section).select_when_narrow(|key| Label::from(NAMES[*key])).show(
                ui,
                |key| ListRow::new(NAMES[*key]),
                |ui| {
                    for line in 1..=LINES {
                        Text::new(format!("{} line {line}", NAMES[section])).show(ui);
                    }
                },
            );
            if let Some(key) = key {
                at.set(key);
            }
        });
    });
    let (wide, narrow) = (Vec2::new(700.0, 300.0), Vec2::new(360.0, 300.0));
    fixture.room(wide).settle();
    assert!(in_view(&fixture, "General line 1", wide), "the body starts at the top");
    assert!(fixture.by_label("Compression").is_some(), "the list shows in the wide room");
    let over_body = Pos2::new(wide.x - 60.0, wide.y / 2.0);
    for _ in 0..30 {
        fixture.frame(vec![pointer::moved(over_body), pointer::wheel(-240.0)]);
    }
    fixture.settle();
    assert!(!in_view(&fixture, "General line 1", wide), "the wheel scrolls the body");

    fixture.room(narrow).settle();
    assert_eq!(shown.get(), 0, "narrowing keeps the shown section");
    assert!(fixture.by_label("Compression").is_none(), "the list gives way to the select");
    assert!(!in_view(&fixture, "General line 1", narrow), "narrowing keeps the body scrolled");
    let select = fixture.by_label("Sections").expect("the select shows");
    fixture.click(&select).settle();
    let compression = fixture.by_label("Compression").expect("the menu shows Compression");
    fixture.click(&compression).settle();
    assert_eq!(shown.get(), 1, "the select picks Compression");
    assert!(in_view(&fixture, "Compression line 1", narrow), "the picked section starts at the top");
}

/// The rows of a list longer than the room shows, keyed by position: "Section 1" to "Section 40".
struct Many;

/// The number of rows in [`Many`].
const MANY: usize = 40;

impl DisplayOrder<usize> for Many {
    fn len(&self) -> usize {
        MANY
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        (at < MANY).then(|| Cow::Owned(format!("Section {}", at + 1)))
    }
}

impl ItemSource<usize> for Many {}

/// Whether a row lies inside the section list's own bounds.
fn in_section_list(fixture: &Fixture, label: &str) -> bool {
    let list = rect_of(fixture, "Sections").expect("the section list has bounds");
    rect_of(fixture, label).is_some_and(|row| list.contains_rect(row))
}

/// An unframed list with more rows than the room holds scrolls on its own: the wheel over the list brings the last
/// row into view and into reach of a click, while the body stays where it was; a section the caller shows next brings
/// its row back into view.
#[trial]
fn an_unframed_list_longer_than_the_room_scrolls_to_its_last_section() {
    let shown = Rc::new(Cell::new(0_usize));
    let at = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let section = at.get();
        let key = SectionList::new("Sections", &Many, section).show(
            ui,
            |key| ListRow::new(Label::from(format!("Section {}", key + 1))),
            |ui| {
                Text::new(format!("Body of section {}", section + 1)).show(ui);
            },
        );
        if let Some(key) = key {
            at.set(key);
        }
    });
    let room = Vec2::new(600.0, 300.0);
    fixture.room(room).settle();

    let last = format!("Section {MANY}");
    let body = rect_of(&fixture, "Body of section 1").expect("the first section's body");
    assert!(!in_section_list(&fixture, &last), "the last row starts outside the list's view");
    let over_list = fixture.by_label("Section 2").expect("an upper row is shown").rect.center();
    for _ in 0..30 {
        fixture.frame(vec![pointer::moved(over_list), pointer::wheel(-120.0)]);
    }
    fixture.settle();

    assert!(in_section_list(&fixture, &last), "the wheel over the list brings the last row into view");
    assert_eq!(rect_of(&fixture, "Body of section 1"), Some(body), "scrolling the list leaves the body where it was");
    let row = fixture.by_label(&last).expect("the last row");
    fixture.click(&row).settle();
    assert_eq!(shown.get(), MANY - 1, "a click on the last row picks it");

    assert!(!in_section_list(&fixture, "Section 1"), "the first row is outside the list's view before the caller shows it");
    shown.set(0);
    fixture.settle();
    assert!(in_section_list(&fixture, "Section 1"), "a section the caller shows scrolls its row back into the list's view");
}

/// Inside a body that scrolls the rows, the list takes the full height of its rows. Changing the shown section
/// leaves the body at the same scroll position.
#[trial]
fn a_list_inside_a_scrolling_body_does_not_scroll_the_body_when_the_shown_section_changes() {
    let shown = Rc::new(Cell::new(0_usize));
    let at = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let section = at.get();
        // As the print dialog lays it out: a content-sized stack in the scrolling body holds the controls above the
        // list and the list, with a foot under the list for the preview.
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                for line in 1..=LINES {
                    Text::new(format!("Header line {line}")).show(ui);
                }
                let _ = SectionList::new("Sections", &Many, section)
                    .foot(|ui| {
                        Text::new("Preview").show(ui);
                    })
                    .show(
                        ui,
                        |key| ListRow::new(Label::from(format!("Section {}", key + 1))),
                        |ui| {
                            Text::new(format!("Body of section {}", section + 1)).show(ui);
                        },
                    );
            });
        });
    });
    let room = Vec2::new(600.0, 300.0);
    fixture.room(room).settle();

    let header = rect_of(&fixture, "Header line 1").expect("the first header line");
    shown.set(MANY - 1);
    fixture.settle();
    assert_eq!(rect_of(&fixture, "Header line 1"), Some(header), "showing another section leaves the scrolling body where it was");

    let over_body = header.center();
    for _ in 0..30 {
        fixture.frame(vec![pointer::moved(over_body), pointer::wheel(-240.0)]);
    }
    fixture.settle();
    let last = format!("Section {MANY}");
    assert!(in_view(&fixture, &last, room), "the wheel over the body brings the last section into view");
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
