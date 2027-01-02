//! Trials of the pad grid: a press held past the click time, and the arrows of a grid whose first pad stands at the
//! bottom start.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::pads::{Pad, PadEvent, PadGrid, PadOrder, pad_key};
use craft_behavior::keyed;
use craft_ui::contract::{CollectionEvent, Props as _, ShowCollection as _};
use craft_ui::testing::access::focused_key;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Rect, vec2};

/// The grid's automation key, as the stories key theirs.
const GRID: &str = "pads";

/// The pads of the bank: sixteen, four by four, as the "sixteen empty bottom-up" story shows them.
const PADS: usize = 16;

/// The pads per row of the bank: the grid's default.
const COLUMNS: usize = 4;

/// A bank of sixteen numbered pads, bottom-up, under a host that records every strike (`true`) and release (`false`)
/// with the pad's index. `rerun` asks for a second pass in the frame of the next report.
struct Bank {
    fixture: Fixture,
    reports: Rc<RefCell<Vec<(bool, usize)>>>,
    rerun: Rc<Cell<bool>>,
}

impl Bank {
    fn new() -> Self {
        let reports = Rc::new(RefCell::new(Vec::new()));
        let rerun = Rc::new(Cell::new(false));
        let (reported, request) = (reports.clone(), rerun.clone());
        let mut fixture = Fixture::new(move |ui| {
            let pads: Vec<usize> = (0..PADS).collect();
            let source = keyed(&pads, |pad: &usize| *pad);
            let out = PadGrid::new("Pads")
                .automation_key(GRID)
                .order(PadOrder::BottomUp)
                .show_items(ui, &source, &mut |key, _| Pad::new(format!("{}", key + 1)).automation_key(pad_key(GRID, *key)));
            let mut reporting = false;
            for event in out.events {
                match event {
                    CollectionEvent::Item(key, PadEvent::Strike { at }) => {
                        assert!((0.0..=1.0).contains(&at.x) && (0.0..=1.0).contains(&at.y), "a strike lies across its pad: {at:?}");
                        reported.borrow_mut().push((true, key));
                        reporting = true;
                    }
                    CollectionEvent::Item(key, PadEvent::Release) => {
                        reported.borrow_mut().push((false, key));
                        reporting = true;
                    }
                    _ => {}
                }
            }
            if reporting && request.replace(false) {
                ui.ctx().request_discard("the trial runs the reporting pass again");
            }
        });
        fixture.room(vec2(360.0, 480.0)).settle();
        Bank { fixture, reports, rerun }
    }

    /// The rect of the pad at `index` in the source.
    fn rect(&self, index: usize) -> Rect {
        let node = *self.fixture.tree().find_key(&pad_key(GRID, index)).first().unwrap_or_else(|| panic!("the pad {index} has a node"));
        self.fixture.target(node).unwrap_or_else(|| panic!("the pad {index} has bounds")).rect
    }

    /// The index of the pad the access tree reports focused.
    fn focused(&self) -> Option<usize> {
        let focused = focused_key(self.fixture.tree());
        (0..PADS).find(|index| self.fixture.tree().find_key(&pad_key(GRID, *index)).contains(&focused))
    }

    /// The strikes and the releases since the last call.
    fn take(&self) -> (Vec<usize>, Vec<usize>) {
        let reports = std::mem::take(&mut *self.reports.borrow_mut());
        let strikes = reports.iter().filter(|report| report.0).map(|report| report.1).collect();
        let releases = reports.iter().filter(|report| !report.0).map(|report| report.1).collect();
        (strikes, releases)
    }

    /// Frames with the input held still for about two seconds of input time, far past a click.
    fn hold(&mut self, events: impl Fn() -> Vec<egui::Event>) {
        for _ in 0..8 {
            self.fixture.advance(0.25).frame(events());
        }
        self.fixture.idle(30);
    }
}

/// PF-1: production released a pad after egui's click time while the button was still down. A pad held by the pointer,
/// or by Enter with the key repeating, strikes once in the press's frame, rerun pass included, does not release while
/// held, and releases once on the let-go. An arrow during the key's hold hands the strike to the pad it reaches, so the
/// let-go releases that pad and no note is left sounding.
#[trial]
fn a_pad_held_past_the_click_time_stays_struck_and_releases_once() {
    let mut bank = Bank::new();
    let at = bank.rect(0).center();

    bank.fixture.frame(vec![pointer::moved(at)]);
    bank.rerun.set(true);
    bank.fixture.frame(vec![pointer::press(at)]);
    assert!(bank.fixture.passes() > 1, "the press frame ran again");
    assert_eq!(bank.take(), (vec![0], vec![]), "the press strikes the pad under it once, rerun pass included");
    bank.hold(|| vec![pointer::moved(at)]);
    assert_eq!(bank.take(), (vec![], vec![]), "a held pointer neither strikes again nor releases");
    bank.fixture.release_at(at);
    assert_eq!(bank.take(), (vec![], vec![0]), "the let-go releases the pad once");
    bank.fixture.idle(4);
    assert_eq!(bank.take(), (vec![], vec![]), "nothing follows the release");

    // The pointer's press made the pad the lead of the focused grid: Enter holds it.
    assert_eq!(bank.focused(), Some(0), "the pressed pad is the lead");
    bank.rerun.set(true);
    bank.fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]);
    assert!(bank.fixture.passes() > 1, "the key's frame ran again");
    assert_eq!(bank.take(), (vec![0], vec![]), "Enter strikes the lead once, rerun pass included");
    bank.hold(|| vec![key_repeat(Key::Enter, Modifiers::NONE)]);
    assert_eq!(bank.take(), (vec![], vec![]), "a held, repeating Enter neither strikes again nor releases");

    // An arrow moves the lead while Enter holds it: the pad left releases and the pad reached strikes, once each.
    bank.rerun.set(true);
    bank.fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)]);
    bank.fixture.frame(vec![key_release(Key::ArrowUp, Modifiers::NONE)]);
    let reached = bank.focused().expect("the arrow leaves a lead");
    assert_ne!(reached, 0, "the arrow moved the lead");
    assert_eq!(bank.take(), (vec![reached], vec![0]), "the move releases the pad left and strikes the pad reached");
    bank.fixture.frame(vec![key_release(Key::Enter, Modifiers::NONE)]).idle(2);
    assert_eq!(bank.take(), (vec![], vec![reached]), "the key's release releases the pad it holds once");
}

/// Under `PadOrder::BottomUp` the first pad stands at the bottom start and the collection steps over the rows as the
/// screen shows them: Up reaches the pad a row higher in number, above on screen, Right the next pad, Down the row below.
#[trial]
fn a_bottom_up_grid_moves_up_to_the_higher_numbered_row_on_screen_and_right_to_the_next_pad() {
    let mut bank = Bank::new();
    let first = bank.rect(0);
    for index in 1..PADS {
        let pad = bank.rect(index);
        assert!(pad.top() <= first.top() && pad.left() >= first.left(), "the first pad stands at the bottom start: {index} at {pad:?}, {first:?}");
    }

    bank.fixture.click_at(first.center()).settle();
    assert_eq!(bank.focused(), Some(0), "the clicked pad is the lead");

    bank.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let up = COLUMNS;
    assert_eq!(bank.focused(), Some(up), "Up reaches the pad a row higher in number");
    assert!(bank.rect(up).bottom() <= first.top(), "the pad Up reaches stands above: {:?} over {first:?}", bank.rect(up));

    bank.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let right = up + 1;
    assert_eq!(bank.focused(), Some(right), "Right reaches the next pad");
    assert!(bank.rect(right).left() >= bank.rect(up).right(), "the next pad stands to the right: {:?}", bank.rect(right));

    bank.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(bank.focused(), Some(1), "Down returns to the bottom row, beside the first pad");
    assert!(bank.rect(1).top() >= bank.rect(right).bottom(), "the pad Down reaches stands below");
}

/// Under `PadOrder::BottomUp` the position a pad's content reads is the pad's in the source, and `row_index` is its
/// place on screen.
#[trial]
fn a_bottom_up_pad_reads_its_position_in_the_source() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        // Six pads in rows of four: the last four stand in the top row on screen, the first two in the bottom row.
        let pads: Vec<usize> = (10..16).collect();
        let source = keyed(&pads, |pad: &usize| *pad);
        let mut built = Vec::new();
        let _ = PadGrid::new("Pads").order(PadOrder::BottomUp).show_items(ui, &source, &mut |key, cx| {
            built.push((*key, cx.at, cx.row_index));
            Pad::new(format!("{key}"))
        });
        held.borrow_mut().extend(built);
    });
    fixture.room(vec2(360.0, 480.0)).settle();
    // What every frame reads counts, also in a pass that only measures the pads.
    let mut seen = seen.borrow().clone();
    seen.sort_unstable();
    seen.dedup();
    let expected = [(10, 0, 4), (11, 1, 5), (12, 2, 0), (13, 3, 1), (14, 4, 2), (15, 5, 3)];
    assert_eq!(seen, expected, "the key, the position in the source and the place on screen");
}

/// A grid of pads reads the width it asks for from the style. So a host sized by its content, and a label that asks for
/// the least width of its control, do not build every pad once more to measure it.
#[trial]
fn a_pad_grid_that_is_given_no_width_builds_each_pad_once() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::form::Field;
    use craft_ui::layout_components::{Row, Stack};

    #[derive(Clone, Copy, Debug)]
    enum Host {
        GivesTheWidth,
        SizedByItsContent,
        Label,
    }
    // The most pads that one pass built. Each pass reads the count of the pass before it.
    let most_built = |host: Host| {
        let most = Rc::new(Cell::new(0));
        let seen = most.clone();
        let mut fixture = Fixture::new(move |ui| {
            let built = craft_ui::testing::row_builds(ui.ctx()).iter().map(|(_, builds)| builds).sum::<u32>();
            seen.set(seen.get().max(built));
            let pads: Vec<usize> = (0..PADS).collect();
            let source = keyed(&pads, |pad: &usize| *pad);
            let grid = |ui: &mut egui::Ui| {
                let _ = PadGrid::new("Pads").show_items(ui, &source, &mut |key, _| Pad::new(format!("{}", key + 1)));
            };
            match host {
                Host::GivesTheWidth => grid(ui),
                Host::SizedByItsContent => {
                    let _ = Row::new().show(ui, |ui, _| {
                        let _ = Stack::new().show(ui, |ui, _| grid(ui));
                    });
                }
                Host::Label => {
                    let _ = Field::new("Pads").show(ui, |ui, _| grid(ui));
                }
            }
        });
        fixture.room(vec2(600.0, 480.0)).idle(4);
        most.get()
    };
    let given = most_built(Host::GivesTheWidth);
    assert!(given as usize >= PADS, "every pad is shown: {given}");
    for host in [Host::SizedByItsContent, Host::Label] {
        let built = most_built(host);
        assert!(built as usize >= PADS, "{host:?}: every pad is shown: {built}");
        assert!(built < 2 * given, "{host:?}: a pass built {built} pads, and {given} where the host gives the width");
    }
}
