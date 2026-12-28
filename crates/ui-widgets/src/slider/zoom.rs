//! The status bar zoom control of the Office-style Craft apps: `−`, a logarithmic [`Slider`], `+`
//! and the percentage, laid out as one fixed-size block so nothing moves when the number gains a
//! digit, whatever direction the surrounding layout runs.
//!
//! design: allow[api/non-exhaustive, contract/access, contract/allocate, contract/entry, contract/layers, contract/pointer, literal-size/add-space, literal-size/corner-radius, literal-size/stroke, literal-size/vec2, raw-colour/const, style-mutation, tooltip/stock](ZoomBar is ported Office-style chrome that predates the contract framework; it draws its own egui parts, state, sizes and colours until it is migrated)

use egui::{Align2, Color32, CornerRadius, FontId, Layout, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::{HEIGHT, Scale, Slider, SliderStyle, THUMB_RADIUS};

/// Colours of a [`ZoomBar`]: its slider's plus the `−`/`+` glyphs, their hover fill and the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomBarStyle {
    /// The slider's own colours.
    pub slider: SliderStyle,
    /// The `−`/`+` glyphs.
    pub icon: Color32,
    /// A button's fill while hovered.
    pub hover: Color32,
    /// The percentage's colour.
    pub text: Color32,
    /// The percentage's text size.
    pub font: f32,
}

/// The accessible names (and tooltips) of the parts, in the interface language.
#[derive(Clone, Copy, Debug)]
pub struct ZoomBarLabels<'a> {
    /// The slider's accessible name.
    pub zoom: &'a str,
    /// The `+` button's name.
    pub zoom_in: &'a str,
    /// The `−` button's name.
    pub zoom_out: &'a str,
}

/// What happened this frame.
#[derive(Debug)]
pub struct ZoomBarResponse {
    /// The percentage changed (slider, keyboard or a button); apply it.
    pub changed: bool,
    /// The percentage text was clicked: Office apps open their Zoom dialog.
    pub percent_clicked: bool,
    /// The whole block.
    pub response: Response,
}

/// A zoom bar; see the module documentation.
pub struct ZoomBar<'a> {
    percent: &'a mut f64,
    range: std::ops::RangeInclusive<f64>,
    labels: ZoomBarLabels<'a>,
    style: &'a ZoomBarStyle,
    stops: &'a [f64],
    slider_width: f32,
    percent_label: Option<&'a str>,
}

const BUTTON: f32 = 18.0;
/// How close to a stop counts as on it, so `+` from 99.7% goes to 100%, not past it, while
/// rounding noise at a stop (100.000001) still moves on to the next one.
const EPS: f64 = 1e-6;
const GAP: f32 = 4.0;
/// Space between `−`/`+` and the slider: none, since the slider already keeps its thumb inset
/// from its ends, so the glyphs sit right at the track.
const TIGHT: f32 = 0.0;

impl<'a> ZoomBar<'a> {
    /// A zoom bar for `percent` over `range`; [`ZoomBar::stops`] adds the preset stops.
    pub fn new(percent: &'a mut f64, range: std::ops::RangeInclusive<f64>, labels: ZoomBarLabels<'a>, style: &'a ZoomBarStyle) -> Self {
        Self { percent, range, labels, style, stops: &[], slider_width: 110.0, percent_label: None }
    }

    /// The values `−` and `+` step through (sorted, in percent). Without stops they step to the
    /// previous or next multiple of 10.
    pub fn stops(mut self, stops: &'a [f64]) -> Self {
        self.stops = stops;
        self
    }

    /// The percentage's accessible name and tooltip (`Zoom level`); without it the percentage is
    /// named like the slider. Its value is the percentage either way.
    pub fn percent_label(mut self, label: &'a str) -> Self {
        self.percent_label = Some(label);
        self
    }

    /// The slider's track width; 110 points unless set.
    pub fn slider_width(mut self, width: f32) -> Self {
        self.slider_width = width;
        self
    }

    /// The range's ends when the bar can move within them: both finite and in order. A range that
    /// cannot (`lo > hi`, or a bound that is not a number) leaves the percentage alone: stepping
    /// or clamping into it would panic, and the slider is drawn inert.
    fn bounds(&self) -> Option<(f64, f64)> {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        (lo.is_finite() && hi.is_finite() && lo <= hi).then_some((lo, hi))
    }

    /// The percentage one step away, or `None` when the range cannot be stepped within.
    fn step(&self, up: bool) -> Option<f64> {
        let (lo, hi) = self.bounds()?;
        // A percentage that is not a number starts from the lower end, as the slider does.
        let current = *self.percent;
        let v = if current.is_finite() { current } else { lo };
        let next = if self.stops.is_empty() {
            if up { (v / 10.0).floor() * 10.0 + 10.0 } else { (v / 10.0).ceil() * 10.0 - 10.0 }
        } else if up {
            self.stops.iter().copied().find(|s| *s > v + EPS).unwrap_or(hi)
        } else {
            self.stops.iter().rev().copied().find(|s| *s < v - EPS).unwrap_or(lo)
        };
        Some(next.clamp(lo, hi))
    }

    /// The block's size: both buttons, the slider and the widest percentage (`500%` for a range
    /// ending at 500), with the gaps between them.
    fn label_width(&self, ui: &Ui) -> f32 {
        let font = FontId::proportional(self.style.font);
        let widest = format!("{:.0}%", self.range.end().abs().max(self.range.start().abs()));
        ui.fonts_mut(|f| f.layout_no_wrap(widest, font, Color32::WHITE).size().x) + 1.0
    }

    /// Draws the bar and reports what happened this frame.
    pub fn show(self, ui: &mut Ui) -> ZoomBarResponse {
        let label_w = self.label_width(ui);
        let size = vec2(BUTTON + TIGHT + self.slider_width + TIGHT + BUTTON + 2.0 * GAP + label_w, BUTTON.max(20.0));
        let (down_to, up_to) = (self.step(false), self.step(true));
        // An unusable range also makes the slider inert: dragging or clicking its track would
        // otherwise write the clamped (or not-a-number) value into the caller's percentage.
        let usable = self.bounds().is_some();
        let mut changed = false;
        let mut percent_clicked = false;
        let style = self.style;
        let labels = self.labels;
        let range = self.range.clone();
        let slider_width = self.slider_width;
        let percent = self.percent;
        let percent_name = self.percent_label.unwrap_or(labels.zoom);
        let inner = ui.allocate_ui_with_layout(size, Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = TIGHT;
            // The button only moves the percentage when the step actually moves it: at the end of
            // the range the value stays, and that is no change.
            if glyph_button(ui, false, labels.zoom_out, style)
                && let Some(down_to) = down_to
                && down_to != *percent
            {
                *percent = down_to;
                changed = true;
            }
            let track_width = slider_width.max(2.0 * THUMB_RADIUS + 4.0);
            let (slider_id, slider_rect) = ui.allocate_space(vec2(track_width, HEIGHT));
            // Reserve the `+` slot now (visual order − track + %), but register its focus after the
            // slider so Tab follows that same order. The click is already known from this pass's
            // interaction snapshot, so the slider still draws the final value this frame.
            let (plus_id, plus_rect) = ui.allocate_space(vec2(BUTTON, BUTTON));
            let plus_enabled = ui.is_enabled() && ui.clip_rect().intersect(plus_rect).is_positive();
            let plus_clicked = plus_enabled && ui.ctx().read_response(plus_id).is_some_and(|r| r.clicked());
            if plus_clicked
                && let Some(up_to) = up_to
                && up_to != *percent
            {
                *percent = up_to;
                changed = true;
            }
            let r = if usable {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slider_rect).layout(Layout::left_to_right(egui::Align::Center)));
                Slider::new(percent, range, labels.zoom, &style.slider)
                    .width(slider_width)
                    .scale(Scale::Logarithmic)
                    .step(1.0)
                    .mark(100.0)
                    .value_text(0, "%")
                    .show(&mut child)
            } else {
                // No slider for a range it cannot move in: `Slider::show_row` normalises a
                // non-finite percentage to the range's start even while disabled, which would
                // rewrite the caller's value. Keep the slider's room so the block keeps its size.
                ui.interact(slider_rect, slider_id, Sense::hover())
            };
            glyph_button_at(ui, plus_id, plus_rect, true, labels.zoom_in, style);
            changed |= r.changed();
            ui.add_space(2.0 * GAP);
            let (rect, resp, visible) = control(ui, vec2(label_w, size.y));
            // Hovered or focused by the keyboard, the percentage button fills like the glyph buttons.
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(rect, CornerRadius::same(3), style.hover);
            }
            // Faded like the glyphs when the bar is disabled.
            let text = if ui.is_enabled() && visible { style.text } else { style.text.gamma_multiply(0.45) };
            ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, format!("{:.0}%", *percent), FontId::proportional(style.font), text);
            let shown = format!("{:.0}%", *percent);
            let enabled = ui.is_enabled() && visible;
            resp.widget_info(|| egui::WidgetInfo {
                current_text_value: Some(shown.clone()),
                ..egui::WidgetInfo::labeled(egui::Role::Button, enabled, percent_name)
            });
            percent_clicked = resp.on_hover_text(percent_name).clicked();
        });
        ZoomBarResponse { changed, percent_clicked, response: inner.response }
    }
}

/// A control that takes clicks and keyboard focus only while some of it is inside the clip.
fn control(ui: &mut Ui, size: Vec2) -> (Rect, Response, bool) {
    let (id, rect) = ui.allocate_space(size);
    let visible = ui.clip_rect().intersect(rect).is_positive();
    let response = ui.interact(rect, id, if visible { Sense::click() } else { Sense::hover() });
    (rect, response, visible)
}

/// A thin `−` or `+` button with a hover fill; returns whether it was clicked.
fn glyph_button(ui: &mut Ui, plus: bool, label: &str, style: &ZoomBarStyle) -> bool {
    let (id, rect) = ui.allocate_space(vec2(BUTTON, BUTTON));
    glyph_button_at(ui, id, rect, plus, label, style)
}

/// The glyph button in an already-allocated slot, registering its focus in call order.
fn glyph_button_at(ui: &mut Ui, id: egui::Id, rect: Rect, plus: bool, label: &str, style: &ZoomBarStyle) -> bool {
    let visible = ui.clip_rect().intersect(rect).is_positive();
    let resp = ui.interact(rect, id, if visible { Sense::click() } else { Sense::hover() });
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), style.hover);
    }
    let c = rect.center();
    let stroke = Stroke::new(1.3, if ui.is_enabled() && visible { style.icon } else { style.icon.gamma_multiply(0.45) });
    let half = 5.0;
    ui.painter().line_segment([pos2(c.x - half, c.y), pos2(c.x + half, c.y)], stroke);
    if plus {
        ui.painter().line_segment([pos2(c.x, c.y - half), pos2(c.x, c.y + half)], stroke);
    }
    let enabled = ui.is_enabled() && visible;
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    resp.on_hover_text(label).clicked()
}
