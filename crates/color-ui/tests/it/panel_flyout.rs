//! The Color panel in an open dock flyout, which measures its group and then shows it in the same pass.

use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Workspace};
use craft_color_ui::ui::{ColorPanel, ColorPanelLayout, ColorPanelMode, ColorPanelShown, ColorPanelState, PairWell, Well};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, BodyCx, PlainData, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Ui, Vec2};
use std::sync::Arc;

const PANEL: usize = 0;
const FILL: Srgba = Srgba::rgb(0.5, 0.8, 0.3);
const STROKE: Srgba = Srgba::rgb(0.0, 0.0, 0.0);

#[derive(PlainData)]
struct Named;

impl PanelSpecs<usize> for Named {
    fn spec(&self, _: &usize) -> PanelSpec {
        PanelSpec::new("Color")
    }
}

/// The Color panel with the fill and stroke wells, the RGB sliders and one recent colour.
struct ColorBody {
    state: ColorPanelState,
    active: Well,
}

impl DockPanels<usize> for ColorBody {
    fn body(&mut self, _: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let wells = [PairWell::new("Fill", FILL), PairWell::new("Stroke", STROKE)];
        let recent = [Srgba::rgb(1.0, 0.0, 0.0)];
        let _ = ColorPanel::new(Bind::bound(&mut self.state), [FILL, STROKE])
            .layout(ColorPanelLayout::FillStroke)
            .wells(wells, Bind::bound(&mut self.active))
            .shown(ColorPanelShown::Mode(ColorPanelMode::RgbSliders))
            .recent(&recent)
            .show(ui);
    }
}

/// Each slider row is a held child of the panel's content-sized column and sweeps again at the column's width. The
/// flyout's measure keeps that run's transcript, and its show runs the column again from it: the column sweeps again
/// as the transcript did, and every frame at rest runs one pass.
#[trial]
fn the_color_panel_in_an_open_flyout_runs_one_pass_a_frame() {
    let mut iconic = Column::new(vec![Group::new(vec![PANEL], 0)]).with_width(300.0);
    iconic.iconic = true;
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::dock(DockEdge::End, vec![iconic])), Vec::new())));
    let specs = Tracked::new(Named);
    let state = ColorPanelState { mode: ColorPanelMode::RgbSliders, ..Default::default() };
    let mut panels = ColorBody { state, active: Well::Primary };
    let mut fixture = Fixture::new(move |ui| {
        DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).settle();
    let icon = fixture.by_label("Color").expect("the iconic column's icon").rect.center();
    fixture.click_at(icon).settle();
    fixture.frame(vec![moved(Pos2::new(10.0, 790.0))]).settle();
    let passes: Vec<usize> = (0..10).map(|_| fixture.frame(Vec::new()).passes()).collect();
    assert_eq!(passes, vec![1; 10], "each frame at rest runs one pass");
}
