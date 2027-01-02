//! How a picker reports a pick and records the recent families from arrow and wheel steps in its closed field.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{GESTURE_GAP, PartKey};
use craft_font_manager::picker::{FontFilters, FontPick, FontPicker, FontPickerKind, FontPickerSettings, FontScript, HostFontGroup, HostFontRow};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Overlay, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{WheelScope, with_env};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::memory::sub;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release, secondary, wheel_lines};
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Event, Key, Modifiers, Pos2};

use super::picker::{catalog_of, classified_face};

/// The installed families, in list order.
const LISTED: [&str; 7] = ["Alder", "Birch", "Cedar", "Dogwood", "Elm", "Fir", "Ginkgo"];

/// The key of the host's row, which lists above the families.
const HOST_ROW: &str = "load";

/// The family of the app's text, the key of the host row that the app shows in the field instead, the picker's remembered
/// state, the filters of a picker that has some, and every pick the picker reported: the family or the key of the host
/// row, and how it was picked. While `hidden`, the app shows neither the picker nor the button.
struct App {
    hidden: bool,
    family: String,
    host: Option<String>,
    settings: FontPickerSettings,
    filters: Option<FontFilters>,
    picks: Vec<(String, Option<FontPick>)>,
}

impl App {
    fn recent(&self) -> Vec<&str> {
        self.settings.recent.iter().map(String::as_str).collect()
    }

    fn take_picks(&mut self) -> Vec<(String, Option<FontPick>)> {
        std::mem::take(&mut self.picks)
    }
}

/// A closed picker on the first family with one recent family, a host row above the families, and a button after the
/// field. The app writes the picked families back itself when `given`, and binds its value otherwise.
fn rig(given: bool) -> (Fixture, Rc<RefCell<App>>) {
    rig_in(WheelScope::Plain, given)
}

/// [`rig`] in a scope whose value controls take the wheel as `wheel` says.
fn rig_in(wheel: WheelScope, given: bool) -> (Fixture, Rc<RefCell<App>>) {
    let faces: Vec<Vec<u8>> = LISTED.iter().map(|family| classified_face(family, "Regular", 400, [0; 10])).collect();
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let mut settings = FontPickerSettings::default();
    settings.recent = vec!["Older".to_owned()];
    let app = App { hidden: false, family: LISTED[0].to_owned(), host: None, settings, filters: None, picks: Vec::new() };
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let mut fx = Fixture::new(move |ui| {
        ui.horizontal(|ui| {
            let mut app = shown.borrow_mut();
            let App { hidden, family, host, settings, filters, picks } = &mut *app;
            if *hidden {
                return;
            }
            let bind = if given { Bind::given(family.clone()) } else { Bind::bound(family) };
            let rows = [HostFontRow::action(HOST_ROW, "Load font file")];
            let groups = [HostFontGroup::new(None, &rows)];
            let mut picker = FontPicker::new("Font family", bind, &catalog).settings(Bind::bound(settings)).host(&groups);
            if let Some(key) = host {
                picker = picker.current_host(key.clone());
            }
            if let Some(filters) = filters {
                picker = picker.filters(Bind::bound(filters));
            }
            let out = with_env(ui, |set| set.wheel = Some(wheel), |ui| picker.show(ui));
            if out.picked.is_some() {
                *host = None;
            }
            let pick = out.picked.clone().or(out.host_picked);
            if pick.is_some() || out.picked_by.is_some() {
                picks.push((pick.unwrap_or_default(), out.picked_by));
            }
            if given && let Some(picked) = out.picked {
                app.family = picked;
            }
            Button::new("After the field").show(ui);
        });
    });
    fx.in_room(Room::Window);
    fx.settle();
    (fx, app)
}

fn focus(fx: &mut Fixture) {
    fx.key(Key::Tab, Modifiers::NONE).settle();
}

fn step(fx: &mut Fixture, key: Key) {
    fx.key(key, Modifiers::NONE).settle();
}

/// Turns the wheel one line down over the field and ends the gesture.
fn wheel_step(fx: &mut Fixture) {
    fx.frame(vec![wheel_lines(-1.0)]);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
}

/// Each arrow step takes the place of the step before it in the recent families, also in an app that writes the picked
/// family back itself. The step after the focus left the field and came back begins a new run, which keeps the family the
/// first one ended at.
#[trial]
fn a_run_of_arrow_steps_adds_the_family_it_ends_at() {
    for given in [false, true] {
        let (mut fx, app) = rig(given);
        focus(&mut fx);
        for family in &LISTED[1..4] {
            step(&mut fx, Key::ArrowDown);
            assert_eq!(app.borrow().family, *family, "given {given}: the arrow picks the next family");
            assert_eq!(app.borrow().recent(), [*family, "Older"], "given {given}: only the last step is recent");
        }
        fx.key(Key::Tab, Modifiers::NONE).settle();
        fx.key(Key::Tab, Modifiers::SHIFT).settle();
        step(&mut fx, Key::ArrowDown);
        assert_eq!(app.borrow().recent(), ["Elm", "Dogwood", "Older"], "given {given}: a new run keeps the family of the one before");
        step(&mut fx, Key::ArrowUp);
        assert_eq!(app.borrow().recent(), ["Dogwood", "Older"], "given {given}: a run back to a recent family lists it once");
    }
}

/// Wheel gestures and arrows that follow one another over a focused field are one run.
#[trial]
fn wheel_gestures_and_arrows_over_the_field_are_one_run() {
    let (mut fx, app) = rig(false);
    focus(&mut fx);
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field)]);
    for family in &LISTED[1..3] {
        wheel_step(&mut fx);
        assert_eq!(app.borrow().recent(), [*family, "Older"], "only the last gesture is recent");
    }
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Dogwood", "Older"], "the arrow goes on with the run");
    fx.frame(vec![Event::PointerGone]);
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Elm", "Older"], "the field keeps its run while it has the focus");
}

/// Wheel gestures over a field without the focus are one run until the pointer leaves the field.
#[trial]
fn a_field_without_the_focus_ends_its_run_when_the_pointer_leaves() {
    let (mut fx, app) = rig_in(WheelScope::Free, false);
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field)]).idle(2);
    for family in &LISTED[1..3] {
        wheel_step(&mut fx);
        assert_eq!(app.borrow().recent(), [*family, "Older"], "only the last gesture is recent");
    }
    fx.frame(vec![Event::PointerGone]).idle(2);
    fx.frame(vec![moved(field)]).idle(2);
    wheel_step(&mut fx);
    assert_eq!(app.borrow().recent(), ["Dogwood", "Cedar", "Older"], "a new run keeps the family of the one before");
}

/// The pointer leaves while the app shows no picker for one frame, and is over the field again when the picker returns. The
/// next gesture begins a new run.
#[trial]
fn a_field_that_was_hidden_while_the_pointer_left_ends_its_run() {
    let (mut fx, app) = rig_in(WheelScope::Free, false);
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field)]).idle(2);
    wheel_step(&mut fx);
    assert_eq!(app.borrow().recent(), ["Birch", "Older"]);
    app.borrow_mut().hidden = true;
    fx.frame(vec![Event::PointerGone]);
    assert!(fx.by_label("Font family").is_none(), "the picker is hidden");
    app.borrow_mut().hidden = false;
    fx.frame(vec![moved(field)]).idle(2);
    wheel_step(&mut fx);
    assert_eq!(app.borrow().recent(), ["Cedar", "Birch", "Older"], "a new run keeps the family of the one before");
}

/// A wheel gesture belongs to the run of the focused field it began over, also when the focus leaves the field before the
/// gesture ends. The next gesture, over the field without the focus, begins a new run.
#[trial]
fn the_focus_that_leaves_during_a_gesture_ends_the_run_with_it() {
    let (mut fx, app) = rig_in(WheelScope::Free, false);
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field), wheel_lines(-1.0)]);
    fx.key(Key::Tab, Modifiers::NONE);
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(app.borrow().family, "Cedar", "the gesture picks its family");
    assert_eq!(app.borrow().recent(), ["Cedar", "Older"], "in the run it began in");
    wheel_step(&mut fx);
    assert_eq!(app.borrow().recent(), ["Dogwood", "Cedar", "Older"], "the next gesture begins a new run");
}

/// The focus that leaves the field and comes back during a gesture ends the run with it too: the arrow key after the
/// gesture begins a new one.
#[trial]
fn focus_that_returns_during_a_gesture_starts_a_new_run_after_it() {
    let (mut fx, app) = rig_in(WheelScope::Free, false);
    focus(&mut fx);
    let focused = fx.focused_stop().expect("the focused field");
    step(&mut fx, Key::ArrowDown);
    app.borrow_mut().take_picks();
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field), wheel_lines(-1.0)]);
    fx.key(Key::Tab, Modifiers::NONE);
    assert_ne!(fx.focused_stop(), Some(focused), "focus leaves the field");
    fx.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(fx.focused_stop(), Some(focused), "focus returns to the field");
    assert!(app.borrow_mut().take_picks().is_empty(), "the gesture has yet to finish");
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(app.borrow().recent(), ["Cedar", "Older"], "the gesture finishes in the run it began in");
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Dogwood", "Cedar", "Older"], "the next arrow starts a new run");
}

/// The focus that comes to the field during a gesture ends the run with it too. The gesture belongs to the run without the
/// focus that it began in, and the arrow key that ends it begins a new one.
#[trial]
fn the_focus_that_comes_during_a_gesture_ends_the_run_with_it() {
    let (mut fx, app) = rig_in(WheelScope::Free, false);
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field)]).idle(2);
    wheel_step(&mut fx);
    fx.frame(vec![wheel_lines(-1.0)]);
    fx.key(Key::Tab, Modifiers::NONE);
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().family, "Dogwood", "the gesture and the arrow each step one family");
    assert_eq!(app.borrow().recent(), ["Dogwood", "Cedar", "Older"], "the gesture goes on with its run and the arrow does not");
}

/// The notches of a gesture wait for font information. The first one turns against the end of the list and steps nothing,
/// and the focus comes to the field before the one that steps. So the gesture begins a new run.
#[trial]
fn a_waiting_gesture_counts_from_its_first_step() {
    let (mut fx, app) = rig_in(WheelScope::Free, false);
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build();
    fx.host(Arc::new(host));
    app.borrow_mut().family = "Fir".to_owned();
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field)]).idle(2);
    wheel_step(&mut fx);
    assert_eq!(app.borrow().family, "Ginkgo");
    assert_eq!(app.borrow().recent(), ["Ginkgo", "Older"]);

    let mut filters = FontFilters::default();
    filters.script = Some(FontScript::Latin);
    app.borrow_mut().filters = Some(filters);
    fx.frame(vec![wheel_lines(-1.0)]);
    assert!(jobs.waiting() > 0, "the notch at the end waits on font information");
    fx.key(Key::Tab, Modifiers::NONE);
    fx.frame(vec![wheel_lines(1.0)]);
    assert_eq!(app.borrow().family, "Ginkgo", "the reverse notch still waits");
    app.borrow_mut().filters = None;
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(app.borrow().recent(), ["Fir", "Ginkgo", "Older"], "the family of the run before stays");
}

/// A family that another view adds to the recent families between two steps stays there, and so does the family of the
/// step before it.
#[trial]
fn a_step_keeps_the_recent_families_that_others_add() {
    let (mut fx, app) = rig(false);
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    app.borrow_mut().settings.note_recent("Ginkgo");
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Cedar", "Ginkgo", "Birch", "Older"]);
}

/// A host row that the app shows in the field ends the run, though the family stays. The step from that row begins a new
/// one.
#[trial]
fn a_host_row_the_app_sets_ends_a_run_of_steps() {
    let (mut fx, app) = rig(false);
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    app.borrow_mut().host = Some(HOST_ROW.to_owned());
    fx.settle();
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Alder", "Birch", "Older"], "the family of the run before stays");
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Birch", "Older"], "the next step goes on with the new run");
}

/// So does a host row that the app sets while a wheel gesture is open. The gesture's family begins a new run.
#[trial]
fn a_host_row_the_app_sets_during_a_wheel_edit_ends_a_run_of_steps() {
    let (mut fx, app) = rig(false);
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Birch", "Older"]);
    app.borrow_mut().take_picks();
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field), wheel_lines(-1.0)]);
    assert!(app.borrow_mut().take_picks().is_empty(), "the wheel edit is still open");

    app.borrow_mut().host = Some(HOST_ROW.to_owned());
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(app.borrow_mut().take_picks(), [("Cedar".to_owned(), Some(FontPick::Step))], "the gesture ends");
    assert_eq!(app.borrow().recent(), ["Cedar", "Birch", "Older"], "the family of the run before stays");
}

/// A family the app sets, as for another selection, ends the run, also when the app then goes back to the family of the
/// run. So does a pick from the list. The family the steps ended at stays recent.
#[trial]
fn another_family_ends_a_run_of_steps() {
    let (mut fx, app) = rig(false);
    let sets = |fx: &mut Fixture, family: &str| {
        app.borrow_mut().family = family.to_owned();
        fx.settle();
    };
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    step(&mut fx, Key::ArrowDown);
    sets(&mut fx, "Elm");
    sets(&mut fx, "Cedar");
    step(&mut fx, Key::ArrowUp);
    assert_eq!(app.borrow().recent(), ["Birch", "Cedar", "Older"], "the app came back to the family of the run");
    sets(&mut fx, "Elm");
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Fir", "Birch", "Cedar", "Older"], "the app's own family begins a new run");

    fx.key(Key::ArrowDown, Modifiers::ALT).settle();
    let row = fx.by_label("Alder").expect("the row in the open list");
    fx.click(&row).settle();
    fx.frame(vec![Event::PointerGone]);
    assert_eq!(app.borrow().family, "Alder", "the row is picked");
    assert_eq!(app.borrow().recent(), ["Alder", "Fir", "Birch", "Cedar", "Older"], "the pick adds its own family");
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Birch", "Alder", "Fir", "Cedar", "Older"], "and the step after it begins a new run");
}

/// An app that takes a step back before the next frame ends the run, also when it then sets the family of the step again.
#[trial]
fn a_step_that_the_app_takes_back_at_once_ends_the_run() {
    let (mut fx, app) = rig(false);
    focus(&mut fx);
    fx.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE)]);
    assert_eq!(app.borrow().family, "Birch");
    app.borrow_mut().family = "Alder".to_owned();
    fx.frame(vec![key_release(Key::ArrowDown, Modifiers::NONE)]).settle();
    app.borrow_mut().family = "Birch".to_owned();
    fx.settle();
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Cedar", "Birch", "Older"], "the next step begins a new run");
}

/// A run of steps that ends at a host row adds no family, as a host row is none. The families that were recent before the
/// run come back, as many as the app's limit allows by then.
#[trial]
fn a_run_of_steps_onto_a_host_row_adds_no_family() {
    let (mut fx, app) = rig(false);
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    step(&mut fx, Key::ArrowUp);
    assert_eq!(app.borrow().recent(), ["Alder", "Older"]);
    app.borrow_mut().take_picks();
    step(&mut fx, Key::ArrowUp);
    assert_eq!(app.borrow_mut().take_picks(), [(HOST_ROW.to_owned(), Some(FontPick::Step))], "the step reaches the host row");
    assert_eq!(app.borrow().recent(), ["Older"], "the family the run passed is not recent");

    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Birch", "Older"]);
    fx.key(Key::ArrowDown, Modifiers::ALT).settle();
    let row = fx.by_label("Load font file").expect("the host row in the open list");
    fx.click(&row).settle();
    assert_eq!(app.borrow().recent(), ["Birch", "Older"], "a host row picked from the list leaves the run's family recent");

    app.borrow_mut().settings.recent = ["Older", "Oldest"].map(str::to_owned).to_vec();
    step(&mut fx, Key::ArrowUp);
    assert_eq!(app.borrow().recent(), ["Alder", "Older", "Oldest"]);
    app.borrow_mut().settings.recent_limit = 1;
    step(&mut fx, Key::ArrowUp);
    assert_eq!(app.borrow().recent(), ["Older"], "the app lowered its limit during the run");
}

/// A host pick during an open wheel edit leaves its run intact for the family the gesture commits.
#[trial]
fn a_host_pick_during_a_wheel_edit_keeps_the_run() {
    let (mut fx, app) = rig(false);
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow().recent(), ["Birch", "Older"]);
    app.borrow_mut().take_picks();
    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field), wheel_lines(1.0)]);
    assert!(app.borrow_mut().take_picks().is_empty(), "the first notch proposes a family");
    fx.frame(vec![wheel_lines(1.0)]);
    assert_eq!(app.borrow_mut().take_picks(), [(HOST_ROW.to_owned(), Some(FontPick::Step))], "the second notch reaches the host row");
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(app.borrow().recent(), ["Alder", "Older"], "the gesture's family takes Birch's place");
}

/// Escape that closes a dialog which keeps the typing commits an open wheel gesture. Its family is the pick of a step, and it
/// goes on with the run of steps.
#[trial]
fn escape_in_a_dialog_that_keeps_typing_commits_a_wheel_step() {
    let faces = ["Alder", "Birch", "Cedar"].map(|family| classified_face(family, "Regular", 400, [0; 10]));
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let open = Rc::new(Cell::new(true));
    let field = Rc::new(Cell::new(None));
    let picks = Rc::new(RefCell::new(Vec::new()));
    let settings = Rc::new(RefCell::new(FontPickerSettings::default()));
    settings.borrow_mut().recent = vec!["Older".to_owned()];
    let (shown_open, shown_field, shown_picks, shown_settings) = (open.clone(), field.clone(), picks.clone(), settings.clone());
    let mut family = "Alder".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let mut is_open = shown_open.get();
        Popover::new("Details", Bind::bound(&mut is_open))
            .overlay(|_| {
                let dialog = Overlay::dialog();
                let focus = dialog.focus.escape_keeps_typing(true);
                dialog.focus(focus)
            })
            .show(ui, |ui, _| {
                let mut settings = shown_settings.borrow_mut();
                let picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).settings(Bind::bound(&mut *settings));
                let out = with_env(ui, |set| set.wheel = Some(WheelScope::Plain), |ui| picker.show(ui));
                shown_field.set(Some(out.edit.response.id));
                if let Some(family) = out.picked {
                    shown_picks.borrow_mut().push((family, out.picked_by));
                }
            });
        shown_open.set(is_open);
    });
    fx.settle();
    request(fx.ctx(), FocusTarget::Id(field.get().expect("the dialog ran")));
    fx.settle();
    step(&mut fx, Key::ArrowDown);
    assert_eq!(*picks.borrow(), [("Birch".to_owned(), Some(FontPick::Step))]);
    picks.borrow_mut().clear();
    let at = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(at), wheel_lines(-1.0)]);
    assert!(picks.borrow().is_empty(), "the wheel edit is still open");
    step(&mut fx, Key::Escape);
    assert!(!open.get(), "Escape closes the dialog");
    assert_eq!(*picks.borrow(), [("Cedar".to_owned(), Some(FontPick::Step))], "the gesture's family is a step's");
    assert_eq!(settings.borrow().recent, ["Cedar", "Older"], "and takes the place of the arrow key's");
}

/// A reset of the value reports the family it puts back, and no way in which it was picked.
#[trial]
fn a_reset_reports_its_family_and_no_way_of_picking() {
    let faces = ["Alder", "Birch"].map(|family| classified_face(family, "Regular", 400, [0; 10]));
    let catalog = catalog_of(&faces.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let field = Rc::new(Cell::new(None));
    let picks = Rc::new(RefCell::new(Vec::new()));
    let (shown_field, shown_picks) = (field.clone(), picks.clone());
    let mut family = "Birch".to_owned();
    let mut fx = Fixture::new(move |ui| {
        let shown = Field::new("Family").side(SideLabel::new().reset_dot(true)).id_salt("reset").show(ui, |ui, _| {
            let bind = Bind::bound(&mut family).reset("Alder".to_owned());
            let out = FontPicker::new("Font family", bind, &catalog).show(ui);
            if let Some(family) = out.picked {
                shown_picks.borrow_mut().push((family, out.picked_by));
            }
        });
        shown_field.set(Some(shown.id));
    });
    fx.settle();
    let label = sub(field.get().expect("the field ran"), "label");
    let dot = fx.part_rect(label, PartKey::new("reset")).expect("the family can reset");
    fx.click_at(dot.center());
    fx.settle();
    assert_eq!(*picks.borrow(), [("Alder".to_owned(), None)]);
}

/// A pick says whether it came from a row of the open list, a typed name or a step of the closed field, once for each
/// pick and in the pass that commits it.
#[trial]
fn a_pick_says_how_it_was_made() {
    let (mut fx, app) = rig(false);
    let picked = |family: &str, by: FontPick| vec![(family.to_owned(), Some(by))];
    focus(&mut fx);
    step(&mut fx, Key::ArrowDown);
    assert_eq!(app.borrow_mut().take_picks(), picked("Birch", FontPick::Step), "an arrow key");

    let field = fx.by_label("Font family").expect("the family field").center();
    fx.frame(vec![moved(field), wheel_lines(-1.0)]);
    assert_eq!(app.borrow_mut().take_picks(), [], "a wheel gesture picks when it ends");
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(app.borrow_mut().take_picks(), picked("Cedar", FontPick::Step), "a wheel gesture");
    fx.frame(vec![Event::PointerGone]);

    fx.type_text("elm").settle();
    step(&mut fx, Key::Enter);
    assert_eq!(app.borrow_mut().take_picks(), picked("Elm", FontPick::Typed), "a typed name");
    assert_eq!(app.borrow().recent(), ["Elm", "Cedar", "Older"], "it is no step of the run before it");

    // The open list begins with the recent families, so the row below Elm is Cedar's.
    fx.key(Key::ArrowDown, Modifiers::ALT).settle();
    step(&mut fx, Key::ArrowDown);
    step(&mut fx, Key::Enter);
    assert_eq!(app.borrow_mut().take_picks(), picked("Cedar", FontPick::Row), "a row the keys reached");

    fx.key(Key::ArrowDown, Modifiers::ALT).settle();
    let row = fx.by_label("Alder").expect("the row in the open list");
    fx.click(&row).settle();
    assert_eq!(app.borrow_mut().take_picks(), picked("Alder", FontPick::Row), "a clicked row");

    fx.key(Key::ArrowDown, Modifiers::ALT).settle();
    let row = fx.by_label("Load font file").expect("the host row in the open list");
    fx.click(&row).settle();
    assert_eq!(app.borrow_mut().take_picks(), picked(HOST_ROW, FontPick::Row), "a clicked host row");

    fx.frame(vec![moved(field), wheel_lines(1.0)]);
    assert_eq!(app.borrow_mut().take_picks(), picked(HOST_ROW, FontPick::Step), "the wheel reaches the host row");
    fx.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(app.borrow_mut().take_picks(), [], "the end of its gesture picks nothing more");

    let (mut fx, app) = rig(false);
    focus(&mut fx);
    fx.type_text("fir").settle();
    assert!(app.borrow_mut().take_picks().is_empty(), "the typed name is still a draft");
    let after = fx.by_label("After the field").expect("the button after the field");
    fx.click(&after).settle();
    assert_eq!(app.borrow_mut().take_picks(), picked("Fir", FontPick::Typed), "the typed name commits when focus leaves the field");
}

/// A secondary click on a row of the library list picks the row as a click does, whatever the query holds: it reports the
/// style of the row's face and no typed name.
#[trial]
fn a_secondary_click_picks_the_row_as_a_click_does() {
    let picks_of = |button: fn(&mut Fixture, Pos2)| {
        let faces = [classified_face("Alder", "Regular", 400, [0; 10]), classified_face("Elm", "Regular", 400, [0; 10])];
        let catalog = catalog_of(&[&faces[0], &faces[1]]);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let (sink, mut family) = (Rc::clone(&picks), "Alder".to_owned());
        let mut fx = Fixture::new(move |ui| {
            let out = FontPicker::new("Font family", Bind::bound(&mut family), &catalog).kind(FontPickerKind::Library).show(ui);
            if let Some(family) = out.picked {
                sink.borrow_mut().push((family, out.picked_style, out.picked_by));
            }
        });
        fx.in_room(Room::Window);
        fx.settle();
        focus(&mut fx);
        fx.type_text("elm").settle();
        let row = fx.by_label("Elm").expect("the row that the query found").center();
        button(&mut fx, row);
        fx.settle();
        picks.take()
    };
    let clicked = picks_of(|fx, at| {
        fx.frame(vec![moved(at), press(at)]).frame(vec![release(at)]);
    });
    assert_eq!(clicked, [("Elm".to_owned(), Some("Regular".to_owned()), Some(FontPick::Row))], "a click");
    let secondary_clicked = picks_of(|fx, at| {
        fx.frame(vec![moved(at), secondary(at, true)]).frame(vec![secondary(at, false)]);
    });
    assert_eq!(secondary_clicked, clicked, "a secondary click");
}
