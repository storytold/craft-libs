//! `TextField<C>`: a text field over a codec, with the search form and the adornment layout.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::adorn::{self, Adornment, FieldLine};
use super::{FieldStyle, completions, lines_inset, text_part, words};
use crate::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, OverlayUi, PaintUi, PartsCx, Pointer as _, Props as _,
    Role, Sizing, Styled as _, WordSetCx as _,
};
use crate::primitives::{Completer, IconSpec, LineBreaks, SubmitKey, TabKey, TextOptions, TextRun, Wrap};
use crate::runtime::env::{EnvView, Label, Message};
use crate::style::{FieldLook, Span, TextLook, TypeRole};
use craft_behavior::{Codec, EditEvent, Granularity, IconId, Intent, Mixed, PartKey, PlainText, Proposal, Sense};
use egui::{Id, Rect, Vec2};
use smallvec::SmallVec;
use std::borrow::Cow;
use std::sync::Arc;

/// The clear part of a search field.
const CLEAR: PartKey = PartKey::new("clear");

/// The most characters a single-line field holds unless its caller sets a limit: a field is no place for a document.
const SINGLE_LINE_LIMIT: usize = 1024;

/// The character limit a caller set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Limit {
    /// [`SINGLE_LINE_LIMIT`] on a single-line field, none on a multi-line one.
    #[default]
    Default,
    /// No limit: a path or an address may be longer than the default.
    None,
    /// At most this many characters.
    At(usize),
}

impl Limit {
    /// The limit the text part applies, for a field that is multi-line or not.
    fn effective(self, multiline: bool) -> Option<usize> {
        match self {
            Limit::Default => (!multiline).then_some(SINGLE_LINE_LIMIT),
            Limit::None => None,
            Limit::At(n) => Some(n),
        }
    }
}

/// A text field over a codec: plain text by default.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay, probe(TextField<'static, PlainText>))]
pub struct TextField<'a, C: Codec + Clone + 'static = PlainText> {
    #[common]
    common: Common,
    value: Bind<'a, C::Value>,
    pub(super) codec: C,
    options: TextOptions,
    /// How much smaller than the monospace role a compact monospace field draws its text; `1.0` for any other field.
    /// Set by `measure` and `parts` from the tokens, which a compact monospace field's adornments share.
    mono_scale: f32,
    limit: Limit,
    /// The value of an empty field, for a codec whose values have no natural empty: the start a mixed field's typing
    /// parses against (a mixed field shows no text) and what the clear part of a search field sets.
    #[prop]
    pub(super) empty: Option<C::Value>,
    /// The search form: a clear part while there is text, and Escape clears the text.
    search: bool,
    /// Whether a search field shows its clear button while there is text. Off, the field is a plain integrated one
    /// (a find bar's): Escape still clears it.
    #[prop]
    clear_button: bool,
    /// The field's look: [`FieldLook::Quiet`] is a bar's own field, with its fill and quiet edge at rest
    /// ([`StyleCx::quiet_field`](crate::style::StyleCx::quiet_field)) and the muted placeholder.
    #[prop]
    #[style_key]
    look: FieldLook,
    /// Where an idle field's text that does not fit is cut, with its whole text in the field's tooltip; editing shows
    /// the whole text. A path or a long name keeps its end with `Elide::Start`.
    #[prop]
    elide: crate::display::Elide,
    /// The adornments before the text, in reading order.
    leading: Vec<Adornment>,
    /// The field reserves and paints a chevron at the end, for the host's popup.
    arrow: bool,
    /// The field drives the collection `list`: Up, Down, Page Up, Page Down and Enter go from the field to it, in a
    /// layer or inline, and typed text stays with the field. While the field is empty Home and End go to the
    /// collection too, and for a tree Left and Right open and close its rows; with text they move the caret. `list` is
    /// the id the collection is built with (`Props::id`), so a pattern can name a collection it shows after the field.
    #[prop]
    drives: Option<Id>,
    /// Binds the caret, as a byte offset into the text: a value the app writes places the caret at the character
    /// boundary at or before it, collapses the selection and scrolls the caret into view; the user moving the caret
    /// writes its offset back.
    #[prop]
    caret: Option<Bind<'a, usize>>,
    /// The width the field asks for, in characters ([`width_chars`](Self::width_chars)); `None` asks for the field
    /// length (`size.length.field`).
    #[style_key]
    width_chars: Option<u16>,
    /// The type role whose face the text is drawn in, which `width_chars` counts characters in: the field's role, or
    /// `TypeRole::Mono` for a monospace field (`TextField::mono`).
    #[style_key]
    face: TypeRole,
    /// Caption-size text and hairline side padding ([`compact`](Self::compact)).
    #[style_key]
    compact: bool,
    /// The type role the text is drawn in, which a compact monospace field scales its `width_chars` digit to.
    #[style_key]
    size_role: TypeRole,
    /// Writes into `out`, in the pass the draft commits, the number typed when the codec held it to its range
    /// ([`ParseNote::held`](craft_behavior::ParseNote::held)): the host shows the reference's "Closest value inserted"
    /// alert. `out` is left alone in every other pass.
    #[prop(name = "held_into")]
    held: Option<&'a mut Option<f64>>,
    reports_empty_backspace: bool,
    empty_backspace: bool,
    /// Reads the scope's format choices for the codec from the env, in measure and parts (a hex field's `HexPrefix`).
    pub(super) settle: Option<fn(&mut C, &EnvView<'_>)>,
}

impl<'a> TextField<'a, PlainText> {
    /// Escape keeps the current text and ends editing by leaving focus: a live filter keeps its query. An open typing
    /// run commits once, without submitting or cancelling, and the same Escape goes on to the enclosing scope. Plain
    /// fields otherwise restore the run's start and search fields clear; neither default changes.
    #[must_use]
    pub fn keeps_on_escape(mut self) -> Self {
        self.options.keep_on_escape = true;
        self.options.escape = craft_behavior::EscapeRule::Restore;
        self
    }

    /// A plain text field named `label`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, String>) -> Self {
        let mut field = TextField::with_codec(label, value, PlainText);
        field.empty = Some(String::new());
        field
    }

    /// A search field: a search glyph before the text, a clear part after it while there is text, and Escape
    /// clears the text and commits it; Escape on an empty field goes on to the host.
    pub fn search(label: impl Into<Label>, value: Bind<'a, String>) -> Self {
        let mut field = TextField::new(label, value).leading(IconSpec::svg(IconId::new("search")));
        field.options.escape = craft_behavior::EscapeRule::Clear;
        field.search = true;
        field
    }
}

impl<'a, C: Codec + Clone + 'static> TextField<'a, C> {
    /// A field named `label` that shows `value` through `codec`.
    pub fn with_codec(label: impl Into<Label>, value: Bind<'a, C::Value>, codec: C) -> Self {
        let options = TextOptions::default();
        TextField {
            common: Common::new(),
            value,
            codec,
            face: options.role,
            size_role: options.role,
            options,
            mono_scale: 1.0,
            limit: Limit::Default,
            empty: None,
            search: false,
            clear_button: true,
            look: FieldLook::Normal,
            elide: crate::display::Elide::Off,
            leading: Vec::new(),
            arrow: false,
            drives: None,
            caret: None,
            width_chars: None,
            compact: false,
            held: None,
            reports_empty_backspace: false,
            empty_backspace: false,
            settle: None,
        }
        .label(label)
    }

    /// Shown while the text is empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<Label>) -> Self {
        self.options.placeholder = Some(placeholder.into());
        self
    }

    /// A focused empty field takes Backspace and reports it in `EditResponse::empty_backspace`.
    #[must_use]
    pub fn reports_empty_backspace(mut self) -> Self {
        self.reports_empty_backspace = true;
        self
    }

    /// An icon before the text, decorative: screen readers skip it.
    #[must_use]
    pub fn leading(mut self, icon: impl Into<IconSpec<'static>>) -> Self {
        self.leading.push(Adornment::glyph(icon));
        self
    }

    /// Fixed text before the text (the `#` before hex digits), in the type role and face set before this call (a
    /// [`compact`](Self::compact) field sets it in the field's role and size, whichever call came first): the user
    /// neither selects nor deletes it, and screen readers skip it.
    #[must_use]
    pub fn prefix(mut self, text: impl Into<Label>) -> Self {
        let prefix = Adornment::text(text, self.options.role);
        self.leading.push(if self.options.mono { prefix.mono() } else { prefix });
        self
    }

    /// A chevron at the end of the field, for a field that opens a popup (a picker): the text does not run under it.
    /// The host senses the click over the end square of the field's rect.
    #[must_use]
    pub fn trailing_arrow(mut self) -> Self {
        self.arrow = true;
        self
    }

    /// The whole text is selected whenever the field takes focus, so typing replaces it. Combine with
    /// `Props::default_stop` and a layer's `Initial::Default`, or a focus request, for a field that opens ready to
    /// type over its text.
    #[must_use]
    pub fn select_on_focus(mut self) -> Self {
        self.options.select_on_focus = true;
        self
    }

    /// A click that brings the focus places the caret where it lands, also with
    /// [`select_on_focus`](Self::select_on_focus), which then selects the text only for focus by key or request.
    #[must_use]
    pub fn pointer_caret_on_focus(mut self) -> Self {
        self.options.pointer_caret_on_focus = true;
        self
    }

    /// Only the name is selected whenever the field takes focus, the text before its last dot, so typing replaces the
    /// name and keeps a file name's extension. A text with no dot, or with only a leading one, is selected whole.
    #[must_use]
    pub fn select_name_on_focus(mut self) -> Self {
        self.options.select_on_focus = true;
        self.options.select_name_on_focus = true;
        self
    }

    /// A layer that opens on this field leaves its caret where the codec puts it (after the text) instead of selecting
    /// the whole text, so typing adds to it: a card that opens to edit text already written. Off by default.
    #[must_use]
    pub fn keep_caret_on_open(mut self) -> Self {
        self.options.keep_caret_on_open = true;
        self
    }

    /// A layer that opens on this multi-line field puts its caret at the start with nothing selected, so the text
    /// reads from its first line. Off by default: an opening layer selects the whole text.
    #[must_use]
    pub fn open_at_start(mut self) -> Self {
        self.options.open_at_start = true;
        self
    }

    /// With `on`, selects the whole text in this pass, so typing replaces it, unless the field is composing text; a
    /// request made during a composition is dropped.
    #[must_use]
    pub fn select_all(mut self, on: bool) -> Self {
        self.options.select_all = on;
        self
    }

    /// Centre the editable text horizontally in the field, including while it is focused.
    #[must_use]
    pub fn centred(mut self) -> Self {
        self.options.centred = true;
        self
    }

    /// Monospace text. The field measures its text, and counts [`width_chars`](Self::width_chars), in the
    /// monospace face it draws.
    #[must_use]
    pub fn mono(mut self) -> Self {
        self.options.mono = true;
        self.face = TypeRole::Mono;
        self
    }

    /// Characters show as dots; the field exposes no value to assistive technology.
    #[must_use]
    pub fn masked(mut self) -> Self {
        self.options.mask = true;
        self
    }

    /// The field starts at `lines` rows. One row is single-line unless `max_lines` permits growth.
    #[must_use]
    pub fn lines(mut self, lines: usize) -> Self {
        self.options.lines = Some(lines);
        self
    }

    /// A multi-line field from one line: it shows one line (or [`lines`](Self::lines)), wraps its text at its width
    /// and grows with it, and Enter breaks the line. A paragraph edited in place (an outline's body text).
    #[must_use]
    pub fn wraps(mut self) -> Self {
        self.options.wraps = true;
        self
    }

    /// The type role the text is set in, and that [`width_chars`](Self::width_chars) counts characters in: the body
    /// role unless set. A [`mono`](Self::mono) field keeps the monospace face; a [`compact`](Self::compact) monospace
    /// field draws it at this role's size, not the monospace role's, and counts `width_chars` at that size.
    #[must_use]
    pub fn role(mut self, role: TypeRole) -> Self {
        self.options.role = role;
        self.size_role = role;
        if !self.options.mono {
            self.face = role;
        }
        self
    }

    /// A compact field for a narrow slot (a rail's page box): the text is set in the caption role and the side padding
    /// is the hairline `space.gap.tight` instead of the control's, so a short word fits where the standard field would
    /// cut it. A single-line field's height is unchanged; a multi-line one takes its line height from the caption role,
    /// so its lines are closer than a standard field's. Call [`role`](Self::role) after it to set the text in another
    /// role; the padding stays tight. A monospace compact field is drawn at the text role's size, not the monospace
    /// role's, and a prefix follows the field's role and size. With [`width_chars`](Self::width_chars) the width is the
    /// characters at the size drawn, the tight padding on both sides and the adornments' room, within the room the
    /// field is offered.
    #[must_use]
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self.role(TypeRole::Caption)
    }

    /// A multi-line field grows with its text up to `lines` lines, then scrolls inside with the caret in view; never
    /// fewer lines than [`lines`](Self::lines) shows. A field sized `Sizing::Fill` takes its whole room instead.
    #[must_use]
    pub fn max_lines(mut self, lines: usize) -> Self {
        self.options.max_lines = Some(lines.max(1));
        self
    }

    /// For a field whose host applies each change as typed: Escape keeps the text and leaves the field.
    #[must_use]
    pub fn escape_keeps(mut self) -> Self {
        self.options.escape = craft_behavior::EscapeRule::Keep;
        self
    }

    /// Leaving the field with text that is no value keeps that text, marked invalid, and the value the field last
    /// gave, instead of putting the run's start back (`TextOptions::keeps_rejected`). Escape still puts it back.
    #[must_use]
    pub fn keeps_rejected(mut self) -> Self {
        self.options.keeps_rejected = true;
        self
    }

    /// The field asks for the width of `chars` characters instead of the field length (`size.length.field`): `chars`
    /// times the width of a `0` in the face the field draws (the body face, or the monospace face of a
    /// [`mono`](Self::mono) field), as CSS's `ch` unit, plus the field's padding. On a [`compact`](Self::compact) field
    /// the characters are counted at the size drawn, the padding is the tight one, a pixel of slack covers rounding and
    /// the adornments' room comes on top, within the room offered; such a field has no `size.length.short` floor, so it
    /// can be narrower than a standard one. The width follows the text size and the face, as the field length does. It
    /// is the width the field asks for, not a fixed one: a row that lacks room still narrows it, and a field sized
    /// `Sizing::Content` or `Sizing::FillWidth` takes its own width as before. `0` keeps the field length.
    #[must_use]
    pub fn width_chars(mut self, chars: u16) -> Self {
        self.width_chars = (chars > 0).then_some(chars);
        self
    }

    /// The most characters the text holds; `None` clears the limit. A single-line field holds 1024 characters unless
    /// this is set; a multi-line field has no limit unless this is set.
    #[must_use]
    pub fn limit(mut self, limit: impl Into<Option<usize>>) -> Self {
        self.limit = limit.into().map_or(Limit::None, Limit::At);
        self
    }

    /// An additional UTF-16 insertion budget. Input is cut at whole characters without replacing text past the selection.
    #[must_use]
    pub fn max_utf16_units(mut self, units: usize) -> Self {
        self.options.max_utf16_units = Some(units);
        self
    }

    /// Tab inserts a tab; off, Tab moves focus.
    #[must_use]
    pub fn tab_inserts(mut self, on: bool) -> Self {
        self.options.tab = if on { TabKey::Inserts } else { TabKey::Moves };
        self
    }

    /// Tab keeps focus and is reported in the edit response (`EditResponse::tab`): `Some(true)` for Tab, `Some(false)`
    /// for Shift+Tab.
    #[must_use]
    pub fn tab_reports(mut self) -> Self {
        self.options.tab = TabKey::Reports;
        self
    }

    /// Up and Down keep focus and are reported in the edit response, as `tab_reports` reports Tab: a field that recalls
    /// earlier lines.
    #[must_use]
    pub fn up_down_reports(mut self) -> Self {
        self.options.up_down_reports = true;
        self
    }

    /// The caller hangs a context menu of its own on the field (`Menu::context` over its response): a right click opens
    /// that menu instead of the field's edit menu.
    #[must_use]
    pub fn own_context_menu(mut self) -> Self {
        self.options.own_menu = true;
        self
    }

    /// Identifies the target of this field's edit, for a control reused across drawings or selections.
    /// Changing the key discards the previous draft, editor Undo/Redo and input-method composition even when the
    /// two bound values are equal, so a later Enter or blur does not commit it to the new target.
    /// The field keeps its identity and focus.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.options.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// Enter acts in the field itself (it saves the value or runs a search): the field takes it, and an enclosing
    /// dialog's default button does not. A field without this leaves Enter to that button. In a multi-line field
    /// Enter still adds a line, and Cmd+Enter (Ctrl+Enter off macOS) submits. `EditResponse::submit_mods` holds the
    /// modifiers of the submitting Enter.
    #[must_use]
    pub fn submits(mut self) -> Self {
        self.options.submits = true;
        self
    }

    /// The Enter that ends an edit (it commits the typed text, or refuses text the codec does not read) is the field's;
    /// an Enter with no edit under way goes on to the enclosing dialog's default button. Typing a name, Enter, Enter
    /// commits it, then presses the dialog's OK (`NumberEnter::EndsEdit` for a number field).
    #[must_use]
    pub fn enter_ends_edit(mut self) -> Self {
        self.options.submits_edit = true;
        self
    }

    /// Who splits and joins lines at the field's edges ([`LineBreaks`]): under `Host` the single-line field edits one
    /// line of the host's document, and Enter, Backspace at the start and a pasted line break come back as
    /// `EditResponse::line_break` instead of editing the text. Under `FirstLine` entered text of several lines keeps its first.
    #[must_use]
    pub fn line_breaks(mut self, breaks: LineBreaks) -> Self {
        self.options.breaks = breaks;
        self
    }

    /// The key that submits a multi-line field (`TextOptions::submit_key`).
    #[must_use]
    pub fn submit_key(mut self, key: SubmitKey) -> Self {
        self.options.submit_key = key;
        self
    }

    /// Completion candidates for the text before the caret. The text adapter owns the list and the keys it takes.
    #[must_use]
    pub fn complete(mut self, completer: impl Completer + 'static) -> Self {
        self.options.complete = Some(Arc::new(completer));
        self
    }

    /// Why a draft that does not parse is no value ("Not a hex color"). While such a draft shows, an enclosing field
    /// row shows it as its status line, or the field shows it as its tooltip where no row does, and assistive
    /// technology reads it as the field's description. A refusal or warning of the binding comes first.
    #[must_use]
    pub fn unparsed(mut self, reason: impl Into<Label>) -> Self {
        self.options.unparsed = Some(Message::new(reason));
        self
    }

    /// Enter accepts the highlighted completion, as Tab does. Without it Enter stays the field's own: it commits the
    /// text as typed.
    #[must_use]
    pub fn complete_on_enter(mut self) -> Self {
        self.options.complete_on_enter = true;
        self
    }

    /// Colours stretches of the text: `ranges` gives them for the text it is called with, as byte ranges in order,
    /// each in a theme ink ([`RangeInk`](crate::primitives::RangeInk)) that keeps the text contrast minimum on the
    /// field. The rest of the text keeps the field's ink. It is called each frame the field shows, with the text as
    /// typed, and not for a text longer than [`COLORED_TEXT_LIMIT`](crate::primitives::COLORED_TEXT_LIMIT), which shows
    /// uncoloured. Colour is display only: editing, the caret, selection, wrapping and what assistive technology reads are
    /// as without it. The field knows no language: the app finds the ranges (a script's keywords, strings and comments).
    #[must_use]
    pub fn color_ranges(mut self, ranges: impl Fn(&str) -> Vec<crate::primitives::ColorRange> + 'static) -> Self {
        self.options.color_ranges = Some(Arc::new(ranges));
        self
    }

    /// `text` replaces the selection in this pass: at the caret it inserts. Set it for one pass only.
    #[must_use]
    pub fn replace_selection(mut self, text: impl Into<String>) -> Self {
        self.options.replace_selection = Some(text.into());
        self
    }
}

impl<C: Codec + Clone + 'static> TextField<'_, C> {
    /// The clear part shows while the field has text.
    fn clear_shown(&self, value: Option<&C::Value>) -> bool {
        self.search && self.clear_button && value.is_some_and(|value| !self.codec.format(value).is_empty())
    }

    /// The adornments after the text, in reading order: the clear button when `clear` names it, then the arrow.
    fn trailing(&self, clear: Option<Label>, arrow: crate::controls::disclosure::DropdownArrow) -> SmallVec<[Adornment; 2]> {
        let mut trailing = SmallVec::new();
        if let Some(name) = clear {
            trailing.push(Adornment::button(CLEAR, IconSpec::svg(IconId::new("close")), name));
        }
        if self.arrow {
            trailing.push(Adornment::glyph(crate::controls::disclosure::DisclosureGlyph::dropdown_of(arrow)));
        }
        trailing
    }

    /// The clear button's name, from the library words.
    fn clear_name(words: &words::TextWords) -> Label {
        words.clear.clone()
    }
}

impl<C: Codec + Clone + 'static> TextField<'_, C> {
    /// Sets the text part in the style's text look, and the leading adornments with it: those of a compact field in the
    /// text's role and size, whichever of `prefix` and `compact` came first, the others in the role they were given.
    fn settle_look(&mut self, look: &TextLook, tokens: &crate::style::UiTokens) {
        self.options.set_look(look);
        self.mono_scale = self.compact_mono(tokens).map_or(1.0, |(_, scale)| scale);
        let (role, compact, scale, given) = (self.options.role, self.compact, self.mono_scale, self.size_role);
        self.leading = std::mem::take(&mut self.leading)
            .into_iter()
            .map(|a| if compact { a.in_role(role).scaled(scale) } else { a })
            .map(|a| a.set_in(look, given))
            .collect();
    }

    /// `text` as the field draws it: in its look but as written, in the monospace face for a [`mono`](Self::mono) field,
    /// which a mono run sets at its role's size.
    fn run<'t>(&self, look: &TextLook, text: impl Into<Cow<'t, str>>) -> TextRun<'t> {
        let run = if self.options.mono { TextRun::spans(vec![Span::new(text).mono()]).size_scale(self.mono_scale) } else { TextRun::new(text) };
        run.look(&look.as_written())
    }

    /// The size a compact monospace field draws its text at, in points, and its ratio to the monospace role's size: the
    /// text role's size (the caption's), since a monospace face takes the mono role's size otherwise. `None` for any
    /// other field, and where the tokens give no usable size.
    fn compact_mono(&self, tokens: &crate::style::UiTokens) -> Option<(f32, f32)> {
        if !(self.compact && self.options.mono && self.options.size.is_none()) {
            return None;
        }
        Self::mono_size_in(tokens, self.options.role)
    }

    /// The width of `chars` characters of `digit` width, with `side` of padding on each side and a pixel of slack: the
    /// laid-out run may round past the measured digits. `style` and `measure` of a compact field share it.
    fn compact_chars_width(chars: u16, digit: f32, side: f32) -> f32 {
        f32::from(chars) * digit + 2.0 * side + 1.0
    }

    /// The size text of `role` is drawn at, and its ratio to the monospace role's size; `None` where either size is not
    /// a positive number. The width and the drawing of a compact monospace field both take it.
    fn mono_size_in(tokens: &crate::style::UiTokens, role: TypeRole) -> Option<(f32, f32)> {
        let (drawn, mono) = (tokens.typography.get(role).size, tokens.typography.get(TypeRole::Mono).size);
        (drawn.is_finite() && mono.is_finite() && drawn > 0.0 && mono > 0.0).then_some((drawn, drawn / mono))
    }

    /// The height of one line of the editor's text.
    fn line(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        cx.layout(&self.run(&cx.style.text, "M")).size().y
    }
}

impl<C: Codec + Clone + 'static> Component for TextField<'_, C> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: crate::contract::Input = crate::contract::Input::Text;
    type Style = FieldStyle;
    type Output = EditResponse<C::Value>;

    /// The field's shortest width (`size.length.short`) is `measure`'s, so a content-sized field can go without it. A
    /// compact field has its own floor instead (the tight padding and an icon), and its `width_chars` width is counted
    /// at the size drawn (the text role's, for a monospace face) with a pixel of slack.
    fn style(cx: &crate::style::StyleCx<'_>, key: TextFieldStyleKey<C>) -> FieldStyle {
        let mut style = FieldStyle::at(cx);
        style.text.role = key.size_role;
        if key.compact {
            // The floor is the compact field's own (its padding and an icon), not `size.length.short`, which
            // `held_at` would floor a narrow `width_chars` at.
            let side = cx.tokens.space.gap.tight;
            let least = 2.0 * side + cx.control().icon;
            style = style.padded(side);
            style.metrics = style.metrics.least_width(least);
            style.metrics = style.metrics.min_size(Vec2::new(0.0, style.metrics.min_size.y));
        }
        if let Some(chars) = key.width_chars {
            let width = if key.compact {
                // A monospace face is drawn in the text role's size but measured at the monospace role's: scale
                // its digit to the size drawn.
                let mut digit = FieldStyle::digit_in(cx, key.face);
                if key.face == TypeRole::Mono
                    && let Some((_, scale)) = Self::mono_size_in(cx.tokens, key.size_role)
                {
                    digit *= scale;
                }
                // A pixel of slack: the laid-out run may round past the measured digits.
                Self::compact_chars_width(chars, digit, cx.tokens.space.gap.tight)
            } else {
                FieldStyle::chars_width_in(cx, key.face, chars)
            };
            style = style.held_at(width);
        }
        style.metrics = style.metrics.min_size(Vec2::new(0.0, style.metrics.min_size.y));
        style.look(cx, key.look)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    /// The text, and the room the adornments take; a search field keeps the room of its clear button while the text is
    /// empty, so the field does not change width as the button comes and goes. The codec's sample is measured in the
    /// face the text is drawn in (the monospace face of a [`mono`](Self::mono) field), so a content-sized field shows
    /// all of it; the placeholder, which the editor draws in the proportional face, is measured in the field's role.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.settle_look(&cx.style.text, cx.tokens);
        if let Some(settle) = self.settle {
            settle(&mut self.codec, &cx.env);
        }
        let sample: Cow<'_, str> = match cx.value() {
            Some(value) => self.codec.sample(value),
            None => Cow::Borrowed(""),
        };
        let run = if sample.is_empty() {
            TextRun::new(self.options.placeholder.as_ref().map_or("", Label::as_str)).look(&cx.style.text)
        } else {
            self.run(&cx.style.text, sample.as_ref())
        };
        let mut size = cx.field_text(&run);
        // The content's least width in a field at `size.length.short`.
        let short = cx.tokens.size.length.short - cx.style.metrics.padding.start - cx.style.metrics.padding.end;
        let clear = (self.search && self.clear_button).then(|| Self::clear_name(&cx.words::<words::TextWords>()));
        self.leading = std::mem::take(&mut self.leading).into_iter().map(|a| a.measured(cx)).collect();
        let trailing = self.trailing(clear, cx.env.get());
        let reserve = adorn::reserve(cx.style, &self.leading, &trailing);
        // A multi-line field takes the height of its lines, and grows past them with longer text, as the editor does, up
        // to `max_lines`; past that its text scrolls inside it (the text part is its scroll owner). The rows are the
        // field's own text wrapped as the editor wraps it, not the codec's width sample, which a plain field leaves
        // empty.
        if self.options.multiline() {
            let lines = self.options.lines.unwrap_or(1);
            let line = self.line(cx);
            let height = |lines: usize| 2.0 * lines_inset(&cx.style.metrics, line) + line * lines as f32;
            let shown = cx.value().map(|value| self.codec.format(value)).unwrap_or_default();
            // The text wraps at the width the field is offered, its padding and adornments aside: the parent's room,
            // or the width a host proposes for it (a list row's label band), which a child measure has no room for.
            let padding = cx.style.metrics.padding;
            let offered = match cx.proposal {
                _ if cx.room.is_some() => cx.room,
                Proposal::Width(width) => Some(width - padding.start - padding.end),
                Proposal::Size(room) if room.x.is_finite() => Some(room.x - padding.start - padding.end),
                _ => None,
            };
            // In a wider room a field keeps its own width, and its text wraps there: measured at the room, it would come
            // out too low for its text.
            let kept = cx.kept_width().filter(|_| !self.compact).map(|width| width.max(size.x + reserve).max(short));
            let offered = offered.map(|width| kept.map_or(width, |kept| width.min(kept)));
            let wrap_at = offered.map_or(f32::INFINITY, |width| (width - reserve).max(0.0));
            let tall = cx.layout_at(&self.run(&cx.style.text, shown).wrap(Wrap::Wrap), wrap_at).size().y;
            let rows = if line > 0.0 { (tall / line).round() as usize } else { 1 };
            size.y = size.y.max(height(lines.max(rows)));
            if let Some(most) = self.options.max_lines {
                size.y = size.y.min(height(most.max(lines)));
            }
        }
        size.y = size.y.max(adorn::adorned_height(cx.style, &self.leading, &trailing));
        // At its least a field shows a short part of its text and scrolls the rest.
        if cx.proposal == Proposal::Min {
            size.x = 0.0;
        }
        // A compact `width_chars` field holds its characters whole: the adornments' room comes on top of them, within the
        // room offered. Its least width, and a content-sized field, take the text as it is.
        if let Some(chars) = self.width_chars
            && self.compact
            && cx.proposal != Proposal::Min
            && cx.resolved.sizing() != Some(Sizing::Content)
        {
            let digit = cx.layout(&self.run(&cx.style.text, "0")).size().x;
            let mut held = Self::compact_chars_width(chars, digit, 0.0);
            // `cx.room` is the content's, the padding already off it.
            if let Some(room) = cx.room.filter(|room| room.is_finite()) {
                held = held.min((room - reserve).max(0.0));
            }
            size.x = size.x.max(held);
        }
        size.x += reserve;
        // The width of a `width_chars` field has the tokens' padding in it; more of it comes on top, so the characters stay
        // whole.
        if self.width_chars.is_some() && !self.compact && cx.proposal != Proposal::Min && cx.resolved.sizing() != Some(Sizing::Content) {
            let (metrics, (start, end)) = (&cx.style.metrics, FieldLine::of(cx.style).own_padding());
            if metrics.padding.start + metrics.padding.end > start + end {
                let held = metrics.ideal_width - start - end;
                size.x = size.x.max(cx.room.map_or(held, |room| held.min(room)));
            }
        }
        // Short text keeps a field at `size.length.short`, so a column of fields ends at one edge; a content-sized field
        // takes its text and adornments only, as a content-sized number field does.
        // A compact field has no such floor: its width is its own, as narrow as `width_chars` asks.
        if cx.proposal != Proposal::Min && cx.resolved.sizing() != Some(Sizing::Content) && !self.compact {
            size.x = size.x.max(short);
        }
        // A filling multi-line field takes the room it is offered, whatever its text and `max_lines`; its text scrolls
        // inside it.
        if let Proposal::Size(room) = cx.proposal
            && self.options.multiline()
            && cx.resolved.sizing() == Some(Sizing::Fill)
            && room.x.is_finite()
            && room.y.is_finite()
        {
            // The measure gives the content, which step 5 pads: the room less the padding fills it.
            let padding = cx.style.metrics.padding;
            return Vec2::new((room.x - padding.start - padding.end).max(0.0), (room.y - padding.top - padding.bottom).max(0.0));
        }
        size
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        if let Some(settle) = self.settle {
            settle(&mut self.codec, &cx.env);
        }
        let value = cx.value();
        let clear = self.clear_shown(value).then(|| Self::clear_name(&cx.words::<words::TextWords>()));
        let trailing = self.trailing(clear, cx.env.get());
        self.settle_look(&cx.style.text, cx.tokens);
        self.leading = std::mem::take(&mut self.leading).into_iter().map(|a| a.measured(cx)).collect();
        let mut placed = adorn::place(cx.content_rect, cx.style, &self.leading, &trailing, cx.flow.is_rtl());
        for (adornment, rect) in trailing.iter().zip(&placed.trailing) {
            if adornment.part() == Some(CLEAR) {
                cx.part(CLEAR, *rect).sense(Sense::CLICK | Sense::KEEP_FOCUS).pointer_only("Escape clears the text");
            }
        }
        if self.options.multiline() {
            let inset = lines_inset(&cx.style.metrics, self.line(cx));
            placed.text = placed.text.shrink2(Vec2::new(0.0, inset.min(placed.text.height() / 2.0)));
        }
        if let Some(start) = value.or(self.empty.as_ref()) {
            let limit = self.limit.effective(self.options.multiline());
            // The bound caret goes to the text part every pass; the part places it only when it differs from the caret
            // its widget has, which this field wrote back last pass (`finish`).
            let caret = self.caret.as_mut().and_then(|caret| match caret.reborrow().get() {
                Some(Mixed::Same(at)) => Some(at),
                _ => None,
            });
            // A multi-line field's text starts at the top of its box, below the inset its first line keeps.
            let size = self.compact_mono(cx.tokens).map(|(drawn, _)| drawn).or(self.options.size);
            let options = TextOptions {
                mixed: value.is_none(),
                limit,
                caret,
                top: self.options.multiline(),
                look: self.look,
                elide: self.elide.wrap(),
                inline: self.look == FieldLook::Inline,
                size,
                ..self.options.clone()
            };
            cx.text(text_part::<C::Value>(), placed.text, &self.codec, start, &options);
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, C::Value>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let text = cx.text(&text_part::<C::Value>());
        let empty = match text.and_then(|text| text.draft.as_deref()) {
            Some(draft) => draft.is_empty(),
            None => cx.value().is_none_or(|value| self.codec.format(value).is_empty()),
        };
        // The editor reports composition in character coordinates; a composing Backspace belongs to it.
        // Only this pass's untaken intent can report, so a rerun cannot repeat the report.
        if self.reports_empty_backspace
            && cx.is_focused()
            && cx.active_part().is_none()
            && text.is_none_or(|text| !text.composing)
            && empty
            // A deletion that emptied this pass's draft is still a real text edit, not an empty-field request.
            && cx.edit_response().events.is_empty()
        {
            self.empty_backspace = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
        }
        if let Some(list) = self.drives {
            let empty = cx.value().is_none_or(|value| self.codec.format(value).is_empty());
            crate::runtime::focus::registration::drive(&cx.core.ctx, cx.core.id, list, empty);
        }
        if cx.part_activated(CLEAR).is_some()
            && let Some(empty) = self.empty.clone()
        {
            // End the live typing gesture so its old proposal cannot mask the cleared value on the next pass.
            cx.commit();
            cx.set(empty);
            // The text part showed the old text earlier in this pass: the pass runs again, so the field shows and reports
            // the empty text in the pass that took the click, not one pass later.
            crate::runtime::frame::discard_pass(&cx.core.ctx, "a search field's clear part emptied it");
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let clear = cx.part_if_declared(CLEAR).is_some().then(|| Self::clear_name(&cx.words::<words::TextWords>()));
        let trailing = self.trailing(clear, cx.env.get());
        let placed = adorn::place(cx.content_rect, cx.style, &self.leading, &trailing, cx.flow.is_rtl());
        let color = cx.resolve(&cx.style.glyph.color);
        for (adornment, rect) in self.leading.iter().chain(&trailing).zip(placed.leading.iter().chain(&placed.trailing)) {
            adornment.paint_at(ui, *rect, color, self.options.role, self.options.scale);
        }
    }

    /// The edit menu, and the completion list under the field, over what the text adapter holds.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        crate::menu::text_menu(ui, cx, &self.options);
        if self.options.complete.is_some() {
            completions::show(ui, cx, &text_part::<C::Value>(), self.options.complete_on_enter);
        }
    }

    /// The caret the user moved goes back through its binding: a caret that differs from the bound value after the
    /// pass was moved in the field, as one the app wrote differs before it.
    fn finish(mut self, mut cx: Cx<'_, Self>) -> EditResponse<C::Value> {
        let mut response = cx.edit_response();
        response.empty_backspace = self.empty_backspace;
        if let Some(out) = self.held.as_mut()
            && let Some(held) = cx.text(&text_part::<C::Value>()).and_then(|outcome| outcome.committed).and_then(|note| note.held)
        {
            **out = Some(held);
        }
        if let (Some(bind), Some(at)) = (self.caret.as_mut(), response.caret) {
            let before = bind.reborrow().read(&mut cx);
            if before != Some(Mixed::Same(at)) {
                // A caret move is no edit of the document: it names no undo step.
                let event = EditEvent::set(before.unwrap_or(Mixed::Same(at)), at, Arc::from(""), None);
                let _ = bind.reborrow().write(&mut cx, &event);
            }
        }
        response
    }
}
