//! A window that stands beside the modal of the window that opened it (`Overlay::beside_modal`), as a preview a
//! dialog pops out: it takes input while that modal is open, and every other window stays blocked.

use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::windows::WindowSpec;
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use craft_ui_test_kit::windows::Windows;
use egui::{Pos2, Rect, Response, Ui, Vec2, ViewportInfo};
use std::cell::RefCell;

/// A container: a modal layer of the window it shows in, or a modeless one in an OS window of its own.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Pane {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Pane {
    fn modal(title: &'static str) -> Self {
        Pane { common: Common::new(), props: ContainerProps::new().mount(Mount::Layer(Overlay::modal())) }.label(title).id_salt(title)
    }

    /// A modeless window of its own; `beside` stands it beside its opener's modal.
    fn window(title: &'static str, beside: bool) -> Self {
        let overlay = if beside { Overlay::dialog().modeless().beside_modal() } else { Overlay::dialog().modeless() };
        let mount = Mount::viewport_with(overlay, WindowSpec::document());
        Pane { common: Common::new(), props: ContainerProps::new().mount(mount) }.label(title).id_salt(title)
    }
}

impl Component for Pane {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PaneStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Pane {}

/// What the main window shows in a frame: the dialog, an alert over it, and the window with a button in it.
#[derive(Clone, Copy)]
struct Shown {
    dialog: bool,
    alert: bool,
    window: bool,
}

/// One frame of the trial: what is shown, the events the child window gets, and what it saw.
trait Frame: Fn(&Windows, Shown, Vec<egui::Event>, &RefCell<Seen>) {}
impl<F: Fn(&Windows, Shown, Vec<egui::Event>, &RefCell<Seen>)> Frame for F {}

/// The trial's windows, and a frame of them that hands `child` to the window's pass.
fn rig(beside: bool) -> (Windows, impl Frame) {
    let windows = Windows::new();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(screen), focused: Some(true), ..ViewportInfo::default() });
    let frame = move |windows: &Windows, shown: Shown, child: Vec<egui::Event>, seen: &RefCell<Seen>| {
        windows.frame(vec![], child, |ui: &mut Ui| {
            if shown.dialog {
                Pane::modal("print").show(ui, |_, _| {});
            }
            if shown.alert {
                Pane::modal("alert").show(ui, |_, _| {});
            }
            if shown.window {
                Pane::window("preview", beside).show(ui, |ui, _| {
                    Probe::new(seen).size(Vec2::splat(120.0)).sense(craft_behavior::Sense::CLICK).show(ui);
                });
            }
        });
    };
    (windows, frame)
}

/// Clicks in the window and returns how many clicks its button took.
fn click(windows: &Windows, frame: &impl Fn(&Windows, Shown, Vec<egui::Event>, &RefCell<Seen>), shown: Shown, seen: &RefCell<Seen>) -> u32 {
    let before = seen.borrow().activations;
    let at = Pos2::new(50.0, 50.0);
    for events in [vec![moved(at)], vec![press(at)], vec![release(at)], vec![]] {
        frame(windows, shown, events, seen);
    }
    seen.borrow().activations - before
}

/// The window a dialog pops out takes a click while the dialog stays open; a window opened the same way without
/// `beside_modal` stays blocked, as any other window of the app is.
#[trial]
fn a_window_beside_the_modal_that_opened_it_takes_a_click() {
    for (beside, clicks) in [(true, 1), (false, 0)] {
        let (windows, frame) = rig(beside);
        let seen = RefCell::new(Seen::default());
        let dialog = Shown { dialog: true, alert: false, window: false };
        let both = Shown { window: true, ..dialog };
        for _ in 0..3 {
            frame(&windows, dialog, vec![], &seen);
        }
        for _ in 0..4 {
            frame(&windows, both, vec![], &seen);
        }
        assert_eq!(click(&windows, &frame, both, &seen), clicks, "beside the dialog: {beside}");
    }
}

/// A modal that opens in the opener after the window opened blocks it; once that modal closes, the window takes
/// input again beside the dialog under it.
#[trial]
fn a_modal_opened_after_the_window_blocks_it() {
    let (windows, frame) = rig(true);
    let seen = RefCell::new(Seen::default());
    let dialog = Shown { dialog: true, alert: false, window: false };
    let both = Shown { window: true, ..dialog };
    let alert = Shown { alert: true, ..both };
    for shown in [dialog, dialog, dialog, both, both, both, both, alert, alert, alert] {
        frame(&windows, shown, vec![], &seen);
    }
    assert_eq!(click(&windows, &frame, alert, &seen), 0, "the alert over the dialog blocks the window");
    for _ in 0..3 {
        frame(&windows, both, vec![], &seen);
    }
    assert_eq!(click(&windows, &frame, both, &seen), 1, "the alert closed: the window takes the click again");
}

/// A window opened before the modal does not stand beside it: the modal blocks it.
#[trial]
fn a_window_opened_before_the_modal_is_blocked_by_it() {
    let (windows, frame) = rig(true);
    let seen = RefCell::new(Seen::default());
    let window = Shown { dialog: false, alert: false, window: true };
    let both = Shown { dialog: true, ..window };
    for _ in 0..4 {
        frame(&windows, window, vec![], &seen);
    }
    assert_eq!(click(&windows, &frame, window, &seen), 1, "no modal: the window takes the click");
    for _ in 0..3 {
        frame(&windows, both, vec![], &seen);
    }
    assert_eq!(click(&windows, &frame, both, &seen), 0, "the dialog opened later blocks the window");
}
