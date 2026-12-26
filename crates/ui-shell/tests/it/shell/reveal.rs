//! Tab in a window shell: it hides and shows the chrome, and a screen-mode change clears what it did. A command reveal
//! pins an edge until the pointer moves, and `chrome_state` reads what the shell left.

use craft_behavior::MotionMode;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::display::Text;
use craft_ui::runtime::env::{RevealEdge, RootEnv, WindowKey};
use craft_ui::runtime::focus::{KeyUse, host_canvas};
use craft_ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft_ui::shell::{AppShell, ChromeState, EDGE_REVEAL_STRIP, ScreenMode, Slot, chrome_state};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use egui::{Event, Key, Modifiers, Pos2, Rect, Sense, ViewportId, pos2};

/// Where the pointer rests, well away from every strip and from the rail a reveal shows.
const HERE: Pos2 = pos2(300.0, 200.0);
/// A pointer position other than [`HERE`], as far from the strips.
const THERE: Pos2 = pos2(320.0, 210.0);

/// A window whose root lets a bare Tab toggle the chrome, as an app with a document canvas sets it.
fn window() -> Frames {
    window_with_root(RootEnv::default())
}

fn window_with_root(mut root: RootEnv) -> Frames {
    let mut frames = Frames::new();
    root.tab_toggles_chrome = true;
    frames.root(root);
    frames
}

/// What one pass of the shell showed.
struct Seen {
    slots: Vec<&'static str>,
    revealed: bool,
    panels_hidden: bool,
    /// The shell's whole rect, edge strips included.
    window: Rect,
    tools: Option<Rect>,
}

/// One frame of a shell with a tool rail, an options bar its own flag hides and a document canvas in the body, with
/// nothing focused, so Tab reaches the shell.
fn pass(windows: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>) -> Seen {
    shell_pass(windows, mode, events, false)
}

fn shell_pass(windows: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>, delay_sides: bool) -> Seen {
    let mut seen = None;
    windows.frame(events, |ui| {
        let window = ui.max_rect();
        let shell = AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut *mode))
            .delay_side_reveal(delay_sides)
            .start(
                Slot::new("tools").reveal(),
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Text::new("Tools").show(ui);
                },
            )
            .options_bar(
                false,
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Text::new("Options").show(ui);
                },
            )
            .body(|ui, _, _| {
                let canvas = ui.scope_id().with("document");
                ui.interact(ui.max_rect(), canvas, Sense::click());
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
            });
        let shell = if delay_sides {
            shell.end(
                Slot::new("panels").reveal(),
                |_| Some(0),
                |ui, _, _| {
                    Text::new("Panels").show(ui);
                },
            )
        } else {
            shell
        };
        let out = shell.show(ui, &mut ());
        seen = Some(Seen {
            slots: out.regions.slots.iter().map(|(key, _)| *key).collect(),
            revealed: out.revealed,
            panels_hidden: out.panels_hidden,
            window,
            tools: out.regions.slots.iter().find_map(|(key, rect)| (*key == "tools").then_some(*rect)),
        });
    });
    seen.expect("the window showed the shell")
}

/// Returns how many slots show and whether a reveal shows them.
fn shown(windows: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>) -> (usize, bool) {
    let seen = pass(windows, mode, events);
    (seen.slots.len(), seen.revealed)
}

fn settled(windows: &mut Frames, mode: &mut ScreenMode) -> Seen {
    (0..3).map(|_| pass(windows, mode, vec![])).last().expect("three passes")
}

fn settle(windows: &mut Frames, mode: &mut ScreenMode) -> (usize, bool) {
    let seen = settled(windows, mode);
    (seen.slots.len(), seen.revealed)
}

fn tab_key(pressed: bool) -> Event {
    Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

fn tabbed(windows: &mut Frames, mode: &mut ScreenMode) -> Seen {
    pass(windows, mode, vec![tab_key(true)]);
    pass(windows, mode, vec![tab_key(false)]);
    settled(windows, mode)
}

fn tab(windows: &mut Frames, mode: &mut ScreenMode) -> (usize, bool) {
    let seen = tabbed(windows, mode);
    (seen.slots.len(), seen.revealed)
}

/// Asks the window's shell for `toggle` in its next pass, as a command handler does.
fn command(windows: &Frames, toggle: ChromeToggle) {
    request_chrome_toggle(&windows.ctx, ViewportId::ROOT, toggle);
}

fn reveal_start(windows: &Frames) {
    command(windows, ChromeToggle::Reveal(Some(RevealEdge::Start)));
}

fn state(windows: &Frames) -> (bool, bool, Option<RevealEdge>) {
    let state = chrome_state(&windows.ctx, ViewportId::ROOT);
    (state.hidden, state.panels_hidden, state.revealed)
}

struct Delayed {
    windows: Frames,
    mode: ScreenMode,
    window: Rect,
}

impl Delayed {
    fn new(mode: ScreenMode) -> Self {
        // The reveal still follows the input clock; unrelated slot animations must not mask its wake.
        let windows = window_with_root(RootEnv::default().motion(MotionMode::Off));
        let mut shell = Self { windows, mode, window: Rect::NOTHING };
        shell.windows.still_clock();
        shell.frame(vec![moved(HERE)]);
        if mode == ScreenMode::Standard {
            command(&shell.windows, ChromeToggle::Panels);
        }
        let hidden = shell.after(0.0);
        assert!(hidden.slots.is_empty(), "the starting window shows the body only");
        shell.window = hidden.window;
        shell
    }

    fn frame(&mut self, events: Vec<Event>) -> Seen {
        shell_pass(&mut self.windows, &mut self.mode, events, true)
    }

    fn after(&mut self, seconds: f64) -> Seen {
        self.windows.advance(seconds);
        (0..3).map(|_| self.frame(vec![])).last().expect("three passes")
    }

    fn edge(&self, edge: RevealEdge) -> Pos2 {
        let x = if edge == RevealEdge::Start { self.window.left() + 4.0 } else { self.window.right() - 4.0 };
        pos2(x, self.window.center().y)
    }

    fn tab(&mut self) -> Seen {
        self.frame(vec![tab_key(true)]);
        self.frame(vec![tab_key(false)]);
        self.after(0.0)
    }

    fn expect_timed_repaint(&self, lower: f64, upper: f64) {
        let wait = self.windows.repaint_delay().expect("a pending reveal schedules a root viewport repaint").as_secs_f64();
        assert!((lower..=upper).contains(&wait), "the root repaint waits {wait}s, expected {lower}..={upper}s");
    }
}

#[trial]
fn passing_the_edge_cancels_show_and_dwell_is_specific_to_the_edge_and_mode() {
    let mut shell = Delayed::new(ScreenMode::Standard);
    let start = shell.edge(RevealEdge::Start);
    assert!(shell.frame(vec![moved(start)]).slots.is_empty());
    assert!(shell.after(0.0).slots.is_empty());
    shell.expect_timed_repaint(0.55, 0.66);
    assert!(shell.after(0.4).slots.is_empty());
    shell.frame(vec![moved(HERE)]);
    assert!(shell.after(0.3).slots.is_empty(), "crossing the rail does not finish a canceled dwell");
    shell.frame(vec![moved(start)]);
    assert!(shell.after(0.5).slots.is_empty(), "a fresh visit does not inherit the first visit's time");
    assert_eq!(shell.after(0.17).slots, ["tools"]);

    for (mode, shown_at_675ms) in [(ScreenMode::Standard, true), (ScreenMode::FullScreen, false)] {
        let mut shell = Delayed::new(mode);
        let end = shell.edge(RevealEdge::End);
        assert!(shell.frame(vec![moved(end)]).slots.is_empty());
        assert_eq!(shell.after(0.675).slots.contains(&"panels"), shown_at_675ms, "the end edge waits longer in Full Screen");
        assert_eq!(shell.after(0.045).slots, ["panels"]);
    }
}

#[trial]
fn returning_to_the_panel_cancels_hide_and_a_later_exit_gets_a_full_delay() {
    let mut shell = Delayed::new(ScreenMode::Standard);
    let start = shell.edge(RevealEdge::Start);
    shell.frame(vec![moved(start)]);
    assert_eq!(shell.after(0.7).slots, ["tools"]);
    let rail = shell.after(0.2).tools.expect("the revealed rail has settled before exit");
    let inside = rail.center();
    assert!(inside.x > shell.window.left() + EDGE_REVEAL_STRIP, "return inside the rail, beyond the edge strip");
    shell.frame(vec![moved(HERE)]);
    assert_eq!(shell.after(0.0).slots, ["tools"]);
    assert_eq!(shell.after(0.2).slots, ["tools"]);
    shell.expect_timed_repaint(0.55, 0.66);
    assert_eq!(shell.after(0.5).slots, ["tools"]);
    shell.frame(vec![moved(inside)]);
    assert_eq!(shell.after(0.2).slots, ["tools"], "returning inside the rail canceled the original hide");
    shell.frame(vec![moved(HERE)]);
    assert_eq!(shell.after(0.8).slots, ["tools"], "a new exit gets its own full delay");
    assert!(shell.after(0.1).slots.is_empty());
}

#[trial]
fn explicit_reveal_remains_immediate_while_pointer_reveal_is_delayed() {
    let mut shell = Delayed::new(ScreenMode::FullScreen);
    let start = shell.edge(RevealEdge::Start);
    shell.frame(vec![moved(start)]);
    assert!(shell.after(0.1).slots.is_empty());
    command(&shell.windows, ChromeToggle::Reveal(Some(RevealEdge::End)));
    assert_eq!(shell.frame(vec![moved(HERE)]).slots, ["panels"], "the explicit command skips the delay");
    assert_eq!(state(&shell.windows).2, Some(RevealEdge::End));
    let shown = shell.tab().slots;
    assert!(
        shown.len() == 3 && ["tools", "panels", "options"].iter().all(|slot| shown.contains(slot)),
        "Tab immediately reveals all eligible slots: {shown:?}"
    );
    shell.frame(vec![moved(start)]);
    assert!(shell.tab().slots.is_empty(), "the next Tab immediately hides them");
    assert!(shell.after(0.6).slots.is_empty(), "the earlier dwell was cleared by the explicit commands");
    assert_eq!(shell.after(0.1).slots, ["tools"], "the fresh dwell can still reveal the rail");
}

#[trial]
fn tab_hides_and_shows_the_chrome_and_a_screen_mode_change_clears_it() {
    let mut windows = window();
    let mut mode = ScreenMode::Standard;
    assert_eq!(settle(&mut windows, &mut mode), (1, false), "the rail shows; the options bar stays hidden by its flag");
    assert_eq!(tab(&mut windows, &mut mode).0, 0, "Tab hides the chrome");
    assert_eq!(tab(&mut windows, &mut mode).0, 1, "Tab shows it again, and the slot hidden by its flag stays hidden");

    mode = ScreenMode::FullScreen;
    assert_eq!(settle(&mut windows, &mut mode), (0, false), "full screen shows the body only");
    assert_eq!(
        tab(&mut windows, &mut mode),
        (2, true),
        "Tab in body-only mode reveals every slot that reveals, the options bar its flag hides in normal mode included"
    );
    assert_eq!(mode, ScreenMode::FullScreen, "the reveal leaves the screen mode as it is");
    assert_eq!(tab(&mut windows, &mut mode), (0, false), "Tab ends the reveal");

    tab(&mut windows, &mut mode);
    mode = ScreenMode::Standard;
    assert_eq!(settle(&mut windows, &mut mode), (1, false), "a screen-mode change ends a reveal");

    assert_eq!(tab(&mut windows, &mut mode).0, 0, "Tab hides the chrome");
    mode = ScreenMode::FullScreenWithMenuBar;
    assert_eq!(settle(&mut windows, &mut mode).0, 1, "a screen-mode change clears the user's hiding");
}

#[trial]
fn a_command_reveal_stays_until_the_pointer_moves() {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreen;
    shown(&mut windows, &mut mode, vec![moved(HERE)]);
    assert!(settled(&mut windows, &mut mode).slots.is_empty(), "full screen shows the body only");

    reveal_start(&windows);
    assert_eq!(settled(&mut windows, &mut mode).slots, ["tools"], "the command shows the start rail with the pointer far from its strip");
    assert_eq!(settled(&mut windows, &mut mode).slots, ["tools"], "the pin holds while the pointer rests");
    shown(&mut windows, &mut mode, vec![moved(THERE)]);
    assert!(settled(&mut windows, &mut mode).slots.is_empty(), "a move of the pointer ends the pin");

    reveal_start(&windows);
    settled(&mut windows, &mut mode);
    // The pin is where the last move left the pointer: THERE.
    shown(&mut windows, &mut mode, vec![press(THERE)]);
    shown(&mut windows, &mut mode, vec![moved(HERE)]);
    assert_eq!(settled_slots(&mut windows, &mut mode, 1), ["tools"], "a held button freezes the pin");
    shown(&mut windows, &mut mode, vec![release(HERE)]);
    assert!(settled(&mut windows, &mut mode).slots.is_empty(), "the pin ends once the button is up and the pointer has moved");

    reveal_start(&windows);
    assert_eq!(settled(&mut windows, &mut mode).slots, ["tools"]);
    command(&windows, ChromeToggle::Reveal(None));
    assert!(settled(&mut windows, &mut mode).slots.is_empty(), "Reveal(None) ends the pin");

    reveal_start(&windows);
    settled(&mut windows, &mut mode);
    assert_eq!(tabbed(&mut windows, &mut mode).slots.len(), 2, "Tab reveals every slot that reveals");
    assert!(tabbed(&mut windows, &mut mode).slots.is_empty(), "the second Tab ends the reveal and the pin with it");

    reveal_start(&windows);
    settled(&mut windows, &mut mode);
    mode = ScreenMode::Standard;
    assert_eq!(settled(&mut windows, &mut mode).slots, ["tools"], "normal mode shows the rail");
    mode = ScreenMode::FullScreen;
    assert!(settled(&mut windows, &mut mode).slots.is_empty(), "a screen-mode change ended the pin");

    mode = ScreenMode::Standard;
    settled(&mut windows, &mut mode);
    command(&windows, ChromeToggle::PanelsKeepTools);
    settled(&mut windows, &mut mode);
    reveal_start(&windows);
    settled(&mut windows, &mut mode);
    assert_eq!(state(&windows).2, Some(RevealEdge::Start), "hidden panels take the pin as well");
    shown(&mut windows, &mut mode, vec![moved(THERE)]);
    settled(&mut windows, &mut mode);
    assert_eq!(state(&windows).2, None, "a move ends it there too");
}

/// The slots after `passes` more passes.
fn settled_slots(windows: &mut Frames, mode: &mut ScreenMode, passes: usize) -> Vec<&'static str> {
    (0..passes).map(|_| pass(windows, mode, vec![])).last().expect("a pass").slots
}

#[trial]
fn chrome_state_reads_the_hiding_the_shell_left_and_show_panels_ends_it() {
    let mut windows = window();
    let mut mode = ScreenMode::Standard;
    assert_eq!(chrome_state(&windows.ctx, ViewportId::ROOT), ChromeState::default(), "no shell has run");
    let seen = settled(&mut windows, &mut mode);
    assert_eq!(state(&windows), (false, false, None));
    assert!(!seen.panels_hidden);

    let seen = tabbed(&mut windows, &mut mode);
    assert_eq!(state(&windows), (false, false, None), "Tab hid the chrome in standard mode: the window's own hiding, not the body-only one");
    assert!(!seen.panels_hidden && !seen.revealed);
    tabbed(&mut windows, &mut mode);
    assert_eq!(state(&windows), (false, false, None), "Tab showed it");

    command(&windows, ChromeToggle::PanelsKeepTools);
    let seen = settled(&mut windows, &mut mode);
    assert_eq!(state(&windows), (false, true, None), "Shift+Tab hid the panels");
    assert!(seen.panels_hidden, "the pass's output says the same");
    command(&windows, ChromeToggle::ShowPanels);
    let seen = settled(&mut windows, &mut mode);
    assert_eq!(state(&windows), (false, false, None), "ShowPanels ended it");
    assert!(!seen.panels_hidden);
    command(&windows, ChromeToggle::ShowPanels);
    settled(&mut windows, &mut mode);
    assert_eq!(state(&windows), (false, false, None), "ShowPanels with the panels shown does nothing");

    mode = ScreenMode::FullScreen;
    shown(&mut windows, &mut mode, vec![moved(HERE)]);
    settled(&mut windows, &mut mode);
    reveal_start(&windows);
    let seen = settled(&mut windows, &mut mode);
    assert_eq!(state(&windows), (false, false, Some(RevealEdge::Start)), "a command reveal names its edge");
    assert!(seen.revealed && seen.slots == ["tools"], "the pass's output shows the revealed rail");

    assert_eq!(
        chrome_state(&windows.ctx, ViewportId::from_hash_of("other window")),
        ChromeState::default(),
        "a viewport with no shell reads the default"
    );
}

/// What one pass of a full document window's shell showed: the slots it laid out, whether the shell put the
/// window into its body-only hiding, and whether the body saw the chrome hiding.
struct WindowSeen {
    slots: Vec<&'static str>,
    hidden: bool,
    bars: bool,
    body_sees_bars: bool,
}

/// One frame of a document window's shell: a title bar under the host's menu-bar flag, an options bar, a status
/// bar and a tool rail, with a document canvas in the body and nothing focused, so Tab reaches the shell.
fn window_pass(windows: &mut Frames, mode: &mut ScreenMode, events: Vec<Event>) -> WindowSeen {
    let ctx = windows.ctx.clone();
    let mut seen = WindowSeen { slots: Vec::new(), hidden: false, bars: false, body_sees_bars: false };
    windows.frame(events, |ui| {
        let mut body_sees_bars = false;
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
            .body(|ui, cx, _| {
                body_sees_bars = cx.shell().is_some_and(|shell| shell.chrome_hidden());
                let canvas = ui.scope_id().with("document");
                ui.interact(ui.max_rect(), canvas, Sense::click());
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
            })
            .show(ui, &mut ());
        let state = chrome_state(&ctx, ViewportId::ROOT);
        seen = WindowSeen {
            slots: out.regions.slots.iter().map(|(key, _)| *key).collect(),
            hidden: state.hidden,
            bars: state.chrome_hidden,
            body_sees_bars,
        };
    });
    seen
}

fn window_settled(windows: &mut Frames, mode: &mut ScreenMode) -> WindowSeen {
    (0..3).map(|_| window_pass(windows, mode, vec![])).last().expect("three passes")
}

fn window_tabbed(windows: &mut Frames, mode: &mut ScreenMode) -> WindowSeen {
    let key = |pressed| Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    window_pass(windows, mode, vec![key(true)]);
    window_pass(windows, mode, vec![key(false)]);
    window_settled(windows, mode)
}

#[trial]
fn tab_in_standard_hides_the_options_bar_and_rail_and_keeps_the_title_and_status() {
    let mut windows = window();
    let mut mode = ScreenMode::Standard;
    let settled = window_settled(&mut windows, &mut mode);
    assert_eq!(settled.slots, ["title", "options", "status", "tools"], "the document window shows its bars and its rail");
    assert!(!settled.bars && !settled.body_sees_bars, "nothing is hidden");
    let seen = window_tabbed(&mut windows, &mut mode);
    assert_eq!(seen.slots, ["title", "status"], "Tab hides the options bar and the rail and keeps the title bar and the status bar");
    assert!(!seen.hidden, "the window does not become body-only: its own chrome stays");
    assert!(seen.bars && seen.body_sees_bars, "the pass and its body read the chrome hiding, so a body with panels hides them too");
    let seen = window_tabbed(&mut windows, &mut mode);
    assert_eq!(seen.slots, ["title", "options", "status", "tools"], "Tab again shows what it hid");
    assert!(!seen.hidden && !seen.bars && !seen.body_sees_bars, "and the window is a normal window again");
    window_tabbed(&mut windows, &mut mode);
    command(&windows, ChromeToggle::Reveal(Some(RevealEdge::Top)));
    assert_eq!(
        window_settled(&mut windows, &mut mode).slots,
        ["title", "options", "status"],
        "an edge reveal shows the hidden bar over the body, as it does today"
    );
    command(&windows, ChromeToggle::Reveal(None));
    window_settled(&mut windows, &mut mode);
    command(&windows, ChromeToggle::PanelsKeepTools);
    let seen = window_settled(&mut windows, &mut mode);
    assert_eq!(seen.slots, ["title", "status"], "Shift+Tab refuses while the bars are hidden, as it does while the window is body-only");
    assert!(seen.bars && !seen.hidden, "and stays in the chrome hiding, not the window's own one");
    command(&windows, ChromeToggle::ShowPanels);
    let seen = window_settled(&mut windows, &mut mode);
    assert_eq!(seen.slots, ["title", "options", "status", "tools"], "ShowPanels ends the chrome hiding too");
    assert!(!seen.bars && !seen.hidden, "and no hiding is left");
}

#[trial]
fn tab_in_full_screen_with_menu_bar_hides_every_slot_as_before() {
    let mut windows = window();
    let mut mode = ScreenMode::FullScreenWithMenuBar;
    assert_eq!(window_settled(&mut windows, &mut mode).slots, ["title", "options", "status", "tools"], "the mode keeps the bars and the rail");
    let seen = window_tabbed(&mut windows, &mut mode);
    assert!(seen.slots.is_empty(), "Tab there hides every slot, the title bar included, as it does today");
    assert!(seen.hidden, "the window behaves as body-only");
    let seen = window_tabbed(&mut windows, &mut mode);
    assert_eq!(seen.slots, ["title", "options", "status", "tools"], "Tab again shows them");
}

/// The body's width after a pass of a standard-mode shell with a revealing rail, with edge reveal on or off.
fn body_width(windows: &mut Frames, mode: &mut ScreenMode, edge_reveal: bool, events: Vec<Event>) -> f32 {
    let mut width = 0.0;
    windows.frame(events, |ui| {
        AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut *mode))
            .edge_reveal(edge_reveal)
            .start(
                Slot::new("tools").reveal(),
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Text::new("Tools").show(ui);
                },
            )
            .body(|ui, _, _| {
                width = ui.max_rect().width();
                let canvas = ui.scope_id().with("document");
                ui.interact(ui.max_rect(), canvas, Sense::click());
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
            })
            .show(ui, &mut ());
    });
    width
}

/// The body width once Tab has hidden the rail, with edge reveal on or off.
fn body_width_after_tab(edge_reveal: bool) -> f32 {
    let key = |pressed| Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let mut windows = window();
    let mut mode = ScreenMode::Standard;
    for _ in 0..3 {
        body_width(&mut windows, &mut mode, edge_reveal, vec![]);
    }
    body_width(&mut windows, &mut mode, edge_reveal, vec![key(true)]);
    body_width(&mut windows, &mut mode, edge_reveal, vec![key(false)]);
    let mut width = 0.0;
    for _ in 0..3 {
        width = body_width(&mut windows, &mut mode, edge_reveal, vec![]);
    }
    width
}

#[trial]
fn tab_in_standard_leaves_the_strips_free_only_when_edge_reveal_is_on() {
    let off = body_width_after_tab(false);
    let on = body_width_after_tab(true);
    assert!(on < off, "with edge reveal on the strips are left free ({on}); with it off the body keeps its width ({off})");
}
