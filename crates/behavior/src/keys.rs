//! The key table (spec 9.2): the one place that maps a key press to an intent and modifiers to `MoveMods`.
//! Pure functions over craft-keymap's `Key` and `Mods`, where `cmd` is Ctrl on Windows and Linux and Cmd on
//! macOS and `ctrl` is the Control key on macOS only.

use crate::flow::Axis;
use crate::intent::{Granularity, Intent, MoveMods, NavMove};
use craft_host::target::Os;
use craft_keymap::{Chord, Key, Mods};

/// The named key scheme of a reorderable collection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReorderKeys {
    /// The stacking keys (`REORDER_KEYS`): Cmd+] and Cmd+[.
    #[default]
    Stacking,
    /// Alt with the arrows (`ALT_ARROW_KEYS`).
    AltArrows,
}

/// What the focused stop is, as far as the table's rows differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyRole {
    /// A value control with a reset value and no text part: Delete resets it.
    pub resettable: bool,
    /// A collection: Space is its own intent (`Intent::Space`), which the item step turns into its `SpaceAction`.
    pub space: bool,
    /// A collection that selects several items: Ctrl+Space (Control on macOS) toggles the lead's pick.
    pub multi_select: bool,
    /// The scheme whose keys move the selected items of a reorderable collection, `None` when it does not reorder.
    pub reorderable: Option<ReorderKeys>,
    /// The axis the collection's order is laid out along.
    pub reorder_axis: Axis,
    /// A collection with `CollectionProps.rename`.
    pub rename: bool,
    /// A collection of pages (`CollectionProps.pages`): Ctrl+Tab and Ctrl+Shift+Tab switch pages, as do Cmd+Shift+] and
    /// Cmd+Shift+[ on macOS, and Ctrl+Page Down and Ctrl+Page Up elsewhere, except on a [`document`](Self::document)
    /// canvas. They switch no pages on any other role.
    pub pages: bool,
    /// The component reads arrow nudges: arrows are not moves. One that deletes (a canvas control) takes only the
    /// plain Delete and Backspace; with a modifier held they are the app's.
    pub nudge: bool,
    /// A canvas with a view or a stop in its body: Page Up and Page Down with Cmd (Ctrl off macOS) scroll the view
    /// sideways, as Photoshop's do, instead of switching pages, and Home and End with Cmd (Ctrl off macOS) are
    /// moves with `lead`, outside a text role. Alt with Home and End is the app's there.
    pub document: bool,
    /// Typed letters reach the component as `Intent::Text` (type-ahead).
    pub type_ahead: bool,
    /// Typed digits reach the component as `Intent::Digit`; the other typed text stays `Intent::Text`.
    pub digits: bool,
    /// A value control: Alt with an arrow is a fine move.
    pub value: bool,
    /// The stop is a text part: Alt+Left and Alt+Right keep their word-move rows.
    pub text: bool,
    /// The component acts on the arrow moves routed to it: they are not shortcut candidates.
    pub moves: bool,
    /// The component acts on Delete and Backspace (text edits, deleting a selection): they reach it as
    /// `Intent::Delete`. Any other role leaves them to the command scope chain.
    pub deletes: bool,
    /// A collection of rows stacked one per line (a list or tree, no cells): Shift with Left or Right is no move, so it
    /// stays a shortcut candidate (Photoshop's Show and Hide Effects in the Layers panel), unless the arrows move a
    /// cursor of its own (`cursor_arrows`), and Alt with Up or Down is no Open or Close.
    pub stacked: bool,
    /// A collection that leaves its arrow keys to the component around it (`ItemKeys::Owner`): they are no moves
    /// of this role.
    pub owner_arrows: bool,
    /// A collection whose arrow keys move a cursor of its own (`ItemKeys::Cursor`): they stay this role's moves, and
    /// the collection moves no lead with them.
    pub cursor_arrows: bool,
    /// The item that Ctrl or Cmd with Home goes to: the first one that is not frozen. Zero where nothing is frozen.
    pub home_row: usize,
}

impl Default for KeyRole {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyRole {
    /// A role with no special rows.
    pub const fn new() -> KeyRole {
        KeyRole {
            resettable: false,
            space: false,
            multi_select: false,
            reorderable: None,
            reorder_axis: Axis::Y,
            rename: false,
            pages: false,
            nudge: false,
            document: false,
            type_ahead: false,
            digits: false,
            value: false,
            text: false,
            moves: false,
            deletes: false,
            stacked: false,
            owner_arrows: false,
            cursor_arrows: false,
            home_row: 0,
        }
    }

    /// Delete resets the control.
    pub const fn resettable(mut self, on: bool) -> Self {
        self.resettable = on;
        self
    }

    /// Space is the component's own intent.
    pub const fn space(mut self, on: bool) -> Self {
        self.space = on;
        self
    }

    /// Ctrl+Space toggles the lead's pick.
    pub const fn multi_select(mut self, on: bool) -> Self {
        self.multi_select = on;
        self
    }

    /// The scheme's keys move the selected items; `None` when the stop does not reorder.
    pub const fn reorderable(mut self, keys: Option<ReorderKeys>) -> Self {
        self.reorderable = keys;
        self
    }

    /// The axis the order is laid out along.
    pub const fn reorder_axis(mut self, axis: Axis) -> Self {
        self.reorder_axis = axis;
        self
    }

    /// Rename has its key.
    pub const fn rename(mut self, on: bool) -> Self {
        self.rename = on;
        self
    }

    /// The page-switch keys switch pages (see [`KeyRole::pages`](field@KeyRole::pages)).
    pub const fn pages(mut self, on: bool) -> Self {
        self.pages = on;
        self
    }

    /// Arrows are nudges, not moves.
    pub const fn nudge(mut self, on: bool) -> Self {
        self.nudge = on;
        self
    }

    /// A document canvas: Cmd (Ctrl off macOS) is the `lead` of the page moves, which turns them sideways, and of Home
    /// and End outside a text role, where Alt leaves them to the app.
    pub const fn document(mut self, on: bool) -> Self {
        self.document = on;
        self
    }

    /// Typed letters are delivered as text.
    pub const fn type_ahead(mut self, on: bool) -> Self {
        self.type_ahead = on;
        self
    }

    /// Typed digits are delivered as digits.
    pub const fn digits(mut self, on: bool) -> Self {
        self.digits = on;
        self
    }

    /// Alt with an arrow is a fine move.
    pub const fn value(mut self, on: bool) -> Self {
        self.value = on;
        self
    }

    /// The component acts on the moves routed to it.
    pub const fn moves(mut self, on: bool) -> Self {
        self.moves = on;
        self
    }

    /// Delete and Backspace are the component's own.
    pub const fn deletes(mut self, on: bool) -> Self {
        self.deletes = on;
        self
    }

    /// Shift with Left or Right is no move.
    pub const fn stacked(mut self, on: bool) -> Self {
        self.stacked = on;
        self
    }

    /// The arrow keys are the enclosing component's, not this role's moves.
    pub const fn owner_arrows(mut self, on: bool) -> Self {
        self.owner_arrows = on;
        self
    }

    /// The arrow keys move the collection's own cursor, not its lead.
    pub const fn cursor_arrows(mut self, on: bool) -> Self {
        self.cursor_arrows = on;
        self
    }

    /// Ctrl or Cmd with Home goes to item `row`.
    pub const fn home_row(mut self, row: usize) -> Self {
        self.home_row = row;
        self
    }

    /// The stop is a text part.
    pub const fn text(mut self, on: bool) -> Self {
        self.text = on;
        self
    }
}

/// What a drop of a dragged payload does with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DropOperation {
    /// Move the payload.
    Move,
    /// Copy the payload (Alt, Option on macOS).
    Copy,
    /// Link to the payload (Ctrl+Shift, Cmd+Option on macOS).
    Link,
}

/// Which held key turns a drag into a copy over a target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CopyKeys {
    /// Alt, Option on macOS: a design app's duplicating drag (Photoshop's layers).
    #[default]
    Alt,
    /// The file manager's: Ctrl off macOS, Option on macOS (Explorer, Finder, a document's page grid).
    Platform,
}

/// The drop operation the held modifiers pick over a target that copies with `copy`. Link is Ctrl+Shift, Cmd+Option on
/// macOS, whatever the copy keys.
pub fn drop_operation(os: Os, mods: Mods, copy: CopyKeys) -> DropOperation {
    let mac = os == Os::Mac;
    let link = if mac { mods.cmd && mods.alt } else { mods.cmd && mods.shift };
    let copies = match copy {
        CopyKeys::Platform if !mac => mods.cmd,
        _ => mods.alt,
    };
    if link {
        DropOperation::Link
    } else if copies {
        DropOperation::Copy
    } else {
        DropOperation::Move
    }
}

/// Typed `text` split for a role that takes digits: the ASCII digits it holds, in order, and the text without them.
pub fn split_digits(text: &str) -> (Vec<u8>, String) {
    let digits = text.chars().filter_map(|letter| letter.to_digit(10)).map(|digit| digit as u8).collect();
    (digits, text.chars().filter(|letter| !letter.is_ascii_digit()).collect())
}

/// The stacking keys (Photoshop's Bring Forward and Send Backward): Cmd+] moves the selected items one place toward the
/// front, Cmd+[ one place toward the back, and with Shift all the way. Shift turns the brackets into curly brackets on
/// most layouts, so both keys are listed. Cmd is Ctrl off macOS.
pub const REORDER_KEYS: [Chord; 6] = [
    Chord::new(Mods::CMD, Key::CloseBracket),
    Chord::new(Mods::CMD, Key::OpenBracket),
    Chord::new(Mods { shift: true, ..Mods::CMD }, Key::CloseBracket),
    Chord::new(Mods { shift: true, ..Mods::CMD }, Key::CloseCurlyBracket),
    Chord::new(Mods { shift: true, ..Mods::CMD }, Key::OpenBracket),
    Chord::new(Mods { shift: true, ..Mods::CMD }, Key::OpenCurlyBracket),
];

/// The four Alt+arrow chords of `ReorderKeys::AltArrows`.
pub const ALT_ARROW_KEYS: [Chord; 4] =
    [Chord::new(Mods::ALT, Key::Up), Chord::new(Mods::ALT, Key::Down), Chord::new(Mods::ALT, Key::Left), Chord::new(Mods::ALT, Key::Right)];

/// The `Intent::MoveItem` a key of the scheme `keys` asks for in an order laid out along `axis`, `None` for any other
/// press.
pub fn reorder_intent(key: Key, mods: Mods, keys: ReorderKeys, axis: Axis) -> Option<Intent> {
    let chord = Chord::new(mods, key);
    match keys {
        ReorderKeys::Stacking => {
            if !REORDER_KEYS.contains(&chord) {
                return None;
            }
            let front = matches!(key, Key::CloseBracket | Key::CloseCurlyBracket);
            Some(Intent::move_item(front, mods.shift))
        }
        ReorderKeys::AltArrows => {
            if !ALT_ARROW_KEYS.contains(&chord) {
                return None;
            }
            // Down and Right are one place later in reading order on either axis; the item step turns `front` back
            // into a direction with `toward_end` over the same axis, which is its own inverse.
            let later = matches!(key, Key::Down | Key::Right);
            Some(Intent::move_item(toward_end(later, axis), false))
        }
    }
}

/// Whether a move toward the front goes toward the end of an order laid out along `axis`. The front of a vertical
/// order (a list, a stack of layers, a grid) is its start, as the top of a stack; a horizontal order (a strip of tabs)
/// moves `]` later in reading order.
pub fn toward_end(front: bool, axis: Axis) -> bool {
    if axis == Axis::X { front } else { !front }
}

fn is_arrow(key: Key) -> bool {
    matches!(key, Key::Up | Key::Down | Key::Left | Key::Right)
}

/// The collection toggle uses the physical Control key. On macOS, Command+Space belongs to the system.
pub const COLLECTION_TOGGLE_CHORD: Chord = Chord::new(Mods::CTRL, Key::Space);

/// The intent a key press has for a stop of `role`, if any. `Enter` and `Space` as activation are not rows:
/// they follow the focused component's `KeyUse`.
pub fn intent(os: Os, key: Key, mods: Mods, role: KeyRole) -> Option<Intent> {
    let mac = os == Os::Mac;
    let plain = mods.is_none();
    let only = |m: Mods| mods == m;
    let shifted = |m: Mods| mods == Mods { shift: true, ..m };
    // Arrows are nudges for the content, with every modifier: Alt+arrow is no Open or Close.
    if role.nudge && is_arrow(key) {
        return None;
    }
    if let Some(fine) = fine_move(key, mods, role) {
        return Some(fine);
    }
    // Before the Alt+Up and Alt+Down rows, so that the Alt+arrow scheme reorders instead of opening or closing. Rows
    // stacked one per line have no neighbour across their axis: the arrows across it stay their move rows there.
    let across = if role.reorder_axis == Axis::X { matches!(key, Key::Up | Key::Down) } else { matches!(key, Key::Left | Key::Right) };
    if let Some(keys) = role.reorderable
        && !(role.stacked && across)
        && let Some(reorder) = reorder_intent(key, mods, keys, role.reorder_axis)
    {
        return Some(reorder);
    }
    // Rows that keep no arrow for their lead open and close nothing with one: Alt+arrow is the app's there. Rows
    // stacked one per line open and close nothing on Alt+Down and Alt+Up either: those stay the app's (a layer stack's
    // Move Up and Move Down), and a tree row closes on Left and its layer on Escape.
    let opens = !(role.owner_arrows || role.cursor_arrows || role.stacked);
    match key {
        Key::Delete | Key::Backspace if plain && role.resettable => return Some(Intent::Reset),
        Key::Space if plain && role.space => return Some(Intent::Space),
        _ if role.multi_select && Chord::new(mods, key) == COLLECTION_TOGGLE_CHORD.effective(os) => return Some(Intent::TogglePick),
        Key::Menu if plain && !mac => return Some(Intent::ContextMenu),
        Key::F10 if only(Mods::SHIFT) => return Some(Intent::ContextMenu),
        Key::F2 if plain && role.rename => return Some(Intent::Rename),
        Key::Enter if only(Mods::CMD) => return Some(Intent::SubmitForce),
        Key::Down if opens && only(Mods::ALT) => return Some(Intent::Open),
        Key::Up if opens && only(Mods::ALT) => return Some(Intent::Close),
        // Only a collection of pages reads a page switch: any other stop takes none, so Cmd+Shift+] stays free for an
        // app's Bring to Front.
        Key::PageUp if !mac && role.pages && !role.document && only(Mods::CMD) => return Some(Intent::switch_page(false)),
        Key::PageDown if !mac && role.pages && !role.document && only(Mods::CMD) => return Some(Intent::switch_page(true)),
        Key::OpenBracket | Key::OpenCurlyBracket if mac && role.pages && shifted(Mods::CMD) => return Some(Intent::switch_page(false)),
        Key::CloseBracket | Key::CloseCurlyBracket if mac && role.pages && shifted(Mods::CMD) => return Some(Intent::switch_page(true)),
        Key::Tab if role.pages => {
            let ctrl = Mods::CTRL.effective(os);
            if only(ctrl) {
                return Some(Intent::switch_page(true));
            }
            if shifted(ctrl) {
                return Some(Intent::switch_page(false));
            }
        }
        _ => {}
    }
    if role.owner_arrows && is_arrow(key) {
        return None;
    }
    // A cursor of the collection's own moves sideways in time or cells, so its Shift+Left and Right extend.
    if role.stacked && !role.cursor_arrows && mods.shift && matches!(key, Key::Left | Key::Right) {
        return None;
    }
    movement(mac, key, mods, role)
}

/// Whether these modifiers extend a selection, for keyboard moves and pointer picks alike.
pub const fn extends_selection(mods: Mods) -> bool {
    mods.shift
}

/// Alt with an arrow on a value role: a fine move, the same on every OS. A text role keeps Left and Right for word
/// moves, so a text value takes the fine step on Up and Down only. Shift extends, which a value reads as the small step.
fn fine_move(key: Key, mods: Mods, role: KeyRole) -> Option<Intent> {
    if !role.value || role.nudge || !mods.alt || mods.cmd || mods.ctrl {
        return None;
    }
    let mv = match key {
        Key::Up => NavMove::Up,
        Key::Down => NavMove::Down,
        Key::Left if !role.text => NavMove::Back,
        Key::Right if !role.text => NavMove::Forward,
        _ => return None,
    };
    Some(Intent::Move(mv, MoveMods::new(extends_selection(mods), false, Granularity::Unit).fine(true)))
}

/// The move rows: arrows, Home, End and the page keys, and the deletes.
fn movement(mac: bool, key: Key, mods: Mods, role: KeyRole) -> Option<Intent> {
    let by_word = if mac { mods.alt } else { mods.cmd };
    let lead = mods.cmd;
    let moved = |mv: NavMove, by: Granularity| Some(Intent::Move(mv, MoveMods::new(extends_selection(mods), lead, by)));
    let word_or_unit = if by_word { Granularity::Word } else { Granularity::Unit };
    // The Control key on macOS belongs to the OS (Ctrl+arrow switches spaces).
    let mac_control = mac && mods.ctrl;
    let plain_alt_free = !mods.alt || (mac && by_word);
    // Home and End on a document canvas: Cmd (Ctrl off macOS) is the `lead` that takes the view to the overscroll
    // limits, and Alt is the app's, as with the page moves. In a text field, on the canvas or not, and everywhere else,
    // Cmd+Home and Cmd+End are not moves on macOS.
    let ends_move = if role.document && !role.text { !mods.alt } else { !(mac && mods.cmd) };
    match key {
        Key::Left | Key::Right if mac && mods.cmd && !mods.alt => {
            moved(if key == Key::Left { NavMove::Start } else { NavMove::End }, Granularity::Line)
        }
        Key::Left if plain_alt_free && !mac_control => moved(NavMove::Back, word_or_unit),
        Key::Right if plain_alt_free && !mac_control => moved(NavMove::Forward, word_or_unit),
        Key::Up | Key::Down if mac && mods.cmd && !mods.alt => {
            moved(if key == Key::Up { NavMove::Start } else { NavMove::End }, Granularity::Document)
        }
        Key::Up if !mods.alt => moved(NavMove::Up, Granularity::Unit),
        Key::Down if !mods.alt => moved(NavMove::Down, Granularity::Unit),
        Key::Home | Key::End if ends_move => {
            let by = if mods.cmd { Granularity::Document } else { Granularity::Line };
            moved(if key == Key::Home { NavMove::Start } else { NavMove::End }, by)
        }
        // On a document canvas Cmd (Ctrl off macOS) is the move's `lead`: the page moves turn sideways.
        Key::PageUp | Key::PageDown if !mods.alt && !mods.ctrl && (!mods.cmd || role.document) => {
            moved(if key == Key::PageUp { NavMove::PageUp } else { NavMove::PageDown }, Granularity::Unit)
        }
        // A canvas control takes the plain keys; with a modifier they are the app's (Photoshop fills on Alt+Backspace
        // and Cmd+Backspace and opens Fill on Shift+Backspace). A canvas tool takes no row: it claims the deletes it
        // takes in its state (`CanvasTool::claims` in craft-ui).
        Key::Delete | Key::Backspace if role.deletes && role.nudge && !role.text => {
            mods.is_none().then(|| Intent::delete(key == Key::Delete, Granularity::Unit))
        }
        // In text on macOS Cmd+Backspace deletes back to the line start; Cmd+Delete stays one character, as forward
        // by line would delete a word in the canvas text editor.
        Key::Backspace if mac && role.deletes && role.text && mods.cmd && !mods.alt => {
            Some(Intent::Delete { forward: false, by: Granularity::Line, shift: mods.shift })
        }
        Key::Delete | Key::Backspace if role.deletes && (!mods.alt || mac) => {
            let by = if by_word { Granularity::Word } else { Granularity::Unit };
            Some(Intent::Delete { forward: key == Key::Delete, by, shift: mods.shift })
        }
        _ => None,
    }
}
