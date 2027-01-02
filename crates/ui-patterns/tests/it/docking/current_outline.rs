//! The dock's current group (`DockConfig::current_outline`): a rule across the top of the body of the group that shows
//! the host's current panel, else of the group that last held key focus.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, Entry, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels};
use craft_ui::patterns::dock::DockArea;
use craft_ui::pickers::ComboBox;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

struct Panels;

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// Group A (panel 0) beside group B (panel 1) with `config`; the host's current panel is in the cell.
fn two_groups(config: DockConfig) -> (Fixture, Rc<Cell<Option<usize>>>) {
    let (fixture, current, _) = two_groups_of(config, Panels);
    (fixture, current)
}

type Cells = (Fixture, Rc<Cell<Option<usize>>>, Rc<Cell<Option<usize>>>);

/// [`two_groups`] with the bodies of `panels`; the second cell holds the focused panel a host keeps from the area's reports.
fn two_groups_of(config: DockConfig, mut panels: impl DockPanels<usize> + 'static) -> Cells {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let current = Rc::new(Cell::new(None));
    let kept = Rc::new(Cell::new(None));
    let (named, reported, specs) = (Rc::clone(&current), Rc::clone(&kept), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone());
        if let Some(panel) = named.get() {
            area = area.current_panel(panel);
        }
        reported.set(area.show(ui).focused.or(reported.get()));
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, current, kept)
}

/// A point in the body of the group whose tab is `name`, well under its tab row.
fn body_of(fixture: &Fixture, name: &str) -> Pos2 {
    let tab = fixture.by_label(name).expect("a group's tab").rect;
    Pos2::new(tab.center().x, tab.bottom() + 200.0)
}

/// The lines that run across the top of `name`'s group body, under its tab row and over its body point's column, stroked
/// or filled as a thin band: the current group's mark (the group's frame is a rect that starts above its tabs).
fn body_outlines(fixture: &mut Fixture, name: &str) -> Vec<Rect> {
    let tab = fixture.by_label(name).expect("a group's tab").rect;
    let inside = body_of(fixture, name);
    fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter_map(|(_, shape)| match shape {
            egui::Shape::Path(path) if !path.closed && path.stroke.width > 0.0 => Some(Rect::from_points(&path.points)),
            egui::Shape::LineSegment { points, stroke } if stroke.width > 0.0 => Some(Rect::from_points(&points)),
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && rect.rect.height() > 0.0 && rect.rect.height() <= 2.0 => Some(rect.rect),
            _ => None,
        })
        .filter(|line| line.top() >= tab.bottom() - 1.0 && line.top() < inside.y && line.x_range().contains(inside.x))
        .collect()
}

/// The current group's rule covers whole pixel rows, as an inside stroke does, so it shows at its full ink: a line on
/// the body's edge would split over the two rows the edge runs between, each at half strength.
#[trial]
fn the_current_groups_rule_covers_whole_pixel_rows() {
    let (mut fixture, _) = two_groups(DockConfig::default().current_outline(true));
    let a = body_of(&fixture, "Panel 0");
    fixture.click_at(a).idle(2);
    let marks = body_outlines(&mut fixture, "Panel 0");
    let mark = marks.first().copied().expect("the pressed group is marked");
    let whole = |y: f32| (y - y.round()).abs() < 0.01;
    assert!(mark.height() > 0.0 && whole(mark.top()) && whole(mark.bottom()), "the rule fills whole rows: {mark:?}");
}

/// With the option, the group the user pressed last is outlined and the outline follows the next press; a host that
/// names its current panel moves the outline there, though key focus stays where the press put it. Without the option
/// no group is outlined. Guards the current-group mark FilmCraft's dock shows, and that it follows the host's panel, not
/// only key focus, which an app's own egui body keeps.
#[trial]
fn the_current_group_shows_an_outline_round_its_body_and_follows_the_current_panel() {
    let (mut plain, _) = two_groups(DockConfig::default());
    let b = body_of(&plain, "Panel 1");
    plain.click_at(b).idle(2);
    assert!(body_outlines(&mut plain, "Panel 1").is_empty(), "without the option no group is outlined");

    let (mut fixture, current) = two_groups(DockConfig::default().current_outline(true));
    let a = body_of(&fixture, "Panel 0");
    fixture.click_at(a).idle(2);
    assert!(!body_outlines(&mut fixture, "Panel 0").is_empty(), "the pressed group A is outlined");
    assert!(body_outlines(&mut fixture, "Panel 1").is_empty(), "B is not");

    let b = body_of(&fixture, "Panel 1");
    fixture.click_at(b).idle(2);
    assert!(!body_outlines(&mut fixture, "Panel 1").is_empty(), "the outline follows the press to B");
    assert!(body_outlines(&mut fixture, "Panel 0").is_empty(), "and leaves A");

    current.set(Some(0));
    fixture.idle(2);
    assert!(!body_outlines(&mut fixture, "Panel 0").is_empty(), "the host's current panel 0 outlines A");
    assert!(body_outlines(&mut fixture, "Panel 1").is_empty(), "key focus left in B does not outline it");
}

/// A combo box in panel 1.
struct FontPanel(String);

impl DockPanels<usize> for FontPanel {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == 1 {
            let options = ["Arial", "Georgia"].map(|family| Entry::new(family.to_owned(), family));
            ComboBox::new("Font", Bind::bound(&mut self.0), &options).show(ui);
        }
    }
}

/// A field that has the focus only while the list of its arrow is open leaves the current group as it was.
#[trial]
fn a_list_opened_with_the_arrow_leaves_the_current_group() {
    let (mut fixture, _, kept) = two_groups_of(DockConfig::default().current_outline(true), FontPanel("Arial".to_owned()));
    let a = body_of(&fixture, "Panel 0");
    fixture.click_at(a).idle(2);
    assert_eq!(kept.get(), Some(0), "the press in A focuses its group");
    let arrow = fixture.by_label("Options").expect("the arrow's node").center();
    fixture.click_at(arrow).settle();
    assert!(fixture.by_label("Georgia").is_some(), "the arrow opens the list");
    assert_eq!(kept.get(), Some(0), "the host is told of no focus in B");
    assert!(!body_outlines(&mut fixture, "Panel 0").is_empty(), "A is the current group while the list is open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!body_outlines(&mut fixture, "Panel 0").is_empty(), "A is still the current group");
    fixture.click_at(arrow).settle();
    fixture.type_text("zz").settle();
    assert_eq!(kept.get(), Some(1), "typed text makes the focus the field's, and its group the focused one");
}
