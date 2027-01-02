//! A panel's documents are tabs of its group's strip after the panel tabs; a tab's swatch is a data colour before its
//! name.

use craft_behavior::dock::{Action, Layout, Node, Permissions, Workspace};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, BodyCx, PlainData, Role, Tracked};
use craft_ui::docking::{DockConfig, DockEvent, DockPanels, DockSource, PanelDocument, PanelSpec, PanelSpecs, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::pointer::{middle, moved};
use craft_ui::testing::{Fixture, Target, access, trial};
use egui::{Key, Modifiers, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// A list the trial and the body it hosts both see.
type Shared<T> = Rc<RefCell<Vec<T>>>;

const TIMELINE: u32 = 1;
const OTHER: u32 = 2;
/// A second panel with documents, beside the Timeline in the same group.
const TAKES: u32 = 3;
/// The panel stays open, but one of its two documents may close.
const ARCHIVE: u32 = 4;

/// The Timeline lists two compositions and Takes two takes; the other panel has none.
#[derive(PlainData)]
struct Specs;

impl PanelSpecs<u32> for Specs {
    fn spec(&self, panel: &u32) -> PanelSpec {
        match *panel {
            TIMELINE => PanelSpec::new("Timeline")
                .documents(vec![PanelDocument::new(1, "Comp 1").closable(true).shown(true), PanelDocument::new(2, "Comp 2").closable(true)]),
            TAKES => PanelSpec::new("Takes")
                .documents(vec![PanelDocument::new(3, "Take 1").closable(true), PanelDocument::new(4, "Take 2").closable(true)]),
            ARCHIVE => PanelSpec::new("Archive")
                .documents(vec![PanelDocument::new(5, "Index").closable(false).shown(true), PanelDocument::new(6, "Notes").closable(true)]),
            _ => PanelSpec::new("Effects"),
        }
    }

    fn permissions(&self, panel: &u32) -> Permissions {
        Permissions::ALL.closable(*panel != ARCHIVE)
    }
}

struct Panels;

impl DockPanels<u32> for Panels {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

struct Bed {
    fixture: Fixture,
    workspace: Rc<RefCell<Arc<Workspace<u32>>>>,
    events: Rc<RefCell<Vec<DockEvent<u32>>>>,
    actions: Rc<RefCell<Vec<Action<u32>>>>,
    /// The gesture sources the area reported in its last pass.
    sources: Rc<RefCell<Vec<DockSource<u32>>>>,
}

/// One group of the Timeline and Effects, Effects shown, in a room `width` wide.
fn bed(width: f32) -> Bed {
    dock_bed(width, false)
}

fn dock_bed(width: f32, locked: bool) -> Bed {
    group_bed(width, locked, Node::tabs(vec![TIMELINE, OTHER], 1))
}

/// A dock of the one group `group`, in a room `width` wide, read only when `locked`.
fn group_bed(width: f32, locked: bool, group: Node<u32>) -> Bed {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(group), Vec::new())))));
    let (events, actions): (Shared<DockEvent<u32>>, Shared<Action<u32>>) = Default::default();
    let (held, seen, taken, specs) = (Rc::clone(&workspace), Rc::clone(&events), Rc::clone(&actions), Tracked::new(Specs));
    let sources: Rc<RefCell<Vec<DockSource<u32>>>> = Rc::default();
    let reported = Rc::clone(&sources);
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow().clone();
        let config = DockConfig::default().tab_close_buttons(true);
        let shown = if locked {
            DockArea::read_only("Dock", &workspace, &specs, &mut Panels, config).show(ui)
        } else {
            DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels, config).show(ui)
        };
        seen.borrow_mut().extend(shown.events);
        taken.borrow_mut().extend(shown.actions);
        *reported.borrow_mut() = shown.sources;
        *held.borrow_mut() = workspace;
    });
    fixture.room(Vec2::new(width, 300.0)).settle();
    Bed { fixture, workspace, events, actions, sources }
}

/// The tabs the strip shows, by name, in reading order.
fn tabs(fixture: &Fixture) -> Vec<(String, Target)> {
    let mut tabs: Vec<(String, Target)> =
        fixture.by_role(Role::TAB).into_iter().filter_map(|tab| Some((access::name(fixture.tree(), tab.node)?.to_owned(), tab))).collect();
    tabs.sort_by(|a, b| a.1.rect.left().total_cmp(&b.1.rect.left()));
    tabs
}

fn tab(fixture: &Fixture, name: &str) -> Target {
    tabs(fixture).into_iter().find(|(shown, _)| shown == name).map(|(_, tab)| tab).unwrap_or_else(|| panic!("the tab {name} shows"))
}

#[trial]
fn a_panels_documents_are_tabs_after_the_panel_tabs_that_pick_and_close_through_the_host() {
    let mut bed = bed(600.0);
    let names: Vec<String> = tabs(&bed.fixture).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["Timeline", "Effects", "Comp 1", "Comp 2"], "the panel tabs, then the Timeline's documents");

    assert!(bed.fixture.by_label("Close Comp 2").is_some());
    let second = tab(&bed.fixture, "Comp 2");
    bed.fixture.click(&second).settle();
    assert!(
        bed.events.borrow().contains(&DockEvent::DocumentPicked { panel: TIMELINE, document: 2 }),
        "the pick names the panel and the document: {:?}",
        bed.events.borrow()
    );
    assert!(bed.actions.borrow().contains(&Action::activate(TIMELINE)), "and shows the Timeline: {:?}", bed.actions.borrow());

    let before = bed.workspace.borrow().layout().clone();
    bed.events.borrow_mut().clear();
    let at = tab(&bed.fixture, "Comp 2").rect.center();
    bed.fixture.frame(vec![moved(at)]).frame(vec![middle(at, true)]).frame(vec![middle(at, false)]).settle();
    assert!(
        bed.events.borrow().contains(&DockEvent::DocumentClosed { panel: TIMELINE, document: 2 }),
        "a middle click asks the host to close the document: {:?}",
        bed.events.borrow()
    );
    assert_eq!(bed.workspace.borrow().layout(), &before, "the layout does not change");
}

/// Dragging a document's tab past its neighbour reports the move with its new place among the panel's documents; the
/// dock leaves the order and the layout to the host, and no panel is moved.
#[trial]
fn a_document_tab_dragged_past_its_neighbour_reports_its_new_place() {
    let mut bed = bed(600.0);
    let (first, second) = (tab(&bed.fixture, "Comp 1"), tab(&bed.fixture, "Comp 2"));
    let before = bed.workspace.borrow().layout().clone();
    let by = Vec2::new(second.rect.right() - first.rect.center().x - 2.0, 0.0);
    bed.fixture.drag(&first, by).settle();
    let moved: Vec<(u64, usize)> = bed
        .events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            DockEvent::DocumentMoved { panel: TIMELINE, document, index } => Some((*document, *index)),
            _ => None,
        })
        .collect();
    assert_eq!(moved.len(), 1, "one move is reported: {:?}", bed.events.borrow());
    assert_eq!(moved[0].0, 1, "it names the dragged document");
    assert_eq!(moved[0].1, 1, "it lands after the other document: {moved:?}");
    assert_eq!(bed.workspace.borrow().layout(), &before, "the panels stay where they were");
    assert!(bed.actions.borrow().iter().all(|action| *action == Action::activate(TIMELINE)), "no panel moves: {:?}", bed.actions.borrow());
}

/// The keyboard moves a document tab within its panel's run, also at the run's edge beside another panel's run, and
/// refuses the move that would leave it: no event, so the host's order stays.
#[trial]
fn a_keyboard_move_at_the_edge_of_a_documents_run_stays_within_the_panels_documents() {
    let mut bed = group_bed(900.0, false, Node::tabs(vec![TIMELINE, TAKES], 0));
    let names: Vec<String> = tabs(&bed.fixture).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["Timeline", "Takes", "Comp 1", "Comp 2", "Take 1", "Take 2"], "two runs of documents side by side");
    let focused = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned);
    // Each case: the tab the keyboard is on, the key, and the move it reports (the document and its new place), if any.
    let later = Key::CloseBracket;
    let earlier = Key::OpenBracket;
    let cases = [
        ("Comp 2", later, None),
        ("Comp 2", earlier, Some((2, 0))),
        ("Take 1", earlier, None),
        ("Take 1", later, Some((3, 1))),
        ("Comp 1", earlier, None),
        ("Take 2", later, None),
    ];
    for (name, key, moved) in cases {
        // Tab reaches the strip; the arrows walk its tabs.
        for _ in 0..12 {
            if focused(&bed.fixture).is_some_and(|now| names.contains(&now)) {
                break;
            }
            bed.fixture.key(Key::Tab, Modifiers::NONE).idle(1);
        }
        let at =
            |fixture: &Fixture| names.iter().position(|tab| focused(fixture).as_deref() == Some(tab.as_str())).expect("the keyboard is on a tab");
        let goal = names.iter().position(|tab| tab == name).expect("a tab of the strip");
        for _ in 0..names.len() {
            if at(&bed.fixture) == goal {
                break;
            }
            let arrow = if at(&bed.fixture) < goal { Key::ArrowRight } else { Key::ArrowLeft };
            bed.fixture.key(arrow, Modifiers::NONE).idle(1);
        }
        assert_eq!(at(&bed.fixture), goal, "the arrow keys reach {name}");
        bed.events.borrow_mut().clear();
        bed.fixture.key(key, Modifiers::COMMAND).settle();
        let reported: Vec<(u64, usize)> = bed
            .events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                DockEvent::DocumentMoved { document, index, .. } => Some((*document, *index)),
                _ => None,
            })
            .collect();
        assert_eq!(reported, moved.into_iter().collect::<Vec<_>>(), "{key:?} on {name}: {:?}", bed.events.borrow());
    }
}

/// Each document tab is a gesture source of its own, named by its panel and document, where the tab shows.
#[trial]
fn a_panels_document_tabs_are_sources_named_by_the_panel_and_the_document() {
    let bed = bed(600.0);
    let sources = bed.sources.borrow();
    let at = |kind: SourceKind<u32>| sources.iter().find(|source| source.kind == kind).map(|source| source.rect);
    for (document, name) in [(1, "Comp 1"), (2, "Comp 2")] {
        let center = tab(&bed.fixture, name).rect.center();
        let rect = at(SourceKind::Document(TIMELINE, document));
        assert!(rect.is_some_and(|rect| rect.contains(center)), "the {name} tab is a source where it shows: {rect:?}, {sources:?}");
    }
    assert!(at(SourceKind::Tab(TIMELINE)).is_some(), "the panel's own tab is one too");
}

/// A narrow group keeps one strip: the document that does not fit goes to the strip's overflow menu.
#[trial]
fn a_document_that_does_not_fit_goes_to_the_strips_overflow_menu() {
    let mut bed = bed(190.0);
    assert!(tabs(&bed.fixture).iter().all(|(name, _)| name != "Comp 2"), "the last document does not fit");
    let more = bed.fixture.by_label("More tabs").expect("the strip's overflow menu button shows");
    bed.fixture.click(&more).settle();
    assert!(bed.fixture.by_label("Comp 2").is_some(), "the overflow menu lists the document");
}

/// Swatch specs: two panels named alike, the first with a data colour before its name.
#[derive(PlainData)]
struct Swatches;

impl PanelSpecs<u32> for Swatches {
    fn spec(&self, panel: &u32) -> PanelSpec {
        match *panel {
            TIMELINE => PanelSpec::new("Comp").swatch(Some(Srgba::rgb(0.8, 0.3, 0.3))),
            _ => PanelSpec::new("Comp"),
        }
    }
}

#[trial]
fn a_tabs_swatch_comes_before_its_name_and_is_not_part_of_it() {
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![TIMELINE, OTHER], 0)), Vec::new())));
    let specs = Tracked::new(Swatches);
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    let shown = tabs(&fixture);
    assert_eq!(shown.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Comp", "Comp"], "both tabs have the same name");
    let label_left =
        |tab: &Target| fixture.texts().iter().find(|text| text.text == "Comp" && tab.rect.contains(text.rect.center())).map(|text| text.rect.left());
    let (with, without) = (&shown[0].1, &shown[1].1);
    assert!(with.rect.width() > without.rect.width(), "the tab with the swatch is wider: {with:?} {without:?}");
    let (with_text, without_text) = (label_left(with).expect("the first label shows"), label_left(without).expect("the second label shows"));
    assert!(with_text - with.rect.left() > without_text - without.rect.left(), "its label starts later in the tab");
}

#[trial]
fn a_panel_that_stays_open_can_host_a_closable_document() {
    let mut bed = group_bed(600.0, false, Node::tabs(vec![ARCHIVE, OTHER], 0));
    assert!(bed.fixture.by_label("Close Archive").is_none());
    assert!(bed.fixture.by_label("Close Index").is_none());
    let close = bed.fixture.by_label("Close Notes").expect("Notes can close independently of Archive");
    bed.fixture.click(&close).settle();
    let closed = DockEvent::DocumentClosed { panel: ARCHIVE, document: 6 };
    assert!(bed.events.borrow().contains(&closed));

    bed.events.borrow_mut().clear();
    for name in ["Index", "Notes"] {
        let at = tab(&bed.fixture, name).rect.center();
        bed.fixture.frame(vec![moved(at)]).frame(vec![middle(at, true)]).frame(vec![middle(at, false)]).settle();
    }
    assert!(bed.events.borrow().contains(&closed));
    assert!(!bed.events.borrow().contains(&DockEvent::DocumentClosed { panel: ARCHIVE, document: 5 }));
    assert!(bed.actions.borrow().iter().all(|action| !matches!(action, Action::Close { .. })));
}

#[trial]
fn a_locked_dock_allows_picking_documents_but_neither_moving_nor_closing_them() {
    let mut bed = dock_bed(600.0, true);
    assert!(bed.fixture.by_label("Close Comp 2").is_none());
    let second = tab(&bed.fixture, "Comp 2");
    bed.fixture.click(&second).settle();
    assert!(bed.events.borrow().contains(&DockEvent::DocumentPicked { panel: TIMELINE, document: 2 }));
    let (first, second) = (tab(&bed.fixture, "Comp 1"), tab(&bed.fixture, "Comp 2"));
    let by = Vec2::new(second.rect.right() - first.rect.center().x - 2.0, 0.0);
    bed.fixture.drag(&first, by).settle();
    let at = tab(&bed.fixture, "Comp 2").rect.center();
    bed.fixture.frame(vec![moved(at)]).frame(vec![middle(at, true)]).frame(vec![middle(at, false)]).settle();
    assert!(!bed.events.borrow().iter().any(|e| matches!(e, DockEvent::DocumentMoved { .. } | DockEvent::DocumentClosed { .. })));
}
