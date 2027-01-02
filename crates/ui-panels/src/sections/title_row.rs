//! `TitleRow` (16.4): the leaf that fills a container's header region. Its lead and actions are parts that wear
//! the faces of other components, so they have those components' look, content paint and AccessKit role.

use super::words::SectionWords;
use crate::buttons::{IconButton, IconButtonShape};
use crate::choice::{Checkbox, CheckboxStyle, Switch, SwitchStyle};
use crate::contract::overlay::{Anchor, Trigger};
use crate::contract::{
    Access, Bind, BindMut, BodyCx, Common, Component, Cx, Edit as _, EditResponse, MeasureCx, Meta as _, Name, Outcome, OutlineLevel, PaintUi,
    PartsCx, Pointer as _, Props as _, Role, ShowContainer as _, Styled as _, WordSetCx as _, style_of,
};
use crate::controls::disclosure::{Disclosure, DisclosureStyle};
use crate::menu::Menu;
use crate::primitives::{IconSpec, PaintShape, Span, StrokeWidth, TextRun};
use crate::runtime::commands::CommandRef;
use crate::runtime::env::{EnvValue, EnvView, Label};
use crate::style::{ComponentStyle, FocusLook, IconLook, Ink, LetterCase, StyleColor, StyleCx, TextLook, TypeRole, grown, within};
use craft_behavior::{CursorIcon, EditEvent, Flow, IconId, Insets, Metrics, Mixed, NavShape, PartKey, Roving, Sense};
use craft_theme::variant::Tone;
use craft_theme::{Contrast, ControlSize, Rgba, Stateful, States, Variant};
use egui::{Id, Rect, Response, Ui, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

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
    /// A window's drag bar that names the window: one text row high (`size.row.text`), as [`Bar`](Self::Bar), with its
    /// title in emphasised body text.
    TitledBar,
    /// A small overline over a group of controls: the caption role, faint, in capitals, with no rule. A document
    /// dialog's group names ("PAGES TO PRINT").
    Overline,
    /// A section heading on a filled band across the section's width: the caption role in capitals, in the normal
    /// ink, a small control high, with no rule. A node inspector's sections ("PARAMETERS").
    Band,
    /// A document window's header drawn like a document tab: label text, `size.bar.tab` high, and the tab's side
    /// padding.
    DocumentTab,
    /// [`DocumentTab`](Self::DocumentTab) with Large Tabs: `size.bar.tab_large` high.
    LargeDocumentTab,
}

impl HeaderStrength {
    /// Whether a header of this weight stands with a rule beside it: every weight but the quiet ones over a group
    /// of controls (`Caption`, `Subheading`, `Quiet`, `Overline`), the band, whose fill marks the boundary, and a
    /// document tab's header.
    pub(crate) const fn ruled(self) -> bool {
        !matches!(
            self,
            HeaderStrength::Caption
                | HeaderStrength::Subheading
                | HeaderStrength::Quiet
                | HeaderStrength::Overline
                | HeaderStrength::Band
                | HeaderStrength::DocumentTab
                | HeaderStrength::LargeDocumentTab
        )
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
    /// was taken this pass: the container toggles the popup of that opener in its `finish`. Its keyed rows are keyed
    /// under `rows_key` (`<key>.<row key>`), as a docked group keys its panel menu's (`Menu::rows_key`).
    #[doc(hidden)]
    pub fn hang(&mut self, ui: &mut Ui, shown: &TitleOutput, name: impl Into<Label>, rows_key: Option<std::sync::Arc<str>>) -> Option<Id> {
        let mut menu = Menu::new(name).opened_by(&shown.edit.response, Trigger::Manual).rows_key(rows_key);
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
    /// The least height, the padding and the gap between the parts of the row. The parts stand in the middle of the
    /// height.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The title. The colour is for the `Caption`, `Quiet`, `Overline` and `Band` strengths;
    /// the other titles take the ink of the surface they are on. A floating window's title row grows to the line of a
    /// title an adjustment made larger.
    #[style(text)]
    pub text: TextLook,
    /// The glyphs of the title band (a disclosure lead's slot, the icon before the title, the drag handle): one side,
    /// `size.icon.sm`, a small glyph beside the title.
    #[style(icon)]
    pub icon: IconLook,
    /// The kind at the band's end: caption text in the faint text colour.
    pub subtitle: TextLook,
    /// The ring around the lead, command or action part that has keyboard focus.
    #[style(focus)]
    pub focus: FocusLook,
    /// The side of an action part, at most the row's height: the control height, which is below a tall header's
    /// height.
    pub action: f32,
    /// The tint of a disclosure row under the pointer (`SectionHeaderLook::Row`); none under `Panel`.
    pub hover: Option<StyleColor>,
    /// The line the row's content keeps inside its padding: the header's height where the row keeps room round its
    /// title (a strong section header under `SectionHeaderLook::Row`), else none, as the least size holds the height.
    pub line: f32,
    /// The look of the action squares under [`TitleActionLook::Corner`].
    pub corner: CornerLook,
    /// The padding above and below by the tokens.
    #[style(closed = "it is what `metrics.padding` starts from, which tells a padding an adjustment enlarged")]
    own_pad: f32,
    /// What the row grows by for the parts it shows.
    #[style(closed = "it follows `DisclosureStyle`, `CheckboxStyle` and `SwitchStyle`, which an app adjusts")]
    faces: GrownFaces,
}

/// The sizes of the disclosure, the check box and the switch a row shows, each side 0 where no adjustment made it larger
/// than the tokens do ([`grown`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct GrownFaces {
    disclosure: Vec2,
    check: Vec2,
    switch: Vec2,
}

impl GrownFaces {
    fn of(cx: &StyleCx<'_>) -> GrownFaces {
        let whole = |metrics: &Metrics, content: Vec2| {
            let padding = metrics.padding;
            (content + Vec2::new(padding.start + padding.end, padding.top + padding.bottom)).max(metrics.min_size)
        };
        let disclosure = |style: &DisclosureStyle| whole(&style.metrics, Vec2::splat(style.glyph.side));
        let check = |style: &CheckboxStyle| whole(&style.metrics, Vec2::splat(style.side));
        let switch = |style: &SwitchStyle| whole(&style.metrics, Vec2::new(style.width.max(style.height), style.height));
        GrownFaces {
            disclosure: Self::grown(cx, || Disclosure::style(cx, Disclosure::new(Bind::given(false)).style_key()), disclosure),
            check: Self::grown(cx, || Checkbox::style(cx, Checkbox::new(Bind::given(false)).style_key()), check),
            switch: Self::grown(cx, || Switch::style(cx, Switch::new(Bind::given(false)).style_key()), switch),
        }
    }

    fn grown<S: ComponentStyle>(cx: &StyleCx<'_>, own: impl FnOnce() -> S, size: impl Fn(&S) -> Vec2) -> Vec2 {
        if !cx.adjusts::<S>() {
            return Vec2::ZERO;
        }
        let own = own();
        let token = size(&own);
        let shown = size(&cx.adjusted_style(own));
        Vec2::new(grown(shown.x, token.x), grown(shown.y, token.y))
    }
}

/// How a corner row ([`TitleActionLook::Corner`]) sets its title in and paints its action squares.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct CornerLook {
    /// The title's distance from the start edge when the row is given no padding tier (`TitleRow::corner_pad`):
    /// the dialog's padding, so it lines up with the body.
    pub indent: f32,
    /// The side of an action's icon other than close: `size.icon.md`.
    pub glyph: f32,
    /// The side of the square the close x's strokes cross from corner to corner: `size.icon.glyph_sm`.
    pub cross: f32,
    /// The glyph at rest, on the row's surface.
    pub ink: StyleColor,
    /// The glyph of a disabled row.
    pub disabled: StyleColor,
    /// The close square's fill under the pointer ([`DIALOG_CLOSE`]).
    pub fill: StyleColor,
    /// The close red while pressed.
    pub pressed: StyleColor,
    /// The glyph on the close red ([`DIALOG_CLOSE_INK`]).
    pub on_fill: StyleColor,
    /// The dialog surface's corner radius, which the square in the corner follows: the tokens set both.
    radius: f32,
    /// The dialog surface's edge: a square this near the end edge stands in the corner.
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
    /// The heading level a screen reader says: 2 when unset.
    #[prop]
    level: OutlineLevel,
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
    /// Replaces the title as the row's accessible name and in the name of its Menu action.
    /// Use it for a row that paints no title.
    #[prop(into)]
    spoken: Option<Label>,
    /// The accessible name of the disclosure lead, for a row whose title is empty (a column bar names its toggle by
    /// the action it does). It defaults to the title.
    #[prop(into)]
    lead_name: Option<Label>,
    /// Names the disclosure lead, the part a click toggles, for automation with `key`, a whole key the host supplies
    /// (a section's own key).
    #[prop(into)]
    lead_key: Option<std::sync::Arc<str>>,
    /// Names the Menu action's part ([`HeaderAction::Menu`]) for automation with `key`, a whole key the host supplies
    /// (a dock panel's menu key).
    #[prop(optional)]
    menu_key: Option<std::sync::Arc<str>>,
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
    /// The access key the title underlines while Alt is held, and the character it sits on ([`TitleRow::title_access_key`]).
    access_key: Option<(char, Option<usize>)>,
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
            level: OutlineLevel::from_one(2),
            note: None,
            subtitle: None,
            icon: None,
            icon_ink: Ink::OnPanel,
            fill: true,
            spoken: None,
            lead_name: None,
            lead_key: None,
            menu_key: None,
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
            access_key: None,
        }
        .label(title)
    }

    /// The title underlines the character that types `letter` while Alt is held, never on macOS, whose Option types
    /// characters: the character `at` of the title, counted in characters from 0, where it types the letter, else the
    /// first that does. The row only shows the hint; the app takes the key. It is not `Props::access_key`, which
    /// reports the letter in the accessibility tree.
    #[must_use]
    pub fn title_access_key(mut self, letter: char, at: Option<usize>) -> Self {
        self.access_key = Some((letter, at));
        self
    }

    /// The character of `text` the access key underlines in this pass, if Alt is held.
    fn shown_access_key(&self, text: &str, cx: &Cx<'_, Self>) -> Option<usize> {
        let (letter, at) = self.access_key?;
        let ctx = &cx.core.ctx;
        if !crate::runtime::pointer::mods(ctx).alt || crate::runtime::windows::os_of(ctx).is_mac() {
            return None;
        }
        let types = |c: char| c.to_uppercase().eq(letter.to_uppercase());
        at.filter(|at| text.chars().nth(*at).is_some_and(types)).or_else(|| text.chars().position(types))
    }

    /// The accessible name the row was given in place of its title, in the scope's language.
    fn spoken_name(&self, env: &EnvView<'_>) -> Option<Label> {
        self.spoken.as_ref().map(|spoken| env.resolve(spoken))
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

    fn has_lead(&self) -> bool {
        self.lead() != Lead::None
    }

    /// The width of the lead's slot: a disclosure's glyph takes the icon side, a check the row's height, and one an app
    /// enlarged its own.
    fn lead_side(&self, row: f32, style: &TitleRowStyle) -> f32 {
        if self.lead() == Lead::Disclosure { style.icon.side.max(style.faces.disclosure.x) } else { row.max(style.faces.check.x) }
    }

    /// The height the lead and the end switch need where an app enlarged them, else 0.
    fn faces_height(&self, style: &TitleRowStyle) -> f32 {
        let lead = match self.lead() {
            Lead::None => 0.0,
            Lead::Disclosure => style.faces.disclosure.y,
            Lead::Check => style.faces.check.y,
        };
        if self.gate_switch() { lead.max(style.faces.switch.y) } else { lead }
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
        if self.lead() == Lead::Disclosure {
            band = band.take_start(cx.gap()).1;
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
        let title = width(&TextRun::new(cx.resolved.label).look(&cx.style.text));
        let note = self.note.as_ref().map_or(0.0, |note| width(&note_run(note.as_str())) + cx.gap());
        let mut subtitle = None;
        if let Some(text) = &self.subtitle {
            let side = width(&subtitle_run(text.as_str(), &cx.style.subtitle));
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
            let x = within(row.center().x - width / 2.0, room.left(), room.right() - width);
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

/// The height a window keeps for its title row, a `TitledBar` where the window is `titled` and else a `Bar`, in the style
/// context `cx`: a window is sized before it shows the row. One text row, also where an app replaces the row's style
/// (`Looks::style`), unless an app adjusts that style. The dock asks for it in every frame.
pub(crate) fn bar_height(cx: &StyleCx<'_>, titled: bool) -> f32 {
    if !cx.adjusts::<TitleRowStyle>() {
        return cx.tokens.size.row.text;
    }
    let strength = if titled { HeaderStrength::TitledBar } else { HeaderStrength::Bar };
    let row = TitleRow::new("").strength(strength);
    let (style, own) = (style_of(cx, &row), TitleRow::style(cx, row.style_key()));
    let metrics = &style.metrics;
    // A title in a larger role makes the row as high as its line.
    let line = |style: &TitleRowStyle| style.text.line_height(&cx.tokens.typography);
    metrics.min_size.y.max(style.line).max(grown(line(&style), line(&own))) + metrics.padding.top + metrics.padding.bottom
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
        let text_row = !key.strength.ruled() && key.strength != HeaderStrength::Band && cx.env::<QuietTitleRow>() == QuietTitleRow::Text;
        let quiet = if text_row { cx.tokens.size.row.text } else { cx.control().height };
        let rows = cx.env::<SectionHeaderLook>() == SectionHeaderLook::Row;
        let row_look = key.strength == HeaderStrength::Section && rows;
        let room = if rows && key.section && key.strength == HeaderStrength::Strong { cx.tokens.space.gap.row } else { 0.0 };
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
            HeaderStrength::TitledBar => (cx.tokens.size.row.text, TypeRole::BodyStrong, text.normal),
            HeaderStrength::Overline => (quiet, TypeRole::Caption, text.faint),
            HeaderStrength::Band => (cx.tokens.size.control.sm, TypeRole::Caption, text.normal),
            HeaderStrength::DocumentTab => (cx.tokens.size.bar.tab, TypeRole::Label, text.normal),
            HeaderStrength::LargeDocumentTab => (cx.tokens.size.bar.tab_large, TypeRole::Label, text.normal),
        };
        let height = if key.bar { cx.control().height } else { height };
        let height = if key.action_look == TitleActionLook::Corner { cx.tokens.size.bar.dialog_title } else { height };
        let shade = key.tone.map_or_else(|| cx.color(shade), |tone| cx.tone_on_fill(tone));
        let (ink, disabled) = (cx.ink(key.icon_ink), cx.color(text.disabled));
        let side_pad = if matches!(key.strength, HeaderStrength::DocumentTab | HeaderStrength::LargeDocumentTab) {
            2.0 * cx.tokens.space.pad.control
        } else {
            0.0
        };
        TitleRowStyle {
            metrics: Metrics::new()
                .min_size(Vec2::new(0.0, if room > 0.0 { 0.0 } else { height }))
                .padding(Insets::new(side_pad, side_pad, room, room))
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
            own_pad: room,
            faces: GrownFaces::of(cx),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let look = &cx.style.text;
        let title = cx.layout(&TextRun::new(cx.resolved.label).look(look)).galley.size();
        let width = |run: &TextRun<'_>| cx.layout(run).galley.size().x + cx.gap();
        let note = self.note.as_ref().map_or(0.0, |note| width(&note_run(note.as_str())));
        let subtitle = self.subtitle.as_ref().map_or(0.0, |subtitle| width(&subtitle_run(subtitle.as_str(), &cx.style.subtitle)));
        let beside = self.subtitle.as_ref().map_or(0.0, |_| cx.style.subtitle.grown_line(TypeRole::Caption, &cx.tokens.typography));
        let parts = usize::from(self.has_lead()) + self.commands.len() + self.actions.len();
        let glyphs = usize::from(self.icon.is_some()) + usize::from(self.handle);
        let centre = cx.layout(&TextRun::new("H").look(look)).galley.mesh_bounds.center().y;
        let glyph = if glyphs > 0 { grown(cx.style.icon.side, cx.tokens.size.icon.sm) } else { 0.0 };
        let height = title.y.max(2.0 * centre).max(2.0 * (title.y - centre)).max(beside).max(glyph);
        let height = height.max(cx.style.line).max(cx.style.metrics.min_size.y);
        let height = height.max(self.faces_height(cx.style));
        let corner = self.action_look == TitleActionLook::Corner;
        let side = if corner { height } else { cx.style.action.min(height) };
        let text = title.x + note + subtitle;
        let lead = if self.has_lead() { self.lead_side(height, cx.style) - side } else { 0.0 };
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
        let (rtl, padding) = (cx.flow.is_rtl(), cx.style.metrics.padding);
        // The parts stand in the middle of the height the row has by its tokens: what an app adds above or below stays free.
        let (whole, own) = (rect.y_range(), cx.style.own_pad);
        let rect = Flow::new(rect, rtl).inset(Insets::new(0.0, 0.0, (padding.top - own).max(0.0), (padding.bottom - own).max(0.0)));
        let side = rect.height();
        let mut flow = Flow::new(Flow::new(rect, rtl).inset(Insets::new(padding.start, padding.end, 0.0, 0.0)), rtl);
        let corner = self.action_look == TitleActionLook::Corner;
        if corner {
            flow = flow.take_start(self.corner_indent(cx)).1;
        }
        if self.has_lead() {
            let (lead, rest) = flow.take_start(self.lead_side(side, cx.style));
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
        let spoken = self.spoken_name(&cx.env);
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
            let title = spoken.as_ref().map_or(cx.resolved.label, Label::as_str);
            let name = (at >= commands + gates).then(|| action_face(self.actions[at - commands - gates], &cx.words::<SectionWords>(), title).1);
            if enabled {
                let part = cx.part(key, rect).sense(Sense::CLICK | Sense::FOCUS).focusable();
                // An action shows its glyph alone: its name is its hint. A corner row paints its action squares itself,
                // with no face to report them: the part names its node.
                if let Some(name) = name {
                    let part = if corner { part.node(Role::BUTTON, name.as_str()) } else { part };
                    let _ = part.tooltip(name);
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
        let reach = Rect::from_x_y_ranges(flow.rect().x_range(), whole);
        let mut placed = self.place(rect, flow, cx);
        placed.drop = capitals_drop(cx, &cx.style.text);
        let title = TextRun::new(cx.resolved.label).look(&cx.style.text).elide();
        let elided = cx.layout_at(&title, placed.title.width()).elided;
        let tooltip = cx.resolved.label.to_owned();
        let part = if self.lead() == Lead::Disclosure {
            cx.part(TITLE, reach).sense(Sense::CLICK).keyboard_via(LEAD)
        } else {
            cx.part(TITLE, reach).sense(Sense::HOVER)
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

    /// The lead and the switch of a gate; the title takes its keys through the lead.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_some_and(|part| part.key == LEAD || part.key == GATE)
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
                ui.face(LEAD, Disclosure::new(Bind::given(value)).node(false).label(name));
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
        let spoken = self.spoken_name(&cx.env);
        let title = spoken.as_ref().map_or(cx.resolved.label, Label::as_str);
        for (at, action) in self.actions.iter().enumerate() {
            let (icon, label) = action_face(*action, &words, title);
            if self.action_look == TitleActionLook::Corner {
                self.paint_corner(ui, cx, at, *action, icon);
                continue;
            }
            // A heading's actions take the standard glyph, about as tall as its capitals; every other row the small one.
            // A document window's header uses a document tab's close button, as the tab strip shows it.
            let tab = matches!(self.strength, HeaderStrength::DocumentTab | HeaderStrength::LargeDocumentTab);
            let size = if matches!(self.strength, HeaderStrength::Heading) || tab { ControlSize::Md } else { ControlSize::Sm };
            let button = IconButton::new(IconId::new(icon)).label(label).size(size);
            let button = match self.action_look {
                TitleActionLook::Plain if tab => button,
                TitleActionLook::Plain => button.shape(IconButtonShape::Round),
                TitleActionLook::Framed => button.variant(Variant::SECONDARY),
                TitleActionLook::Corner => button,
            };
            ui.face(ACTION.at(at as u64), button);
        }
        let Some(placed) = self.placed else { return };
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
        let look = &cx.style.text;
        // PLAN: an overline and a band read in capitals unless the look names a case of its own, but `measure` and
        // `parts` take the title as written, so a row sized to its title cuts it.
        let capitals = (look.case.is_none() && matches!(self.strength, HeaderStrength::Overline | HeaderStrength::Band))
            .then(|| cx.env.folder().to_upper(cx.resolved.label));
        let shown = capitals.as_deref().unwrap_or(cx.resolved.label);
        let mut title = TextRun::mnemonic(shown, self.shown_access_key(shown, cx)).look(look).elide();
        if matches!(self.strength, HeaderStrength::Caption | HeaderStrength::Quiet | HeaderStrength::Overline | HeaderStrength::Band) {
            title = title.color(cx.resolve(&cx.style.text.color));
        }
        let dropped = |rect: Rect| rect.translate(Vec2::new(0.0, placed.drop));
        ui.draw().text_on_centre_line(dropped(placed.title), &title);
        if let (Some(rect), Some(note)) = (placed.note, &self.note) {
            ui.draw().text_on_centre_line(dropped(rect), &note_run(note.as_str()).elide());
        }
        if let (Some(rect), Some(subtitle)) = (placed.subtitle, &self.subtitle) {
            let run = subtitle_run(subtitle.as_str(), &cx.style.subtitle).color(cx.resolve(&cx.style.subtitle.color));
            ui.draw().text_on_centre_line(dropped(rect), &run);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        access.level(self.level);
        let spoken = self.spoken_name(&cx.env);
        if let Some(spoken) = &spoken {
            access.name(Name::Text(spoken.as_str().to_owned()));
        }
        if let (Lead::Disclosure, Some(key)) = (self.lead(), &self.lead_key) {
            access.node(LEAD, Role::BUTTON).full_key(key.clone());
        }
        if let (Some(at), Some(key)) = (self.actions.iter().position(|action| *action == HeaderAction::Menu), &self.menu_key) {
            let title = spoken.as_ref().map_or(cx.resolved.label, Label::as_str);
            let node = access.node(ACTION.at(at as u64), Role::BUTTON);
            node.name = Name::Text(cx.words::<SectionWords>().menu_of(title));
            node.full_key(key.clone());
        }
        if let Some(note) = &self.note {
            access.description(format!("\u{b7} {}", note.as_str()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TitleOutput {
        TitleOutput { edit: cx.edit_response(), action: self.taken, menu_rect: self.menu_rect, room: self.room }
    }
}

/// How far the middle of the capitals of a text in `look` lies above the middle of its lowercase letters, which
/// `text_on_centre_line` places it by whatever its case.
fn capitals_drop(cx: &PartsCx<'_, TitleRow<'_>>, look: &TextLook) -> f32 {
    let mut look = look.clone();
    look.case = Some(LetterCase::AsWritten);
    let middle = |letter: &str| cx.layout_at(&TextRun::new(letter).look(&look), f32::INFINITY).galley.mesh_bounds.center().y;
    (middle("x") - middle("H")).max(0.0)
}

/// The note after the title: "· note" in muted body text.
fn note_run(note: &str) -> TextRun<'static> {
    TextRun::spans(vec![Span::new(format!("\u{b7} {note}")).muted()]).role(TypeRole::Body)
}

/// The subtitle at the band's end in `look`; the paint gives it the look's colour.
fn subtitle_run<'t>(subtitle: &'t str, look: &TextLook) -> TextRun<'t> {
    TextRun::new(subtitle).look(look)
}
