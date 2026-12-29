//! The edge reveal's zones (photocraft#19875) and Shift+Tab in body-only mode (photocraft#16842). The zones are the
//! outer 10 px on the start and end sides; in standard screen mode the body leaves those strips free where they reveal
//! hidden panels (both sides after Tab, the end after Shift+Tab). In body-only mode Shift+Tab shows the end dock alone,
//! Tab while it shows shows everything, and the revealed panels' room starts below the bars that cover the body.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::display::Text;
use craft_ui::runtime::env::{PaneEdge, RootEnv, ShellCx, WindowKey};
use craft_ui::runtime::focus::{KeyUse, host_canvas};
use craft_ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft_ui::shell::{AppShell, ScreenMode, Slot};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Frames, trial};
use egui::{Event, Key, Modifiers, Rect, Sense, ViewportId, pos2};

/// A window whose root lets a bare Tab toggle the chrome, as an app with a document canvas sets it.
fn window() -> Frames {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.tab_toggles_chrome = true;
    frames.root(root);
    frames
}

/// What one pass of the shell showed: the window's rect, the slots, the body's rect and the shell the body saw.
struct Seen {
    window: Rect,
    slots: Vec<(&'static str, Rect)>,
    body: Rect,
    shell: Option<ShellCx>,
}

/// One frame of a shell with a title bar, an options bar and a document canvas in the body, with nothing focused, so
/// Tab reaches the shell.
fn pass(windows: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>) -> Seen {
    let mut seen = Seen { window: Rect::NOTHING, slots: Vec::new(), body: Rect::NOTHING, shell: None };
    windows.frame(events, |ui| {
        let window = ui.max_rect();
        let mut shell = None;
        let out = AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut *mode))
            .title(
                Slot::new("title").reveal(),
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
            .body(|ui, cx, _| {
                shell = cx.shell();
                let canvas = ui.scope_id().with("document");
                ui.interact(ui.max_rect(), canvas, Sense::click());
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
            })
            .show(ui, &mut ());
        seen = Seen { window, slots: out.regions.slots.clone(), body: out.regions.body, shell };
    });
    seen
}

fn settled(windows: &mut Frames, mode: &mut ScreenMode) -> Seen {
    (0..3).map(|_| pass(windows, mode, vec![])).last().expect("three passes")
}

fn key(windows: &mut Frames, mode: &mut ScreenMode, modifiers: Modifiers) -> Seen {
    let key = |pressed| Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers };
    pass(windows, mode, vec![key(true)]);
    pass(windows, mode, vec![key(false)]);
    settled(windows, mode)
}

fn tab(windows: &mut Frames, mode: &mut ScreenMode) -> Seen {
    key(windows, mode, Modifiers::NONE)
}

/// Shift+Tab, as the window command asks the shell for it.
fn shift_tab(windows: &mut Frames, mode: &mut ScreenMode) -> Seen {
    request_chrome_toggle(&windows.ctx, ViewportId::ROOT, ChromeToggle::PanelsKeepTools);
    settled(windows, mode)
}

fn slot_keys(seen: &Seen) -> Vec<&'static str> {
    seen.slots.iter().map(|(key, _)| *key).collect()
}

/// Whether the pointer at `x`, halfway down the window, reveals the bars in full screen.
fn reveals_at(x: f32) -> bool {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreen;
    let seen = settled(&mut windows, &mut mode);
    let point = pos2(seen.window.min.x + x, seen.window.center().y);
    pass(&mut windows, &mut mode, vec![moved(point)]);
    let seen = settled(&mut windows, &mut mode);
    seen.shell.is_some_and(|shell| shell.revealed())
}

#[trial]
fn the_edge_zones_are_ten_pixels_wide() {
    assert!(reveals_at(9.5), "the pointer 9.5 px from the start edge is inside the zone");
    assert!(!reveals_at(10.5), "the pointer 10.5 px from the start edge is outside it");
}

#[trial]
fn tab_in_standard_leaves_the_zones_free_and_shift_tab_the_end_one() {
    let mut windows = window();
    let mut mode = ScreenMode::Standard;
    let normal = settled(&mut windows, &mut mode);
    assert_eq!((normal.body.min.x, normal.body.max.x), (normal.window.min.x, normal.window.max.x), "the body spans the window's width");

    let hidden = tab(&mut windows, &mut mode);
    let window = hidden.window;
    assert!(hidden.body.min.x >= window.min.x + 9.5 && hidden.body.min.x < window.min.x + 10.5, "after Tab the body starts after the start zone");
    assert!(hidden.body.max.x <= window.max.x - 9.5 && hidden.body.max.x > window.max.x - 10.5, "and ends before the end zone");

    let shown = tab(&mut windows, &mut mode);
    assert_eq!(shown.body, normal.body, "Tab again gives the body its width back");

    let panels = shift_tab(&mut windows, &mut mode);
    assert_eq!(panels.body.min.x, normal.body.min.x, "after Shift+Tab the start side keeps the tools: no free strip there");
    assert!(panels.body.max.x <= window.max.x - 9.5, "and the end side leaves its zone free");
    shift_tab(&mut windows, &mut mode);

    mode = ScreenMode::FullScreenWithMenuBar;
    let with_menu = settled(&mut windows, &mut mode);
    let with_menu_panels = shift_tab(&mut windows, &mut mode);
    assert_eq!(with_menu_panels.body, with_menu.body, "Full Screen Mode With Menu Bar keeps today's body after Shift+Tab");
}

#[trial]
fn shift_tab_in_full_screen_flips_the_docks_alone() {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreen;
    let only = settled(&mut windows, &mut mode);
    let docks = |seen: &Seen| {
        let shell = seen.shell.as_ref().expect("the body sees its shell");
        (shell.dock_visible(PaneEdge::Start), shell.dock_visible(PaneEdge::End), shell.dock_visible(PaneEdge::Bottom), shell.floating_visible())
    };
    assert_eq!(docks(&only), (false, false, false, false), "full screen shows no dock");

    let flipped = shift_tab(&mut windows, &mut mode);
    assert_eq!(docks(&flipped), (true, true, true, false), "Shift+Tab shows every dock and no floating panel (storytold/photocraft#28305)");
    assert!(slot_keys(&flipped).is_empty(), "and no bar");
    assert_eq!(flipped.body, only.body, "the body keeps its rect");
    assert_eq!(docks(&shift_tab(&mut windows, &mut mode)), (false, false, false, false), "Shift+Tab again hides them");

    shift_tab(&mut windows, &mut mode);
    let all = tab(&mut windows, &mut mode);
    assert_eq!(docks(&all), (true, true, true, true), "Tab while the docks show alone shows everything");
    assert_eq!(slot_keys(&all), ["title", "options"], "the bars included");
    assert_eq!(docks(&tab(&mut windows, &mut mode)), (false, false, false, false), "Tab again hides everything");

    tab(&mut windows, &mut mode);
    let without_dock = shift_tab(&mut windows, &mut mode);
    assert_eq!(docks(&without_dock), (true, false, false, false), "Shift+Tab under the Tab reveal hides the end dock alone");
    assert_eq!(slot_keys(&without_dock), ["title", "options"], "and the bars stay");
    request_chrome_toggle(&windows.ctx, ViewportId::ROOT, ChromeToggle::ShowPanels);
    let shown = settled(&mut windows, &mut mode);
    assert_eq!(docks(&shown), (true, true, true, true), "ShowPanels brings the dock Shift+Tab hid back");
    assert_eq!(slot_keys(&shown), ["title", "options"], "and keeps the bars the Tab reveal shows");

    mode = ScreenMode::Standard;
    settled(&mut windows, &mut mode);
    mode = ScreenMode::FullScreen;
    assert_eq!(docks(&settled(&mut windows, &mut mode)), (false, false, false, false), "a screen-mode change ends the flip");
}

#[trial]
fn the_tab_reveal_room_starts_below_the_bars_over_the_body() {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreen;
    let only = settled(&mut windows, &mut mode);
    let room = |seen: &Seen| seen.shell.as_ref().expect("the body sees its shell").reveal_room();
    assert_eq!(room(&only), only.body, "with nothing revealed the room is the whole body");

    let revealed = tab(&mut windows, &mut mode);
    let bars_bottom = revealed.slots.iter().map(|(_, rect)| rect.max.y).fold(f32::NEG_INFINITY, f32::max);
    assert_eq!(revealed.body, only.body, "the revealed bars cover the body and leave its rect as it is");
    assert!(room(&revealed).min.y >= bars_bottom - 0.5, "the room revealed panels take starts below the bars");
    assert!(room(&revealed).min.y > revealed.body.min.y, "so it is shorter than the body");
    assert_eq!(room(&revealed).max.y, revealed.body.max.y, "and ends where the body does");
}
