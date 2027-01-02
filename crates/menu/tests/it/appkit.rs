//! The macOS menu bar end to end, on the main thread (`harness = false`): install the sample bar through
//! `craft_menu::mac::install`, read AppKit's menu bar back, update it in place, then choose items the ways AppKit
//! can: a key equivalent (a real ⌘R key-down through `-[NSMenu performKeyEquivalent:]`) must reach egui as the key
//! press it was, a click (`-[NSMenu performActionForItemAtIndex:]`) must come back from `take_clicks`, also when the
//! click is ↩ inside the open menu, and a click made with ⌥ held on a row with an alternate runs the alternate. A mixed
//! item shows AppKit's dash.
//!
//! [`Case::Stale`] and [`Case::StaleUpdateWhileOpen`] read which rows AppKit has enabled in closed menus while the model
//! disables them, without and with `MacOptions::update_while_open`.

use craft_keymap::Mods;
use craft_menu::{
    Alternate, CommandRef, Document, Gate, Item, ItemState, LayoutOptions, MenuBar, MenuRole, NativeMenu, Node, apply_state, mac, mac_layout,
};
use craft_ui::contract::Tracked;
use craft_ui::testing::Frames;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSControlStateValueMixed, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventMask, NSEventModifierFlags,
    NSEventSubtype, NSEventType, NSMenu,
};
use objc2_foundation::{NSPoint, NSString};

use super::sample;

/// What one child process checks.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Case {
    MenuBar,
    Stale,
    StaleUpdateWhileOpen,
}

impl Case {
    pub(super) fn arg(self) -> &'static str {
        match self {
            Case::MenuBar => "menu-bar",
            Case::Stale => "stale",
            Case::StaleUpdateWhileOpen => "stale-update-while-open",
        }
    }

    pub(super) fn of(arg: &str) -> Option<Case> {
        [Case::MenuBar, Case::Stale, Case::StaleUpdateWhileOpen].into_iter().find(|case| case.arg() == arg)
    }
}

pub(super) fn run(case: Case) {
    match case {
        Case::MenuBar => menu_bar(),
        Case::Stale | Case::StaleUpdateWhileOpen => closed_menus_with_a_stale_state(case),
    }
}

/// The process's application, launched. AppKit must be on the main thread.
fn launch() -> Retained<NSApplication> {
    let Some(mtm) = MainThreadMarker::new() else {
        println!("mac_appkit: harness = false runs on the main thread");
        std::process::exit(1);
    };
    let nsapp = NSApplication::sharedApplication(mtm);
    nsapp.finishLaunching();
    nsapp
}

fn titles(menu: &NSMenu) -> Vec<String> {
    (0..menu.numberOfItems()).filter_map(|i| menu.itemAtIndex(i)).filter(|it| !it.isSeparatorItem()).map(|it| it.title().to_string()).collect()
}

fn submenu(menu: &NSMenu, title: &str) -> Retained<NSMenu> {
    (0..menu.numberOfItems())
        .filter_map(|i| menu.itemAtIndex(i))
        .find(|it| it.title().to_string() == title)
        .and_then(|it| it.submenu())
        .unwrap_or_else(|| panic!("no {title} submenu in {:?}", titles(menu)))
}

fn index(menu: &NSMenu, title: &str) -> isize {
    (0..menu.numberOfItems())
        .find(|&i| menu.itemAtIndex(i).is_some_and(|it| it.title().to_string() == title))
        .unwrap_or_else(|| panic!("no {title} in {:?}", titles(menu)))
}

fn main_menu(nsapp: &NSApplication) -> Retained<NSMenu> {
    nsapp.mainMenu().expect("a main menu")
}

/// Make `event` AppKit's current event, as the run loop does before dispatching it.
fn dequeue(nsapp: &NSApplication, event: &NSEvent) -> Retained<NSEvent> {
    nsapp.postEvent_atStart(event, true);
    let mode = NSString::from_str("kCFRunLoopDefaultMode");
    let got = nsapp.nextEventMatchingMask_untilDate_inMode_dequeue(NSEventMask::Any, None, &mode, true).expect("the posted event");
    assert_eq!(got.r#type(), event.r#type());
    got
}

fn key_down(chars: &str, code: u16, flags: NSEventModifierFlags) -> Retained<NSEvent> {
    let s = NSString::from_str(chars);
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        0,
        None,
        &s,
        &s,
        false,
        code,
    )
    .expect("a key event")
}

/// The current event of a mouse click on a menu row: not a key-down, with `flags` held.
fn other(flags: NSEventModifierFlags) -> Retained<NSEvent> {
    NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,
        NSPoint::new(0.0, 0.0),
        flags,
        0.0,
        0,
        None,
        NSEventSubtype::ApplicationActivated.0,
        0,
        0,
    )
    .expect("an application-defined event")
}

/// The sample bar with View › Rulers on ⌘R, and Merge Visible with Stamp Visible as its ⌥ alternate.
fn bar(documents: usize) -> MenuBar {
    let mut bar = sample::sample(false, true);
    if let Some(view) = bar.menus.iter_mut().find(|m| m.role == MenuRole::View) {
        view.children.push(Node::Item(Item::new("view.rulers", "Rulers").shortcut(sample::chord("Cmd+R"))));
        view.children.push(Node::Item(Item::new("layer.mergeVisible", "Merge Visible").alternate(Alternate::new(Mods::ALT, "layer.stampVisible"))));
    }
    for n in 1..documents {
        bar.documents.push(Document::new(format!("doc.{n}").as_str(), format!("Untitled-{}", n + 1)));
    }
    bar
}

/// One frame, as an app runs it: poll before and after, run the clicks. Returns what egui saw of the input and
/// the commands the menu returned.
fn pass(menu: &mut NativeMenu, frames: &mut Frames) -> (Vec<egui::Event>, Vec<CommandRef>) {
    menu.poll(&frames.ctx);
    let mut seen = Vec::new();
    let mut clicks = Vec::new();
    frames.frame(vec![], |ui| {
        seen = ui.ctx().input(|input| input.events.clone());
        clicks = menu.take_clicks(ui.ctx());
    });
    menu.poll(&frames.ctx);
    (seen, clicks)
}

/// The key events in `seen`: the key, whether it is a press, and whether ⌘ is held.
fn keys(seen: &[egui::Event]) -> Vec<(egui::Key, bool, bool)> {
    seen.iter()
        .filter_map(|e| if let egui::Event::Key { key, pressed, modifiers, .. } = e { Some((*key, *pressed, modifiers.command)) } else { None })
        .collect()
}

/// Closed menus whose model is stale: which rows AppKit has enabled, and what a stale row's key equivalent gives egui.
fn closed_menus_with_a_stale_state(case: Case) {
    let nsapp = launch();
    let mut frames = Frames::new();
    frames.ctx.set_os(egui::os::OperatingSystem::Mac);
    let options = LayoutOptions::new("Sample");
    // The model as the last opening left it: Extras (no shortcut), Layers (F7, no key equivalent) and Rulers (⌘R)
    // disabled. `enabled` is the state after the app's refresh.
    let update = case == Case::StaleUpdateWhileOpen;
    let layout = |enabled: bool| {
        let mut bar = Tracked::new(bar(1));
        apply_state(&mut bar, |command| {
            let stale = ["view.extras", "panel.layers", "view.rulers"].contains(&command.id.as_str());
            ItemState::default().enabled(enabled || !stale)
        });
        mac_layout(&bar, &options)
    };
    let native = mac::MacOptions::default().update_while_open(update);
    let mut menu = mac::install_with(&frames.ctx, &layout(false).bar, native).expect("the menu bar installs");
    let enabled = |top: &str, title: &str| {
        let rows = submenu(&main_menu(&nsapp), top);
        rows.itemAtIndex(index(&rows, title)).expect(title).isEnabled()
    };
    menu.sync_with(&1_u64, || layout(false));
    assert!(!enabled("View", "Extras"), "{}: a disabled row without a shortcut stays disabled", case.arg());
    assert!(!enabled("Window", "Layers"), "{}: a disabled row whose key is no key equivalent stays disabled", case.arg());
    assert_eq!(enabled("View", "Rulers"), update, "{}: only the option enables a disabled row for its key equivalent", case.arg());

    // ⌘R reaches egui only with the option: AppKit doesn't pass a disabled item's key equivalent on.
    let press = dequeue(&nsapp, &key_down("r", 15, NSEventModifierFlags::Command));
    main_menu(&nsapp).performKeyEquivalent(&press);
    let (seen, clicks) = pass(&mut menu, &mut frames);
    let expected: &[_] = if update { &[(egui::Key::R, true, true), (egui::Key::R, false, true)] } else { &[] };
    assert_eq!(keys(&seen), expected, "{}: what ⌘R on the stale row gives egui", case.arg());
    assert!(clicks.is_empty(), "{}: a key equivalent is no click: {clicks:?}", case.arg());

    // The press leaves the rows without a key equivalent alone, and the app's refresh enables them.
    menu.sync_with(&1_u64, || layout(false));
    assert!(!enabled("View", "Extras"), "{}: Extras is still disabled before the refresh", case.arg());
    menu.sync_with(&2_u64, || layout(true));
    assert!(enabled("View", "Extras") && enabled("Window", "Layers"), "{}: the refresh enables them", case.arg());
    println!("mac_appkit {}: ok", case.arg());
}

fn menu_bar() {
    let nsapp = launch();
    let options = LayoutOptions::new("Sample");
    let layout = |documents: usize| mac_layout(&bar(documents), &options);

    let mut frames = Frames::new();
    frames.ctx.set_os(egui::os::OperatingSystem::Mac);
    let Some(mut menu) = mac::install(&frames.ctx, &layout(1).bar) else {
        println!("mac_appkit: the menu bar did not install");
        std::process::exit(1);
    };
    // The Mac layout, as AppKit has it.
    let main = main_menu(&nsapp);
    let tops: Vec<String> = (0..main.numberOfItems()).filter_map(|i| main.itemAtIndex(i)?.submenu()).map(|m| m.title().to_string()).collect();
    assert_eq!(tops, ["Sample", "File", "Edit", "View", "Window", "Help"]);
    let app_menu = submenu(&main, "Sample");
    let quit = app_menu.itemAtIndex(index(&app_menu, "Quit Sample")).expect("Quit");
    assert_eq!(quit.keyEquivalent().to_string(), "q");
    assert_eq!(quit.keyEquivalentModifierMask(), NSEventModifierFlags::Command);
    assert!(!titles(&submenu(&main, "File")).iter().any(|n| n == "Exit"), "Exit moved to the app menu as Quit");
    assert_eq!(nsapp.windowsMenu().map(|m| m.title().to_string()).as_deref(), Some("Window"), "AppKit knows the Window menu");
    assert_eq!(nsapp.helpMenu().map(|m| m.title().to_string()).as_deref(), Some("Help"), "AppKit knows the Help menu");

    // A synchronous Open/Save panel may start before egui can observe its key window.
    // The standard responder menu must already be installed, and stay installed across
    // nested/worker-held guards and menu sync. Restoring preserves AppKit's registrations.
    let first = mac::system_panel(&frames.ctx, &options).expect("native panel menu");
    let panel = main_menu(&nsapp);
    let panel_edit = submenu(&panel, "Edit");
    let paste = panel_edit.itemAtIndex(index(&panel_edit, "Paste")).expect("standard Paste");
    assert_eq!(paste.keyEquivalent().to_string(), "v");
    assert_eq!(paste.keyEquivalentModifierMask(), NSEventModifierFlags::Command);
    assert_eq!(panel.numberOfItems(), 2, "no document commands in a modal panel");
    let second = mac::system_panel(&frames.ctx, &options).expect("nested guard");
    drop(first);
    menu.sync_with(&0_u64, || layout(1));
    assert_eq!(Retained::as_ptr(&panel), Retained::as_ptr(&main_menu(&nsapp)));
    std::thread::spawn(move || drop(second)).join().expect("panel worker");
    menu.poll(&frames.ctx);
    assert_eq!(Retained::as_ptr(&main), Retained::as_ptr(&main_menu(&nsapp)));
    assert_eq!(nsapp.windowsMenu().map(|m| m.title().to_string()).as_deref(), Some("Window"));
    assert_eq!(nsapp.helpMenu().map(|m| m.title().to_string()).as_deref(), Some("Help"));

    // A gate change greys File › New in place: same NSMenu, no rebuild.
    let new_enabled = |bar: &NSMenu| {
        let file = submenu(bar, "File");
        file.itemAtIndex(index(&file, "New")).expect("New").isEnabled()
    };
    assert!(new_enabled(&main), "no dialog: New is enabled");
    menu.set_gate(Gate::default().modal(true));
    menu.sync_with(&1_u64, || layout(1));
    assert!(Retained::as_ptr(&main) == Retained::as_ptr(&main_menu(&nsapp)), "the gate updated the menu, not rebuilt it");
    assert!(!new_enabled(&main_menu(&nsapp)), "a dialog greys New");
    menu.set_gate(Gate::default());
    menu.sync_with(&1_u64, || layout(1));
    assert!(new_enabled(&main_menu(&nsapp)), "New is enabled again");

    // A key equivalent: ⌘R reaches egui as the key press ⌘R, once, and is no click.
    let press = dequeue(&nsapp, &key_down("r", 15, NSEventModifierFlags::Command));
    assert!(main_menu(&nsapp).performKeyEquivalent(&press), "⌘R is View › Rulers' key equivalent");
    let (seen, clicks) = pass(&mut menu, &mut frames);
    let keys = keys(&seen);
    // AppKit took only the key-down, and egui-winit passes on no key-up of it: the menu adds the release.
    assert_eq!(keys, [(egui::Key::R, true, true), (egui::Key::R, false, true)], "the key press and its release");
    assert!(clicks.is_empty(), "a key equivalent is no click: {clicks:?}");

    // A click: View › Rulers chosen with the mouse comes back as a click, and no key press reaches egui.
    let view = submenu(&main_menu(&nsapp), "View");
    let rulers = index(&view, "Rulers");
    dequeue(&nsapp, &other(NSEventModifierFlags::empty()));
    view.performActionForItemAtIndex(rulers);
    let (seen, clicks) = pass(&mut menu, &mut frames);
    assert!(!seen.iter().any(|e| matches!(e, egui::Event::Key { .. })), "a click is no key press: {seen:?}");
    assert_eq!(clicks, [CommandRef::new("view.rulers")], "the click");

    // ↩ inside the open menu is a key-down without ⌘: still a click.
    dequeue(&nsapp, &key_down("\r", 36, NSEventModifierFlags::empty()));
    view.performActionForItemAtIndex(rulers);
    let (seen, clicks) = pass(&mut menu, &mut frames);
    assert!(!seen.iter().any(|e| matches!(e, egui::Event::Key { .. })), "↩ in the menu is a click: {seen:?}");
    assert_eq!(clicks, [CommandRef::new("view.rulers")], "↩ on Rulers");

    // A row with an alternate: a plain click runs the row's command, a click with ⌥ held runs the alternate.
    let merge = index(&view, "Merge Visible");
    dequeue(&nsapp, &other(NSEventModifierFlags::empty()));
    view.performActionForItemAtIndex(merge);
    assert_eq!(pass(&mut menu, &mut frames).1, [CommandRef::new("layer.mergeVisible")], "no ⌥: the row's own command");
    dequeue(&nsapp, &other(NSEventModifierFlags::Option));
    view.performActionForItemAtIndex(merge);
    assert_eq!(pass(&mut menu, &mut frames).1, [CommandRef::new("layer.stampVisible")], "⌥-click: the alternate");

    // Window ends with the open documents. Opening one rebuilds only the Window menu, which AppKit still knows as
    // its Window menu; choosing a row brings that document forward.
    menu.sync_with(&2_u64, || layout(2));
    assert!(Retained::as_ptr(&main) == Retained::as_ptr(&main_menu(&nsapp)), "a new document rebuilt only the Window menu");
    let window = submenu(&main_menu(&nsapp), "Window");
    assert!(nsapp.windowsMenu().is_some_and(|w| Retained::as_ptr(&w) == Retained::as_ptr(&window)), "AppKit knows the new Window menu");
    let rows = [window.numberOfItems() - 2, window.numberOfItems() - 1];
    let shown: Vec<String> = rows.iter().filter_map(|&i| window.itemAtIndex(i)).map(|it| it.title().to_string()).collect();
    assert_eq!(shown, ["Untitled-1", "Untitled-2"], "the documents, after Bring All to Front: {:?}", titles(&window));
    dequeue(&nsapp, &other(NSEventModifierFlags::empty()));
    window.performActionForItemAtIndex(rows[1]);
    assert_eq!(pass(&mut menu, &mut frames).1, [CommandRef::new("doc.1")], "choosing the second row brings that document forward");

    // View › Snap To while Snap is off: the checked entries, greyed or not, show the dash, the unchecked one nothing;
    // with Snap on they show the check mark. The Window menu, which is rebuilt on its own, shows the dash too, on
    // the app's own Zoom and not on the system's Zoom above it.
    let snapping = |snap: bool, documents: usize| {
        let mark = |id: &'static str, label: &'static str| if snap { Item::new(id, label).check(true) } else { Item::new(id, label).mixed() };
        let mut bar = bar(documents);
        for m in &mut bar.menus {
            if m.role == MenuRole::View {
                let entries = vec![
                    mark("snap.guides", "Guides & Rulers").into(),
                    mark("snap.grid", "Grid").enabled(false).into(),
                    Item::new("snap.layers", "Layers").check(false).into(),
                ];
                m.children.push(Node::submenu("Snap To", entries));
            }
            if m.role == MenuRole::Window {
                m.children.insert(0, mark("window.zoomed", "Zoom").into());
            }
        }
        mac_layout(&bar, &options)
    };
    let states = || {
        let main = main_menu(&nsapp);
        let snap_to = submenu(&submenu(&main, "View"), "Snap To");
        let window = submenu(&main, "Window");
        let zooms: Vec<_> = (0..window.numberOfItems())
            .filter_map(|i| window.itemAtIndex(i))
            .filter(|it| it.title().to_string() == "Zoom")
            .map(|it| it.state())
            .collect();
        assert_eq!(zooms.len(), 2, "the system's Zoom and the app's: {:?}", titles(&window));
        assert_eq!(zooms[0], NSControlStateValueOff, "the system's Zoom has no mark");
        let [guides, grid, layers] =
            ["Guides & Rulers", "Grid", "Layers"].map(|title| snap_to.itemAtIndex(index(&snap_to, title)).expect("the item").state());
        [guides, grid, layers, zooms[1]]
    };
    let (on, off, dash) = (NSControlStateValueOn, NSControlStateValueOff, NSControlStateValueMixed);
    menu.sync_with(&3_u64, || snapping(false, 2));
    assert_eq!(states(), [dash, dash, off, dash], "Snap off: dashes for the checked entries");
    // AppKit flips the item when it is chosen: the next sync brings the dash back.
    let snap_to = submenu(&submenu(&main_menu(&nsapp), "View"), "Snap To");
    dequeue(&nsapp, &other(NSEventModifierFlags::empty()));
    snap_to.performActionForItemAtIndex(index(&snap_to, "Guides & Rulers"));
    assert_ne!(states()[0], dash, "choosing the item flipped it");
    assert_eq!(pass(&mut menu, &mut frames).1, [CommandRef::new("snap.guides")], "the click");
    menu.sync_with(&3_u64, || snapping(false, 2));
    assert_eq!(states(), [dash, dash, off, dash], "the dash is back after the click");
    menu.sync_with(&4_u64, || snapping(false, 3));
    assert_eq!(states(), [dash, dash, off, dash], "a new document rebuilt the Window menu with its dash");
    menu.sync_with(&5_u64, || snapping(true, 3));
    assert_eq!(states(), [on, on, off, on], "Snap on: check marks");

    println!("mac_appkit: ok");
}
