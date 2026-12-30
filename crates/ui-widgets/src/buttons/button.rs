//! `Button`: a push button with an optional leading icon or picture, a trailing icon and a busy state.

use super::face::{self, Arrangement, Aside, FaceLook, FaceSpec};
use crate::contract::{
    Access, Common, Component, Cx, Hover, LeastWidth, MeasureCx, Meta as _, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, PopupKind, Props, Role,
    Styled as _, WordSetCx as _,
};
use crate::display::{ChordWrite, DisplayWords, Kbd, Picture, Spinner, spinner};
use crate::list::ThumbAspect;
use crate::primitives::{HAlign, IconSpec, PaintShape, StrokeWidth, Wrap};
use crate::runtime::commands::{CommandRef, ResolvedCommand};
use crate::runtime::env::{InDialogButtonRow, Label};
use crate::style::{ComponentStyle, DataColor, FocusLook, IconLook, Ink, StyleColor, StyleCx, SurfaceLook, TextInk, TextLook, TypeRole, grown};
use craft_behavior::{Flow, GesturePhase, Insets, Metrics, PartKey, PointerButton, PressPhase, Proposal, Sense};
use craft_host::target::Os;
use craft_keymap::{Mods, Trigger};
use craft_theme::{
    Contrast, Rgba, Stateful, States, Variant,
    variant::{Emphasis, Tone},
};
use egui::{Color32, Rect, Response, Vec2};
use std::ops::Deref;
use std::sync::Arc;

/// The part a loading button shows its spinner in.
const SPINNER: PartKey = PartKey::new("spinner");

/// The part a button with a picture shows it in, in the leading icon's place.
const PICTURE: PartKey = PartKey::new("picture");

/// A side menu row's band under the pointer: its ink at about a tenth over the brand surface.
const SIDE_MENU_HOVER_ALPHA: u8 = 26;
/// The band of the page shown and of a press: its ink at about a sixth, a step above the hover's.
const SIDE_MENU_SHOWN_ALPHA: u8 = 46;
/// A disabled page's name and icon at standard contrast: the ink at a little under half.
const SIDE_MENU_DISABLED_ALPHA: u8 = 110;

/// The style of a push button.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(variants = [Variant::SECONDARY, Variant::PRIMARY, Variant::GHOST, Variant::DANGER, Variant::look(Emphasis::Outline, Tone::Accent), Variant::look(Emphasis::Ghost, Tone::Accent), super::FILLED])]
#[non_exhaustive]
pub struct ButtonStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The label.
    #[style(text)]
    pub text: TextLook,
    /// The leading and trailing icons. The large leading icon of a stacked button takes only its ink from here.
    #[style(icon)]
    pub icon: IconLook,
    /// The ink of the chord after the label and of the detail line under it: the variant's muted ink.
    pub muted: Stateful<StyleColor>,
    /// The sizes of a stacked button and, in a ribbon, the trailing arrow's.
    #[style(closed = "the button is measured from the same tokens, not from this field; a `TokenAdjust` changes both")]
    face: FaceLook,
    /// The state overlay a tinted face carries over its fill.
    pub overlay: Stateful<StyleColor>,
    /// Whether a tinted face shows without its tint while disabled.
    #[style(closed = "`text` and `icon` hold the disabled ink that goes with it, for the tint or for the plain fill, and would keep the other")]
    loses_tint: bool,
    /// Whether the tint of a tinted face and its overlay stay inside the face's edge, so the edge shows around them: at high
    /// contrast, where the tint does not stand out from the panel.
    pub tint_inside: bool,
}

impl ButtonStyle {
    /// The style of a push button in `cx`; the split button shares it.
    pub(super) fn of(cx: &StyleCx<'_>) -> ButtonStyle {
        let (text, icon) = face::ink(cx);
        let parts = face::off_parts(cx);
        ButtonStyle {
            surface: face::surface(cx, &parts),
            metrics: face::metrics(cx, &parts),
            focus: face::focus(cx),
            text,
            icon,
            muted: cx.variant_look().muted,
            face: FaceLook::of(cx),
            overlay: cx.state_layer(),
            loses_tint: false,
            tint_inside: false,
        }
    }

    /// The height of a push button in `cx` where an app's adjustment makes it higher than the tokens do, else 0 ([`grown`]): a
    /// component that gives its buttons a height of its own makes room by it.
    pub(crate) fn grown_height(cx: &StyleCx<'_>) -> f32 {
        if !cx.adjusts::<ButtonStyle>() {
            return 0.0;
        }
        let height = |style: &ButtonStyle| {
            let (padding, line) = (style.metrics.padding, cx.tokens.typography.get(style.text.role).line_height);
            (style.icon.side.max(line) + padding.top + padding.bottom).max(style.metrics.min_size.y)
        };
        let own = Button::style(cx, Button::new("").style_key());
        let own_height = height(&own);
        grown(height(&cx.adjusted_style(own)), own_height)
    }

    /// The style of a button whose face is filled with `tint`: the label and icons read on it. At high contrast a
    /// disabled one has the plain button's disabled fill and ink in place of the tint, as other filled buttons do, and a
    /// tint that does not show on the panel lies inside an edge.
    fn tinted(cx: &StyleCx<'_>, tint: Rgba) -> ButtonStyle {
        let mut style = ButtonStyle::of(cx);
        let (parts, inside) = face::tinted_look(cx, Arrangement::Inline, tint);
        style.surface = face::surface(cx, &parts);
        style.tint_inside = inside;
        let ink = cx.ink_on(DataColor::new(cx.color(tint).egui()));
        style.loses_tint = cx.contrast() == Contrast::High;
        let disabled = if style.loses_tint { cx.color(cx.tokens.color.text.disabled) } else { ink };
        let ink = Stateful::new(ink).off(States::new(ink, ink, ink, disabled));
        style.text = TextLook::new(TypeRole::Label, ink.clone());
        style.icon = IconLook::new(super::small_icon(cx, cx.control().icon), ink.clone());
        style.muted = ink;
        style
    }
}

/// What a button reports: its response, and the click count and modifiers of this pass's activation.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ButtonOutput {
    /// The button's response.
    pub response: Response,
    /// The press count of the click that activated the button this pass: 1 for a single click, 2 for a double click,
    /// and so on (`craft_behavior::press::count_clicks`). An activation by key or AccessKit counts 1; 0 when the
    /// button was not activated.
    pub clicks: u32,
    /// The modifiers held at the activation (with the click for a pointer one); none when the button was not
    /// activated.
    pub mods: Mods,
    /// True in every pass from the pointer press on the button to its release or cancel, also after the pointer leaves
    /// the button or the window. A key or AccessKit activation never sets it.
    pub held: bool,
    /// The pointer's stay over the button: hovered, entered, left and clicked under the pointer.
    pub hover: Hover,
    /// True in the pass the button is asked for its context menu: a secondary release over it, the Menu key or
    /// Shift+F10 it did not take, or an assistive technology's request. It activates nothing: `clicks` stays 0.
    pub context: bool,
    /// The primary press on the button as a gesture: `Begin` in the pass it goes down, `Update` while it is held,
    /// `Commit` at its release and `Cancel` when it is cancelled; `None` with no primary press.
    pub gesture: Option<GesturePhase>,
    /// This pass's pointer motion while the button is held: from the press point in the pass the press becomes a drag,
    /// the move of the pass after it; zero otherwise. The motions of a press sum to its travel. Only a button that
    /// holds the pointer senses a drag, so only it reports motion.
    pub drag_delta: Vec2,
    /// The wheel share this pass's input gave a button that holds the pointer while it is held, in points; zero
    /// otherwise. Taking it keeps the region behind from scrolling.
    pub wheel: Vec2,
}

impl ButtonOutput {
    /// The output of a button-like component `cx` that is `activated` this pass.
    pub(super) fn of<C: Component>(cx: &Cx<'_, C>, activated: bool) -> Self {
        let clicks = match (activated, cx.activation(), cx.press().phase) {
            (true, Some(activation), PressPhase::Release { start, click: true, .. }) if !activation.by_key => start.clicks,
            (true, ..) => 1,
            (false, ..) => 0,
        };
        let mods = match (activated, cx.activation()) {
            (true, Some(activation)) => activation.mods,
            _ => Mods::NONE,
        };
        let phase = cx.press().phase;
        let primary = phase.start().is_some_and(|start| start.button == PointerButton::Primary);
        let held = phase.button_down() && primary;
        // A press reports `Down` once, in the pass it opens, so a button's press begins there; its drag start goes on
        // with the press.
        let gesture = match phase {
            _ if !primary => None,
            PressPhase::Down { .. } => Some(GesturePhase::Begin),
            PressPhase::Held { .. } | PressPhase::DragStart { .. } | PressPhase::Drag { .. } => Some(GesturePhase::Update),
            PressPhase::Release { .. } => Some(GesturePhase::Commit),
            PressPhase::Cancel { .. } => Some(GesturePhase::Cancel),
            _ => None,
        };
        // The pass that starts the drag has moved past slop from the press point: it reports that travel, so the motions
        // of a press sum to the whole of it.
        let drag_delta = match phase {
            PressPhase::DragStart { start, pos, .. } if primary => pos - start.origin,
            PressPhase::Drag { delta, .. } if primary => delta,
            _ => Vec2::ZERO,
        };
        ButtonOutput {
            response: cx.response.clone(),
            clicks,
            mods,
            held,
            hover: cx.hover(),
            context: cx.context_requested(),
            gesture,
            drag_delta,
            wheel: Vec2::ZERO,
        }
    }

    /// Whether the button was clicked this pass, by pointer or by key, by the framework's click rule. It stands in
    /// for egui's `Response::clicked`, which also needs a click by egui's input options, which are the app's.
    pub fn clicked(&self) -> bool {
        crate::contract::clicked(&self.response)
    }
}

impl Deref for ButtonOutput {
    type Target = Response;

    fn deref(&self) -> &Response {
        &self.response
    }
}

impl Outcome for ButtonOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Whether a command button shows its command's chord.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ButtonChord {
    /// No chord.
    #[default]
    Hidden,
    /// The command's chord after the label, in the `Kbd` notation; a command with no chord shows none. The chord is
    /// dropped first when room is short.
    Trailing,
}

/// A push button. A label wider than the room is cut with an ellipsis and shown whole in a tooltip. While `loading`
/// a spinner takes the place of the icon or picture (of the label, without either) at the same width, the button
/// ignores activation, keeps focus and reports busy.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Button<'a> {
    #[common]
    common: Common,
    /// A leading icon; it mirrors under right-to-left when it has a direction.
    icon: Option<IconSpec<'a>>,
    /// A rendered picture in the leading icon's place, with the width of its box as a multiple of its height.
    picture: Option<(ThumbAspect, Picture<'a>)>,
    /// The picture that is the whole face, in place of the label and icons (`Button::picture_face`).
    face_picture: Option<Picture<'a>>,
    /// An icon at the reading end: the chevron of a button that opens a menu.
    #[prop(into)]
    trailing_icon: Option<IconSpec<'a>>,
    /// Working: a spinner, no activation, AccessKit busy.
    #[prop]
    loading: bool,
    /// Text the button keeps room for: the face is as wide as the wider of its label and this text, so a button whose
    /// label changes (a zoom percent) keeps one width. The label is placed as usual.
    #[prop(into)]
    room_for: Option<Label>,
    /// The text the face paints in place of the label, which stays the accessible name: the label with its access
    /// letter marked.
    #[prop(into)]
    painted: Option<Label>,
    /// The face is filled with this colour from data instead of the variant's fill, and the label reads on it; hover
    /// and press show as the theme's state overlay.
    #[style_key]
    #[prop]
    tint: Option<Rgba>,
    /// A tinted face can carry a stripe of its source colour in the leading padding. Selection
    /// outlines that face in the accent, leaving the stripe, tint and label in place.
    #[prop]
    stripe: Option<DataColor>,
    /// The least width, from a size role (a dialog's footer buttons); a longer label is wider.
    #[style_key]
    #[prop]
    least_width: Option<LeastWidth>,
    /// Where the icons and the label sit in a button wider than they are: centred unless set (a full-width button
    /// that names an item at the reading start).
    #[prop]
    align: HAlign,
    /// The type role for the face's main text, such as a prominent value that opens a picker. By default
    /// the button's place supplies it. The chord and detail keep their own roles.
    #[style_key]
    #[prop]
    text_role: Option<TypeRole>,
    /// A muted caption under the icon and label of an inline button. It is the accessible description unless
    /// `description` is set.
    #[prop(into)]
    detail: Option<Label>,
    /// Whether the detail wraps in layouts that measure the button at its assigned width. By default the detail
    /// uses its natural width.
    #[prop]
    wrap_detail: bool,
    /// Whether a command button shows its command's chord after the label.
    #[prop]
    chord: ButtonChord,
    /// The kind of popup the button opens: AccessKit reports it, and, while selected, it shows the on look.
    #[prop(into)]
    #[style_key]
    popup: Option<PopupKind>,
    /// Whether the popup the button opens is open, as the host knows it.
    #[prop(into)]
    expanded: Option<bool>,
    /// How the icon and label are laid out: beside each other, or the icon over the label.
    #[style_key]
    #[prop]
    arrangement: Arrangement,
    /// How strongly the label reads while the button is enabled: `Muted` for an item that stays on and usable but
    /// is set aside (a bypassed effect's slot). Disabled still reads as disabled; `Normal` keeps the variant's ink.
    #[style_key]
    #[prop]
    ink: TextInk,
    /// The frame the button draws: the variant's face, or the closed box of a dropdown for a slot that opens the menu
    /// that changes what it holds.
    #[style_key]
    #[prop]
    frame: super::ButtonFrame,
    /// The face pads its label by the tight gap at each side and is at least as wide as it is high: a bar's short
    /// painted label ("F1", "+") packs as its icon buttons do.
    #[style_key]
    #[prop(flag)]
    tight: bool,
    /// The value the button's node reports for assistive technology and scripts: the figure a read-out button shows
    /// (a mixer strip's peak level), as `Field::value` reports a read-out field's.
    #[prop(into)]
    value: Option<String>,
    /// Starts the drag session of a [`drag_source`](Self::drag_source).
    drag_source: Option<DragSource<'a>>,
    /// The button holds the pointer while it is held (a pad that moves something as it is dragged): the pointer is
    /// hidden, a drag past the window edge keeps reporting motion (`ButtonOutput::drag_delta`), the wheel turned during
    /// the press reaches the button (`ButtonOutput::wheel`), and the pointer comes back where the press began.
    #[prop(flag)]
    holds_pointer: bool,
    /// When the button shows the default ring (`line.default_edge`), the mark of the button Enter presses now: while
    /// focused unless its dialog footer sets otherwise.
    #[style_key]
    #[prop]
    default_ring: super::DefaultRing,
}

/// What a drag-source button runs when its drag starts.
type DragSource<'a> = Box<dyn Fn(&mut Cx<'_, Button<'a>>) + 'a>;

impl<'a> Button<'a> {
    /// A button showing `label`, which is also its accessible name.
    pub fn new(label: impl Into<Label>) -> Self {
        Button {
            common: Common::new(),
            icon: None,
            picture: None,
            face_picture: None,
            trailing_icon: None,
            loading: false,
            room_for: None,
            painted: None,
            tint: None,
            stripe: None,
            least_width: None,
            align: HAlign::Center,
            text_role: None,
            detail: None,
            wrap_detail: false,
            chord: ButtonChord::Hidden,
            popup: None,
            expanded: None,
            arrangement: Arrangement::default(),
            ink: TextInk::Normal,
            frame: super::ButtonFrame::Face,
            tight: false,
            value: None,
            drag_source: None,
            holds_pointer: false,
            default_ring: super::DefaultRing::WhileFocused,
        }
        .label(label)
    }

    /// Makes the button a drag source that still clicks: a primary drag past the slop starts one session carrying
    /// `payload`, shown as `preview`, at most once per press, and activates nothing; a click with no travel activates
    /// the button as ever (a mixer channel's name button, which a drag moves and a click picks).
    #[must_use]
    pub fn drag_source<P: Clone + Send + Sync + 'static>(mut self, payload: P, preview: crate::contract::DragPreview) -> Self {
        self.drag_source = Some(Box::new(move |cx| cx.start_drag(payload.clone(), preview.clone())));
        self
    }

    /// A button bound to `command`: its label, enabled state and activation follow the command.
    pub fn command(command: impl Into<CommandRef>) -> Self {
        <Button as Props>::command(Button::new(Label::Empty), command)
    }

    /// A leading icon; it mirrors under right-to-left when it has a direction. The last of `icon` and `picture`
    /// called wins.
    pub fn icon(mut self, icon: impl Into<IconSpec<'a>>) -> Self {
        self.icon = Some(icon.into());
        self.picture = None;
        self
    }

    /// The button shows `picture` in the leading icon's place, as high as the icon and `aspect` times as wide, as its
    /// own component in that box (a rendered equation, a stored image). The picture is decoration: press, focus, hit
    /// area, keytip and accessible name stay the button's. The last of `icon` and `picture` called wins.
    pub fn picture(mut self, aspect: ThumbAspect, picture: Picture<'a>) -> Self {
        self.picture = Some((aspect, picture));
        self.icon = None;
        self
    }

    /// The button's face is `picture` alone, at the size the picture takes in the room the button's row gives it (its
    /// `extent`: `PictureSize::Fill` or `Fit` to take the row's room), inside the button's padding: a preview that is
    /// pressed to enlarge it. The label paints nothing and stays the accessible name; the surface keeps the button's
    /// hover, press and selected looks. Replaces `icon` and `picture`.
    pub fn picture_face(mut self, picture: Picture<'a>) -> Self {
        // The button's name names the picture: shown unlabelled, it is no access node and senses nothing.
        self.face_picture = Some(picture.label(Label::Empty));
        self.icon = None;
        self.picture = None;
        self
    }

    /// The face as it shows `label` in `style`, with `chord` after it: the painted text in its place when set.
    fn spec<'s>(&'s self, label: &'s str, style: &'s ButtonStyle, chord: Option<&'s str>) -> FaceSpec<'s> {
        self.face_of(self.painted.as_ref().map_or(label, Label::as_str), style, chord)
    }

    /// The character of the label its access key underlines in this pass: only while Alt is held, never on macOS,
    /// whose Option types characters, and not over a painted text, which marks its own. The first character that
    /// types the letter.
    fn shown_access_key(&self, cx: &Cx<'_, Self>) -> Option<usize> {
        let letter = cx.resolved.access_key().filter(|_| self.painted.is_none())?;
        if !cx.modifiers().alt || cx.env.shell().os.is_mac() {
            return None;
        }
        cx.resolved.label.chars().position(|c| c.to_uppercase().eq(letter.to_uppercase()))
    }

    /// The face showing `label` as it is, with `chord` after it, in the role and inks of `style`.
    fn face_of<'s>(&'s self, label: &'s str, style: &'s ButtonStyle, chord: Option<&'s str>) -> FaceSpec<'s> {
        let detail_wrap = if self.wrap_detail { Wrap::Wrap } else { Wrap::Line };
        FaceSpec {
            arrangement: self.arrangement,
            label,
            role: Some(style.text.role),
            lead: self.icon.as_ref(),
            picture: self.picture.as_ref().map(|(aspect, _)| *aspect),
            trail: self.trailing_icon.as_ref(),
            loading: self.loading,
            mnemonic: None,
            align: self.align,
            chord: chord.map(|text| Aside { text, ink: &style.muted }),
            detail: self.detail.as_ref().map(|detail| (Aside { text: detail.as_str(), ink: &style.muted }, detail_wrap)),
        }
    }

    /// The chord a `Trailing` button shows: the bound `command`'s, written as `Kbd` writes it for the scope's OS and
    /// with its key names (`keys`, asked only then, so a button with no chord reads neither). `None` for a hidden chord
    /// and for a command with none.
    fn chord_text(&self, command: Option<&ResolvedCommand>, keys: impl FnOnce() -> (Os, Arc<DisplayWords>)) -> Option<String> {
        let chord = command.filter(|_| self.chord == ButtonChord::Trailing)?.chord?;
        let (os, words) = keys();
        Some(Kbd::text(&Trigger::from(chord), os, &words, ChordWrite::default()))
    }
}

/// A side menu's names and icons read in the ink of the surface it stands on, a disabled page's dimmed at standard
/// contrast, and its bands
/// are that ink laid thinly over the surface (hover lighter than the page shown), not the panel's state fills;
/// translucent bands keep the rail's surface visible in every state. The row of the page shown (`on`) keeps its band,
/// so the menu marks where the page is. Returns the ink and the band fill, for every control of the place (`Button`,
/// `IconButton`).
pub(super) fn side_menu_ink(cx: &StyleCx<'_>) -> (craft_theme::Stateful<StyleColor>, craft_theme::Stateful<StyleColor>) {
    let ink = match cx.surface_ink {
        Ink::OnDark => cx.tokens.color.text.on_picture,
        Ink::OnAccentFill => cx.tokens.color.text.on_accent_fill,
        Ink::Accent => cx.tokens.color.accent.text,
        _ => cx.tokens.color.text.normal,
    };
    let rest = cx.color(ink);
    // At high contrast the dimmed ink would not read; the row's broken outline shows that the page is disabled.
    let dim = if cx.contrast() == craft_theme::Contrast::High { rest } else { cx.color(ink.with_alpha(SIDE_MENU_DISABLED_ALPHA)) };
    let text = craft_theme::Stateful::new(rest).off(craft_theme::States::new(rest, rest, rest, dim));
    let (clear, hover, shown) =
        (cx.color(Rgba::TRANSPARENT), cx.color(ink.with_alpha(SIDE_MENU_HOVER_ALPHA)), cx.color(ink.with_alpha(SIDE_MENU_SHOWN_ALPHA)));
    let fill = craft_theme::Stateful::new(clear)
        .off(craft_theme::States::new(clear, hover, shown, clear))
        .on(craft_theme::States::new(shown, shown, shown, shown));
    (text, fill)
}

impl Component for Button<'_> {
    const ROLE: Role = Role::BUTTON;
    const OVERLAYS: bool = false;
    type Style = ButtonStyle;
    type Output = ButtonOutput;

    fn default_variant(env: &crate::runtime::env::Env) -> Option<Variant> {
        super::push_default(env)
    }

    fn style(cx: &StyleCx<'_>, key: ButtonStyleKey) -> ButtonStyle {
        let cx = &super::placed(cx);
        let mut style = match key.tint {
            Some(tint) => ButtonStyle::tinted(cx, tint),
            None => ButtonStyle::of(cx),
        };
        // A button that opens a popup shows the on look while selected, as a toggle does: a menu that picks a channel
        // other than its default marks that it is set. A tinted face keeps its tint.
        if key.popup.is_some() && key.tint.is_none() {
            let (off, on) = (face::off_parts(cx), face::on_parts(cx));
            style.surface = face::on_surface(cx, &off, &on);
            style.icon.color = style.icon.color.on(on.text.off);
            style.text.color = style.text.color.on(on.text.off);
        }
        if key.arrangement == Arrangement::Stacked {
            let parts = match key.tint {
                Some(tint) => face::tinted_look(cx, key.arrangement, tint).0,
                None => face::arranged_look(cx, key.arrangement),
            };
            style.surface = face::surface(cx, &parts);
            style.metrics = face::stacked_metrics(cx, &parts);
        }
        if key.tight {
            let gap = cx.tokens.space.gap.tight;
            (style.metrics.padding.start, style.metrics.padding.end) = (gap, gap);
            style.metrics.min_size.x = style.metrics.min_size.x.max(style.metrics.min_size.y);
        }
        if let Some(least) = key.least_width {
            style.metrics.min_size.x = style.metrics.min_size.x.max(least.points(cx.tokens));
        }
        // A dialog's footer button stands a dialog button high, and so does a button in the row beside it.
        let footer_button = matches!(key.least_width, Some(LeastWidth::DialogButton | LeastWidth::DialogSideButton));
        if (footer_button || cx.env::<InDialogButtonRow>().0) && key.arrangement == Arrangement::Inline {
            // A scope's own footer button size ([`DialogButtonSize`]) over the size set's.
            let asked = cx.env::<super::DialogButtonSize>();
            style.metrics.min_size.y = if asked.height() > 0.0 { asked.height() } else { cx.dialog_button_height() };
            if footer_button && asked.width() > 0.0 {
                style.metrics.min_size.x = style.metrics.min_size.x.max(asked.width());
            }
        }
        if cx.env::<super::ControlPlace>() == super::ControlPlace::CallToAction {
            style.metrics.min_size.y = style.metrics.min_size.y.max(cx.tokens.size.page.action);
            style.text.role = TypeRole::BodyStrong;
        }
        if cx.env::<super::ControlPlace>() == super::ControlPlace::PageAction {
            let page = &cx.tokens.size.page;
            let padding = &mut style.metrics.padding;
            style.metrics.min_size.y = style.metrics.min_size.y.max(page.button);
            (padding.start, padding.end) = (padding.start.max(page.button_side), padding.end.max(page.button_side));
        }
        if cx.env::<super::ControlPlace>() == super::ControlPlace::PageCommit && key.arrangement == Arrangement::Inline {
            let (pad, padding) = (&cx.tokens.space.pad, &mut style.metrics.padding);
            style.metrics.min_size.y = style.metrics.min_size.y.max(cx.tokens.size.control.md + pad.control);
            (padding.start, padding.end) = (padding.start.max(pad.roomy), padding.end.max(pad.roomy));
            style.text.role = TypeRole::BodyStrong;
        }
        // A rack's row: the caption text, a caption line and the tight gap high, its glyphs no taller than its text.
        if cx.env::<super::ControlPlace>() == super::ControlPlace::Rack && key.arrangement == Arrangement::Inline {
            let line = cx.tokens.typography.get(TypeRole::Caption).line_height;
            style.text.role = TypeRole::Caption;
            style.metrics.min_size.y = line + cx.tokens.space.gap.tight;
            (style.metrics.padding.top, style.metrics.padding.bottom) = (0.0, 0.0);
            style.icon.side = style.icon.side.min(line);
        }
        // A side menu's row: the large body text, padded as a list row of places, not as a control.
        if cx.env::<super::ControlPlace>() == super::ControlPlace::SideMenu && key.arrangement == Arrangement::Inline {
            let pad = &cx.tokens.space.pad;
            style.text.role = TypeRole::BodyLarge;
            style.metrics.padding = Insets::new(pad.roomy, pad.roomy, pad.segment, pad.segment);
            let (text, fill) = side_menu_ink(cx);
            style.text.color = text.clone();
            // A place's icon is the large icon, not a control's standard one, set off from its name by a section gap: a
            // list of places reads by its icons (WordCraft's File rail: 18 pt icons, nearest token 20 pt, 12 pt before 14 pt names).
            style.icon = IconLook::new(style.icon.side.max(cx.tokens.size.icon.lg), text);
            style.metrics.gap = cx.control().gap.max(cx.tokens.space.gap.section);
            style.surface.fill = fill;
        }
        // A dropdown's closed box in place of the neutral push face, read as a select reads: the field's well and the
        // panel ink, the disabled ink off. A button that asks for another variant keeps it, as under `PushButtonLook`.
        // A button carries no value, so the field's invalid and recording edges do not apply.
        let neutral = match cx.env::<super::PushButtonLook>() {
            super::PushButtonLook::Filled => super::FILLED,
            _ => Variant::SECONDARY,
        };
        let dropdown = key.frame == super::ButtonFrame::Dropdown && cx.variant == neutral;
        if dropdown {
            let mut surface = cx.dropdown();
            if let Some(edge) = &mut surface.border {
                edge.when.clear();
            }
            surface.inner = None;
            style.surface = surface;
            let (ink, off) = (cx.ink(Ink::OnPanel), cx.color(cx.tokens.color.text.disabled));
            let look = Stateful::new(ink).off(craft_theme::States::new(ink, ink, ink, off));
            style.text.color = look.clone();
            style.icon.color = look;
        }
        // A set-aside item's label (and its icons, which read with it) in the shared text ink, in every enabled state;
        // disabled keeps the variant's disabled ink.
        // The muted ink is the variant's own (`VariantLook::muted`): muted on a neutral face without fill, the label's
        // colour where muted ink would not read (a solid fill), so a set-aside label always reads; in a dropdown's box
        // it is the field's `text.muted`. Dimmed is the faint text where the muted ink reads.
        if key.ink != TextInk::Normal {
            let muted = if dropdown {
                let muted = cx.color(cx.tokens.color.text.muted);
                craft_theme::States::new(muted, muted, muted, muted)
            } else {
                cx.variant_look().muted.off
            };
            let label = style.text.color.off.rest;
            let reads = muted.rest != label;
            let faint = cx.color(cx.tokens.color.text.faint);
            let disabled = cx.color(cx.tokens.color.text.disabled);
            let ink = |muted: StyleColor| match key.ink {
                TextInk::Dimmed if reads => faint,
                TextInk::Disabled if reads => disabled,
                _ => muted,
            };
            let set_aside = |look: &Stateful<StyleColor>| {
                let mut look = look.clone();
                (look.off.rest, look.off.hover, look.off.pressed) = (ink(muted.rest), ink(muted.hover), ink(muted.pressed));
                look.when.clear();
                look
            };
            style.text.color = set_aside(&style.text.color);
            style.icon.color = set_aside(&style.icon.color);
        }
        style.text.role = key.text_role.unwrap_or(style.text.role);
        style.surface = face::default_ring(cx, style.surface, key.default_ring, key.frame);
        style
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if let Some(picture) = self.face_picture.as_mut() {
            return cx.child("picture", picture, cx.proposal);
        }
        let chord = self.chord_text(cx.command(), || (cx.env.os(), cx.words::<DisplayWords>()));
        let spec = self.spec(cx.resolved.label, cx.style, chord.as_deref());
        let icon_side = cx.style.icon.side;
        let shown = face::measure(cx, &spec, icon_side);
        let mut size = match &self.room_for {
            Some(room) => shown.max(face::measure(cx, &self.face_of(room.as_str(), cx.style, chord.as_deref()), icon_side)),
            None => shown,
        };
        if cx.proposal == Proposal::Min
            && self.arrangement == Arrangement::Inline
            && let Some(detail) = spec.detail_run().filter(|run| run.wrap == Wrap::Wrap)
        {
            // The title reservation and style floor can widen the face before its caption wraps.
            let metrics = cx.style.metrics;
            let floor = metrics.least_width.unwrap_or(metrics.min_size.x) - metrics.padding.start - metrics.padding.end;
            let width = cx.room.filter(|room| room.is_finite()).unwrap_or_else(|| cx.least_band(size.x.max(floor)));
            size.y += cx.layout_at(&detail, width).size().y - cx.least(&detail).size().y;
        }
        size
    }

    /// A button that holds the pointer also senses the drag, whose motion it reports, and the wheel while held; a drag
    /// source senses the drag that starts its session.
    fn sense(&self) -> Sense {
        if self.loading {
            Sense::FOCUS
        } else if self.holds_pointer {
            Sense::CLICK | Sense::DRAG | Sense::FOCUS | Sense::WHEEL_HELD
        } else if self.drag_source.is_some() {
            Sense::CLICK | Sense::DRAG | Sense::FOCUS
        } else {
            Sense::CLICK | Sense::FOCUS
        }
    }

    /// A loading button declares the slot of its spinner, which paints as the face of that part; any other button with
    /// a picture declares the picture's box, where `paint` shows it: the content box for a picture face.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (area, rtl) = (cx.content_rect, cx.flow.is_rtl());
        if self.loading {
            // A busy face shows no chord.
            let spinner = face::spinner_rect(cx, &self.spec(cx.resolved.label, cx.style, None), &cx.style.face, cx.style.icon.side, area, rtl);
            if let Some(rect) = spinner {
                cx.part(SPINNER, rect);
            }
        } else if self.face_picture.is_some() {
            cx.part(PICTURE, area);
        } else if self.picture.is_some() {
            let chord = self.chord_text(cx.command(), || (cx.env.os(), cx.words::<DisplayWords>()));
            let lead = face::lead_rect(cx, &self.spec(cx.resolved.label, cx.style, chord.as_deref()), &cx.style.face, cx.style.icon.side, area, rtl);
            if let Some(rect) = lead {
                cx.part(PICTURE, rect);
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        if !self.loading
            && matches!(cx.press().phase, PressPhase::DragStart { start, .. } if start.button == PointerButton::Primary)
            && let Some(start) = &self.drag_source
        {
            start(cx);
        }
        let phase = cx.press().phase;
        if self.holds_pointer && phase.button_down() && phase.start().is_some_and(|start| start.button == PointerButton::Primary) {
            crate::runtime::pointer_hold::hold_pointer(&cx.ctx);
        }
    }

    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        !self.loading && cx.activation().is_some()
    }

    fn flags(&self) -> crate::style::Flags {
        if self.loading { crate::style::Flags::BUSY } else { crate::style::Flags::empty() }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let detail = self.detail.as_ref().map(Label::as_str).filter(|detail| !detail.is_empty());
        if let Some(detail) = detail
            && cx.resolved.description.is_none()
        {
            access.description(detail);
        }
        if let Some(kind) = self.popup {
            access.has_popup(kind);
        }
        if let Some(open) = self.expanded {
            access.expanded(open);
        }
        if let Some(text) = &self.value {
            access.value(text.clone());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if let Some(tint) = self.tint {
            let shape = PaintShape::Rect(cx.rect, cx.style.surface.radius);
            if !(cx.style.loses_tint && cx.state().is_disabled()) {
                let surface = &cx.style.surface;
                let face = if cx.style.tint_inside { face::inside_edge(ui, cx, surface, (cx.rect, surface.radius)) } else { shape.clone() };
                ui.draw().data_fill(&face, DataColor::new(Color32::from(craft_theme::Srgba::from(tint))));
                ui.draw().fill(&face, cx.resolve(&cx.style.overlay));
            }
            if let Some(stripe) = self.stripe {
                let draw = ui.draw();
                let edge = draw.width(StrokeWidth::Thin);
                // Work entirely inside the existing padding, including on a tight face.
                let pad = cx.style.metrics.padding.start.min(cx.rect.width() / 2.0);
                let band = Flow::new(cx.rect, cx.flow.is_rtl()).span(0.0, pad);
                let width = draw.width(StrokeWidth::Heavy).min(pad - 2.0 * edge);
                let height = cx.style.icon.side.min(band.height() - 2.0 * edge);
                if width > 0.0 && height > 0.0 {
                    let bar = Rect::from_center_size(band.center(), Vec2::new(width, height));
                    draw.data_fill(&PaintShape::Rect(bar, cx.style.surface.radius), stripe);
                }
                if cx.resolved.selected == Some(true) {
                    draw.stroke(&shape, StrokeWidth::Thin, draw.role(|c| c.accent.indicator));
                }
            }
        }
        if let Some(picture) = self.face_picture.take() {
            if let Some(part) = cx.part_if_declared(PICTURE) {
                let _ = ui.child("picture", part.rect, picture);
            }
            return;
        }
        let chord = self.chord_text(cx.command.as_deref(), || (cx.env.os(), cx.words::<DisplayWords>()));
        let mut spec = self.spec(cx.resolved.label, cx.style, chord.as_deref());
        spec.mnemonic = self.shown_access_key(cx);
        let busy = face::paint(ui, cx, (&cx.style.text, &cx.style.icon), &cx.style.face, &spec, cx.content_rect);
        if cx.part_if_declared(SPINNER).is_some() {
            ui.face(SPINNER, Spinner::new().size(cx.resolved.size));
        } else if let Some(rect) = busy {
            // A button that is the face of another component's part declares no parts of its own.
            spinner::draw(ui, cx, rect, cx.style.face.busy_inset, cx.resolve(&cx.style.icon.color));
        }
        if let (Some(part), Some((_, picture))) = (cx.part_if_declared(PICTURE), self.picture.take()) {
            // The button's name names the picture: shown unlabelled, it is no access node and senses nothing.
            let _ = ui.child("picture", part.rect, picture.label(Label::Empty));
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> ButtonOutput {
        let mut output = ButtonOutput::of(&cx, self.activated(&cx));
        if self.holds_pointer
            && output.held
            && let Some(wheel) = cx.take_wheel()
        {
            output.wheel = wheel.scroll;
        }
        output
    }
}
