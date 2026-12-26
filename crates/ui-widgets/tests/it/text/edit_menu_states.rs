//! The edit menu's rows follow the field it was opened on: a right click in a field without the focus moves the focus
//! there first, so Cut, Copy, Delete and Select All read that field's selection, and the pick or Escape gives the focus
//! back to it. Undo and Redo are enabled only while the field has a step for them, and Paste only while the clipboard may
//! hold text.

use craft_platform::clipboard::{Clipboard, ClipboardBackend, ClipboardError, ClipboardImage, Flavor, MemoryClipboard, PNG};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle, CommandRef, CommandState, EditCommands};
use craft_ui::runtime::frame;
use craft_ui::testing::{Fixture, Frames, install_spec, pointer, trial};
use craft_ui::text::TextField;
use egui::{Event, Id, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Two fields, Find holding "cat" and Change holding "dog", with the focus in Find.
struct Rig {
    fixture: Fixture,
    find: Rc<RefCell<String>>,
    change: Rc<RefCell<String>>,
    change_id: Rc<Cell<Id>>,
}

fn rig() -> Rig {
    let find = Rc::new(RefCell::new("cat".to_owned()));
    let change = Rc::new(RefCell::new("dog".to_owned()));
    let change_id = Rc::new(Cell::new(Id::NULL));
    let (find_held, change_held, id) = (find.clone(), change.clone(), change_id.clone());
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Find", Bind::bound(&mut *find_held.borrow_mut())).show(ui);
        id.set(TextField::new("Change", Bind::bound(&mut *change_held.borrow_mut())).show(ui).response.id);
    });
    fixture.settle();
    let at = fixture.by_label("Find").expect("the Find field");
    fixture.click(&at);
    fixture.settle();
    Rig { fixture, find, change, change_id }
}

impl Rig {
    /// A right click in the field labelled `label`, well after any other click (egui counts presses of any button into
    /// one click run).
    fn right_click_in(&mut self, label: &str) {
        self.fixture.advance(1.0);
        let at = self.fixture.by_label(label).expect("the field").center();
        self.fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
        self.fixture.frame(vec![pointer::secondary(at, false)]);
        self.fixture.settle();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.fixture.key(key, modifiers);
        self.fixture.settle();
    }

    fn menu_open(&self) -> bool {
        self.fixture.by_label("Select All").is_some()
    }

    fn disabled(&mut self, row: &str) -> bool {
        let target = self.fixture.by_label(row).unwrap_or_else(|| panic!("the edit menu has {row}"));
        self.fixture.tree().is_disabled_key(target.node)
    }
}

#[trial]
fn a_right_click_in_a_field_without_the_focus_focuses_it_and_the_menu_reads_its_selection() {
    let mut rig = rig();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.right_click_in("Change");
    assert!(rig.menu_open(), "a right click in Change opens its edit menu");
    for row in ["Cut", "Copy", "Delete"] {
        assert!(rig.disabled(row), "{row} follows Change, which has nothing selected, not Find's selection");
    }
    assert!(!rig.disabled("Select All"), "Select All is offered for Change's text");
    rig.key(Key::Escape, Modifiers::NONE);
    assert!(!rig.menu_open(), "Escape closes the menu");
    assert_eq!(rig.fixture.focused_stop().map(|(id, _)| id), Some(rig.change_id.get()), "the focus is in Change");
    rig.fixture.type_text("x");
    rig.fixture.settle();
    assert_eq!(*rig.find.borrow(), "cat", "the typing no longer goes to Find");
    assert!(rig.change.borrow().contains('x') && rig.change.borrow().len() == 4, "it goes into Change: {}", rig.change.borrow());
}

#[trial]
fn select_all_is_offered_only_while_not_all_the_text_is_selected() {
    let mut rig = rig();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.right_click_in("Find");
    assert!(rig.menu_open(), "the edit menu is open");
    assert!(rig.disabled("Select All"), "all the text is selected already");
    assert!(!rig.disabled("Copy"), "and Copy acts on it");
    rig.key(Key::Escape, Modifiers::NONE);
    rig.key(Key::End, Modifiers::NONE);
    rig.right_click_in("Find");
    assert!(!rig.disabled("Select All"), "with only a caret, Select All is offered again");
}

#[trial]
fn undo_and_redo_are_offered_only_while_the_field_has_a_step_for_them() {
    let mut rig = rig();
    let shown = |rig: &mut Rig| {
        rig.right_click_in("Find");
        assert!(rig.menu_open(), "the edit menu is open");
        let shown = (!rig.disabled("Undo"), !rig.disabled("Redo"));
        rig.key(Key::Escape, Modifiers::NONE);
        shown
    };
    assert_eq!(shown(&mut rig), (false, false), "an untouched field has nothing to undo or redo");
    rig.fixture.type_text("s");
    rig.fixture.settle();
    assert_eq!(shown(&mut rig), (true, false), "the typing can be undone");
    rig.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(*rig.find.borrow(), "cat", "Undo takes the typing back");
    assert_eq!(shown(&mut rig), (false, true), "and then it can be redone");
}

/// The app's own Undo and Redo don't enable the rows of the field's menu, and a shortcut still reaches them.
#[trial]
fn the_apps_undo_does_not_enable_the_rows_of_a_fields_menu() {
    let mut rig = rig();
    for command in [EditCommands::Undo, EditCommands::Redo] {
        rig.fixture.command_state(command, CommandState::new().enabled(true));
    }
    rig.right_click_in("Find");
    assert!(rig.disabled("Undo") && rig.disabled("Redo"), "the menu answers for the field, which has no step");
    rig.key(Key::Escape, Modifiers::NONE);
    frame::take_output(rig.fixture.ctx());
    rig.key(Key::Z, Modifiers::COMMAND);
    let undo = CommandRef::from(EditCommands::Undo).id;
    let fired = frame::take_output(rig.fixture.ctx()).fired.into_iter().filter(|fired| fired.command.id == undo).count();
    assert_eq!(fired, 1, "the shortcut goes on to the app's Undo");
}

/// A memory clipboard that counts how often it is asked what it holds.
struct Counted {
    held: MemoryClipboard,
    asked: Arc<AtomicUsize>,
}

impl ClipboardBackend for Counted {
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        self.held.write(flavors)
    }

    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        self.held.read(mimes, limit)
    }

    fn read_image(&mut self, limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        self.held.read_image(limit)
    }

    fn read_files(&mut self, limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
        self.held.read_files(limit)
    }

    fn has(&mut self, mimes: &[&str]) -> bool {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.held.has(mimes)
    }

    fn formats(&mut self) -> Vec<String> {
        self.held.formats()
    }
}

/// A field over an installed clipboard that starts empty.
struct Pasting {
    frames: Frames,
    text: String,
    at: egui::Pos2,
    asked: Arc<AtomicUsize>,
}

impl Pasting {
    fn new() -> Self {
        let asked = Arc::new(AtomicUsize::new(0));
        let frames = Frames::uninstalled();
        let clipboard = Clipboard::new(Counted { held: MemoryClipboard::default(), asked: asked.clone() });
        craft_ui::install(&frames.ctx, install_spec().clipboard(clipboard)).expect("the runtime installs once");
        let mut pasting = Pasting { frames, text: "cat".to_owned(), at: egui::Pos2::ZERO, asked };
        pasting.frames(vec![]);
        pasting
    }

    /// One frame with `events` and the idle frames after it.
    fn frames(&mut self, events: Vec<Event>) {
        let Pasting { frames, text, at, .. } = self;
        let mut show = |ui: &mut egui::Ui| *at = TextField::new("Find", Bind::bound(&mut *text)).show(ui).response.rect.center();
        frames.frame(events, &mut show);
        frames.idle(8, &mut show);
    }

    /// Whether the open menu shows Paste enabled.
    fn paste_enabled(&mut self) -> bool {
        let tree = self.frames.tree();
        let row = tree.with_role(Role::MENU_ITEM).into_iter().find(|key| tree.name_of(*key) == Some("Paste"));
        !tree.is_disabled_key(row.expect("the edit menu has Paste"))
    }

    /// Whether the field's edit menu, opened now with `items` offered on the clipboard before it, offers Paste. While
    /// the menu stays open the clipboard isn't asked again.
    fn offered(&mut self, items: &[ClipItem]) -> bool {
        if !items.is_empty() {
            ClipboardHandle::of(&self.frames.ctx).put(items);
        }
        self.frames.advance(1.0);
        self.frames(vec![pointer::moved(self.at), pointer::secondary(self.at, true)]);
        self.frames(vec![pointer::secondary(self.at, false)]);
        let offered = self.paste_enabled();
        let asked = self.asked.load(Ordering::SeqCst);
        self.frames(vec![]);
        assert_eq!(self.asked.load(Ordering::SeqCst), asked, "an open menu doesn't ask the clipboard in every frame");
        for pressed in [true, false] {
            self.frames(vec![Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
        }
        offered
    }
}

#[trial]
fn paste_is_offered_only_while_the_clipboard_may_hold_text() {
    let mut pasting = Pasting::new();
    assert!(!pasting.offered(&[]), "an empty clipboard has nothing to paste");
    assert!(pasting.offered(&[ClipItem::Text("dog".into())]), "the text copied since the last opening can be pasted");
    assert!(!pasting.offered(&[ClipItem::later(PNG, || Some(vec![0x89]))]), "a picture can't go into a text field");
}

/// Without an installed clipboard the runtime can't look at the system's, so Paste stays enabled.
#[trial]
fn paste_stays_offered_when_the_clipboard_cannot_be_looked_at() {
    let mut rig = rig();
    rig.right_click_in("Find");
    assert!(!rig.disabled("Paste"));
}

/// Another app is where the clipboard changes while a menu is open: when the window has the focus again, the menu that
/// is still open shows what can be pasted now.
#[trial]
fn paste_follows_a_copy_made_in_another_app_while_the_menu_is_open() {
    let mut pasting = Pasting::new();
    pasting.frames.advance(1.0);
    pasting.frames(vec![pointer::moved(pasting.at), pointer::secondary(pasting.at, true)]);
    pasting.frames(vec![pointer::secondary(pasting.at, false)]);
    assert!(!pasting.paste_enabled(), "the clipboard is empty");
    pasting.frames(vec![Event::WindowFocused(false)]);
    ClipboardHandle::of(&pasting.frames.ctx).put(&[ClipItem::Text("dog".into())]);
    pasting.frames(vec![Event::WindowFocused(true)]);
    assert!(pasting.paste_enabled(), "the text copied elsewhere can be pasted");
}
