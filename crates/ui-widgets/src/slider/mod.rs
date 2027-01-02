//! A slider with a visible, filled track and an optional editable value field.
//!
//! egui's built-in slider draws a thin rail in `widgets.inactive.bg_fill`, which several Craft
//! themes make nearly invisible, so only a lone handle shows and users don't recognise it as a
//! slider. This one paints a track that is always visible, fills it with the accent up to the
//! thumb, marks the default value with a tick (double-click the track to return to it), and keeps
//! an optional value field at a fixed width so nothing next to it moves when the number gains a
//! digit. Applications supply the colors through [`SliderStyle`]; nothing global is changed.
//!
//! Interaction: drag or click the track; the thumb follows the pointer smoothly even when the
//! value snaps to a [`Slider::step`]. With keyboard focus, Left/Down and Right/Up move one step
//! (or 1% of the track), Page Up/Down ten, Home/End to the ends. Assistive technology sees a slider
//! with the given label and value, and its increment/decrement actions work.
//!
//! [`ZoomBar`] combines a logarithmic slider with `−`/`+` buttons and a fixed-width percentage, the
//! status bar zoom control of the Office-style apps.
//!
//! design: allow[api/non-exhaustive, contract/access, contract/allocate, contract/egui-import, contract/egui-widget, contract/entry, contract/keys, contract/layers, contract/memory, contract/pointer, literal-size/corner-radius, literal-size/stroke, literal-size/vec2, raw-colour/const, test/cfg-test, tooltip/stock](Slider is ported Office-style chrome that predates the contract framework; it draws its own egui parts, state, sizes and colours until it is migrated)

use std::ops::RangeInclusive;

use egui::{Color32, CornerRadius, EventFilter, Id, Key, PointerButton, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

mod zoom;

pub use zoom::{ZoomBar, ZoomBarLabels, ZoomBarResponse, ZoomBarStyle};

/// A number typed into the value field, with or without its suffix. The suffix itself is taken
/// off first, so one with a digit in it (`24fps`) is not cut short; then whatever is left of a
/// half-typed one. A decimal comma counts as a point. Any other text after the number makes the
/// input invalid (`12xyz` is not 12), so the field keeps its value.
fn parse_typed(text: &str, suffix: &str) -> Option<f64> {
    let t = text.trim();
    let t = if suffix.is_empty() { t } else { t.strip_suffix(suffix).unwrap_or(t) };
    // The number is the leading run of digits and a separator; the rest is the suffix being typed.
    // The boundary cannot be the last digit, because a suffix may hold digits ("f/1s": "30 f/1" is
    // on its way to "30 f/1s").
    let sign = usize::from(t.starts_with(['-', '+']));
    let body = t.get(sign..).unwrap_or("");
    let end = sign + body.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(body.len());
    let number = t.get(..end).unwrap_or("");
    let rest = t.get(end..).unwrap_or("").trim();
    let half_typed = !suffix.is_empty() && suffix.starts_with(rest);
    if !(rest.is_empty() || rest == "." || rest == "," || half_typed) {
        return None;
    }
    number.replace(',', ".").parse().ok()
}

/// Snap `v` to `step` and clamp it into `lo..=hi`.
fn snap_to(v: f64, lo: f64, hi: f64, step: Option<f64>) -> f64 {
    let v = match step {
        // A step below the value's resolution makes the quotient overflow: keep the value as it
        // is instead of turning it into infinity and clamping to the end of the range.
        Some(s) => {
            let snapped = (v / s).round() * s;
            if snapped.is_finite() { snapped } else { v }
        }
        None => v,
    };
    if hi >= lo { v.clamp(lo, hi) } else { lo }
}

#[cfg(test)]
mod tests;

/// Colors for a [`Slider`], built from the application's own tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderStyle {
    /// The unfilled part of the track.
    pub track: Color32,
    /// The track from its start to the thumb, usually the accent.
    pub fill: Color32,
    /// The thumb's face and border.
    pub thumb: Color32,
    /// The border around the thumb's face.
    pub thumb_stroke: Stroke,
    /// The dot in the thumb's centre, usually the accent; it grows while hovered or dragged.
    pub dot: Color32,
    /// The tick at the default value ([`Slider::mark`]).
    pub mark: Color32,
    /// An outline around the thumb while the slider has keyboard focus; `Stroke::NONE` opts out.
    pub focus_stroke: Stroke,
}

impl SliderStyle {
    /// A style derived from egui visuals: the accent from `selection.bg_fill`, the track from the
    /// noninteractive border, the thumb from the window fill. Applications with design tokens
    /// should construct the style from those instead.
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        Self {
            track: v.widgets.noninteractive.bg_stroke.color,
            fill: v.selection.bg_fill,
            thumb: v.window_fill,
            thumb_stroke: Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color),
            dot: v.selection.bg_fill,
            mark: v.weak_text_color(),
            focus_stroke: v.selection.stroke,
        }
    }
}

/// How positions on the track map to values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    /// Equal distances are equal value changes.
    #[default]
    Linear,
    /// Equal distances are equal ratios (zoom: 50% and 200% sit equally far from 100%). The range
    /// must be positive; otherwise the slider falls back to linear.
    Logarithmic,
}

/// A slider; see the module documentation. Build it, then call [`Slider::show`].
pub struct Slider<'a> {
    value: &'a mut f64,
    range: RangeInclusive<f64>,
    label: &'a str,
    style: &'a SliderStyle,
    width: f32,
    scale: Scale,
    step: Option<f64>,
    mark: Option<f64>,
    field: Option<(usize, &'a str)>,
    text: Option<(usize, &'a str)>,
}

struct FieldEdit {
    v: f64,
    snapped: f64,
    settings_id: Id,
    draft_id: Id,
    draft: Option<f64>,
    field_enabled: bool,
    increment: bool,
    field_drag_id: Id,
}

/// The state the track drag handler needs for this pass.
struct TrackDrag {
    id: Id,
    drag_id: Id,
    pass: u64,
    saved: Option<(PointerButton, u64, f64)>,
    enabled: bool,
    x0: f32,
    x1: f32,
}

/// The pointer button holding a drag: primary when it is down, otherwise whichever button is.
fn drag_button(pointer: &egui::PointerState) -> Option<PointerButton> {
    [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2]
        .into_iter()
        .find(|button| pointer.button_down(*button))
}

/// Apply a DragValue field edit to `value`, keeping an off-grid draft out of the caller's model
/// until commit. Returns whether the model value changed.
fn apply_field_value(ui: &mut Ui, field: &mut Response, response: &mut Response, value: &mut f64, edit: FieldEdit) -> bool {
    let FieldEdit { v, snapped, settings_id, draft_id, draft, field_enabled, increment, field_drag_id } = edit;
    let incoming = *value;
    let editing = field.has_focus() && !field.lost_focus();
    let cancel_id = draft_id.with("escape");
    let cancelled_prev = ui.data_mut(|d| d.remove_temp::<bool>(cancel_id)).unwrap_or(false);
    let escape_pressed = ui.input(|i| i.key_pressed(Key::Escape));
    let escape_cancels = escape_pressed && (field.lost_focus() || draft.is_some());
    if escape_cancels {
        // DragValue keeps its own edit text and, after Escape, can still emit a focus-loss commit
        // on the following frame; suppress that delayed change as well.
        ui.data_mut(|d| d.insert_temp(cancel_id, true));
    }
    let cancelled = cancelled_prev || escape_cancels;
    let mut applied = false;
    if field_enabled && !cancelled {
        if editing && field.changed() {
            if increment {
                // Keyboard and accessibility increments publish their snapped result immediately,
                // even when the current value was off the step grid.
                ui.data_mut(|d| d.remove::<(Id, f64, f64)>(draft_id));
                if snapped != *value {
                    *value = snapped;
                    response.mark_changed();
                    applied = true;
                }
            } else if snapped == v {
                ui.data_mut(|d| d.remove::<(Id, f64, f64)>(draft_id));
                if v != *value {
                    *value = v;
                    response.mark_changed();
                    applied = true;
                }
            } else {
                ui.data_mut(|d| d.insert_temp(draft_id, (settings_id, incoming, v)));
            }
        } else if field.lost_focus() && draft.is_some() {
            ui.data_mut(|d| d.remove::<(Id, f64, f64)>(draft_id));
            if snapped != *value {
                *value = snapped;
                response.mark_changed();
                applied = true;
            }
        } else if field.changed() && snapped != *value {
            *value = snapped;
            response.mark_changed();
            applied = true;
        }
    } else {
        ui.data_mut(|d| d.remove::<(Id, f64, f64)>(draft_id));
    }
    if field.lost_focus() {
        ui.data_mut(|d| d.remove::<(Id, f64, f64)>(draft_id));
    }
    // Replay a value-field drag on the release frame for a release-only caller, just as the
    // track path does with its saved fraction. A release after the field was clipped still
    // completes the gesture that began while visible; a release after the slider was disabled,
    // its target setting or starting value changed, another button was released while the
    // drag's own button is still held, or the slider was not drawn on the release frame does
    // not. The saved entry carries its target setting, initiating button, starting value and
    // last drawn pass, so a drag left under another range, binding or gesture cannot fire.
    let pass = ui.ctx().cumulative_pass_nr();
    let saved = match ui.data(|d| d.get_temp::<(Id, PointerButton, f64, f64, u64)>(field_drag_id)) {
        Some(entry) if entry.4.saturating_add(1) >= pass => Some(entry),
        Some(_) => {
            ui.data_mut(|d| d.remove::<(Id, PointerButton, f64, f64, u64)>(field_drag_id));
            None
        }
        None => None,
    };
    let released = saved.is_some_and(|(_, button, _, _, _)| ui.input(|i| i.pointer.button_released(button)));
    // egui's interaction bookkeeping ends a drag on any button's release. While the saved drag's
    // own button is still held, that release is not this gesture's completion: hide the field's
    // transient drag-stopped flag and restore the drag so movement keeps updating the gesture.
    if let Some((_, button, _, _, _)) = saved
        && ui.is_enabled()
        && !released
        && ui.input(|i| i.pointer.button_down(button))
    {
        field.flags.remove(egui::response::Flags::DRAG_STOPPED);
        ui.ctx().set_dragged_id(field.id);
    }
    if ui.is_enabled() && released {
        ui.data_mut(|d| d.remove::<(Id, PointerButton, f64, f64, u64)>(field_drag_id));
        if let Some((target, _, base, saved, _)) = saved
            && target == settings_id
            && base.to_bits() == incoming.to_bits()
        {
            // The initiating button's release is the completion, even when a continuously
            // applying caller has already seen the dragged value.
            response.flags.insert(egui::response::Flags::DRAG_STOPPED);
            if saved != *value {
                *value = saved;
                response.mark_changed();
                applied = true;
            }
        } else {
            // A retired drag (its setting or starting value changed) must neither write nor
            // report completion for the replacement binding.
            field.flags.remove(egui::response::Flags::DRAG_STOPPED);
        }
    } else if !ui.is_enabled() {
        ui.data_mut(|d| d.remove::<(Id, PointerButton, f64, f64, u64)>(field_drag_id));
    } else if field.dragged() && field.changed() {
        let current = saved.filter(|(target, _, _, _, _)| *target == settings_id);
        let button = current.map(|(_, button, _, _, _)| button).or_else(|| ui.input(|i| drag_button(&i.pointer)));
        if let Some(button) = button {
            let base = current.map_or(incoming, |(_, _, base, _, _)| base);
            ui.data_mut(|d| d.insert_temp(field_drag_id, (settings_id, button, base, *value, pass)));
        }
    } else if !field.dragged() && !ui.input(|i| i.pointer.any_down()) {
        ui.data_mut(|d| d.remove::<(Id, PointerButton, f64, f64, u64)>(field_drag_id));
    }
    if let Some((target, button, base, saved, _)) = ui.data(|d| d.get_temp::<(Id, PointerButton, f64, f64, u64)>(field_drag_id)) {
        ui.data_mut(|d| d.insert_temp(field_drag_id, (target, button, base, saved, pass)));
    }
    applied
}

const HEIGHT: f32 = 20.0;
const THUMB_RADIUS: f32 = 7.0;

impl<'a> Slider<'a> {
    /// `label` names the slider for assistive technology and becomes its tooltip.
    pub fn new(value: &'a mut f64, range: RangeInclusive<f64>, label: &'a str, style: &'a SliderStyle) -> Self {
        Self { value, range, label, style, width: 110.0, scale: Scale::Linear, step: None, mark: None, field: None, text: None }
    }

    /// The track's width in points (default 110).
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// How positions on the track map to values; [`Scale::Linear`] unless set.
    pub fn scale(mut self, scale: Scale) -> Self {
        self.scale = scale;
        self
    }

    /// Snap values to multiples of `step` (zoom: whole percent). Without it the value is continuous.
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step).filter(|s| s.is_finite() && *s > 0.0);
        self
    }

    /// The default value: a tick on the track, and double-clicking the track returns to it.
    pub fn mark(mut self, value: f64) -> Self {
        self.mark = Some(value).filter(|v| v.is_finite());
        self
    }

    /// Show an editable value field after the track, with `decimals` decimals and a `suffix`
    /// (`%`, `×`, ` pt`). The field accepts a comma or a point and ignores the suffix when typed.
    pub fn editable(mut self, decimals: usize, suffix: &'a str) -> Self {
        self.field = Some((decimals.min(6), suffix));
        self
    }

    /// How assistive technology reads the value (`100%` for `(0, "%")`), without a field. An
    /// [`Slider::editable`] slider reads its value the way the field shows it.
    pub fn value_text(mut self, decimals: usize, suffix: &'a str) -> Self {
        self.text = Some((decimals.min(6), suffix));
        self
    }

    fn log(&self) -> bool {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        self.scale == Scale::Logarithmic && lo > 0.0 && hi > 0.0 && lo.ln() < hi.ln()
    }

    /// Track fraction (0–1) of `v`.
    fn fraction(&self, v: f64) -> f64 {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        if hi <= lo {
            return 0.0;
        }
        let f = if self.log() {
            (v.max(lo).ln() - lo.ln()) / (hi.ln() - lo.ln())
        } else {
            let span = hi - lo;
            // A span that overflows (`-1e308..=1e308`) still has a finite middle: normalise both
            // ends by the larger magnitude instead of subtracting them.
            if span.is_finite() {
                (v - lo) / span
            } else {
                let scale = lo.abs().max(hi.abs());
                (v / scale - lo / scale) / (hi / scale - lo / scale)
            }
        };
        if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// The value at track fraction `f`, snapped to the step and clamped to the range.
    fn value_at(&self, f: f64) -> f64 {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        let f = f.clamp(0.0, 1.0);
        let v = if self.log() {
            (lo.ln() + f * (hi.ln() - lo.ln())).exp()
        } else {
            let span = hi - lo;
            if span.is_finite() {
                lo + f * span
            } else {
                // Overflow-safe convex combination: half of `-1e308..=1e308` is 0, not infinity.
                lo * (1.0 - f) + hi * f
            }
        };
        self.snap(v)
    }

    fn snap(&self, v: f64) -> f64 {
        snap_to(v, *self.range.start(), *self.range.end(), self.step)
    }

    fn text(&self, v: f64, decimals: usize, suffix: &str) -> String {
        format!("{v:.decimals$}{suffix}")
    }

    /// Paint and handle the slider; the response reports `changed()` when the value changed
    /// this frame (by pointer, keyboard, accessibility action or the field) and
    /// `drag_stopped()` when a drag on the track ended.
    pub fn show(self, ui: &mut Ui) -> Response {
        // The track and its value field stay on one row, whatever the surrounding layout: a vertical
        // parent, or a wrapping one that would otherwise move the field to the next line.
        if let Some((decimals, suffix)) = self.field {
            let parent_wraps = ui.layout().main_wrap();
            if !ui.layout().is_horizontal() || parent_wraps {
                if parent_wraps && self.cursor_is_mid_row(ui) {
                    // The row is measured as a whole: starting in the sliver this row has left
                    // would overflow the parent even when the slider fits the next row. A wrapping
                    // layout reports the full row as available, so the room left is measured from
                    // the cursor to the row's right edge.
                    let track = self.width.max(2.0 * THUMB_RADIUS + 4.0);
                    let needed = track + ui.spacing().item_spacing.x + self.field_width(ui, decimals, suffix);
                    let remaining = ui.max_rect().right() - ui.cursor().min.x;
                    if needed > remaining {
                        ui.end_row();
                    }
                }
                return ui.horizontal(|ui| self.show_row(ui)).inner;
            }
        }
        self.show_row(ui)
    }

    /// Whether something is already placed on the wrapping layout's current row.
    fn cursor_is_mid_row(&self, ui: &Ui) -> bool {
        ui.cursor().min.x > ui.max_rect().left() + 0.5
    }

    /// The value field's width: the widest end of the range in its own format, plus its padding.
    fn field_width(&self, ui: &mut Ui, decimals: usize, suffix: &str) -> f32 {
        let style = ui.style();
        let font = style.drag_value_text_style.resolve(style);
        let widest = [*self.range.start(), *self.range.end()]
            .iter()
            .map(|v| ui.fonts_mut(|f| f.layout_no_wrap(self.text(*v, decimals, suffix), font.clone(), Color32::WHITE).size().x))
            .fold(0.0f32, f32::max);
        // `DragValue` keeps at least the interactive size, so the row measurement reserves that
        // too: `add_sized` cannot make it narrower than that.
        (widest + 2.0 * ui.spacing().button_padding.x + 4.0).max(ui.spacing().interact_size.x)
    }

    fn track_drag(&mut self, ui: &mut Ui, response: &mut Response, drag: TrackDrag, thumb_fraction: &mut f64) {
        let TrackDrag { id, drag_id, pass, saved, enabled, x0, x1 } = drag;
        let initiating = saved.map(|(button, _, _)| button);
        let released = initiating.is_some_and(|button| ui.input(|i| i.pointer.button_released(button)));
        let other_release = initiating
            .is_some_and(|button| ui.input(|i| !i.pointer.button_released(button) && i.pointer.any_released() && i.pointer.button_down(button)));
        let cancelled = response.drag_stopped() && !released && !other_release;
        if enabled
            && response.double_clicked()
            && let Some(mark) = self.mark
        {
            let v = self.snap(mark);
            if v != *self.value {
                *self.value = v;
                response.mark_changed();
            }
            *thumb_fraction = self.fraction(v);
        } else if !cancelled
            && let Some(p) = response.interact_pointer_pos()
            && (response.dragged() || response.clicked() || response.drag_started() || (response.drag_stopped() && !other_release))
        {
            let f = f64::from(((p.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0));
            if let Some(button) = initiating.or_else(|| ui.input(|i| drag_button(&i.pointer))) {
                ui.data_mut(|d| d.insert_temp(drag_id, (button, pass, f)));
            }
            *thumb_fraction = f;
            let v = self.value_at(f);
            if v != *self.value {
                *self.value = v;
                response.mark_changed();
            }
        }
        if cancelled {
            // Escape cancelled the native drag: retire the saved state and do not report a
            // completion, instead of refreshing it for a later release or external value update.
            ui.data_mut(|d| d.remove::<(PointerButton, u64, f64)>(drag_id));
            response.flags.remove(egui::response::Flags::DRAG_STOPPED);
        }
        if other_release {
            // Another button's release ended egui's drag bookkeeping while the drag's own button
            // is still held: hide completion and restore the drag so movement keeps updating it.
            response.flags.remove(egui::response::Flags::DRAG_STOPPED);
            ui.ctx().set_dragged_id(id);
        }
        let fraction = ui.data(|d| d.get_temp::<(PointerButton, u64, f64)>(drag_id)).map(|(_, _, f)| f);
        // The release frame may report no pointer position of its own: report where the drag ended,
        // so a caller that applies on release (and re-seeds `value` from its model every frame)
        // gets the dragged-to value, not the one it started from. This settles a drag that began
        // while visible even if the track is clipped on its release frame.
        if !cancelled
            && released
            && let Some(f) = fraction
        {
            let v = self.value_at(f);
            if v != *self.value {
                *self.value = v;
                response.mark_changed();
            }
            // The thumb shows the released value this frame too, not the re-seeded one.
            *thumb_fraction = self.fraction(v);
            ui.data_mut(|d| d.remove::<(PointerButton, u64, f64)>(drag_id));
        } else if !other_release && fraction.is_some() && !response.dragged() && !ui.input(|i| i.pointer.any_down()) {
            ui.data_mut(|d| d.remove::<(PointerButton, u64, f64)>(drag_id));
        }
        if let Some((button, _, f)) = ui.data(|d| d.get_temp::<(PointerButton, u64, f64)>(drag_id)) {
            ui.data_mut(|d| d.insert_temp(drag_id, (button, pass, f)));
        }
    }

    fn show_row(mut self, ui: &mut Ui) -> Response {
        if !self.value.is_finite() {
            *self.value = *self.range.start();
        }
        let size = vec2(self.width.max(2.0 * THUMB_RADIUS + 4.0), HEIGHT);
        let (id, rect) = ui.allocate_space(size);
        let visible = ui.clip_rect().intersect(rect).is_positive();
        let drag_id = id.with("drag-fraction");
        let pass = ui.ctx().cumulative_pass_nr();
        let mut saved = ui.data(|d| d.get_temp::<(PointerButton, u64, f64)>(drag_id));
        if saved.is_some_and(|(_, last, _)| last.saturating_add(1) < pass) {
            ui.data_mut(|d| d.remove::<(PointerButton, u64, f64)>(drag_id));
            saved = None;
        }
        // A drag in progress (even if egui stops reporting it as dragged on its release frame)
        // still needs this frame to deliver the release, so the gesture can settle.
        let dragging = ui.ctx().is_being_dragged(id) || saved.is_some();
        let mut response = ui.interact(rect, id, if visible || dragging { Sense::click_and_drag() } else { Sense::hover() });
        if !visible {
            ui.memory_mut(|m| m.ignore_focus(id));
        }
        let enabled = ui.is_enabled() && visible;
        let drag_active = ui.is_enabled() && (visible || dragging);
        let (x0, x1) = (rect.left() + THUMB_RADIUS, rect.right() - THUMB_RADIUS);
        let mut thumb_fraction = self.fraction(*self.value);

        if drag_active {
            let drag = TrackDrag { id, drag_id, pass, saved, enabled, x0, x1 };
            self.track_drag(ui, &mut response, drag, &mut thumb_fraction);
        }
        if enabled {
            let (mut down, mut up) = (0i32, 0i32);
            // Home and End go straight to an end of the range instead of counting steps.
            let mut jump = None;
            if response.has_focus() {
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(response.id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() })
                });
                ui.input(|i| {
                    down += i.num_presses(Key::ArrowLeft) as i32 + i.num_presses(Key::ArrowDown) as i32 + 10 * i.num_presses(Key::PageDown) as i32;
                    up += i.num_presses(Key::ArrowRight) as i32 + i.num_presses(Key::ArrowUp) as i32 + 10 * i.num_presses(Key::PageUp) as i32;
                    if i.key_pressed(Key::Home) {
                        jump = Some(*self.range.start());
                    }
                    if i.key_pressed(Key::End) {
                        jump = Some(*self.range.end());
                    }
                });
            }
            ui.input(|i| {
                use egui::accesskit::Action;
                down += i.num_accesskit_action_requests(response.id, Action::Decrement) as i32;
                up += i.num_accesskit_action_requests(response.id, Action::Increment) as i32;
            });
            let steps = up - down;
            if steps != 0 || jump.is_some() {
                let v = match (jump, self.step) {
                    // The ends exactly, even off the step grid (`0..=10.3` with a step of 1).
                    (Some(end), _) => {
                        if self.range.end() >= self.range.start() {
                            end
                        } else {
                            *self.range.start()
                        }
                    }
                    (None, Some(s)) => self.snap(*self.value + f64::from(steps) * s),
                    (None, None) => self.value_at(self.fraction(*self.value) + f64::from(steps) * 0.01),
                };
                if v != *self.value {
                    *self.value = v;
                    response.mark_changed();
                }
                thumb_fraction = self.fraction(v);
            }
        }

        let mut field_response = None;
        let mut field_applied = false;
        if let Some((decimals, suffix)) = self.field {
            // A fixed width (the wider end of the range), so the field never resizes.
            let field_width = self.field_width(ui, decimals, suffix);
            // The draft and saved drag are keyed by the widget, with the target settings stored
            // inside them, so switching settings retires the old entry instead of leaving it to
            // return when the settings come back.
            let settings_id = response.id.with((
                "field-settings",
                self.label,
                suffix,
                decimals,
                self.range.start().to_bits(),
                self.range.end().to_bits(),
                self.step.map(f64::to_bits),
            ));
            let draft_id = response.id.with("field-draft");
            let suffix_owned = suffix.to_string();
            let typed_suffix = suffix.trim().to_string();
            let range = self.range.clone();
            let stored = ui.data(|d| d.get_temp::<(Id, f64, f64)>(draft_id));
            let draft = match stored {
                Some((settings, base, draft)) if settings == settings_id && base.to_bits() == self.value.to_bits() => Some(draft),
                Some(_) => {
                    ui.data_mut(|d| d.remove::<(Id, f64, f64)>(draft_id));
                    None
                }
                None => None,
            };
            let field_drag_id = response.id.with("field-drag");
            let field_id_key = draft_id.with("field-id");
            let prev_field_id = ui.data(|d| d.get_temp::<Id>(field_id_key));
            let field_focused = prev_field_id.is_some_and(|id| ui.memory(|m| m.has_focus(id)));
            let arrow_increment = field_focused && ui.input(|i| i.num_presses(Key::ArrowUp) + i.num_presses(Key::ArrowDown) > 0);
            let access_increment = prev_field_id.is_some_and(|id| {
                ui.input(|i| {
                    use egui::accesskit::Action;
                    i.num_accesskit_action_requests(id, Action::Increment)
                        + i.num_accesskit_action_requests(id, Action::Decrement)
                        + i.num_accesskit_action_requests(id, Action::SetValue)
                        > 0
                })
            });
            let increment = arrow_increment || access_increment;
            let (snap_lo, snap_hi, snap_step) = (*self.range.start(), *self.range.end(), self.step);
            let pass = ui.ctx().cumulative_pass_nr();
            let saved_drag = ui.data(|d| d.get_temp::<(Id, PointerButton, f64, f64, u64)>(field_drag_id));
            let active_drag = saved_drag.and_then(|(target, button, base, saved, last)| {
                (target == settings_id
                    && last.saturating_add(1) >= pass
                    && (base.to_bits() == self.value.to_bits() || saved.to_bits() == self.value.to_bits())
                    && ui.is_enabled()
                    && ui.input(|i| i.pointer.button_down(button) && !i.pointer.button_released(button)))
                .then_some(saved)
            });
            let mut v = active_drag.or(draft).unwrap_or(*self.value);
            let drag_speed = self.step.unwrap_or(1.0).abs().max(f64::EPSILON);
            let cursor = ui.cursor();
            let field_rect = if ui.layout().main_dir == egui::Direction::RightToLeft {
                Rect::from_min_max(pos2(cursor.max.x - field_width, cursor.min.y), pos2(cursor.max.x, cursor.min.y + HEIGHT))
            } else {
                Rect::from_min_size(cursor.min, vec2(field_width, HEIGHT))
            };
            let field_visible = ui.clip_rect().intersect(field_rect).is_positive();
            let field_enabled = ui.is_enabled() && field_visible;
            let mut field = ui
                .add_enabled_ui(field_visible, |ui| {
                    ui.add_sized(
                        vec2(field_width, HEIGHT),
                        egui::DragValue::new(&mut v)
                            .range(range)
                            // Typing a long number must not widen the fixed-size field: the text scrolls
                            // inside it instead of moving the controls beside it.
                            .clip_text(true)
                            // A value outside the range is shown as it is until the user edits it: adding
                            // the field must not clamp an untouched value.
                            .clamp_existing_to_range(false)
                            .speed(drag_speed)
                            .custom_formatter(move |v, _| {
                                // Increments report the accepted snapped result in the same frame;
                                // typed off-grid drafts keep showing exactly what was typed.
                                let v = if increment { snap_to(v, snap_lo, snap_hi, snap_step) } else { v };
                                format!("{v:.decimals$}{suffix_owned}")
                            })
                            .custom_parser(move |t| parse_typed(t, &typed_suffix)),
                    )
                })
                .inner
                .accessible_name(self.label);
            // A typed value that snaps back to the current one (100.4 with a step of 1) is no
            // change: the field stays in the response (its rect and interaction) but its own
            // changed flag is not passed on. A disabled or clipped field cannot change anything.
            let snapped = self.snap(v);
            let edit = FieldEdit { v, snapped, settings_id, draft_id, draft, field_enabled, increment, field_drag_id };
            field_applied = apply_field_value(ui, &mut field, &mut response, self.value, edit);
            ui.data_mut(|d| d.insert_temp(field_id_key, field.id));
            if field_applied {
                let accepted = format!("{:.decimals$}{suffix}", *self.value);
                ui.ctx().accesskit_node_builder(field.id, |builder| {
                    builder.set_numeric_value(*self.value);
                    builder.set_value(accepted);
                });
            }
            if field.changed() && !field_applied {
                field.flags.remove(egui::response::Flags::CHANGED);
            }
            field_response = Some(field);
        }
        if field_applied {
            thumb_fraction = self.fraction(*self.value);
        }

        // Paint. While dragging, the thumb sits under the pointer even if the value snapped.
        if response.dragged()
            && let Some(f) = ui.data(|d| d.get_temp::<f64>(drag_id))
        {
            thumb_fraction = f;
        }
        let s = self.style;
        let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
        let y = rect.center().y;
        let x = x0 + thumb_fraction as f32 * (x1 - x0);
        let track = Rect::from_min_max(pos2(x0, y - 2.0), pos2(x1, y + 2.0));
        let painter = ui.painter();
        painter.rect_filled(track, CornerRadius::same(2), fade(s.track));
        painter.rect_filled(Rect::from_min_max(track.min, pos2(x, track.max.y)), CornerRadius::same(2), fade(s.fill));
        if let Some(mark) = self.mark {
            let mx = x0 + self.fraction(mark) as f32 * (x1 - x0);
            painter.line_segment([pos2(mx, y - 6.0), pos2(mx, y + 6.0)], Stroke::new(1.0, fade(s.mark)));
        }
        let hot = enabled && (response.hovered() || response.dragged());
        let center = pos2(x, y);
        painter.circle(center, THUMB_RADIUS, fade(s.thumb), Stroke::new(s.thumb_stroke.width, fade(s.thumb_stroke.color)));
        painter.circle_filled(center, if hot { 4.5 } else { 3.5 }, fade(s.dot));
        if response.has_focus() && s.focus_stroke != Stroke::NONE {
            let r = Rect::from_center_size(center, Vec2::splat(2.0 * THUMB_RADIUS + 4.0));
            painter.rect_stroke(r, CornerRadius::same(THUMB_RADIUS as u8 + 2), s.focus_stroke, StrokeKind::Outside);
        }

        let value = *self.value;
        let label = self.label.to_string();
        let text = self.field.or(self.text).map(|(d, suffix)| format!("{value:.d$}{suffix}"));
        response.widget_info(|| egui::WidgetInfo { current_text_value: text.clone(), ..egui::WidgetInfo::slider(enabled, value, &label) });
        // The range and step, in the value's own units, as egui's slider reports them, plus the two
        // actions this slider honours: each is advertised only while the value can still move that
        // way. `widget_info` does not add them.
        let (low, high, current) = (*self.range.start(), *self.range.end(), *self.value);
        ui.ctx().accesskit_node_builder(response.id, |node| {
            use egui::accesskit::Action;
            node.set_min_numeric_value(low);
            node.set_max_numeric_value(high);
            if let Some(step) = self.step {
                node.set_numeric_value_step(step);
            }
            if enabled && current < high {
                node.add_action(Action::Increment);
            }
            if enabled && low < current {
                node.add_action(Action::Decrement);
            }
        });
        let mut response = response.on_hover_text(self.label);
        if let Some(field) = field_response {
            response = response.union(field);
        }
        response
    }
}
