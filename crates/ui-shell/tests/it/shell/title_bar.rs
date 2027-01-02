//! A title bar in an embedded shell is a picture of a window: it reports its captions and acts on no window. An action
//! title is a button that reports its activation. A double click on a control in the bar is the control's.

use craft_host::target::{Caps, Os, Runtime, ShellInfo};
use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Role, Show as _};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::env::WindowKey;
use craft_ui::shell::{AppShell, Caption, CaptionFamily, Captions, Frame, MacInset, Title, TitleBar};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::windows::NoWindows;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::windows::Windows;
use craft_window::policy::{Decision, Desktop, DesktopKind};
use egui::{Event, Pos2, Rect, Ui, ViewportCommand, ViewportId, ViewportInfo, vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The window commands a title bar sends for a click on its Maximize button, a drag of its free band and a double
/// click on the band, and the caption it reports. With `embedded` the bar is the title bar of an embedded shell.
fn sent(embedded: bool) -> (Vec<ViewportCommand>, Option<Caption>) {
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let (bar, clicked) = (Cell::new(Rect::NOTHING), Cell::new(None));
    let show_bar = |ui: &mut Ui| {
        let shown = TitleBar::new().show_titled(ui, Title::new("Landscape.psd"), |_, _| {}, |_, _| {});
        bar.set(shown.response.rect);
        clicked.set(clicked.get().or(shown.caption_clicked));
    };
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            if embedded {
                let _ = AppShell::embedded(WindowKey::new("preview")).title_bar(|_| None, |ui, _, _: &mut ()| show_bar(ui)).show(ui, &mut ());
            } else {
                show_bar(ui);
            }
        })
    };
    frame(vec![]);
    let settled = frame(vec![]);
    let tree = &settled.trees.iter().rev().find(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
    let maximize = tree
        .with_role(Role::BUTTON)
        .into_iter()
        .find(|key| tree.name_of(*key) == Some("Maximize"))
        .and_then(|key| tree.bounds_of(key))
        .expect("the bar shows its Maximize button")
        .center();
    // The title is no control: the band lies under it.
    let band = Pos2::new(bar.get().center().x, bar.get().center().y);
    let to = band + vec2(40.0, 0.0);
    let steps = [
        vec![moved(maximize)],
        vec![press(maximize)],
        vec![release(maximize)],
        vec![moved(band)],
        vec![press(band)],
        vec![moved(to)],
        vec![release(to)],
        vec![moved(band)],
        vec![press(band)],
        vec![release(band)],
        vec![press(band)],
        vec![release(band)],
    ];
    let mut commands = Vec::new();
    for events in steps {
        commands.extend(frame(events).commands.into_iter().map(|(_, command)| command).filter(|command| {
            matches!(
                command,
                ViewportCommand::StartDrag
                    | ViewportCommand::Maximized(_)
                    | ViewportCommand::Minimized(_)
                    | ViewportCommand::OuterPosition(_)
                    | ViewportCommand::BeginResize(_)
            )
        }));
    }
    (commands, clicked.get())
}

/// A title bar in an embedded shell (an app preview in a gallery card) reports a click on its Maximize button and
/// sends no window command for it, for a drag of its free band or for a double click on the band. The same bar in a
/// window acts on the window.
#[trial]
fn a_title_bar_in_an_embedded_shell_acts_on_no_window() {
    let (commands, clicked) = sent(true);
    assert_eq!(clicked, Some(Caption::Maximize), "the embedded bar reports the caption");
    assert!(commands.is_empty(), "the embedded bar sends nothing to the window: {commands:?}");
    let (commands, clicked) = sent(false);
    assert_eq!(clicked, Some(Caption::Maximize), "the window's bar reports the caption");
    assert!(!commands.is_empty(), "the window's bar acts on the window");
}

/// The window commands a title bar with a Home button in its leading content sends for each step list of `gestures`,
/// in order, given the Home button's centre and a free point of the band.
fn home_bar_sent(gestures: impl Fn(Pos2, Pos2) -> Vec<Vec<Vec<Event>>>) -> Vec<Vec<ViewportCommand>> {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let bar = Cell::new(Rect::NOTHING);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            let shown = TitleBar::new().show_titled(
                ui,
                Title::new("Landscape.psd"),
                |ui, _| {
                    Button::new("Home").show(ui);
                },
                |_, _| {},
            );
            bar.set(shown.response.rect);
        })
    };
    frame(vec![]);
    let settled = frame(vec![]);
    let tree = &settled.trees.iter().rev().find(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
    let home = tree
        .with_role(Role::BUTTON)
        .into_iter()
        .find(|key| tree.name_of(*key) == Some("Home"))
        .and_then(|key| tree.bounds_of(key))
        .expect("the bar shows its Home button")
        .center();
    // The title is no control: the band lies under it.
    let band = bar.get().center();
    gestures(home, band)
        .into_iter()
        .map(|steps| {
            steps
                .into_iter()
                .flat_map(|events| frame(events).commands)
                .map(|(_, command)| command)
                .filter(|command| matches!(command, ViewportCommand::StartDrag | ViewportCommand::Maximized(_) | ViewportCommand::OuterPosition(_)))
                .collect()
        })
        .collect()
}

/// A press on a control over the band is the control's: a press-drag that starts on the bar's Home button neither
/// moves the window nor drags, and a double click on it does not maximize the window. The band used to take the drag
/// under the button, as a drag-only root under a button in it does, so the drag moved the window and the double click
/// zoomed it. The free band still moves the window, and its double click still maximizes it.
#[trial]
fn a_press_on_a_control_over_the_band_never_moves_or_zooms_the_window() {
    let sent = home_bar_sent(|home, band| {
        let drag = |at: Pos2| vec![vec![moved(at)], vec![press(at)], vec![moved(at + vec2(40.0, 0.0))], vec![release(at + vec2(40.0, 0.0))], vec![]];
        let double = |at: Pos2| vec![vec![moved(at)], vec![press(at)], vec![release(at)], vec![press(at)], vec![release(at)], vec![]];
        vec![drag(home), double(home), drag(band), double(band)]
    });
    let [home_drag, home_double, band_drag, band_double] = &sent[..] else { panic!("four gestures ran: {sent:?}") };
    assert!(home_drag.is_empty(), "a drag from Home does not move the window: {home_drag:?}");
    assert!(home_double.is_empty(), "a double click on Home does not maximize the window: {home_double:?}");
    assert!(band_drag.contains(&ViewportCommand::StartDrag), "a drag of the free band moves the window: {band_drag:?}");
    assert!(band_double.contains(&ViewportCommand::Maximized(true)), "a double click on the free band maximizes the window: {band_double:?}");
}

/// On Linux the free band of a focused window hands the move to the window manager on the press itself, so the pressed
/// point stays under the pointer: handed over once the pointer had passed the click distance, a quick drag had left
/// the bar by the time the pass ran, and the window followed the pointer that far off. The second press of a double
/// click is no move, so the double click still maximizes; a window without the focus starts the move once dragged.
#[trial]
fn on_linux_a_focused_windows_band_starts_the_move_on_the_press() {
    let commands_of = |focused: bool, steps: Vec<Vec<Event>>| -> Vec<Vec<ViewportCommand>> {
        let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
        let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
        // Linux whatever the host: the hand-off on the press is Linux's.
        let linux = ShellInfo::default().os(Os::Linux).runtime(Runtime::Native).caps(Caps::native(Os::Linux));
        let windows = Windows::with(InstallSpec::new(linux, Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
        windows.root_info(ViewportInfo { focused: Some(focused), ..ViewportInfo::default() });
        let bar = Cell::new(Rect::NOTHING);
        let pass = |events: Vec<Event>| {
            windows.frame(events, vec![], |ui| {
                bar.set(TitleBar::new().show_titled(ui, Title::new("Landscape.psd"), |_, _| {}, |_, _| {}).response.rect);
            })
        };
        pass(vec![]);
        pass(vec![]);
        let band = bar.get().center();
        steps
            .into_iter()
            .map(|events| {
                let events = events
                    .into_iter()
                    .map(|event| match event {
                        Event::PointerMoved(pos) => Event::PointerMoved(band + pos.to_vec2()),
                        Event::PointerButton { pos, button, pressed, modifiers } => {
                            Event::PointerButton { pos: band + pos.to_vec2(), button, pressed, modifiers }
                        }
                        event => event,
                    })
                    .collect();
                pass(events)
                    .commands
                    .into_iter()
                    .map(|(_, command)| command)
                    .filter(|command| matches!(command, ViewportCommand::StartDrag | ViewportCommand::Maximized(_)))
                    .collect()
            })
            .collect()
    };
    let at = Pos2::ZERO;
    let away = at + vec2(40.0, 0.0);
    let drag = vec![vec![moved(at)], vec![press(at)], vec![moved(away)], vec![release(away)], vec![]];
    let focused = commands_of(true, drag.clone());
    assert_eq!(focused[1], vec![ViewportCommand::StartDrag], "the press alone hands the move over: {focused:?}");
    let unfocused = commands_of(false, drag);
    assert!(unfocused[1].is_empty(), "an unfocused window's press hands nothing over: {unfocused:?}");
    assert!(unfocused.concat().contains(&ViewportCommand::StartDrag), "its drag still moves the window: {unfocused:?}");
    let double = commands_of(true, vec![vec![moved(at)], vec![press(at)], vec![release(at)], vec![press(at)], vec![release(at)], vec![]]);
    assert!(!double[3].contains(&ViewportCommand::StartDrag), "the double click's second press is no move: {double:?}");
    assert!(double.concat().contains(&ViewportCommand::Maximized(true)), "a double click on the band still maximizes: {double:?}");
}

/// The OS may move the window (macOS `NSWindow.movable`) only where a press would go to the bar's free band: not over
/// the bar's Home button, over the free band yes. The bar runs in a measuring run before its drawn run, as in a
/// measured container, and the flag reads the same in the pass and after it. Read after the pass, it used to say the
/// window was movable everywhere: egui had counted the pass by then, so the flag the pass wrote looked stale.
#[trial]
fn the_window_is_movable_from_the_free_band_and_not_from_a_control_over_it() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::runtime::measure;
    use craft_ui::shell::title_bar::window_movable;
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let (bar, in_pass) = (Cell::new(Rect::NOTHING), Cell::new(None));
    let show = |ui: &mut Ui| {
        TitleBar::new()
            .show_titled(
                ui,
                Title::new("Landscape.psd"),
                |ui, _| {
                    Button::new("Home").show(ui);
                },
                |_, _| {},
            )
            .response
            .rect
    };
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            let ctx = ui.ctx().clone();
            let builder = egui::UiBuilder::new().sizing_pass().invisible();
            measure::run(&ctx, || ui.scope_builder(builder, show));
            bar.set(show(ui));
            in_pass.set(Some(window_movable(&ctx)));
        })
    };
    frame(vec![]);
    let settled = frame(vec![]);
    let tree = &settled.trees.iter().rev().find(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
    let home = tree
        .with_role(Role::BUTTON)
        .into_iter()
        .find(|key| tree.name_of(*key) == Some("Home"))
        .and_then(|key| tree.bounds_of(key))
        .expect("the bar shows its Home button")
        .center();
    // The title is no control: the band lies under it.
    let band = bar.get().center();
    for (at, movable, what) in [(home, false, "over Home"), (band, true, "over the free band"), (home, false, "over Home again")] {
        frame(vec![moved(at)]);
        frame(vec![]);
        assert_eq!(in_pass.get(), Some(movable), "{what}, read in the pass");
        assert_eq!(window_movable(&windows.ctx), movable, "{what}, read after the pass");
    }
}

/// The shell sends the window title once after a change and not again while the viewport reports it; an embedded shell
/// sends none.
#[trial]
fn the_window_title_is_sent_once_per_change() {
    let titles = |out: &craft_ui_test_kit::windows::Out| -> Vec<String> {
        out.commands
            .iter()
            .filter_map(|(viewport, command)| match command {
                ViewportCommand::Title(title) if *viewport == ViewportId::ROOT => Some(title.clone()),
                _ => None,
            })
            .collect()
    };
    let windows = Windows::new();
    let frame = |title: &str, embedded: bool| {
        let key = WindowKey::new("titled");
        windows.frame(vec![], vec![], |ui| {
            let shell = if embedded { AppShell::embedded(key.clone()) } else { AppShell::new(key.clone()) };
            let _ = shell.window_title(title).show(ui, &mut ());
        })
    };
    let reported = |title: &str| windows.root_info(ViewportInfo { title: Some(title.to_owned()), ..ViewportInfo::default() });

    assert_eq!(titles(&frame("A", false)), ["A"], "a new title is sent");
    reported("A");
    assert!(titles(&frame("A", false)).is_empty(), "a title the viewport reports is not sent again");
    assert_eq!(titles(&frame("B", false)), ["B"], "a changed title is sent");
    reported("B");
    assert!(titles(&frame("B", false)).is_empty(), "the changed title is sent once");

    let embedded = Windows::new();
    let out = embedded.frame(vec![], vec![], |ui| {
        let _ = AppShell::embedded(WindowKey::new("preview")).window_title("C").show(ui, &mut ());
    });
    assert!(titles(&out).is_empty(), "an embedded shell sends no title");
}

/// The leading content of a bar is a row as wide as the bar: a document tab strip beside the Home and Open buttons
/// takes the width they and the title leave, and its tabs show and are in the tree. The strip used to be laid out at
/// its minimum there, with no tab drawn or reachable.
#[trial]
fn a_document_tab_strip_in_the_bar_takes_the_free_width() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    use craft_ui::testing::Fixture;
    let mut fixture = Fixture::new(|ui| {
        let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
        let tabs = [DocumentTab::new(0_usize, "One.pdf"), DocumentTab::new(1, "Two.pdf"), DocumentTab::new(2, "Three.pdf")];
        let _ = TitleBar::new().frame(frame).show_titled(
            ui,
            Title::new("One.pdf"),
            |ui, _| {
                Button::new("Home").show(ui);
                let _ = DocumentTabs::new("Documents", &tabs).reorderable(true).selected(0).show(ui);
                Button::new("Open").show(ui);
            },
            |ui, _| {
                Button::new("Settings").show(ui);
            },
        );
    });
    fixture.room(vec2(1400.0, 300.0)).settle();
    let home = fixture.by_label("Home").expect("the Home button").rect;
    let open = fixture.by_label("Open").expect("the Open button").rect;
    let tabs: Vec<Rect> = fixture.by_role(Role::TAB).into_iter().map(|tab| tab.rect).collect();
    assert_eq!(tabs.len(), 3, "every tab is in the tree: {tabs:?}");
    for tab in &tabs {
        assert!(tab.width() > 0.0 && tab.left() >= home.right() && tab.right() <= open.left(), "a tab shows between Home and Open: {tab:?}");
    }
    let strip = fixture.by_role(Role::TAB_LIST).first().expect("the strip's node").rect;
    let settings = fixture.by_label("Settings").expect("the Settings button").rect;
    assert!(strip.width() > (settings.left() - home.right()) / 2.0, "the strip takes the free width: {strip:?} up to {settings:?}");
}

/// With tabs that overflow the strip, the trailing control stays in sight at the end of the strip's row, left of the
/// bar's own trailing controls (it runs under none of them).
#[trial]
fn a_trailing_control_of_overflowing_tabs_stays_clear_of_the_bars_controls() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    use craft_ui::testing::Fixture;
    let mut fixture = Fixture::new(|ui| {
        let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
        let tabs: Vec<_> = (0..9).map(|i| DocumentTab::new(i, format!("Statement {i} for the office records, scanned.pdf")).closable(true)).collect();
        let _ = TitleBar::new().frame(frame).show_titled(
            ui,
            Title::new("x"),
            |ui, _| {
                Button::new("Home").show(ui);
                let _ = DocumentTabs::new("Documents", &tabs)
                    .reorderable(true)
                    .selected(0)
                    .trailing(|ui| {
                        Button::new("Open").show(ui);
                    })
                    .show(ui);
            },
            |ui, _| {
                Button::new("Discord").show(ui);
            },
        );
    });
    fixture.room(vec2(1200.0, 300.0)).settle();
    let open = fixture.by_label("Open").expect("the Open button").rect;
    let discord = fixture.by_label("Discord").expect("the Discord button").rect;
    assert!(open.right() <= discord.left() + 0.5, "Open {open:?} runs under Discord {discord:?}");
}

/// What the action-title trial saw: the passes that reported an activation, and the bar's rect.
#[derive(Clone, Copy)]
struct TitleSeen {
    activations: usize,
    bar: Rect,
}

impl Default for TitleSeen {
    fn default() -> Self {
        Self { activations: 0, bar: Rect::NOTHING }
    }
}

/// A settled title bar whose title `title` is an action; what each pass reported.
fn titled(title: &'static str) -> (Fixture, Rc<Cell<TitleSeen>>) {
    let seen = Rc::new(Cell::new(TitleSeen::default()));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        // The title shows whatever frame the trial's host decides.
        let shown = TitleBar::new().title_when_native().show_titled(ui, Title::new(title).action("Rename the document"), |_, _| {}, |_, _| {});
        let mut now = out.get();
        now.bar = shown.response.rect;
        now.activations += usize::from(shown.title_activated);
        out.set(now);
    });
    fixture.room(vec2(600.0, 200.0)).settle();
    (fixture, seen)
}

const LONG: &str = "A very long document title that cannot fit in the free gap of a title bar six hundred points wide, \
                    so the bar cuts it with an ellipsis and keeps the whole of it for the tooltip and the name.psd";

/// An action title is a focusable button named by the shown title. A click and Enter (on the title Tab focused) each
/// report it in the pass they land in and no later pass. The button sits on the window's centre line, and a title too long for the gap is cut to
/// fit inside the bar.
#[trial]
fn an_action_title_is_a_button_and_reports_its_activation() {
    let (mut fixture, seen) = titled("Landscape.psd");
    let title = fixture.by_label("Landscape.psd").expect("the title is a named control");
    assert_eq!(fixture.tree().role_of(title.node), Some(Role::BUTTON), "the title is a button");
    let bar = seen.get().bar;
    assert!((title.rect.center().x - bar.center().x).abs() <= 1.0, "the title {:?} sits on the centre line of {bar:?}", title.rect);
    assert_eq!(seen.get().activations, 0, "nothing is activated before input");

    fixture.click(&title).idle(3);
    assert_eq!(seen.get().activations, 1, "a click reports the title once, in its pass only");
    // A button takes no focus from a click (it senses no `TAKE_FOCUS`); Tab reaches the title, and Enter then reports it.
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE).idle(3);
    assert!(fixture.focused_stop().is_some(), "Tab focuses the title");
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).idle(3);
    assert_eq!(seen.get().activations, 2, "Enter on the focused title reports it once");

    let (fixture, seen) = titled(LONG);
    let title = fixture.by_label(LONG).expect("the long title is named in full");
    let bar = seen.get().bar;
    assert!(
        bar.contains_rect(title.rect) && title.rect.width() < bar.width(),
        "the long title {:?} is cut to fit inside the bar {bar:?}",
        title.rect
    );
}

/// The window commands that double clicks at each of a macOS title bar's controls send, with each control's name: one on
/// the control, one that begins at the control's edge and ends on the band right beside it, and one right beside it. The
/// controls are an enabled and a disabled button in the bar's leading content, then the same in its trailing content;
/// last, the free band.
fn mac_double_clicks_send() -> Vec<(&'static str, [Vec<ViewportCommand>; 3])> {
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let decision = Decision { frame: Frame::Inset(MacInset::default()), overridden: None, desktop };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(NoWindows)).frame(decision));
    let names = ["Lead", "Lead off", "Trail", "Trail off", "the band"];
    let rects = [(); 5].map(|()| Cell::new(Rect::NOTHING));
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            let shown = TitleBar::new().show_titled(
                ui,
                Title::new("Landscape.psd"),
                |ui, _| {
                    rects[0].set(Button::new(names[0]).show(ui).rect);
                    rects[1].set(Button::new(names[1]).enabled(false).show(ui).rect);
                },
                |ui, _| {
                    rects[2].set(Button::new(names[2]).show(ui).rect);
                    rects[3].set(Button::new(names[3]).enabled(false).show(ui).rect);
                },
            );
            // The title is no control: the band lies under it.
            rects[4].set(Rect::from_center_size(shown.response.rect.center(), vec2(1.0, 1.0)));
        })
    };
    frame(vec![]);
    frame(vec![]);
    let double = |first: Pos2, second: Pos2| {
        let mut commands = Vec::new();
        for events in click_then_press(first, second) {
            commands.extend(
                frame(events)
                    .commands
                    .into_iter()
                    .map(|(_, command)| command)
                    .filter(|command| matches!(command, ViewportCommand::Maximized(_) | ViewportCommand::Minimized(_))),
            );
        }
        // Enough passes that the first click of the next double click is no third click of this one.
        for _ in 0..30 {
            frame(vec![]);
        }
        commands
    };
    let middle = rects[4].get().center().x;
    names
        .into_iter()
        .zip(&rects)
        .map(|(name, rect)| {
            // The band lies beside a control on the side toward the middle of the bar.
            let rect = rect.get();
            let (edge, out) = if rect.center().x < middle { (rect.right_center(), vec2(1.0, 0.0)) } else { (rect.left_center(), vec2(-1.0, 0.0)) };
            let (inside, beside) = (edge - out, edge + out);
            (name, [double(rect.center(), rect.center()), double(inside, beside), double(beside, beside)])
        })
        .collect()
}

/// A double click on a control in a macOS title bar, enabled or disabled, at its start or its end, is the control's:
/// the window does not zoom. Nor does it where the first click is on the control and the second on the band right beside
/// it. A double click on the free band still zooms it, also right beside a control.
#[trial]
fn a_double_click_on_a_title_bar_control_leaves_the_window_alone() {
    let mut sent = mac_double_clicks_send();
    let (_, band) = sent.pop().expect("the band was double-clicked last");
    for (name, [on, across, beside]) in &sent {
        assert!(on.is_empty(), "a double click on {name} sends nothing to the window: {on:?}");
        assert!(across.is_empty(), "a click on {name} and one beside it send nothing to the window: {across:?}");
        assert!(matches!(beside.as_slice(), [ViewportCommand::Maximized(_)]), "a double click beside {name} zooms: {beside:?}");
    }
    assert!(matches!(band[0].as_slice(), [ViewportCommand::Maximized(true)]), "a double click on the band zooms: {band:?}");
}

/// What the user double-clicks or clicks to maximize or restore a macOS window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ZoomBy {
    /// The free band of the title bar.
    Band,
    /// The free band of a bar given the state it shows ([`TitleBar::maximized`]).
    BandGiven(bool),
    /// The room past the tabs of a document tab strip in the bar.
    TabRoom,
    /// The strip an open modal leaves over the bar.
    ModalStrip,
    /// The Maximize button of a bar that draws its own buttons.
    MaximizeButton,
}

/// The maximize commands one double click on `by` (one click on the button) sends to a macOS window that egui reports
/// maximized or not as `reported`, while the platform tells `now`.
fn mac_zoom_sends(by: ZoomBy, reported: bool, now: Option<bool>) -> Vec<bool> {
    use craft_ui::dialog::Alert;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    use craft_ui::testing::windows::FakeSystem;
    let frame = match by {
        ZoomBy::MaximizeButton => Frame::Integrated(Captions {
            family: CaptionFamily::Windows,
            layout: craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] },
        }),
        _ => Frame::Inset(MacInset::default()),
    };
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let system = Arc::new(FakeSystem::new());
    if let Some(now) = now {
        system.set_window_maximized("Landscape.psd", now);
    }
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), system).frame(Decision { frame, overridden: None, desktop }));
    windows.root_info(ViewportInfo { title: Some("Landscape.psd".to_owned()), maximized: Some(reported), ..ViewportInfo::default() });
    let (bar, strip) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let tabs = [DocumentTab::new(0_usize, "Landscape.psd")];
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            let title_bar = match by {
                ZoomBy::BandGiven(maximized) => TitleBar::new().maximized(maximized),
                _ => TitleBar::new(),
            };
            let shown = title_bar.show_fitted(
                ui,
                |ui, _| {
                    if by == ZoomBy::TabRoom {
                        strip.set(DocumentTabs::new("Documents", &tabs).selected(0).show(ui).response.rect);
                    }
                },
                |_, _| {},
            );
            bar.set(shown.response.rect);
            if by == ZoomBy::ModalStrip {
                Alert::new("Notice", "Message").show(ui);
            }
        })
    };
    // Enough passes for the modal to open and lift its strip.
    for _ in 0..5 {
        frame(vec![]);
    }
    let settled = frame(vec![]);
    let tree = &settled.trees.iter().rev().find(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
    let at = match by {
        ZoomBy::TabRoom => {
            let tab = tree.with_role(Role::TAB).into_iter().find_map(|key| tree.bounds_of(key)).expect("the strip shows its tab");
            Pos2::new((tab.right() + strip.get().right()) / 2.0, tab.center().y)
        }
        ZoomBy::MaximizeButton => tree
            .with_role(Role::BUTTON)
            .into_iter()
            .find(|key| tree.name_of(*key) == Some(if reported { "Restore" } else { "Maximize" }))
            .and_then(|key| tree.bounds_of(key))
            .expect("the bar shows its Maximize button")
            .center(),
        ZoomBy::Band | ZoomBy::BandGiven(_) | ZoomBy::ModalStrip => bar.get().center(),
    };
    let clicks = if by == ZoomBy::MaximizeButton { 1 } else { 2 };
    let steps = std::iter::once(vec![moved(at)]).chain((0..clicks).flat_map(|_| [vec![press(at)], vec![release(at)]]));
    steps
        .flat_map(|events| frame(events).commands)
        .filter_map(|(_, command)| match command {
            ViewportCommand::Maximized(on) => Some(on),
            _ => None,
        })
        .collect()
}

/// egui on macOS keeps the maximized state a window was created with or the app last set, so a window the user zoomed or
/// resized since does not have the state egui reports. One double click on the bar, on a tab strip's room or on the
/// strip over a modal, or one click on the Maximize button, still changes the state the window has: the first double
/// click after a resize used to restore a window that was not zoomed, which did nothing.
#[trial]
fn one_double_click_changes_the_state_a_mac_window_has_now() {
    for by in [ZoomBy::Band, ZoomBy::TabRoom, ZoomBy::ModalStrip, ZoomBy::MaximizeButton] {
        assert_eq!(mac_zoom_sends(by, true, Some(false)), [true], "{by:?}: resized since it was zoomed, the window zooms");
        assert_eq!(mac_zoom_sends(by, false, Some(true)), [false], "{by:?}: zoomed by the user, the window is restored");
    }
    assert_eq!(mac_zoom_sends(ZoomBy::Band, true, None), [false], "the reported state decides where the platform does not tell");
    assert_eq!(mac_zoom_sends(ZoomBy::BandGiven(true), false, Some(false)), [false], "the state given to the bar stands in for the window's");
}

/// The first control of a macOS title bar starts after the traffic lights at a small and at a large interface zoom, and
/// beside them: the lights keep their size on screen while the bar's own points change theirs.
#[trial]
fn the_first_control_starts_beside_the_traffic_lights_at_every_zoom() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::runtime::env::{RootEnv, Scale};
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let decision = Decision { frame: Frame::Inset(MacInset::default()), overridden: None, desktop };
    let lights = MacInset::default().leading;
    for zoom in [0.75, 1.0, 2.0] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(NoWindows)).frame(decision.clone()));
        windows.root_env(RootEnv::default().scale(Scale::new(zoom)));
        let first = Cell::new(Rect::NOTHING);
        for _ in 0..3 {
            windows.frame(vec![], vec![], |ui| {
                let _ = TitleBar::new().show(ui, |ui, _| first.set(Button::new("Home").show(ui).rect));
            });
        }
        let left = first.get().left() * zoom;
        assert!(left >= lights - 0.5, "zoom {zoom}: Home starts at {left} on screen, under the lights, which end at {lights}");
        assert!(left <= lights + 16.0 * zoom, "zoom {zoom}: Home starts at {left} on screen, away from the lights, which end at {lights}");
    }
}

/// What the mirrored-title trial saw, by label: the buttons' and the tabs' rects in the settled pass.
fn lights_right_bar(follows: bool, lights_right: bool) -> impl Fn(&str) -> Rect {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Show as _, ShowContainer as _};
    use craft_ui::shell::MacInset;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    let frame = Frame::Inset(MacInset::default().with_lights_right(lights_right));
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let tabs = [DocumentTab::new(0_usize, "first.pdf"), DocumentTab::new(1, "last.pdf")];
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            let _ = AppShell::new(WindowKey::main())
                .title_follows_lights(follows)
                .title_bar(
                    |_| None,
                    |ui, _, _: &mut ()| {
                        let _ = TitleBar::new()
                            .trailing(|ui, _| {
                                Button::new("Discord").show(ui);
                                Button::new("Preferences").show(ui);
                            })
                            .show(ui, |ui, _| {
                                Button::new("Home").show(ui);
                                let _ = DocumentTabs::new("Documents", &tabs)
                                    .selected(0)
                                    .trailing(|ui| {
                                        Button::new("Open").show(ui);
                                    })
                                    .show(ui);
                            });
                    },
                )
                .body(|_, _, _| {})
                .show(ui, &mut ());
        })
    };
    for _ in 0..3 {
        frame();
    }
    let settled = frame();
    let tree = settled.trees.into_iter().rev().find(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
    move |label: &str| {
        tree.with_role(Role::BUTTON)
            .into_iter()
            .chain(tree.with_role(Role::TAB))
            .find(|key| tree.name_of(*key) == Some(label))
            .and_then(|key| tree.bounds_of(key))
            .unwrap_or_else(|| panic!("{label} is in the tree"))
    }
}

/// macOS with a right-to-left system language lays the traffic lights out from the right end. A shell whose title
/// follows the lights mirrors the bar's flow: the lights' room is at the right, Home sits beside it, the tabs read from
/// the right, then Open; the trailing controls are at the far left, in mirrored order. Labels keep reading left to
/// right (production 4448ee940).
#[trial]
fn a_title_that_follows_the_lights_mirrors_when_they_are_at_the_right() {
    let (width, lights) = (800.0, craft_ui::shell::MacInset::default().leading);
    let rect = lights_right_bar(true, true);
    let home = rect("Home");
    for label in ["Home", "first.pdf", "last.pdf", "Open", "Discord", "Preferences"] {
        assert!(rect(label).right() <= width - lights + 0.5, "{label} {:?} clears the lights at the right", rect(label));
    }
    assert!(home.right() >= width - lights - 16.0, "Home {home:?} sits beside the lights");
    assert!(rect("first.pdf").right() <= home.left() + 0.5, "the first tab follows Home");
    assert!(rect("last.pdf").right() <= rect("first.pdf").left() + 0.5, "the tabs read from the right");
    assert!(rect("Open").right() <= rect("last.pdf").left() + 0.5, "Open follows the tabs");
    let (discord, preferences) = (rect("Discord"), rect("Preferences"));
    assert!(preferences.left() < 20.0, "Preferences {preferences:?} at the far end");
    assert!(preferences.right() <= discord.left() + 0.5, "Preferences, then Discord, mirroring their order");
    assert!(discord.right() < rect("Open").left(), "Discord stays clear of Open");
}

/// Without the opt-in the bar keeps its order and only the lights' room moves to the right end, so nothing sits under
/// them; with the lights at the left the bar is as it always was.
#[trial]
fn the_lights_room_follows_the_lights_without_mirroring_the_bar() {
    let (width, lights) = (800.0, craft_ui::shell::MacInset::default().leading);
    let rect = lights_right_bar(false, true);
    assert!(rect("Home").left() < 20.0, "Home {:?} keeps the start", rect("Home"));
    assert!(rect("first.pdf").left() >= rect("Home").right() - 0.5, "the tabs read from the left");
    let preferences = rect("Preferences");
    assert!(preferences.right() <= width - lights + 0.5, "Preferences {preferences:?} clears the lights at the right");
    let rect = lights_right_bar(true, false);
    assert!(rect("Home").left() >= lights - 0.5, "Home {:?} after the lights at the left", rect("Home"));
    assert!(rect("Preferences").right() >= width - 20.0, "Preferences {:?} at the right end", rect("Preferences"));
}

/// A Windows title bar with a brand button, a menu bar of an image editor's menus and the document title.
fn whole_bar(ui: &mut Ui) {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    use craft_ui::menu::MenuItem;
    use craft_ui::menu::bar::{MenuBar, MenuTitle};
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let _ = TitleBar::new().frame(frame).show_titled(
        ui,
        Title::new("Untitled-1.psd"),
        |ui, _| {
            Button::new("Brand").show(ui);
            let names = ["&File", "&Edit", "&Image", "&Layer", "&Type", "&Select", "Fil&ter", "&3D", "&View", "&Plugins", "&Window", "&Help"];
            let titles = names
                .into_iter()
                .map(|name| {
                    MenuTitle::new(name, |ui| {
                        MenuItem::new("Row").show(ui);
                    })
                })
                .collect();
            MenuBar::new("Main menu", titles).show(ui);
        },
        |_, _| {},
    );
}

/// The cursor over the File title and over the band of the whole bar in a window, with the band's cursor `look`.
fn cursors_over_the_bar(look: craft_ui::contract::MoveBandCursor) -> (Option<craft_behavior::Cursor>, Option<craft_behavior::Cursor>) {
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.values.set(look);
    windows.root_env(root);
    let show = whole_bar;
    windows.frame(vec![], vec![], show);
    let settled = windows.frame(vec![], vec![], show);
    let tree = &settled.trees.iter().rev().find(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
    let title = |name: &str| {
        tree.with_role(Role::MENU_ITEM).into_iter().find(|key| tree.name_of(*key) == Some(name)).and_then(|key| tree.bounds_of(key)).expect("a title")
    };
    let (file, help) = (title("File"), title("Help"));
    let over = |at: Pos2| {
        windows.frame(vec![moved(at)], vec![], show);
        windows.frame(vec![], vec![], show);
        craft_ui::runtime::cursor::current(&windows.ctx)
    };
    (over(file.center()), over(Pos2::new(help.right() + 40.0, help.center().y)))
}

/// A title bar's move band shows the open hand by default over its free band, not over the menu titles on it, which
/// take the press (they sense clicks only); under `MoveBandCursor::Arrow` the band shows the arrow too, as an OS title
/// bar does.
#[trial]
fn a_move_band_shows_the_arrow_when_the_app_asks() {
    use craft_behavior::{Cursor, CursorIcon};
    use craft_ui::contract::MoveBandCursor;
    let grab = Some(Cursor::System(CursorIcon::Grab));
    assert_eq!(cursors_over_the_bar(MoveBandCursor::Hand), (None, grab), "the hand over the free band and not the titles on it");
    assert_eq!(cursors_over_the_bar(MoveBandCursor::Arrow), (None, None), "the arrow over the band and the titles on it");
}

/// A whole title bar in the shell's versioned title slot, which replays it as a memoized view (1600 × 1000 px at
/// 125 %), fills the slot as the bar shown directly does: the captions end at the slot's end edge and the document
/// title is drawn whole after the last menu.
#[trial]
fn a_memoized_title_bar_fills_the_title_slot() {
    use craft_host::target::Os;
    let slot = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&slot);
    let mut fixture = Fixture::new(move |ui| {
        let shown = AppShell::new(WindowKey::main()).title_bar(|_| Some(0), |ui, _, _: &mut ()| whole_bar(ui)).body(|_, _, _| {}).show(ui, &mut ());
        if let Some(rect) = shown.regions.slots.iter().find(|(key, _)| *key == "title").map(|(_, rect)| *rect) {
            seen.set(rect);
        }
    });
    fixture.os(Os::Windows);
    fixture.pixels_per_point(1.25).room(vec2(1280.0, 800.0)).settle();
    let slot = slot.get();
    let close = fixture.by_label("Close").expect("the Close caption").rect;
    assert!((close.right() - slot.right()).abs() <= 1.0, "the Close caption {close:?} ends at the slot's end {slot:?}");
    let help = fixture.by_label("Help").expect("Help is a title of the menu bar").rect;
    let (title, elided) =
        fixture.texts().iter().find(|run| run.text == "Untitled-1.psd").map(|run| (run.rect, run.elided)).expect("the document title is painted");
    assert!(title.left() > help.right() && title.right() < close.left(), "the title {title:?} lies between Help {help:?} and the captions");
    assert!(!elided, "the document title is whole");
}

/// What a bar with Windows captions `width` wide shows in `direction`, with its trailing content fitted after the
/// leading content or, without `fitted`, in the end region, by label: the leading button, the trailing buttons ranked 1
/// and 2 when they are there, the unranked trailing button and the Minimize caption.
fn fitted(width: f32, direction: craft_i18n::Direction, fitted: bool) -> impl Fn(&str) -> Option<Rect> {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{BodyCx, Show as _, ShowContainer as _};
    use craft_ui::layout_components::Row;
    let mut fixture = Fixture::new(move |ui| {
        let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
        let leading = |ui: &mut Ui, _: &mut BodyCx<'_>| {
            Button::new(MENUS).show(ui);
        };
        let trailing = |ui: &mut Ui, _: &mut BodyCx<'_>| {
            let _ = Row::new().fit_rank(1).show(ui, |ui, _| {
                Button::new("Community").show(ui);
            });
            let _ = Row::new().fit_rank(2).show(ui, |ui, _| {
                Button::new("Learn").show(ui);
            });
            Button::new("Share").show(ui);
        };
        let _ = if fitted {
            TitleBar::new().frame(frame).show_fitted(ui, leading, trailing)
        } else {
            TitleBar::new().frame(frame).trailing(trailing).show(ui, leading).output
        };
    });
    fixture.direction(direction).room(vec2(width, 80.0)).settle();
    move |label: &str| fixture.by_label(label).map(|node| node.rect)
}

/// A toolbar with its own edge spacing can reach the start of an empty title bar. Platform controls keep their room.
#[trial]
fn title_bar_edge_padding_applies_only_at_unoccupied_ends() {
    use craft_ui::contract::Pad;

    let shown = |frame: Frame, flush: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let bar = TitleBar::new().frame(frame.clone());
            let bar = if flush { bar.edge_pad(Pad::None) } else { bar };
            let _ = bar.show_fitted(
                ui,
                |ui, _| {
                    Button::new("Home").show(ui);
                },
                |_, _| {},
            );
        });
        fixture.room(vec2(800.0, 80.0)).settle();
        let home = fixture.by_label("Home").expect("the leading control").rect;
        (home, fixture.by_label("Close").map(|button| button.rect))
    };
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let (padded, close) = shown(frame.clone(), false);
    let (flush, kept) = shown(frame, true);
    assert!(flush.left() < padded.left() && flush.width() == padded.width());
    assert_eq!(kept, Some(close.expect("the window's Close button")));

    let lights = MacInset::default();
    let inset = lights.leading;
    let (home, _) = shown(Frame::Inset(lights), true);
    assert!(home.left() >= inset, "Home at {home:?} must clear the traffic lights at {inset}");
}

/// A fitted bar with a Home button and a menu bar at its start and two buttons at its end puts `space.gap.item`
/// between Home and the first menu title and between the two trailing buttons.
#[trial]
fn a_fitted_bar_keeps_its_controls_an_item_gap_apart() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{BodyCx, Show as _};
    use craft_ui::menu::MenuItem;
    use craft_ui::menu::bar::{MenuBar, MenuTitle};
    use craft_ui::runtime::env::Env;
    let item = Rc::new(Cell::new(0.0f32));
    let seen = Rc::clone(&item);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Env::of(ui).tokens.tokens().space.gap.item);
        let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
        let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
        let leading = |ui: &mut Ui, _: &mut BodyCx<'_>| {
            Button::new("Home").show(ui);
            let titles = ["&File", "&Edit"]
                .into_iter()
                .map(|name| {
                    MenuTitle::new(name, |ui| {
                        MenuItem::new("Row").show(ui);
                    })
                })
                .collect();
            MenuBar::new("Main menu", titles).show(ui);
        };
        let trailing = |ui: &mut Ui, _: &mut BodyCx<'_>| {
            Button::new("Community").show(ui);
            Button::new("Search").show(ui);
        };
        let _ = TitleBar::new().frame(frame).show_fitted(ui, leading, trailing);
    });
    // The app draws the window's frame, so the menu bar lives in the window on every OS. Without this a Mac host puts
    // it at the top of the screen and the File title never shows in the window.
    fixture.chrome(craft_host::target::WindowChrome::Integrated).room(vec2(1000.0, 80.0)).settle();
    let item = item.get();
    assert!(item > 0.0, "the theme has an item gap");
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
    let leading = rect("File").left() - rect("Home").right();
    assert!(leading >= item - 0.5, "Home and File stand {leading} apart, less than the item gap {item}");
    let trailing = rect("Search").left() - rect("Community").right();
    assert!(trailing >= item - 0.5, "Community and Search stand {trailing} apart, less than the item gap {item}");
}

/// The leading button of the fitted bar trial: menus wider than the trailing content.
const MENUS: &str = "File Edit Object Type Select Effect View Window Help";

/// A fitted bar's trailing content takes what the leading content leaves: as the bar narrows, its ranked members
/// leave whole, lowest rank first, while the leading content keeps its width; a ranked member that stays keeps its
/// whole width, even where the member before it took the room; and the rest of the trailing content stays at the end,
/// clear of the captions and no further from them than a wide unfitted bar puts it. Right to left places it the same,
/// mirrored.
#[trial]
fn a_fitted_bar_drops_its_trailing_members_by_rank_before_the_leading_content_narrows() {
    use craft_i18n::Direction;
    let wide = fitted(1400.0, Direction::Ltr, true);
    let (whole, learn) = (wide(MENUS).expect("the leading button"), wide("Learn").expect("Learn on a wide bar"));
    assert!(wide("Community").is_some(), "a wide bar shows every trailing member");
    let unfitted = fitted(1400.0, Direction::Ltr, false);
    let end_gap = unfitted("Minimize").expect("Minimize").left() - unfitted("Share").expect("Share").right();
    let mut dropped_alone = false;
    for width in (360..=900).step_by(30).map(|width| width as f32) {
        let rect = fitted(width, Direction::Ltr, true);
        let (leading, share, minimize) =
            (rect(MENUS).expect("the leading button"), rect("Share").expect("Share"), rect("Minimize").expect("Minimize"));
        let (low, high) = (rect("Community").is_some(), rect("Learn"));
        assert!(!(low && high.is_none()), "rank 2 left before rank 1 at {width}");
        dropped_alone |= !low && high.is_some();
        if let Some(high) = high {
            assert!(leading.width() >= whole.width() - 0.5, "the leading content narrowed to {leading:?} at {width} while a ranked member stayed");
            assert!(high.width() >= learn.width() - 0.5, "Learn narrowed to {high:?} at {width} instead of leaving");
        }
        let gap = minimize.left() - share.right();
        assert!((-0.5..=end_gap + 0.5).contains(&gap), "Share {share:?} stands {gap} before the captions at {width}, an unfitted bar {end_gap}");
        let mirrored = fitted(width, Direction::Rtl, true);
        assert_eq!(
            [mirrored("Community").is_some(), mirrored("Learn").is_some()],
            [low, high.is_some()],
            "right to left keeps the same members at {width}"
        );
        let (rtl_leading, rtl_share) = (mirrored(MENUS).expect("the leading button"), mirrored("Share").expect("Share"));
        assert!((rtl_share.left() - (width - share.right())).abs() <= 0.5, "Share {rtl_share:?} mirrors {share:?} at {width}");
        assert!((rtl_leading.right() - (width - leading.left())).abs() <= 0.5, "the leading content {rtl_leading:?} mirrors {leading:?} at {width}");
    }
    assert!(dropped_alone, "rank 1 never left alone");
}

/// The top of the open list of a select at each end of a bar that keeps its popups below, and the bar's bottom edge.
fn list_tops() -> (f32, f32, f32) {
    use craft_ui::contract::{Bind, Entry, Props as _, Show as _};
    use craft_ui::pickers::{Select, SelectLook};
    let bar = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&bar);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Editing"), Entry::new(1u8, "Color")];
        let pick = |ui: &mut Ui, name: &str| {
            let _ = Select::new(name.to_owned(), Bind::given(0u8), &entries).look(SelectLook::Caption).size(craft_theme::ControlSize::Sm).show(ui);
        };
        let shown = TitleBar::new().popups_below().title_when_native().show_titled(
            ui,
            Title::new("Landscape.psd"),
            |ui, _| pick(ui, "Leading"),
            |ui, _| pick(ui, "Trailing"),
        );
        seen.set(shown.response.rect);
    });
    fixture.room(vec2(600.0, 300.0)).settle();
    let mut top = |name: &str| {
        let select = fixture.by_label(name).expect("the select shows");
        fixture.click(&select).settle();
        let row = fixture.by_label("Color").expect("its list is open").rect;
        fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        row.top()
    };
    let (leading, trailing) = (top("Leading"), top("Trailing"));
    (leading, trailing, bar.get().bottom())
}

/// A bar that keeps its popups below opens its controls' lists under its bottom edge, from either end.
#[trial]
fn a_bar_that_keeps_its_popups_below_opens_them_under_its_bottom_edge() {
    let (leading, trailing, bottom) = list_tops();
    assert!(leading >= bottom && trailing >= bottom, "the lists open under the bar's bottom {bottom}: {leading}, {trailing}");
}

/// What a document tab strip with one tab did in a window: the window commands each gesture sent, the strip's events,
/// what the window's hit test answers at the strip's empty room and at its tab, and whether the OS may move the window
/// with the pointer over each.
struct StripRun {
    sent: Vec<Vec<ViewportCommand>>,
    events: Vec<craft_ui::tabs::DocumentTabsEvent<usize>>,
    room_hit: Option<craft_ui::runtime::windows::WindowHit>,
    tab_hit: Option<craft_ui::runtime::windows::WindowHit>,
    room_movable: bool,
    tab_movable: bool,
}

/// Where a run's strip stands.
#[derive(Clone, Copy)]
enum StripAt {
    /// Alone in the window.
    Alone,
    /// The leading content of the window's title bar, in a frame the app draws.
    Bar,
    /// The leading content of the title bar of an embedded shell.
    EmbeddedBar,
    /// A popover opened from the leading content of the window's title bar, in a frame the app draws.
    BarPopover,
    /// The leading content of the window's title bar, in a frame the OS draws.
    NativeBar,
    /// The leading content of the window's title bar, in a window whose hit test the platform answers (a sink
    /// installed).
    SinkBar,
    /// As `Bar`, with a disabled button that says why over the strip's empty room: it starts at the middle of the room.
    CoveredBar,
    /// As `CoveredBar`, with a disabled item of a toolbar in place of the button.
    ToolbarCoveredBar,
    /// As `CoveredBar`, with an enabled button that lies under the room in place of the one over it.
    ButtonUnderBar,
    /// As `CoveredBar`, with a raw egui widget that only drags in place of the button.
    RawDragCoveredBar,
}

/// Runs a document tab strip at `at`; `gestures` gets the tab's rect and the rect of the empty room past it.
fn strip_run(at: StripAt, gestures: impl Fn(Rect, Rect) -> Vec<Vec<Vec<Event>>>) -> StripRun {
    use craft_ui::bars::{BarItem, BarItems};
    use craft_ui::contract::TooltipSpec;
    use craft_ui::runtime::commands::EditCommands;
    use craft_ui::runtime::windows::WindowHost;
    use craft_ui::shell::title_bar::window_movable;
    use craft_ui::tabs::{DocumentTab, DocumentTabs};
    use std::cell::RefCell;
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = match at {
        StripAt::NativeBar => Frame::Native,
        _ => Frame::Integrated(Captions { family: CaptionFamily::Windows, layout }),
    };
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let shell = ShellInfo::default();
    let shell = match at {
        StripAt::SinkBar => shell.clone().caps(shell.caps.union(craft_host::target::Caps::OS_RESIZES_UNDECORATED)),
        _ => shell,
    };
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let _sink = matches!(at, StripAt::SinkBar).then(|| WindowHost::of(&windows.ctx).install_hit_sink(ViewportId::ROOT));
    let (strip, events) = (Cell::new(Rect::NOTHING), RefCell::new(Vec::new()));
    let tabs = [DocumentTab::new(0_usize, "Landscape.psd")];
    let show_strip = |ui: &mut Ui| {
        let shown = DocumentTabs::new("Documents", &tabs).reorderable(true).tear_off(true).selected(0).show(ui);
        strip.set(shown.response.rect);
        events.borrow_mut().extend(shown.events);
    };
    let show_bar = |ui: &mut Ui| {
        let _ = TitleBar::new().show_fitted(
            ui,
            |ui, _| match at {
                StripAt::BarPopover => {
                    use craft_ui::contract::{Bind, ShowContainer as _};
                    use craft_ui::popover::Popover;
                    let _ = Popover::new("Documents", Bind::given(true)).at_point(Pos2::new(40.0, 120.0)).show(ui, |ui, _| {
                        ui.set_min_width(320.0);
                        show_strip(ui);
                    });
                }
                _ => show_strip(ui),
            },
            |_, _| {},
        );
    };
    let cover = Cell::new(None::<Rect>);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| match at {
            StripAt::Alone => show_strip(ui),
            StripAt::EmbeddedBar => {
                let _ = AppShell::embedded(WindowKey::new("preview")).title_bar(|_| None, |ui, _, _: &mut ()| show_bar(ui)).show(ui, &mut ());
            }
            StripAt::Bar
            | StripAt::BarPopover
            | StripAt::NativeBar
            | StripAt::SinkBar
            | StripAt::CoveredBar
            | StripAt::ToolbarCoveredBar
            | StripAt::ButtonUnderBar
            | StripAt::RawDragCoveredBar => {
                if let (StripAt::ButtonUnderBar, Some(rect)) = (at, cover.get()) {
                    Button::new("Open").show_at(ui, rect);
                }
                show_bar(ui);
                match (at, cover.get()) {
                    (StripAt::ToolbarCoveredBar, Some(rect)) => {
                        let item = BarItem::new(EditCommands::Copy).enabled(false).automation_key("cover.copy");
                        BarItems::new(vec![item]).show_at(ui, rect);
                    }
                    (StripAt::CoveredBar, Some(rect)) => {
                        // A disabled control with a reason to show takes no press: it reaches the room under the control.
                        let why = TooltipSpec::new("Open").disabled_text("No file is open");
                        Button::new("Open").enabled(false).tooltip(why).show_at(ui, rect);
                    }
                    (StripAt::RawDragCoveredBar, Some(rect)) => {
                        ui.interact(rect, ui.scope_id().with("drag cover"), egui::Sense::drag());
                    }
                    _ => {}
                }
            }
        })
    };
    frame(vec![]);
    let settled = frame(vec![]);
    let tree = &settled.trees.iter().rev().find(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
    let tab = tree.with_role(Role::TAB).into_iter().find_map(|key| tree.bounds_of(key)).expect("the strip shows its tab");
    let strip = strip.get();
    assert!(strip.contains_rect(tab) && tab.right() < strip.right(), "the tab {tab:?} leaves room in the strip {strip:?}");
    let regions = WindowHost::of(&windows.ctx).caption_regions(ViewportId::ROOT);
    // In a bar that moves its window the strip's own drag area is its empty room.
    let area = regions.iter().flat_map(|regions| &regions.moves).copied().find(|area| strip.contains_rect(*area));
    let empty = area.unwrap_or_else(|| Rect::from_x_y_ranges(tab.right()..=strip.right(), tab.y_range()));
    let room = empty.center();
    if matches!(at, StripAt::CoveredBar | StripAt::ToolbarCoveredBar | StripAt::ButtonUnderBar | StripAt::RawDragCoveredBar) {
        cover.set(Some(Rect::from_min_size(room - vec2(0.0, 10.0), vec2(120.0, 20.0))));
        frame(vec![]);
        let covered = frame(vec![]);
        if matches!(at, StripAt::ToolbarCoveredBar) {
            let tree = &covered.trees.iter().rfind(|(viewport, _)| *viewport == ViewportId::ROOT).expect("the root pass ran").1;
            let item = tree.find_key("cover.copy").into_iter().next().expect("the toolbar shows its item");
            assert!(tree.is_disabled_key(item), "the toolbar item is disabled");
            let bounds = tree.bounds_of(item).expect("the toolbar item has bounds");
            let starts_there = bounds.contains(room + vec2(1.0, 0.0)) && !bounds.contains(room - vec2(1.0, 0.0));
            assert!(starts_there, "the toolbar item {bounds:?} starts at the middle of the room {empty:?}");
        }
    }
    let (room_hit, tab_hit) = (regions.as_ref().and_then(|r| r.hit(room)), regions.as_ref().and_then(|r| r.hit(tab.center())));
    let movable_at = |point: Pos2| {
        frame(vec![moved(point)]);
        frame(vec![]);
        window_movable(&windows.ctx)
    };
    let (room_movable, tab_movable) = (movable_at(room), movable_at(tab.center()));
    events.borrow_mut().clear();
    let sent = gestures(tab, empty)
        .into_iter()
        .map(|steps| {
            steps
                .into_iter()
                .flat_map(|events| frame(events).commands)
                .map(|(_, command)| command)
                .filter(|command| matches!(command, ViewportCommand::StartDrag | ViewportCommand::Maximized(_) | ViewportCommand::OuterPosition(_)))
                .collect()
        })
        .collect();
    StripRun { sent, events: events.into_inner(), room_hit, tab_hit, room_movable, tab_movable }
}

/// A press-drag from `at` to 40 points along, and a double click at `at`.
fn drag_and_double(at: Pos2) -> [Vec<Vec<Event>>; 2] {
    let to = at + vec2(40.0, 0.0);
    [
        vec![vec![moved(at)], vec![press(at)], vec![moved(to)], vec![release(to)], vec![]],
        vec![vec![moved(at)], vec![press(at)], vec![release(at)], vec![press(at)], vec![release(at)], vec![]],
    ]
}

/// A click at `first` and then a press at `second`, soon enough after it to count as a double click where the two are
/// close together.
fn click_then_press(first: Pos2, second: Pos2) -> Vec<Vec<Event>> {
    vec![vec![moved(first)], vec![press(first)], vec![release(first)], vec![moved(second)], vec![press(second)], vec![release(second)], vec![]]
}

/// A document tab strip in a window's title bar leaves the room past its tabs to the bar: the window's hit test
/// answers it as a drag area while the tab stays the app's, the OS may move the window from it, a drag there moves the
/// window and a double click there maximizes it, as on the rest of the bar. The tab itself still drags as a tab and does
/// not move the window. The room used to be the strip's own, so a press there neither moved the window nor reached the
/// bar. A click on the tab and a press in the room right beside it are no double click of the room. One press in the
/// room and one on the band right past it are a double click of the bar.
#[trial]
fn the_empty_room_of_a_tab_strip_in_the_title_bar_moves_the_window() {
    let run = strip_run(StripAt::Bar, |tab, room| {
        let (beside, end, step) = (tab.right_center() + vec2(1.0, 0.0), room.right_center(), vec2(1.0, 0.0));
        let [room_drag, room_double] = drag_and_double(room.center());
        let [_, beside_double] = drag_and_double(beside);
        let [tab_drag, _] = drag_and_double(tab.center());
        let tab_then_room = click_then_press(tab.right_center() - step, beside);
        // A drag ends the run of clicks, and so does a press farther away: each double click begins a new one.
        vec![room_drag, room_double, tab_then_room, tab_drag, beside_double, click_then_press(end - step, end + step)]
    });
    use craft_ui::runtime::windows::WindowHit;
    assert_eq!(run.room_hit, Some(WindowHit::Move), "the empty room is a drag area of the window");
    assert_eq!(run.tab_hit, None, "the tab stays the app's");
    assert!(run.room_movable && !run.tab_movable, "the OS may move the window from the empty room only: {}, {}", run.room_movable, run.tab_movable);
    let [room_drag, room_double, tab_then_room, tab_drag, beside_double, room_then_band] = &run.sent[..] else {
        panic!("six gestures ran: {:?}", run.sent)
    };
    assert!(room_drag.contains(&ViewportCommand::StartDrag), "a drag of the empty room moves the window: {room_drag:?}");
    assert!(room_double.contains(&ViewportCommand::Maximized(true)), "a double click on the empty room maximizes the window: {room_double:?}");
    assert!(tab_then_room.is_empty(), "a click on the tab and a press beside it do not maximize the window: {tab_then_room:?}");
    assert!(tab_drag.is_empty(), "a drag of the tab does not move the window: {tab_drag:?}");
    assert!(matches!(beside_double.as_slice(), [ViewportCommand::Maximized(_)]), "the empty room begins right beside the tab: {beside_double:?}");
    assert!(matches!(room_then_band.as_slice(), [ViewportCommand::Maximized(_)]), "the room and the band past it are one bar: {room_then_band:?}");
    use craft_ui::tabs::DocumentTabsEvent;
    assert!(run.events.contains(&DocumentTabsEvent::DragStarted(0)), "the tab drags as a tab: {:?}", run.events);
    assert!(!run.events.contains(&DocumentTabsEvent::EmptyDoubleClick), "the bar takes the double click: {:?}", run.events);
}

/// A press in the empty room of a tab strip in a window's title bar is none of a double click on the window where a
/// disabled control or a raw egui widget that only drags lies over the room, or an enabled button under it. Two presses
/// in the room right beside the control still maximize the window.
#[trial]
fn controls_above_or_below_a_strips_empty_room_keep_their_presses_from_the_window() {
    for (at, control) in [
        (StripAt::CoveredBar, "disabled button"),
        (StripAt::ToolbarCoveredBar, "disabled toolbar item"),
        (StripAt::ButtonUnderBar, "enabled button beneath the strip"),
        (StripAt::RawDragCoveredBar, "raw drag-only widget"),
    ] {
        let run = strip_run(at, |_, room| {
            let (on, beside) = (room.center() + vec2(1.0, 0.0), room.center() - vec2(1.0, 0.0));
            let [_, on_double] = drag_and_double(on);
            // A drag ends the run of clicks, so the double click after it begins a new one.
            let [drag, beside_double] = drag_and_double(beside);
            vec![on_double, drag.clone(), click_then_press(on, beside), drag, beside_double]
        });
        let [on_double, _, across, _, beside_double] = &run.sent[..] else { panic!("five gestures ran: {:?}", run.sent) };
        assert!(on_double.is_empty(), "a double click on the {control} sends nothing to the window: {on_double:?}");
        assert!(across.is_empty(), "a click on the {control} and a press beside it send nothing to the window: {across:?}");
        assert!(matches!(beside_double.as_slice(), [ViewportCommand::Maximized(_)]), "the room goes on beside the {control}: {beside_double:?}");
    }
}

/// Where the platform answers the hit test (Windows, a sink installed), the empty room of a tab strip in the title bar
/// is a drag area of the sink, and the platform moves the window and acts on the double click: the app sends neither a
/// move nor a maximize of its own, and the strip reports no `EmptyDoubleClick`.
#[trial]
fn the_platform_moves_the_window_from_the_empty_room_where_it_answers_the_hit_test() {
    use craft_ui::runtime::windows::WindowHit;
    use craft_ui::tabs::DocumentTabsEvent;
    let run = strip_run(StripAt::SinkBar, |_, room| drag_and_double(room.center()).into());
    assert_eq!(run.room_hit, Some(WindowHit::Move), "the empty room is a drag area for the sink");
    assert_eq!(run.tab_hit, None, "the tab stays the app's");
    assert!(run.sent.iter().all(Vec::is_empty), "the platform moves the window, not the app: {:?}", run.sent);
    assert!(!run.events.contains(&DocumentTabsEvent::EmptyDoubleClick), "the double click is the window's: {:?}", run.events);
}

/// Outside a title bar, in the title bar of an embedded shell that acts on no window, in a popover opened from the
/// title bar, and in a bar under a frame the OS draws, whose bar moves nothing, the strip's empty room stays the
/// strip's: no drag area, no window command, and a double click there is the strip's `EmptyDoubleClick`.
#[trial]
fn the_empty_room_of_a_tab_strip_off_a_window_band_stays_the_strips() {
    use craft_ui::tabs::DocumentTabsEvent;
    let cases = [
        (StripAt::Alone, "a strip outside a title bar"),
        (StripAt::EmbeddedBar, "a strip in an embedded shell's bar"),
        (StripAt::BarPopover, "a strip in a popover opened from the bar"),
        (StripAt::NativeBar, "a strip in a bar under the OS's frame"),
    ];
    for (at, what) in cases {
        let run = strip_run(at, |_, room| drag_and_double(room.center()).into());
        assert_eq!(run.room_hit, None, "{what}: the empty room is no drag area");
        assert!(run.sent.iter().all(Vec::is_empty), "{what}: the room sends no window command: {:?}", run.sent);
        assert!(run.events.contains(&DocumentTabsEvent::EmptyDoubleClick), "{what}: the strip reports the double click: {:?}", run.events);
    }
}
