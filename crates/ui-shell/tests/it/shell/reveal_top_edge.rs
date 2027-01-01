//! The top edge with the bars hidden (photocraft#19877): in Standard after Tab and in Full Screen the pointer there
//! shows nothing, as at the bottom edge; the start edge still reveals the rail, Tab still shows every bar, and Full
//! Screen With Menu Bar after Tab keeps its top-edge reveal.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::display::Text;
use craft_ui::runtime::env::{RevealEdge, RootEnv, WindowKey};
use craft_ui::runtime::focus::{KeyUse, host_canvas};
use craft_ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft_ui::shell::{AppShell, ScreenMode, Slot};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Frames, trial};
use egui::{Event, Key, Modifiers, Pos2, Rect, Sense, ViewportId, pos2};

/// Inside the top strip, away from the start and end strips.
const TOP: Pos2 = pos2(400.0, 1.0);
/// Inside the start strip, away from the top one.
const START: Pos2 = pos2(1.0, 300.0);
/// Away from every strip and from the rail a reveal shows.
const MIDDLE: Pos2 = pos2(400.0, 300.0);

fn window() -> Frames {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.tab_toggles_chrome = true;
    frames.root(root);
    frames
}

/// One frame of a document window's shell, a title bar, an options bar, a status bar and a tool rail around a
/// document canvas, with nothing focused so Tab reaches the shell. Returns the slots it laid out.
fn pass(windows: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>) -> Vec<&'static str> {
    laid(windows, mode, events).into_iter().map(|(key, _)| key).collect()
}

/// One frame of [`pass`]'s shell. Returns the slots it laid out, with their rects.
fn laid(windows: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>) -> Vec<(&'static str, Rect)> {
    let mut slots = Vec::new();
    windows.frame(events, |ui| {
        let out = AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut *mode))
            .title_bar_if(
                true,
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Text::new("Title").show(ui);
                },
            )
            .options_bar(
                true,
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Text::new("Options").show(ui);
                },
            )
            .status(
                true,
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Text::new("Status").show(ui);
                },
            )
            .start(
                Slot::new("tools").reveal(),
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Text::new("Tools").show(ui);
                },
            )
            .body(|ui, _, _| {
                let canvas = ui.scope_id().with("document");
                ui.interact(ui.max_rect(), canvas, Sense::click());
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
            })
            .show(ui, &mut ());
        slots = out.regions.slots;
    });
    slots
}

/// The slots once the pointer has rested at `at` for a few passes.
fn at(windows: &mut Frames, mode: &mut ScreenMode, at: Pos2) -> Vec<&'static str> {
    pass(windows, mode, vec![moved(at)]);
    (0..4).map(|_| pass(windows, mode, vec![])).last().expect("four passes")
}

fn tab(windows: &mut Frames, mode: &mut ScreenMode) -> Vec<&'static str> {
    let key = |pressed| Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    pass(windows, mode, vec![key(true)]);
    pass(windows, mode, vec![key(false)]);
    (0..3).map(|_| pass(windows, mode, vec![])).last().expect("three passes")
}

#[trial]
fn the_top_edge_reveals_nothing_in_standard_after_tab() {
    let mut windows = window();
    let mut mode = ScreenMode::Standard;
    at(&mut windows, &mut mode, MIDDLE);
    let hidden = tab(&mut windows, &mut mode);
    assert!(!hidden.contains(&"options") && !hidden.contains(&"tools"), "Tab hid the options bar and the rail");
    assert_eq!(at(&mut windows, &mut mode, TOP), hidden, "the pointer at the top edge leaves the bars hidden");
    let start = at(&mut windows, &mut mode, START);
    assert!(start.contains(&"tools") && !start.contains(&"options"), "the start edge still reveals the rail, and only the rail");
    at(&mut windows, &mut mode, MIDDLE);
    let shown = tab(&mut windows, &mut mode);
    assert!(shown.contains(&"options") && shown.contains(&"tools"), "Tab shows every bar again");
}

#[trial]
fn the_top_edge_reveals_nothing_in_full_screen() {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreen;
    assert!(at(&mut windows, &mut mode, MIDDLE).is_empty(), "full screen shows the body only");
    assert!(at(&mut windows, &mut mode, TOP).is_empty(), "the pointer at the top edge shows neither the title bar nor the options bar");
    assert!(at(&mut windows, &mut mode, START).contains(&"tools"), "the start edge still reveals the rail");
    at(&mut windows, &mut mode, MIDDLE);
    assert!(tab(&mut windows, &mut mode).contains(&"options"), "Tab still shows the bars");
}

#[trial]
fn the_top_edge_still_reveals_in_full_screen_with_menu_bar_after_tab() {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreenWithMenuBar;
    at(&mut windows, &mut mode, MIDDLE);
    assert!(tab(&mut windows, &mut mode).is_empty(), "Tab there hides every slot");
    assert!(at(&mut windows, &mut mode, TOP).contains(&"options"), "the pointer at the top edge reveals the options bar, as before");
}

#[trial]
fn a_command_top_reveal_in_full_screen_holds_while_the_pointer_is_over_the_bars() {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreen;
    at(&mut windows, &mut mode, MIDDLE);
    request_chrome_toggle(&windows.ctx, ViewportId::ROOT, ChromeToggle::Reveal(Some(RevealEdge::Top)));
    let revealed: Vec<_> = (0..3).map(|_| laid(&mut windows, &mut mode, vec![])).last().expect("three passes");
    let (_, bar) = *revealed.iter().find(|(key, _)| *key == "options").expect("the command reveals the options bar");
    assert!(at(&mut windows, &mut mode, bar.center()).contains(&"options"), "the pointer moving onto the revealed bar keeps it shown");
    assert!(!at(&mut windows, &mut mode, MIDDLE).contains(&"options"), "the pointer leaving the bar hides it");
}
