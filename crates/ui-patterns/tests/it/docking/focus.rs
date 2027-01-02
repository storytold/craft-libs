//! The host's focus request: `DockArea::focus` moves key focus to the default stop in the body of the panel it names,
//! else to the body's first stop that is not a text entry, else to the group that shows it, as a press on the group's
//! empty body does.

use super::Numbered;
use craft_behavior::dock::{Action, Column, Floating, Group, Layout, Node, SplitSize, Workspace};
use craft_behavior::{Axis, PartKey};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, Props as _, Role, Show as _, Tracked, clicked};
use craft_ui::docking::{DockConfig, DockPanels};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

struct Panels;

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// What one pass of the area reported.
#[derive(Debug)]
struct Seen {
    focused: Option<usize>,
    picked: Option<usize>,
    actions: Vec<Action<usize>>,
}

/// The fixture, the host's focus request for the next pass, and each pass's report.
type TwoGroups = (Fixture, Rc<Cell<Option<usize>>>, Rc<RefCell<Vec<Seen>>>);

/// A dock of group A (panel 0) beside group B (panels 1 and 2, 1 shown) with `config`; the host's focus request for the
/// next pass goes in the cell, and each pass's report is pushed to the list.
fn two_groups(config: DockConfig) -> TwoGroups {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1, 2], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let request = Rc::new(Cell::new(None));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (asked, reported, specs) = (Rc::clone(&request), Rc::clone(&seen), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = Panels;
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone());
        if let Some(panel) = asked.take() {
            area = area.focus(panel);
        }
        let output = area.show(ui);
        reported.borrow_mut().push(Seen { focused: output.focused, picked: output.picked, actions: output.actions });
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, request, seen)
}

/// With the user's focus on group A, the host's request for panel 2 of group B moves key focus to B's stop (the one a
/// press on B's body focuses) and picks 2's tab; a key there reaches B. Guards against a request that picked the tab
/// but left key focus, and so the keys, in the group the user pressed last.
#[trial]
fn the_hosts_focus_request_moves_key_focus_to_the_panels_group_and_picks_its_tab() {
    let (mut fixture, request, seen) = two_groups(DockConfig::default());
    // A point in the empty body below a group's tab.
    let body = |fixture: &Fixture, name: &str| {
        let tab = fixture.by_label(name).expect("a group's tab").rect;
        Pos2::new(tab.center().x, tab.bottom() + 200.0)
    };
    let b_body = body(&fixture, "Panel 1");
    fixture.click_at(b_body).idle(1);
    let b_stop = fixture.focused_stop().expect("a press on B's body focuses B's stop");
    let a_body = body(&fixture, "Panel 0");
    fixture.click_at(a_body).idle(1);
    assert_ne!(fixture.focused_stop(), Some(b_stop), "a press on A's body moves focus to A's stop");
    assert_eq!(seen.borrow().last().and_then(|seen| seen.focused), Some(0), "A holds the focus");
    seen.borrow_mut().clear();

    request.set(Some(2));
    fixture.idle(2);
    assert_eq!(fixture.focused_stop(), Some(b_stop), "the request moves key focus to B's stop");
    {
        let seen = seen.borrow();
        assert!(seen.iter().any(|pass| pass.actions.contains(&Action::activate(2))), "the request picks 2's tab: {seen:?}");
        assert!(seen.iter().all(|pass| pass.picked.is_none()), "the host's pick is not the user's: {seen:?}");
        assert_eq!(seen.last().and_then(|pass| pass.focused), Some(2), "B holds the focus, with 2 shown: {seen:?}");
    }
    seen.borrow_mut().clear();

    fixture.key(Key::ArrowLeft, Modifiers::NONE).idle(1);
    fixture.key(Key::Space, Modifiers::NONE).idle(1);
    let picked = seen.borrow().iter().find_map(|pass| pass.picked);
    assert!(matches!(picked, Some(1 | 2)), "the keys reach B's tabs, not A's: {picked:?}");
}

/// Panel 0's body is a Play button that counts its activations; the other bodies are empty.
struct PlayBody(Rc<Cell<u32>>);

impl DockPanels<usize> for PlayBody {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == 0 && clicked(&Button::new("Play").show(ui)) {
            self.0.set(self.0.get() + 1);
        }
    }
}

/// With the user's focus on group B, the host's request for panel 0 puts key focus in 0's body, so a key reaches the
/// body's control and not A's tabs. Guards against a request that focused the group's tab row, where the body's keys
/// (a monitor's Space) never arrive.
#[trial]
fn the_hosts_focus_request_puts_key_focus_in_the_panels_body() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1, 2], 0));
    request_reaches_the_play_body(root, "Panel 1");
}

/// Panel 0 is a tab behind panel 1 in group A: the host's request for 0 still puts key focus in 0's body, so a key
/// reaches its control. Guards against a request that focused the body shown until its pick (FilmCraft's History
/// behind the Project panel, whose Left then never undid), and against the pick's next pass, which no longer asks.
#[trial]
fn the_hosts_focus_request_for_a_tab_behind_another_puts_key_focus_in_its_body() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![1, 0], 0), Node::tabs(vec![2], 0));
    request_reaches_the_play_body(root, "Panel 2");
}

/// With the user's focus on the group whose tab is `other` (a press on its body), the host's focus request for panel 0
/// moves key focus out of it, and Space reaches the Play button in 0's body.
fn request_reaches_the_play_body(root: Node<usize>, other: &str) {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (request, plays) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    let (asked, played, specs) = (Rc::clone(&request), Rc::clone(&plays), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = PlayBody(Rc::clone(&played));
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default());
        if let Some(panel) = asked.take() {
            area = area.focus(panel);
        }
        let _ = area.show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let tab = fixture.by_label(other).expect("the other group's tab").rect;
    fixture.click_at(Pos2::new(tab.center().x, tab.bottom() + 200.0)).idle(1);
    let other_stop = fixture.focused_stop().expect("a press on the other group's body focuses its stop");

    request.set(Some(0));
    fixture.idle(2);
    assert_ne!(fixture.focused_stop(), Some(other_stop), "the request moves key focus out of the other group");
    fixture.key(Key::Space, Modifiers::NONE).idle(1);
    assert!(plays.get() > 0, "Space reaches the control in 0's body");
}

/// Panel 0's body is a search field, then a Play button when `play` is set; the field's text is shared. With `snaps`
/// a Snap button comes before Play, and Play is the body's default stop.
struct SearchBody {
    search: Rc<RefCell<String>>,
    play: Option<Rc<Cell<u32>>>,
    snaps: Option<Rc<Cell<u32>>>,
}

impl DockPanels<usize> for SearchBody {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel != 0 {
            return;
        }
        TextField::new("Search", Bind::bound(&mut *self.search.borrow_mut())).show(ui);
        if let Some(snaps) = &self.snaps
            && clicked(&Button::new("Snap").show(ui))
        {
            snaps.set(snaps.get() + 1);
        }
        let play = if self.snaps.is_some() { Button::new("Play").default_stop() } else { Button::new("Play") };
        if let Some(plays) = &self.play
            && clicked(&play.show(ui))
        {
            plays.set(plays.get() + 1);
        }
    }
}

/// The host's focus request for panel 0, whose body is a search field and, with `play`, a Play button after it: the
/// fixture after the request, the field's text and the button's activations. With `snaps`, a Snap button sits between
/// them and Play is the body's default stop.
fn request_into_search_body(play: bool, snaps: Option<Rc<Cell<u32>>>) -> (Fixture, Rc<RefCell<String>>, Rc<Cell<u32>>) {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let (request, search, plays) = (Rc::new(Cell::new(None)), Rc::new(RefCell::new(String::new())), Rc::new(Cell::new(0)));
    let (asked, specs) = (Rc::clone(&request), Tracked::new(Numbered));
    let (typed, played) = (Rc::clone(&search), play.then(|| Rc::clone(&plays)));
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = SearchBody { search: Rc::clone(&typed), play: played.clone(), snaps: snaps.clone() };
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default());
        if let Some(panel) = asked.take() {
            area = area.focus(panel);
        }
        let _ = area.show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    request.set(Some(0));
    fixture.idle(2);
    (fixture, search, plays)
}

/// The host's request passes over a text entry in the body to its first other stop: Space reaches the Play button
/// after the search field, and nothing is typed into the field. Guards against a panel focus that put the caret in
/// the panel's search field, where Paste and the panel's keys went into the field (FilmCraft's Project panel).
#[trial]
fn the_hosts_focus_request_passes_over_a_text_entry_in_the_body() {
    let (mut fixture, search, plays) = request_into_search_body(true, None);
    fixture.key(Key::Space, Modifiers::NONE).idle(1);
    assert!(plays.get() > 0, "Space reaches the Play button after the field");
    assert!(search.borrow().is_empty(), "nothing goes into the field: {:?}", search.borrow());
}

/// The host's request lands on the body's default stop, past the stops before it: Space reaches Play, not the Snap
/// button ahead of it. Guards against a panel focus that took the first toolbar toggle over the area the panel's keys
/// belong to (FilmCraft's Timeline, whose Space plays and Left steps in the track area under its toolbar).
#[trial]
fn the_hosts_focus_request_lands_on_the_bodys_default_stop() {
    let snaps = Rc::new(Cell::new(0));
    let (mut fixture, _, plays) = request_into_search_body(true, Some(Rc::clone(&snaps)));
    fixture.key(Key::Space, Modifiers::NONE).idle(1);
    assert!(plays.get() > 0, "Space reaches the default Play button");
    assert_eq!(snaps.get(), 0, "the Snap button before it is passed over");
}

/// A body whose only stop is a text entry leaves the request's focus on the group's stop: typed text does not reach
/// the field.
#[trial]
fn the_hosts_focus_request_leaves_a_text_entry_only_body_to_the_groups_stop() {
    let (mut fixture, search, _) = request_into_search_body(false, None);
    assert!(fixture.focused_stop().is_some(), "the request focuses the group's stop");
    fixture.type_text("x").idle(1);
    assert!(search.borrow().is_empty(), "typed text does not reach the field: {:?}", search.borrow());
}

/// A titled header has no tab row: the request moves key focus to the shown panel's title, the group's stop, not to the
/// drag band, and the group holds the focus. Guards against a request that a titled group dropped, and against a stop
/// on the band, which carries no panel's key (L-233).
#[trial]
fn the_hosts_focus_request_focuses_a_titled_groups_shown_title() {
    let (mut fixture, request, seen) = two_groups(DockConfig::default().titled_headers(true));
    request.set(Some(2));
    fixture.idle(2);
    let tree = fixture.tree();
    let focused = tree.focused_key();
    assert_eq!(tree.role_of(focused), Some(Role::TAB), "a title holds key focus");
    assert_eq!(craft_ui::testing::access::name(tree, focused), Some("Panel 2"), "the shown panel's title holds key focus");
    assert_eq!(seen.borrow().last().and_then(|pass| pass.focused), Some(2), "B holds the focus, with 2 shown");
}

/// Floating window A (panel 10) overlaps floating window B (panel 20); the docked group shows panel 0.
const A_AT: Rect = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(400.0, 350.0));
const B_AT: Rect = Rect::from_min_max(Pos2::new(250.0, 180.0), Pos2::new(550.0, 430.0));

/// A docked group (panel 0) and the overlapping floating windows A and B, with the host's focus request in the cell.
fn two_windows() -> (Fixture, Rc<Cell<Option<usize>>>) {
    let window = |id, panel, at| Floating::new(id, Column::new(vec![Group::new(vec![panel], 0)]), at);
    let layout = Layout::new(Some(Node::tabs(vec![0], 0)), vec![window(100, 10, A_AT), window(101, 20, B_AT)]);
    let mut workspace = Arc::new(Workspace::new(layout));
    let request = Rc::new(Cell::new(None));
    let (asked, specs) = (Rc::clone(&request), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = Panels;
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default());
        if let Some(panel) = asked.take() {
            area = area.focus(panel);
        }
        let _ = area.show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, request)
}

/// With A in front, the host's focus request for B's panel brings B to the front: the overlap shows and hits B. The
/// request for A's panel brings A back, and one for the docked panel leaves the windows' order alone. Guards against
/// a revealed panel left under another floating window (FilmCraft's Text to Speech panel on a narration pick).
#[trial]
fn the_hosts_focus_request_brings_the_panels_floating_window_to_the_front() {
    let (mut fixture, request) = two_windows();
    let top_at = |fixture: &Fixture, at: Pos2| fixture.ctx().layer_id_at(at);
    let overlap = A_AT.intersect(B_AT).center();
    let (a_only, b_only) = (Pos2::new(A_AT.left() + 30.0, A_AT.bottom() - 30.0), Pos2::new(B_AT.right() - 30.0, B_AT.bottom() - 30.0));
    let (a, b) = (top_at(&fixture, a_only).expect("A's layer"), top_at(&fixture, b_only).expect("B's layer"));
    assert_ne!(a, b, "A and B are layers of their own");
    fixture.click_at(a_only).settle();
    assert_eq!(top_at(&fixture, overlap), Some(a), "a press on A brings it in front of B");

    request.set(Some(20));
    fixture.idle(2);
    assert_eq!(top_at(&fixture, overlap), Some(b), "the request for B's panel brings B in front of A");

    request.set(Some(10));
    fixture.idle(2);
    assert_eq!(top_at(&fixture, overlap), Some(a), "the request for A's panel brings A back");

    request.set(Some(0));
    fixture.idle(2);
    assert_eq!(top_at(&fixture, overlap), Some(a), "a docked panel's request leaves the windows' order alone");
}

/// The host's focus request for a panel whose group hides its tabs moves key focus to the mark that shows them, the
/// group's only stop.
#[trial]
fn the_hosts_focus_request_reaches_a_group_with_hidden_tabs() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1, 2], 0));
    let mut layout = Layout::new(Some(root), Vec::new());
    layout.apply(Action::set_tabs_hidden(1, true)).unwrap();
    let mut workspace = Arc::new(Workspace::new(layout));
    let request = Rc::new(Cell::new(None));
    let (asked, specs) = (Rc::clone(&request), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = Panels;
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default());
        if let Some(panel) = asked.take() {
            area = area.focus(panel);
        }
        area.show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    request.set(Some(1));
    fixture.idle(2);
    let part = fixture.focused_stop().and_then(|(_, part)| part).map(|part| part.key);
    assert_eq!(part, Some(PartKey::new("show_tabs")), "the request focuses the mark");
}

/// A press on the empty body of a group with hidden tabs moves key focus to the mark that shows them, as a press on the
/// empty body of a group with a tab row moves it to the row.
#[trial]
fn a_press_on_the_empty_body_of_a_group_with_hidden_tabs_focuses_its_mark() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1, 2], 0));
    let mut layout = Layout::new(Some(root), Vec::new());
    layout.apply(Action::set_tabs_hidden(1, true)).unwrap();
    let mut workspace = Arc::new(Workspace::new(layout));
    let specs = Tracked::new(Numbered);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let part = |fixture: &Fixture| fixture.focused_stop().and_then(|(_, part)| part).map(|part| part.key);
    fixture.click_at(Pos2::new(300.0, 400.0)).settle();
    assert_ne!(part(&fixture), Some(PartKey::new("show_tabs")), "the other group holds the focus");
    fixture.click_at(Pos2::new(900.0, 400.0)).settle();
    assert_eq!(part(&fixture), Some(PartKey::new("show_tabs")), "the press focuses the mark");
}
