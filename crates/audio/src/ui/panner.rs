//! The surround panner.

use std::ops::RangeInclusive;

use craft_behavior::Mixed;
use craft_theme::PlotHeight;
use craft_ui::buttons::ControlPlace;
use craft_ui::contract::{Bind, EditResponse, Gap, Pattern, Props, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::{ContentPainterCx, PaintShape};
use craft_ui::runtime::env::{Label, with_env};
use craft_ui::style::{Ink, TypeRole};
use craft_ui::text::{FieldLook, NumberField};
use craft_ui::value_drag::{PointDrag, PointMark, PointPicker};
use egui::{Rect, Ui, pos2};

use super::built_apart;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// A square relative `PointPicker` with five speakers painted (reset `[0, 100]`), and beside it the Center and LFE inline
/// fields. Left, right and centre are physical sides, so the panner does not mirror in RTL.
#[must_use = "show the panner with `show`"]
#[derive(Pattern, Props)]
pub struct SurroundPanner<'a> {
    label: Label,
    point: Bind<'a, [Mixed<f64>; 2]>,
    key: Option<std::sync::Arc<str>>,
    /// The Center level, edited in an inline field.
    #[prop]
    center: Option<Bind<'a, f64>>,
    /// The LFE level, edited in an inline field.
    #[prop]
    lfe: Option<Bind<'a, f64>>,
    /// The LFE field's range.
    #[prop]
    lfe_range: RangeInclusive<f64>,
}

impl<'a> SurroundPanner<'a> {
    /// A panner named `label` editing `point`.
    pub fn new(label: impl Into<Label>, point: Bind<'a, [Mixed<f64>; 2]>) -> Self {
        Self { label: label.into(), point, key: None, center: None, lfe: None, lfe_range: -96.0..=15.0 }
    }

    /// Names the picker for automation; its fields use `<key>.center` and `<key>.lfe`.
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Draws the panner.
    pub fn show(self, ui: &mut Ui) -> SurroundPannerOutput {
        let mut point = self.point;
        let mut center = self.center;
        let mut lfe = self.lfe;
        let row = built_apart(|| Row::new().ltr_axis().fill_width()).show(ui, |ui, _| {
            let mut picker = PointPicker::new(point.reborrowed().reset(Mixed::each([0.0, 100.0])), -100.0..=100.0, -100.0..=100.0)
                .y_up()
                .label(self.label.clone())
                .ltr_axis()
                .aspect(1.0)
                // The square takes the width the fields leave, at most a plot's and at least a short plot's, as
                // production's pad stood beside its fields.
                .least(PlotHeight::Short)
                .sizing(Sizing::FillWidth)
                .drag(PointDrag::Relative)
                .mark(PointMark::Puck)
                .backdrop(|painter: &ContentPainterCx<'_>, plot: Rect| {
                    // The plot is the puck's travel: the speakers stand at its corners and front centre, small dim dots
                    // that mark the room without drawing the eye from the puck.
                    let style = painter.style_cx();
                    let radius = style.tokens.size.handle.sm / 2.0;
                    let ink = style.ink(Ink::Muted);
                    for (x, y) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                        let at = pos2(egui::lerp(plot.x_range(), x), egui::lerp(plot.y_range(), y));
                        painter.with_draw(|draw| draw.fill(&PaintShape::Circle(at, radius), ink));
                    }
                });
            if let Some(key) = &self.key {
                picker = picker.automation_key(key.clone());
            }
            let point = picker.show(ui);
            // The fields stand beside the square, each under its small dim name and a text line high, as a rack's rows,
            // so both fit beside it. A rack row's height carries its own tight gap, so the rows touch.
            let mut column = |ui: &mut Ui| {
                built_apart(|| Stack::new().gap(Gap::None)).show(ui, |ui, _| {
                    let center = center.as_mut().and_then(|bind| {
                        Text::new("Center").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                        let mut field = NumberField::named("Center", bind.reborrowed())
                            .range(0.0..=100.0)
                            .unit("%")
                            .look(FieldLook::Inline)
                            .step(1.0)
                            .commit_decimals(0)
                            .max_decimals(0);
                        if let Some(key) = &self.key {
                            field = field.automation_key(craft_ui::runtime::access::part_key(key, "center"));
                        }
                        field.show(ui).edit.events.committed().copied()
                    });
                    let lfe = lfe.as_mut().and_then(|bind| {
                        Text::new("LFE").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                        let mut field = NumberField::named("LFE", bind.reborrowed())
                            .floor_text("−∞")
                            .range(self.lfe_range.clone())
                            .unit("dB")
                            .look(FieldLook::Inline)
                            .step(1.0)
                            .commit_decimals(0)
                            .max_decimals(0);
                        if let Some(key) = &self.key {
                            field = field.automation_key(craft_ui::runtime::access::part_key(key, "lfe"));
                        }
                        field.show(ui).edit.events.committed().copied()
                    });
                    (center, lfe)
                })
            };
            let fields = with_env(
                ui,
                |overrides| {
                    overrides.values.set(ControlPlace::Rack);
                },
                |ui| column(ui),
            );
            let (center, lfe) = fields.inner.unwrap_or_default();
            SurroundPannerOutput { point, center, lfe }
        });
        row.inner.unwrap_or_else(|| SurroundPannerOutput {
            point: EditResponse::lifted(row.output, Default::default(), None),
            center: None,
            lfe: None,
        })
    }
}

/// What [`SurroundPanner::show`] returns.
pub struct SurroundPannerOutput {
    /// The point picker's edit.
    pub point: EditResponse<[Mixed<f64>; 2]>,
    /// The Center value committed this pass.
    pub center: Option<f64>,
    /// The LFE value committed this pass.
    pub lfe: Option<f64>,
}
