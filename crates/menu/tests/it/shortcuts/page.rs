//! `ShortcutsPage`: the dialog's table as a live page that reports each edit to its host and never makes it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_host::target::Os;
use craft_keymap::{Binding, CommandRef, Keymap, Overrides, Platform, Policy};
use craft_menu::shortcuts::{Area, BindingEdit, DialogState, Options, ShortcutEdit, ShortcutsPage};
use craft_ui::testing::input::key_reached;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

use super::fixture;

/// What the page shows over, and what each pass saw.
struct Shared {
    km: Keymap,
    state: DialogState,
    options: Options,
    /// The host shows the page this pass.
    shown: bool,
    /// Each pass that showed the page: its frame and the edits it reported.
    passes: Vec<(u64, Vec<ShortcutEdit>)>,
    /// The passes that reported Reset All.
    resets: usize,
    /// Runs of the app's handler for `M` (the Marquee tools' key): a press of it reached the app's dispatcher.
    marquee_runs: usize,
}

/// The page over the fixture catalog, shown one pass per frame, with the app's dispatcher after it.
struct PageRig {
    fixture: Fixture,
    shared: Rc<RefCell<Shared>>,
    /// The next frame runs a second pass.
    rerun: Rc<Cell<bool>>,
}

impl PageRig {
    fn new(km: Keymap) -> PageRig {
        let shared = Rc::new(RefCell::new(Shared {
            km,
            state: DialogState::new(),
            options: fixture::options(),
            shown: true,
            passes: Vec::new(),
            resets: 0,
            marquee_runs: 0,
        }));
        let rerun = Rc::new(Cell::new(false));
        let (pass, again) = (Rc::clone(&shared), Rc::clone(&rerun));
        let mut fixture = Fixture::new(move |ui| {
            let mut guard = pass.borrow_mut();
            let Shared { km, state, options, shown, passes, resets, marquee_runs } = &mut *guard;
            if *shown {
                let out = ShortcutsPage::new(km).options(options).automation_key("shortcuts").show(ui, state);
                passes.push((ui.ctx().cumulative_frame_nr(), out.edits));
                *resets += usize::from(out.reset_all);
            }
            if key_reached(ui.ctx(), Key::M) {
                *marquee_runs += 1;
            }
            if again.take() {
                ui.ctx().request_discard("trial: a second pass in the frame");
            }
        });
        fixture.os(Os::Windows).room(egui::vec2(1000.0, 700.0));
        fixture.settle();
        PageRig { fixture, shared, rerun }
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("no control labelled {label:?}"));
        self.fixture.click(&target);
        self.fixture.settle();
    }

    fn press(&mut self, key: Key) {
        self.fixture.key(key, Modifiers::NONE);
        self.fixture.settle();
    }

    /// Every edit the page reported so far, in order.
    fn edits(&self) -> Vec<ShortcutEdit> {
        self.shared.borrow().passes.iter().flat_map(|(_, edits)| edits.iter().cloned()).collect()
    }

    fn recording(&self) -> bool {
        self.shared.borrow().state.is_recording()
    }

    fn overrides(&self) -> Overrides {
        self.shared.borrow().km.overrides().clone()
    }

    fn bindings(&self, command: &CommandRef) -> Vec<Binding> {
        self.shared.borrow().km.bindings(command)
    }
}

/// One short chord used to set the column width even after its longer prompt replaced it.
#[trial]
fn a_filtered_shortcut_cell_gives_the_recorder_the_same_room_as_the_full_list() {
    let width = |filtered: bool| {
        let mut rig = PageRig::new(fixture::keymap(Platform::Windows));
        rig.shared.borrow_mut().options.bindings_per_command = 1;
        rig.fixture.settle();
        if filtered {
            rig.click("Search:");
            rig.fixture.type_text("Loop");
            rig.fixture.settle();
        }
        rig.click("Loop: L");
        let recorder = rig.fixture.by_label("Loop: press keys").expect("the open recorder");
        assert_eq!(rig.fixture.tree().focused_key(), recorder.node);
        let width = recorder.rect.width();
        rig.press(Key::M);
        assert!(matches!(rig.edits().as_slice(), [edit] if matches!(&edit.to, BindingEdit::Set { old: Some(_), .. })));
        width
    };
    let full = width(false);
    let filtered = width(true);
    assert!((full - filtered).abs() < 1.0, "the prompt took {full} points before filtering and {filtered} after");
}

/// A page has no Show control, so it stays on its area while the app's rule hides every command there, and lists them
/// again when the rule lets them in.
#[trial]
fn a_page_stays_on_its_area_while_the_area_lists_nothing() {
    thread_local!(static HIDDEN: Cell<bool> = const { Cell::new(false) });
    HIDDEN.set(false);
    let mut rig = PageRig::new(fixture::keymap(Platform::Windows));
    {
        let mut shared = rig.shared.borrow_mut();
        shared.options.own_areas = true;
        shared.options.areas =
            vec![Area::new("panels", "Panels", |def| !def.scope.is_app() && !HIDDEN.get()), Area::new("menus", "Menus", |def| !def.paths.is_empty())];
        shared.state = DialogState::new();
    }
    rig.fixture.settle();
    let listed = |rig: &PageRig, label: &str| rig.fixture.by_label(label).is_some();
    assert!(listed(&rig, "Loop: L") && !listed(&rig, "Save: Ctrl+S"), "the page opens on the first area");
    HIDDEN.set(true);
    rig.fixture.settle();
    assert!(!listed(&rig, "Loop: L") && !listed(&rig, "Save: Ctrl+S"), "the area lists nothing, and no other area shows");
    HIDDEN.set(false);
    rig.fixture.settle();
    assert!(listed(&rig, "Loop: L"), "the area's command is back");
}

/// A page that opened while no area had a command has no area to stay on: it takes the first one that gets a command.
#[trial]
fn a_page_opened_on_no_area_takes_the_first_one() {
    thread_local!(static LISTED: Cell<bool> = const { Cell::new(false) });
    LISTED.set(false);
    let mut rig = PageRig::new(fixture::keymap(Platform::Windows));
    {
        let mut shared = rig.shared.borrow_mut();
        shared.options.own_areas = true;
        shared.options.areas = vec![Area::new("panels", "Panels", |def| !def.scope.is_app() && LISTED.get())];
        shared.state = DialogState::new();
    }
    rig.fixture.settle();
    LISTED.set(true);
    rig.fixture.settle();
    assert!(rig.fixture.by_label("Loop: L").is_some(), "the area's command shows");
    assert!(rig.fixture.by_label("Save: Ctrl+S").is_none(), "and no command of another area");
}

#[trial]
fn a_recorded_chord_is_reported_once_and_runs_no_command() {
    let save = CommandRef::from("file.save");
    let mut km = fixture::keymap(Platform::Windows);
    // An override, so Reset All has something to reset.
    km.set_bindings(&CommandRef::from("file.export"), vec![Binding::parse("F2").unwrap()], Policy::Keep).unwrap();
    let mut rig = PageRig::new(km);
    let overrides = rig.overrides();
    let save_keys = rig.bindings(&save);

    // M, the Marquee tools' key, pressed into Save's cell in a frame that runs two passes.
    rig.click("Save: Ctrl+S");
    assert!(rig.recording(), "a press on the cell records");
    rig.rerun.set(true);
    rig.press(Key::M);
    let edits = rig.edits();
    assert_eq!(edits.len(), 1, "one recording, one edit: {edits:?}");
    assert_eq!(edits[0].command, save);
    assert!(
        matches!(&edits[0].to, BindingEdit::Set { old: Some(old), to, .. } if save_keys.contains(old) && !save_keys.contains(to)),
        "the edit replaces the chip recorded over with the new chord: {:?}",
        edits[0].to
    );
    {
        let shared = rig.shared.borrow();
        let frame = shared.passes.iter().find(|(_, edits)| !edits.is_empty()).map(|(frame, _)| *frame).unwrap();
        assert!(shared.passes.iter().filter(|(at, _)| *at == frame).count() >= 2, "the frame of the press ran a second pass");
        assert_eq!(shared.marquee_runs, 0, "the recorder took the chord: the app's dispatcher never saw it");
    }
    assert!(!rig.recording(), "the recording ended with the chord");
    assert_eq!(rig.overrides(), overrides, "the page reports and never edits the keymap");
    assert_eq!(rig.bindings(&save), save_keys);

    // Bare Escape cancels a recording and reports nothing.
    rig.click("Save: Ctrl+S");
    rig.press(Key::Escape);
    assert!(!rig.recording(), "Escape ends the recording");
    assert_eq!(rig.edits().len(), 1, "a cancelled recording reports nothing");

    // Reset All reports at once, with no question first.
    rig.click("Reset All");
    assert_eq!(rig.shared.borrow().resets, 1, "Reset All is reported in the pass it was pressed");
    assert_eq!(rig.overrides(), overrides, "the host resets the keymap, not the page");

    // A recording open when the page went away is gone when it appears again.
    rig.click("Save: Ctrl+S");
    assert!(rig.recording());
    rig.shared.borrow_mut().shown = false;
    rig.fixture.idle(2);
    rig.shared.borrow_mut().shown = true;
    rig.fixture.settle();
    assert!(!rig.recording(), "the page that appears again records nothing");
    assert_eq!(rig.edits().len(), 1, "ending the recording reports nothing");
    assert_eq!(rig.overrides(), overrides);
}
