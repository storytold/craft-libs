//! `SplitButton`: an action button whose end part opens a menu of variants or presets.

use super::face::{self, Arrangement, FaceLook, FaceSpec};
use crate::contract::{
    Access, Bind, BodyCx, Common, Component, Cx, Entry, Focus as _, Hover, MeasureCx, Name, Outcome, OverlayUi, Overlays as _, PaintUi, PartsCx,
    Pointer as _, Props, Role, ShowContainer as _, Styled as _, WordSetCx as _,
};
use crate::menu::{self, Menu};
use crate::primitives::{Draw, IconSpec, PaintShape, RuleKind};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Corners, FocusLook, IconLook, RuleLook, RuleWidth, Stateful, StyleColor, StyleCx, SurfaceLook, TextLook};
use craft_behavior::{Flow, HitLevel, HitPriority, Insets, Metrics, NavMove, PartKey, Sense, Value};
use craft_i18n::Direction;
use craft_theme::{
    Contrast, Rgba, States, Variant, ensure_contrast, non_text_contrast_min,
    variant::{Emphasis, Tone},
};
use egui::{CornerRadius, Pos2, Rect, Response, Ui, Vec2};
use std::borrow::Cow;

const ARROW: PartKey = PartKey::new("arrow");

/// How the menu half follows the main command's enabled state. Parent and instance disabling always disable both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SplitMenuEnablement {
    /// Both halves follow the main command.
    #[default]
    FollowCommand,
    /// The menu follows its enabled entries, or the caller's explicit availability for a body menu.
    Independent,
}

/// The style of a split button: one surface under both parts, each part's hover and pressed fill over it, and a
/// divider between them.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(variants = [Variant::SECONDARY, Variant::PRIMARY, Variant::GHOST, Variant::DANGER, Variant::look(Emphasis::Outline, Tone::Accent), super::FILLED])]
#[non_exhaustive]
pub struct SplitButtonStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between parts. The arrow part stands in the padding at the end; more of it than the
    /// tokens give goes after the chevron.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The padding by the tokens.
    #[style(closed = "it is what `metrics.padding` starts from, which tells a padding an adjustment enlarged")]
    own_pad: Insets,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The label.
    #[style(text)]
    pub text: TextLook,
    /// The leading icon, whose side is also the chevron's and the arrow part's width. The large icon of a stacked button
    /// takes only its ink from here.
    #[style(icon)]
    pub icon: IconLook,
    /// The sizes of a stacked button and, in a ribbon, the arrow's room.
    #[style(closed = "the button is measured from the same tokens, not from this field; a `TokenAdjust` changes both")]
    face: FaceLook,
    /// The label, icon, chevron and broken outline of a half that is disabled while the other is not, which stands on the
    /// enabled fill: at high contrast, over an opaque fill, the disabled ink moved to read there. `None` for the variant's own
    /// disabled ink and an outline in `half_outline`.
    pub half_ink: Option<StyleColor>,
    /// The broken outline high contrast draws around that half where `half_ink` is `None`: the ink of the accent fill or
    /// picture that shows through a clear fill, else `text.disabled`.
    pub half_outline: StyleColor,
    /// What each part adds over the surface, in the surface's corners: clear at rest, the variant's hover and pressed fills.
    pub part_fill: Stateful<StyleColor>,
    /// The chevron: the variant's secondary-glyph ink, muted on a neutral button without fill.
    pub chevron: Stateful<StyleColor>,
    /// The line between the parts, in the variant's edge color, or its text color on a fill without an edge.
    pub divider: Stateful<StyleColor>,
    /// The divider rule's width.
    pub divider_width: RuleWidth,
    /// The divider's gap from the top and bottom edges.
    pub divider_inset: f32,
    /// Whether the parts' hover and pressed fills stay inside the button's edge, so the edge shows around them: at high
    /// contrast, where the button's fill does not stand out from the panel.
    pub fill_inside: bool,
}

impl SplitButtonStyle {
    /// The chevron's side and the width of its room in the arrow part.
    fn arrow_side(&self) -> f32 {
        self.face.arrow.unwrap_or(self.icon.side)
    }

    /// The padding an adjustment adds at the end, which the arrow part keeps after its chevron.
    fn after_chevron(&self) -> f32 {
        (self.metrics.padding.end - self.own_pad.end).max(0.0)
    }

    /// The arrow part of an inline button at `rect`, at its end, the room of the chevron in it, and the main part before it.
    fn arrow_part(&self, rect: Rect, rtl: bool) -> (Rect, Rect, Rect) {
        let after = self.after_chevron();
        let (arrow, main) = Flow::new(rect, rtl).take_end(self.arrow_side() + after);
        let room = if after > 0.0 { Flow::new(arrow, rtl).take_end(after).1.rect() } else { arrow };
        (arrow, room, main.rect())
    }
}

/// What a split button reports: whether its action runs, and the entry picked from the menu this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct SplitOutput<T> {
    /// The button's response, which reports the clicks on the arrow as the main part's.
    pub response: Response,
    /// The action runs in this pass: a click on the main part, or an activation by key or AccessKit. Never a click on
    /// the arrow.
    pub activated: bool,
    /// The entry the user picked.
    pub chosen: Option<T>,
    /// The pointer's stay over the main part: hovered, entered, left and clicked under the pointer.
    pub hover: Hover,
}

impl<T: Value> Outcome for SplitOutput<T> {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What a split button's arrow opens.
#[non_exhaustive]
pub enum SplitMenu<'a, T> {
    /// A menu of rows, one per entry.
    Entries(&'a [Entry<T>]),
    /// A menu whose content the caller draws.
    Body(MenuBody<'a>),
}

/// The caller's drawing of a split button's menu.
pub type MenuBody<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// A button whose end opens a menu. A press on the arrow part opens the menu below the button; a press on the main
/// part runs the action and never opens it. The button is one Tab stop: Space and Enter run the action, Alt+Down and
/// Down open the menu with its first row active, Escape closes it with focus back on the button.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay, probe(SplitButton<'static, u8>))]
pub struct SplitButton<'a, T: Value + 'static> {
    #[common]
    common: Common,
    menu: SplitMenu<'a, T>,
    /// Whether the menu follows the main command or its own availability.
    #[prop]
    menu_enablement: SplitMenuEnablement,
    /// Whether a body menu has available actions under `SplitMenuEnablement::Independent`. Entry menus read their
    /// entries instead. A body menu defaults to unavailable until its caller supplies this state.
    #[prop]
    body_menu_available: bool,
    /// The arrow's accessible name and tooltip ("Tracing Presets"); without one, `ButtonWords::split_options` names it
    /// after the label ("Paste options").
    #[prop(into)]
    arrow_label: Option<Label>,
    /// A leading icon on the main part.
    #[prop(into)]
    icon: Option<IconSpec<'a>>,
    /// The main part shows only its icon; the label stays the name and tooltip.
    #[style_key]
    #[prop(flag)]
    icon_only: bool,
    /// How the icon and label are laid out: beside each other with the arrow part at the end, or the icon over the
    /// label with the arrow part (the label and its chevron) under the icon.
    #[style_key]
    #[prop]
    arrangement: Arrangement,
    chosen: Option<T>,
}

impl<'a, T: Value + 'static> SplitButton<'a, T> {
    /// A split button showing `label` whose arrow opens `entries`.
    pub fn new(label: impl Into<Label>, entries: &'a [Entry<T>]) -> Self {
        SplitButton::with_menu(SplitMenu::Entries(entries)).label(label)
    }

    /// A split button showing `label` whose arrow opens a menu with `body` as its content. A body reports no
    /// `chosen` entry: its rows run their own commands.
    pub fn body(label: impl Into<Label>, body: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        SplitButton::with_menu(SplitMenu::Body(Box::new(body))).label(label)
    }

    /// A split button bound to `command`: its label, enabled state and main part follow the command, which a click
    /// on the main part fires; its arrow opens `menu`.
    pub fn command(command: impl Into<CommandRef>, menu: SplitMenu<'a, T>) -> Self {
        <SplitButton<'a, T> as Props>::command(SplitButton::with_menu(menu).label(Label::Empty), command)
    }

    fn with_menu(menu: SplitMenu<'a, T>) -> Self {
        SplitButton {
            common: Common::new(),
            menu,
            menu_enablement: SplitMenuEnablement::FollowCommand,
            body_menu_available: false,
            arrow_label: None,
            icon: None,
            icon_only: false,
            arrangement: Arrangement::default(),
            chosen: None,
        }
    }

    fn menu_available(&self) -> bool {
        match self.menu_enablement {
            SplitMenuEnablement::FollowCommand => true,
            SplitMenuEnablement::Independent => match &self.menu {
                SplitMenu::Entries(entries) => entries.iter().any(Entry::is_enabled),
                SplitMenu::Body(_) => self.body_menu_available,
            },
        }
    }

    /// The face: a stacked face shows the chevron after its label, so the arrow part holds both.
    fn spec<'s>(&'s self, label: &'s str, style: &SplitButtonStyle, chevron: &'s IconSpec<'s>) -> FaceSpec<'s> {
        FaceSpec {
            arrangement: self.arrangement,
            label: if self.icon_only { "" } else { label },
            role: Some(style.text.role),
            lead: self.icon.as_ref(),
            picture: None,
            trail: (self.arrangement == Arrangement::Stacked).then_some(chevron),
            loading: false,
            mnemonic: None,
            align: crate::primitives::HAlign::Center,
            chord: None,
            detail: None,
        }
    }
}

/// The chevron the arrow part shows.
fn chevron(look: &FaceLook) -> IconSpec<'static> {
    if look.arrow.is_some() { IconSpec::glyph(&RIBBON_ARROW) } else { crate::controls::disclosure::DisclosureGlyph::menu_button() }
}

/// The ribbon's menu arrow where it sets one (`RibbonLook::arrow`): the small filled triangle, pointing down.
const RIBBON_ARROW: crate::controls::disclosure::DisclosureGlyph = crate::controls::disclosure::DisclosureGlyph::new(1.0);

impl<T: Value + 'static> Component for SplitButton<'_, T> {
    const ROLE: Role = Role::BUTTON;
    const KEYS: crate::runtime::focus::KeyUse = crate::runtime::focus::KeyUse::of(crate::contract::Input::Pointer).with_moves();
    type Style = SplitButtonStyle;
    type Output = SplitOutput<T>;

    fn shows_label(&self) -> bool {
        !self.icon_only
    }

    fn command_enabled(&self, command: &crate::runtime::commands::ResolvedCommand) -> bool {
        command.enabled || (self.menu_enablement == SplitMenuEnablement::Independent && self.menu_available())
    }

    fn default_variant(env: &crate::runtime::env::Env) -> Option<Variant> {
        super::push_default(env)
    }

    fn style(cx: &StyleCx<'_>, key: SplitButtonStyleKey<T>) -> SplitButtonStyle {
        let cx = &super::placed(cx);
        let parts = face::arranged_look(cx, key.arrangement);
        let metrics = face::metrics_of(cx, &parts, key.arrangement);
        let mut surface = face::surface(cx, &parts);
        let (fill, clear) = (parts.fill.off, cx.color(craft_theme::Rgba::TRANSPARENT));
        surface.fill = Stateful::new(fill.rest).off(States::new(fill.rest, fill.rest, fill.rest, fill.disabled));
        // A variant without an edge shows the line in its text's color on a fill, and none where it is flat. The edge high
        // contrast adds shows on the panel around the button, not on the fill the line crosses.
        let divider = cx.variant_look().edge.unwrap_or_else(|| if fill.rest.egui().a() > 0 { parts.text } else { Stateful::new(clear) });
        let chevron = parts.muted;
        let (text, icon) = face::ink(cx);
        let ground = Rgba::from(fill.rest.egui());
        let half_ink = (cx.contrast() == Contrast::High && ground.a() == u8::MAX)
            .then(|| cx.color(ensure_contrast(cx.tokens.color.text.disabled, ground, non_text_contrast_min(Contrast::High))));
        let through = if cx.surface_ink.on_fill() { cx.ink(cx.surface_ink) } else { cx.color(cx.tokens.color.text.disabled) };
        SplitButtonStyle {
            surface,
            own_pad: metrics.padding,
            half_ink,
            half_outline: through,
            metrics,
            focus: face::focus(cx),
            text,
            icon,
            face: FaceLook::of(cx),
            part_fill: Stateful::new(clear).off(States::new(clear, fill.hover, fill.pressed, clear)),
            chevron,
            divider,
            divider_width: cx.rule(RuleKind::Divider).width,
            divider_inset: cx.tokens.space.gap.inline,
            fill_inside: face::needs_edge(cx, &cx.variant_look()),
        }
    }

    /// Inline: the face and the arrow part, which sits in the end padding. Stacked: the face, whose chevron follows
    /// the label inside the arrow part.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let arrow = face::arrow_room(cx.env.get::<super::ControlPlace>(), cx.env.get::<super::RibbonLook>());
        let chevron = chevron(&FaceLook { arrow, ..cx.style.face.clone() });
        let face = face::measure(cx, &self.spec(cx.resolved.label, cx.style, &chevron), cx.style.icon.side);
        match self.arrangement {
            Arrangement::Stacked => face,
            _ => Vec2::new(face.x + arrow.unwrap_or(cx.style.icon.side), face.y),
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let arrow = match self.arrangement {
            Arrangement::Stacked => {
                let chevron = chevron(&cx.style.face);
                let (look, side) = (&cx.style.face, cx.style.face.arrow.unwrap_or(cx.style.icon.side));
                let y = face::stacked_divide(cx, &self.spec(cx.resolved.label, cx.style, &chevron), look, side, cx.content_rect);
                Rect::from_min_max(egui::pos2(rect.left(), y.clamp(rect.top(), rect.bottom())), rect.max)
            }
            _ => cx.style.arrow_part(rect, cx.flow.is_rtl()).0,
        };
        let part = cx
            .part(ARROW, arrow)
            .sense(Sense::CLICK)
            .priority(HitPriority::new(HitLevel::Handle, 0))
            .pointer_only("Alt+Down and Down open the menu")
            .inactive(!self.menu_available());
        let part = if self.menu_available() { part.toggles("menu") } else { part };
        if let Some(label) = &self.arrow_label {
            part.tooltip(label.clone());
        }
    }

    /// The arrow opens the menu: a click on it never runs the action, nor fires the bound command.
    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        cx.resolved.enabled && cx.resolved.command_enabled() && cx.activation().is_some() && cx.part_activated(ARROW).is_none()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        let menu = cx.popup("menu");
        if !self.menu_available() {
            menu.close(cx);
            return;
        }
        if !menu.is_open(cx) {
            let mut asked = false;
            while let Some((step, _)) = cx.intents().take_move() {
                asked |= matches!(step, NavMove::Down);
            }
            if asked {
                menu.open(cx);
            }
        }
    }

    /// The menu: one `MenuItem` row per entry, a rule for a separator, or the caller's body. Running an entry's row
    /// reports its value and closes the menu; a disabled entry takes neither focus-run nor a pick. A body's rows run
    /// their own commands, which close the layer as any row's run does; the body's `request_close` (a palette's pick)
    /// closes the layer too.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("menu");
        if !self.menu_available() {
            popup.close(cx);
            return;
        }
        let name = cx.label();
        let entries = match &mut self.menu {
            SplitMenu::Entries(entries) => *entries,
            SplitMenu::Body(body) => {
                // The body's `request_close` (a swatch pick) and a row's run close the inline menu; it is open while
                // the popup is, so its close is the popup's. Its own open slot would stay closed and leave the layer
                // open around an empty body. Its focus scope ignores Escape, so the binding takes no Escape from the
                // layer's own rule.
                let closed = ui.show(popup, menu::layer(false), |ui, _| {
                    Menu::inline(name.clone()).open(Bind::given(true)).show(ui, |ui, cx| body(ui, cx)).output.closed
                });
                if closed.flatten().is_some() {
                    popup.close(cx);
                }
                return;
            }
        };
        let ran = ui.show(popup, menu::layer(false), |ui, _| {
            Menu::inline(name.clone()).values().show(ui, |ui, _| menu::entry_rows(ui, entries)).inner.flatten()
        });
        if let Some(value) = ran.flatten().and_then(|at| entries.get(at)).and_then(Entry::value) {
            self.chosen = Some(value.clone());
            popup.close(cx);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let name = match &self.arrow_label {
            Some(label) => cx.env.resolve(label).as_str().to_owned(),
            None => cx.words::<super::ButtonWords>().split_options.fill(&[("label", cx.resolved.label)]),
        };
        let node = access.node(ARROW, Role::BUTTON);
        node.name = Name::Text(name);
        node.enabled = self.menu_available();
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.arrangement == Arrangement::Stacked {
            self.paint_stacked(ui, cx);
            return;
        }
        let rtl = cx.flow.is_rtl();
        let direction = if rtl { Direction::Rtl } else { Direction::Ltr };
        let arrow_side = cx.style.arrow_side();
        let (arrow, room, main) = cx.style.arrow_part(cx.rect, rtl);
        let radius = cx.style.surface.radius;
        let main_fill = cx.part_feedback(None, self.main_state(cx)).resolve(&cx.style.part_fill);
        Self::fill_part(ui, cx, main, Corners::Start.apply(radius, direction), main_fill);
        let menu = Self::menu_state(cx);
        Self::fill_part(ui, cx, arrow, Corners::End.apply(radius, direction), menu.resolve(&cx.style.part_fill));
        let padding = cx.style.metrics.padding;
        let area = Flow::new(main, rtl).inset(Insets::new(padding.start, padding.end - cx.style.after_chevron(), padding.top, padding.bottom));
        let chevron = chevron(&cx.style.face).color(self.chevron_ink(cx, &menu));
        let (text, icon) = self.face_ink(cx);
        face::paint(ui, cx, (&text, &icon), &cx.style.face, &self.spec(cx.resolved.label, cx.style, &chevron), area);
        let draw = ui.draw();
        draw.icon(Rect::from_center_size(room.center(), Vec2::splat(arrow_side)), &chevron);
        let x = if rtl { arrow.right() } else { arrow.left() };
        let inset = cx.style.divider_inset;
        let divider = RuleLook { color: cx.resolve(&cx.style.divider).egui(), width: cx.style.divider_width };
        // The divider keeps what an adjustment adds to the padding above and below.
        let own = cx.style.own_pad;
        let (above, below) = ((padding.top - own.top).max(0.0), (padding.bottom - own.bottom).max(0.0));
        draw.rule_with(&divider, Pos2::new(x, cx.rect.top() + inset + above), Pos2::new(x, cx.rect.bottom() - inset - below));
        let corners = (Corners::Start.apply(radius, direction), Corners::End.apply(radius, direction));
        self.outline_disabled_half(&draw, cx, (main, corners.0), (arrow, corners.1));
    }

    fn finish(self, cx: Cx<'_, Self>) -> SplitOutput<T> {
        SplitOutput { activated: self.activated(&cx), response: cx.response.clone(), chosen: self.chosen, hover: cx.hover() }
    }
}

impl<T: Value + 'static> SplitButton<'_, T> {
    /// Fills the button's part `rect` with `corners` in `color`, inside the button's edge where the style asks for that
    /// (`fill_inside`).
    fn fill_part(ui: &PaintUi<'_>, cx: &Cx<'_, Self>, rect: Rect, corners: CornerRadius, color: StyleColor) {
        let shape =
            if cx.style.fill_inside { face::inside_edge(ui, cx, &cx.style.surface, (rect, corners)) } else { PaintShape::Rect(rect, corners) };
        ui.draw().fill(&shape, color);
    }

    fn main_state(&self, cx: &Cx<'_, Self>) -> crate::style::StateSet {
        let mut state = cx.root_state();
        if !cx.resolved.command_enabled() {
            state.state = crate::style::State::Disabled;
        }
        state
    }

    fn menu_state(cx: &Cx<'_, Self>) -> crate::style::StateSet {
        let part = ARROW.into();
        cx.part_feedback(Some(part), cx.part_state(part))
    }

    fn arrow_state(&self, cx: &Cx<'_, Self>) -> crate::style::StateSet {
        let mut state = cx.root_state();
        if !self.menu_available() {
            state.state = crate::style::State::Disabled;
        }
        state
    }

    /// Outlines the main part while its command is disabled and the arrow part while its menu has nothing to pick, each
    /// a rect with its corners: at high contrast, inside the button's own edge, which stays the enabled one.
    fn outline_disabled_half(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, main: (Rect, CornerRadius), arrow: (Rect, CornerRadius)) {
        if cx.state().is_disabled() {
            return;
        }
        // The arrow part is as narrow as its chevron, so its outline stands closer to its sides.
        let inset = cx.style.divider_inset;
        let sides = if self.arrangement == Arrangement::Stacked { inset } else { inset / 4.0 };
        let ink = cx.style.half_ink.unwrap_or(cx.style.half_outline);
        draw.disabled_outline_in(main.0.shrink(inset), main.1, &self.main_state(cx), ink);
        draw.disabled_outline_in(arrow.0.shrink2(Vec2::new(sides, inset)), arrow.1, &self.arrow_state(cx), ink);
    }

    /// The ink of a disabled half, `own` its look's disabled ink: `SplitButtonStyle::half_ink` while the other half is
    /// enabled, so the button keeps its enabled fill.
    fn half_ink(cx: &Cx<'_, Self>, own: StyleColor) -> StyleColor {
        cx.style.half_ink.filter(|_| !cx.state().is_disabled()).unwrap_or(own)
    }

    fn face_ink<'s>(&self, cx: &'s Cx<'_, Self>) -> (Cow<'s, TextLook>, Cow<'s, IconLook>) {
        let (mut text, mut icon) = (Cow::Borrowed(&cx.style.text), Cow::Borrowed(&cx.style.icon));
        if !cx.resolved.command_enabled() {
            icon.to_mut().color = Stateful::new(Self::half_ink(cx, icon.color.off.disabled));
            if self.arrangement != Arrangement::Stacked {
                text.to_mut().color = Stateful::new(Self::half_ink(cx, text.color.off.disabled));
            }
        }
        if self.arrangement == Arrangement::Stacked && !self.menu_available() {
            text.to_mut().color = Stateful::new(Self::half_ink(cx, text.color.off.disabled));
        }
        (text, icon)
    }

    fn chevron_ink(&self, cx: &Cx<'_, Self>, menu: &crate::style::StateSet) -> StyleColor {
        match self.menu_enablement {
            SplitMenuEnablement::FollowCommand => cx.resolve(&cx.style.chevron),
            SplitMenuEnablement::Independent => {
                let own = menu.resolve(&cx.style.chevron);
                if self.menu_available() { own } else { Self::half_ink(cx, own) }
            }
        }
    }

    /// Paints a stacked split button: the main part (the icon) over the arrow part (the label and its chevron), each
    /// with its own state fill, and the divider across the button where they meet. The arrow part is the one `parts`
    /// declared; a face, which declares none, shows the whole button as the arrow part.
    fn paint_stacked(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.rect;
        let arrow = cx.part_if_declared(ARROW).map_or(rect, |part| part.rect);
        let main = Rect::from_min_max(rect.min, Pos2::new(rect.right(), arrow.top().max(rect.top())));
        let radius = cx.style.surface.radius;
        Self::fill_part(
            ui,
            cx,
            main,
            CornerRadius { sw: 0, se: 0, ..radius },
            cx.part_feedback(None, self.main_state(cx)).resolve(&cx.style.part_fill),
        );
        let menu = Self::menu_state(cx);
        Self::fill_part(ui, cx, arrow, CornerRadius { nw: 0, ne: 0, ..radius }, menu.resolve(&cx.style.part_fill));
        let chevron = chevron(&cx.style.face).color(self.chevron_ink(cx, &menu));
        let (text, icon) = self.face_ink(cx);
        face::paint(ui, cx, (&text, &icon), &cx.style.face, &self.spec(cx.resolved.label, cx.style, &chevron), cx.content_rect);
        if main.height() > 0.0 {
            let inset = cx.style.divider_inset;
            let divider = RuleLook { color: cx.resolve(&cx.style.divider).egui(), width: cx.style.divider_width };
            ui.draw().rule_with(&divider, Pos2::new(rect.left() + inset, arrow.top()), Pos2::new(rect.right() - inset, arrow.top()));
            let (top, bottom) = (CornerRadius { sw: 0, se: 0, ..radius }, CornerRadius { nw: 0, ne: 0, ..radius });
            self.outline_disabled_half(&ui.draw(), cx, (main, top), (arrow, bottom));
        }
    }
}
