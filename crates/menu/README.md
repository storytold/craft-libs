# craft-menu

A Craft app's menus, laid out for macOS, Windows, Linux and the web. The app supplies its menu
tree and runs its commands; this crate lays the menus out the way each platform's apps do, takes
shortcuts from craft-keymap, drives a platform `Backend`, and turns the menu's key
equivalents back into the input egui would have had without it. It depends on egui,
[`craft-keymap`](../keymap/src/lib.rs) (commands and chords), [`craft-quit`](../quit/src/lib.rs) and
[`craft-window`](../window/src/lib.rs) (`native_menu`, the AppKit menu bar), and on no app. The whole crate is
platform-free: `craft_menu::mac` installs nothing off macOS. The in-window bar (`MenuBarUi`) shows the menus as `craft_ui::menu::MenuBar` command rows.

## The menus

Build a `MenuBar` directly, or from the flat rows an in-window bar draws (`from_items`, with
`Row::new(path, command, label)` with `.shortcut(..)`, `Row::separator(path)`). Give each menu
its role (`MenuRole::{App, File, Edit, View, Window, Help, Other}`), then tag what macOS puts in
fixed places:

```rust
let mut bar = craft_menu::from_items(&["File", "Edit", "View", "Window", "Help"], &rows);
bar.tag_menu("File", MenuRole::File);
bar.tag_menu("Edit", MenuRole::Edit);
bar.tag_menu("View", MenuRole::View);
bar.tag_menu("Window", MenuRole::Window);
bar.tag_menu("Help", MenuRole::Help);
bar.tag_item(&"help.about".into(), ItemRole::About);
bar.tag_item(&"file.exit".into(), ItemRole::Quit); // the app's quit, with its unsaved-changes prompt
bar.tag_submenu(MenuRole::Edit, "Preferences", ItemRole::Settings);
bar.tag_submenu(MenuRole::View, "Theme", ItemRole::Appearance);
```

Each item runs a `craft_keymap::CommandRef`, and a click reports it. A command that takes a
parameter carries it in the `CommandRef`:
`CommandRef::with_params("file.open_recent", json!({"index": 3}))`. Items built directly use
`Item::new(command, label)` with `.shortcut(chord)`, `.enabled(..)`, `.check(..)` or
`.radio(..)` (the item's `ItemKind`), `.role(..)`, `.platforms(..)`, `.tint(colour)` and
`.tooltip(text)` and `.sample(aspect, face)` (a `craft_ui::primitives::FacePaint` painted in a
column of its own between the label and the shortcut, `aspect` times as wide as the row's text
line is high: a font menu's samples) (for the in-window bar only; the native macOS menu
ignores them); submenus use `Node::submenu(label, children)`, with `.role(..)` for a tagged one.
`Node::custom_content(key)` marks a submenu whose body the app draws in the in-window bar: `MenuBarUi::custom_content(&draw)`
gives the bar `draw(key, ui)`, which runs every frame the submenu is open, in place of its children (a search field over a list
the app rebuilds; the bar asks for a repaint while it is open). The children stay the fallback for the native macOS menu, context menus and a bar with no
drawer. Rows drawn there should be `MenuItem`s that run commands, so automation and the keyboard reach them.
`Item::key` and `Node::keyed` give in-window rows automation keys. `Item::swatch` and `Row::swatch` put a colour in the mark column; a check takes precedence. Native menus ignore keys and swatches.
`Node::heading(label)` (`Node::Heading`) is a caption over the rows after it and never a command:
it takes no mnemonic letter and no help-search entry, the native menu shows it as a disabled
item, and `tidy` drops one with no item after it before the next separator. A shortcut is a
`craft_keymap::Chord`: `cmd` is ⌘ and `ctrl` the Control key. macOS shows radio items as check
items. The app's open documents go in `MenuBar::documents` (`Document::new(command, name)`,
`.active(..)` for the one in front, `hidden` for one kept open but not listed), and the layouts
list them in the Window menu. The items the
layout adds itself run a `Builtin` command (Hide, Hide Others, Minimize, Quit), which the crate
handles.

## What's New

`HelpMenu::whats_new(!whats_new.is_empty())` adds **What's New…**, which runs `help.whatsNew`. The app
opens `craft_ui::patterns::whats_new::WhatsNewDialog` for it. An app without entries has no row.

## Bug reporting

Set `HelpMenu::report_issue_repo("owner/repo")` to use the app's GitHub Issues page, or
`HelpMenu::report_issue(url)` for a custom issue tracker. **Report an Issue…** opens that URL
through the app's usual Help command handler. When the app enables **Report a Bug…** with
`HelpMenu::report_bug(true)`, the in-app dialog takes that menu slot. The app owns report delivery
and can still read the configured browser destination through `HelpMenu::issue_report_url()`.

## Layouts

`layout(&bar, target, &LayoutOptions::new("PhotoCraft"))` lays the menus out for a `Target`
(`Mac`, `Windows`, `Linux`, `Web`; `Target::current()` for this build) and returns the bar and
the clashes it resolved. Every layout first drops the items and submenus whose `.platforms(..)`
leave the target out, and lists the open documents (but the hidden ones) last in the Window menu
as radio items, the one in front selected. A submenu left empty goes; for an empty dynamic list
(no recent files) the app supplies a disabled placeholder item, which keeps the submenu.

| Target | About | Settings | Quit | Also |
|---|---|---|---|---|
| `Mac` | app menu | app menu, Settings… (⌘,) | app menu, ⌘Q | Services, Hide, Minimize, Zoom, Close Window |
| `Windows` | last in Help | last in Edit, Preferences… | last in File, Exit | |
| `Linux` | last in Help | last in Edit, Preferences… | last in File, Quit | |
| `Web` | last in Help | last in Edit, Preferences… | none | browser shortcuts removed |

The layouts find these items by role, never by title, and add a File, Edit, Window or Help menu
when the app has none to put them in. Language and Appearance stay where the app put them off
macOS, and the Windows, Linux and web layouts keep the app's shortcuts. The browser keeps Ctrl or
⌘ with W, N, T and Q, and with Shift+N, Shift+T and Shift+W, for its tabs and windows, so the
web layout takes those shortcuts off the items and reports each as a `Clash`.

`mac_layout(&bar, &LayoutOptions::new("PhotoCraft"))` returns the Mac menu bar and the clashes
it resolved:

- **App menu:** About, Settings (⌘,), Language, Appearance, Services, Hide (⌘H), Hide Others
  (⌥⌘H), Show All, Quit (⌘Q). The tagged items leave their old menus. Without a tagged Quit item
  the layout adds one with `craft_quit::QUIT_MENU_ID`. A menu the app tagged `MenuRole::App` is
  merged in: its other items follow Appearance.
- **Window:** Minimize, Zoom, the app's own Window items, Bring All to Front, then the open
  documents. A Window menu is added if the app has none. **File** gets Close Window (⌘W).
- While a system panel has the keys, Edit contains the platform's Undo, Redo, Cut, Copy, Paste, Delete and Select All items.
- **Clashes:** when the app binds ⌘H, ⌥⌘H, ⌘M, ⌘W, ⌘, or ⌘Q to a command, the command keeps
  it. Hide and Minimize move to ⌃⌘H and ⌃⌘M, the others go without a shortcut, and each case is
  reported as a `Clash`. The command the app's keymap gives a key to counts, in a menu or not (tool
  and canvas keys), when the app passes its keymap's holder:
  `LayoutOptions::new("PhotoCraft").keys(&|chord| commands::holder(ctx, chord))`.

The labels the layouts write (`About {app}`, `Preferences…`, `Exit`, `Window`, `Minimize`, …)
are English. To translate them, pass `LayoutOptions::new(app_name).label(label)`,
where `label` maps an English label such as `"Quit {app}"` to the app's translation; the crate
substitutes `{app}`.

## Keymap

`apply_keymap(&mut bar, &keymap)` gives each item the shortcut its command has in the app's
`craft_keymap::Keymap`, the user's overrides included: `Keymap::shown_chord`, the first
single-press binding that runs the command, one in its home scope first, so a chord another
command wins is not shown. A command the keymap knows with no such binding loses its shortcut; an item whose command the keymap doesn't know keeps its own. Items of toggle commands
(`CommandDef::toggle`) become check items, keeping their checked state; radio items stay radio
items.

Each frame, `apply_state(&mut bar, |command| ItemState { enabled, checked })` sets enabled and
checked from the app's state. `checked: Some(..)` makes a plain item a check item and selects or
clears a radio item; `None` leaves the kind as it is. The built-in items and the open documents
are left alone. Both run on the app's bar, before the layout. The bar is held in a `Tracked<MenuBar>`; both write it only when an item changes, so
its revision (the key of the in-window bar's kept labels and of `sync_with`) moves only then.

An app whose state is costly to work out for every item can leave it out of the model and give the in-window menus a
function that is asked as rows are drawn: `MenuBarUi::new(&bar).state(&|command| item_state(app, command))`, and
`context::rows_with_state(ui, &nodes, &state)` for a context menu. The state combines with the item as `apply_state`
combines it (radio stays radio, a mixed item keeps its dash, a title replaces the label but not the label the layout
writes on About, Settings and Quit). The built-in items are not asked, and in the bar neither are the open documents.
Only the drawn rows of an open menu are asked, in every pass while it is open, so they follow the app's state; with no
menu open nothing is asked. The rows of a closed submenu are not asked, so a submenu row is greyed by the model alone:
one whose rows the function disables still opens, and shows them greyed. What else reads the model sees neither the
titles nor the state: the Help menu's search lists the model's labels, and the macOS layout gives ⌘, to the first item
of a Settings submenu that the model enables. Context rows drawn inside a memoized view of the app's own show the state
of the view's last run when it replays, so that view must run in every pass while the menu is open. The native macOS
menu asks no such function; it shows the model's state, which `apply_state` sets. Such an app installs the native menu
with `mac::install_with(ctx, &bar, MacOptions::default().update_while_open(true))`, runs `apply_state` when
`NativeMenu::take_opened` says a menu opened, then syncs as usual (see Per frame): the open menu shows that state from
the frame after it opens. Between openings the model keeps the last opening's state, and AppKit passes no disabled
item's key equivalent on, so with no menu open the native menus show every item `apply_state` sets that has a key
equivalent as enabled; an item without one keeps the model's state, and the gate still greys what it forbids (see Per
frame). A key the last opening disabled (⌘G with nothing selected then) still
reaches egui, whose keymap checks the command's state. The start and the end of tracking switch the native items
between the two in place. A key equivalent that comes back as a click (while a text field has the keys, or a shortcut
the layout assigned) can name a command the app has disabled: the app checks a command's state before it runs it. A
state that changes an item's kind (a plain item that `checked` makes a check item) changes the menus' structure, and
that rebuild waits until the menu closes: such an app makes every item whose state can ever be checked a check item in
its model, as `apply_keymap` does for toggle commands, so a state never changes an item's kind.

## Keyboard Shortcuts dialog

`craft_menu::shortcuts` holds the Keyboard Shortcuts dialog: a table of the command catalog with
recording, conflicts, undo, named sets, import review and a summary, over a `craft_keymap::Keymap`
and optionally `Profiles`. It edits the keymap in place, so the menus show new keys at once, and
Cancel restores the keymap as it was when the dialog opened.

```rust,ignore
use craft_menu::shortcuts::{DialogState, Outcome, ShortcutsDialog};

// "Keyboard Shortcuts…" opens it.
self.shortcuts = Some(DialogState::new());

// Every pass while it is open:
if let Some(state) = &mut self.shortcuts {
    let dialog = ShortcutsDialog::new(&mut self.keymap).options(&self.shortcut_options);
    match dialog.show(ui, state).outcome {
        Some(Outcome::Ok) => self.save_settings(),
        Some(Outcome::Changed) => self.rebuild_menus(),
        _ => {}
    }
    if !state.is_open() {
        self.shortcuts = None;
    }
}
```

The module documentation lists every `Outcome`, `Options` and the words (`ShortcutWords`) the
app translates. The dialog never opens a file dialog or touches the file system. Enable
`screen-testing` for the stories and the `it` trials.

Automation can select a command and set `replace` to `{"old":"Text: Cmd+B","new":"Cmd+K"}`
through `ShortcutsDialog::set_json_field`. The old text must identify exactly one current binding;
the new trigger keeps its scope and regular or Hold column. An equivalent trigger changes nothing,
and a changed replacement has one Undo step. Ask mode leaves the original binding until the user
answers the conflict bar; Steal and Keep follow the host's configured policy. A stale confirmation
cannot replace bindings that changed after its prompt opened. Unavailable edits and replacements
that cannot be stored return a refusal.

## Windows, Linux and web: the in-window bar

`MenuBarUi` draws a laid-out bar and returns the titles' rect and the width every title takes side by
side (`MenuBarOutput`). A host that puts controls after the titles on the same row compares that
width with the room it leaves the bar. Show it inside a
`Stack` (a top panel's body) or the title bar's row: there the titles that don't fit its room fold
into "…".
Each item is a command row: its enabled state, check mark and chord follow the command in the
runtime's command state and keymap, and a choice is a `Fired` with `FireSource::Menu` in the
frame's output. `.help_search(true)` starts the Help menu with a search field over every command
(`MenuBar::help_entries`):

```rust
let laid_out = craft_menu::layout(&menu_bar, Target::current(), &LayoutOptions::new("Sample")).bar;
egui::Panel::top("menu-bar").show(ui, |ui| {
    Stack::new().show(ui, |ui, _| {
        MenuBarUi::new(&laid_out).keyboard(!dialog_open).help_search(true).show(ui);
    });
});
// The commands chosen arrive in `FrameOutput.fired`.
```

- **Show All Menu Items:** `Customization::apply_showing(&mut rows, full, show_all)` hides the
  user's hidden rows as `apply` does, except in the top-level menu `full`, and ends each other menu
  that lost a row with a separator and the row `show_all` makes for its path. Tagged
  `ItemRole::ShowAllMenuItems`, the row stays last when a layout adds Preferences, Exit or About
  to the menu's end. When that row runs, the
  host builds the bar again with that menu as `full` and reopens it with `.open_menu(index)` for one
  pass. `MenuBarOutput::command_opened` names the menu whose title a ⌘-click (Ctrl+click) opened,
  which the host shows whole for that open; `MenuBarOutput::open_title` names the menu open
  when the pass ends, so the host ends that once the user moves to another menu. A menu folded into
  "…" reopens as the overflow menu, which holds it as a submenu.
- **Mouse and keys inside the menus** are `craft_ui::menu::MenuBar`'s. `craft_ui::menu::any_open(ctx)`
  is true while any menu is open; `craft_ui::menu::bar::is_open(ctx)` and `is_focused(ctx)` answer
  for the bar alone.
- **Keyboard access (Windows, Linux, web):** F10 or a tap on Alt puts the keyboard on the bar, and
  Alt with a letter opens the menu with that mnemonic. A Mac, also in a browser, has no mnemonics
  and leaves Alt alone; F10 still reaches the in-window bar of a browser. `.keyboard(false)`
  turns the bar's keys off (a modal dialog or the shortcut recorder has them); on `Target::Mac`
  they are off unless set. With `.alt_keys(false)` a tap on Alt does not put the keyboard on the
  bar, and Alt with a letter opens no menu (a keymap shortcut on it still runs). F10 still puts the
  keyboard on the bar, a letter on the focused bar still opens its menu, and the titles underline
  their mnemonics only while the bar has focus. A CJK title still shows its letter after the
  label, as described below. `.mnemonics(&[("View", 'W'), ("file.open", 'P')])` names preferred
  letters by title as shown or by command id. `.fixed_mnemonics(&[("file.open", Some('O')), ("file.close", None)])`
  names exact letters for rows: rows of one menu may hold the same letter, which then moves between
  them for Enter to run, and `None` is a row with no letter. A label without an ASCII letter or digit takes its
  English label's letter when the item, submenu or menu carries that English label
  (`Item::english`, `Node::english`, `Menu::english`). In a CJK interface language the letter
  shows after the label, "文件(F)", before a trailing ellipsis ("開く(O)…"); in any other script
  it is hidden ("Файл" stays as written) and still opens or runs the entry.
- **Items:** a command the runtime's gate forbids, or whose state is disabled, is greyed and never
  fires. A submenu whose items are all disabled in the model is greyed. The shortcut column shows the command's
  chord, else the item's own shortcut, in the shell's names (⌘ glyphs on a Mac). `.target(..)`
  chooses the platform that names the keys of a web build.
- **Tint and tooltip:** an item's tint shades its row, and its tooltip is the row's tooltip.
- **Disabled reason:** `Item::disabled_reason(text)` says why a row can't be chosen. While the row is disabled, whether by
  the item, by its command (the alternate's while its modifiers are held) or by the scope around it, the in-window bar shows
  `text` as the row's tooltip and its accessible description, and the row stays a keyboard stop so the reason can be read.
  An enabled row ignores it, and the native macOS menu does too.
- **Detail and keep open:** `Item::detail(text)` shows `text` as a muted line under the label (a recent file that is gone),
  which is also the row's accessible description while it has no tooltip. `Item::keep_open(true)` leaves the menus open
  when the row is chosen, for a row that changes what the open menu shows (Show All Menu Items). Focus stays in the menu,
  so such a row's command does not reach the control that had focus before: don't use it for Copy, Paste and other
  commands that act on the focused control. The native macOS menu ignores both.
- **Context menus:** `Menu::context(label, &response).show(ui, |ui, _| craft_menu::context::rows(ui, &nodes))`
  shows model rows as command rows; `context::rows_with_state(ui, &nodes, &state)` asks each drawn row's state of
  `state`, as `MenuBarUi::state` does.
- **Quit and Minimize:** without an app Quit item, the Windows and Linux layouts add
  `Builtin::Quit` (`craft_quit::QUIT_MENU_ID`). The bar runs it itself as a close request of the
  root window through the runtime, so the app's close decision runs, and fires nothing; the same
  goes for `Builtin::Minimize`.

## macOS

Install the menu bar once, on the main thread, in eframe's creator closure (so winit's default
menu doesn't stay up). `None` means AppKit refused the menus: keep the in-window ones.

```rust
#[cfg(target_os = "macos")]
let native_menu = craft_menu::mac::install(&cc.egui_ctx, &craft_menu::mac_layout(&menu_bar, &LayoutOptions::new("PhotoCraft")).bar);
```

An app without a `MenuBar` yet installs the minimal app menu instead: About, Services, Hide,
Hide Others, Show All and Quit, where Quit asks the app first.

```rust
#[cfg(target_os = "macos")]
craft_menu::mac::install_app_menu(&cc.egui_ctx, "WordCraft")?;
```

Its labels are English. `mac::install_app_menu_with` takes a `LayoutOptions` instead, and its
`label` translates `About {app}`, `Services`, `Hide {app}`, `Hide Others`, `Show All` and
`Quit {app}`, the keys `mac_layout` uses for the same items.

```rust
#[cfg(target_os = "macos")]
craft_menu::mac::install_app_menu_with(&cc.egui_ctx, &LayoutOptions::new("WordCraft").label(&translate))?;
```

craft-menu owns the process's menu event handler (muda keeps the first one set, in craft-window), so the
crate sets it once and both `mac::install` and `mac::install_app_menu` use it. An app with a separate
muda-backed tray menu may register its handler once through `mac::register_auxiliary_handler`, returning
`true` for the tray's own unique IDs and `false` for every other ID. Do not register another callback on
muda itself. The application bar's handler is independent. A later
`mac::install` replaces the minimal app menu, and a second `mac::install` returns `None`.
Quit is never AppKit's predefined Quit: it is the app's item tagged `ItemRole::Quit`, or the item with
`craft_quit::QUIT_MENU_ID`, which runs `craft_quit::on_menu_event` (the window is asked to close,
so the app's unsaved-changes prompt runs). Each menu event wakes egui, so a chosen item runs at
once rather than with the next input event.

The backend calls AppKit's Window and Help menu hooks for the menus with `MenuRole::Window` and
`MenuRole::Help`; it never looks at titles. Services is AppKit's own submenu. AppKit's Window
menu lists the app's windows after the menu's own items. An app that keeps its documents in one
window and lists them in the Window menu itself (`MenuBar::documents`) would see each twice, so it
installs with
`mac::install_with(ctx, &bar, MacOptions::default().window_list(false))`.

Only shortcuts with ⌘ or ⌃ become key equivalents. The others (`B`, `⇧B`, `⌥B`, a bare `F5`) are
tool keys the app handles itself; as key equivalents AppKit would take them from text fields.
The native menu does not show them: muda 0.21 gives no access to the `NSMenuItem`, and its
`set_attributed_title` needs an `NSAttributedString` with a font and a right tab stop, which
objc2 builds only through `unsafe` calls, and the workspace forbids unsafe code. The egui bar
shows them in its shortcut column.

Check and radio items are AppKit check items; a mixed item shows AppKit's dash. AppKit flips one when it is chosen; the next sync
sets it back to the app's state, so the app's state always wins.

While a menu is open, a click or Escape in the window closes it and does not reach egui (no
canvas gesture, no tool action); pointer moves pass through. Only one click is kept this way
until the menu reports closed, so a menu wrongly reported open costs one click. Menu updates wait
until the menu closes; the end of tracking wakes egui, and that frame applies them. With
`MacOptions::update_while_open(true)` the start of tracking wakes egui too, so a frame runs while
the menu is open, and a sync that changes only labels, enabled and checked states updates the
items in place at once, so the open menu shows it; a sync that rebuilds menus still waits until
the menu closes. A rebuild that
fails keeps the menus as they were, and the same menus are tried once more a second later, with no
input needed (`RebuildRetry`). When that fails too, the next change to the menus tries again.

AppKit's `NSMenuDidBeginTracking` and `NSMenuDidEndTracking` notifications say whether a menu is
open (`craft_window::native_menu::menu_tracking()`, safe from any thread). Each begin comes back
once as `Event::Opened`, and `NativeMenu::take_opened` reports it once, for an app that refreshes
what a menu lists (a scripts folder) or its items' state as it opens. It changes nothing the layout
reads, so it does not lay the menus out again. With `update_while_open` the begin wakes egui, so that
frame runs while the menu is open and its sync shows the model's enabled state; until it has run, the
menu shows the state of the last sync. The notifications come for every `NSMenu` in the process
(context menus, pop-up buttons, Services), so each of them counts as a menu opening: with
`update_while_open`, one wake and one state pass each. A click on an
item it shows enabled can therefore name a command the app has disabled since: the app checks a
command's state before it runs it, as it does for any command.

## Per frame

Key equivalents stay with egui: the backend reports them as `Event::Key`, and `poll` hands
each one to the window host's input filter, which puts it into the next frame's input as egui-winit would have, so the app's own key handling (text fields, dialogs,
tool-specific undo) runs as without a native menu. ⌘C, ⌘X and ⌘V become egui's Copy, Cut and
Paste (`ClipboardKeys::Egui`, the default), so text fields copy and paste; an app that runs its
clipboard commands from the keys itself sets `menu.clipboard_keys(ClipboardKeys::Raw)` to get
key presses. A shortcut the layout assigned (⌘Q on the app's Quit item, ⌘, on Settings) comes
back as a click instead, since the app's key handling doesn't bind it.

The app tells the menu what may run with a `Gate`, every frame (`set_gate`):

| Gate field | Effect on the native menu |
| --- | --- |
| `modal` | The app's items are greyed (updated in place) and their clicks dropped, also clicks that arrived before the dialog opened. Hide, Hide Others, Minimize and Quit stay, and so do the items whose shortcut a text field handles (Undo, Copy, Select All): AppKit doesn't pass a disabled item's key equivalent on, so ⌘C and ⌘Z would die in the dialog's fields. |
| `recording_shortcut` | As `modal`, and every key equivalent reaches egui as the plain key press (⌘Q, ⌘H, ⌘C included), so the recorder sees it. |
| `text_editing` | A key equivalent comes back as a click (⌘S saves while typing), except the keys the field handles itself: ⌘C, ⌘X and ⌘V (as `ClipboardKeys` says) and `craft_keymap::text_editing_chords` (⌘A, ⌘Z, ⇧⌘Z, ⌘←, …). A mouse click on one of those items (Edit › Copy, Undo) is a press and release of its shortcut, so it acts on the field. |

Each frame, in this order:

1. `poll`. It uses the gate from the last `set_gate`.
2. `set_gate`, with the app's state for this frame.
3. `take_clicks`, and run the commands it returns: the clicks since the last frame that the gate
   allows now. Minimize and Quit are already handled.
4. `sync_with`, which lays the menus out again only when its key changed or a menu event
   arrived, and re-syncs them in place when the gate changed or, with `update_while_open`, a menu
   started or stopped tracking.

```rust
// In the frame:
if let Some(menu) = &mut self.native_menu {
    menu.poll(ctx);
    menu.set_gate(
        Gate::default()
            .modal(self.dialog.is_some())
            .recording_shortcut(self.shortcut_editor.is_recording())
            .text_editing(ctx.wants_keyboard_input()),
    );
    for command in menu.take_clicks(ctx) {
        self.run_command(ctx, &command);
    }
    for c in menu.sync_with(&(&self.menu_bar, &self.workspace), || craft_menu::mac_layout(&self.menu_bar(), &LayoutOptions::new("PhotoCraft"))) {
        log::info!("menu: {} is {} on macOS and {} in the app; {}", c.shortcut, c.system, c.command, c.resolution);
    }
}
```

`sync_with` builds the layout only when its key changed or a menu event arrived, because
building the rows usually walks every command's enabled state. The backend then updates labels,
enabled and checked in place and rebuilds only when `structure_key` (or, for the open
documents, `window_key`) changes. Adding or removing an item in a dynamic list (recent files,
workspaces, plugins) changes `structure_key`; relabelling one doesn't. An item that was a check
item once stays one, unchecked, when the app's state stops giving it a checked state, so that
doesn't rebuild the menus.

The key is a `MemoProps` value: the menu model held in a `Tracked<MenuBar>` (`apply_state` and
`apply_keymap` write it only when an item changes, so its revision moves only then) and whatever
else the layout reads, each as a checked input, so a change that comes without input (a load
finishing on a worker) reaches the menus the frame it lands.

An app that needs a click while egui is idle (to wake its own loop, or hand the command to a
worker) sets `menu.on_command(Box::new(|command| ..))`. The hook runs from the menu event
handler as the click arrives, on the main thread, for the app commands the gate allows; key
equivalents reported as key presses and the built-in items don't reach it. It returns `true`
when it ran the command; `take_clicks` leaves those out and returns the others.
