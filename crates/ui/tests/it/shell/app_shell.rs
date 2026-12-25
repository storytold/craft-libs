//! The app shell's own rules: the reveal state machine and the files dropped on the window.

use craft_i18n::Direction;
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::shell::{AppShell, AppShellOutput, ScreenMode, Slot};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use egui::{Event, Pos2, Ui, pos2};
use std::cell::{Cell, RefCell};

const CENTER: Pos2 = pos2(400.0, 300.0);
/// Inside the start strip, away from the top one: Full Screen reveals from the start and end edges only.
const START_STRIP: Pos2 = pos2(1.0, 300.0);

/// One window of a shell with a revealing slot on the top, start and end edges and a status bar that never
/// reveals, driven by the pointer and keys as a user would.
struct Window {
    frames: Frames,
    mode: Cell<ScreenMode>,
    shown: RefCell<Option<AppShellOutput>>,
}

impl Window {
    /// A window in `mode`, its canvas focused so that Tab and F reach the shell.
    fn new(mode: ScreenMode, direction: Direction) -> Self {
        let mut frames = Frames::new();
        let mut root = RootEnv::default();
        root.tab_toggles_chrome = true;
        root.direction = direction;
        frames.root(root);
        let mut window = Window { frames, mode: Cell::new(mode), shown: RefCell::new(None) };
        window.pass(Vec::new());
        window.pass(Vec::new());
        window.pass(vec![moved(CENTER)]);
        window.pass(vec![press(CENTER)]);
        window.pass(vec![release(CENTER)]);
        window
    }

    fn pass(&mut self, events: Vec<Event>) {
        let mut show = |ui: &mut Ui| {
            let mut mode = self.mode.get();
            let out = AppShell::new(WindowKey::main())
                .screen_mode(Bind::bound(&mut mode))
                .title(
                    Slot::new("title").reveal(),
                    |_| None,
                    |ui, _, _| {
                        Text::new("Title").show(ui);
                    },
                )
                .start(
                    Slot::new("tools").reveal(),
                    |_| None,
                    |ui, _, _| {
                        Text::new("Tools").show(ui);
                    },
                )
                .end(
                    Slot::new("inspector").reveal(),
                    |_| None,
                    |ui, _, _| {
                        Text::new("Inspector").show(ui);
                    },
                )
                .bottom(
                    Slot::new("status"),
                    |_| None,
                    |ui, _, _| {
                        Text::new("Status").show(ui);
                    },
                )
                .body(|ui, _, _| {
                    Canvas::new("Document").show(ui, |_, _| ());
                })
                .show(ui, &mut ());
            self.mode.set(mode);
            *self.shown.borrow_mut() = Some(out);
        };
        self.frames.frame(events, &mut show);
    }

    /// The keys of the slots the last pass showed.
    fn slots(&self) -> Vec<&'static str> {
        self.shown.borrow().as_ref().expect("a pass ran").regions.slots.iter().map(|(key, _)| *key).collect()
    }
}

#[trial]
fn a_held_button_freezes_the_edge_reveal() {
    let mut window = Window::new(ScreenMode::FullScreen, Direction::Ltr);
    window.pass(vec![moved(START_STRIP)]);
    window.pass(vec![press(START_STRIP)]);
    window.pass(vec![moved(CENTER)]);
    assert_eq!(window.slots(), ["tools"], "frozen: the reveal does not end while the button is held");
    window.pass(vec![release(CENTER)]);
    window.pass(Vec::new());
    assert!(window.slots().is_empty(), "the reveal ends once the button is up and the pointer is away");

    let mut window = Window::new(ScreenMode::FullScreen, Direction::Ltr);
    window.pass(vec![moved(CENTER)]);
    window.pass(vec![press(CENTER)]);
    window.pass(vec![moved(START_STRIP)]);
    assert!(window.slots().is_empty(), "frozen: the reveal does not start while the button is held");
}

/// What a file is called: its name, or the path the OS gave for it.
fn file_name(file: &craft_ui::contract::OsFile) -> String {
    if file.name.is_empty() { file.path.as_ref().map(|path| path.display().to_string()).unwrap_or_default() } else { file.name.clone() }
}

/// Files from the OS hover over `at`, then drop there.
fn drop_files_at(frames: &mut Frames, name: &str, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.hover_files(&[name]);
    frames.frame(vec![moved(at)], &mut *show);
    frames.idle(1, &mut *show);
    frames.drop_files(&[name]);
    frames.frame(vec![moved(at)], &mut *show);
    frames.idle(1, &mut *show);
}

/// A file dropped on the bare body of the window reaches the shell's `dropped_files`; one dropped on a target that takes
/// files (a document tab strip) goes to that target and not to the shell as well.
#[trial]
fn a_file_dropped_where_no_target_takes_it_reaches_the_shell_and_one_a_target_takes_does_not() {
    use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
    let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
    let shell_files = RefCell::new(Vec::new());
    let strip_files = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let out = AppShell::new(WindowKey::main())
            .body(|ui, _, _| {
                let strip = DocumentTabs::new("Documents", &tabs).selected(0).takes_files(true).show(ui);
                for event in strip.events {
                    if let DocumentTabsEvent::FilesDropped { files, .. } = event {
                        strip_files.borrow_mut().extend(files.iter().map(file_name));
                    }
                }
            })
            .show(ui, &mut ());
        shell_files.borrow_mut().extend(out.dropped_files.iter().map(file_name));
    };
    frames.idle(2, &mut show);
    let tree = frames.tree();
    let tab = tree
        .with_role(Role::TAB)
        .into_iter()
        .find(|key| tree.name_of(*key) == Some("Two"))
        .and_then(|key| tree.bounds_of(key))
        .expect("the tab's node");
    assert!(!tab.contains(CENTER), "the bare body point lies off the tab strip");

    drop_files_at(&mut frames, "song.wav", CENTER, &mut show);
    assert_eq!(*shell_files.borrow(), ["song.wav"], "a drop on the bare body reaches the shell once");
    assert!(strip_files.borrow().is_empty(), "the strip does not take a drop off it: {:?}", strip_files.borrow());

    shell_files.borrow_mut().clear();
    drop_files_at(&mut frames, "take.wav", tab.center(), &mut show);
    assert_eq!(*strip_files.borrow(), ["take.wav"], "the strip takes the drop over it");
    assert!(shell_files.borrow().is_empty(), "a drop a target took does not reach the shell: {:?}", shell_files.borrow());
}
