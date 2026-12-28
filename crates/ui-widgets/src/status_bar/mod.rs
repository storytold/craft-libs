//! The status bar every Craft app shows along the bottom of the window: context on the left
//! (page or slide, word count, language, messages), view switches and the [`ZoomBar`] on the
//! right, at one height with one text size.
//!
//! [`ZoomBar`]: crate::slider::ZoomBar
//!
//! design: allow[api/non-exhaustive, contract/access, contract/allocate, contract/entry, contract/layers, literal-size/corner-radius, literal-size/stroke, literal-size/vec2, style-mutation, test/cfg-test, test/literal-size, tooltip/stock](StatusBar is ported Office-style chrome that predates the contract framework; it draws its own egui parts, state, sizes and colours until it is migrated)

use egui::{Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// Colours and metrics; [`StatusBarStyle::from_visuals`] derives them from egui's visuals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusBarStyle {
    /// The bar's background.
    pub fill: Color32,
    /// The hairline along the bar's top.
    pub border: Color32,
    /// The context text's colour.
    pub text: Color32,
    /// A control's fill while hovered.
    pub hover: Color32,
    /// A selected view button's fill.
    pub selected: Color32,
    /// The icons and labels' colour.
    pub icon: Color32,
    /// The bar's height.
    pub height: f32,
    /// The text size.
    pub font: f32,
}

impl StatusBarStyle {
    /// A style derived from egui's visuals.
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        Self {
            fill: v.panel_fill,
            border: v.widgets.noninteractive.bg_stroke.color,
            text: v.weak_text_color(),
            hover: v.widgets.hovered.weak_bg_fill,
            selected: v.widgets.inactive.weak_bg_fill,
            icon: v.text_color(),
            height: 26.0,
            font: 12.0,
        }
    }
}

const PAD_X: f32 = 10.0;
const GAP: f32 = 4.0;

/// See the module documentation.
pub struct StatusBar<'a> {
    style: &'a StatusBarStyle,
}

impl<'a> StatusBar<'a> {
    /// A status bar in this style.
    pub fn new(style: &'a StatusBarStyle) -> Self {
        Self { style }
    }

    /// Draws the bar across the available width: `left` lays out left to right from the start,
    /// `right` right to left from the end (so its first item sits at the edge, and later items to
    /// its left).
    pub fn show(self, ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) -> Response {
        let s = self.style;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), s.height), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::ZERO, s.fill);
        ui.painter().hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, s.border));
        let inner = rect.shrink2(vec2(PAD_X, 2.0));
        // A child Ui, not a scope: the zones lay out inside the bar without growing or moving the
        // bar's own allocation in the parent, so the widget after the bar starts below it.
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)));
        // Right-hand controls wider than the bar stop at its edge instead of reaching over the
        // panel beside it.
        row.shrink_clip_rect(rect);
        row.spacing_mut().item_spacing = vec2(GAP, 0.0);
        right(&mut row);
        // Never inverted: in a window too narrow for the right-hand controls the left zone is
        // simply empty.
        let rest = Rect::from_min_max(inner.min, pos2((row.min_rect().left() - GAP * 2.0).max(inner.min.x), inner.bottom()));
        // Explicit identity: left-zone controls keep their ids (and keyboard focus) when the
        // right zone adds or removes controls, instead of shifting with the row's allocation.
        row.scope_builder(
            egui::UiBuilder::new().scope_id(response.id.with("left")).max_rect(rest).layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.shrink_clip_rect(rest);
                ui.spacing_mut().item_spacing = vec2(GAP * 3.0, 0.0);
                // No room left by the right-hand controls: the zone is disabled, not just clipped. A
                // control that kept keyboard focus would otherwise still take Enter while invisible.
                if rest.width() <= 0.0 {
                    ui.disable();
                }
                left(ui);
            },
        );
        response
    }
}

/// The keyboard-focus ring a status-bar control draws when it has focus, pointer or not.
fn focus_ring(ui: &Ui, response: &Response, rect: Rect) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(3), ui.visuals().selection.stroke, StrokeKind::Inside);
    }
}

/// A status-bar control's allocation: it takes clicks and keyboard focus only while some of it is
/// inside the bar's clip. A control clipped past the bar's edge cannot be seen, so it must not
/// keep focus or take Enter behind that edge.
fn control(ui: &mut Ui, size: Vec2) -> (Rect, Response, bool) {
    let (id, rect) = ui.allocate_space(size);
    let visible = ui.clip_rect().intersect(rect).is_positive();
    let response = ui.interact(rect, id, if visible { Sense::click() } else { Sense::hover() });
    (rect, response, visible)
}

/// Context text that may be clickable (Word's word count opens Word Count).
pub fn item(ui: &mut Ui, style: &StatusBarStyle, text: &str) -> Response {
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), FontId::proportional(style.font), style.text));
    let (rect, response, visible) = control(ui, vec2(galley.size().x + 8.0, style.height - 6.0));
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), style.hover);
    }
    focus_ring(ui, &response, rect);
    ui.painter().galley(pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0), galley, style.text);
    let (text, enabled) = (text.to_string(), ui.is_enabled() && visible);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &text));
    response
}

/// A view switch (Print Layout, Normal, Slide Sorter…): a 22×20 icon button, filled when
/// `selected`. `paint` draws the icon in the given colour.
pub fn view_button(ui: &mut Ui, style: &StatusBarStyle, selected: bool, label: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> Response {
    let (rect, response, visible) = control(ui, vec2(24.0, style.height - 6.0));
    if selected {
        ui.painter().rect(rect, CornerRadius::same(3), style.selected, Stroke::NONE, StrokeKind::Inside);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), style.hover);
    }
    // Independent of `selected`: a selected, focused view still shows the keyboard focus.
    focus_ring(ui, &response, rect);
    paint(ui.painter(), Rect::from_center_size(rect.center(), vec2(14.0, 14.0)), style.icon);
    let (label, enabled) = (label.to_string(), ui.is_enabled() && visible);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, selected, &label));
    response.on_hover_text(label)
}

/// A text label with an icon at its left (Notes, Comments, Focus).
pub fn text_button(ui: &mut Ui, style: &StatusBarStyle, label: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> Response {
    let w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), FontId::proportional(style.font), style.text).size().x);
    let (rect, response, visible) = control(ui, vec2(w + 26.0, style.height - 6.0));
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), style.hover);
    }
    focus_ring(ui, &response, rect);
    paint(ui.painter(), Rect::from_center_size(pos2(rect.left() + 11.0, rect.center().y), vec2(13.0, 13.0)), style.icon);
    ui.painter().text(pos2(rect.left() + 21.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(style.font), style.text);
    let (label, enabled) = (label.to_string(), ui.is_enabled() && visible);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window narrower than the right-hand controls leaves the left zone empty, not inverted.
    #[test]
    fn a_narrow_bar_keeps_a_valid_left_zone() {
        let ctx = egui::Context::default();
        let style = StatusBarStyle::from_visuals(&egui::Visuals::light());
        let mut left_rect = None;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(60.0, 40.0))), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            StatusBar::new(&style).show(
                ui,
                |ui| left_rect = Some(ui.max_rect()),
                |ui| {
                    ui.allocate_exact_size(vec2(200.0, 10.0), Sense::hover());
                },
            );
        });
        full.textures_delta.clear();
        let r = left_rect.expect("the left zone is laid out");
        assert!(r.width() >= 0.0 && r.height() >= 0.0, "{r:?}");
    }

    /// A right-hand control clipped completely past the bar's edge drops keyboard focus and cannot
    /// take Enter behind the bar's edge; a visible control beside it still takes both.
    #[test]
    fn a_clipped_right_button_cannot_keep_focus_or_take_enter() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let style = StatusBarStyle::from_visuals(&egui::Visuals::light());
        let frame = |width: f32, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 40.0))), events, ..Default::default() };
            let mut clicked = [false; 3];
            let mut ids = Vec::new();
            let mut full = ctx.run_ui(input, |ui| {
                StatusBar::new(&style).show(
                    ui,
                    |_| {},
                    |ui| {
                        for (i, label) in ["First", "Second", "Third"].into_iter().enumerate() {
                            let response = view_button(ui, &style, false, label, |_, _, _| {});
                            clicked[i] |= response.clicked();
                            ids.push(response.id);
                        }
                    },
                );
            });
            full.textures_delta.clear();
            (clicked, ids)
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let (_, ids) = frame(300.0, vec![]);
        let third = ids[2];
        let mut reached = false;
        for _ in 0..6 {
            frame(300.0, vec![key(egui::Key::Tab)]);
            frame(300.0, vec![]);
            if ctx.memory(|m| m.focused()) == Some(third) {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab reaches the third view button while the bar is wide");
        // Narrow the bar until the third button is completely outside its clip.
        frame(60.0, vec![]);
        assert_ne!(ctx.memory(|m| m.focused()), Some(third), "the clipped button drops keyboard focus");
        let (clicked, _) = frame(60.0, vec![key(egui::Key::Enter)]);
        assert!(clicked.iter().all(|c| !*c), "the clipped button cannot take Enter: {clicked:?}");
        // The first button is still visible and keeps keyboard focus and activation.
        frame(60.0, vec![key(egui::Key::Tab)]);
        frame(60.0, vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(ids[0]), "Tab reaches the visible button");
        let (clicked, _) = frame(60.0, vec![key(egui::Key::Enter)]);
        assert!(clicked[0], "the visible button still takes Enter: {clicked:?}");
    }

    /// A left zone with no room left by the right-hand controls is disabled, so a control in it
    /// cannot take keyboard activation while invisible; with room, it stays enabled.
    #[test]
    fn a_left_zone_with_no_room_is_disabled() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let style = StatusBarStyle::from_visuals(&egui::Visuals::light());
        let left_enabled = |width: f32| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 40.0))), ..Default::default() };
            let mut full = ctx.run_ui(input, |ui| {
                StatusBar::new(&style).show(
                    ui,
                    |ui| {
                        item(ui, &style, "Ready");
                    },
                    |ui| {
                        ui.allocate_exact_size(vec2(200.0, 10.0), Sense::hover());
                    },
                );
            });
            full.textures_delta.clear();
            let update = full.platform_output.accesskit_update.expect("accesskit is on");
            let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Ready")).expect("the left item is laid out");
            !node.is_disabled()
        };
        assert!(!left_enabled(60.0), "a left zone the right-hand controls left no room for is disabled");
        assert!(left_enabled(400.0), "a left zone with room stays enabled");
    }

    /// Both zones paint and take input only inside the bar and inside the parent's clip: right-hand
    /// controls wider than the bar stop at its edge, and a bar in a clipped panel stays in it.
    #[test]
    fn both_zones_stay_inside_the_bar_and_the_parent_clip() {
        let ctx = egui::Context::default();
        let style = StatusBarStyle::from_visuals(&egui::Visuals::light());
        let (mut bar, mut left_clip, mut right_clip) = (Rect::NOTHING, Rect::NOTHING, Rect::NOTHING);
        let parent = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(150.0, 40.0));
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 40.0))), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(parent);
            bar = StatusBar::new(&style)
                .show(
                    ui,
                    |ui| left_clip = ui.clip_rect(),
                    |ui| {
                        ui.allocate_exact_size(vec2(500.0, 10.0), Sense::hover());
                        right_clip = ui.clip_rect();
                    },
                )
                .rect;
        });
        full.textures_delta.clear();
        let inside = parent.intersect(bar);
        for (zone, clip) in [("left", left_clip), ("right", right_clip)] {
            assert!(inside.contains_rect(clip) || !clip.is_positive(), "{zone}: {clip:?} outside {inside:?}");
        }
    }

    /// The bar takes only its own room: a right-hand control wider than the bar does not grow its
    /// parent, and the widget after the bar starts below it instead of overlapping it.
    #[test]
    fn the_bar_keeps_the_parent_bounds_and_the_next_widget_below_it() {
        let ctx = egui::Context::default();
        let style = StatusBarStyle::from_visuals(&egui::Visuals::light());
        let (mut bar, mut parent, mut next) = (Rect::NOTHING, Rect::NOTHING, Rect::NOTHING);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(60.0, 40.0))), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| {
            bar = StatusBar::new(&style)
                .show(
                    ui,
                    |_| {},
                    |ui| {
                        ui.allocate_exact_size(vec2(200.0, 10.0), Sense::hover());
                    },
                )
                .rect;
            parent = ui.min_rect();
            next = ui.allocate_exact_size(vec2(20.0, 10.0), Sense::hover()).0;
        });
        full.textures_delta.clear();
        assert!(parent.width() <= bar.width() + 0.01, "the bar grew its parent: {parent:?} for {bar:?}");
        assert!(next.top() >= bar.bottom() - 0.01, "the next widget overlaps the bar: {next:?} {bar:?}");
    }

    /// A focused left-zone control keeps its identity and focus when the right zone gains or loses
    /// a control: left-zone ids do not depend on right-zone allocations.
    #[test]
    fn a_left_zone_control_keeps_its_id_and_focus_when_the_right_zone_changes() {
        let ctx = egui::Context::default();
        let style = StatusBarStyle::from_visuals(&egui::Visuals::light());
        let frame = |right_buttons: usize, events: Vec<egui::Event>| -> egui::Id {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 40.0))), events, ..Default::default() };
            let mut left_id = egui::Id::NULL;
            let mut full = ctx.run_ui(input, |ui| {
                StatusBar::new(&style).show(
                    ui,
                    |ui| left_id = item(ui, &style, "Ready").id,
                    |ui| {
                        for label in ["First", "Second"].into_iter().take(right_buttons) {
                            view_button(ui, &style, false, label, |_, _, _| {});
                        }
                    },
                );
            });
            full.textures_delta.clear();
            left_id
        };
        let first = frame(1, vec![]);
        frame(1, vec![]);
        ctx.memory_mut(|m| m.request_focus(first));
        frame(1, vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(first), "the left item takes focus");
        let changed = frame(2, vec![]);
        assert_eq!(changed, first, "the left item keeps its id when a right control is added");
        frame(2, vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(first), "the left item keeps focus while the right zone changes");
    }
}
