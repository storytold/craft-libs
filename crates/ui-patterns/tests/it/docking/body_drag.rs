//! A drag that starts on a control in a docked panel's body belongs to that control, not to the dock around it: the
//! dock's own drags (tabs, splitters) start only on their own parts.

use craft_behavior::Axis;
use craft_behavior::dock::{Layout, Node, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, Lazy, PlainData, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, Tracked};
use craft_ui::display::Text;
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::commands::CommandScope;
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::{Slider, SliderThumb};
use egui::{Ui, Vec2};
use std::sync::Arc;

#[derive(PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}")).host_body().command_scope(Some(CommandScope::new("Mixer")))
    }
}

/// Each panel's body holds one slider, named after its panel.
struct Panels {
    values: [f64; 2],
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        // As a mixer's strips are: in the panel's scroll body, each its own memoized view, which replays while nothing
        // in it changes.
        let value = &mut self.values[*panel];
        Stack::new()
            .fill()
            .footer(|ui, _| {
                Text::new("Transport").show(ui);
            })
            .show(ui, |ui, _| {
                Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        Lazy::new(*panel, 120.0).show(ui, |ui| {
                            // A fader: vertical, as tall as its strip, its value given and its edits read back.
                            let edit = Slider::new(Bind::given(*value).reset(0.0), 0.0..=100.0)
                                .axis(Axis::Y)
                                .thumb(SliderThumb::Cap)
                                .sizing(Sizing::FillHeight)
                                .label(format!("Level {panel}"))
                                .show(ui);
                            if let Some(edited) = edit.value() {
                                *value = *edited;
                            }
                        });
                    });
                });
            });
    }
}

#[trial]
fn a_slider_in_a_docked_panel_body_edits_on_drag() {
    let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
    let workspace = std::rc::Rc::new(std::cell::RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let panels = std::rc::Rc::new(std::cell::RefCell::new(Panels { values: [50.0, 50.0] }));
    let specs = Tracked::new(Specs);
    let (held, shown) = (workspace.clone(), panels.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = held.borrow_mut();
        let mut panels = shown.borrow_mut();
        DockArea::new("Dock", Bind::bound(&mut *workspace), &specs, &mut *panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let before = workspace.borrow().clone();
    let slider = fixture.by_label("Level 1").expect("the second panel's slider is shown");
    fixture.drag(&slider, Vec2::new(0.0, -60.0)).settle();
    let values = panels.borrow().values;
    assert!(values[1] > 50.0, "a drag upward raises the fader under the press: {values:?}");
    assert!(values[0] == 50.0, "the other panel's slider keeps its value");
    assert!(Arc::ptr_eq(&before, &workspace.borrow()), "the dock's layout is not moved by a drag in a body");
}
