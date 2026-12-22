//! A drag across the check boxes of one preferences group sets the ones it passes.

use std::cell::RefCell;
use std::rc::Rc;

use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::patterns::preferences::{
    GroupSpec, PageSpec, PrefValue, PreferencesLayout, PreferencesModel, PreferencesPage, PreferencesState, RowKind, RowSpec,
};
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Ui, Vec2};

/// The settings of the page, in order: the first three stand down the first column, the next two down the second, and
/// the last in a group of its own.
const LABELS: [&str; 6] = ["Start", "Disabled", "Below", "Second column", "Host drawn", "Other group"];
/// The places in [`LABELS`] of the rows a trial names.
const START: usize = 0;
const DISABLED: usize = 1;
const BELOW: usize = 2;
const SECOND: usize = 3;
const HOST: usize = 4;
const OTHER: usize = 5;

/// A page of two groups of check boxes, the first in one column or two. One row of the first group is disabled and
/// one is drawn by the host.
struct Checks {
    on: [bool; 6],
    columns: bool,
    /// How many times a row was set.
    sets: usize,
}

impl PreferencesModel for Checks {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let row = |at: usize| {
            let kind = if at == HOST { RowKind::CustomRows } else { RowKind::Bool(self.on[at]) };
            RowSpec::new(LABELS[at], LABELS[at], kind).enabled(at != DISABLED).second_column(self.columns && (SECOND..=HOST).contains(&at))
        };
        let mut page = PageSpec::new("general", "General", Vec::new());
        page.groups = vec![GroupSpec::new(Some("First"), (START..=HOST).map(row).collect()), GroupSpec::new(Some("Second"), vec![row(OTHER)])];
        vec![page]
    }

    fn set(&mut self, key: &str, value: PrefValue) {
        if let (Some(at), PrefValue::Bool(on)) = (LABELS.iter().position(|label| *label == key), value) {
            self.on[at] = on;
            self.sets += 1;
        }
    }

    fn custom_row(&mut self, ui: &mut Ui, _: &str) -> bool {
        !Checkbox::new(Bind::bound(&mut self.on[HOST])).label(LABELS[HOST]).show(ui).events.is_empty()
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// The page in `layout`, every box clear, the first group in two columns with `columns`.
fn page(layout: PreferencesLayout, columns: bool, width: f32) -> (Fixture, Rc<RefCell<Checks>>) {
    let checks = Rc::new(RefCell::new(Checks { on: [false; 6], columns, sets: 0 }));
    let shown = Rc::clone(&checks);
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).layout(layout).show(ui, &mut *shown.borrow_mut());
    });
    fixture.room(Vec2::new(width, 700.0)).settle();
    (fixture, checks)
}

/// The box of the row at `at`.
fn check(fixture: &Fixture, at: usize) -> Target {
    let boxes = fixture.by_role(Role::CHECK_BOX);
    let named = boxes.into_iter().find(|target| name(fixture.tree(), target.node) == Some(LABELS[at]));
    named.unwrap_or_else(|| panic!("no check box named {}", LABELS[at]))
}

/// A drag down the first group and on to the next sets the enabled rows it crosses, the one the host draws among them,
/// and leaves the disabled row and the next group. A second drag, back up, clears them.
#[trial]
fn a_drag_down_a_preferences_group_sets_the_check_boxes_it_passes() {
    for layout in [PreferencesLayout::Paged, PreferencesLayout::Classic, PreferencesLayout::Cards] {
        let (mut fixture, checks) = page(layout, false, 900.0);
        let boxes: Vec<Target> = (START..=OTHER).map(|at| check(&fixture, at)).collect();
        fixture.press(&boxes[START]);
        for target in &boxes[DISABLED..] {
            fixture.frame(vec![pointer::moved(target.center())]);
        }
        fixture.release(&boxes[OTHER]);
        fixture.settle();
        assert_eq!(checks.borrow().on, [true, false, true, true, true, false], "{layout:?}: the drag sets the rows of its group it crosses");
        assert_eq!(checks.borrow().sets, 3, "{layout:?}: each row of the page's own is set once");

        fixture.press(&boxes[HOST]);
        for target in boxes[..HOST].iter().rev() {
            fixture.frame(vec![pointer::moved(target.center())]);
        }
        fixture.release(&boxes[START]);
        fixture.settle();
        assert_eq!(checks.borrow().on, [false; 6], "{layout:?}: a drag from a checked box clears the rows it crosses");
    }
}

/// The two columns of a group take one drag whether they stand side by side or one under the other.
#[trial]
fn a_drag_across_the_two_columns_of_a_preferences_group_sets_both() {
    for (width, stacked) in [(900.0, false), (260.0, true)] {
        let (mut fixture, checks) = page(PreferencesLayout::Paged, true, width);
        let (start, below, second, host) = (check(&fixture, START), check(&fixture, BELOW), check(&fixture, SECOND), check(&fixture, HOST));
        if stacked {
            assert!(below.rect.bottom() < second.rect.top(), "the second column stands below the first: {:?} {:?}", below.rect, second.rect);
            assert!(
                start.rect.left() < second.rect.right() && second.rect.left() < start.rect.right(),
                "the stacked columns stand on the same line vertically"
            );
        } else {
            assert!(start.rect.right() < second.rect.left(), "the columns stand side by side: {:?} {:?}", start.rect, second.rect);
            assert!(
                start.rect.top() < second.rect.bottom() && second.rect.top() < start.rect.bottom(),
                "the side-by-side columns start at the same height"
            );
        }

        fixture.press(&start);
        if stacked {
            fixture.frame(vec![pointer::moved(below.center())]);
        }
        fixture.frame(vec![pointer::moved(second.center())]);
        if stacked {
            fixture.frame(vec![pointer::moved(host.center())]);
            fixture.release(&host);
        } else {
            fixture.release(&second);
        }
        fixture.settle();
        let expected = [true, false, stacked, true, stacked, false];
        assert_eq!(checks.borrow().on, expected, "a drag sets the boxes it crosses (stacked: {stacked})");
    }
}

/// A drag to another group reaches no box of its own when the rows between do not lie on its way, so it cancels as any
/// press released outside the box; a click still sets one box alone.
#[trial]
fn a_drag_that_reaches_no_box_of_its_preferences_group_changes_nothing() {
    let (mut fixture, checks) = page(PreferencesLayout::Paged, false, 900.0);
    let (host, other) = (check(&fixture, HOST), check(&fixture, OTHER));
    fixture.press(&other);
    fixture.frame(vec![pointer::moved(host.center())]);
    fixture.release(&host);
    fixture.settle();
    assert_eq!((checks.borrow().on, checks.borrow().sets), ([false; 6], 0), "the drag crosses only boxes of the other group");

    let below = check(&fixture, BELOW);
    fixture.click(&below);
    fixture.settle();
    assert_eq!(checks.borrow().on, [false, false, true, false, false, false], "a click sets one box");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(checks.borrow().on, [false; 6], "Space on the focused box clears it alone");
}
