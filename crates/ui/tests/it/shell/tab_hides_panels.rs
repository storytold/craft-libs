//! Tab over a document hides and shows the panels every time, whatever panel control the pointer used last: a control
//! that gets the focus back when a flyout closes or the panels come back does not turn Tab into a walk through the
//! panels' controls. A control the keyboard reached still passes Tab on.

use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_behavior::{Axis, Input, Sense};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, PlainData, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, FloatingGroup, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::commands::CommandScope;
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, give_back_bar, host_canvas, request, take_for_bar};
use craft_ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft_ui::shell::{AppShell, ScreenMode, Slot};
use craft_ui::testing::focus::{AccessActionKind, Stop, named_id, press_shape, register_stop, widget};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const CANVAS: usize = 0;
const DOCKED: usize = 1;
const ICONIC: usize = 2;
const FLOATING: usize = 3;
const SECOND: usize = 4;

/// Names each panel by its number.
#[derive(PlainData)]
struct Numbered;

impl PanelSpecs<usize> for Numbered {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        if *panel == CANVAS { Permissions::PROTECTED } else { Permissions::ALL }
    }
}

/// The canvas panel draws the app's document canvas with a handle and a text field, the label, on it; every other panel
/// holds a button, and the floating one a swatch below it that takes the focus from a press.
struct Panels;

impl DockPanels<usize> for Panels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == CANVAS {
            let (room, canvas) = (ui.max_rect(), named_id("document"));
            ui.interact(room, canvas, egui::Sense::click());
            press_shape(ui, room, Sense::CLICK | Sense::TAKE_FOCUS, canvas);
            host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
            register_stop(ui.ctx(), Stop::new(named_id("handle"), KeyUse::of(Input::Pointer)).root(canvas).in_arena(Some(canvas)));
            widget(ui, named_id("label"));
            register_stop(ui.ctx(), Stop::new(named_id("label"), KeyUse::of(Input::Text)).text().in_arena(Some(canvas)));
        } else {
            Button::new(format!("In {panel}")).show(ui);
            if *panel == FLOATING {
                swatch(ui, "swatch");
            }
        }
    }
}

/// A control that takes the focus from a press, as a button does not.
fn swatch(ui: &mut Ui, name: &str) {
    let id = named_id(name);
    let rect = widget(ui, id);
    register_stop(ui.ctx(), Stop::new(id, KeyUse::of(Input::Pointer)));
    press_shape(ui, rect, Sense::CLICK | Sense::TAKE_FOCUS, id);
}

/// An app window with a tool bar that Shift+Tab keeps, a document canvas, an open column, a column collapsed to icons
/// and a floating window, settled. Tab hides and shows its panels.
fn window() -> Fixture {
    window_with(true, false, &Rc::default())
}

/// What the app shows in the window beside its panels.
#[derive(Default)]
struct App {
    /// A floating window of the app's own, outside the dock's workspace: it hides with the panels.
    palette: Cell<bool>,
    /// A page in place of the panels and the document, with a button.
    page: Cell<bool>,
    mode: Cell<ScreenMode>,
}

/// [`window`] with a flyout that takes the focus into its body, also when the pointer opens it, and closes when the
/// focus leaves it with `auto_collapse`.
fn window_of_focused_flyouts(auto_collapse: bool) -> Fixture {
    window_with(false, auto_collapse, &Rc::default())
}

fn window_with(flyout_keeps_focus: bool, auto_collapse: bool, app: &Rc<App>) -> Fixture {
    let mut iconic = Column::new(vec![Group::new(vec![ICONIC], 0), Group::new(vec![SECOND], 0)]).with_width(240.0);
    iconic.iconic = true;
    let open = Column::new(vec![Group::new(vec![DOCKED], 0)]).with_width(240.0);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.6), Node::tabs(vec![CANVAS], 0), Node::dock(DockEdge::End, vec![open, iconic]));
    let floating = Floating::single(9, vec![FLOATING], 0, Rect::from_min_size(Pos2::new(200.0, 200.0), Vec2::new(220.0, 180.0)));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), vec![floating])));
    let (specs, app) = (Tracked::new(Numbered), Rc::clone(app));
    let mut fixture = Fixture::new(move |ui| {
        let mut mode = app.mode.get();
        AppShell::new(WindowKey::main())
            .screen_mode(Bind::bound(&mut mode))
            .start(
                Slot::new("tools"),
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    Button::new("Tool").show(ui);
                    swatch(ui, "tool swatch");
                },
            )
            .page(
                app.page.get(),
                CommandScope::APP,
                |_| None,
                |ui, _, _| {
                    Button::new("Back").show(ui);
                },
            )
            .body(|ui, cx, _| {
                let config = DockConfig::default().flyout_pointer_keeps_focus(flyout_keeps_focus);
                let mut panels = Panels;
                let area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config);
                if auto_collapse {
                    area.auto_collapse().show(ui);
                } else {
                    area.show(ui);
                }
                if app.palette.get() && cx.shell().is_some_and(|shell| shell.floating_visible()) {
                    let rect = Rect::from_min_size(Pos2::new(160.0, 420.0), Vec2::new(180.0, 140.0));
                    FloatingGroup::new("Palette", rect).show_group(ui, |ui, _| {
                        Button::new("Done").show(ui);
                    });
                }
            })
            .show(ui, &mut ());
        app.mode.set(mode);
    });
    let mut root = RootEnv::default();
    root.tab_toggles_chrome = true;
    fixture.root(root);
    fixture.room(Vec2::new(1200.0, 700.0)).settle();
    fixture
}

fn click(fixture: &mut Fixture, label: &str) {
    let Some(target) = fixture.by_label(label) else { panic!("{label} shows") };
    fixture.click(&target).settle();
}

/// Moves the focus to the control named `label` as assistive technology does: no press reaches it.
fn focus(fixture: &mut Fixture, label: &str) {
    let Some(target) = fixture.by_label(label) else { panic!("{label} shows") };
    fixture.access(AccessActionKind::Focus, &target).settle();
    assert!(fixture.focused_stop().is_some(), "{label} takes the focus");
}

fn click_swatch(fixture: &mut Fixture, name: &str) {
    let Some(at) = fixture.ctx().read_response(named_id(name)).map(|swatch| swatch.rect.center()) else { panic!("the {name} shows") };
    fixture.click_at(at).settle();
    assert_eq!(fixture.focused_stop(), Some((named_id(name), None)), "the press focuses the {name}");
}

fn focus_name(fixture: &Fixture) -> Option<String> {
    fixture.focused().and_then(|id| fixture.tree().name(id).map(str::to_owned))
}

/// Presses the document canvas clear of the floating window.
fn click_canvas(fixture: &mut Fixture) {
    fixture.click_at(Pos2::new(480.0, 600.0)).settle();
    assert_eq!(fixture.focused(), Some(named_id("document")), "the press focuses the canvas");
}

fn panels_show(fixture: &Fixture) -> bool {
    let [docked, floating] = [DOCKED, FLOATING].map(|panel| fixture.by_label(&format!("In {panel}")).is_some());
    assert_eq!(docked, floating, "the docked and the floating panels hide and show together");
    docked
}

/// Presses Tab with `modifiers` and asserts that each press hides or shows the panels.
fn toggles(fixture: &mut Fixture, modifiers: Modifiers, case: &str) {
    let mut shown = panels_show(fixture);
    for press in 1..=6 {
        fixture.key(Key::Tab, modifiers).settle();
        let now = panels_show(fixture);
        assert_ne!(now, shown, "{case}: press {press} hides or shows the panels, with the focus on {:?}", focus_name(fixture));
        shown = now;
    }
}

fn both_ways(case: &str, arrange: impl Fn(&mut Fixture)) {
    both_ways_in(window, case, arrange);
}

fn both_ways_in(window: impl Fn() -> Fixture, case: &str, arrange: impl Fn(&mut Fixture)) {
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        let mut fixture = window();
        arrange(&mut fixture);
        toggles(&mut fixture, modifiers, &format!("{case}, {modifiers:?}"));
    }
}

#[trial]
fn tab_hides_and_shows_the_panels_after_a_press_on_a_floating_window() {
    both_ways("the window's tab", |fixture| click(fixture, "Panel 3"));
    both_ways("the window's button", |fixture| click(fixture, "In 3"));
    both_ways("the canvas, then the window", |fixture| {
        click_canvas(fixture);
        click(fixture, "Panel 3");
    });
    both_ways("the canvas, then the window's button", |fixture| {
        click_canvas(fixture);
        click(fixture, "In 3");
    });
    both_ways("the window's swatch", |fixture| click_swatch(fixture, "swatch"));
    both_ways("the canvas, then the window's swatch", |fixture| {
        click_canvas(fixture);
        click_swatch(fixture, "swatch");
    });
    both_ways("the tool bar, then the window", |fixture| {
        click(fixture, "Tool");
        click(fixture, "Panel 3");
    });
}

/// A press in a floating window leaves the control the keyboard was on before it: hiding the window gives that control
/// no focus back, so the next Tab shows the panels again.
#[trial]
fn hiding_a_pressed_floating_window_gives_no_focus_back_to_the_control_before_it() {
    for inside in [false, true] {
        let mut fixture = window();
        focus(&mut fixture, "Tool");
        let tool = fixture.focused_stop();
        if inside {
            focus(&mut fixture, "In 3");
            assert_ne!(fixture.focused_stop(), tool, "the keyboard enters the window first");
        }
        click_swatch(&mut fixture, "swatch");
        toggles(&mut fixture, Modifiers::SHIFT, &format!("the tool, then the window, the keyboard in it before the press: {inside}"));
        assert_ne!(fixture.focused_stop(), tool);
    }
}

/// The app closing a window is no hiding by the shell: the control that opened it with a key has the focus back, also
/// after a press in the window.
#[trial]
fn closing_a_pressed_floating_window_gives_its_opener_the_focus_back() {
    for pressed in [false, true] {
        let app = Rc::new(App::default());
        let mut fixture = window_with(true, false, &app);
        focus(&mut fixture, "Tool");
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        let tool = fixture.focused_stop();
        app.palette.set(true);
        fixture.settle();
        assert_eq!(focus_name(&fixture).as_deref(), Some("Done"), "the window takes the focus");
        if pressed {
            click(&mut fixture, "Done");
        }
        app.palette.set(false);
        fixture.settle();
        assert_eq!(fixture.focused_stop(), tool, "the tool has the focus back (after a press: {pressed})");
    }
}

/// The app opens a window by itself, as a bound key does, after a press on the document: the window takes the focus though
/// no focus ring shows on the document.
#[trial]
fn a_floating_window_a_command_opens_after_a_press_on_the_canvas_takes_the_focus() {
    let app = Rc::new(App::default());
    let mut fixture = window_with(true, false, &app);
    click_canvas(&mut fixture);
    app.palette.set(true);
    fixture.settle();
    assert_eq!(focus_name(&fixture).as_deref(), Some("Done"));
}

/// A menu bar that took the focus from a control in a floating window and gave it back is not where the window's focus
/// came from: the window gives the canvas the focus as it hides, as it does without the bar.
#[trial]
fn hiding_a_pressed_floating_window_gives_no_focus_to_a_bar_that_gave_it_back() {
    let mut fixture = window();
    click_canvas(&mut fixture);
    click_swatch(&mut fixture, "swatch");
    let bar = named_id("tool swatch");
    take_for_bar(fixture.ctx(), bar, FocusTarget::Id(bar));
    fixture.settle();
    assert_eq!(fixture.focused_stop(), Some((bar, None)), "the bar takes the focus");
    assert!(give_back_bar(fixture.ctx()), "the bar has a control to give the focus back to");
    fixture.settle();
    assert_eq!(fixture.focused_stop(), Some((named_id("swatch"), None)), "the swatch has the focus back");
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert!(!panels_show(&fixture), "Shift+Tab hides the panels");
    assert_eq!(fixture.focused(), Some(named_id("document")), "the document has the focus back");
    toggles(&mut fixture, Modifiers::SHIFT, "after the bar gave the focus back");
}

/// The document keeps the keyboard past a press in a floating window: the canvas, or the control on it that had the
/// focus, has it back once the window hides, so typed text goes on into the document.
#[trial]
fn hiding_a_pressed_floating_window_gives_the_canvas_the_focus_back() {
    for part in ["document", "handle", "label"] {
        let mut fixture = window();
        click_canvas(&mut fixture);
        request(fixture.ctx(), FocusTarget::Id(named_id(part)));
        fixture.settle();
        click_swatch(&mut fixture, "swatch");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert!(!panels_show(&fixture), "Tab hides the panels");
        assert_eq!(fixture.focused_stop(), Some((named_id(part), None)), "the {part} has the focus back");
    }
}

/// A menu row or a bound key that hides and shows the panels leaves the keyboard with the document too, on the canvas
/// or on a control the canvas draws, after a key it took.
#[trial]
fn panels_a_command_shows_again_take_no_focus_from_the_canvas() {
    for part in ["document", "handle", "label"] {
        let mut fixture = window();
        click_canvas(&mut fixture);
        request(fixture.ctx(), FocusTarget::Id(named_id(part)));
        fixture.settle();
        for press in 1..=4 {
            fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
            let shown = panels_show(&fixture);
            request_chrome_toggle(fixture.ctx(), egui::ViewportId::ROOT, ChromeToggle::Panels);
            fixture.settle();
            assert_ne!(panels_show(&fixture), shown, "toggle {press} hides or shows the panels");
            assert_eq!(fixture.focused_stop(), Some((named_id(part), None)), "toggle {press} leaves the {part} focused");
        }
    }
}

/// The panels coming back open no window, so the focus also stays on a tool the keyboard is on.
#[trial]
fn panels_a_command_shows_again_take_no_focus_from_a_tool() {
    let mut fixture = window();
    focus(&mut fixture, "Tool");
    let tool = fixture.focused_stop();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    for press in 1..=2 {
        request_chrome_toggle(fixture.ctx(), egui::ViewportId::ROOT, ChromeToggle::PanelsKeepTools);
        fixture.settle();
        assert_eq!(panels_show(&fixture), press == 2, "toggle {press} hides or shows the panels");
        assert_eq!(fixture.focused_stop(), tool, "toggle {press} leaves the tool focused");
    }
}

/// A floating window the app opens with a key over the document is a new one, not one that comes back with the panels:
/// it takes the focus onto its first control, also when the same key shows the hidden panels, and also when it was open
/// before and the app closed it while it was hidden.
#[trial]
fn a_new_floating_window_opened_with_a_key_over_the_canvas_takes_the_focus() {
    for (hidden, shows_panels, open_before) in [(false, false, false), (false, true, false), (true, true, false), (true, true, true)] {
        let case = format!("panels hidden {hidden}, shown with it {shows_panels}, open before {open_before}");
        let app = Rc::new(App::default());
        let mut fixture = window_with(true, false, &app);
        click_canvas(&mut fixture);
        let toggle = |fixture: &mut Fixture, toggle| {
            request_chrome_toggle(fixture.ctx(), egui::ViewportId::ROOT, toggle);
        };
        if open_before {
            app.palette.set(true);
            fixture.settle();
            assert!(fixture.by_label("Done").is_some(), "{case}: the window shows");
            toggle(&mut fixture, ChromeToggle::Panels);
            fixture.settle();
            assert!(fixture.by_label("Done").is_none(), "{case}: the window hides with the panels");
            app.palette.set(false);
            toggle(&mut fixture, ChromeToggle::Panels);
            fixture.settle();
        }
        if hidden {
            toggle(&mut fixture, ChromeToggle::Panels);
            fixture.settle();
        }
        assert_eq!(panels_show(&fixture), !hidden, "{case}");
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        assert_eq!(fixture.focused(), Some(named_id("document")), "{case}: the keyboard is on the document");
        if shows_panels {
            toggle(&mut fixture, ChromeToggle::ShowPanels);
        }
        app.palette.set(true);
        fixture.settle();
        assert!(panels_show(&fixture), "{case}: the panels show");
        assert_eq!(focus_name(&fixture).as_deref(), Some("Done"), "{case}");
    }
}

/// A screen mode that shows the document only hides the floating windows, and they come back with the next mode: the
/// document keeps the focus, and Tab hides the panels again.
#[trial]
fn floating_windows_a_screen_mode_shows_again_take_no_focus_from_the_canvas() {
    let app = Rc::new(App::default());
    let mut fixture = window_with(true, false, &app);
    click_canvas(&mut fixture);
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    for mode in [ScreenMode::FullScreen, ScreenMode::Standard] {
        app.mode.set(mode);
        fixture.settle();
        assert_eq!(panels_show(&fixture), mode == ScreenMode::Standard, "{mode:?}");
        assert_eq!(fixture.focused(), Some(named_id("document")), "{mode:?} leaves the document focused");
    }
    toggles(&mut fixture, Modifiers::NONE, "after the screen mode");
}

/// A page takes the place of the panels, and the floating windows come back as it closes: the window does not take the
/// focus from the page's button that closed it.
#[trial]
fn floating_windows_that_come_back_as_a_page_closes_take_no_focus() {
    let app = Rc::new(App::default());
    let mut fixture = window_with(true, false, &app);
    app.page.set(true);
    fixture.settle();
    assert!(!panels_show(&fixture), "the page covers the panels");
    focus(&mut fixture, "Back");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    app.page.set(false);
    fixture.settle();
    assert!(panels_show(&fixture), "the panels come back");
    assert_eq!(fixture.focused_stop(), None, "the focus is on {:?}", focus_name(&fixture));
}

/// Two shells in one window keep apart which floating windows they hid: the second hiding its own does not make the
/// first one's window a new one that takes the focus as it comes back.
#[trial]
fn a_floating_window_of_one_shell_comes_back_without_the_focus_after_another_shell_hid_its_own() {
    let pages = Rc::new([Cell::new(false), Cell::new(false)]);
    let shown = Rc::clone(&pages);
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Stay").show(ui);
        ui.columns(2, |columns| {
            for (n, ui) in columns.iter_mut().enumerate() {
                AppShell::embedded(WindowKey::new(format!("shell-{n}")))
                    .page(shown[n].get(), CommandScope::APP, |_| None, |_, _, _: &mut ()| {})
                    .body(|ui, cx, _| {
                        if cx.shell().is_some_and(|shell| shell.floating_visible()) {
                            let rect = Rect::from_min_size(Pos2::new(100.0 + 500.0 * n as f32, 200.0), Vec2::new(180.0, 140.0));
                            FloatingGroup::new(format!("Palette {n}"), rect).show_group(ui, |ui, _| {
                                Button::new(format!("Done {n}")).show(ui);
                            });
                        }
                    })
                    .show(ui, &mut ());
            }
        });
    });
    fixture.room(Vec2::new(1200.0, 700.0)).settle();
    for page in pages.iter() {
        page.set(true);
        fixture.settle();
    }
    assert!(fixture.by_label("Done 0").is_none(), "the page hides the first shell's window");
    focus(&mut fixture, "Stay");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    pages[0].set(false);
    fixture.settle();
    assert!(fixture.by_label("Done 0").is_some(), "the first shell's window comes back");
    assert_eq!(focus_name(&fixture).as_deref(), Some("Stay"));
}

/// Keys pressed after the panels came back act on no control of a panel the pointer used before they were hidden.
#[trial]
fn space_and_arrows_act_on_no_panel_control_after_the_panels_come_back() {
    for escaped in [false, true] {
        let mut fixture = window();
        click(&mut fixture, "Panel 2");
        if escaped {
            click(&mut fixture, "In 2");
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        }
        toggles(&mut fixture, Modifiers::NONE, "the icon the pointer used");
        let open = fixture.by_label("In 2").is_some();
        for key in [Key::Space, Key::Enter, Key::ArrowDown] {
            fixture.key(key, Modifiers::NONE).settle();
            assert_eq!(fixture.by_label("In 2").is_some(), open, "{key:?} opens and closes no flyout (closed by Escape before: {escaped})");
        }
    }
}

#[trial]
fn tab_hides_and_shows_the_panels_after_a_press_on_the_canvas_a_docked_panel_or_a_tool() {
    both_ways("the canvas", click_canvas);
    both_ways("the canvas after a nudge", |fixture| {
        click_canvas(fixture);
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    });
    both_ways("a docked panel's tab", |fixture| click(fixture, "Panel 1"));
    both_ways("a docked panel's button", |fixture| click(fixture, "In 1"));
    both_ways("a tool", |fixture| click(fixture, "Tool"));
    both_ways("a tool that takes the focus", |fixture| click_swatch(fixture, "tool swatch"));
}

#[trial]
fn tab_hides_and_shows_the_panels_after_an_icons_flyout_closes() {
    let open = |fixture: &mut Fixture| {
        click(fixture, "Panel 2");
        assert!(fixture.by_label("In 2").is_some(), "the click opens the flyout");
    };
    both_ways("the flyout is open", open);
    both_ways("a press in the flyout", |fixture| {
        open(fixture);
        click(fixture, "In 2");
    });
    both_ways("Escape closed the flyout", |fixture| {
        open(fixture);
        click(fixture, "In 2");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(fixture.by_label("In 2").is_none(), "Escape closes the flyout");
    });
    both_ways("a press on the icon closed the flyout", |fixture| {
        open(fixture);
        let Some(icon) = fixture.by_label("Panel 2") else { panic!("the icon shows") };
        fixture.click(&icon).settle();
    });
    both_ways("another icon's flyout replaced it", |fixture| {
        open(fixture);
        click(fixture, "In 2");
        click(fixture, "Panel 4");
        assert!(fixture.by_label("In 4").is_some(), "the click opens the other flyout");
    });
}

/// A flyout that takes the focus gives the icon that opened it the focus back as it closes, and the icon is still the
/// pressed one: Tab hides the panels rather than going to the next icon.
#[trial]
fn tab_hides_and_shows_the_panels_after_a_flyout_gives_its_icon_the_focus_back() {
    let mut fixture = window_of_focused_flyouts(false);
    focus(&mut fixture, "Panel 2");
    let icon = fixture.focused_stop();
    for auto_collapse in [false, true] {
        for switched in [false, true] {
            let case = format!("auto-collapse {auto_collapse}, opened over another flyout {switched}");
            both_ways_in(
                || window_of_focused_flyouts(auto_collapse),
                &case,
                |fixture| {
                    if switched {
                        click(fixture, "Panel 4");
                    }
                    click(fixture, "Panel 2");
                    assert_eq!(focus_name(fixture).as_deref(), Some("In 2"), "{case}: the flyout's body takes the focus");
                    fixture.key(Key::Escape, Modifiers::NONE).settle();
                    assert!(fixture.by_label("In 2").is_none(), "{case}: Escape closes the flyout");
                    assert_eq!(fixture.focused_stop(), icon, "{case}: the icon has the focus back");
                },
            );
        }
    }
}

/// A control Tab or an access request reached passes Tab on to the next control and hides nothing, and still does after
/// a flyout it opened gives it the focus back.
#[trial]
fn tab_moves_on_from_a_control_the_keyboard_reached() {
    let mut fixture = window();
    focus(&mut fixture, "Tool");
    let tool = fixture.focused_stop();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(panels_show(&fixture), "Tab hides no panel");
    assert_ne!(fixture.focused_stop(), tool, "Tab moves the focus on");

    let mut fixture = window();
    focus(&mut fixture, "Panel 2");
    let icon = fixture.focused_stop();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_label("In 2").is_some(), "Enter opens the flyout");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(fixture.focused_stop(), icon, "Escape gives the icon the focus back");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(panels_show(&fixture), "Tab hides no panel");
    assert_ne!(fixture.focused_stop(), icon, "Tab moves the focus on");
}
