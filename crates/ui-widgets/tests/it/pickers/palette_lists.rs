//! Dropdown lists opened in a floating palette window: the list shows in a window of its own, and the system's focus stays
//! in the palette, whose control types on and leads the list. The windows here answer as a window system does: a window
//! that opens active, or that the app asks the focus for, gets it, and so does one that is pressed. Keys go to the window
//! that has the focus. See <https://www.w3.org/WAI/ARIA/apg/patterns/combobox/>.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use craft_behavior::{EditEvent, keyed};
use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_keymap::Mods;
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::overlay::Dismiss;
use craft_ui::contract::{Bind, CollectionEvent, Entry, Props as _, Show as _, ShowCollection as _, ShowContainer as _, request_rename};
use craft_ui::list::{List, ListRow};
use craft_ui::pickers::{ComboBox, Select};
use craft_ui::popover::{Popover, PopupList};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandSet as _, EditCommands, Scope, request_paste_at,
};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::{AccessActionKind, access_request, key_release};
use craft_ui::testing::input::{key_press, key_repeat, text};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui::text::TextField;
use craft_ui::tile_grid::{GridEvent, Tile, TileGrid, TileGroup};
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Ui, Vec2, ViewportCommand, ViewportId, ViewportInfo};

use crate::menu::above_palettes::Floating;

const EVERY_OS: [Os; 3] = [Os::Windows, Os::Linux, Os::Mac];

/// More frames than the app waits for a focus on its way between two of its windows.
const PAST_THE_WAIT: usize = 40;

const FAMILIES: [&str; 5] = ["Garamond", "Georgia", "Arial", "Bodoni", "Univers"];

/// The key of the group that holds the tiles of `FAMILIES`.
const GROUP: usize = 10;

/// The control the palette shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Combo,
    Select,
    /// A select with a search field over its list.
    Searchable,
    /// A button whose popup holds a search field, a toggle and a list, and a second button ([`show_search`]).
    Search,
    /// A button whose popup holds a select.
    Nested,
    /// A button whose popover holds what `Search` shows. The list there closes on no focus move.
    Popover,
    /// A button whose popup holds a list with names to change ([`show_names`]).
    Names,
    /// A button whose popup holds a grid of tiles with names to change.
    TileNames,
}

/// What the palette's control holds.
#[derive(Default)]
struct Held {
    font: String,
    search: String,
    toggle: bool,
    toggle_id: Option<Id>,
    open: bool,
    /// The popup or popover around the control is open.
    more: bool,
    /// The clicks on the button after the popup's.
    next: usize,
    /// The last row's button takes the focus in the next frame.
    star_asked: bool,
    /// The rename of this row, or of the group of tiles, opens in the next frame.
    rename_asked: Option<usize>,
    /// The names that renames committed.
    renamed: Vec<String>,
    /// The row the keys last led a list to.
    lead: Option<usize>,
    /// The palette asks for the clipboard in the next frame.
    paste_asked: bool,
    /// The palette is empty, without its control.
    gone: bool,
}

impl Held {
    /// Takes the font that a list's `events` pick, the row they lead to, and the names they commit.
    fn take<E>(&mut self, events: impl IntoIterator<Item = CollectionEvent<usize, E>>) {
        for event in events {
            match event {
                CollectionEvent::Activate(key) => self.font = FAMILIES[key].to_owned(),
                CollectionEvent::LeadMoved { key, .. } => self.lead = Some(key),
                CollectionEvent::Rename(EditEvent::Commit { after, .. }) => self.renamed.push(after.name),
                _ => {}
            }
        }
    }
}

/// A click on a control inside the popup leaves it open.
const STAYS_ON_A_CLICK: Dismiss = Dismiss::new().focus_left(true);

/// A button whose popup holds a search field, a toggle and a list, and a second button. `dismiss` closes the popup.
fn show_search(ui: &mut Ui, held: &mut Held, dismiss: Dismiss) {
    let opener = Button::new("Open").show(ui);
    let mut open = held.open || opener.clicked();
    let list = opener.id.with("list");
    let popup = PopupList::new("Fonts", Bind::bound(&mut open)).opened_by(&opener).list(list).overlay(|overlay| overlay.dismiss(dismiss));
    popup.show(ui, |ui, _| {
        TextField::new("Search", Bind::bound(&mut held.search)).placeholder("Search").show(ui);
        held.toggle_id = Some(Checkbox::new(Bind::bound(&mut held.toggle)).label("Favorites").show(ui).response.id);
        let rows = keyed(&[0_usize, 1, 2, 3, 4], |key| *key);
        let star = Cell::new(None);
        let shown = List::<usize>::options("Fonts").id(list).show_items(ui, &rows, &mut |key, _| {
            let star = &star;
            ListRow::new(FAMILIES[*key]).trailing_field(Button::new("Star"), move |shown| star.set(Some(shown.id))).option()
        });
        if let Some(star) = star.get().filter(|_| std::mem::take(&mut held.star_asked)) {
            focus::request(ui.ctx(), FocusTarget::Id(star));
        }
        held.take(shown.events);
    });
    held.open = open;
    held.next += usize::from(Button::new("Next").show(ui).clicked());
}

/// The families, whose names can be changed, in the list `id`, which has a field for a note in each row, or in a grid of
/// `tiles` under the title of their group.
fn show_names(ui: &mut Ui, held: &mut Held, id: Id, tiles: bool) {
    let rows = keyed(&[0_usize, 1, 2, 3, 4], |key| *key).with_text(|key| FAMILIES[*key].into());
    if tiles {
        let groups = [TileGroup::new(GROUP, 0, FAMILIES.len(), "Serif")];
        let grid = TileGrid::new("Fonts").id(id).groups(&groups).rename(true).can_rename_groups();
        let shown = grid.show_items(ui, &rows, &mut |key, _| Tile::new(FAMILIES[*key]));
        held.take(shown.response.events);
        held.renamed.extend(shown.events.into_iter().filter_map(|event| match event {
            GridEvent::GroupRenamed { title, .. } => Some(title),
            _ => None,
        }));
    } else {
        let note = || TextField::new("Note", Bind::kept()).placeholder("Note");
        let list = List::<usize>::options("Fonts").id(id).rename(true);
        held.take(list.show_items(ui, &rows, &mut |key, _| ListRow::new(FAMILIES[*key]).trailing_field(note(), |_| {}).option()).events);
    }
    if let Some(key) = held.rename_asked.take() {
        request_rename(ui.ctx(), id, &key);
    }
}

/// The palette with one control, the main window's shortcuts on the plain letters A, I and L and on Cmd+Shift+V, and the
/// window that has the system's focus.
struct Palette {
    os: Os,
    windows: Windows,
    control: Control,
    held: RefCell<Held>,
    palette: Cell<ViewportId>,
    focused: Cell<ViewportId>,
    seen: RefCell<Vec<ViewportId>>,
    /// The commands the keys ran.
    ran: Cell<usize>,
    /// The ones of them that are the plain Paste.
    pasted: Cell<usize>,
}

impl Palette {
    fn new(os: Os, control: Control) -> Self {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let place = Some(Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(240.0, 160.0)));
        windows.child_info(ViewportInfo { focused: Some(true), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
        let keys = [("paletteLists.a", "A"), ("paletteLists.i", "I"), ("paletteLists.l", "L"), ("paletteLists.pasteInPlace", "Cmd+Shift+V")];
        let tools = keys.map(|(id, key)| {
            CommandDef::new(CommandRef::new(id), "Tool", Scope::app()).with_default(Binding::parse(key).expect("the trial's chord parses"))
        });
        windows.commands(CommandInput::new().catalog(AppCatalog::new(tools.into(), 1).expect("the trial's catalog is valid")));
        let held = RefCell::new(Held { font: "Georgia".to_owned(), ..Held::default() });
        let bed = Palette {
            os,
            windows,
            control,
            held,
            palette: Cell::new(ViewportId::ROOT),
            focused: Cell::new(ViewportId::ROOT),
            seen: RefCell::default(),
            ran: Cell::new(0),
            pasted: Cell::new(0),
        };
        bed.focus(ViewportId::ROOT);
        let out = bed.frames(4);
        let (id, _) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("palette")).expect("the palette is open");
        bed.palette.set(*id);
        bed.focus(*id);
        bed.frames(PAST_THE_WAIT);
        bed
    }

    /// The palette with its control pressed or clicked and its list open. Returns the list's window.
    fn with_the_list_open(os: Os, control: Control) -> (Self, ViewportId) {
        let bed = Self::new(os, control);
        let shown = if matches!(control, Control::Search | Control::Names | Control::TileNames) { "Open" } else { "Georgia" };
        bed.click(bed.palette.get(), shown);
        if bed.popup().is_none() {
            bed.key(Key::ArrowDown, Modifiers::ALT);
        }
        bed.frames(PAST_THE_WAIT);
        let popup = bed.popup().expect("the list shows in a window of its own");
        (bed, popup)
    }

    fn show(&self, ui: &mut Ui) {
        let held = &mut *self.held.borrow_mut();
        if std::mem::take(&mut held.paste_asked) {
            request_paste_at(ui.ctx(), Pos2::new(20.0, 20.0));
        }
        if held.gone {
            return;
        }
        let entries: Vec<Entry<String>> = FAMILIES.iter().map(|family| Entry::new((*family).to_owned(), *family)).collect();
        match self.control {
            Control::Combo => drop(ComboBox::new("Font", Bind::bound(&mut held.font), &entries).show(ui)),
            Control::Select => drop(Select::new("Font", Bind::bound(&mut held.font), &entries).show(ui)),
            Control::Searchable => drop(Select::new("Font", Bind::bound(&mut held.font), &entries).searchable().show(ui)),
            Control::Search => show_search(ui, held, STAYS_ON_A_CLICK),
            Control::Nested => {
                let opener = Button::new("More").show(ui);
                held.more |= opener.clicked();
                let Held { font, more, .. } = held;
                let popup = PopupList::new("More", Bind::bound(more)).opened_by(&opener).overlay(|overlay| overlay.dismiss(STAYS_ON_A_CLICK));
                popup.show(ui, |ui, _| drop(Select::new("Font", Bind::bound(font), &entries).show(ui)));
            }
            Control::Popover => {
                let opener = Button::new("More").show(ui);
                let mut more = held.more || opener.clicked();
                Popover::new("More", Bind::bound(&mut more)).opened_by(&opener).show(ui, |ui, _| show_search(ui, held, Dismiss::new()));
                held.more = more;
            }
            Control::Names | Control::TileNames => {
                let opener = Button::new("Open").show(ui);
                let mut open = held.open || opener.clicked();
                let (list, tiles) = (opener.id.with("list"), self.control == Control::TileNames);
                let popup = PopupList::new("Fonts", Bind::bound(&mut open)).opened_by(&opener).list(list);
                popup.show(ui, |ui, _| show_names(ui, held, list, tiles));
                held.open = open;
            }
        }
    }

    fn focus(&self, window: ViewportId) {
        self.focused.set(window);
        self.windows.root_info(ViewportInfo {
            focused: Some(window == ViewportId::ROOT),
            inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
            ..ViewportInfo::default()
        });
        self.windows.focus(window);
    }

    /// One frame, after which the window system moves the focus as the app asked.
    fn frame(&self) -> Out {
        let out = self.windows.frame(vec![], vec![], |ui| {
            Floating::palette().show(ui, |ui, _| self.show(ui));
        });
        let fired = take_output(&self.windows.ctx).fired;
        self.ran.set(self.ran.get() + fired.len());
        self.pasted.set(self.pasted.get() + fired.iter().filter(|fired| fired.command.id == EditCommands::Paste.id()).count());
        let mut seen = self.seen.borrow_mut();
        let opened = out.builders.iter().filter(|(id, _)| !seen.contains(id)).map(|(id, builder)| (*id, builder.active)).collect::<Vec<_>>();
        seen.retain(|id| out.builders.iter().any(|(shown, _)| shown == id));
        for (id, active) in opened {
            seen.push(id);
            if active != Some(false) {
                self.focus(id);
            }
        }
        for (id, command) in &out.commands {
            // macOS makes a window it shows the key window.
            if *command == ViewportCommand::Focus || (self.os == Os::Mac && *command == ViewportCommand::Visible(true)) {
                self.focus(*id);
            }
        }
        if !out.builders.iter().any(|(id, _)| *id == self.focused.get()) {
            self.focus(self.palette.get());
        }
        out
    }

    fn frames(&self, count: usize) -> Out {
        for _ in 1..count {
            self.frame();
        }
        self.frame()
    }

    /// The open popup windows, in the order they opened.
    fn popups(&self) -> Vec<ViewportId> {
        self.frame();
        self.seen.borrow().iter().copied().filter(|id| ![ViewportId::ROOT, self.palette.get()].contains(id)).collect()
    }

    /// The window of the open list, or of the popup around it.
    fn popup(&self) -> Option<ViewportId> {
        self.popups().first().copied()
    }

    /// Presses `key` in the window that has the focus, with the text it types.
    fn key(&self, key: Key, modifiers: Modifiers) {
        let mut events = vec![key_press(key, modifiers)];
        if modifiers.is_none() && key.name().len() == 1 {
            events.push(text(&key.name().to_lowercase()));
        }
        events.push(key_release(key, modifiers));
        self.windows.send(self.focused.get(), events);
        self.frames(3);
    }

    fn type_keys(&self, keys: &[Key]) {
        for key in keys {
            self.key(*key, Modifiers::NONE);
        }
    }

    /// Deletes the family the combo box shows.
    fn clear(&self) {
        self.key(Key::End, Modifiers::NONE);
        self.type_keys(&[Key::Backspace; "Georgia".len()]);
    }

    /// Clicks the text `name` in `window`, which the press gives the focus.
    fn click(&self, window: ViewportId, name: &str) {
        let at = self.text_at(window, name).unwrap_or_else(|| panic!("the window shows {name}"));
        self.focus(window);
        for event in [moved(at), press(at), release(at)] {
            self.windows.send(window, vec![event]);
            self.frame();
        }
        self.frames(PAST_THE_WAIT);
    }

    /// The middle of the text `name` that `window` paints.
    fn text_at(&self, window: ViewportId, name: &str) -> Option<Pos2> {
        let out = self.frame();
        let (_, texts) = out.texts.iter().rev().find(|(id, _)| *id == window)?;
        texts.iter().find(|shown| shown.text == name && shown.visible_bounds.is_positive()).map(|shown| shown.visible_bounds.center())
    }

    fn font(&self) -> String {
        self.held.borrow().font.clone()
    }

    fn send(&self, window: ViewportId, events: Vec<Event>) {
        self.windows.send(window, events);
        self.frames(3);
    }
}

const ARIAL: [Key; 5] = [Key::A, Key::R, Key::I, Key::A, Key::L];

/// Every letter typed in a palette's combo box reaches the field while its list is open, and none runs a command of the
/// main window.
#[trial]
fn typing_in_a_palettes_combo_box_stays_in_the_field() {
    for os in EVERY_OS {
        let (bed, _) = Palette::with_the_list_open(os, Control::Combo);
        assert_eq!(bed.focused.get(), bed.palette.get(), "{os:?}: the focus stays in the palette");
        bed.clear();
        bed.type_keys(&ARIAL);
        assert!(bed.text_at(bed.palette.get(), "arial").is_some(), "{os:?}: the field shows every letter");
        assert_eq!(bed.ran.get(), 0, "{os:?}: no letter ran a command");
        assert!(bed.popup().is_some(), "{os:?}: the list stays open");
        bed.key(Key::Enter, Modifiers::NONE);
        bed.frames(PAST_THE_WAIT);
        assert_eq!((bed.font().as_str(), bed.popup()), ("Arial", None), "{os:?}: Enter picks the match and closes the list");
    }
}

/// The list keys pressed in the palette lead the list in the other window, and Enter picks the row they reach. Tab picks it
/// for a text field.
#[trial]
fn the_keys_of_a_palettes_control_lead_its_list() {
    let cases: [(Control, &[Key], &str); 9] = [
        (Control::Combo, &[Key::ArrowDown, Key::Enter], "Arial"),
        (Control::Combo, &[Key::ArrowUp, Key::Enter], "Garamond"),
        (Control::Combo, &[Key::PageDown, Key::Enter], "Univers"),
        (Control::Combo, &[Key::PageUp, Key::Tab], "Garamond"),
        (Control::Select, &[Key::ArrowDown, Key::Enter], "Arial"),
        (Control::Select, &[Key::End, Key::ArrowUp, Key::Enter], "Bodoni"),
        (Control::Select, &[Key::PageDown, Key::Enter], "Univers"),
        (Control::Select, &[Key::End, Key::PageUp, Key::Enter], "Garamond"),
        (Control::Select, &[Key::End, Key::Home, Key::Enter], "Garamond"),
    ];
    for os in EVERY_OS {
        for (control, keys, picked) in cases {
            let (bed, _) = Palette::with_the_list_open(os, control);
            bed.type_keys(keys);
            bed.frames(PAST_THE_WAIT);
            assert_eq!((bed.font().as_str(), bed.popup()), (picked, None), "{os:?} {control:?} {keys:?}");
            assert_eq!(bed.focused.get(), bed.palette.get(), "{os:?} {control:?} {keys:?}: the focus is in the palette");
        }
    }
}

/// A letter typed on a palette's select moves its list to the option it starts, and runs no command.
#[trial]
fn a_letter_on_a_palettes_select_finds_the_option() {
    let (bed, _) = Palette::with_the_list_open(Os::Windows, Control::Select);
    bed.type_keys(&[Key::A, Key::Enter]);
    assert_eq!((bed.font().as_str(), bed.ran.get()), ("Arial", 0));
}

/// Escape pressed in the palette closes the list and picks nothing.
#[trial]
fn escape_in_the_palette_closes_the_list() {
    for os in EVERY_OS {
        for control in [Control::Combo, Control::Select, Control::Search] {
            let (bed, _) = Palette::with_the_list_open(os, control);
            bed.key(Key::Escape, Modifiers::NONE);
            bed.frames(PAST_THE_WAIT);
            assert_eq!((bed.font().as_str(), bed.popup()), ("Georgia", None), "{os:?} {control:?}");
        }
    }
}

/// A press on a row gives the list's window the focus. It picks the row, and the palette has the focus again.
#[trial]
fn a_press_on_a_row_picks_it_and_gives_the_focus_back() {
    for os in EVERY_OS {
        for control in [Control::Combo, Control::Select] {
            let (bed, popup) = Palette::with_the_list_open(os, control);
            bed.click(popup, "Bodoni");
            assert_eq!((bed.font().as_str(), bed.popup()), ("Bodoni", None), "{os:?} {control:?}");
            assert_eq!(bed.focused.get(), bed.palette.get(), "{os:?} {control:?}: the focus is back in the palette");
        }
    }
}

/// A list's window that gets the focus without a press on a control hands it back to the palette and stays open. A letter
/// that still arrives in it runs no command.
#[trial]
fn a_lists_window_hands_back_a_focus_it_does_not_need() {
    for os in EVERY_OS {
        let (bed, popup) = Palette::with_the_list_open(os, Control::Combo);
        bed.focus(popup);
        bed.windows.send(popup, vec![key_press(Key::L, Modifiers::NONE), text("l")]);
        bed.frames(PAST_THE_WAIT);
        assert_eq!((bed.focused.get(), bed.ran.get()), (bed.palette.get(), 0), "{os:?}: the palette has the focus and no command ran");
        assert_eq!(bed.popup(), Some(popup), "{os:?}: the list stays open");
        bed.clear();
        bed.type_keys(&ARIAL);
        assert!(bed.text_at(bed.palette.get(), "arial").is_some(), "{os:?}: the field shows every letter");
    }
}

/// The search field of a select opened from the keyboard takes the letters typed next, in the list's window. Down and Enter pick
/// the match, and Escape closes the list; the palette has the focus again after both.
#[trial]
fn typing_after_the_keys_open_a_searchable_select_searches_its_list() {
    for os in EVERY_OS {
        for (last, picked) in [(Key::Enter, "Arial"), (Key::Escape, "Georgia")] {
            let bed = Palette::new(os, Control::Searchable);
            bed.type_keys(&[Key::Tab, Key::Enter]);
            bed.frames(PAST_THE_WAIT);
            let popup = bed.popup().expect("Enter on the select opens its list");
            assert_eq!(bed.focused.get(), popup, "{os:?}: the search field's window has the focus");
            bed.type_keys(&ARIAL);
            assert!(bed.text_at(popup, "arial").is_some(), "{os:?}: the search field shows every letter");
            // The first Escape clears the search, and Down leads with the first match.
            bed.type_keys(if last == Key::Escape { &[Key::Escape, Key::Escape] } else { &[Key::ArrowDown, Key::Enter] });
            bed.frames(PAST_THE_WAIT);
            assert_eq!((bed.font().as_str(), bed.popup(), bed.ran.get()), (picked, None, 0), "{os:?} {last:?}");
            assert_eq!(bed.focused.get(), bed.palette.get(), "{os:?} {last:?}: the palette has the focus again");
        }
    }
}

/// The letters typed right behind the key that opens a searchable select are all in its search field, in their order: while
/// the list's window waits for the focus they still arrive in the palette. They come one in a frame, two in a frame, or in
/// the frame of the key itself, and none runs a command of the main window.
#[trial]
fn letters_typed_while_a_searchable_list_opens_are_in_its_search_field() {
    let letter = |key: Key| [key_press(key, Modifiers::NONE), text(&key.name().to_lowercase()), key_release(key, Modifiers::NONE)];
    for os in EVERY_OS {
        for opener in [Key::Enter, Key::Space] {
            for (in_a_frame, with_opener) in [(1, false), (2, false), (ARIAL.len(), false), (1, true), (ARIAL.len(), true)] {
                let case = format!("{os:?} {opener:?}, {in_a_frame} letters in a frame, the first with the opener: {with_opener}");
                let bed = Palette::new(os, Control::Searchable);
                bed.key(Key::Tab, Modifiers::NONE);
                let mut first = vec![key_press(opener, Modifiers::NONE)];
                if opener == Key::Space {
                    first.push(text(" "));
                }
                first.push(key_release(opener, Modifiers::NONE));
                let mut frames: Vec<Vec<Event>> = ARIAL.chunks(in_a_frame).map(|keys| keys.iter().copied().flat_map(letter).collect()).collect();
                if with_opener {
                    first.append(&mut frames.remove(0));
                }
                frames.insert(0, first);
                for events in frames {
                    bed.windows.send(bed.focused.get(), events);
                    bed.frame();
                }
                bed.frames(PAST_THE_WAIT);
                let popup = bed.popup().unwrap_or_else(|| panic!("{case}: the list is open"));
                assert_eq!(bed.focused.get(), popup, "{case}: the search field's window has the focus");
                assert!(bed.text_at(popup, "arial").is_some(), "{case}: the search field shows every letter");
                bed.type_keys(&[Key::ArrowDown, Key::Enter]);
                bed.frames(PAST_THE_WAIT);
                assert_eq!((bed.font().as_str(), bed.popup(), bed.ran.get()), ("Arial", None, 0), "{case}");
            }
        }
    }
}

/// A paste right behind the key that opens a searchable select is in its search field, whichever of the two frames has the
/// chord's modifiers and its clipboard event. A chord with Shift that the app binds to a command runs that command, once.
/// The command closes the list, as a key command does by default, and the select keeps its value.
#[trial]
fn a_paste_while_a_searchable_list_opens_acts_in_its_search_field() {
    for os in EVERY_OS {
        for shift in [false, true] {
            let chord = Mods { cmd: true, shift, ..Mods::NONE }.to_egui(os);
            for at in 0..=3 {
                let case = format!("{os:?}, Shift: {shift}, {at} events with the opener");
                let bed = Palette::new(os, Control::Searchable);
                bed.key(Key::Tab, Modifiers::NONE);
                let paste = [Event::ModifiersChanged(chord), Event::Paste("arial".into()), Event::ModifiersChanged(Modifiers::NONE)];
                let (with_opener, after) = paste.split_at(at);
                let mut first = vec![key_press(Key::Enter, Modifiers::NONE), key_release(Key::Enter, Modifiers::NONE)];
                first.extend_from_slice(with_opener);
                bed.windows.send(bed.palette.get(), first);
                bed.frame();
                let mut second = after.to_vec();
                if at == 1 && bed.focused.get() != bed.palette.get() {
                    // The window system reports the held modifiers to the window it gives the focus.
                    second.insert(0, Event::ModifiersChanged(chord));
                }
                bed.windows.send(bed.focused.get(), second);
                bed.frames(PAST_THE_WAIT);
                if shift {
                    assert_eq!(bed.popup(), None, "{case}: the command closes the list");
                } else {
                    let popup = bed.popup().unwrap_or_else(|| panic!("{case}: the list is open"));
                    assert!(bed.text_at(popup, "arial").is_some(), "{case}: the search field shows the pasted text");
                }
                assert_eq!((bed.ran.get(), bed.pasted.get()), (usize::from(shift), 0), "{case}: the commands that ran, and the plain Pastes");
                assert_eq!(bed.font(), "Georgia", "{case}: the value stays");
            }
        }
    }
}

/// The answer to a paste the palette asked for goes to the command that asked, also where it arrives behind the key that
/// opens a list whose search field takes the keys.
#[trial]
fn a_requested_paste_behind_an_opening_key_goes_to_the_command_that_asked() {
    for os in EVERY_OS {
        for with_opener in [true, false] {
            let case = format!("{os:?}, the answer in the frame of the key: {with_opener}");
            let bed = Palette::new(os, Control::Searchable);
            bed.key(Key::Tab, Modifiers::NONE);
            bed.held.borrow_mut().paste_asked = true;
            bed.frame();
            assert_eq!(bed.ran.get(), 0, "{case}: the command waits for the clipboard");
            let opener = [key_press(Key::Enter, Modifiers::NONE), key_release(Key::Enter, Modifiers::NONE)];
            bed.windows.send(bed.palette.get(), opener.to_vec());
            if !with_opener {
                bed.frame();
            }
            // The answer comes to the window that asked, also after the list's window opened.
            bed.windows.send(bed.palette.get(), vec![Event::Paste("arial".into())]);
            bed.frames(PAST_THE_WAIT);
            let popup = bed.popup().unwrap_or_else(|| panic!("{case}: the list is open"));
            assert_eq!(bed.ran.get(), 1, "{case}: the command that asked runs once");
            assert!(bed.text_at(popup, "arial").is_none(), "{case}: the search field stays empty");
        }
    }
}

/// A paste on its way to the search field of a list that goes away in the same frame comes back to the palette with the
/// modifiers of its chord, so the chord's own command runs and not the plain Paste.
#[trial]
fn a_paste_for_a_list_that_goes_away_runs_the_command_of_its_chord() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Searchable);
        bed.key(Key::Tab, Modifiers::NONE);
        let chord = Mods { cmd: true, shift: true, ..Mods::NONE }.to_egui(os);
        let opener = [key_press(Key::Enter, Modifiers::NONE), key_release(Key::Enter, Modifiers::NONE), Event::ModifiersChanged(chord)];
        bed.windows.send(bed.palette.get(), opener.to_vec());
        bed.frame();
        bed.held.borrow_mut().gone = true;
        bed.windows.send(bed.palette.get(), vec![Event::Paste("arial".into()), Event::ModifiersChanged(Modifiers::NONE)]);
        bed.frames(PAST_THE_WAIT);
        assert_eq!((bed.ran.get(), bed.pasted.get()), (1, 0), "{os:?}: the commands that ran, and the plain Pastes among them");
    }
}

/// The release of the key that opened the list goes to the palette, which read its press, and the letter in the same frame
/// goes to the search field. The palette's own keys work again after the list closes.
#[trial]
fn the_opening_keys_release_stays_in_the_palette() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Searchable);
        bed.key(Key::Tab, Modifiers::NONE);
        bed.windows.send(bed.palette.get(), vec![key_press(Key::Enter, Modifiers::NONE)]);
        bed.frame();
        let events =
            vec![key_press(Key::U, Modifiers::NONE), text("u"), key_release(Key::Enter, Modifiers::NONE), key_release(Key::U, Modifiers::NONE)];
        bed.windows.send(bed.focused.get(), events);
        bed.frames(PAST_THE_WAIT);
        let popup = bed.popup().expect("the list stays open");
        assert!(bed.text_at(popup, "u").is_some(), "{os:?}: the search field shows the letter");
        bed.type_keys(&[Key::ArrowDown, Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        assert_eq!((bed.font().as_str(), bed.popup()), ("Univers", None), "{os:?}: the list picks the match");
        bed.type_keys(&[Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        assert!(bed.popup().is_some(), "{os:?}: Enter in the palette opens the list again");
    }
}

/// The search field gets the system's focus also where no window reports it as the list opens: once the palette reports it
/// again.
#[trial]
fn a_searchable_list_takes_the_focus_after_a_gap() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Searchable);
        bed.key(Key::Tab, Modifiers::NONE);
        bed.windows.send(bed.palette.get(), vec![key_press(Key::Enter, Modifiers::NONE), key_release(Key::Enter, Modifiers::NONE)]);
        bed.frame();
        bed.windows.focus(ViewportId::from_hash_of("no window"));
        bed.frames(3);
        bed.focus(bed.palette.get());
        bed.frames(PAST_THE_WAIT);
        let popup = bed.popup().expect("the list stays open through the gap");
        assert_eq!(bed.focused.get(), popup, "{os:?}: the search field's window has the focus");
    }
}

/// A focused button inside a row of the list keeps the keys in the list's window, unlike the row itself.
#[trial]
fn a_control_inside_a_row_keeps_the_keys() {
    for os in EVERY_OS {
        let (bed, popup) = Palette::with_the_list_open(os, Control::Search);
        bed.held.borrow_mut().star_asked = true;
        bed.frames(3);
        bed.focus(popup);
        bed.frames(PAST_THE_WAIT);
        assert_eq!(bed.focused.get(), popup, "{os:?}: the button's window keeps the focus");
    }
}

/// A field inside the list of a palette's popup keeps its keys, as in a list outside a popup: Home and End move its caret
/// and leave the list's lead where it is, and Enter commits what is typed and picks no row. The field renames a row, a tile
/// or the title of a group of tiles, or takes a row's note. Alt+Up in it closes the popup, as it does from the palette.
#[trial]
fn a_field_inside_a_palettes_list_keeps_its_keys() {
    let renames = [(Control::Names, 1, "xGeorgiax"), (Control::TileNames, 1, "xGeorgiax"), (Control::TileNames, GROUP, "xSerifx")];
    for os in EVERY_OS {
        for (control, key, name) in renames {
            let (bed, popup) = Palette::with_the_list_open(os, control);
            bed.held.borrow_mut().rename_asked = Some(key);
            bed.frames(PAST_THE_WAIT);
            assert_eq!(bed.focused.get(), popup, "{os:?} {control:?} {name}: the field's window has the focus");
            let lead = bed.held.borrow().lead;
            bed.type_keys(&[Key::Home, Key::X, Key::End, Key::X]);
            assert_eq!(bed.held.borrow().lead, lead, "{os:?} {control:?} {name}: the keys do not lead the list");
            bed.key(Key::Enter, Modifiers::NONE);
            assert_eq!(bed.held.borrow().renamed, [name], "{os:?} {control:?}: Enter commits the name");
            assert_eq!((bed.font().as_str(), bed.popup()), ("Georgia", Some(popup)), "{os:?} {control:?} {name}: Enter picks no row");
        }
        let (bed, popup) = Palette::with_the_list_open(os, Control::Names);
        bed.click(popup, "Note");
        bed.type_keys(&[Key::X, Key::Home, Key::Y, Key::End, Key::Z, Key::Enter]);
        assert!(bed.text_at(popup, "yxz").is_some(), "{os:?}: Home and End move the caret in the note");
        assert_eq!(bed.held.borrow().lead, None, "{os:?}: the note's keys do not lead the list");
        assert_eq!((bed.font().as_str(), bed.popup()), ("Georgia", Some(popup)), "{os:?}: Enter in the note picks no row");
        bed.key(Key::ArrowUp, Modifiers::ALT);
        bed.frames(PAST_THE_WAIT);
        assert_eq!(bed.popup(), None, "{os:?}: Alt+Up in the note closes the popup");
    }
}

/// Up, Down and the Page keys take the focus out of the field that renames a row of a palette's list, as in a list outside a
/// popup: the field commits the typed name, the key leads the list, and the palette has the focus again. The title of a group
/// of tiles is in no row, so Down leaves its field and the list as they are.
#[trial]
fn the_arrow_and_page_keys_leave_a_rename_in_a_palettes_list() {
    let leads = [(Key::ArrowDown, 2), (Key::ArrowUp, 0), (Key::PageDown, FAMILIES.len() - 1), (Key::PageUp, 0)];
    for os in EVERY_OS {
        for (key, lead) in leads {
            let (bed, popup) = Palette::with_the_list_open(os, Control::Names);
            bed.held.borrow_mut().rename_asked = Some(1);
            bed.frames(PAST_THE_WAIT);
            bed.type_keys(&[Key::Home, Key::X, key]);
            bed.frames(PAST_THE_WAIT);
            assert_eq!(bed.held.borrow().renamed, ["xGeorgia"], "{os:?} {key:?}: the field commits the typed name");
            assert_eq!(bed.held.borrow().lead, Some(lead), "{os:?} {key:?}: the key leads the list");
            assert_eq!((bed.popup(), bed.focused.get()), (Some(popup), bed.palette.get()), "{os:?} {key:?}: the palette has the focus again");
        }
        let (bed, popup) = Palette::with_the_list_open(os, Control::TileNames);
        bed.held.borrow_mut().rename_asked = Some(GROUP);
        bed.frames(PAST_THE_WAIT);
        let lead = bed.held.borrow().lead;
        bed.type_keys(&[Key::Home, Key::X, Key::ArrowDown]);
        assert_eq!((bed.held.borrow().lead, bed.focused.get()), (lead, popup), "{os:?}: Down in the title does not lead the list");
        bed.key(Key::Enter, Modifiers::NONE);
        assert_eq!(bed.held.borrow().renamed, ["xSerif"], "{os:?}: Enter commits the title");
    }
}

/// An Enter that still arrives in the palette while a name in its list is edited activates no row, and the popup stays open
/// with the name's field in it.
#[trial]
fn an_enter_in_the_palette_leaves_an_open_rename_alone() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Names);
        bed.type_keys(&[Key::Tab, Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        let popup = bed.popup().expect("Enter on the button opens its popup");
        bed.held.borrow_mut().rename_asked = Some(2);
        bed.frames(PAST_THE_WAIT);
        bed.send(bed.palette.get(), vec![key_press(Key::Enter, Modifiers::NONE), key_release(Key::Enter, Modifiers::NONE)]);
        assert_eq!((bed.font().as_str(), bed.popup()), ("Georgia", Some(popup)), "{os:?}: the Enter picks no row");
        bed.type_keys(&[Key::X, Key::Enter]);
        assert_eq!(bed.held.borrow().renamed, ["x"], "{os:?}: the name is still open for typing");
    }
}

/// A key held down in the palette leads the list, and what reaches the list's window in the same frame counts as a press of
/// its own: Space, and the click of an assistive tool, turn the toggle there, which a held key does not.
#[trial]
fn a_key_held_in_the_palette_leaves_a_press_in_the_lists_window_alone() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Search);
        bed.type_keys(&[Key::Tab, Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        let popup = bed.popup().expect("Enter on the button opens its popup");
        bed.click(popup, "Search");
        bed.key(Key::Tab, Modifiers::NONE);
        let toggle = bed.held.borrow().toggle_id.expect("the popup shows its toggle");
        let space = vec![key_press(Key::Space, Modifiers::NONE), key_release(Key::Space, Modifiers::NONE)];
        let click = vec![access_request(AccessActionKind::Click, toggle)];
        for (events, on) in [(space, true), (click, false)] {
            bed.held.borrow_mut().lead = None;
            bed.windows.send(bed.palette.get(), vec![key_repeat(Key::ArrowDown, Modifiers::NONE)]);
            bed.send(popup, events);
            assert!(bed.held.borrow().lead.is_some(), "{os:?}: the held key leads the list");
            assert_eq!(bed.held.borrow().toggle, on, "{os:?}: the press in the list's window turns the toggle");
        }
    }
}

/// A select inside a palette's popup opens its own list in a third window. The select's window keeps the focus a press
/// gave it, its keys lead that list, and Escape closes the popup and gives the palette the focus back.
#[trial]
fn a_select_inside_a_palettes_popup_leads_its_own_list() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Nested);
        bed.type_keys(&[Key::Tab, Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        let popup = bed.popup().expect("Enter on the button opens its popup");
        bed.click(popup, "Georgia");
        assert_eq!((bed.popups().len(), bed.focused.get()), (2, popup), "{os:?}: the select's window keeps the focus over its list");
        bed.type_keys(&[Key::ArrowDown, Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        assert_eq!((bed.font().as_str(), bed.popups()), ("Arial", vec![popup]), "{os:?}: the keys pick from the select's list");
        assert_eq!(bed.focused.get(), popup, "{os:?}: the select's window still has the focus");
        bed.key(Key::Escape, Modifiers::NONE);
        bed.frames(PAST_THE_WAIT);
        assert_eq!((bed.popups(), bed.focused.get()), (vec![], bed.palette.get()), "{os:?}: the palette has the focus again");
        assert_eq!(bed.ran.get(), 0, "{os:?}: no key ran a command");
    }
}

/// A list opened from a palette's popover leaves the keys in the popover's window, and they lead the list. A letter in the
/// list's window runs no command, and one on another control of the popover runs its command while the list is open.
#[trial]
fn a_list_in_a_palettes_popover_leaves_the_keys_in_the_popover() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Popover);
        bed.type_keys(&[Key::Tab, Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        let popover = bed.popup().expect("Enter on the button opens its popover");
        assert_eq!(bed.focused.get(), popover, "{os:?}: the popover's window takes the focus");
        bed.key(Key::Enter, Modifiers::NONE);
        bed.frames(PAST_THE_WAIT);
        let list = bed.popups().into_iter().nth(1).expect("Enter in the popover opens its list");
        assert_eq!(bed.focused.get(), popover, "{os:?}: the focus stays in the popover");
        bed.type_keys(&[Key::End, Key::ArrowUp, Key::Enter]);
        assert_eq!(bed.font(), "Bodoni", "{os:?}: the popover's keys lead the list");
        bed.send(list, vec![key_press(Key::L, Modifiers::NONE), text("l")]);
        assert_eq!(bed.ran.get(), 0, "{os:?}: the letter in the list's window runs no command");
        bed.type_keys(&[Key::Tab, Key::L]);
        assert_eq!(bed.ran.get(), 1, "{os:?}: the letter on the popover's second button runs its command");
    }
}

/// Tab on the button that opened a palette's popup moves to the palette's next control and closes the popup, as it does in
/// a docked panel, where the popup's own controls are no Tab stops.
#[trial]
fn tab_moves_on_in_the_palette_and_closes_the_popup() {
    for os in EVERY_OS {
        let bed = Palette::new(os, Control::Search);
        bed.type_keys(&[Key::Tab, Key::Enter]);
        bed.frames(PAST_THE_WAIT);
        assert!(bed.popup().is_some(), "{os:?}: Enter on the button opens its popup");
        bed.key(Key::Tab, Modifiers::NONE);
        bed.frames(PAST_THE_WAIT);
        assert_eq!((bed.popup(), bed.focused.get()), (None, bed.palette.get()), "{os:?}: the popup closes and the palette has the focus");
        bed.key(Key::Enter, Modifiers::NONE);
        assert_eq!(bed.held.borrow().next, 1, "{os:?}: Enter presses the next button");
    }
}

/// A search field inside the popup keeps the focus a press gives it: its letters are typed there, and its arrow keys lead
/// the list. A press on a toggle there leaves no letter to the main window's commands.
#[trial]
fn a_field_inside_a_palettes_popup_keeps_its_typing() {
    for os in EVERY_OS {
        let (bed, popup) = Palette::with_the_list_open(os, Control::Search);
        bed.click(popup, "Search");
        assert_eq!(bed.focused.get(), popup, "{os:?}: the field's window keeps the focus");
        bed.type_keys(&ARIAL);
        assert!(bed.text_at(popup, "arial").is_some(), "{os:?}: the field shows every letter");
        bed.click(popup, "Favorites");
        assert!(bed.held.borrow().toggle, "{os:?}: the press turns the toggle on");
        bed.send(popup, vec![key_press(Key::L, Modifiers::NONE), text("l")]);
        assert_eq!((bed.ran.get(), bed.popup()), (0, Some(popup)), "{os:?}: no letter ran a command, and the popup stays open");
        bed.click(popup, "arial");
        bed.type_keys(&[Key::End, Key::ArrowUp, Key::Enter]);
        assert_eq!(bed.font(), "Bodoni", "{os:?}: the field's keys lead the list");
    }
}
