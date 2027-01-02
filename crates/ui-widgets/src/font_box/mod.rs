//! The font name and size controls every Craft app with text shows the same way: two rounded
//! fields with the chevron inside, both typeable, each opening a list; then grow/shrink font and,
//! optionally, clear formatting.
//!
//! The application owns the font list, the size presets, previews and what a change does; the
//! control only edits the two values it is given and reports what happened.
//!
//! design: allow[api/non-exhaustive, contract/access, contract/allocate, contract/containers, contract/egui-import, contract/egui-widget, contract/entry, contract/keys, contract/layers, contract/memory, contract/pointer, literal-size/corner-radius, literal-size/stroke, literal-size/vec2, style-mutation, style/states-field, test/cfg-test, tooltip/stock](FontBox is ported Office-style chrome that predates the contract framework; it draws its own egui parts, state, sizes and colours until it is migrated)

use egui::{Align, Align2, Color32, CornerRadius, FontId, Id, Key, Rect, Response, Sense, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2};

/// Colours and metrics; [`FontBoxStyle::from_visuals`] derives them from egui's visuals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontBoxStyle {
    /// The field background.
    pub fill: Color32,
    /// The field's border.
    pub border: Color32,
    /// The border while the pointer is over the field.
    pub border_hover: Color32,
    /// The border while the field is being edited or its list is open.
    pub focus: Color32,
    /// The typed value's colour.
    pub text: Color32,
    /// The chevron that opens the list.
    pub chevron: Color32,
    /// The chevron's fill while hovered.
    pub hover: Color32,
    /// The small marks of grow/shrink and clear formatting. Icons look the same in every app, so
    /// this is not the app's accent: by default it is the text colour.
    pub mark: Color32,
    /// The field's corner radius.
    pub radius: u8,
    /// The height of a field and of a glyph button.
    pub height: f32,
    /// The size the field's own text is drawn at.
    pub font: f32,
}

impl FontBoxStyle {
    /// A style derived from egui's visuals.
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        Self {
            fill: v.extreme_bg_color,
            border: v.widgets.noninteractive.bg_stroke.color,
            border_hover: v.widgets.hovered.bg_stroke.color,
            focus: v.selection.bg_fill,
            text: v.text_color(),
            chevron: v.weak_text_color(),
            hover: v.widgets.hovered.weak_bg_fill,
            mark: v.text_color(),
            radius: 4,
            height: 24.0,
            font: 13.0,
        }
    }
}

/// Accessible names and tooltips, in the interface language.
#[derive(Clone, Copy, Debug)]
pub struct FontBoxLabels<'a> {
    /// The family field's name.
    pub font: &'a str,
    /// The size field's name.
    pub size: &'a str,
    /// The grow button's name.
    pub grow: &'a str,
    /// The shrink button's name.
    pub shrink: &'a str,
    /// The clear-formatting button's name.
    pub clear: &'a str,
}

/// What happened this frame.
#[derive(Debug, Default)]
pub struct FontBoxResponse {
    /// The family changed from the field or the list; apply it.
    pub family_changed: bool,
    /// The size changed from the field, the list or grow/shrink.
    pub size_changed: bool,
    /// The clear-formatting button was clicked.
    pub clear_clicked: bool,
}

/// Word's size list; [`FontBox::sizes`] replaces it.
pub const DEFAULT_SIZES: &[f32] = &[8.0, 9.0, 10.0, 10.5, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 36.0, 48.0, 72.0];

/// The smallest size the field accepts (Word's limit).
pub const MIN_SIZE: f32 = 1.0;
/// The largest size the field accepts (Word's limit).
pub const MAX_SIZE: f32 = 1638.0;

type Preview<'a> = &'a dyn Fn(&str) -> Option<FontId>;

/// See the module documentation.
pub struct FontBox<'a> {
    family: &'a mut String,
    size: &'a mut Option<f32>,
    families: &'a [String],
    sizes: &'a [f32],
    style: &'a FontBoxStyle,
    labels: FontBoxLabels<'a>,
    family_width: f32,
    size_width: f32,
    grow_shrink: bool,
    clear: bool,
    preview: Option<Preview<'a>>,
    enabled: bool,
    hint: Option<(&'a str, f32)>,
}

impl<'a> FontBox<'a> {
    /// `family` empty or `size` `None` shows that field blank: a selection with mixed values.
    pub fn new(
        family: &'a mut String,
        size: &'a mut Option<f32>,
        families: &'a [String],
        style: &'a FontBoxStyle,
        labels: FontBoxLabels<'a>,
    ) -> Self {
        Self {
            family,
            size,
            families,
            sizes: DEFAULT_SIZES,
            style,
            labels,
            family_width: 150.0,
            size_width: 56.0,
            grow_shrink: true,
            clear: false,
            preview: None,
            enabled: true,
            hint: None,
        }
    }

    /// Replaces Word's preset size list.
    pub fn sizes(mut self, sizes: &'a [f32]) -> Self {
        self.sizes = sizes;
        self
    }

    /// Sets the family and size fields' widths.
    pub fn widths(mut self, family: f32, size: f32) -> Self {
        self.family_width = family;
        self.size_width = size;
        self
    }

    /// Show the grow/shrink buttons (on by default).
    pub fn grow_shrink(mut self, on: bool) -> Self {
        self.grow_shrink = on;
        self
    }

    /// Show the clear formatting button.
    pub fn clear(mut self, on: bool) -> Self {
        self.clear = on;
        self
    }

    /// Draw each family in the list in its own face, when the app has it loaded.
    pub fn preview(mut self, preview: Preview<'a>) -> Self {
        self.preview = Some(preview);
        self
    }

    /// Off when there is no text to format (nothing selected on a slide, a picture selected): the
    /// control stays in place, lightly dimmed and inert, instead of turning into empty boxes.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// What a disabled control shows, dimmed: usually the theme's body font and size. Without a
    /// hint a disabled control shows its values as they are.
    pub fn hint(mut self, family: &'a str, size: f32) -> Self {
        self.hint = Some((family, size));
        self
    }

    /// Draws the control and reports what happened this frame.
    pub fn show(self, ui: &mut Ui) -> FontBoxResponse {
        let mut out = FontBoxResponse::default();
        let id = ui.scope_id().with("craft_font_box").with(ui.next_auto_id());
        let enabled = self.enabled;
        let hint = if enabled { None } else { self.hint };
        // Becoming disabled — on its own or with its parent `Ui` — abandons whatever was being
        // typed: egui takes focus from a disabled field, and neither that nor the next frame may
        // commit the abandoned text. A sizing pass (an `Area`'s invisible first frame) is not the
        // control being disabled: its pending edit has to survive until the content is shown.
        if !enabled || (!ui.is_enabled() && !ui.is_sizing_pass()) {
            ui.data_mut(|d| {
                for field in ["family", "size"] {
                    d.remove::<String>(id.with(field).with("buf"));
                    d.remove::<bool>(id.with(field).with("edited"));
                }
            });
        }
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let style = *self.style;
                let shown = match hint {
                    Some((family, _)) if self.family.is_empty() => family.to_string(),
                    _ => self.family.clone(),
                };
                // The lists are only built while a popup is open, not every frame.
                let families = self.families;
                let family_list = || families.to_vec();
                let family_selected = |_: usize, value: &str| value == shown.as_str();
                if let Some((v, _)) =
                    field(ui, id.with("family"), &style, self.family_width, &shown, self.labels.font, &family_list, &family_selected, self.preview)
                    && !v.trim().is_empty()
                    && v.trim() != self.family.as_str()
                {
                    *self.family = v.trim().to_string();
                    out.family_changed = true;
                }
                let current_size = *self.size;
                let shown = self.size.or(hint.map(|(_, size)| size)).map(format_size).unwrap_or_default();
                let sizes = self.sizes;
                let size_list = || sizes.iter().map(|s| format_size(*s)).collect();
                let size_selected = |index: usize, _: &str| current_size.is_some_and(|size| sizes.get(index).is_some_and(|preset| *preset == size));
                if let Some((v, picked)) =
                    field(ui, id.with("size"), &style, self.size_width, &shown, self.labels.size, &size_list, &size_selected, None)
                    // A picked preset keeps its own numeric value, even off a half point; only typed
                    // text rounds to the nearest half point and Word's limits.
                    // A picked row keeps that row's own numeric value, even off the half-point grid
                    // and even when two presets format the same; only typed text goes through
                    // `parse_size`.
                    && let Some(s) = picked.and_then(|i| sizes.get(i).copied()).or_else(|| parse_size(&v))
                    && Some(s) != *self.size
                {
                    *self.size = Some(s);
                    out.size_changed = true;
                }
                if self.grow_shrink {
                    if glyph_button(ui, &style, Glyph::Grow, self.labels.grow).clicked() {
                        // Grow and shrink clamp at the limits, so a click there leaves the size
                        // as it is: that is no change, and the field and list paths say so too.
                        let next = step(*self.size, self.sizes, true);
                        if Some(next) != *self.size {
                            *self.size = Some(next);
                            out.size_changed = true;
                        }
                    }
                    if glyph_button(ui, &style, Glyph::Shrink, self.labels.shrink).clicked() {
                        let next = step(*self.size, self.sizes, false);
                        if Some(next) != *self.size {
                            *self.size = Some(next);
                            out.size_changed = true;
                        }
                    }
                }
                if self.clear && glyph_button(ui, &style, Glyph::Clear, self.labels.clear).clicked() {
                    out.clear_clicked = true;
                }
            })
        });
        out
    }
}

/// `11`, `10.5`; never `11.0`.
pub fn format_size(size: f32) -> String {
    let formatted = format!("{size:.1}");
    if formatted.ends_with(".0") { formatted[..formatted.len() - 2].to_string() } else { formatted }
}

/// A typed size: a number (comma or dot), rounded to the nearest half point and clamped to Word's
/// limits. Anything else is `None` and the field keeps its old value.
pub fn parse_size(text: &str) -> Option<f32> {
    let t = text.trim().trim_end_matches("pt").trim().replace(',', ".");
    let v: f32 = t.parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some(((v * 2.0).round() / 2.0).clamp(MIN_SIZE, MAX_SIZE))
}

/// Grow/shrink: the next preset up or down; past the ends of the list, one point at a time
/// (Word's behaviour). A mixed size starts from 11.
pub fn step(size: Option<f32>, sizes: &[f32], up: bool) -> f32 {
    let v = size.unwrap_or(11.0);
    // The nearest preset in the asked-for direction, whatever order the caller keeps the list in:
    // the smallest above the size when growing, the largest below it when shrinking.
    let next = if up { sizes.iter().copied().filter(|s| *s > v).reduce(f32::min) } else { sizes.iter().copied().filter(|s| *s < v).reduce(f32::max) };
    next.unwrap_or(if up { v.floor() + 1.0 } else { v.ceil() - 1.0 }).clamp(MIN_SIZE, MAX_SIZE)
}

const CHEVRON_W: f32 = 18.0;

/// Drops a field's pending text and the record that it was edited.
fn clear_pending(ui: &mut Ui, buf_id: Id, edited_id: Id) {
    ui.data_mut(|d| {
        d.remove::<String>(buf_id);
        d.remove::<bool>(edited_id);
    });
}

/// A committed field value: the text, and the index of the list row it was picked from (none for
/// typed text).
type Committed = (String, Option<usize>);

/// One rounded field with the chevron inside. Returns the committed text and whether it was picked
/// from the list (Enter, a list pick or leaving the field after typing).
#[allow(clippy::too_many_arguments)]
fn field(
    ui: &mut Ui,
    id: Id,
    style: &FontBoxStyle,
    width: f32,
    shown: &str,
    label: &str,
    list: &dyn Fn() -> Vec<String>,
    selected: &dyn Fn(usize, &str) -> bool,
    preview: Option<Preview<'_>>,
) -> Option<Committed> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, style.height), Sense::hover());
    let open_id = id.with("open");
    let buf_id = id.with("buf");
    // Whether the user changed the buffer. A field that merely has focus is not an edit: the value
    // the caller shows may still change under it, and leaving the field must not write back the
    // value it had when focus arrived.
    let edited_id = id.with("edited");
    // What the list is narrowed to. It is kept apart from the field's focus, so a press on a row
    // (which takes focus from the field first) leaves the rows where they were until the release.
    let filter_id = id.with("filter");
    let popup_id = id.with("popup");
    let row_focus_id = id.with("row-focus");
    let row_focus_prev = ui.data(|d| d.get_temp::<bool>(row_focus_id)).unwrap_or(false);
    let mut open = ui.is_enabled() && ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    // A pending edit outlives the focus change: egui moves focus at the start of the next pass, so
    // the frame that sees `lost_focus()` is no longer the one that was editing.
    let mut edited = ui.data(|d| d.get_temp::<bool>(edited_id)).unwrap_or(false);
    let mut buf = if edited { ui.data(|d| d.get_temp::<String>(buf_id)).unwrap_or_else(|| shown.to_string()) } else { shown.to_string() };

    let chevron = Rect::from_min_max(pos2(rect.right() - CHEVRON_W, rect.top()), rect.max);
    let text_rect = Rect::from_min_max(pos2(rect.left() + 6.0, rect.top()), pos2(chevron.left(), rect.bottom()));
    // A fully clipped control outside a scroll area that can reveal it is inert, and a clipped
    // control inside one asks the scroll area to reveal it when keyboard focus arrives.
    let text_reachable = crate::ribbon::control_reachable(ui, text_rect);
    let chevron_reachable = crate::ribbon::control_reachable(ui, chevron);
    if !text_reachable && !ui.is_sizing_pass() {
        // Clipping disabled the text input: abandon what was being typed rather than letting the
        // focus loss commit unconfirmed text on the frame it disappears. The list stays open
        // while its chevron is still reachable.
        clear_pending(ui, buf_id, edited_id);
        edited = false;
        buf = shown.to_string();
        if !chevron_reachable {
            open = false;
        }
    }
    // The fill goes under the text edit; the border is drawn over it below, once its state is known.
    ui.painter().rect_filled(rect, CornerRadius::same(style.radius), style.fill);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text_rect).layout(egui::Layout::left_to_right(Align::Center)));
    if !text_reachable {
        child.disable();
    }
    let edit = child.add(
        TextEdit::singleline(&mut buf)
            .id(id.with("edit"))
            .interactive(ui.is_enabled() && text_reachable)
            .frame(egui::Frame::NONE)
            .margin(vec2(0.0, 0.0))
            .align(egui::Align2::LEFT_CENTER)
            .font(FontId::proportional(style.font))
            .text_color(style.text)
            .desired_width(text_rect.width()),
    );
    let edit = edit.on_hover_text(label);
    if edit.gained_focus() {
        edit.scroll_to_me(None);
    }
    let chev = ui.interact(chevron, id.with("chevron"), if chevron_reachable { Sense::click() } else { Sense::hover() });
    if chev.gained_focus() {
        chev.scroll_to_me(None);
    }
    let hovered = edit.hovered() || chev.hovered();

    let painter = ui.painter();
    let stroke = if edit.has_focus() || chev.has_focus() || open {
        Stroke::new(1.5, style.focus)
    } else if hovered {
        Stroke::new(1.0, style.border_hover)
    } else {
        Stroke::new(1.0, style.border)
    };
    if chev.hovered() {
        painter.rect_filled(chevron.shrink(2.0), CornerRadius::same(style.radius.saturating_sub(1)), style.hover);
    }
    painter.rect_stroke(rect, CornerRadius::same(style.radius), stroke, StrokeKind::Inside);
    let c = chevron.center();
    painter.line(vec![pos2(c.x - 4.0, c.y - 2.0), pos2(c.x, c.y + 2.0), pos2(c.x + 4.0, c.y - 2.0)], Stroke::new(1.2, style.chevron));
    chev.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled() && chevron_reachable, label));

    let mut committed = None;
    let sizing = ui.is_sizing_pass();
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let lost_id = id.with("lost");
    if edit.changed() {
        if edit.has_focus() {
            open = true;
            ui.data_mut(|d| {
                d.insert_temp(buf_id, buf.clone());
                d.insert_temp(edited_id, true);
                d.insert_temp(filter_id, buf.clone());
            });
        } else if !sizing && !edit.lost_focus() {
            // An accessible `SetValue` on an unfocused field edits it without focus or a pending
            // buffer: commit it in this frame instead of dropping it and restoring the old text.
            committed = Some((buf.clone(), None));
            open = false;
            clear_pending(ui, buf_id, edited_id);
        }
    }
    // A click inside last frame's list takes focus from the field (egui does it on the release)
    // before the row sees the click: that is a pick in progress, not leaving the field.
    let popup_rect = if open { ui.ctx().memory(|m| m.area_rect(popup_id)) } else { None };
    let (pointer_event, at) = ui.input(|i| (i.pointer.any_pressed() || i.pointer.any_released(), i.pointer.interact_pos()));
    let press_in_popup = pointer_event && at.zip(popup_rect).is_some_and(|(p, r)| r.contains(p));
    if edit.lost_focus() && !press_in_popup && !sizing {
        if escape {
            ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, Key::Escape);
            });
            open = false;
            // egui clears keyboard focus on Escape; the chevron that opened the list takes it back.
            ui.memory_mut(|m| m.request_focus(chev.id));
        } else if (edited || edit.changed()) && buf != shown {
            // `edit.changed()` covers Enter (or any focus surrender) in the same frame as the edit:
            // the buffer is already the new text, but the saved `edited` flag is a frame behind.
            committed = Some((buf.clone(), None));
            open = false;
        }
        clear_pending(ui, buf_id, edited_id);
        ui.data_mut(|d| d.remove::<bool>(lost_id));
    } else if edit.lost_focus() && press_in_popup && !sizing && (edited || edit.changed()) && buf != shown {
        // A press inside the list may take focus from the field without choosing a row. Keep the
        // pending text so a later outside click can commit it instead of losing the edit.
        ui.data_mut(|d| d.insert_temp(lost_id, true));
    }
    if chev.clicked() {
        let lost = ui.data(|d| d.get_temp::<bool>(lost_id)).unwrap_or(false);
        if open && lost && edited && buf != shown {
            committed = Some((buf.clone(), None));
            clear_pending(ui, buf_id, edited_id);
        }
        open = !open;
        ui.data_mut(|d| {
            d.remove::<String>(filter_id);
            d.remove::<bool>(lost_id);
        });
    }

    let mut row_focused_now = false;
    if open {
        // While typing, the list narrows to what matches; opened from the chevron it shows all.
        let filter = ui.data(|d| d.get_temp::<String>(filter_id)).filter(|f| f != shown).unwrap_or_default().to_lowercase();
        let list = list();
        let area = egui::Area::new(popup_id).order(egui::Order::Foreground).fixed_pos(rect.left_bottom() + vec2(0.0, 2.0)).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(rect.width().max(120.0));
                let frame_margin = egui::Frame::popup(ui.style()).total_margin().sum().y;
                let max_height = (ui.ctx().content_rect().height() - frame_margin - 8.0).clamp(0.0, 320.0);
                egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
                    for (index, value) in list.iter().enumerate().filter(|(_, t)| filter.is_empty() || t.to_lowercase().contains(&filter)) {
                        let font = preview.and_then(|p| p(value)).unwrap_or(FontId::proportional(style.font));
                        let rt = egui::RichText::new(value).font(font);
                        let row = ui.add(egui::Button::selectable(selected(index, value), rt).min_size(vec2(ui.available_width(), 0.0)));
                        if row.gained_focus() {
                            row.scroll_to_me(None);
                        }
                        row_focused_now |= row.has_focus();
                        if row.clicked() {
                            committed = Some((value.clone(), Some(index)));
                        }
                    }
                });
            });
        });
        let clicked_outside = ui.input(|i| i.pointer.any_pressed())
            && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| !area.response.rect.contains(p) && !rect.contains(p));
        let deferred = ui.data(|d| d.get_temp::<bool>(lost_id)).unwrap_or(false);
        // egui clears focus on Escape, so a row that held focus last frame is also an opener.
        let row_focused = row_focused_now || (row_focus_prev && escape && ui.memory(|m| m.focused().is_none()));
        let owns_escape = escape && (edit.has_focus() || chev.has_focus() || edit.lost_focus() || chev.lost_focus() || row_focused);
        if committed.is_some() || clicked_outside || escape {
            if owns_escape {
                ui.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, Key::Escape);
                });
            }
            open = false;
            // A pick replaces the text and Escape cancels it, so neither leaves anything to commit.
            // A click elsewhere closes the list; a pending edit whose focus was taken inside the
            // list is committed now, while a fresh focus-loss commit happens on the release.
            if committed.is_some() || escape {
                clear_pending(ui, buf_id, edited_id);
            } else if deferred && edited && buf != shown {
                committed = Some((buf.clone(), None));
                clear_pending(ui, buf_id, edited_id);
            }
            ui.data_mut(|d| d.remove::<bool>(lost_id));
            if committed.is_some() {
                ui.memory_mut(|m| m.surrender_focus(id.with("edit")));
            } else if owns_escape {
                // Escape cancels this list, not the focus: its opener gets keyboard focus back.
                ui.memory_mut(|m| m.request_focus(chev.id));
            }
        }
    }
    if !open {
        ui.data_mut(|d| d.remove::<String>(filter_id));
    }
    if open {
        ui.data_mut(|d| d.insert_temp(row_focus_id, row_focused_now));
    } else {
        ui.data_mut(|d| d.remove::<bool>(row_focus_id));
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    committed
}

#[derive(Clone, Copy)]
enum Glyph {
    Grow,
    Shrink,
    Clear,
}

/// A 24×24 button with an `A` and a small mark: ▲ grow, ▼ shrink, an eraser for clear.
fn glyph_button(ui: &mut Ui, style: &FontBoxStyle, glyph: Glyph, label: &str) -> Response {
    let (id, rect) = ui.allocate_space(vec2(style.height, style.height));
    let reachable = crate::ribbon::control_reachable(ui, rect);
    let response = ui.interact(rect, id, if reachable { Sense::click() } else { Sense::hover() });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(style.radius), style.hover);
    }
    if response.has_focus() {
        painter.rect_stroke(rect, CornerRadius::same(style.radius), Stroke::new(1.5, style.focus), StrokeKind::Inside);
    }
    let (size, mark) = match glyph {
        Glyph::Grow => (15.0, 1.0),
        Glyph::Shrink => (12.0, -1.0),
        Glyph::Clear => (14.0, 0.0),
    };
    let a = rect.center() + vec2(-3.0, 1.0);
    painter.text(a, Align2::CENTER_CENTER, "A", FontId::proportional(size), style.text);
    let tip = pos2(rect.center().x + 6.0, rect.center().y - 4.0);
    match glyph {
        Glyph::Grow | Glyph::Shrink => {
            let h = 3.0 * mark;
            painter.add(egui::Shape::convex_polygon(
                vec![pos2(tip.x - 3.0, tip.y + h * 0.5), pos2(tip.x + 3.0, tip.y + h * 0.5), pos2(tip.x, tip.y - h * 0.5)],
                style.mark,
                Stroke::NONE,
            ));
        }
        Glyph::Clear => {
            let r = Rect::from_center_size(pos2(rect.center().x + 5.0, rect.center().y + 5.0), vec2(8.0, 5.0));
            painter.rect_filled(r, CornerRadius::same(1), style.mark);
        }
    }
    let (label, enabled) = (label.to_string(), ui.is_enabled() && reachable);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    response.on_hover_text(label)
}

#[cfg(test)]
mod tests;
