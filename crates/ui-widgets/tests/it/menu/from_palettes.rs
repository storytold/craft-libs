//! The menus opened in a floating palette window: each shows in a window of its own, which takes the system's focus as
//! it opens and gives it back as it closes.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::PopupRegion;
use craft_ui::contract::{BodyCx, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::testing::pointer::{moved, press, release, wheel};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Pos2, Rect, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, ViewportInfo};

use super::above_palettes::{Floating, fills_corners, rounded_root};

/// More frames than the app waits for a focus on its way between two of its windows.
const PAST_THE_WAIT: usize = 40;

/// The size of the main window.
const MAIN: Vec2 = Vec2::new(800.0, 600.0);

/// A palette with an Add menu, whose Object submenu is taller than its room and has the submenus Hide and Lock near its
/// top.
struct Palette {
    windows: Windows,
    system: Arc<FakeSystem>,
    /// Whether the Hide row is enabled.
    hide_enabled: Cell<bool>,
    /// How many rows Object's submenu has below Hide and Lock.
    object_rows: usize,
    /// How many rows Hide's submenu has after its first.
    hide_rows: Cell<usize>,
    /// Whether the palette sets a popup region around its menu.
    menu_region: bool,
    /// The builder of the window [`Palette::dialog`], which the app opens with egui itself while this is set.
    dialog: RefCell<Option<ViewportBuilder>>,
    /// Whether the user switches to another app in each frame, after the main window's pass has asked the system whether the
    /// app is active.
    leaves: Cell<bool>,
}

impl Palette {
    /// The window the app opens with egui itself.
    fn dialog() -> ViewportId {
        ViewportId::from_hash_of("dialog")
    }

    /// The palette on `os` with Add and Object open, the system's focus in Object's window and the pointer off its rows.
    /// Returns Object's window too.
    fn with_object_open(os: Os) -> (Self, ViewportId) {
        Self::with_object_of(os, 40, 40.0, false)
    }

    /// [`with_object_open`](Self::with_object_open) with `rows` rows below the submenus of Object, for the palette whose
    /// window's top is at `top`. With `menu_region`, the palette sets a popup region of its own.
    fn with_object_of(os: Os, rows: usize, top: f32, menu_region: bool) -> (Self, ViewportId) {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(shell, system.clone()));
        let place = Some(Rect::from_min_size(Pos2::new(40.0, top), Vec2::new(200.0, 120.0)));
        windows.child_info(ViewportInfo { focused: Some(true), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
        let palette = Palette {
            windows,
            system,
            hide_enabled: Cell::new(true),
            object_rows: rows,
            hide_rows: Cell::default(),
            menu_region,
            dialog: RefCell::default(),
            leaves: Cell::new(false),
        };
        palette.main_focused(false);
        let out = palette.run(4);
        let id = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("palette")).expect("the palette is open").0;
        palette.windows.focus(id);
        let add = Self::at(&palette.run(2), id, "Add");
        for event in [moved(add), press(add), release(add)] {
            palette.windows.send(id, vec![event]);
            palette.run(1);
        }
        let menu = Self::window_of(&palette.run(4), "Object").expect("Add is open");
        palette.windows.focus(menu);
        let object = Self::at(&palette.run(PAST_THE_WAIT), menu, "Object");
        palette.windows.send(menu, vec![moved(object)]);
        let submenu = Self::window_of(&palette.run(4), "Hide").expect("Object is open");
        assert_ne!(submenu, menu, "a submenu has a window of its own");
        palette.windows.focus(submenu);
        palette.run(PAST_THE_WAIT);
        (palette, submenu)
    }

    /// The main window reports whether it has the focus.
    fn main_focused(&self, focused: bool) {
        let place = Some(Rect::from_min_size(Pos2::ZERO, MAIN));
        self.windows.root_info(ViewportInfo { focused: Some(focused), inner_rect: place, ..ViewportInfo::default() });
    }

    fn run(&self, frames: usize) -> Out {
        for _ in 1..frames {
            self.frame();
        }
        self.frame()
    }

    fn with_menu_region(&self, ui: &mut Ui, show: impl FnOnce(&mut Ui)) {
        if self.menu_region {
            let region = Rect::from_min_size(Pos2::new(0.0, 8.0), Vec2::new(180.0, 100.0));
            with_env(
                ui,
                |scope| {
                    scope.values.set(PopupRegion::new(Some(region)));
                },
                show,
            );
        } else {
            show(ui);
        }
    }

    fn frame(&self) -> Out {
        self.windows.frame(vec![], vec![], |ui| {
            if self.leaves.get() {
                self.system.set_app_active(Some(false));
            }
            // An app shell keeps the popups of its body below its title bar and its options bar.
            let below_bars = Rect::from_min_max(Pos2::new(0.0, 72.0), MAIN.to_pos2());
            let contained = |scope: &mut Overrides| {
                scope.values.set(PopupRegion::new(Some(below_bars)));
            };
            let menu = |ui: &mut Ui| {
                let add = Button::new("Add").show(ui);
                Menu::new("Add menu").opened_by(&add, Trigger::Click).show(ui, |ui, _| {
                    Menu::submenu_row(ui, "Object", |ui, _| {
                        MenuItem::new("Group").show(ui);
                        // Object opens in a new window, so set a region there too for the Hide submenu.
                        self.with_menu_region(ui, |ui| {
                            Menu::submenu_row_enabled(ui, "Hide", self.hide_enabled.get(), |ui, _| {
                                MenuItem::new("Selection").show(ui);
                                for at in 0..self.hide_rows.get() {
                                    MenuItem::new(format!("Kind {at}")).show(ui);
                                }
                            });
                        });
                        Menu::submenu_row(ui, "Lock", |ui, _| {
                            MenuItem::new("Layers").show(ui);
                        });
                        for at in 0..self.object_rows {
                            MenuItem::new(format!("Row {at}")).show(ui);
                        }
                    });
                });
            };
            let palette = |ui: &mut Ui, _: &mut BodyCx<'_>| self.with_menu_region(ui, menu);
            with_env(ui, contained, |ui| Floating::palette().show(ui, palette));
            if let Some(builder) = &*self.dialog.borrow() {
                ui.ctx().show_viewport_immediate(Self::dialog(), builder.clone(), |_, _| {});
            }
        })
    }

    /// The middle of the text `name` that `window` paints in `out`, in the window's points.
    fn at(out: &Out, window: ViewportId, name: &str) -> Pos2 {
        Self::text(out, window, name).unwrap_or_else(|| panic!("the window shows {name}")).center()
    }

    /// The part of the text `name` that `window` shows in `out`; `None` when it shows none.
    fn text(out: &Out, window: ViewportId, name: &str) -> Option<Rect> {
        let (_, texts) = out.texts.iter().rev().find(|(id, _)| *id == window)?;
        texts.iter().find(|text| text.text == name).map(|text| text.visible_bounds).filter(|shown| shown.is_positive())
    }

    /// The window that shows the text `name` in `out`.
    fn window_of(out: &Out, name: &str) -> Option<ViewportId> {
        out.texts.iter().map(|(id, _)| *id).find(|id| Self::text(out, *id, name).is_some())
    }

    fn shows(out: &Out, window: ViewportId) -> bool {
        out.builders.iter().any(|(id, _)| *id == window)
    }

    fn asks_for_focus(out: &Out, window: ViewportId) -> bool {
        out.commands.contains(&(window, ViewportCommand::Focus))
    }

    /// Moves the pointer onto the Hide row of `object` and runs frames until its submenu's window opens, which it returns.
    fn open_hide(&self, object: ViewportId) -> ViewportId {
        let hide = Self::at(&self.frame(), object, "Hide");
        self.windows.send(object, vec![moved(hide)]);
        (0..4).find_map(|_| Self::window_of(&self.frame(), "Selection")).expect("resting on Hide opens its submenu")
    }

    /// Sends `events` to `object` and runs frames until the window `hide` is gone. Returns the first frame without it.
    fn until_closed(&self, object: ViewportId, hide: ViewportId, events: Vec<Event>) -> Out {
        self.windows.send(object, events);
        (0..PAST_THE_WAIT).map(|_| self.frame()).find(|out| !Self::shows(out, hide)).expect("the submenu closes")
    }
}

/// Where the platform places no windows, a palette's menu opens inside the palette. A popup region of the main window,
/// which lies below the palette's own height, does not keep the menu out of it.
#[trial]
fn a_menu_inside_a_palette_ignores_the_popup_region_of_the_main_window() {
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 120.0));
    windows.child_info(ViewportInfo { focused: Some(true), inner_rect: Some(place), ..ViewportInfo::default() });
    let below = Rect::from_min_max(Pos2::new(0.0, 300.0), MAIN.to_pos2());
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            let contained = |scope: &mut Overrides| {
                scope.values.set(PopupRegion::new(Some(below)));
            };
            let menu = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                let add = Button::new("Add").show(ui);
                Menu::new("Add menu").opened_by(&add, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::new("Group").show(ui);
                });
            };
            with_env(ui, contained, |ui| Floating::palette().show(ui, menu));
        })
    };
    let palette = (0..4).find_map(|_| Palette::window_of(&frame(), "Add")).expect("the palette shows its button");
    windows.focus(palette);
    let add = Palette::at(&frame(), palette, "Add");
    for event in [moved(add), press(add), release(add)] {
        windows.send(palette, vec![event]);
        frame();
    }
    for _ in 0..PAST_THE_WAIT {
        frame();
    }
    let out = frame();
    let row = Palette::text(&out, palette, "Group").expect("the menu shows in the palette");
    assert!(place.contains_rect(row), "the menu's row is inside the palette: {row:?}");
}

/// A submenu that opens from a palette's menu and has more rows than fit under its row is as tall as the room around the
/// palette and stands inside it, though the window of the menu it opens from is short and may set a popup region.
#[trial]
fn a_long_submenu_of_a_palettes_menu_takes_the_height_of_the_screen() {
    let rows =
        |out: &Out, window: ViewportId| (0..60).filter_map(|at| Palette::text(out, window, &format!("Kind {at}"))).fold(Rect::NOTHING, Rect::union);
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        for (top, region) in [(40.0, false), (440.0, false), (40.0, true), (440.0, true)] {
            let (palette, object) = Palette::with_object_of(os, 6, top, region);
            palette.hide_rows.set(60);
            let hide = palette.open_hide(object);
            let out = palette.run(PAST_THE_WAIT);
            let shown = rows(&out, hide);
            assert!(shown.height() > 0.8 * MAIN.y, "{os:?}, palette at {top}, region {region}: the rows take {shown:?}");
            let window = palette.windows.facts(hide).inner_rect.expect("the submenu's window is placed");
            assert!(
                Rect::from_min_size(Pos2::ZERO, MAIN).contains_rect(window),
                "{os:?}, palette at {top}, region {region}: the submenu is at {window:?}"
            );
        }
    }
}

/// The window of a rounded menu opened in a palette is filled up to its corners on Windows, where an unpainted part of a
/// window is black. Elsewhere the corners stay clear.
#[trial]
fn a_menu_of_a_palette_leaves_no_corner_of_its_window_unpainted_on_windows() {
    for (os, filled) in [(Os::Windows, true), (Os::Linux, false), (Os::Mac, false)] {
        let (palette, object) = Palette::with_object_open(os);
        palette.windows.root_env(rounded_root());
        assert_eq!(fills_corners(&palette.windows, &palette.run(4), object), filled, "{os:?}");
    }
}

/// The wheel moves the row of a submenu that has just opened out of its menu's view, while the system is still giving
/// the submenu's window the focus. The submenu closes, the window of its menu asks for the focus back, and the menus stay
/// open, though no window of the app has the focus for some frames. The wheel then still scrolls the menu.
#[trial]
fn the_wheel_past_a_submenu_that_just_opened_leaves_its_menus_open() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let (palette, object) = Palette::with_object_open(os);
        let hide = palette.open_hide(object);
        let closing = palette.until_closed(object, hide, vec![wheel(-400.0)]);
        // The system gave the closed window the focus after the last pass that showed it.
        palette.windows.focus(hide);
        for frame in 0..3 {
            let out = palette.frame();
            assert!(Palette::shows(&out, object), "{os:?}: the menu stays open in frame {frame} with the focus on its way back");
        }
        assert!(Palette::asks_for_focus(&closing, object), "{os:?}: the menu's window asks for the focus back");
        palette.windows.focus(object);
        let out = palette.run(PAST_THE_WAIT);
        assert!(Palette::window_of(&out, "Object").is_some(), "{os:?}: the first menu stays open");
        assert!(Palette::text(&out, object, "Hide").is_none(), "{os:?}: premise: the row is out of view");
        palette.windows.send(object, vec![wheel(400.0)]);
        let out = palette.run(PAST_THE_WAIT);
        assert!(Palette::text(&out, object, "Hide").is_some(), "{os:?}: the wheel still scrolls the menu");
    }
}

/// A submenu that closes without the focus leaves the focus alone when the main window has it, when it stayed with the
/// menu's window past the wait for it, and when the user went to another app, whether the system tells the app so or the
/// submenu's window lost a focus it had.
#[trial]
fn a_submenu_without_the_focus_takes_none_from_another_window() {
    let elsewhere = ViewportId::from_hash_of("no palette or menu");
    let asked_after = |before: &dyn Fn(&Palette, ViewportId)| {
        let (palette, object) = Palette::with_object_open(Os::Mac);
        let hide = palette.open_hide(object);
        before(&palette, hide);
        let closing = palette.until_closed(object, hide, vec![wheel(-400.0)]);
        closing.commands.iter().filter(|(_, command)| *command == ViewportCommand::Focus).count()
    };
    let main_window = |palette: &Palette, _: ViewportId| {
        palette.windows.focus(elsewhere);
        palette.main_focused(true);
    };
    assert_eq!(asked_after(&main_window), 0, "the main window keeps the focus");
    let past_the_wait = |palette: &Palette, _: ViewportId| {
        palette.run(PAST_THE_WAIT);
    };
    assert_eq!(asked_after(&past_the_wait), 0, "the menu's window has kept the focus");
    let other_app = |palette: &Palette, _: ViewportId| {
        palette.windows.focus(elsewhere);
        palette.system.set_app_active(Some(false));
    };
    assert_eq!(asked_after(&other_app), 0, "the other app keeps the focus");
    let had_and_lost = |palette: &Palette, hide: ViewportId| {
        palette.windows.focus(hide);
        palette.run(1);
        palette.windows.focus(elsewhere);
    };
    assert_eq!(asked_after(&had_and_lost), 0, "the focus stays where it went from the submenu");
}

/// A press on the open row of the first menu closes the submenu that has just opened from the second one. The focus goes
/// to the pressed menu, and the second one does not ask for it.
#[trial]
fn a_press_in_another_menu_keeps_the_focus_there() {
    let (palette, object) = Palette::with_object_open(Os::Windows);
    let hide = palette.open_hide(object);
    let out = palette.frame();
    let first = Palette::window_of(&out, "Object").expect("the first menu is open");
    let row = Palette::at(&out, first, "Object");
    palette.windows.send(first, vec![moved(row), press(row)]);
    let closing = palette.until_closed(object, hide, vec![]);
    assert!(Palette::shows(&closing, object), "premise: the second menu stays open");
    assert!(!Palette::asks_for_focus(&closing, object), "the pressed menu keeps the focus");
}

/// The app disables the row of a submenu that has just opened, which closes the submenu. The menu's window asks for the
/// focus back. While a modal in the main window blocks the menu, the main window asks for it instead. A minimized main
/// window does not ask, because the focus would restore it, and neither does the menu of a palette it hides: macOS keeps
/// the palettes of a minimized main window on the screen.
#[trial]
fn the_modal_that_blocks_a_menu_gets_the_focus_of_its_closed_submenu() {
    let (menu, main) = (true, true);
    for (os, modal, minimized, asking) in [
        (Os::Windows, false, false, (menu, !main)),
        (Os::Windows, true, false, (!menu, main)),
        (Os::Windows, false, true, (!menu, !main)),
        (Os::Windows, true, true, (!menu, !main)),
        (Os::Mac, false, true, (menu, !main)),
        (Os::Mac, true, true, (!menu, !main)),
    ] {
        let case = format!("{os:?}, modal: {modal}, minimized: {minimized}");
        let (palette, object) = Palette::with_object_open(os);
        let hide = palette.open_hide(object);
        palette.windows.app_modal(modal.then_some(ViewportId::ROOT));
        assert!(Palette::shows(&palette.run(2), hide), "premise: {case}: the submenu is open");
        if minimized {
            palette.windows.root_info(ViewportInfo { focused: Some(false), minimized: Some(true), ..ViewportInfo::default() });
        }
        palette.hide_enabled.set(false);
        let closing = palette.until_closed(object, hide, vec![]);
        assert!(Palette::shows(&closing, object), "premise: {case}: the menu stays open");
        let asks = (Palette::asks_for_focus(&closing, object), Palette::asks_for_focus(&closing, ViewportId::ROOT));
        assert_eq!(asks, asking, "{case}: whether the menu's window and the main window ask for the focus");
    }
}

/// The modal over the menu shows in a window the app opened with egui itself. As the submenu closes, that window asks for
/// the focus, but not while its builder names the minimized main window as its owner on Windows, which hides it.
#[trial]
fn a_modal_window_whose_builder_names_a_minimized_owner_gets_no_focus_of_a_closed_submenu() {
    for (os, owned, minimized, asks) in
        [(Os::Windows, true, true, false), (Os::Windows, true, false, true), (Os::Windows, false, true, true), (Os::Mac, true, true, true)]
    {
        let case = format!("{os:?}, owned: {owned}, minimized: {minimized}");
        let (palette, object) = Palette::with_object_open(os);
        let hide = palette.open_hide(object);
        let builder = ViewportBuilder::default().with_title("dialog");
        *palette.dialog.borrow_mut() = Some(if owned { builder.with_owner(ViewportId::ROOT) } else { builder });
        palette.windows.app_modal(Some(Palette::dialog()));
        assert!(Palette::shows(&palette.run(2), hide), "premise: {case}: the submenu is open");
        if minimized {
            palette.windows.root_info(ViewportInfo { focused: Some(false), minimized: Some(true), ..ViewportInfo::default() });
        }
        palette.hide_enabled.set(false);
        let closing = palette.until_closed(object, hide, vec![]);
        assert!(Palette::shows(&closing, object), "premise: {case}: the menu stays open");
        assert_eq!(Palette::asks_for_focus(&closing, Palette::dialog()), asks, "{case}: whether the modal's window asks for the focus");
        assert!(!Palette::asks_for_focus(&closing, object), "{case}: the blocked menu's window asks for none");
    }
}

/// A native dialog opens as the app disables the row of a submenu that has just opened, which closes the submenu. Neither
/// the menu's window nor the window of a modal over the menu asks for the focus: it would take the focus from the dialog.
#[trial]
fn a_native_dialog_keeps_the_focus_of_a_closed_submenu() {
    for modal in [false, true] {
        let (palette, object) = Palette::with_object_open(Os::Windows);
        let hide = palette.open_hide(object);
        palette.windows.app_modal(modal.then_some(ViewportId::ROOT));
        assert!(Palette::shows(&palette.run(2), hide), "premise: modal: {modal}: the submenu is open");
        palette.windows.external_modal(true);
        palette.hide_enabled.set(false);
        let closing = palette.until_closed(object, hide, vec![]);
        assert!(Palette::shows(&closing, object), "premise: modal: {modal}: the menu stays open");
        assert!(!Palette::asks_for_focus(&closing, object), "modal: {modal}: the menu's window leaves the focus to the dialog");
        assert!(!Palette::asks_for_focus(&closing, ViewportId::ROOT), "modal: {modal}: the main window leaves the focus to the dialog");
    }
}

/// A submenu closes while its window still reports the focus and the system reports the app inactive: another app may have
/// the focus, and no window asks for it. Nor does one when the system still reported the app active as the main window's
/// pass began, and the user left it in that pass. A submenu fades out before its window closes on Linux and macOS, and not
/// on Windows.
#[trial]
fn a_closed_submenu_that_reports_the_focus_takes_none_from_another_app() {
    for (os, in_pass) in [Os::Windows, Os::Linux, Os::Mac].into_iter().flat_map(|os| [(os, false), (os, true)]) {
        let case = format!("{os:?}, the user leaves in the pass: {in_pass}");
        let (palette, object) = Palette::with_object_open(os);
        let hide = palette.open_hide(object);
        palette.windows.focus(hide);
        assert!(Palette::shows(&palette.run(2), hide), "premise: {case}: the submenu is open");
        palette.leaves.set(in_pass);
        palette.hide_enabled.set(false);
        let frame = || {
            palette.system.set_app_active(Some(in_pass));
            palette.frame()
        };
        let mut frames = vec![frame()];
        while frames.len() < PAST_THE_WAIT && frames.last().is_some_and(|out| Palette::shows(out, hide)) {
            frames.push(frame());
        }
        assert!(frames.last().is_some_and(|out| !Palette::shows(out, hide)), "premise: {case}: the submenu closed");
        frames.extend((0..3).map(|_| frame()));
        let asked = frames.iter().flat_map(|out| &out.commands).filter(|(_, command)| *command == ViewportCommand::Focus).count();
        assert_eq!(asked, 0, "{case}: how many windows ask for the focus");
    }
}

/// A submenu closes while its window still reports the focus. The window of its menu asks for the focus back, but not while
/// a native dialog is open, and not while a minimized main window hides the menu's palette, as on Windows.
#[trial]
fn a_closed_submenu_that_reports_the_focus_gives_none_to_a_menu_behind_a_dialog_or_hidden() {
    for (os, dialog, minimized, asks) in [
        (Os::Windows, false, false, true),
        (Os::Windows, true, false, false),
        (Os::Windows, false, true, false),
        (Os::Mac, true, false, false),
        (Os::Mac, false, true, true),
    ] {
        let case = format!("{os:?}, dialog: {dialog}, minimized: {minimized}");
        let (palette, object) = Palette::with_object_open(os);
        let hide = palette.open_hide(object);
        palette.windows.focus(hide);
        assert!(Palette::shows(&palette.run(2), hide), "premise: {case}: the submenu is open");
        palette.windows.external_modal(dialog);
        if minimized {
            palette.windows.root_info(ViewportInfo { focused: Some(false), minimized: Some(true), ..ViewportInfo::default() });
        }
        palette.hide_enabled.set(false);
        let closing = palette.until_closed(object, hide, vec![]);
        assert!(Palette::shows(&closing, object), "premise: {case}: the menu stays open");
        assert_eq!(Palette::asks_for_focus(&closing, object), asks, "{case}: whether the menu's window asks for the focus");
        let other = closing.commands.iter().find(|(window, command)| *window != object && *command == ViewportCommand::Focus);
        assert_eq!(other, None, "{case}: no other window asks for the focus");
    }
}

/// Moving from the row of a submenu that has just opened to the row of another leaves the focus to the second one's
/// window, which is taking it.
#[trial]
fn a_submenu_that_replaces_another_keeps_the_focus_it_is_taking() {
    let (palette, object) = Palette::with_object_open(Os::Windows);
    let hide = palette.open_hide(object);
    let lock = Palette::at(&palette.frame(), object, "Lock");
    let closing = palette.until_closed(object, hide, vec![moved(lock)]);
    assert!(Palette::window_of(&closing, "Layers").is_some(), "premise: the second submenu opens as the first closes");
    assert!(!Palette::asks_for_focus(&closing, object), "the menu's window leaves the focus to the second submenu");
}

/// The wheel closes a submenu whose window has the focus. The system first gives the focus to the main window, takes it
/// back, and only then gives it to the window of the submenu's menu. The menus stay open through the frames in which no
/// window has the focus. When it never comes, the app is away and the menus close; once it came, they close as soon as it
/// leaves.
#[trial]
fn the_menus_stay_open_while_the_focus_of_a_closed_submenu_settles() {
    let elsewhere = ViewportId::from_hash_of("no palette or menu");
    for arrives in [true, false] {
        let (palette, object) = Palette::with_object_open(Os::Windows);
        let hide = palette.open_hide(object);
        palette.windows.focus(hide);
        palette.run(PAST_THE_WAIT);
        let closing = palette.until_closed(object, hide, vec![wheel(-400.0)]);
        assert!(Palette::asks_for_focus(&closing, object), "the menu's window asks for the focus back");
        palette.windows.focus(elsewhere);
        palette.main_focused(true);
        palette.run(1);
        palette.main_focused(false);
        for frame in 0..3 {
            let out = palette.frame();
            assert!(Palette::shows(&out, object), "the menu stays open in frame {frame} while no window has the focus");
        }
        let away_for = if arrives {
            palette.windows.focus(object);
            assert!(Palette::shows(&palette.run(2), object), "the menu stays open with the focus back");
            palette.windows.focus(elsewhere);
            // Well within the wait, which the menu's report of the focus ended.
            4
        } else {
            PAST_THE_WAIT
        };
        assert!(!Palette::shows(&palette.run(away_for), object), "focus came back: {arrives}: the menu closes once the app is away");
    }
}
