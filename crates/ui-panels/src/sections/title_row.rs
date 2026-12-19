//! `TitleRow` (16.4): the leaf that fills a container's header region. Its lead and actions are parts that wear
//! the faces of other components, so they have those components' look, content paint and AccessKit role.

use super::words::SectionWords;
use crate::buttons::{IconButton, IconButtonShape};
use crate::choice::{Checkbox, Switch};
use crate::contract::overlay::{Anchor, Trigger};
use crate::contract::{
    Access, Bind, BindMut, BodyCx, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, Outcome, PaintUi, PartsCx, Pointer as _, Props as _,
    Role, ShowContainer as _, Styled as _, WordSetCx as _,
};
use crate::controls::disclosure::{Disclosure, DisclosurePart};
use crate::menu::Menu;
use crate::primitives::{IconSpec, PaintShape, Span, StrokeWidth, TextRun};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::{EnvValue, Label};
use crate::style::{ComponentStyle, FocusLook, IconLook, Ink, StyleColor, StyleCx, TextLook, TypeRole};
use craft_behavior::{CursorIcon, EditEvent, Flow, IconId, Insets, Metrics, Mixed, NavShape, PartKey, Roving, Sense};
use craft_theme::variant::Tone;
use craft_theme::{Contrast, ControlSize, Rgba, Stateful, States, Variant};
use egui::{Id, Rect, Response, Ui, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The size of `HeaderStrength::Capitals` beside the emphasised body text, so a line of capitals weighs no more than it.
const CAPITALS_SCALE: f32 = 11.0 / 12.0;
/// The size of `HeaderStrength::CapitalsRow` beside the emphasised body text.
const CAPITALS_ROW_SCALE: f32 = 12.5 / 13.0;

/// How much weight a header carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HeaderStrength {
    /// A control-height row with label text.
    Normal,
    /// A panel title.
    Strong,
    /// A section heading of a panel: emphasised body text.
    Section,
    /// A large heading: the heading role. A dialog's title.
    Heading,
    /// A quiet heading over a group of controls: label text, faint, as written, with no rule.
    Caption,
    /// A sub-heading inside a section, over a group of its controls: label text in the normal ink, as written, with no
    /// rule.
    Subheading,
    /// A muted line over the sections or controls it names: the caption role in the muted ink, as written, with no
    /// rule. An inspector's kind line over its sections ("Ellipse").
    Quiet,
    /// A window's drag bar: one text row high (`size.row.text`), with label text; its action parts shrink to the row.
    Bar,
    /// A small overline over a group of controls: the caption role, faint, in capitals, with no rule. A document
    /// dialog's group names ("PAGES TO PRINT").
    Overline,
    /// A section heading on a filled band across the section's width: the caption role in capitals, in the normal
    /// ink, a small control high, with no rule. A node inspector's sections ("PARAMETERS").
    Band,
    /// A property sheet's section heading on a band darker than the panel, across the panel's width
    /// ([`BandFill::Deep`](crate::contract::BandFill::Deep)): emphasised body text as written, a panel header high, with
    /// no rule. Its section's arrow is a chevron at the end edge, after the controls, and its title is the button.
    Sheet,
    /// A property sheet's page heading, over bands and rows: emphasised capitals a size smaller than the body, with room
    /// above and below and no rule or band.
    Capitals,
    /// The heading of a settings popup's page: emphasised capitals half a point under the body's size, a row high, with no
    /// rule or band.
    CapitalsRow,
    /// The heading of a group of a panel's controls: body text as written in the normal ink, a row high, with no rule or
    /// band.
    Plain,
}

impl HeaderStrength {
    /// Whether a header of this weight stands with a rule beside it: every weight but the quiet ones over a group
    /// of controls (`Caption`, `Subheading`, `Quiet`, `Overline`) and the band, whose fill marks the boundary.
    pub(crate) const fn ruled(self) -> bool {
        !matches!(
            self,
            HeaderStrength::Caption
                | HeaderStrength::Subheading
                | HeaderStrength::Quiet
                | HeaderStrength::Overline
                | HeaderStrength::Band
                | HeaderStrength::Sheet
                | HeaderStrength::Capitals
                | HeaderStrength::CapitalsRow
                | HeaderStrength::Plain
        )
    }

    /// Whether the heading keeps its own height where an app sets its quiet headings as lines of text
    /// ([`QuietTitleRow::Text`]).
    const fn own_height(self) -> bool {
        matches!(self, HeaderStrength::Band | HeaderStrength::Sheet | HeaderStrength::Capitals | HeaderStrength::CapitalsRow | HeaderStrength::Plain)
    }

    /// Whether the title is drawn in capitals. Its name stays as written.
    const fn capitals(self) -> bool {
        matches!(self, HeaderStrength::Overline | HeaderStrength::Band | HeaderStrength::Capitals | HeaderStrength::CapitalsRow)
    }

    /// The title's size beside its role's.
    const fn title_scale(self) -> f32 {
        match self {
            HeaderStrength::Capitals => CAPITALS_SCALE,
            HeaderStrength::CapitalsRow => CAPITALS_ROW_SCALE,
            _ => 1.0,
        }
    }
}

/// The row a title of a quiet weight (`Caption`, `Subheading`, `Quiet`, `Overline`) stands in. An app sets it once at
/// its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum QuietTitleRow {
    /// A control high, as the rows of controls under it.
    #[default]
    Control,
    /// A text row (`size.row.text`): VectorCraft's, whose sub-headings and kind line are a line of text over their
    /// fields.
    Text,
}

/// The row a `Section`-strength header stands in. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SectionHeaderLook {
    /// A panel header high (`size.panel_header`); the disclosure's own glyph shows the hover.
    #[default]
    Panel,
    /// One wide button a control high: the whole row of a header that opens and shuts its section takes the hover tint
    /// (`state.hover`) while the pointer is over it, as a list row does. A `Strong` section header, a panel section under
    /// a rule, keeps `space.gap.row` of room above and below its panel-high title, so it stands taller than a panel's
    /// title. FilmCraft's.
    Row,
}

/// Where a title row's title stands along the row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TitleAlign {
    /// At the start edge, after the lead and the icon.
    #[default]
    Start,
    /// On the row's centre, as far as the parts at its edges leave room: a centred dialog title.
    Centre,
}

/// How a title row draws its action parts (close, menu, float). Either look stands each action in a square centered
/// on the row, beside the title's capitals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TitleActionLook {
    /// Bare glyphs: a ghost icon button, filled in a circle only under the pointer.
    #[default]
    Plain,
    /// Outlined squares: an icon button whose edge shows at rest.
    Framed,
    /// A row across the top edge of the surface it heads (a dialog's flat title strip, `DialogHeaderLook::Flat`),
    /// `size.bar.dialog_title` high: the title stands the dialog's padding less a tight gap in from the start edge,
    /// and the actions are unframed squares of the row's height flush with the end edge. The close square draws its
    /// x in two `stroke.medium` strokes across a `size.icon.glyph_sm` square and takes the dialog close red under
    /// the pointer, rounded at the surface's corner.
    Corner,
}

/// What a title row's action parts ask the container to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HeaderAction {
    /// Close the container: the container calls `cx.request_close()`.
    Close,
    /// Show the container's menu from its `overlay` hook.
    Menu,
    /// Float the container out of its dock.
    Float,
}

/// An icon command at the end of a header: an icon button bound to a command, so its accessible name, enabled state and
/// activation follow the command. The header's own actions (close, menu, float) come after the commands.
#[derive(Clone, Debug)]
pub struct HeaderCommand {
    icon: IconId,
    command: CommandRef,
    size: Option<ControlSize>,
}

impl HeaderCommand {
    /// The icon `icon` that runs `command`.
    pub fn new(icon: IconId, command: impl Into<CommandRef>) -> Self {
        HeaderCommand { icon, command: command.into(), size: None }
    }

    /// The control size of the button, in place of the row's.
    #[must_use]
    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = Some(size);
        self
    }
}

/// What `TitleRow` reports: the lead's value edits and the action taken.
#[derive(Debug)]
#[non_exhaustive]
pub struct TitleOutput {
    /// The lead's edits and the row's response.
    pub edit: EditResponse<bool>,
    /// The action part taken this pass.
    pub action: Option<HeaderAction>,
    /// The rect of the `HeaderAction::Menu` action part, in the row's layer space, for a container that hangs its
    /// menu under the button. `None` when the row has no menu action.
    pub menu_rect: Option<Rect>,
    /// The room the row kept before its commands and actions ([`TitleRow::end_room`]), in the row's layer space, for a
    /// control the caller shows there. `None` when the row keeps none.
    pub room: Option<Rect>,
}

type MenuRowsFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// The rows of the menu a container hangs from its header row.
#[doc(hidden)]
pub struct MenuRows<'a>(MenuRowsFn<'a>);

impl<'a> MenuRows<'a> {
    #[doc(hidden)]
    pub fn new(rows: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        MenuRows(Box::new(rows))
    }

    /// Hangs the menu `name` from the header row `shown`. It opens from the row's Menu action, under that action's
    /// part, and from the context request (right click, Menu key, Shift+F10). Returns the row's id when the Menu action
    /// was taken this pass: the container toggles the popup of that opener in its `finish`.
    #[doc(hidden)]
    pub fn hang(&mut self, ui: &mut Ui, shown: &TitleOutput, name: impl Into<Label>) -> Option<Id> {
        let mut menu = Menu::new(name).opened_by(&shown.edit.response, Trigger::Manual);
        if let Some(button) = shown.menu_rect {
            menu = menu.anchor(Anchor::Rect(button));
        }
        menu.opened_by(&shown.edit.response, Trigger::Context).show(ui, |ui, menu| (self.0)(ui, menu));
        (shown.action == Some(HeaderAction::Menu)).then_some(shown.edit.response.id)
    }
}

impl Outcome for TitleOutput {
    type Value = bool;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// How a title row's gate looks: the check box lead, or an end switch that only it flips (a title click still folds).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GateLook {
    /// A check box lead. A row has one lead slot: on a row that also has a disclosure, the disclosure holds it and the
    /// gate shows as the end switch.
    #[default]
    Check,
    /// A switch at the end of the row, after the commands and before the actions.
    Switch,
}

/// What the lead slot holds. The disclosure takes it first; a gate takes it only with the `Check` look.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lead {
    None,
    Disclosure,
    Check,
}

const LEAD: PartKey = PartKey::new("lead");
/// The end switch of a gate that is not the lead: its activation alone flips the gate.
const GATE: PartKey = PartKey::new("gate");
const ACTION: PartKey = PartKey::new("action");
const COMMAND: PartKey = PartKey::new("command");
/// The title band: a click on it toggles a disclosure lead, and it carries the tooltip of an elided title.
const TITLE: PartKey = PartKey::new("title");

/// The close square of a flat dialog title under the pointer: a clear red in every theme, lighter than the window
/// caption's close red (PhotoCraft's).
const DIALOG_CLOSE: Rgba = Rgba::rgb(0xe7, 0x3b, 0x3b);
/// The alpha (0..=255) of the close square while pressed, on [`DIALOG_CLOSE`]: 90 %, as the window's close button.
const DIALOG_CLOSE_PRESSED_ALPHA: u8 = 0xe6;
/// The x on the close red, at standard and at high contrast: white reaches the non-text minimum (3:1) on
/// [`DIALOG_CLOSE`]; high contrast's 4.5:1 takes a near black.
const DIALOG_CLOSE_INK: (Rgba, Rgba) = (Rgba::rgb(0xff, 0xff, 0xff), Rgba::rgb(0x13, 0x13, 0x13));

/// The style of a title row.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TitleRowStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The title's type role and colour.
    #[style(text)]
    text: TextLook,
    /// The ink of a settings popup's headings (`CapitalsRow`, `Plain`), which lead their rows: the white or black that
    /// stands out most on the panel, a step over the normal ink. `None` for the other weights.
    strong: Option<Stateful<StyleColor>>,
    /// The glyphs of the title band (a disclosure lead's slot, the icon before the title, the drag handle): one side,
    /// `size.icon.sm`, a small glyph beside the title.
    #[style(icon)]
    icon: IconLook,
    /// The kind at the band's end: caption text in the faint text colour.
    subtitle: TextLook,
    /// The ring around the lead, command or action part that has keyboard focus.
    #[style(focus)]
    focus: FocusLook,
    /// The side of an action part: the control height, which is below a tall header's height.
    action: f32,
    /// The tint of a disclosure row under the pointer (`SectionHeaderLook::Row`); none under `Panel`.
    hover: Option<StyleColor>,
    /// The line the row's content keeps inside its padding: the header's height where the row keeps room round its
    /// title (a strong section header under `SectionHeaderLook::Row`), else none, as the least size holds the height.
    line: f32,
    /// The look of the action squares under [`TitleActionLook::Corner`].
    corner: CornerLook,
}

/// How a corner row ([`TitleActionLook::Corner`]) sets its title in and paints its action squares.
#[derive(Clone, Debug, PartialEq)]
struct CornerLook {
    /// The title's distance from the start edge when the row is given no padding tier (`TitleRow::corner_pad`):
    /// the dialog's padding, so it lines up with the body.
    indent: f32,
    /// The side of an action's icon other than close: `size.icon.md`.
    glyph: f32,
    /// The side of the square the close x's strokes cross from corner to corner: `size.icon.glyph_sm`.
    cross: f32,
    /// The glyph at rest, on the row's surface.
    ink: StyleColor,
    /// The glyph of a disabled row.
    disabled: StyleColor,
    /// The close square's fill under the pointer ([`DIALOG_CLOSE`]).
    fill: StyleColor,
    /// The close red while pressed.
    pressed: StyleColor,
    /// The glyph on the close red ([`DIALOG_CLOSE_INK`]).
    on_fill: StyleColor,
    /// The surface's corner radius.
    radius: f32,
    /// The surface's edge: a square this near the end edge stands in the corner.
    edge: f32,
}

/// An optional icon, a title with an optional note run on after it ("· note", muted body text) and an optional
/// subtitle at the band's end (faint caption text: the target's kind), a lead (a disclosure bound to the container's
/// open state, or a check box bound to its gate), an end switch for a gate of the `Switch` look, and action parts. A
/// row too narrow for all its texts drops the subtitle, then cuts the note, before it elides the title; an elided
/// title shows whole in a tooltip. A click on the title band toggles a disclosure lead, as a click on the lead does;
/// it never flips the end switch.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct TitleRow<'a> {
    #[common]
    common: Common,
    /// The header's weight.
    #[style_key]
    #[prop]
    strength: HeaderStrength,
    /// The tone of the band the row sits on (`HeaderRegion::tint`): the title takes the tone's ink for that fill.
    #[style_key]
    #[prop(into)]
    tone: Option<Tone>,
    /// The heading level AccessKit reports.
    #[prop]
    level: usize,
    /// A note run on after the title, as "· note" in muted body text: a story's name after its component's.
    #[prop(into)]
    note: Option<Label>,
    /// Text at the end of the title band, in faint caption text: the kind of what the title names ("Pixel layer").
    #[prop(into)]
    subtitle: Option<Label>,
    /// An icon before the title, painted in the style's icon colour unless the spec names another.
    #[prop]
    icon: Option<IconSpec<'a>>,
    /// The ink of that icon: the accent for a dialog's lock or warning mark.
    #[style_key]
    #[prop]
    icon_ink: Ink,
    /// Whether the row takes the whole width offered, so its actions sit at the end edge; off, it is as wide as its
    /// parts.
    #[prop]
    fill: bool,
    /// The accessible name of the disclosure lead, for a row whose title is empty (a column bar names its toggle by
    /// the action it does). It defaults to the title.
    #[prop(into)]
    lead_name: Option<Label>,
    /// Names the disclosure lead, the part a click toggles, for automation with `key`, a whole key the host supplies
    /// (a section's own key).
    #[prop(into)]
    lead_key: Option<std::sync::Arc<str>>,
    /// Whether the title band is the grab handle of a reorderable container: it shows the grab cursor and, under
    /// the pointer, a handle mark at its end.
    #[prop]
    handle: bool,
    /// A disclosure lead bound to the container's open state.
    #[prop(must_use, name = "disclosure")]
    open: Option<Bind<'a, bool>>,
    /// The container's gate: a check box lead, or the end switch as `gate_look` says.
    #[prop(must_use)]
    gate: Option<Bind<'a, bool>>,
    /// Whether the gate's value is mixed: the check box lead or the switch shows the mixed face.
    #[prop]
    gate_mixed: bool,
    /// How the gate looks: `Switch` makes it an end switch that alone flips the gate, while a title click still folds;
    /// `Check` (the default) keeps the check box lead.
    #[prop(must_use)]
    gate_look: GateLook,
    /// Where the title stands; a centred title runs no note after it.
    #[prop]
    align: TitleAlign,
    /// Whether the row heads a `Section`, set by the section: under [`SectionHeaderLook::Row`] a strong section header
    /// stands apart from a panel's title by the room it keeps round its title.
    #[style_key]
    section: bool,
    /// Whether the row stands as a title bar, at least a control high whatever its weight, as its action parts are: a
    /// dialog's title.
    #[style_key]
    #[prop]
    bar: bool,
    /// How the action parts are drawn; a corner row is a dialog title strip high (`size.bar.dialog_title`).
    #[style_key]
    #[prop]
    action_look: TitleActionLook,
    /// The padding tier the title stands in from the start edge under [`TitleActionLook::Corner`]: the padding of
    /// the shell the row heads, so the title lines up with its body. Unset, the dialog padding (`space.pad.dialog`).
    #[prop(into)]
    corner_pad: Option<crate::contract::Pad>,
    /// The width of the room the row keeps empty before its commands and actions, a gap from them, for a control the
    /// caller shows there (a dialog's search field): the title elides before the room narrows. Zero keeps none.
    #[prop(quantity = "points, the room's width")]
    end_room: f32,
    actions: Vec<HeaderAction>,
    commands: Vec<HeaderCommand>,
    taken: Option<HeaderAction>,
    menu_rect: Option<Rect>,
    room: Option<Rect>,
    placed: Option<Placed>,
}

/// Where the icon, title, note and subtitle sit in the row, decided with the final width in `parts`.
#[derive(Clone, Copy)]
struct Placed {
    icon: Option<Rect>,
    handle: Option<Rect>,
    title: Rect,
    note: Option<Rect>,
    subtitle: Option<Rect>,
    /// How far the texts stand below the row's center line as `text_on_centre_line` places them: the middle of the
    /// title's capitals, not of its lowercase letters, sits on that line, beside the glyphs centered on it.
    drop: f32,
}

impl<'a> TitleRow<'a> {
    /// The row heads a `Section`.
    pub(crate) fn heads_section(mut self) -> Self {
        self.section = true;
        self
    }

    /// A title row for `title`.
    pub fn new(title: impl Into<Label>) -> Self {
        let common = Common::new();
        TitleRow {
            common,
            strength: HeaderStrength::Normal,
            tone: None,
            level: 2,
            note: None,
            subtitle: None,
            icon: None,
            icon_ink: Ink::OnPanel,
            fill: true,
            lead_name: None,
            lead_key: None,
            handle: false,
            open: None,
            gate: None,
            gate_mixed: false,
            gate_look: GateLook::default(),
            align: TitleAlign::Start,
            section: false,
            bar: false,
            action_look: TitleActionLook::Plain,
            corner_pad: None,
            end_room: 0.0,
            actions: Vec::new(),
            commands: Vec::new(),
            taken: None,
            menu_rect: None,
            room: None,
            placed: None,
        }
        .label(title)
    }

    /// What the lead slot holds.
    fn lead(&self) -> Lead {
        if self.open.is_some() {
            Lead::Disclosure
        } else if self.gate.is_some() && self.gate_look == GateLook::Check {
            Lead::Check
        } else {
            Lead::None
        }
    }

    /// Whether the gate is the end switch: its look asks for one, or the disclosure holds the lead slot.
    fn gate_switch(&self) -> bool {
        self.gate.is_some() && self.lead() != Lead::Check
    }

    /// The action parts at the end of the row, in reading order.
    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = HeaderAction>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// Icon commands before the action parts, in reading order.
    #[must_use]
    pub fn commands(mut self, commands: impl IntoIterator<Item = HeaderCommand>) -> Self {
        self.commands = commands.into_iter().collect();
        self
    }

    /// Whether the action parts are framed squares: `true` is [`TitleActionLook::Framed`], `false`
    /// [`TitleActionLook::Plain`].
    #[must_use]
    #[deprecated(note = "use `action_look`")]
    pub fn framed_actions(self, framed: bool) -> Self {
        self.action_look(if framed { TitleActionLook::Framed } else { TitleActionLook::Plain })
    }

    /// Whether the arrow stands at the section's end edge, which leaves the title as the lead.
    fn arrow_at_end(&self) -> bool {
        self.strength == HeaderStrength::Sheet && self.lead() == Lead::Disclosure
    }

    fn has_lead(&self) -> bool {
        self.lead() != Lead::None
    }

    /// The width of the lead's slot: a disclosure's glyph takes the icon side, a check the row's height.
    fn lead_side(&self, row: f32, icon: f32) -> f32 {
        if self.lead() == Lead::Disclosure { icon } else { row }
    }

    /// The title `text` in `role`, at the size the strength gives it.
    fn title_run<'t>(&self, text: &'t str, role: TypeRole) -> TextRun<'t> {
        let run = TextRun::new(text).role(role);
        if self.strength.title_scale() == 1.0 { run } else { run.size_scale(self.strength.title_scale()) }
    }

    /// The width of the end switch's part, `None` when the gate is not the end switch: the switch face's own measure.
    fn switch_width(&self, cx: &MeasureCx<'_, Self>) -> Option<f32> {
        self.gate_switch().then(|| cx.face(Switch::new(Bind::given(false))).x)
    }

    /// Divides the room left between the lead and the actions: the icon, the title, the note after it and the subtitle
    /// at the end. The subtitle shows when every text fits whole; the note uses the room after the title.
    fn place(&self, row: Rect, mut band: Flow, cx: &PartsCx<'_, Self>) -> Placed {
        // A disclosure's glyph sits a gap before the title, as a title's own icon does; the gap is part of the title band,
        // so a click beside the glyph toggles too.
        if self.lead() == Lead::Disclosure && !self.arrow_at_end() {
            // A plain heading stands a hair closer to its arrow, in line with the rows under it
            let closer = if self.strength == HeaderStrength::Plain { cx.tokens.stroke.thin } else { 0.0 };
            band = band.take_start(cx.gap() - closer).1;
        }
        let side = cx.style.icon.side;
        let mut handle = None;
        if self.handle {
            let (slot, rest) = band.take_end(side);
            let (_, rest) = rest.take_end(cx.gap());
            handle = Some(Rect::from_center_size(slot.center(), Vec2::splat(side)));
            band = rest;
        }
        let mut icon = None;
        if self.icon.is_some() {
            let (slot, rest) = band.take_start(side);
            let (_, rest) = rest.take_start(cx.gap());
            icon = Some(Rect::from_center_size(slot.center(), Vec2::splat(side)));
            band = rest;
        }
        let width = |run: &TextRun<'_>| cx.layout_at(run, f32::INFINITY).galley.size().x;
        let title = width(&self.title_run(cx.resolved.label, cx.style.text.role));
        let note = self.note.as_ref().map_or(0.0, |note| width(&note_run(note.as_str())) + cx.gap());
        let mut subtitle = None;
        if let Some(text) = &self.subtitle {
            let side = width(&subtitle_run(text.as_str(), cx.style.subtitle.role));
            if title + note + cx.gap() + side <= band.rect().width() {
                let (slot, rest) = band.take_end(side);
                subtitle = Some(slot);
                band = rest.take_end(cx.gap()).1;
            }
        }
        if self.align == TitleAlign::Centre {
            // Centred on the whole row, so the actions at one edge do not pull it aside, and kept in the band.
            let room = band.rect();
            let width = title.min(room.width());
            let x = (row.center().x - width / 2.0).clamp(room.left(), room.right() - width);
            let title = Rect::from_min_size(egui::pos2(x, room.top()), Vec2::new(width, room.height()));
            return Placed { icon, handle, title, note: None, subtitle, drop: 0.0 };
        }
        if self.note.is_some() && title + cx.gap() < band.rect().width() {
            let (title, rest) = band.take_start(title);
            let (_, rest) = rest.take_start(cx.gap());
            return Placed { icon, handle, title, note: Some(rest.rect()), subtitle, drop: 0.0 };
        }
        Placed { icon, handle, title: band.rect(), note: None, subtitle, drop: 0.0 }
    }

    /// The title's distance from the start edge in a corner row: its padding tier's, else the dialog padding, less a
    /// tight gap, so the title's capitals line up with the body's edge.
    fn corner_indent(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        let pad = self.corner_pad.map_or(cx.style.corner.indent, |pad| crate::contract::pad_of(cx.tokens, pad));
        (pad - cx.tokens.space.gap.tight).max(0.0)
    }

    /// Paints the action square `at` of a corner row: its glyph on the row's surface and, for the close action under
    /// the pointer or the press, the close red over the whole square, out to the surface's edge and rounded at the
    /// corner it stands in.
    fn paint_corner(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, at: usize, action: HeaderAction, icon: &'static str) {
        let look = &cx.style.corner;
        let part = cx.part(ACTION.at(at as u64));
        let lit = action == HeaderAction::Close && cx.resolved.enabled && (part.hovered || part.pressed());
        if lit {
            let rtl = cx.flow.is_rtl();
            let mut radius = egui::CornerRadius::ZERO;
            // Only the square at the end edge meets the surface's corner.
            let at_end = if rtl { part.rect.min.x <= cx.rect.min.x + look.edge } else { part.rect.max.x >= cx.rect.max.x - look.edge };
            if at_end {
                let round = crate::style::UiTokens::corner(look.radius).ne;
                if rtl {
                    radius.nw = round;
                } else {
                    radius.ne = round;
                }
            }
            let fill = if part.pressed() { look.pressed } else { look.fill };
            ui.draw().fill(&PaintShape::Rect(part.rect, radius), fill);
        }
        let ink = match (lit, cx.resolved.enabled) {
            (true, _) => look.on_fill,
            (false, true) => look.ink,
            (false, false) => look.disabled,
        };
        if action == HeaderAction::Close {
            // Two `stroke.medium` strokes corner to corner across a `size.icon.glyph_sm` square at the part's centre.
            let half = look.cross.min(part.rect.height()) / 2.0;
            let c = part.rect.center();
            for (a, b) in [(Vec2::new(-half, -half), Vec2::new(half, half)), (Vec2::new(-half, half), Vec2::new(half, -half))] {
                ui.draw().stroke(&PaintShape::Path(vec![c + a, c + b]), StrokeWidth::Medium, ink);
            }
            return;
        }
        let mut glyph = IconSpec::svg(IconId::new(icon));
        glyph.color = Some(ink);
        let side = look.glyph.min(part.rect.height());
        ui.draw().icon(Rect::from_center_size(part.rect.center(), Vec2::splat(side)), &glyph);
    }
}

/// The glyph and the accessible name of a header action in the row titled `title`.
fn action_face(action: HeaderAction, words: &SectionWords, title: &str) -> (&'static str, Label) {
    match action {
        HeaderAction::Close => ("close", words.close.clone()),
        HeaderAction::Menu => ("more", Label::from(words.menu_of(title))),
        HeaderAction::Float => ("float", words.float.clone()),
    }
}

impl Component for TitleRow<'_> {
    const ROLE: Role = Role::HEADING;
    type Style = TitleRowStyle;
    type Output = TitleOutput;

    fn style(cx: &StyleCx<'_>, key: TitleRowStyleKey) -> TitleRowStyle {
        let text = &cx.tokens.color.text;
        let text_row = !key.strength.ruled() && !key.strength.own_height() && cx.env::<QuietTitleRow>() == QuietTitleRow::Text;
        let quiet = if text_row { cx.tokens.size.row.text } else { cx.control().height };
        let rows = cx.env::<SectionHeaderLook>() == SectionHeaderLook::Row;
        let row_look = key.strength == HeaderStrength::Section && rows;
        let room = if rows && key.section && key.strength == HeaderStrength::Strong { cx.tokens.space.gap.row } else { 0.0 };
        let popup_row = cx.control().height - cx.tokens.space.gap.tight;
        let (height, role, shade) = match key.strength {
            HeaderStrength::Normal => (cx.control().height, TypeRole::Label, text.normal),
            HeaderStrength::Strong => (cx.tokens.size.panel_header, TypeRole::Title, text.normal),
            HeaderStrength::Section if row_look => (cx.control().height, TypeRole::BodyStrong, text.normal),
            HeaderStrength::Section => (cx.tokens.size.panel_header, TypeRole::BodyStrong, text.normal),
            HeaderStrength::Heading => (cx.tokens.size.panel_header, TypeRole::Heading, text.normal),
            HeaderStrength::Caption => (quiet, TypeRole::Label, text.faint),
            HeaderStrength::Subheading => (quiet, TypeRole::Label, text.normal),
            HeaderStrength::Quiet => (quiet, TypeRole::Caption, text.muted),
            HeaderStrength::Bar => (cx.tokens.size.row.text, TypeRole::Label, text.normal),
            HeaderStrength::Overline => (quiet, TypeRole::Caption, text.faint),
            HeaderStrength::Band => (cx.tokens.size.control.sm, TypeRole::Caption, text.normal),
            // The hairlines lie inside the band
            HeaderStrength::Sheet => (cx.tokens.size.panel_header + 2.0 * cx.tokens.stroke.thin, TypeRole::BodyStrong, text.normal),
            HeaderStrength::Capitals => (cx.tokens.size.panel_header + cx.tokens.space.pad.regular, TypeRole::BodyStrong, text.normal),
            HeaderStrength::CapitalsRow => (popup_row, TypeRole::BodyStrong, text.normal),
            HeaderStrength::Plain => (popup_row, TypeRole::Label, text.normal),
        };
        let height = if key.bar { cx.control().height } else { height };
        let height = if key.action_look == TitleActionLook::Corner { cx.tokens.size.bar.dialog_title } else { height };
        let shade = key.tone.map_or_else(|| cx.color(shade), |tone| cx.tone_on_fill(tone));
        let (ink, disabled) = (cx.ink(key.icon_ink), cx.color(text.disabled));
        let strong = matches!(key.strength, HeaderStrength::CapitalsRow | HeaderStrength::Plain).then(|| {
            let ink = cx.color(craft_theme::extreme_ink([cx.tokens.color.surface.panel]));
            Stateful::new(ink).off(States::new(ink, ink, ink, cx.color(text.disabled)))
        });
        TitleRowStyle {
            strong,
            metrics: Metrics::new()
                .min_size(Vec2::new(0.0, if room > 0.0 { 0.0 } else { height }))
                .padding(Insets::vertical(room))
                .gap(cx.control().gap),
            text: TextLook::new(role, Stateful::new(shade).off(States::new(shade, shade, shade, disabled))),
            icon: IconLook::new(cx.tokens.size.icon.sm, Stateful::new(ink).off(States::new(ink, ink, ink, disabled))),
            subtitle: {
                let faint = cx.color(text.faint);
                TextLook::new(TypeRole::Caption, Stateful::new(faint).off(States::new(faint, faint, faint, disabled)))
            },
            focus: cx.focus_look(),
            action: cx.control().height,
            hover: row_look.then(|| cx.color(cx.tokens.color.state.hover)),
            line: if room > 0.0 { height } else { 0.0 },
            corner: CornerLook {
                indent: cx.tokens.space.pad.dialog,
                glyph: cx.tokens.size.icon.md,
                cross: cx.tokens.size.icon.glyph_sm,
                ink: cx.color(text.normal),
                disabled: cx.color(text.disabled),
                fill: cx.color(DIALOG_CLOSE),
                pressed: cx.color(DIALOG_CLOSE.with_alpha(DIALOG_CLOSE_PRESSED_ALPHA)),
                on_fill: cx.color(if cx.contrast() == Contrast::High { DIALOG_CLOSE_INK.1 } else { DIALOG_CLOSE_INK.0 }),
                radius: cx.tokens.shape.radius.surface,
                edge: cx.tokens.stroke.thin,
            },
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let role = cx.style.text.role;
        let title = cx.layout(&self.title_run(cx.resolved.label, role)).galley.size();
        let width = |run: &TextRun<'_>| cx.layout(run).galley.size().x + cx.gap();
        let note = self.note.as_ref().map_or(0.0, |note| width(&note_run(note.as_str())));
        let subtitle = self.subtitle.as_ref().map_or(0.0, |subtitle| width(&subtitle_run(subtitle.as_str(), cx.style.subtitle.role)));
        let parts = usize::from(self.has_lead()) + self.commands.len() + self.actions.len();
        let glyphs = usize::from(self.icon.is_some()) + usize::from(self.handle);
        let centre = cx.layout(&TextRun::new("H").role(role)).galley.mesh_bounds.center().y;
        let height = title.y.max(2.0 * centre).max(2.0 * (title.y - centre)).max(cx.style.line).max(cx.style.metrics.min_size.y);
        let corner = self.action_look == TitleActionLook::Corner;
        let side = if corner { height } else { cx.style.action.min(height) };
        let text = title.x + note + subtitle;
        let lead = if self.arrow_at_end() {
            -side - cx.gap()
        } else if self.has_lead() {
            self.lead_side(height, cx.style.icon.side) - side
        } else {
            0.0
        };
        let switch = self.switch_width(cx).map_or(0.0, |width| width + cx.gap());
        let indent = if corner { self.corner_indent(cx) } else { 0.0 };
        let room = if self.end_room > 0.0 { self.end_room + cx.gap() } else { 0.0 };
        let natural = text + (side + cx.gap()) * parts as f32 + switch + (cx.style.icon.side + cx.gap()) * glyphs as f32 + lead + indent + room;
        // A row takes the room it is offered, a filling row all of it, and never more: the title elides to what is left.
        let width = cx.room.map_or(natural, |room| if self.fill { room } else { natural.min(room) });
        Vec2::new(width, height)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    /// Lead and actions are focusable parts of one roving group.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let side = rect.height();
        let mut flow = Flow::new(rect, cx.flow.is_rtl());
        let corner = self.action_look == TitleActionLook::Corner;
        if corner {
            flow = flow.take_start(self.corner_indent(cx)).1;
        }
        if self.has_lead() && !self.arrow_at_end() {
            let width = self.lead_side(side, cx.style.icon.side);
            let (lead, rest) = flow.take_start(width);
            // A plain heading's arrow gives up the air before it, so it stands near the row's start
            let near = if self.strength == HeaderStrength::Plain { 2.0 * cx.tokens.space.gap.tight } else { 0.0 };
            let lead = if cx.env.direction().is_rtl() { lead.with_min_x(lead.min.x + near) } else { lead.with_max_x(lead.max.x - near) };
            cx.part(LEAD, lead).sense(Sense::CLICK | Sense::FOCUS).focusable();
            flow = rest;
        }
        // The last part sits at the end edge, so the group reads commands, the gate's switch, then actions in the order
        // given; stops register in that order. With two commands, the switch and one action, the parts are taken from
        // the end as action, switch, command 1, command 0, and read back reversed as command 0, command 1, switch, action.
        let commands = self.commands.len();
        let actions = self.actions.len();
        let switch = self.switch_width(cx);
        let gates = usize::from(switch.is_some());
        let mut rects = Vec::new();
        for taken in 0..commands + gates + actions {
            let action = taken < actions;
            // A corner row's action squares take the row's whole height, flush with the end edge.
            let width = match switch {
                Some(width) if taken == actions => width,
                _ if corner && action => side,
                _ => cx.style.action.min(side),
            };
            let (part, rest) = flow.take_end(width);
            // An action part is a square centered on the row, so its hover fill and edge read as a square on a tall
            // header. The first parts taken from the end edge are the actions; the switch and command parts keep the
            // row's height.
            let part = if action { Rect::from_center_size(part.center(), Vec2::splat(part.width().min(part.height()))) } else { part };
            rects.push(part);
            flow = rest;
        }
        self.menu_rect = None;
        for (at, rect) in rects.into_iter().rev().enumerate() {
            // A command part acts only while its command can fire. A disabled command only hovers, as a disabled root
            // does: Tab and the arrows skip it and a click on it does nothing.
            let enabled =
                self.commands.get(at).is_none_or(|header| cx.resolve_command(header.command.clone()).is_none_or(|resolved| resolved.enabled));
            let key = if at < commands {
                COMMAND.at(at as u64)
            } else if gates == 1 && at == commands {
                GATE.into()
            } else {
                let action = at - commands - gates;
                if self.actions[action] == HeaderAction::Menu {
                    self.menu_rect = Some(rect);
                }
                ACTION.at(action as u64)
            };
            // A corner row paints its action squares itself, with no face to report them: the part names its node.
            let name = (corner && at >= commands + gates)
                .then(|| action_face(self.actions[at - commands - gates], &cx.words::<SectionWords>(), cx.resolved.label).1);
            if enabled {
                let part = cx.part(key, rect).sense(Sense::CLICK | Sense::FOCUS).focusable();
                if let Some(name) = name {
                    part.node(Role::BUTTON, name.as_str());
                }
            } else {
                cx.part(key, rect).sense(Sense::HOVER);
            }
        }
        cx.roving(Roving::new(NavShape::Flat));
        // The caller's room stands before the parts, a gap from them; on a narrow row the title elides first.
        self.room = None;
        if self.end_room > 0.0 {
            let (_, rest) = flow.take_end(cx.gap());
            let (room, rest) = rest.take_end(self.end_room);
            self.room = Some(room);
            flow = rest;
        }
        let band = flow.rect();
        let mut placed = self.place(rect, flow, cx);
        placed.drop = capitals_drop(cx, cx.style.text.role);
        let title = self.title_run(cx.resolved.label, cx.style.text.role).elide();
        let elided = cx.layout_at(&title, placed.title.width()).elided;
        let tooltip = cx.resolved.label.to_owned();
        let part = if self.arrow_at_end() {
            cx.part(LEAD, band).sense(Sense::CLICK | Sense::FOCUS).focusable()
        } else if self.lead() == Lead::Disclosure {
            cx.part(TITLE, band).sense(Sense::CLICK).keyboard_via(LEAD)
        } else {
            cx.part(TITLE, band).sense(Sense::HOVER)
        };
        let part = if self.handle { part.cursor(CursorIcon::Grab).drag_cursor(CursorIcon::Grabbing) } else { part };
        if elided {
            part.tooltip(tooltip);
        }
        self.placed = Some(placed);
    }

    /// The lead's value: the open state under a disclosure, the gate under a check box lead. The end switch is no lead,
    /// so a row whose only edit is that switch binds nothing.
    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        match self.lead() {
            Lead::None => None,
            Lead::Disclosure => self.open.as_mut().map(Bind::reborrow),
            Lead::Check => self.gate.as_mut().map(Bind::reborrow),
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let row_toggles = self.lead() == Lead::Disclosure && cx.part_activated(TITLE).is_some();
        if self.has_lead() && (cx.part_activated(LEAD).is_some() || row_toggles) {
            let now = cx.value().copied().unwrap_or(false);
            cx.set(!now);
        }
        // The end switch's activation is the one thing that flips a switch gate. The gate is not the row's bound value
        // (that is the disclosure's, or nothing), so the switch writes it as the pipeline's apply step would; a mixed
        // gate turns on.
        if self.gate_switch()
            && cx.part_activated(GATE).is_some()
            && let Some(gate) = self.gate.as_mut()
        {
            let before = gate.reborrow().get().unwrap_or(Mixed::Same(false));
            let on = matches!(before, Mixed::Same(true));
            let name = cx.core.label_arc();
            let _ = gate.reborrow().write(cx, &EditEvent::set(before, !on, name, None));
        }
        for (at, action) in self.actions.iter().enumerate() {
            if cx.part_activated(ACTION.at(at as u64)).is_some() {
                self.taken = Some(*action);
            }
        }
        for (at, header) in self.commands.iter().enumerate() {
            if let Some(source) = cx.part_activated(COMMAND.at(at as u64)) {
                cx.fire(header.command.clone(), source);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let words = cx.words::<SectionWords>();
        let value = cx.value().copied().unwrap_or(false);
        // Under the hover tint the whole disclosure row, lead and title band, is one target: it tints as one.
        if let (Lead::Disclosure, Some(hover)) = (self.lead(), cx.style.hover)
            && (cx.part(TITLE).hovered || cx.part(LEAD).hovered)
        {
            ui.draw().fill(&PaintShape::Rect(cx.rect, egui::CornerRadius::ZERO), hover);
        }
        match self.lead() {
            Lead::None => {}
            Lead::Disclosure => {
                let name = self.lead_name.as_ref().map_or_else(|| cx.resolved.label.to_owned(), |name| name.as_str().to_owned());
                let part = if self.arrow_at_end() { DisclosurePart::Button } else { DisclosurePart::Whole };
                ui.face(LEAD, Disclosure::new(Bind::given(value)).node(false).part(part).label(name));
            }
            Lead::Check => {
                let shown = if self.gate_mixed { Mixed::Mixed } else { Mixed::Same(value) };
                ui.face(LEAD, Checkbox::new(Bind::given(shown)).label(words.gate.clone()));
            }
        }
        if self.gate_switch()
            && let Some(gate) = self.gate.as_mut()
        {
            let on = matches!(gate.reborrow().get(), Some(Mixed::Same(true)));
            let shown = if self.gate_mixed { Mixed::Mixed } else { Mixed::Same(on) };
            ui.face(GATE, Switch::new(Bind::given(shown)).label(words.gate.clone()));
        }
        for (at, header) in self.commands.iter().enumerate() {
            let button = IconButton::command(header.icon.clone(), header.command.clone());
            ui.face(COMMAND.at(at as u64), if let Some(size) = header.size { button.size(size) } else { button });
        }
        for (at, action) in self.actions.iter().enumerate() {
            let (icon, label) = action_face(*action, &words, cx.resolved.label);
            if self.action_look == TitleActionLook::Corner {
                self.paint_corner(ui, cx, at, *action, icon);
                continue;
            }
            // A heading's actions take the standard glyph, about as tall as its capitals; every other row the small one.
            let size = if self.strength == HeaderStrength::Heading { ControlSize::Md } else { ControlSize::Sm };
            let button = IconButton::new(IconId::new(icon)).label(label).size(size);
            let button = match self.action_look {
                TitleActionLook::Plain => button.shape(IconButtonShape::Round),
                TitleActionLook::Framed => button.variant(Variant::SECONDARY),
                TitleActionLook::Corner => button,
            };
            ui.face(ACTION.at(at as u64), button);
        }
        let Some(placed) = self.placed else { return };
        let role = cx.style.text.role;
        if let Some(rect) = placed.handle
            && cx.part(TITLE).hovered
        {
            let mut mark = IconSpec::svg(IconId::new("move"));
            mark.color = Some(cx.resolve(&cx.style.icon.color));
            ui.draw().icon(rect, &mark);
        }
        if let (Some(rect), Some(icon)) = (placed.icon, &mut self.icon) {
            if icon.color.is_none() {
                icon.color = Some(cx.resolve(&cx.style.icon.color));
            }
            ui.draw().icon(rect, icon);
        }
        let capitals = self.strength.capitals().then(|| craft_i18n::to_display_upper(cx.resolved.label));
        let mut title = self.title_run(capitals.as_deref().unwrap_or(cx.resolved.label), role).elide();
        if matches!(self.strength, HeaderStrength::Caption | HeaderStrength::Quiet | HeaderStrength::Overline | HeaderStrength::Band) {
            title = title.color(cx.resolve(&cx.style.text.color));
        }
        if let Some(strong) = &cx.style.strong {
            title = title.color(cx.resolve(strong));
        }
        let dropped = |rect: Rect| rect.translate(Vec2::new(0.0, placed.drop));
        ui.draw().text_on_centre_line(dropped(placed.title), &title);
        if let (Some(rect), Some(note)) = (placed.note, &self.note) {
            ui.draw().text_on_centre_line(dropped(rect), &note_run(note.as_str()).elide());
        }
        if let (Some(rect), Some(subtitle)) = (placed.subtitle, &self.subtitle) {
            let run = subtitle_run(subtitle.as_str(), cx.style.subtitle.role).color(cx.resolve(&cx.style.subtitle.color));
            ui.draw().text_on_centre_line(dropped(rect), &run);
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.level(self.level);
        if let (Lead::Disclosure, Some(key)) = (self.lead(), &self.lead_key) {
            access.node(LEAD, Role::BUTTON).full_key(key.clone());
        }
        if let Some(note) = &self.note {
            access.description(format!("\u{b7} {}", note.as_str()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TitleOutput {
        TitleOutput { edit: cx.edit_response(), action: self.taken, menu_rect: self.menu_rect, room: self.room }
    }
}

/// How far the middle of `role`'s capitals lies above the middle of its lowercase letters.
fn capitals_drop(cx: &PartsCx<'_, TitleRow<'_>>, role: TypeRole) -> f32 {
    let middle = |letter: &str| cx.layout_at(&TextRun::new(letter).role(role), f32::INFINITY).galley.mesh_bounds.center().y;
    (middle("x") - middle("H")).max(0.0)
}

/// The note after the title: "· note" in muted body text.
fn note_run(note: &str) -> TextRun<'static> {
    TextRun::spans(vec![Span::new(format!("\u{b7} {note}")).muted()]).role(TypeRole::Body)
}

/// The subtitle at the band's end in `role`; the paint gives it the style's colour.
fn subtitle_run(subtitle: &str, role: TypeRole) -> TextRun<'_> {
    TextRun::new(subtitle).role(role)
}
