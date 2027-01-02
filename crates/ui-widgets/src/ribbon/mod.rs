//! The ribbon body of the Office-style Craft apps: one frame for the commands of the current tab,
//! split into groups with an optional caption and dialog launcher under each.
//!
//! The application owns the tabs, the commands, their icons and what each does. This module only
//! fixes the frame, the group geometry, captions, separators and toggle buttons, so every app's
//! ribbon has the same rhythm. [`fit`] holds the bands and the fitting rules: a tab whose groups no
//! longer fit folds them to one row instead of drawing past the card's edge.
//!
//! design: allow[api/non-exhaustive, contract/access, contract/allocate, contract/containers, contract/entry, contract/layers, contract/memory, contract/platform, contract/pointer, literal-size/corner-radius, literal-size/font-id, literal-size/stroke, literal-size/vec2, style-mutation, style/states-field, test/cfg-test, tooltip/stock](Ribbon and RibbonGroup is ported Office-style chrome that predates the contract framework; it draws its own egui parts, state, sizes and colours until it is migrated)

use egui::{Align, Align2, Color32, CornerRadius, FontId, InnerResponse, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// The card's three bands, the group geometry and the rules that fold a tab's groups.
pub mod fit;

use fit::{Bands, Level};

/// How the ribbon body sits in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RibbonFrame {
    /// A rounded card inset from the window edges by `margin` on the left, right and bottom
    /// (Microsoft 365 on Windows, ONLYOFFICE).
    Card {
        /// Inset from the window's left, right and bottom edges.
        margin: f32,
    },
    /// Edge to edge with a hairline under it (Microsoft 365 on macOS).
    Flush,
}

impl RibbonFrame {
    /// What Microsoft 365 does on each system: flat on macOS, a card with a 6 pt margin elsewhere
    /// (Windows, Linux, the web).
    pub fn platform_default() -> Self {
        if cfg!(target_os = "macos") { Self::Flush } else { Self::Card { margin: 6.0 } }
    }
}

/// Colours and metrics; [`RibbonStyle::from_visuals`] derives them from egui's visuals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RibbonStyle {
    /// Behind a card (the window chrome).
    pub window: Color32,
    /// The card's own background.
    pub body: Color32,
    /// The card's border.
    pub border: Color32,
    /// The group captions' colour.
    pub caption: Color32,
    /// The hairline between groups.
    pub separator: Color32,
    /// A control's fill while hovered.
    pub hover: Color32,
    /// A selected control's fill.
    pub selected: Color32,
    /// A selected control's outline.
    pub selected_stroke: Color32,
    /// The icons and labels inside the groups.
    pub icon: Color32,
    /// The card's corner radius.
    pub radius: u8,
    /// Height of a group's command area (two rows of small buttons or one large button).
    pub content_height: f32,
    /// Height of the group-label band under the commands; Office keeps 18 pt.
    pub label_band: f32,
    /// The size a group caption is drawn at.
    pub caption_font: f32,
}

impl RibbonStyle {
    /// A style derived from egui's visuals.
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        Self {
            window: v.panel_fill,
            body: v.extreme_bg_color,
            border: v.widgets.noninteractive.bg_stroke.color,
            caption: v.weak_text_color(),
            separator: v.widgets.noninteractive.bg_stroke.color,
            hover: v.widgets.hovered.weak_bg_fill,
            selected: v.selection.bg_fill.gamma_multiply(0.18),
            selected_stroke: v.selection.bg_fill,
            icon: v.text_color(),
            radius: 8,
            content_height: 56.0,
            label_band: fit::LABEL_BAND,
            caption_font: 11.0,
        }
    }
}

/// Space inside the body around the groups.
const PAD_X: f32 = 6.0;
const PAD_Y: f32 = 4.0;
const GROUP_PAD: f32 = 6.0;
/// Room the dialog launcher takes at the right of a caption.
const LAUNCHER_W: f32 = 18.0;
/// Space inside a folded group's one-row button, and the narrowest such button.
const COMPACT_PAD: f32 = 20.0;
const COMPACT_MIN: f32 = 52.0;
/// Room between a folded group's name and its chevron.
const CHEVRON: f32 = 10.0;

/// The ribbon body; see the module documentation.
pub struct Ribbon<'a> {
    style: &'a RibbonStyle,
    frame: RibbonFrame,
    captions: bool,
    /// The width each group measured on an earlier frame, in drawing order.
    groups: Option<&'a [fit::Group]>,
    preferred: Option<&'a [fit::Level]>,
    collapse: fit::Collapse,
}

impl<'a> Ribbon<'a> {
    /// A ribbon in the platform's default frame, with group captions as [`captions_default`] says.
    pub fn new(style: &'a RibbonStyle) -> Self {
        Self {
            style,
            frame: RibbonFrame::platform_default(),
            captions: captions_default(),
            groups: None,
            preferred: None,
            collapse: fit::Collapse::FirstMisfit,
        }
    }

    /// How the body sits in the window; [`RibbonFrame::platform_default`] unless set.
    pub fn frame(mut self, frame: RibbonFrame) -> Self {
        self.frame = frame;
        self
    }

    /// Group captions under the commands (Office's "Show group labels"); see [`captions_default`].
    pub fn captions(mut self, on: bool) -> Self {
        self.captions = on;
        self
    }

    /// The width each group measured on an earlier frame, in drawing order, so the row folds the
    /// groups that no longer fit instead of drawing them past the card's edge. Each
    /// [`GroupResponse`] reports the width it measured, for the next frame's plan. Omit it to draw
    /// every group as designed.
    pub fn groups(mut self, groups: &'a [fit::Group]) -> Self {
        self.groups = Some(groups);
        self
    }

    /// The form the caller prefers for each group at this width, by position in [`Ribbon::groups`]:
    /// a group whose preferred form fits keeps it (for example a measured stacked form), and the
    /// row folds from the preferred forms when they are too wide, following [`Ribbon::collapse`]
    /// (first-misfit or from-the-end). A level the group was not measured at falls back to its
    /// widest measured form.
    pub fn preferred(mut self, preferred: &'a [fit::Level]) -> Self {
        self.preferred = Some(preferred);
        self
    }

    /// Which groups fold first when the row is too narrow; [`fit::Collapse::FirstMisfit`] by
    /// default. See [`fit::plan`].
    pub fn collapse(mut self, order: fit::Collapse) -> Self {
        self.collapse = order;
        self
    }

    /// The card's bands: the command band over the group-label band, with no tab strip, which the
    /// application draws above it. With captions off the card has no label band.
    pub fn bands(&self) -> Bands {
        Bands { tabs: 0.0, commands: self.style.content_height, labels: if self.captions { self.style.label_band } else { 0.0 } }
    }

    /// The height the body takes, frame included.
    pub fn height(&self) -> f32 {
        let body = self.bands().card() + PAD_Y * 2.0;
        match self.frame {
            RibbonFrame::Card { margin } => body + margin,
            RibbonFrame::Flush => body + 1.0,
        }
    }

    /// Draws the frame across the available width and lays `add`'s groups out left to right.
    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let width = ui.available_width();
        let (outer, response) = ui.allocate_exact_size(vec2(width, self.height()), Sense::hover());
        let s = self.style;
        let body = match self.frame {
            RibbonFrame::Card { margin } => {
                ui.painter().rect_filled(outer, CornerRadius::ZERO, s.window);
                let r = Rect::from_min_max(pos2(outer.left() + margin, outer.top()), pos2(outer.right() - margin, outer.bottom() - margin));
                ui.painter().rect(r, CornerRadius::same(s.radius), s.body, Stroke::new(1.0, s.border), StrokeKind::Inside);
                r
            }
            RibbonFrame::Flush => {
                ui.painter().rect_filled(outer, CornerRadius::ZERO, s.body);
                ui.painter().hline(outer.x_range(), outer.bottom() - 0.5, Stroke::new(1.0, s.border));
                Rect::from_min_max(outer.min, pos2(outer.right(), outer.bottom() - 1.0))
            }
        };
        let inner_rect = body.shrink2(vec2(PAD_X, PAD_Y));
        let captions = self.captions;
        // The row folds the groups that no longer fit. Groups are planned in drawing order, so a
        // group reads its level by its position on the row.
        let plan = self.groups.map(|groups| match self.preferred {
            Some(preferred) => fit::plan_preferred(groups, inner_rect.width(), 0.0, preferred, self.collapse),
            None => fit::plan(groups, inner_rect.width(), 0.0, self.collapse),
        });
        let levels = plan.as_ref().map(|plan| plan.levels.clone()).unwrap_or_default();
        // Even every group folded can be wider than the body; the row then scrolls, so the groups
        // past the edge stay reachable instead of being hidden by the body's clip.
        let overflow = plan.as_ref().is_some_and(|plan| plan.overflow);
        // The groups take their ids from this one and their position on the row, so a group that
        // folds does not hand its id to the group after it.
        let ribbon_id = response.id.with("craft_ribbon");
        let inner = ui
            .scope_builder(egui::UiBuilder::new().max_rect(inner_rect).layout(Layout::left_to_right(Align::Min)), |ui| {
                // Within the parent's clip, never past it: a ribbon partly inside a clipped panel
                // paints and takes input only where both allow.
                ui.shrink_clip_rect(body);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let row = |ui: &mut Ui| {
                    // Only the horizontal axis scrolls this row; controls clipped vertically are
                    // fixed and stay inert.
                    ui.data_mut(|d| {
                        d.insert_temp(ui.unique_id().with("scroll-axes"), [true, false]);
                        d.insert_temp(captions_id(), captions);
                        d.insert_temp(levels_id(), levels);
                        d.insert_temp(group_index_id(), 0usize);
                        d.insert_temp(ribbon_id_key(), ribbon_id);
                    });
                    add(ui)
                };
                if overflow {
                    // Floating bars overlay the row instead of consuming its height, so a solid
                    // scroll style cannot clip the caption band under the commands.
                    let scroll = ui.spacing().scroll;
                    ui.spacing_mut().scroll.floating = true;
                    let shown = egui::ScrollArea::horizontal()
                        .id_salt("craft_ribbon_row")
                        // Narrower than egui's 64-point floor, so a narrow body can scroll to the
                        // row's trailing edge instead of stopping short of it.
                        .min_scrolled_width(0.0)
                        .max_height(inner_rect.height())
                        .show(ui, row)
                        .inner;
                    ui.spacing_mut().scroll = scroll;
                    shown
                } else {
                    row(ui)
                }
            })
            .inner;
        InnerResponse::new(inner, response)
    }
}

/// Whether group captions show unless the app says otherwise: what Microsoft 365 does on each
/// system (on for Windows, Linux and the web, off on macOS).
pub fn captions_default() -> bool {
    !cfg!(target_os = "macos")
}

fn captions_id() -> egui::Id {
    egui::Id::unique("craft_ribbon_captions")
}

/// The levels this frame's plan chose, in drawing order.
fn levels_id() -> egui::Id {
    egui::Id::unique("craft_ribbon_levels")
}

/// How many groups of this frame's row have been drawn: the next group's position.
fn group_index_id() -> egui::Id {
    egui::Id::unique("craft_ribbon_group_index")
}

/// The ribbon body's own id. Groups derive theirs from it and their position in the row, so
/// folding earlier groups never moves a later group's id.
fn ribbon_id_key() -> egui::Id {
    egui::Id::unique("craft_ribbon_id")
}

/// What a group reports.
pub struct GroupResponse<R> {
    /// The group's content, when it drew: a folded group draws its content only in its drop-down.
    pub inner: Option<R>,
    /// The dialog launcher (↘ next to the caption) was clicked.
    pub launcher_clicked: bool,
    /// The level this frame's plan gave the group.
    pub level: Level,
    /// The width the group took, for the next frame's plan.
    pub width: f32,
}

/// One group: commands, then the caption, then a separator on its right.
pub struct RibbonGroup<'a> {
    caption: &'a str,
    style: &'a RibbonStyle,
    launcher: Option<&'a str>,
    separator: bool,
}

impl<'a> RibbonGroup<'a> {
    /// A group with this caption, drawn in `style`.
    pub fn new(caption: &'a str, style: &'a RibbonStyle) -> Self {
        Self { caption, style, launcher: None, separator: true }
    }

    /// Adds the dialog launcher with this tooltip (for example "Font Settings").
    pub fn launcher(mut self, tooltip: &'a str) -> Self {
        self.launcher = Some(tooltip);
        self
    }

    /// Omit the separator (the last group).
    pub fn last(mut self) -> Self {
        self.separator = false;
        self
    }

    /// Draws the group at the level this frame's plan gave it, in drawing order.
    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> GroupResponse<R> {
        let index = ui.data_mut(|d| {
            let index = d.get_temp::<usize>(group_index_id()).unwrap_or(0);
            d.insert_temp(group_index_id(), index + 1);
            index
        });
        let level = ui.data(|d| d.get_temp::<Vec<Level>>(levels_id())).and_then(|levels| levels.get(index).copied()).unwrap_or_default();
        let ribbon_id = ui.data(|d| d.get_temp::<egui::Id>(ribbon_id_key())).unwrap_or_else(|| ui.scope_id());
        let group_id = ribbon_id.with(("group", index));
        if level == Level::Compact { self.show_folded(ui, add, group_id) } else { self.show_rows(ui, add, level, group_id) }
    }

    /// The group in its rows, under its caption.
    fn show_rows<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R, level: Level, group_id: egui::Id) -> GroupResponse<R> {
        let s = self.style;
        let captions = ui.data(|d| d.get_temp::<bool>(captions_id())).unwrap_or(true);
        let bands = Bands { tabs: 0.0, commands: s.content_height, labels: if captions { s.label_band } else { 0.0 } };
        let top = ui.cursor().min;
        let content = Rect::from_min_size(pos2(top.x + GROUP_PAD, top.y), vec2((ui.available_width() - GROUP_PAD).max(0.0), s.content_height));
        let mut used = content;
        let inner = ui
            .scope_builder(
                // The group's own id scopes its content, so the controls inside keep their automatic
                // ids when an earlier group folds in or out of the row.
                egui::UiBuilder::new().scope_id(group_id.with("content")).max_rect(content).layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                    let r = add(ui);
                    used = ui.min_rect();
                    r
                },
            )
            .inner;
        let caption_w = if captions {
            ui.fonts_mut(|f| f.layout_no_wrap(self.caption.to_string(), FontId::proportional(s.caption_font), s.caption).size().x)
        } else {
            0.0
        };
        let launcher = if self.launcher.is_some() { LAUNCHER_W } else { 0.0 };
        let width = fit::group_width(used.width(), caption_w, launcher, GROUP_PAD);
        let rect = Rect::from_min_size(top, vec2(width, bands.card()));
        // The rect advances the row; the group's interactions use its stable id, computed above.
        ui.advance_cursor_after_rect(rect);
        let mut launcher_clicked = false;
        if captions {
            launcher_clicked = caption_row(ui, s, bands.label_band(rect), self.caption, self.launcher, group_id.with("launcher"));
        }
        if self.separator {
            let x = rect.right() - 0.5;
            ui.painter().vline(x, (rect.top() + 4.0)..=(rect.bottom() - 4.0), Stroke::new(1.0, s.separator));
        }
        GroupResponse { inner: Some(inner), launcher_clicked, level, width }
    }

    /// The group folded to one row: its name and a chevron in the command band, its name again in
    /// the label band, and the whole group in the drop-down the row opens.
    fn show_folded<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R, group_id: egui::Id) -> GroupResponse<R> {
        let s = self.style;
        let captions = ui.data(|d| d.get_temp::<bool>(captions_id())).unwrap_or(true);
        let bands = Bands { tabs: 0.0, commands: s.content_height, labels: if captions { s.label_band } else { 0.0 } };
        let top = ui.cursor().min;
        let text_w = ui.fonts_mut(|f| f.layout_no_wrap(self.caption.to_string(), FontId::proportional(s.caption_font), s.icon).size().x);
        let width = fit::compact_width(text_w, 0.0, CHEVRON, COMPACT_PAD, COMPACT_MIN).max(text_w + GROUP_PAD * 2.0);
        let rect = Rect::from_min_size(top, vec2(width, bands.card()));
        ui.advance_cursor_after_rect(rect);
        let button = bands.command_band(rect);
        let (sense, reachable) = control_sense(ui, button);
        let resp = ui.interact(button, group_id.with("folded"), sense);
        if resp.hovered() {
            ui.painter().rect_filled(button, CornerRadius::same(4), s.hover);
        }
        focus_ring(ui.painter(), s, &resp, button, 4);
        let name = pos2(button.center().x - CHEVRON * 0.5, button.center().y);
        ui.painter().text(name, Align2::CENTER_CENTER, self.caption, FontId::proportional(s.caption_font), s.icon);
        let c = pos2(name.x + text_w * 0.5 + CHEVRON * 0.5, button.center().y - 1.0);
        let k = Stroke::new(1.0, s.icon);
        ui.painter().line_segment([pos2(c.x - 3.0, c.y - 1.5), pos2(c.x, c.y + 1.5)], k);
        ui.painter().line_segment([pos2(c.x, c.y + 1.5), pos2(c.x + 3.0, c.y - 1.5)], k);
        let (label, enabled) = (self.caption.to_string(), ui.is_enabled() && reachable);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
        let resp = resp.on_hover_text(self.caption);
        let mut launcher_clicked = false;
        let mut inner = None;
        // The drop-down sits above the card and holds the group as designed. Its width is capped at
        // the window, so the group's controls wrap onto further rows, and one wider than the window
        // scrolls: the popup never draws past the screen's edge, nor shrinks a group that fits.
        let margin = egui::Frame::popup(ui.style()).total_margin().sum();
        let max_width = (ui.ctx().content_rect().width() - 16.0 - margin.x).max(0.0);
        let ribbon_enabled = ui.is_enabled();
        let popup = egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::IgnoreClicks).show(|ui| {
            if !ribbon_enabled {
                ui.disable();
            }
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            ui.set_max_width(max_width);
            // Only the scroll area scrolls: the caption band under it is a footer, so its height and
            // the pop-up's own frame come off the height the window leaves, and no minimum may push
            // the pop-up past that.
            let footer = if captions { s.label_band } else { 0.0 };
            let frame = margin.y;
            // The footer is the next item in this vertical layout, so the item spacing between it
            // and the scroll area comes off the height as well.
            let gap = if captions { ui.spacing().item_spacing.y } else { 0.0 };
            let viewport = (ui.ctx().content_rect().height() - frame - footer - gap).max(0.0);
            let content = egui::ScrollArea::both()
                .max_width(max_width)
                // Narrower than egui's 64-point floor, so a narrow window can scroll to the
                // content's trailing edge instead of stopping short of it.
                .min_scrolled_width(0.0)
                .max_height(viewport)
                .show(ui, |ui| {
                    // The folded popup scrolls on both axes, so controls clipped either way stay
                    // reachable and are revealed on focus.
                    ui.data_mut(|d| d.insert_temp(ui.unique_id().with("scroll-axes"), [true, true]));
                    ui.horizontal_wrapped(|ui| {
                        ui.scope_builder(
                            // The same explicit scope as the rows path: a control inside the group
                            // keeps its identity when the group folds in or out of the row.
                            egui::UiBuilder::new().scope_id(group_id.with("content")).layout(*ui.layout()),
                            |ui| {
                                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                                add(ui)
                            },
                        )
                        .inner
                    })
                    .inner
                })
                .inner;
            if captions {
                let (band, _) = ui.allocate_exact_size(vec2(ui.min_rect().width(), s.label_band), Sense::hover());
                launcher_clicked = caption_row(ui, s, band, self.caption, self.launcher, group_id.with("popup_launcher"));
            }
            inner = Some(content);
        });
        if let Some(inner) = popup {
            let popup_id = egui::Popup::default_response_id(&resp);
            // Close on a press outside both the popup and its trigger, but treat clicks on a layer
            // at or above the popup (such as a nested control's own popup) as inside.
            let press_pos = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
            let outside_press = press_pos.is_some_and(|p| {
                !inner.response.rect.contains(p)
                    && !resp.rect.contains(p)
                    && ui.ctx().layer_id_at(p).is_none_or(|layer| layer.order < inner.response.layer_id.order)
            });
            if outside_press {
                egui::Popup::close_id(ui.ctx(), popup_id);
            }
        }
        if captions {
            caption_row(ui, s, bands.label_band(rect), self.caption, None, group_id.with("band"));
        }
        if self.separator {
            let x = rect.right() - 0.5;
            ui.painter().vline(x, (rect.top() + 4.0)..=(rect.bottom() - 4.0), Stroke::new(1.0, s.separator));
        }
        GroupResponse { inner, launcher_clicked, level: Level::Compact, width }
    }
}

/// The keyboard focus ring a ribbon control draws while it has focus, independent of hover.
fn focus_ring(painter: &egui::Painter, style: &RibbonStyle, response: &Response, rect: Rect, radius: u8) {
    if response.has_focus() {
        // egui does not reveal a focused widget by itself: a control focused by Tab while scrolled
        // out of its row asks the enclosing scroll area to bring it into view.
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        painter.rect_stroke(rect, CornerRadius::same(radius), Stroke::new(1.5, style.selected_stroke), StrokeKind::Inside);
    }
}

/// Whether a control rect is reachable: at least partly inside the clip, or fully clipped only on
/// an axis an enclosing scroll area can actually scroll.
pub(crate) fn control_reachable(ui: &Ui, rect: Rect) -> bool {
    let clip = ui.clip_rect();
    if !clip.is_positive() {
        return false;
    }
    if clip.intersect(rect).is_positive() {
        return true;
    }
    let clipped = [rect.max.x <= clip.min.x || rect.min.x >= clip.max.x, rect.max.y <= clip.min.y || rect.min.y >= clip.max.y];
    (0..2).all(|axis| !clipped[axis] || axis_scrolls(ui, axis))
}

/// Whether an enclosing scroll area can scroll `axis` (0 horizontal, 1 vertical). The ribbon's
/// own scroll areas tag their axes; an untagged scroll area can only be known to scroll an axis
/// when its clip is narrower than the parent (its viewport is observable), which keeps a fixed
/// axis in a full-width vertical scroll area inert.
fn axis_scrolls(ui: &Ui, axis: usize) -> bool {
    ui.stack().iter().any(|node| {
        if node.kind() != Some(egui::UiKind::ScrollArea) {
            return false;
        }
        if let Some(axes) = ui.data(|d| d.get_temp::<[bool; 2]>(node.unique_id.with("scroll-axes"))) {
            return axes[axis];
        }
        // A caller-owned `ScrollArea` registers a scrollbar widget (`area.with(axis)`) only on
        // an enabled axis. Its default id comes from the parent scope and `scroll_area`.
        if let Some(parent) = &node.parent {
            let area = parent.scope_id.with(egui::IdSalt::new("scroll_area"));
            if ui.ctx().read_response(area.with(axis)).is_some() {
                return true;
            }
        }
        let parent_size = node.parent.as_ref().map_or(node.max_rect.size()[axis], |parent| parent.max_rect.size()[axis]);
        ui.clip_rect().size()[axis] + 0.5 < parent_size
    })
}

/// Whether a ribbon control is reachable: in a scrolling row a scrolled-out control stays
/// focusable so the scroll area can reveal it; in a fixed row (or on a fixed axis) a fully
/// clipped control is inert.
fn control_sense(ui: &Ui, rect: Rect) -> (Sense, bool) {
    let reachable = control_reachable(ui, rect);
    (if reachable { Sense::click() } else { Sense::hover() }, reachable)
}

fn allocate_control(ui: &mut Ui, size: Vec2) -> (Rect, Response, bool) {
    let (id, rect) = ui.allocate_space(size);
    let (sense, reachable) = control_sense(ui, rect);
    (rect, ui.interact(rect, id, sense), reachable)
}

/// A group's caption centred in its label band, with the dialog launcher in the room reserved at
/// the band's trailing edge. Returns whether the launcher was clicked.
fn caption_row(ui: &mut Ui, s: &RibbonStyle, band: Rect, caption: &str, launcher: Option<&str>, id: egui::Id) -> bool {
    let (text_area, square) = fit::caption_slots(band, if launcher.is_some() { LAUNCHER_W } else { 0.0 });
    // Clipped to its own slot: a caption wider than the room the launcher left would otherwise
    // paint over the launcher square.
    ui.painter().with_clip_rect(text_area).text(text_area.center(), Align2::CENTER_CENTER, caption, FontId::proportional(s.caption_font), s.caption);
    let (Some(tip), Some(lr)) = (launcher, square) else { return false };
    let (sense, reachable) = control_sense(ui, lr);
    let resp = ui.interact(lr, id, sense);
    if resp.hovered() {
        ui.painter().rect_filled(lr, CornerRadius::same(2), s.hover);
    }
    focus_ring(ui.painter(), s, &resp, lr, 2);
    let c = lr.center();
    let k = Stroke::new(1.0, s.caption);
    ui.painter().line_segment([pos2(c.x - 3.5, c.y - 3.5), pos2(c.x + 3.0, c.y + 3.0)], k);
    ui.painter().line(vec![pos2(c.x + 3.0, c.y - 1.0), pos2(c.x + 3.0, c.y + 3.0), pos2(c.x - 1.0, c.y + 3.0)], k);
    ui.painter().rect_stroke(
        Rect::from_center_size(c, vec2(9.0, 9.0)),
        CornerRadius::ZERO,
        Stroke::new(1.0, s.caption.gamma_multiply(0.5)),
        StrokeKind::Inside,
    );
    let enabled = ui.is_enabled() && reachable;
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    resp.on_hover_text(tip).clicked()
}

/// A square toggle (bold, italic, alignment…): hover fill, selected fill and outline. `paint`
/// draws the glyph in the given colour inside the given rect.
pub fn toggle(ui: &mut Ui, style: &RibbonStyle, selected: bool, label: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> Response {
    let (rect, response, reachable) = allocate_control(ui, vec2(24.0, 24.0));
    let painter = ui.painter();
    if selected {
        painter.rect(rect, CornerRadius::same(4), style.selected, Stroke::new(1.0, style.selected_stroke), StrokeKind::Inside);
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(4), style.hover);
    }
    focus_ring(painter, style, &response, rect, 4);
    paint(painter, rect.shrink(4.0), style.icon);
    let (label, enabled) = (label.to_string(), ui.is_enabled() && reachable);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, selected, &label));
    response.on_hover_text(label)
}

/// A large button: a 32 px icon over a one- or two-line label.
pub fn large_button(ui: &mut Ui, style: &RibbonStyle, label: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> Response {
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), FontId::proportional(12.0), style.icon).size().x);
    let (rect, response, reachable) = allocate_control(ui, vec2(text_w.max(40.0) + 8.0, style.content_height));
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), style.hover);
    }
    focus_ring(ui.painter(), style, &response, rect, 4);
    let icon = Rect::from_center_size(pos2(rect.center().x, rect.top() + 20.0), vec2(28.0, 28.0));
    paint(ui.painter(), icon, style.icon);
    ui.painter().text(pos2(rect.center().x, rect.bottom() - 10.0), Align2::CENTER_CENTER, label, FontId::proportional(12.0), style.icon);
    let (label, enabled) = (label.to_string(), ui.is_enabled() && reachable);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    response
}

/// A small button: a 16 px icon and a label on one row.
pub fn small_button(ui: &mut Ui, style: &RibbonStyle, label: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> Response {
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), FontId::proportional(12.0), style.icon).size().x);
    let (rect, response, reachable) = allocate_control(ui, vec2(text_w + 30.0, 24.0));
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), style.hover);
    }
    focus_ring(ui.painter(), style, &response, rect, 4);
    paint(ui.painter(), Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(16.0, 16.0)), style.icon);
    ui.painter().text(pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(12.0), style.icon);
    let (label, enabled) = (label.to_string(), ui.is_enabled() && reachable);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    response
}

#[cfg(test)]
mod tests;
