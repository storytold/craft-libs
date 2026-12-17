//! The dock's current group (`DockConfig::current_outline`): a rule across the top of the body of the group that shows
//! the host's current panel, else of the group that last held key focus.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, SplitSize, StackEntry, Workspace};
use craft_ui::contract::{Bind, BodyCx, Tracked};
use craft_ui::docking::{DockConfig, DockPanels};
use craft_ui::patterns::dock::DockArea;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

struct Panels;

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// Group A (panel 0) beside group B (panel 1) with `config`; the host's current panel is in the cell.
fn two_groups(config: DockConfig) -> (Fixture, Rc<Cell<Option<usize>>>) {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let current = Rc::new(Cell::new(None));
    let (named, specs) = (Rc::clone(&current), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = Panels;
        let mut area = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone());
        if let Some(panel) = named.get() {
            area = area.current_panel(panel);
        }
        let _ = area.show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, current)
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

/// The thin filled bands across the top of `name`'s group body, with their resolved ink.
fn filled_body_bands(fixture: &mut Fixture, name: &str) -> Vec<(Rect, egui::Color32)> {
    let tab = fixture.by_label(name).expect("a group's tab").rect;
    let inside = body_of(fixture, name);
    fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter_map(|(_, shape)| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && rect.rect.height() > 0.0 && rect.rect.height() <= 2.0 => Some((rect.rect, rect.fill)),
            _ => None,
        })
        .filter(|(line, _)| line.top() >= tab.bottom() - 1.0 && line.top() < inside.y && line.x_range().contains(inside.x))
        .collect()
}

fn tabbed_group(config: DockConfig) -> Fixture {
    let root = Node::tabs(vec![0, 1], 0);
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Numbered);
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = Panels;
        let _ = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    fixture
}

fn stacked_groups(config: DockConfig) -> Fixture {
    let mut closed = StackEntry::new(1);
    closed.open = false;
    let root = Node::stack(vec![StackEntry::new(0), closed]);
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())));
    let specs = Tracked::new(Numbered);
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = Panels;
        let _ = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, config.clone()).show(ui);
    });
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    fixture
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

/// The neutral line reaches under both selected and inactive tabs, while the focused group's separate accent stays in
/// `line.focus`. Guards the two visual meanings when both options are enabled.
#[trial]
fn the_content_separator_spans_selected_and_inactive_tabs_and_keeps_the_current_focus_mark() {
    let mut plain = tabbed_group(DockConfig::default());
    assert!(body_outlines(&mut plain, "Panel 0").is_empty(), "the content separator defaults off");

    let mut tabs = tabbed_group(DockConfig::default().content_separator(true));
    let selected = tabs.by_label("Panel 0").expect("selected tab").rect;
    let inactive = tabs.by_label("Panel 1").expect("inactive tab").rect;
    let bands = filled_body_bands(&mut tabs, "Panel 0");
    let [band] = bands.as_slice() else { panic!("one neutral body rule") };
    assert!(
        band.0.left() <= selected.center().x && band.0.right() >= inactive.center().x,
        "the rule spans both tab columns: {:?}, {selected:?}, {inactive:?}",
        band.0
    );
    let border = StyleCx::with_root(tabs.ctx(), |cx| cx.tokens.color.line.border);
    let [r, g, b, a] = border.0;
    assert_eq!(band.1, egui::Color32::from_rgba_unmultiplied(r, g, b, a), "the neutral rule uses line.border");
    let whole = |y: f32| (y - y.round()).abs() < 0.01;
    assert!(whole(band.0.top()) && whole(band.0.bottom()), "the band covers whole pixel rows: {:?}", band.0);

    let (mut focused, _) = two_groups(DockConfig::default().content_separator(true).current_outline(true));
    let a = body_of(&focused, "Panel 0");
    focused.click_at(a).idle(2);
    let focused_bands = filled_body_bands(&mut focused, "Panel 0");
    let [focused_band] = focused_bands.as_slice() else { panic!("the current group has one rule") };
    let neutral_bands = filled_body_bands(&mut focused, "Panel 1");
    let [neutral_band] = neutral_bands.as_slice() else { panic!("the other group has one rule") };
    let focus = StyleCx::with_root(focused.ctx(), |cx| cx.tokens.color.line.focus);
    let [fr, fg, fb, fa] = focus.0;
    let [br, bg, bb, ba] = border.0;
    assert_eq!(focused_band.1, egui::Color32::from_rgba_unmultiplied(fr, fg, fb, fa), "current outline keeps line.focus");
    assert_eq!(neutral_band.1, egui::Color32::from_rgba_unmultiplied(br, bg, bb, ba), "noncurrent group keeps line.border");
}

/// A closed stack entry is a minimized group without a body, so it has no separator even when the option is enabled.
#[trial]
fn minimized_groups_do_not_show_a_content_separator() {
    let mut fixture = stacked_groups(DockConfig::default().content_separator(true));
    assert!(!body_outlines(&mut fixture, "Panel 0").is_empty(), "the expanded group has its body rule");
    assert!(body_outlines(&mut fixture, "Panel 1").is_empty(), "the minimized group has no body rule");
}
