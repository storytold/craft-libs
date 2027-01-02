//! Trials of `IconicColumn`: the letter of a panel without an icon, the names a wide column shows, the grips of its
//! groups, the heights and resizes of its flyouts, a flyout that a command or a popover it opens leaves open, and those
//! that the host ends.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::{CELL, FlyoutRecord, FlyoutRecords, GRIP, OpenFlyout, forget_column_flyouts, forget_flyouts, place_flyouts};
use crate::buttons::{Button, IconButton};
use crate::contract::overlay::{self, OpenFilter};
use crate::contract::{Bind, Props as _, Show as _, ShowContainer as _, SizeLimits, Validity, clicked};
use crate::dialog::{DialogHost, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use crate::docking::group::GRIP_ABOVE;
use crate::docking::{
    DockColumn, DockGripMarks, DockGroup, DockHeights, DockSizes, DockSpot, DockTargets, DragUnit, FlyoutHeight, FlyoutResize, GroupAt, GroupDrag,
    GroupGrip, HeaderPlace, IconGroupSeparator, IconicColumn, IconicMode, PanelKey, PanelSpec, PanelTitle, Titles,
};
use crate::popover::Popover;
use crate::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
use crate::runtime::drag;
use crate::runtime::env::{Direction, Message, with_env};
use crate::runtime::focus::{FocusTarget, request};
use crate::runtime::frame::take_output;
use crate::sections::Panel;
use crate::style::StyleCx;
use crate::tabs::PanelTabLook;
use crate::testing::memory::global;
use crate::testing::pointer::{moved, secondary};
use crate::testing::relations::{equals_token, grows_with};
use crate::testing::{Fixture, trial};
use crate::text::TextField;
use craft_behavior::dock::{Action, Column, DockEdge, Group, Layout, Node};
use craft_behavior::overlay::Side;
use craft_behavior::{DockSide, IconId};
use egui::{Id, Key, Modifiers, Pos2, Rect, UiBuilder, Vec2};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

/// The float slack of the grip comparisons: paint positions are sums of token values.
const EPS: f32 = 0.01;

fn spec(panel: &u8) -> PanelSpec {
    PanelSpec::new(if *panel == 0 { "Brushes" } else { "Swatches" })
}

/// The width of the column that shows names beside its icons.
const WIDE_COLUMN: f32 = 200.0;

/// A column `width` wide over two icon-less panels, and the panel whose flyout is open.
fn column(width: f32) -> (Fixture, Rc<Cell<Option<u8>>>) {
    let open = Rc::new(Cell::new(None));
    let seen = Rc::clone(&open);
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
        let mut now = seen.get();
        IconicColumn::new("Panels", global("iconic column", "trial"), &column, Bind::bound(&mut now), &spec).show_flyouts(ui, |_, at, ui, _| {
            let GroupAt::Show(rect) = at else { return None };
            Panel::new("Flyout").show_at(ui, rect, |_, _| ());
            None
        });
        seen.set(now);
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    (fixture, open)
}

/// A panel without an icon shows the first letter of its name; a column wider than the label width shows the names
/// too, and a click on a name opens that panel's flyout as a click on its icon does.
#[trial]
fn an_icon_less_panel_shows_its_initial_and_a_wide_column_shows_names_that_open_flyouts() {
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
    let (narrow, _) = column(40.0);
    assert!(painted(&narrow, "B") && painted(&narrow, "S"), "each icon-less panel shows its initial");
    assert!(!painted(&narrow, "Brushes"), "a narrow column shows no names");

    let (mut wide, open) = column(WIDE_COLUMN);
    assert!(painted(&wide, "Brushes") && painted(&wide, "Swatches"), "a wide column shows the names");
    let icon = wide.by_label("Swatches").expect("the Swatches icon");
    assert!(icon.rect.width() < WIDE_COLUMN, "the icon keeps its square at the start: {:?}", icon.rect);
    // The name has no node of its own: the icon is its keyboard stop. Click on it, past the icon.
    wide.click_at(icon.rect.right_center() + Vec2::new(icon.rect.width(), 0.0)).idle(3);
    assert_eq!(open.get(), Some(1), "a click on the name opens its panel's flyout");
}

/// A right click on an icon or its name asks for the icon's menu only: it opens no flyout, and leaves an open one as
/// it was, on its own icon and on another.
#[trial]
fn a_right_click_on_an_icon_or_its_name_neither_opens_nor_switches_nor_closes_a_flyout() {
    let right_click = |fixture: &mut Fixture, at: Pos2| {
        fixture.frame(vec![moved(at)]);
        fixture.frame(vec![secondary(at, true)]);
        fixture.frame(vec![secondary(at, false)]);
        fixture.idle(3);
    };
    for (label, opened) in [("Brushes", None), ("Swatches", None), ("Brushes", Some("Brushes")), ("Swatches", Some("Brushes"))] {
        for on_name in [false, true] {
            let (mut wide, open) = column(WIDE_COLUMN);
            if let Some(first) = opened {
                let at = wide.by_label(first).expect("the icon").rect.center();
                wide.click_at(at).idle(3);
                assert_eq!(open.get(), Some(0), "a left click opens the flyout");
            }
            let before = open.get();
            let icon = wide.by_label(label).expect("the icon").rect;
            let at = if on_name { icon.right_center() + Vec2::new(icon.width(), 0.0) } else { icon.center() };
            right_click(&mut wide, at);
            assert_eq!(open.get(), before, "right click on {label} (name: {on_name}) with {opened:?} open");
        }
    }
}

/// The room the flyout trials run in.
const SCREEN: Vec2 = Vec2::new(800.0, 600.0);
/// The width of the iconic column in the flyout trials.
const RAIL: f32 = 40.0;
/// The height of the tab strip a flyout's group shows at its top, which drags the group.
const STRIP: f32 = 24.0;

/// The least height of the body of the panel "Channels".
const CHANNELS_LEAST: f32 = 110.0;

/// The panels of the flyout trials: "Channels" has a least height and asks for no other, and each other panel asks for
/// more than the least height so a flyout can shrink.
fn named(panel: &u8) -> PanelSpec {
    let name = match panel {
        1 => "Brushes",
        2 => "Layers",
        3 => "Swatches",
        5 => return PanelSpec::new("Channels").limits(SizeLimits::at_least(Vec2::new(0.0, CHANNELS_LEAST))),
        _ => "History",
    };
    PanelSpec::new(name).heights(DockHeights::new(160.0))
}

fn screen() -> Rect {
    Rect::from_min_size(Pos2::ZERO, SCREEN)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

/// A point just inside the flyout's top edge, `x` along it.
fn top_edge(rect: Rect, x: f32) -> Pos2 {
    Pos2::new(x, rect.top() + 0.5)
}

/// The dock's one column.
fn first_column(layout: &Layout<u8>) -> Column<u8> {
    match &layout.root {
        Some(Node::Dock { columns, .. }) => columns.first().cloned().expect("the dock has its column"),
        other => panic!("no dock: {other:?}"),
    }
}

/// What the dock area makes of a flyout's resize (its `column_work`): the group's flyout width and height, and the
/// top's offset when the top moved.
fn take(layout: &mut Layout<u8>, resize: FlyoutResize<u8>) {
    let panel = resize.panel;
    let mut actions = Vec::new();
    if let Some(width) = resize.width {
        actions.push(Action::resize_flyout_width(panel, Some(width)));
    }
    if let Some(height) = resize.height {
        actions.push(Action::resize_flyout_height(panel, Some(height)));
    }
    if resize.offset.is_some() {
        actions.push(Action::move_flyout_top(panel, resize.offset));
    }
    for action in actions {
        layout.apply(action).expect("the dock takes the flyout's size");
    }
}

/// An iconic column on one window edge over a layout the trial holds, which takes every flyout resize the column
/// reports as the dock area does. The flyout's group shows a strip at its top that drags the group.
struct Flyouts {
    fixture: Fixture,
    layout: Rc<RefCell<Layout<u8>>>,
    /// The rect the open flyout's group showed in, last pass.
    shown: Rc<Cell<Option<Rect>>>,
    /// A drag of the group started on its strip.
    strip_dragged: Rc<Cell<bool>>,
    /// Where a button under the flyout's layer stands while set, so a trial sees what a press there reaches.
    probe: Rc<Cell<Option<Rect>>>,
    /// The clicks the probe button took.
    probed: Rc<Cell<usize>>,
}

impl Flyouts {
    /// A column of `groups` on the right window edge when `right`, else the left one; its flyouts stay in `within`.
    fn new(groups: &[&[u8]], right: bool, within: Rect) -> Self {
        Self::with(groups, right, within, false)
    }

    /// [`Flyouts::new`] with Auto-Collapse Iconic Panels on when `auto_collapse`.
    fn with(groups: &[&[u8]], right: bool, within: Rect, auto_collapse: bool) -> Self {
        let mut column = Column::new(groups.iter().map(|panels| Group::new(panels.to_vec(), 0)).collect());
        column.iconic = true;
        let edge = if right { DockEdge::End } else { DockEdge::Start };
        let layout = Rc::new(RefCell::new(Layout::new(Some(Node::dock(edge, vec![column])), Vec::new())));
        let (shown, strip_dragged) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
        let (held, seen, dragged, open) = (Rc::clone(&layout), Rc::clone(&shown), Rc::clone(&strip_dragged), Cell::new(None));
        let (probe, probed) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
        let (probe_at, hits) = (Rc::clone(&probe), Rc::clone(&probed));
        let place = if right {
            Rect::from_min_max(Pos2::new(SCREEN.x - RAIL, 0.0), SCREEN.to_pos2())
        } else {
            Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y))
        };
        let mut fixture = Fixture::new(move |ui| {
            if let Some(rect) = probe_at.get()
                && clicked(&Button::new("Probe").show_at(ui, rect))
            {
                hits.set(hits.get() + 1);
            }
            let column = first_column(&held.borrow());
            let mut now = open.get();
            let groups = RefCell::new(Vec::new());
            let output = IconicColumn::new("Panels", global("iconic column", "flyouts"), &column, Bind::bound(&mut now), &named)
                .edge(edge)
                .opens(if right { Side::Start } else { Side::End })
                .within(within)
                .auto_collapse(auto_collapse)
                .show_flyouts_at(ui, place, |group, at, ui, _| {
                    let GroupAt::Show(rect) = at else { return None };
                    let panel = *group.active_panel()?;
                    groups.borrow_mut().push((panel, rect));
                    let strip = Rect::from_min_size(rect.min, Vec2::new(rect.width(), STRIP.min(rect.height())));
                    let grip = GroupGrip::new(DragUnit::Group(panel), PanelKey::of(&panel)).show_at(ui, strip);
                    dragged.set(dragged.get() || grip.drag_started);
                    None
                });
            // A flyout closed this pass still shows its group while it fades out: the open panel's group is the one.
            seen.set(groups.into_inner().into_iter().rev().find(|(panel, _)| Some(*panel) == now).map(|(_, rect)| rect));
            open.set(now);
            if let Some(resize) = output.flyout {
                take(&mut held.borrow_mut(), resize);
            }
        });
        fixture.room(SCREEN).settle();
        Flyouts { fixture, layout, shown, strip_dragged, probe, probed }
    }

    /// The open flyout's rect.
    fn rect(&self) -> Rect {
        self.shown.get().expect("a flyout is open")
    }

    /// The rect of the icon of the panel named `label`.
    fn icon_rect(&self, label: &str) -> Rect {
        self.fixture.by_label(label).expect("the panel's icon").rect
    }

    /// Clicks the icon of the panel named `label`.
    fn open(&mut self, label: &str) {
        let at = self.icon_rect(label).center();
        self.fixture.click_at(at).settle();
    }

    fn drag(&mut self, from: Pos2, by: Vec2) {
        self.fixture.drag_at(from, by).settle();
    }

    /// Applies `action` to the layout, as the host does for a change made elsewhere (the Window menu, a load).
    fn apply(&mut self, action: Action<u8>) {
        self.layout.borrow_mut().apply(action).expect("the action applies");
        self.fixture.settle();
    }

    /// The column's group `at` in the layout.
    fn group(&self, at: usize) -> Group<u8> {
        first_column(&self.layout.borrow()).groups.get(at).cloned().expect("the column has the group")
    }

    fn sizes(&self) -> DockSizes {
        StyleCx::with_root(self.fixture.ctx(), DockSizes::style)
    }

    /// How far a resize grip reaches in from the edge it moves.
    fn grip_reach(&self) -> f32 {
        StyleCx::with_root(self.fixture.ctx(), |cx| crate::contract::grip_band(cx.tokens))
    }
}

/// A press outside the open flyout leaves it open and reaches the button under it; with Auto-Collapse Iconic Panels on
/// it closes the flyout and reaches nothing below.
#[trial]
fn a_press_outside_closes_the_flyout_only_with_auto_collapse() {
    for auto_collapse in [false, true] {
        let mut d = Flyouts::with(&[&[1, 2]], false, screen(), auto_collapse);
        d.open("Brushes");
        let away = d.rect().right_center() + Vec2::new(100.0, 0.0);
        d.probe.set(Some(Rect::from_center_size(away, Vec2::splat(40.0))));
        d.fixture.settle();
        assert!(d.shown.get().is_some(), "auto-collapse {auto_collapse}: showing the probe leaves the flyout open");
        d.fixture.click_at(away).settle();
        assert_eq!(d.shown.get().is_none(), auto_collapse, "auto-collapse {auto_collapse}: a press outside closes the flyout only with it on");
        assert_eq!(
            d.probed.get() == 0,
            auto_collapse,
            "auto-collapse {auto_collapse}: the press reaches the button under it only while it does not close the flyout"
        );
    }
}

/// The app command the trials bind to a key.
const NUDGE: &str = "flyoutTrial.nudge";

/// A key that runs an app command, with a stop in the open flyout focused, leaves the flyout open and live in every
/// pass and the stop focused, with Auto-Collapse Iconic Panels off or on: the host's binding opens and closes a flyout,
/// and a command closes only the transient popups (menus, dropdowns, lists).
#[trial]
fn a_key_command_leaves_the_open_flyout_and_the_focus_in_it() {
    for auto_collapse in [false, true] {
        let (open, stop, faded) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
        let (seen, shown, fade) = (Rc::clone(&open), Rc::clone(&stop), Rc::clone(&faded));
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
        let mut fixture = Fixture::new(move |ui| {
            let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
            let mut now = seen.get();
            IconicColumn::new("Panels", global("iconic column", "commands"), &column, Bind::bound(&mut now), &spec)
                .within(screen())
                .auto_collapse(auto_collapse)
                .show_flyouts_at(ui, place, |_, at, ui, _| {
                    let GroupAt::Show(rect) = at else { return None };
                    shown.set(Some(ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| Button::new("Snap").show(ui).id).inner));
                    None
                });
            // Last pass the open flyout was not among the live layers that take keys: it played its exit.
            fade.set(fade.get() || (now.is_some() && !overlay::any_open(ui.ctx(), OpenFilter::Keys)));
            seen.set(now);
        });
        let binding = Binding::parse("F9").expect("the trial's chord parses");
        let catalog = AppCatalog::new(vec![CommandDef::new(NUDGE, NUDGE, Scope::app()).with_default(binding)], 1).expect("the catalog is taken");
        fixture.commands(CommandInput::new().catalog(catalog)).room(SCREEN).settle();
        let icon = fixture.by_label("Swatches").expect("the Swatches icon").rect.center();
        fixture.click_at(icon).settle();
        let button = stop.get().expect("the flyout shows its stop");
        request(fixture.ctx(), FocusTarget::Id(button));
        fixture.settle();
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(button), "auto-collapse {auto_collapse}: the flyout's stop has the focus");
        faded.set(false);
        take_output(fixture.ctx());
        fixture.key(Key::F9, Modifiers::NONE).settle();
        let fired = take_output(fixture.ctx()).fired;
        assert!(fired.iter().any(|fired| fired.command.id == NUDGE), "auto-collapse {auto_collapse}: the key runs its command");
        assert_eq!(open.get(), Some(1), "auto-collapse {auto_collapse}: the flyout stays open");
        assert!(!faded.get(), "auto-collapse {auto_collapse}: and never plays its exit");
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(button), "auto-collapse {auto_collapse}: and its stop keeps the focus");
    }
}

/// A flyout whose content panics, once it has shown or as the bound value opens it, closes with `overlay::end_popups`:
/// the bound value is cleared, no later pass runs the content, and a click on the icon opens the flyout again.
#[trial]
fn a_flyout_the_host_ends_stays_closed_and_clears_the_bound_value() {
    for shown_before in [true, false] {
        let open = Rc::new(Cell::new(None));
        let (fails, runs, caught) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0_usize)), Rc::new(Cell::new(0_usize)));
        let (seen, failing, ran, panics) = (Rc::clone(&open), Rc::clone(&fails), Rc::clone(&runs), Rc::clone(&caught));
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
        let mut fixture = Fixture::new(move |ui| {
            let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
            let mut now = seen.get();
            let shown = catch_unwind(AssertUnwindSafe(|| {
                IconicColumn::new("Panels", global("iconic column", "ended"), &column, Bind::bound(&mut now), &spec)
                    .within(screen())
                    .show_flyouts_at(ui, place, |_, at, ui, _| {
                        let GroupAt::Show(rect) = at else { return None };
                        ran.set(ran.get() + 1);
                        if failing.get() {
                            // Unwinds as a panic does, without a message in the test's output.
                            resume_unwind(Box::new("the flyout's content fails"));
                        }
                        Panel::new("Flyout").show_at(ui, rect, |_, _| ());
                        None
                    });
            }));
            if shown.is_err() {
                panics.set(panics.get() + 1);
                overlay::end_popups(ui.ctx());
            }
            seen.set(now);
        });
        fixture.room(SCREEN).settle();
        let icon = fixture.by_label("Swatches").expect("the Swatches icon").rect.center();
        if shown_before {
            fixture.click_at(icon).settle();
            assert!(open.get() == Some(1) && runs.get() > 0, "the flyout shows");
        } else {
            open.set(Some(1));
        }
        fails.set(true);
        fixture.idle(1);
        assert_eq!(caught.get(), 1, "shown before {shown_before}: the content fails in one pass");
        let ran = runs.get();
        fixture.idle(4);
        assert_eq!(caught.get(), 1, "shown before {shown_before}: no later pass fails");
        assert_eq!(runs.get(), ran, "shown before {shown_before}: the content of the closed flyout does not run");
        assert_eq!(open.get(), None, "shown before {shown_before}: the bound value is cleared");
        fails.set(false);
        fixture.click_at(icon).settle();
        assert_eq!(open.get(), Some(1), "shown before {shown_before}: a click on the icon opens the flyout again");
        assert!(runs.get() > ran, "shown before {shown_before}: and its content shows");
    }
}

/// A flyout that `overlay::end_popups` closes stays closed in a read-only or disabled column, whose bound value goes on
/// naming its panel. It opens again once the value has named no panel in between, or at a click on its icon, and the
/// value is cleared once the column takes edits.
#[trial]
fn a_flyout_the_host_ends_stays_closed_while_the_column_refuses_the_clear() {
    for disabled in [false, true] {
        let open = Rc::new(Cell::new(Some(1)));
        let (fails, runs, caught) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0_usize)), Rc::new(Cell::new(0_usize)));
        let (refusing, away) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (seen, failing, ran, panics) = (Rc::clone(&open), Rc::clone(&fails), Rc::clone(&runs), Rc::clone(&caught));
        let (refused, left) = (Rc::clone(&refusing), Rc::clone(&away));
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
        let mut fixture = Fixture::new(move |ui| {
            let column = Column::new(vec![Group::new(if left.get() { vec![0] } else { vec![0, 1] }, 0)]);
            let mut now = seen.get();
            let shown = catch_unwind(AssertUnwindSafe(|| {
                with_env(
                    ui,
                    |overrides| {
                        overrides.read_only = Some(refused.get() && !disabled);
                        overrides.enabled = Some(!(refused.get() && disabled));
                    },
                    |ui| {
                        IconicColumn::new("Panels", global("iconic column", "refused"), &column, Bind::bound(&mut now), &spec)
                            .within(screen())
                            .show_flyouts_at(ui, place, |_, at, ui, _| {
                                let GroupAt::Show(rect) = at else { return None };
                                ran.set(ran.get() + 1);
                                if failing.get() {
                                    // Unwinds as a panic does, without a message in the test's output.
                                    resume_unwind(Box::new("the flyout's content fails"));
                                }
                                Panel::new("Flyout").show_at(ui, rect, |_, _| ());
                                None
                            });
                    },
                );
            }));
            if shown.is_err() {
                panics.set(panics.get() + 1);
                overlay::end_popups(ui.ctx());
            }
            seen.set(now);
        });
        fixture.room(SCREEN).settle();
        assert!(runs.get() > 0, "disabled {disabled}: the bound value shows the flyout");
        refusing.set(true);
        fails.set(true);
        fixture.idle(6);
        assert_eq!(caught.get(), 1, "disabled {disabled}: the content fails in one pass and in no later one");
        assert_eq!(open.get(), Some(1), "disabled {disabled}: the column does not clear the bound value");
        fails.set(false);
        let ended = runs.get();
        fixture.idle(4);
        assert_eq!(runs.get(), ended, "disabled {disabled}: the content of the closed flyout does not run");
        away.set(true);
        fixture.idle(1);
        away.set(false);
        fixture.idle(4);
        assert_eq!(runs.get(), ended, "disabled {disabled}: nor does it once its panel left the column and came back");
        open.set(None);
        fixture.idle(1);
        open.set(Some(1));
        fixture.idle(4);
        assert!(runs.get() > ended, "disabled {disabled}: a value that names the panel anew opens the flyout");
        // A disabled icon takes no click, and a disabled column closes its flyout by itself.
        if disabled {
            continue;
        }
        fails.set(true);
        fixture.idle(6);
        assert_eq!(caught.get(), 2, "the content fails once more");
        fails.set(false);
        let ended = runs.get();
        let icon = fixture.by_label("Swatches").expect("the Swatches icon").rect.center();
        fixture.click_at(icon).settle();
        assert!(runs.get() > ended, "a click on the icon opens the flyout again");
        fails.set(true);
        fixture.idle(6);
        assert_eq!((caught.get(), open.get()), (3, Some(1)), "the content fails a third time and the value still names it");
        refusing.set(false);
        fixture.idle(4);
        assert_eq!((caught.get(), open.get()), (3, None), "the column that takes edits clears the value and opens nothing");
    }
}

/// A column of `panels` in a host that ends the popups after each panic it catches: whether the column is `hidden`, is a
/// `rail` or takes no edits (`locked`, by `disabled` or read-only), the panel whose flyout content `fails`, whether the
/// rows of an icon's menu fail (`menu_fails`), whether a panel's spec fails once in the rest of the run that finds a
/// flyout ended, after which the column takes edits (`spec_fails`), whether one fails once after the column took its value
/// and before a flyout shows (`fails_late`), the panels whose content ran, how many panics were caught and whether the
/// column `took` its value.
#[derive(Clone, Default)]
struct Ending {
    panels: Rc<RefCell<Vec<u8>>>,
    open: Rc<Cell<Option<u8>>>,
    hidden: Rc<Cell<bool>>,
    rail: Rc<Cell<bool>>,
    locked: Rc<Cell<bool>>,
    disabled: bool,
    fails: Rc<Cell<Option<u8>>>,
    menu_fails: Rc<Cell<bool>>,
    spec_fails: Rc<Cell<bool>>,
    fails_late: Rc<Cell<bool>>,
    ran: Rc<RefCell<Vec<u8>>>,
    caught: Rc<Cell<usize>>,
    took: TookValue,
}

/// Whether the column of an [`Ending`] took its value in this run.
#[derive(Clone, Default, crate::contract::MemoProps)]
#[memo_props(every_pass = "a handle to a flag that the column's check writes during the pass")]
struct TookValue(Rc<Cell<bool>>);

/// A check that takes every value. The column asks it about an empty value as it takes its own.
fn notes_the_column(took: &TookValue, open: &Option<u8>) -> Validity<Option<u8>> {
    if open.is_none() {
        took.0.set(true);
    }
    Validity::Ok
}

/// Whether a column's record names a panel whose flyout the host closed.
fn records_an_ended_flyout(ctx: &egui::Context) -> bool {
    FlyoutRecords::with(ctx, |records| records.0.values().any(|(_, record)| record.ended.is_some()))
}

impl Ending {
    /// The host over `panels`, with the flyout of panel 1 open.
    fn new(panels: Vec<u8>, disabled: bool) -> Self {
        let host = Ending { disabled, ..Ending::default() };
        host.panels.replace(panels);
        host.open.set(Some(1));
        host
    }

    fn fixture(&self) -> Fixture {
        let host = self.clone();
        let mut fixture = Fixture::new(move |ui| {
            if host.hidden.get() {
                return;
            }
            let column = Column::new(vec![Group::new(host.panels.borrow().clone(), 0)]);
            let mut now = host.open.get();
            if catch_unwind(AssertUnwindSafe(|| host.show(ui, &column, &mut now))).is_err() {
                host.caught.set(host.caught.get() + 1);
                overlay::end_popups(ui.ctx());
            }
            host.open.set(now);
        });
        fixture.room(SCREEN).settle();
        assert!(self.ran.borrow().contains(&1), "the bound value shows the flyout");
        fixture
    }

    fn show(&self, ui: &mut egui::Ui, column: &Column<u8>, open: &mut Option<u8>) {
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
        let rows = |_: &u8| {
            if self.menu_fails.get() {
                resume_unwind(Box::new("the menu's rows fail"));
            }
            Vec::new()
        };
        let ctx = ui.ctx().clone();
        let spec = |panel: &u8| {
            if self.spec_fails.get() && records_an_ended_flyout(&ctx) {
                self.spec_fails.set(false);
                self.locked.set(false);
                resume_unwind(Box::new("the panel's spec fails"));
            }
            if self.fails_late.get() && self.took.0.get() {
                self.fails_late.set(false);
                resume_unwind(Box::new("the panel's spec fails before the flyout shows"));
            }
            named(panel)
        };
        self.took.0.set(false);
        let locked = self.locked.get();
        with_env(
            ui,
            |overrides| {
                overrides.read_only = Some(locked && !self.disabled);
                overrides.enabled = Some(!(locked && self.disabled));
            },
            |ui| {
                let open = Bind::bound(open).check_with(self.took.clone(), notes_the_column);
                IconicColumn::new("Panels", global("iconic column", "ending"), column, open, &spec)
                    .within(screen())
                    .mode(if self.rail.get() { IconicMode::Rail } else { IconicMode::Flyouts })
                    .icon_menu(&rows)
                    .show_flyouts_at(ui, place, |group, at, ui, _| {
                        let (GroupAt::Show(rect), Some(&panel)) = (at, group.active_panel()) else { return None };
                        self.ran.borrow_mut().push(panel);
                        if self.fails.get() == Some(panel) {
                            // Unwinds as a panic does, without a message in the test's output.
                            resume_unwind(Box::new("the flyout's content fails"));
                        }
                        Panel::new("Flyout").show_at(ui, rect, |_, _| ());
                        None
                    });
            },
        );
    }

    /// Panel 1's content fails once in the column that takes no edits, and the frames the close waits go by. The content
    /// works from then on, so only the column keeps its flyout closed.
    fn end_locked(&self, fixture: &mut Fixture) {
        self.locked.set(true);
        self.fails.set(Some(1));
        fixture.idle(12);
        assert_eq!((self.caught.get(), self.open.get()), (1, Some(1)), "the content fails once and the value still names its panel");
        self.fails.set(None);
        self.ran.borrow_mut().clear();
    }
}

/// A column that takes no edits is hidden for longer than its memory lasts, and the flyout the host closed before stays
/// closed when the column shows again.
#[trial]
fn an_ended_flyout_stays_closed_after_its_locked_column_was_hidden() {
    for disabled in [false, true] {
        let host = Ending::new(vec![0, 1], disabled);
        let mut fixture = host.fixture();
        host.end_locked(&mut fixture);
        host.hidden.set(true);
        fixture.idle(4).advance(5.0).idle(4);
        host.hidden.set(false);
        fixture.idle(4);
        assert!(host.ran.borrow().is_empty(), "disabled {disabled}: the flyout stays closed after the column was hidden");
        host.open.set(None);
        fixture.idle(1);
        host.open.set(Some(1));
        fixture.idle(4);
        assert!(!host.ran.borrow().is_empty(), "disabled {disabled}: a value that names the panel anew opens the flyout");
    }
}

/// A column that takes edits when it shows again opens the flyout its value names: the value may have named the panel anew
/// while the column was hidden.
#[trial]
fn a_column_that_takes_edits_when_it_shows_again_opens_the_flyout_its_value_names() {
    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.end_locked(&mut fixture);
    host.hidden.set(true);
    fixture.idle(4).advance(5.0).idle(4);
    host.locked.set(false);
    host.hidden.set(false);
    fixture.idle(4);
    assert_eq!(host.open.get(), Some(1), "the value goes on naming the panel");
    assert!(!host.ran.borrow().is_empty(), "and its flyout shows");
}

/// A value that names no panel while the column is a rail opens the flyout when it names the panel again and the column
/// opens flyouts, and an ended panel that is in another column keeps the value.
#[trial]
fn a_rail_and_a_column_without_the_panel_leave_the_value_to_the_host() {
    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.end_locked(&mut fixture);
    host.rail.set(true);
    fixture.idle(2);
    host.open.set(None);
    fixture.idle(1);
    host.rail.set(false);
    host.open.set(Some(1));
    fixture.idle(4);
    assert!(!host.ran.borrow().is_empty(), "a value that names the panel anew opens the flyout");

    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.end_locked(&mut fixture);
    host.panels.replace(vec![0]);
    host.locked.set(false);
    fixture.idle(4);
    assert_eq!(host.open.get(), Some(1), "a column without the panel does not clear the value");
    host.panels.replace(vec![0, 1]);
    fixture.idle(4);
    assert_eq!(host.open.get(), None, "the column the panel comes back to clears it");
    assert!(host.ran.borrow().is_empty(), "and opens nothing");
}

/// Another panic in the run of a read-only column, here from the rows of an icon's menu, leaves the flyout the host closed
/// before it closed.
#[trial]
fn an_ended_flyout_stays_closed_after_another_panic_in_its_read_only_column() {
    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.end_locked(&mut fixture);
    let icon = fixture.by_label("Brushes").expect("the icon of panel 1").rect.center();
    host.menu_fails.set(true);
    fixture.frame(vec![moved(icon)]).frame(vec![secondary(icon, true)]).frame(vec![secondary(icon, false)]).idle(4);
    assert_eq!(host.caught.get(), 2, "the rows of the icon's menu fail once");
    fixture.idle(12);
    assert_eq!(host.caught.get(), 2, "and in no later pass");
    assert!(host.ran.borrow().is_empty(), "the flyout stays closed after the other panic");
    fixture.click_at(icon).settle();
    assert!(!host.ran.borrow().is_empty(), "a click on the icon opens the flyout again");
}

/// The column takes edits right after another panic in its run: it clears the value and opens nothing.
#[trial]
fn a_column_that_takes_edits_after_another_panic_clears_the_ended_value() {
    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.end_locked(&mut fixture);
    let icon = fixture.by_label("Brushes").expect("the icon of panel 1").rect.center();
    host.menu_fails.set(true);
    fixture.frame(vec![moved(icon)]).frame(vec![secondary(icon, true)]).frame(vec![secondary(icon, false)]);
    for _ in 0..4 {
        if host.caught.get() == 1 {
            fixture.idle(1);
        }
    }
    assert_eq!(host.caught.get(), 2, "the rows of the icon's menu fail");
    host.locked.set(false);
    fixture.idle(4);
    assert_eq!(host.open.get(), None, "the column clears the value");
    assert!(host.ran.borrow().is_empty(), "and opens nothing");
}

/// The host opens the panel anew right after the column cleared the value: the flyout shows.
#[trial]
fn a_value_that_names_the_panel_right_after_the_clear_opens_its_flyout() {
    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.fails.set(Some(1));
    fixture.idle(1);
    assert_eq!(host.caught.get(), 1, "the flyout's content fails");
    host.fails.set(None);
    host.ran.borrow_mut().clear();
    fixture.idle(1);
    assert_eq!(host.open.get(), None, "the column clears the value");
    host.open.set(Some(1));
    fixture.idle(4);
    assert_eq!(host.open.get(), Some(1), "the value goes on naming the panel");
    assert!(host.ran.borrow().contains(&1), "and its flyout shows");
}

/// The run that finds the flyout ended fails after it took the close, and the column takes edits in the next: it clears
/// the value and opens nothing.
#[trial]
fn a_panic_in_the_run_that_finds_the_flyout_ended_keeps_the_end() {
    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.locked.set(true);
    host.fails.set(Some(1));
    fixture.idle(1);
    assert_eq!(host.caught.get(), 1, "the flyout's content fails");
    host.fails.set(None);
    host.ran.borrow_mut().clear();
    // A pass without the column, so the second panic ends no popup that was still shown.
    host.hidden.set(true);
    fixture.idle(1);
    host.hidden.set(false);
    host.spec_fails.set(true);
    fixture.idle(1);
    assert_eq!((host.caught.get(), host.locked.get()), (2, false), "the run that finds the flyout ended fails");
    fixture.idle(4);
    assert_eq!((host.caught.get(), host.open.get()), (2, None), "the column clears the value");
    assert!(host.ran.borrow().is_empty(), "and opens nothing");
}

/// The panel whose flyout the host closed leaves the column, and the value names the panel that takes its cell: that
/// panel's flyout opens.
#[trial]
fn a_neighbor_that_takes_the_cell_of_an_ended_flyout_opens_its_own() {
    for locked in [false, true] {
        let host = Ending::new(vec![0, 1, 2], false);
        let mut fixture = host.fixture();
        host.locked.set(locked);
        host.fails.set(Some(1));
        fixture.idle(1);
        assert_eq!(host.caught.get(), 1, "locked {locked}: the content of the first flyout fails");
        host.ran.borrow_mut().clear();
        host.panels.replace(vec![0, 2]);
        host.open.set(Some(2));
        fixture.idle(6);
        assert_eq!((host.caught.get(), host.open.get()), (1, Some(2)), "locked {locked}: the value goes on naming the neighbor");
        assert!(host.ran.borrow().contains(&2), "locked {locked}: the neighbor's flyout shows");
    }
}

/// A panel takes the cell of the open flyout, and the run ends in a panic before the popup shows the new panel: the value
/// goes on naming that panel, and its flyout opens.
#[trial]
fn a_neighbor_whose_flyout_a_panic_kept_from_showing_opens_it() {
    let host = Ending::new(vec![0, 1, 2], false);
    let mut fixture = host.fixture();
    host.ran.borrow_mut().clear();
    host.panels.replace(vec![0, 2]);
    host.open.set(Some(2));
    host.fails_late.set(true);
    fixture.idle(1);
    assert_eq!(host.caught.get(), 1, "the run fails after the column took the value");
    assert!(!host.ran.borrow().contains(&2), "and before the neighbor's flyout shows");
    fixture.idle(6);
    assert_eq!((host.caught.get(), host.open.get()), (1, Some(2)), "the value goes on naming the neighbor");
    assert!(host.ran.borrow().contains(&2), "and its flyout shows");
}

/// A click on the icon of a panel that the binding's check refuses, or for which it gives the panel whose flyout is open,
/// leaves that flyout open, and the clicked panel's content runs in no pass.
#[trial]
fn the_content_of_a_panel_the_check_refuses_or_replaces_never_runs() {
    type Check = fn(&Option<u8>) -> Validity<Option<u8>>;
    let refuses: Check = |open| if *open == Some(1) { Validity::Refuse(Message::new("The flyout stays as it is")) } else { Validity::Ok };
    let replaces: Check = |open| if *open == Some(1) { Validity::Fix(Some(0)) } else { Validity::Ok };
    for (name, check) in [("refuses", refuses), ("replaces", replaces)] {
        let open = Rc::new(Cell::new(Some(0)));
        let ran: Rc<RefCell<Vec<u8>>> = Rc::default();
        let (seen, runs) = (Rc::clone(&open), Rc::clone(&ran));
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
        let mut fixture = Fixture::new(move |ui| {
            let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
            let mut now = seen.get();
            IconicColumn::new("Panels", global("iconic column", "checked"), &column, Bind::bound(&mut now).check(check), &spec)
                .within(screen())
                .show_flyouts_at(ui, place, |group, at, ui, _| {
                    runs.borrow_mut().extend(group.active_panel());
                    let GroupAt::Show(rect) = at else { return None };
                    Panel::new("Flyout").show_at(ui, rect, |_, _| ());
                    None
                });
            seen.set(now);
        });
        fixture.room(SCREEN).settle();
        assert!(ran.borrow().contains(&0), "{name}: the bound value shows the flyout");
        ran.borrow_mut().clear();
        let icon = fixture.by_label("Swatches").expect("the Swatches icon").rect.center();
        fixture.click_at(icon).settle();
        assert_eq!(open.get(), Some(0), "{name}: the value names the first panel");
        assert!(!ran.borrow().contains(&1), "{name}: the clicked panel's content does not run: {:?}", ran.borrow());
        assert!(ran.borrow().contains(&0), "{name}: the first panel's flyout stays open");
    }
}

/// `forget_column_flyouts` drops the record of one column, and `forget_flyouts` those of every column of a dock.
#[trial]
fn forgetting_a_column_leaves_the_records_of_the_others() {
    let fixture = Fixture::new(|_| ());
    let ctx = fixture.ctx();
    let dock = global("iconic column", "forgotten");
    let (first, second) = (dock.with("first"), dock.with("second"));
    let record = FlyoutRecord { open: None, ended: Some(PanelKey::of(&1_u8)) };
    FlyoutRecords::write(ctx, (dock, first), record);
    FlyoutRecords::write(ctx, (dock, second), record);
    forget_column_flyouts(ctx, first);
    assert_eq!(FlyoutRecords::read(ctx, first), FlyoutRecord::default(), "the column's record goes");
    assert_eq!(FlyoutRecords::read(ctx, second), record, "the other column of the dock keeps its own");
    forget_flyouts(ctx, dock);
    assert_eq!(FlyoutRecords::read(ctx, second), FlyoutRecord::default(), "the dock's columns lose theirs together");
}

/// A popup shows another flyout than the one a moved record names it for: that record no longer names the popup.
#[trial]
fn reusing_a_popup_clears_the_moved_flyouts_open_record() {
    let fixture = Fixture::new(|_| ());
    let ctx = fixture.ctx();
    let dock = global("iconic column", "reused popup");
    let (column, moved) = (dock.with("column"), dock.with("moved"));
    let ended = dock.with("ended");
    let old = OpenFlyout { column, cell: 0, panel: PanelKey::of(&1_u8) };
    FlyoutRecords::write(ctx, (dock, moved), FlyoutRecord { open: Some(old), ended: None });
    FlyoutRecords::write(ctx, (dock, ended), FlyoutRecord { open: Some(old), ended: Some(old.panel) });

    let new = OpenFlyout { panel: PanelKey::of(&2_u8), ..old };
    FlyoutRecords::note_open(ctx, dock, new);

    assert!(FlyoutRecords::with(ctx, |records| !records.0.contains_key(&moved)));
    assert_eq!(FlyoutRecords::read(ctx, ended), FlyoutRecord { open: None, ended: Some(old.panel) });
    assert_eq!(FlyoutRecords::read(ctx, column).open, Some(new));
}

/// `place_flyouts` moves a record to another dock, drops one without a place and one that the value names no longer, and
/// leaves those of the other docks.
#[trial]
fn placing_flyouts_moves_records_between_docks() {
    let fixture = Fixture::new(|_| ());
    let ctx = fixture.ctx();
    let dock = global("iconic column", "placed flyouts");
    let (revealed, other) = (dock.with("revealed"), dock.with("other"));
    let (from, to, missing, outside) = (dock.with("from"), revealed.with("to"), revealed.with("missing"), other.with("outside"));
    let panel = PanelKey::of(&1_u8);
    let record = FlyoutRecord { open: None, ended: Some(panel) };
    FlyoutRecords::write(ctx, (dock, from), record);
    FlyoutRecords::write(ctx, (revealed, missing), record);
    // It stays with the column that the first record moves to.
    FlyoutRecords::write(ctx, (revealed, to), FlyoutRecord { ended: Some(PanelKey::of(&2_u8)), ..record });
    FlyoutRecords::write(ctx, (other, outside), record);

    place_flyouts(ctx, &[dock, revealed], Some(panel), |(_, column), _| (column != missing).then_some((revealed, to)));

    FlyoutRecords::with(ctx, |records| {
        assert_eq!(records.0.get(&to), Some(&(revealed, record)));
        assert_eq!(records.0.get(&outside), Some(&(other, record)));
        assert!(!records.0.contains_key(&from));
        assert!(!records.0.contains_key(&missing));
    });
}

/// The panel whose flyout the host closed moves to another cell before the column runs again: its flyout stays closed.
#[trial]
fn an_ended_flyout_stays_closed_when_its_panel_moves_to_another_cell() {
    let host = Ending::new(vec![0, 1], false);
    let mut fixture = host.fixture();
    host.fails.set(Some(1));
    fixture.idle(1);
    host.panels.replace(vec![1]);
    fixture.idle(6);
    assert_eq!((host.caught.get(), host.open.get()), (1, None), "the content fails once and the column clears the value");
}

/// A group at `rect` with a host button in its header at `header_place` (as an app's Cycle Display Sizes button shows
/// there), and a search field and a button in its body; it reports the two buttons' ids.
fn host_group(ui: &mut egui::Ui, rect: Rect, header_place: HeaderPlace, header: &Cell<Option<Id>>, body: &Cell<Option<Id>>) {
    let titles = Titles::from_content(vec![PanelTitle::new(PanelKey::new(1), "Swatches")]);
    let group = DockGroup::new(1usize, titles, PanelKey::new(1))
        .header_place(header_place)
        .extra(|ui, _| header.set(Some(IconButton::new(IconId::new("settings")).label("Cycle").show(ui).id)));
    group.show_at(ui, rect, |ui, _| {
        let mut search = String::new();
        TextField::new("Search", Bind::bound(&mut search)).show(ui);
        body.set(Some(Button::new("Snap").show(ui).id));
    });
}

/// A click on an icon opens its flyout with the focus on the first control of the group's body: not on a host button
/// before the tab strip in the group's header, and not in a field a key would type into.
#[trial]
fn an_opened_flyout_focuses_its_panels_body_not_the_groups_header() {
    assert_opened_flyout_focuses_body(HeaderPlace::Start);
}

/// The same with the host button after the tabs, where the header shows it in rows of its own.
#[trial]
fn an_opened_flyout_focuses_its_panels_body_with_end_placed_header_items() {
    assert_opened_flyout_focuses_body(HeaderPlace::end(0.5));
}

/// Opens the flyout of a [`host_group`] with its host button at `header_place` and checks where the focus goes.
fn assert_opened_flyout_focuses_body(header_place: HeaderPlace) {
    let (open, header, body) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let (seen, in_header, in_body) = (Rc::clone(&open), Rc::clone(&header), Rc::clone(&body));
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
    let mut fixture =
        Fixture::new(move |ui| {
            let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
            let mut now = seen.get();
            IconicColumn::new("Panels", global("iconic column", "first focus"), &column, Bind::bound(&mut now), &spec)
                .within(screen())
                .show_flyouts_at(ui, place, |_, at, ui, _| {
                    if let GroupAt::Show(rect) = at {
                        host_group(ui, rect, header_place, &in_header, &in_body);
                    }
                    None
                });
            seen.set(now);
        });
    fixture.room(SCREEN).settle();
    let icon = fixture.by_label("Swatches").expect("the Swatches icon").rect.center();
    fixture.click_at(icon).settle();
    assert_eq!(open.get(), Some(1), "the icon opens its flyout");
    let (header, body) = (header.get().expect("the group's header shows its host button"), body.get().expect("the body shows its stop"));
    let focused = fixture.focused_stop().map(|(id, _)| id);
    assert_ne!(focused, Some(header), "the header's host button does not take the focus");
    assert_eq!(focused, Some(body), "the body's first control after its search field takes the focus");
}

/// The button inside the popover the flyout's panel opens on the dialog host.
const STOP_TEXT: &str = "Stop color";

/// A popover on the dialog host, opened at `at`; it finishes with Cancel once it closes.
struct StopPopover {
    at: Pos2,
}

impl StackDialog for StopPopover {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("stop popover")
    }

    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let mut open = true;
        let shown = Popover::new("Stop", Bind::bound(&mut open)).at_point(self.at).show(ui, |ui, _| {
            Button::new(STOP_TEXT).show(ui);
        });
        shown.output.closed.map(|_| DialogResult::Cancel)
    }
}

/// With Auto-Collapse Iconic Panels on, a popover that a button in the open flyout opens on the dialog host is a child
/// of the flyout: the flyout stays open while the popover opens, takes the focus and takes a press, and Escape closes
/// only the popover. A press away from both then closes the flyout. The popover closes only through the host: closing
/// the flyout leaves it open.
#[trial]
fn a_popover_a_flyout_opens_on_the_dialog_host_leaves_the_flyout_open() {
    let open = Rc::new(Cell::new(None));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let (seen, hosted) = (Rc::clone(&open), Rc::clone(&host));
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
        let mut now = seen.get();
        IconicColumn::new("Panels", global("iconic column", "popover"), &column, Bind::bound(&mut now), &spec)
            .within(screen())
            .auto_collapse(true)
            .show_flyouts_at(ui, place, |_, at, ui, _| {
                let GroupAt::Show(rect) = at else { return None };
                let button = ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| Button::new("Edit stop").show(ui)).inner;
                if clicked(&button) {
                    hosted.borrow_mut().open_in(ui.ctx(), StopPopover { at: rect.right_top() });
                }
                None
            });
        seen.set(now);
        hosted.borrow_mut().run(ui);
    });
    fixture.room(SCREEN).settle();
    let icon = fixture.by_label("Swatches").expect("the Swatches icon").rect.center();
    fixture.click_at(icon).settle();
    assert_eq!(open.get(), Some(1), "the icon opens its flyout");

    let button = fixture.by_label("Edit stop").expect("the flyout's button").rect.center();
    fixture.click_at(button).settle();
    assert!(host.borrow().is_open::<StopPopover>(), "the button opens the popover");
    let inside = fixture.by_label(STOP_TEXT).expect("the popover's button");
    assert_eq!(fixture.tree().focused_key(), inside.node, "the popover takes the focus");
    assert_eq!(open.get(), Some(1), "the flyout stays open while the popover opens and takes the focus");

    fixture.click_at(inside.center()).settle();
    assert!(host.borrow().is_open::<StopPopover>(), "a press inside the popover leaves it open");
    assert_eq!(open.get(), Some(1), "and is no press outside the flyout");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!host.borrow().is_open::<StopPopover>(), "Escape closes the popover");
    assert_eq!(open.get(), Some(1), "and leaves the flyout open");

    let away = Pos2::new(SCREEN.x - 10.0, SCREEN.y - 10.0);
    fixture.click_at(away).settle();
    assert_eq!(open.get(), None, "a press away from the flyout closes it");

    // One press away closes both the popover and the flyout; the next popover opened from the flyout stays open.
    fixture.click_at(icon).settle();
    fixture.click_at(button).settle();
    assert!(host.borrow().is_open::<StopPopover>(), "the button opens the popover again");
    fixture.click_at(away).settle();
    assert!(!host.borrow().is_open::<StopPopover>(), "a press away from both closes the popover");
    assert_eq!(open.get(), None, "and the flyout");
    fixture.click_at(icon).settle();
    fixture.click_at(button).settle();
    assert!(host.borrow().is_open::<StopPopover>(), "a popover opened after both closed together stays open");
    assert_eq!(open.get(), Some(1), "and so does its flyout");

    // The app closes the flyout: the popover is the dialog host's, and closes only through it.
    open.set(None);
    fixture.settle();
    assert!(host.borrow().is_open::<StopPopover>(), "closing the flyout leaves the host's popover open");
    fixture.click_at(away).settle();
    assert!(!host.borrow().is_open::<StopPopover>(), "a press away closes the popover");
}

/// The top edge and the free top corner grow the flyout upward on either window edge: the bottom and the column-side
/// edge stay, the column-side edge has no grip, and the new top is kept as an offset from the icons, so it survives
/// another group's flyout and reopening.
#[trial]
fn flyout_top_edge_and_free_top_corner_grow_it_upward() {
    for right in [false, true] {
        let mut d = Flyouts::new(&[&[1, 2], &[3]], right, screen());
        d.open("Swatches");
        let before = d.rect();
        assert!(before.top() > 40.0, "room above the second group's flyout: {before:?}");
        let from = top_edge(before, before.center().x);
        d.drag(from, Vec2::new(0.0, -30.0));
        let raised = d.rect();
        assert!(near(raised.top(), before.top() - 30.0), "right={right}: {before:?} -> {raised:?}");
        assert!(near(raised.bottom(), before.bottom()), "right={right}: {before:?} -> {raised:?}");
        assert!(near(raised.width(), before.width()), "right={right}: {before:?} -> {raised:?}");
        let group = d.group(1);
        assert!(group.flyout_height.is_some_and(|height| near(height, raised.height())), "{:?} for {raised:?}", group.flyout_height);
        assert!(group.flyout_offset.is_some_and(|offset| near(offset, -30.0)), "{:?}", group.flyout_offset);
        assert_eq!(group.flyout_width, None, "a vertical drag leaves the width following the column");
        assert_eq!(d.group(0).flyout_offset, None, "another group keeps its own placement");

        // The edge facing the column has no grip: a drag there leaves the flyout as it is.
        let (column_side, away) =
            if right { (raised.right_center() - Vec2::new(0.5, 0.0), 30.0) } else { (raised.left_center() + Vec2::new(0.5, 0.0), -30.0) };
        d.drag(column_side, Vec2::new(away, 0.0));
        assert_eq!(d.rect(), raised, "right={right}: the column-side edge does not resize");

        // The free top corner moves the canvas-side edge and the top together.
        let corner = if right { raised.left_top() + Vec2::new(2.0, 0.5) } else { raised.right_top() + Vec2::new(-2.0, 0.5) };
        let direction = if right { -1.0 } else { 1.0 };
        d.drag(corner, Vec2::new(direction * 40.0, -10.0));
        let grown = d.rect();
        assert!(near(grown.width(), raised.width() + 40.0), "right={right}: {raised:?} -> {grown:?}");
        assert!(near(grown.top(), raised.top() - 10.0), "right={right}: {raised:?} -> {grown:?}");
        assert!(near(grown.bottom(), before.bottom()), "right={right}: {raised:?} -> {grown:?}");
        let column_edge = |rect: Rect| if right { rect.right() } else { rect.left() };
        assert!(near(column_edge(grown), column_edge(before)), "right={right}: the column side stays");

        // Another group's flyout keeps its own placement; this one comes back where it was.
        d.open("Brushes");
        assert!(near(d.rect().top(), d.icon_rect("Brushes").top()), "another group stays aligned with its icons");
        d.open("Swatches");
        assert_eq!(d.rect(), grown, "right={right}: reopening gives the same rect");
    }
}

#[trial]
fn flyout_height_does_not_follow_the_docked_group_height() {
    let mut automatic = Flyouts::new(&[&[1]], true, screen());
    automatic.open("Brushes");
    let automatic_height = automatic.rect().height();

    let mut d = Flyouts::new(&[&[1]], true, screen());
    d.apply(Action::resize_group(1, Some(40.0)));
    d.open("Brushes");
    let before = d.rect();
    assert!(near(before.height(), automatic_height));

    d.drag(Pos2::new(before.center().x, before.bottom() - 0.5), Vec2::new(0.0, 60.0));
    let group = d.group(0);
    assert!(group.flyout_height.is_some_and(|height| near(height, before.height() + 60.0)));
    assert_eq!(group.height, Some(40.0));

    let flyout_height = group.flyout_height;
    d.apply(Action::resize_group(1, Some(300.0)));
    assert_eq!(d.group(0).flyout_height, flyout_height);
    assert!(near(d.rect().height(), before.height() + 60.0));

    let mut zero = Flyouts::new(&[&[1]], true, screen());
    zero.apply(Action::resize_flyout_height(1, Some(0.0)));
    zero.open("Brushes");
    let minimum = zero.sizes();
    assert!(near(zero.rect().height(), minimum.strip + minimum.least));
}

/// The top grip is the standard one, inside the edge: a press inside it resizes; a press below it reaches the
/// tab strip and drags the group.
#[trial]
fn the_flyout_top_handle_is_a_band_that_leaves_the_strip_its_drags() {
    let mut d = Flyouts::new(&[&[1], &[3]], false, screen());
    d.open("Swatches");
    let before = d.rect();
    let reach = d.grip_reach();
    let from = Pos2::new(before.center().x, before.top() + reach - 1.0);
    d.drag(from, Vec2::new(0.0, -20.0));
    let raised = d.rect();
    assert!(near(raised.top(), before.top() - 20.0), "{before:?} -> {raised:?}");
    assert!(near(raised.bottom(), before.bottom()), "{before:?} -> {raised:?}");
    assert!(!d.strip_dragged.get(), "a press inside the grip leaves the strip alone");
    let below = Pos2::new(raised.center().x, raised.top() + reach + 2.0);
    assert!(below.y < raised.top() + STRIP, "the press lands on the strip");
    d.drag(below, Vec2::new(200.0, 100.0));
    assert!(d.strip_dragged.get(), "a press below the grip drags the group by its strip");
}

/// A saved offset that would put the flyout above the bounds or below them is clamped there, and a group without one
/// aligns its flyout with its icons.
#[trial]
fn a_saved_flyout_offset_stays_inside_the_bounds() {
    let within = screen();
    let mut d = Flyouts::new(&[&[1], &[3]], false, within);
    d.open("Swatches");
    let aligned = d.rect();
    assert!(near(aligned.top(), d.icon_rect("Swatches").top()), "with no offset the flyout aligns with its icons");
    for offset in [-100_000.0, 100_000.0] {
        d.apply(Action::move_flyout_top(3, Some(offset)));
        let rect = d.rect();
        assert!(within.contains_rect(rect), "{offset}: {rect:?} in {within:?}");
        assert!(near(rect.height(), aligned.height()), "{offset}: {aligned:?} -> {rect:?}");
    }
    d.apply(Action::move_flyout_top(3, None));
    assert_eq!(d.rect(), aligned);
}

/// Dragging the top edge down past the minimum stops at the minimum height with the bottom fixed; the saved offset
/// matches where the top stopped, and reopening keeps that rectangle.
#[trial]
fn a_top_edge_drag_down_stops_at_the_minimum_height() {
    let mut d = Flyouts::new(&[&[1], &[3]], false, screen());
    d.open("Swatches");
    let before = d.rect();
    let from = top_edge(before, before.center().x);
    d.drag(from, Vec2::new(0.0, 2000.0));
    let small = d.rect();
    let sizes = d.sizes();
    assert!(near(small.height(), sizes.strip + sizes.least), "{before:?} -> {small:?}");
    assert!(near(small.bottom(), before.bottom()), "{before:?} -> {small:?}");
    let group = d.group(1);
    let icons = d.icon_rect("Swatches").top();
    assert!(group.flyout_offset.is_some_and(|offset| near(offset, small.top() - icons)), "{:?} for {small:?}", group.flyout_offset);
    assert!(group.flyout_height.is_some_and(|height| near(height, small.height())), "{:?} for {small:?}", group.flyout_height);
    d.open("Brushes");
    d.open("Swatches");
    assert_eq!(d.rect(), small);
}

/// The flyout of a panel with a least height shows its strip and the panel's whole least body: as it opens over a body
/// that measures less, after a drag of its edge past that height, with a lower height saved for its group and under a
/// growth limit. Another panel of the group shrinks to the dock's own least height, and bounds lower than the panel's
/// least height hold its flyout.
#[trial]
fn a_flyout_is_never_shorter_than_its_strip_and_its_panels_least_height() {
    let mut d = Flyouts::new(&[&[1, 5]], false, screen());
    let sizes = d.sizes();
    let (least, dock_least) = (sizes.open_strip() + CHANNELS_LEAST, sizes.open_strip() + sizes.least);
    assert!(least > dock_least + 1.0, "the panel's least height is over the dock's: {least}, {dock_least}");
    d.open("Channels");
    let before = d.rect();
    assert!(before.height() > least + 30.0, "the flyout has room to shrink: {before:?}");
    d.drag(top_edge(before, before.center().x), Vec2::new(0.0, before.height() - least - 20.0));
    assert!(near(d.rect().height(), least + 20.0), "a drag that ends above the least height counts: {:?}", d.rect());
    d.drag(top_edge(d.rect(), before.center().x), Vec2::new(0.0, 2000.0));
    let small = d.rect();
    assert!(near(small.height(), least), "a drag past the least height stops there: {small:?}, {least}");
    assert!(near(small.bottom(), before.bottom()), "the bottom edge stays: {before:?} -> {small:?}");

    d.apply(Action::resize_flyout_height(1, Some(0.0)));
    assert!(near(d.rect().height(), least), "a lower height saved shows at the least: {:?}", d.rect());
    d.open("Brushes");
    assert!(near(d.rect().height(), dock_least), "the other panel of the group has the dock's least height: {:?}", d.rect());

    let mut alone = Flyouts::new(&[&[5]], false, screen());
    alone.open("Channels");
    assert!(near(alone.rect().height(), least), "it opens at the least height: {:?}", alone.rect());

    let mut minimized = Flyouts::new(&[&[5]], false, screen());
    minimized.apply(Action::set_minimized(5, true));
    minimized.open("Channels");
    assert!(near(minimized.rect().height(), dock_least), "a minimized group uses the dock's least height: {:?}", minimized.rect());

    let taller = one_line(&sizes) + 40.0;
    let (limited, _) =
        flyout_height_under(move |_| PanelSpec::new("Swatches").limits(SizeLimits::at_least(Vec2::new(0.0, taller))).flyout_growth(0.0));
    let wanted = sizes.open_strip() + taller;
    assert!(near(limited, wanted), "a growth limit under the least height gives way to it: {limited}, {wanted}");

    let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCREEN.x, least - 30.0));
    let mut low = Flyouts::new(&[&[5]], false, bounds);
    low.open("Channels");
    assert!(bounds.contains_rect(low.rect()), "low bounds hold the flyout: {:?}", low.rect());
}

/// In bounds shorter than the least height, a flyout with a saved offset stays inside them, a top drag cannot push
/// it out, and its width still resizes.
#[trial]
fn a_flyout_with_an_offset_in_a_short_viewport_stays_inside_and_resizes_its_width() {
    for height in [20.0, 50.0] {
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCREEN.x, height));
        let mut d = Flyouts::new(&[&[1]], false, bounds);
        d.apply(Action::move_flyout_top(1, Some(-300.0)));
        d.open("Brushes");
        let before = d.rect();
        assert!(bounds.contains_rect(before), "{height}: {before:?}");
        let from = top_edge(before, before.center().x);
        d.drag(from, Vec2::new(0.0, -500.0));
        assert!(bounds.contains_rect(d.rect()), "{height}: {:?}", d.rect());
        let corner = d.rect().right_bottom() - Vec2::new(2.0, 2.0);
        d.drag(corner, Vec2::new(60.0, 0.0));
        let after = d.rect();
        assert!(near(after.width(), before.width() + 60.0), "{height}: {before:?} -> {after:?}");
        assert!(bounds.contains_rect(after), "{height}: {after:?}");
    }
}

/// The body height a panel asks for docked in a column, well above what its one-line body measures.
const DOCKED: f32 = 260.0;

/// A panel with a one-line body that asks for [`DOCKED`] in a dock column, its flyout `height` tall; the other panel
/// asks for no height.
fn docked_tall(height: FlyoutHeight) -> impl Fn(&u8) -> PanelSpec {
    move |panel| match panel {
        0 => PanelSpec::new("Swatches").heights(DockHeights::new(DOCKED)).flyout_height(height),
        _ => PanelSpec::new("Brushes"),
    }
}

/// What a group with a one-line body measures in the trials: its strip, the body's padding and a line, four strips.
fn one_line(sizes: &DockSizes) -> f32 {
    sizes.strip * 4.0
}

/// The height of the flyout of the [`docked_tall`] panel at `height`, whose group measures [`one_line`], and the dock
/// sizes it showed in.
fn flyout_height_of(height: FlyoutHeight) -> (f32, DockSizes) {
    flyout_height_under(docked_tall(height))
}

/// The height of the flyout of the panel "Swatches" of `spec`, whose group measures [`one_line`], and the dock sizes it
/// showed in.
fn flyout_height_under(spec: impl Fn(&u8) -> PanelSpec + 'static) -> (f32, DockSizes) {
    let shown = Rc::new(Cell::new(None));
    let (seen, open) = (Rc::clone(&shown), Cell::new(None));
    let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![0], 0)]);
        let measured = one_line(&StyleCx::with_root(ui.ctx(), DockSizes::style));
        let mut now = open.get();
        IconicColumn::new("Panels", global("iconic column", "flyout height"), &column, Bind::bound(&mut now), &spec)
            .within(screen())
            .show_flyouts_at(ui, place, |_, at, _, _| match at {
                GroupAt::Measure(_) => Some(measured),
                GroupAt::Show(rect) => {
                    seen.set(Some(rect));
                    None
                }
            });
        open.set(now);
    });
    fixture.room(SCREEN).settle();
    let icon = fixture.by_label("Swatches").expect("the Swatches icon").rect.center();
    fixture.click_at(icon).settle();
    (shown.get().expect("the flyout is open").height(), StyleCx::with_root(fixture.ctx(), DockSizes::style))
}

/// A panel's flyout growth limits the docked height its flyout opens with too, and a growth that is no height limits
/// nothing.
#[trial]
fn a_flyout_growth_limits_the_docked_height_a_flyout_opens_with() {
    const GROWTH: f32 = 20.0;
    let under = |growth: f32| flyout_height_under(move |panel| docked_tall(FlyoutHeight::Docked)(panel).flyout_growth(growth));
    let (limited, sizes) = under(GROWTH);
    let measured = one_line(&sizes);
    assert!(near(limited, measured + GROWTH), "the flyout stops {GROWTH} over the {measured} its body measures: {limited}");
    for growth in [f32::NAN, -GROWTH] {
        assert_eq!(under(growth).0, flyout_height_of(FlyoutHeight::Docked).0, "a growth of {growth} limits nothing");
    }
}

/// A panel that asks for a tall docked height opens a flyout at least that tall by default; with
/// `FlyoutHeight::Content` its flyout is as tall as its one-line body measures, while docked in a column its group
/// keeps the docked height.
#[trial]
fn a_content_tall_flyout_ignores_the_docked_height_that_its_docked_group_keeps() {
    let (by_default, sizes) = flyout_height_of(FlyoutHeight::Docked);
    let (docked, measured) = (DOCKED + sizes.strip, one_line(&sizes));
    assert!(measured < docked && measured > sizes.strip + sizes.least, "the body measures between the least and the docked height");
    assert!(near(by_default, docked), "by default the flyout takes the docked height: {by_default} for {docked}");
    let (content, _) = flyout_height_of(FlyoutHeight::Content);
    assert!(near(content, measured), "a content-tall flyout is as tall as its body measures: {content} for {measured}");

    let rects = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&rects);
    let spec = docked_tall(FlyoutHeight::Content);
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![0], 0), Group::new(vec![1], 0)]);
        let mut shown = Vec::new();
        DockColumn::new("Panels", global("dock column", "flyout height"), &column, &spec).show_groups(ui, |group, rect, _, _| {
            shown.push((group.panels.first().copied(), rect));
        });
        *seen.borrow_mut() = shown;
    });
    fixture.room(SCREEN).settle();
    let group = rects.borrow().iter().find(|(panel, _)| *panel == Some(0)).map(|(_, rect)| *rect).expect("the docked group shows");
    assert!(near(group.height(), docked), "docked in a column the group keeps its docked height: {group:?} for {docked}");
}

/// A panel that asks for a flyout wider than its column opens one that wide, while another panel of the same group keeps
/// the column's width, also when the asking panel's least width is over it; the ask is held to the asking panel's most
/// width, a width the user gave the group wins over both, and a width that is no width asks for nothing.
#[trial]
fn a_panel_can_ask_for_the_width_its_flyout_opens_with() {
    let width_in = |name: &'static str, asked: Option<f32>, given: Option<f32>, limits: SizeLimits| {
        let shown = Rc::new(Cell::new(None));
        let (seen, open) = (Rc::clone(&shown), Cell::new(None));
        let mut fixture = Fixture::new(move |ui| {
            let mut group = Group::new(vec![0, 1], 0);
            group.flyout_width = given;
            let column = Column::new(vec![group]);
            let spec = |panel: &u8| match (panel, asked) {
                (0, Some(width)) => PanelSpec::new("Swatches").flyout_width(width).limits(limits),
                (0, None) => PanelSpec::new("Swatches"),
                _ => PanelSpec::new("Brushes"),
            };
            let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
            let mut now = open.get();
            IconicColumn::new("Panels", global("iconic column", "flyout width"), &column, Bind::bound(&mut now), &spec)
                .within(screen())
                .show_flyouts_at(ui, place, |_, at, _, _| match at {
                    GroupAt::Measure(_) => Some(DOCKED),
                    GroupAt::Show(rect) => {
                        seen.set(Some(rect));
                        None
                    }
                });
            open.set(now);
        });
        fixture.room(SCREEN).settle();
        let icon = fixture.by_label(name).expect("the panel's icon").rect.center();
        fixture.click_at(icon).settle();
        shown.get().expect("the flyout is open").width()
    };
    const LEAST: f32 = 120.0;
    let width_at = |name, asked, given, least| width_in(name, asked, given, SizeLimits::at_least(Vec2::new(least, 0.0)));
    let width_of = |name, asked, given| width_at(name, asked, given, LEAST);
    let column = width_of("Swatches", None, None);
    let wide = column + 80.0;
    assert!(near(width_of("Swatches", Some(wide), None), wide), "the flyout opens as wide as its panel asks");
    assert!(near(width_of("Brushes", Some(wide), None), column), "the other panel of the group keeps the column's width");
    // Asks and gifts on either side of the column's width, and a width under every least.
    let (over, narrower, narrowest, tiny) = (column + 30.0, column - 20.0, column - 60.0, LEAST / 2.0);
    assert!(near(width_at("Brushes", Some(wide), None, over), column), "nor does the asking panel's least width widen it");
    assert!(near(width_at("Swatches", Some(column), None, over), over), "a panel's least width holds in its own flyout");
    let capped = SizeLimits::at_most(Vec2::new(narrower, SCREEN.y));
    assert!(near(width_in("Brushes", Some(narrowest), None, capped), narrower), "a panel's most width still caps the column's");
    let held = SizeLimits::at_most(Vec2::new(over, SCREEN.y));
    assert!(near(width_in("Swatches", Some(wide), None, held), over), "the ask is held to the asking panel's most width");
    assert!(near(width_of("Swatches", Some(narrower), None), column), "a narrower ask leaves the column's width");
    assert!(near(width_of("Swatches", Some(wide), Some(over)), over), "the width the user gave wins");
    assert!(near(width_of("Swatches", Some(wide), Some(tiny)), LEAST), "a width given stays at least the panel's least");
    assert!(near(width_of("Swatches", Some(f32::NAN), None), column), "no width asks for nothing");
}

/// The names of the panels of the tall-body trials, which set no heights.
const TALL: [&str; 8] = ["One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight"];
/// What the body of a flyout in the tall-body trial measures.
const TALL_BODY: f32 = 300.0;
/// The room below the last group's icon in the short-window trial.
const ROOM_BELOW: f32 = 200.0;
/// How much shorter than that room the body of the flyout that fits measures, and how much taller the one that does not.
const OVERFLOW: f32 = 40.0;

/// What [`tall_flyouts`] returns: the fixture, the panel whose flyout is open (the trial sets it) and the rect the open
/// flyout's body showed in, last pass.
type TallFlyouts = (Fixture, Rc<Cell<Option<u8>>>, Rc<Cell<Option<Rect>>>);

/// A column of the [`TALL`] panels, each in a group of its own, on the left window edge; its flyouts stay inside the
/// bounds `within` holds and their bodies measure the height `body` holds. Returns the fixture, the panel whose flyout
/// is open (the trial sets it) and the rect the open flyout's body showed in, last pass.
fn tall_flyouts(within: &Rc<Cell<Rect>>, body: &Rc<Cell<f32>>) -> TallFlyouts {
    let (open, shown) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let (bounds, measures, now, seen) = (Rc::clone(within), Rc::clone(body), Rc::clone(&open), Rc::clone(&shown));
    let mut column = Column::new((0..TALL.len() as u8).map(|panel| Group::new(vec![panel], 0)).collect());
    column.iconic = true;
    let mut fixture = Fixture::new(move |ui| {
        let current = now.get();
        let mut opened = current;
        IconicColumn::new("Panels", global("iconic column", "tall flyouts"), &column, Bind::bound(&mut opened), &|panel: &u8| {
            PanelSpec::new(TALL[usize::from(*panel) % TALL.len()])
        })
        .edge(DockEdge::Start)
        .opens(Side::End)
        .within(bounds.get())
        .show_flyouts_at(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y)), |group, at, ui, _| {
            match at {
                GroupAt::Measure(_) => return Some(measures.get()),
                GroupAt::Show(rect) => {
                    if group.active_panel().is_some_and(|panel| Some(*panel) == current) {
                        seen.set(Some(rect));
                    }
                    Panel::new("Flyout").show_at(ui, rect, |_, _| ());
                }
            }
            None
        });
        now.set(opened);
    });
    fixture.room(SCREEN).settle();
    (fixture, open, shown)
}

/// Closes the open flyout of [`tall_flyouts`] and opens the last group's.
fn reopen_last(fixture: &mut Fixture, open: &Cell<Option<u8>>) {
    open.set(None);
    fixture.settle();
    open.set(Some(TALL.len() as u8 - 1));
    fixture.settle();
}

/// A flyout whose body measures taller than the room below its group's icons moves up to stay inside the bounds, as
/// tall as the body (or as the bounds when those are shorter): it is not cut to the room below its top with the rest
/// of its body laid out below the bounds. The panels set no heights, so the group's height does not give the room.
#[trial]
fn a_flyout_taller_than_the_room_below_its_icons_moves_up_inside_the_bounds() {
    let (within, body) = (Rc::new(Cell::new(screen())), Rc::new(Cell::new(TALL_BODY)));
    let (mut fixture, open, shown) = tall_flyouts(&within, &body);
    let last = TALL[TALL.len() - 1];
    let icon = fixture.by_label(last).expect("the last group's icon").rect;
    for height in [icon.bottom() + 8.0, 200.0] {
        // The bounds end just below the last icon, or are shorter than the body.
        let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCREEN.x, height));
        within.set(bounds);
        reopen_last(&mut fixture, &open);
        let rect = shown.get().expect("the last group's flyout is open");
        let wanted = TALL_BODY.min(bounds.height());
        assert!(bounds.bottom() - icon.top() < TALL_BODY, "the bounds leave less room below the icon than the body takes: {icon:?} in {bounds:?}");
        assert!(bounds.contains_rect(rect), "{height}: the flyout {rect:?} stays inside {bounds:?}");
        assert!(rect.height() > wanted || near(rect.height(), wanted), "{height}: the flyout {rect:?} takes the body's height {wanted}");
        assert!(rect.top() < icon.top(), "{height}: the flyout {rect:?} moves up from its icon {icon:?}");
    }
}

/// On a short window a flyout whose body fits below its group's icons keeps its top at the icons, and one whose body
/// is taller than the room below them moves up only by what it overflows, its bottom on the bounds' bottom: neither
/// takes the whole height of the bounds over the column's other icons.
#[trial]
fn a_flyout_on_a_short_window_moves_up_only_by_its_overflow() {
    let (within, body) = (Rc::new(Cell::new(screen())), Rc::new(Cell::new(TALL_BODY)));
    let (mut fixture, open, shown) = tall_flyouts(&within, &body);
    let icon = fixture.by_label(TALL[TALL.len() - 1]).expect("the last group's icon").rect;
    let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCREEN.x, icon.top() + ROOM_BELOW));
    within.set(bounds);
    let sizes = StyleCx::with_root(fixture.ctx(), DockSizes::style);
    let least = sizes.strip + sizes.least;
    assert!(icon.top() - OVERFLOW > bounds.top(), "the bounds leave room above the icon for the taller flyout to move up: {icon:?}");
    for over in [-OVERFLOW, OVERFLOW] {
        let height = ROOM_BELOW + over;
        assert!(height > least, "{over}: the body {height} measures taller than the flyout's least height {least}");
        body.set(height);
        reopen_last(&mut fixture, &open);
        let rect = shown.get().expect("the last group's flyout is open");
        // A body that fits stays at the icon's top; a taller one moves up by its overflow alone.
        let top = icon.top() - over.max(0.0);
        assert!(near(rect.height(), height), "{over}: the flyout {rect:?} takes its body's height {height}");
        assert!(near(rect.top(), top), "{over}: the flyout {rect:?} has its top at {top}, below the icon {icon:?} or up by its overflow");
        assert!(bounds.contains_rect(rect), "{over}: the flyout {rect:?} stays inside {bounds:?}");
    }
}

/// Each icon group's grip strip has its own room at the group's top: across the group, below the bar or the group
/// before it and above the group's first icon, overlapping no icon. A drag that starts on a grip moves its whole
/// group, as a drag on an icon moves its panel.
#[trial]
fn a_groups_grip_lies_above_its_icons_and_its_drag_moves_the_group() {
    let overlap = |a: Rect, b: Rect| {
        let both = a.intersect(b);
        both.width() > 0.0 && both.height() > 0.0
    };
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = Fixture::hosted(|ui| {
            let mut column = Column::new(vec![Group::new(vec![1, 2], 0), Group::new(vec![3], 0)]);
            column.iconic = true;
            let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
            let output = IconicColumn::new("Panels", global("iconic column", "grips"), &column, Bind::kept(), &named)
                .within(screen())
                .show_flyouts_at(ui, place, |_, _, _, _| None);
            Some(output.into())
        });
        fixture.direction(direction).room(SCREEN).settle();
        let id = fixture.root_id().expect("the column shows");
        let grips = [0, 1].map(|group| fixture.part_rect(id, GRIP.at(group)).expect("each group has its grip"));
        let icon_rect = |label: &str| fixture.by_label(label).expect("the panel's icon").rect;
        let (brushes, layers, swatches) = (icon_rect("Brushes"), icon_rect("Layers"), icon_rect("Swatches"));
        assert!(grips[0].top() > 0.0, "{direction:?}: the first grip is under the bar: {grips:?}");
        assert!(grips[0].bottom() <= brushes.top(), "{direction:?}: the first grip is above its group's first icon");
        assert!(layers.bottom() <= grips[1].top(), "{direction:?}: the second grip is below the first group");
        assert!(grips[1].bottom() <= swatches.top(), "{direction:?}: the second grip is above its group's first icon");
        for grip in grips {
            assert!(grip.x_range().contains(brushes.center().x), "{direction:?}: the grip runs across the group: {grip:?}");
            for cell in [brushes, layers, swatches] {
                assert!(!overlap(grip, cell), "{direction:?}: {grip:?} overlaps the icon {cell:?}");
            }
        }
        assert!(!overlap(grips[0], grips[1]), "{direction:?}: the grips overlap");

        for (grip, anchor) in grips.into_iter().zip([1, 3]) {
            fixture.drag_hold_at(grip.center(), Vec2::new(RAIL * 2.0, 0.0));
            let unit = drag::active::<GroupDrag<u8>>(fixture.ctx()).map(|drag| drag.unit.clone());
            assert_eq!(unit, Some(DragUnit::Group(anchor)), "{direction:?}: a drag on the grip moves its group");
            fixture.release_at(grip.center() + Vec2::new(RAIL * 2.0, 0.0)).settle();
        }
    }
}

/// The icon groups take drops as an expanded column's groups do: the middle of a group joins its tabs, the separator
/// between two groups is the seam between them and wins there, the top of the first group stacks above it, and the
/// bottom of the last group, down through the column's empty foot, stacks below it.
#[trial]
fn icon_groups_take_the_drops_of_an_expanded_columns_groups() {
    let dock = global("iconic column", "spots");
    let probes: Rc<RefCell<Vec<Pos2>>> = Rc::default();
    let found: Rc<RefCell<Vec<Option<DockSpot<u8>>>>> = Rc::default();
    let (asked, seen) = (Rc::clone(&probes), Rc::clone(&found));
    let mut fixture = Fixture::hosted(move |ui| {
        let mut column = Column::new(vec![Group::new(vec![1, 2], 0), Group::new(vec![3], 0)]);
        column.iconic = true;
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
        let output = IconicColumn::new("Panels", dock, &column, Bind::kept(), &named).within(screen()).show_flyouts_at(ui, place, |_, _, _, _| None);
        // The registry a drop reads is the previous pass's.
        *seen.borrow_mut() = asked.borrow().iter().map(|at| DockTargets::<u8>::resolve(ui.ctx(), dock, *at).map(|(spot, _)| spot)).collect();
        Some(output.into())
    });
    fixture.room(SCREEN).settle();
    let rect_of = |label: &str| fixture.by_label(label).expect("the panel's icon").rect;
    let (brushes, layers, swatches) = (rect_of("Brushes"), rect_of("Layers"), rect_of("Swatches"));
    let grip = |group: u64| fixture.root_id().and_then(|id| fixture.part_rect(id, GRIP.at(group))).expect("the group's grip");
    let (first, second) = (grip(0), grip(1));
    let x = brushes.center().x;
    *probes.borrow_mut() = vec![
        Pos2::new(x, brushes.bottom()),
        Pos2::new(x, (layers.bottom() + second.top()) / 2.0),
        Pos2::new(x, first.center().y),
        Pos2::new(x, swatches.center().y),
        Pos2::new(x, swatches.bottom() + 2.0 * swatches.height()),
    ];
    fixture.idle(2);
    let found = found.borrow().clone();
    assert_eq!(found[0], Some(DockSpot::group(1, DockSide::Center)), "the middle of a group joins its tabs");
    assert_eq!(found[1], Some(DockSpot::seam(1, 3)), "the separator is the seam between the groups");
    assert_eq!(found[2], Some(DockSpot::group(1, DockSide::Top)), "the first group's top stacks above it");
    assert_eq!(found[3], Some(DockSpot::group(3, DockSide::Center)), "a one-icon group keeps its middle for the join");
    assert_eq!(found[4], Some(DockSpot::group(3, DockSide::Bottom)), "the foot under the icons stacks below the last group");
}

/// The ticks of a grip strip in `shapes`: the quads of the one mesh that lies inside `strip`, and their colour.
pub(crate) fn grip_ticks(shapes: &[egui::Shape], strip: Rect) -> Option<(Vec<Rect>, egui::Color32)> {
    shapes.iter().find_map(|shape| {
        let egui::Shape::Mesh(mesh) = shape else { return None };
        let quads: Vec<Rect> = mesh.vertices.chunks(4).map(|quad| Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())).collect();
        let inside = !quads.is_empty() && quads.iter().all(|quad| strip.expand(EPS).contains_rect(*quad));
        inside.then(|| (quads, mesh.vertices.first().map_or(egui::Color32::TRANSPARENT, |v| v.color)))
    })
}

/// Checks the marks of a grip strip: several upright ticks of one size, evenly apart, centred on the strip and in the
/// theme's `grip` ink, which stands apart from the panel `panel` (photocraft#16406).
pub(crate) fn assert_grip_ticks(ticks: &[Rect], ink: egui::Color32, strip: Rect, panel: craft_theme::Rgba, grip: craft_theme::Rgba, what: &str) {
    assert!(ticks.len() > 1, "{what}: a row of marks: {ticks:?}");
    let first = ticks[0];
    assert!(first.height() > first.width(), "{what}: the ticks stand upright: {ticks:?}");
    for tick in ticks {
        assert!(
            equals_token(tick.width(), first.width()) && equals_token(tick.height(), first.height()),
            "{what}: the marks are one size: {ticks:?}"
        );
    }
    let gap = ticks[1].min.x - ticks[0].max.x;
    assert!(gap > 0.0 && ticks.windows(2).all(|w| equals_token(w[1].min.x - w[0].max.x, gap)), "{what}: evenly apart: {ticks:?}");
    let run = ticks.iter().fold(Rect::NOTHING, |run, tick| run.union(*tick));
    assert!((run.center().x - strip.center().x).abs() <= 0.5, "{what}: centred across the strip: {run:?} in {strip:?}");
    assert!(
        (run.center().y - (strip.center().y + GRIP_ABOVE / 2.0)).abs() <= 0.5,
        "{what}: below the strip's middle, keeping more room above: {run:?} in {strip:?}"
    );
    let [r, g, b, a] = grip.0;
    assert_eq!(ink, egui::Color32::from_rgba_unmultiplied(r, g, b, a), "{what}: the ticks are in the theme's line.grip {grip:?}");
    assert_ne!(grip.0[..3], panel.0[..3], "{what}: the grip ink {grip:?} stands apart from the panel {panel:?}");
}

/// The grip above each icon group is the references' row of upright ticks, not a line: ten separate marks in the
/// theme's grip ink, the same under the pointer.
#[trial]
fn a_groups_grip_is_a_row_of_upright_ticks_in_the_grip_ink() {
    let mut fixture =
        Fixture::hosted(|ui| {
            let mut column = Column::new(vec![Group::new(vec![1, 2], 0), Group::new(vec![3], 0)]);
            column.iconic = true;
            let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
            let output = IconicColumn::new("Panels", global("iconic column", "ticks"), &column, Bind::kept(), &named)
                .within(screen())
                .show_flyouts_at(ui, place, |_, _, _, _| None);
            Some(output.into())
        });
    fixture.room(SCREEN).settle();
    let id = fixture.root_id().expect("the column shows");
    let (panel, grip, tight) =
        StyleCx::with_root(fixture.ctx(), |cx| (cx.tokens.color.surface.panel, cx.tokens.color.line.grip, cx.tokens.space.gap.tight));
    for group in [0, 1] {
        let strip = fixture.part_rect(id, GRIP.at(group)).expect("each group has its grip");
        let shapes = fixture.frame_shapes();
        let (ticks, ink) = grip_ticks(&shapes, strip).expect("the grip paints its ticks");
        assert_grip_ticks(&ticks, ink, strip, panel, grip, &format!("group {group}"));
        let run = ticks.iter().fold(Rect::NOTHING, |run, tick| run.union(*tick));
        let (above, below) = (run.top() - strip.top(), strip.bottom() - run.bottom());
        assert!(
            grows_with(tight, below) && equals_token(above - below, GRIP_ABOVE),
            "group {group}: the marks keep space.gap.tight ({tight}) off the strip's bottom and {GRIP_ABOVE} points more off its top: {run:?} in {strip:?}"
        );
        fixture.frame(vec![egui::Event::PointerMoved(strip.center())]);
        let hovered = fixture.frame_shapes();
        let (_, hover_ink) = grip_ticks(&hovered, strip).expect("the grip paints its ticks under the pointer");
        assert_eq!(hover_ink, ink, "group {group}: the ticks keep their ink under the pointer");
    }
}

/// An app that sets `DockGripMarks::Hidden` at its root: its groups' grip strips paint no marks, keep their place and
/// still take a drag, and the first icon stands as far below the strip as with the marks shown.
#[trial]
fn hidden_grip_marks_paint_nothing_and_the_strip_still_drags() {
    let build = |look: DockGripMarks| {
        let mut fixture = Fixture::hosted(move |ui| {
            let mut column = Column::new(vec![Group::new(vec![1, 2], 0)]);
            column.iconic = true;
            let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, SCREEN.y));
            let output = with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| {
                    IconicColumn::new("Panels", global("iconic column", "grip marks"), &column, Bind::kept(), &named)
                        .within(screen())
                        .show_flyouts_at(ui, place, |_, _, _, _| None)
                },
            );
            Some(output.into())
        });
        fixture.room(SCREEN).settle();
        let id = fixture.root_id().expect("the column shows");
        let strip = fixture.part_rect(id, GRIP.at(0)).expect("the group has its grip strip");
        (fixture, strip)
    };
    let (mut shown, shown_strip) = build(DockGripMarks::Shown);
    let shapes = shown.frame_shapes();
    assert!(grip_ticks(&shapes, shown_strip).is_some_and(|(ticks, _)| !ticks.is_empty()), "the default paints marks");

    let (mut hidden, strip) = build(DockGripMarks::Hidden);
    let shapes = hidden.frame_shapes();
    assert!(grip_ticks(&shapes, strip).is_none(), "Hidden paints no marks");
    assert!(
        strip.height() > 0.0 && strip.height() <= shown_strip.height() + EPS,
        "the strip stays, no taller than with marks: {strip:?} against {shown_strip:?}"
    );
    hidden.drag_hold_at(strip.center(), Vec2::new(RAIL * 2.0, 0.0));
    let unit = drag::active::<GroupDrag<u8>>(hidden.ctx()).map(|drag| drag.unit.clone());
    assert_eq!(unit, Some(DragUnit::Group(1)), "a drag on the hidden grip's strip moves its group");
    hidden.release_at(strip.center() + Vec2::new(RAIL * 2.0, 0.0)).settle();
}

/// The icons of the two groups of a collapsed column `width` wide whose groups stand apart by `separator`: the fixture,
/// the column's id and the panel whose flyout is open.
fn separated(separator: IconGroupSeparator, width: f32) -> (Fixture, Id, Rc<Cell<Option<u8>>>) {
    let open = Rc::new(Cell::new(None));
    let seen = Rc::clone(&open);
    let mut fixture = Fixture::hosted(move |ui| {
        let mut column = Column::new(vec![Group::new(vec![1, 2], 0), Group::new(vec![3], 0)]);
        column.iconic = true;
        let place = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, SCREEN.y));
        let mut now = seen.get();
        let output =
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(separator);
                },
                |ui| {
                    IconicColumn::new("Panels", global("iconic column", "rule"), &column, Bind::bound(&mut now), &named)
                        .within(screen())
                        .show_flyouts_at(ui, place, |_, _, _, _| None)
                },
            );
        seen.set(now);
        Some(output.into())
    });
    fixture.room(SCREEN).settle();
    let id = fixture.root_id().expect("the column shows");
    (fixture, id, open)
}

/// An app's `IconGroupSeparator::Rule` (VectorCraft's): no grip strips, so the first icon stands higher than under grip
/// strips; one level edge rule lies in the middle of the room between the two groups, short of the column's sides, and
/// none over the first group. Each group keeps a bare grip band, as production's: the first group's over its first
/// icon's top edge, a later group's over the room above it and its first icon's top edge. A drag from a band moves the
/// group, from an icon below the band, the first included, only that icon's panel; a click in the band opens no flyout
/// (the band takes the press there, as production's did), a click below it does, in a narrow and in a wide column.
#[trial]
fn icon_groups_apart_by_a_rule_show_one_level_rule_between_them() {
    let (gripped, gripped_id, _) = separated(IconGroupSeparator::Grip, RAIL);
    let gripped_first = gripped.part_rect(gripped_id, CELL.at(0)).expect("the first icon under grips");
    let (mut fixture, id, _) = separated(IconGroupSeparator::Rule, RAIL);
    let border = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.color.line.border);
    let shapes = fixture.frame_shapes();
    let level: Vec<(Pos2, Pos2, egui::Color32)> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points: [a, b], stroke } if (a.y - b.y).abs() < EPS => Some((*a, *b, stroke.color)),
            _ => None,
        })
        .collect();
    let cell = |at: u64| fixture.part_rect(id, CELL.at(at)).expect("the icon shows");
    let band = |group: u64| fixture.part_rect(id, GRIP.at(group)).expect("each group keeps a grip band");
    let (first, last, next) = (cell(0), cell(1), cell(2));
    let (top, lower) = (band(0), band(1));
    assert!(first.top() < gripped_first.top(), "the first icon {first:?} stands higher than under a grip strip {gripped_first:?}");
    for (group, band) in [top, lower].into_iter().enumerate() {
        assert!(grip_ticks(&shapes, band).is_none(), "group {group}: the band shows no marks");
    }
    assert!(
        near(top.top(), first.top()) && top.bottom() > first.top() && top.bottom() < first.center().y,
        "the first band {top:?} is the top edge of {first:?}"
    );
    assert!(
        near(lower.top(), last.bottom()) && lower.bottom() > next.top() && lower.bottom() < next.center().y,
        "the later band {lower:?} covers the room from {last:?} and the top edge of {next:?}"
    );
    assert!(!level.iter().any(|(a, _, _)| a.y < first.bottom()), "no rule over the first group: {level:?}");
    let between: Vec<_> = level.iter().filter(|(a, _, _)| a.y > last.bottom() && a.y < next.top()).collect();
    let [(a, b, ink)] = between.as_slice() else { panic!("one rule between the groups: {level:?}") };
    let middle = (last.bottom() + next.top()) / 2.0;
    assert!(near(a.y, middle), "the rule {a:?} lies in the middle of the room from {last:?} to {next:?}");
    let (left, right) = (a.x.min(b.x), a.x.max(b.x));
    let span = right - left;
    assert!(left > 0.0 && right < RAIL && span > RAIL - span, "the rule reaches across the column, short of its sides: {a:?} to {b:?}");
    let [r, g, bl, al] = border.0;
    assert_eq!(*ink, egui::Color32::from_rgba_unmultiplied(r, g, bl, al), "the rule is in line.border");
    for width in [RAIL, WIDE_COLUMN] {
        let (mut fixture, id, open) = separated(IconGroupSeparator::Rule, width);
        let cell = |at: u64| fixture.part_rect(id, CELL.at(at)).expect("the icon shows");
        let band = |group: u64| fixture.part_rect(id, GRIP.at(group)).expect("each group keeps a grip band");
        let (first, last, next, top, lower) = (cell(0), cell(1), cell(2), band(0), band(1));
        let in_top = Pos2::new(first.center().x, top.center().y);
        let drags = [
            (in_top, DragUnit::Group(1)),
            (Pos2::new(next.center().x, (last.bottom() + next.top()) / 2.0), DragUnit::Group(3)),
            (Pos2::new(next.center().x, (next.top() + lower.bottom()) / 2.0), DragUnit::Group(3)),
            (first.center(), DragUnit::Panel(1)),
            (last.center(), DragUnit::Panel(2)),
            (next.center(), DragUnit::Panel(3)),
        ];
        for (from, unit) in drags {
            fixture.drag_hold_at(from, Vec2::new(SCREEN.x / 2.0, 0.0));
            let dragged = drag::active::<GroupDrag<u8>>(fixture.ctx()).map(|drag| drag.unit.clone());
            assert_eq!(dragged, Some(unit.clone()), "{width} wide: a drag from {from:?} moves {unit:?}");
            fixture.release_at(from + Vec2::new(SCREEN.x / 2.0, 0.0)).settle();
        }
        fixture.click_at(in_top).idle(3);
        assert_eq!(open.get(), None, "{width} wide: a click in the band opens no flyout");
        fixture.click_at(first.center()).idle(3);
        assert_eq!(open.get(), Some(1), "{width} wide: a click on the first icon below the band opens its flyout");
    }
}

/// The surface shapes painted around the open flyout of a column that is `framed` (a flush dock's): the rects whose
/// rect holds the flyout's body.
fn flyout_surfaces(framed: bool) -> Vec<egui::epaint::RectShape> {
    let shown: Rc<Cell<Option<Rect>>> = Rc::default();
    let seen = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
        let mut open = Some(0_u8);
        IconicColumn::new("Panels", global("iconic column", "docked flyout"), &column, Bind::bound(&mut open), &spec).framed(framed).show_flyouts(
            ui,
            |_, at, ui, _| {
                let GroupAt::Show(rect) = at else { return None };
                seen.set(Some(rect));
                Panel::new("Flyout").show_at(ui, rect, |_, _| ());
                None
            },
        );
    });
    fixture.room(Vec2::new(RAIL, 300.0)).settle();
    let body = shown.get().expect("the flyout shows");
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.rect.expand(EPS).contains_rect(body) && rect.rect.width() < body.width() + RAIL => Some(rect),
            _ => None,
        })
        .collect()
}

/// The flyout of a flush dock's column (`DockConfig::flush_docks`, VectorCraft's) stands as a docked column does:
/// square, with no shadow; a column of another dock opens a raised popup with rounded corners.
#[trial]
fn a_flush_docks_flyout_stands_square_with_no_shadow() {
    let raised = flyout_surfaces(false);
    assert!(raised.iter().any(|rect| rect.corner_radius != egui::CornerRadius::ZERO), "the popup flyout is rounded: {raised:?}");
    let docked = flyout_surfaces(true);
    assert!(!docked.is_empty(), "the docked flyout paints its surface");
    for rect in &docked {
        assert_eq!(rect.corner_radius, egui::CornerRadius::ZERO, "the docked flyout's surface is square: {rect:?}");
        assert!(rect.blur_width <= 0.0, "the docked flyout casts no shadow: {rect:?}");
    }
}

/// The parts of what the open flyout of the last of the [`TALL`] groups paints that show below `within`, when its body
/// measures `body` and the column is `framed`: the window goes on below the bounds, as a bar under a dock does.
fn painted_below(within: Rect, body: f32, framed: bool) -> Vec<Rect> {
    let mut column = Column::new((0..TALL.len() as u8).map(|panel| Group::new(vec![panel], 0)).collect());
    column.iconic = true;
    let mut fixture = Fixture::new(move |ui| {
        let mut open = Some(TALL.len() as u8 - 1);
        IconicColumn::new("Panels", global("iconic column", "flyout below the bounds"), &column, Bind::bound(&mut open), &|panel: &u8| {
            PanelSpec::new(TALL[usize::from(*panel) % TALL.len()])
        })
        .edge(DockEdge::Start)
        .opens(Side::End)
        .framed(framed)
        .within(within)
        .show_flyouts_at(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, within.height())), |_, at, ui, _| {
            match at {
                GroupAt::Measure(_) => return Some(body),
                GroupAt::Show(rect) => {
                    Panel::new("Flyout").show_at(ui, rect, |_, _| ());
                }
            }
            None
        });
    });
    fixture.room(SCREEN).settle();
    let below = Rect::from_min_max(Pos2::new(RAIL, within.bottom() + EPS), SCREEN.to_pos2());
    fixture
        .frame_clipped_shapes()
        .into_iter()
        .map(|(clip, shape)| shape.visual_bounding_rect().intersect(clip).intersect(below))
        .filter(|shown| shown.is_positive())
        .collect()
}

/// A flyout that reaches the bottom of its bounds paints nothing below them, a raised flyout's shadow included, whether
/// its body fits the bounds or measures taller than them: the bar a window shows under a dock keeps its pixels.
#[trial]
fn a_flyout_at_the_foot_of_its_bounds_paints_nothing_below_them() {
    let within = Rect::from_min_size(Pos2::ZERO, Vec2::new(SCREEN.x, SCREEN.y - 100.0));
    for framed in [true, false] {
        for body in [TALL_BODY, within.height() - 10.0, within.height(), within.height() + OVERFLOW] {
            let below = painted_below(within, body, framed);
            assert!(below.is_empty(), "framed {framed}, body {body}: the flyout paints below its bounds {within:?}: {below:?}");
        }
    }
}

/// The fills painted on the open panel's icon of a column beside tabs in `look`, with the colour of `surface.control`.
fn open_icon_fills(look: PanelTabLook) -> (Vec<egui::Color32>, egui::Color32) {
    let mut fixture = Fixture::hosted(move |ui| {
        let column = Column::new(vec![Group::new(vec![0, 1], 0)]);
        let mut open = Some(0_u8);
        let output = IconicColumn::new("Panels", global("iconic column", "open icon"), &column, Bind::bound(&mut open), &spec)
            .tab_look(look)
            .show_flyouts_at(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(RAIL, 300.0)), |_, _, _, _| None);
        Some(output.into())
    });
    fixture.room(SCREEN).settle();
    let id = fixture.root_id().expect("the column shows");
    let cell = fixture.part_rect(id, CELL.at(0)).expect("the open panel's icon");
    let control = StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.color.surface.control).0;
    let fills = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if cell.expand(EPS).contains_rect(rect.rect) && rect.fill != egui::Color32::TRANSPARENT => Some(rect.fill),
            _ => None,
        })
        .collect();
    (fills, egui::Color32::from_rgba_unmultiplied(control[0], control[1], control[2], control[3]))
}

/// Beside block tabs (`PanelTabLook::Block`, VectorCraft's) the open panel's icon shows on `surface.control`, as the
/// shown tab does; beside the other looks it keeps the accent's on look.
#[trial]
fn beside_block_tabs_the_open_icon_shows_on_the_control_surface() {
    let (block, control) = open_icon_fills(PanelTabLook::Block);
    assert!(block.contains(&control), "the open icon shows surface.control {control:?}: {block:?}");
    let (plain, _) = open_icon_fills(PanelTabLook::Plain);
    assert!(!plain.is_empty() && !plain.contains(&control), "beside plain tabs the open icon keeps its own fill: {plain:?}");
}
