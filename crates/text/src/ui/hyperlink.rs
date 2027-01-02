//! [`HyperlinkDialog`] (Insert › Link, Insert Hyperlink): link to a web address, an email address or a place in the
//! document (a slide, a heading, a bookmark), the text to display, a ScreenTip, and the Highlight click option.

use std::borrow::Cow;
use std::cell::RefCell;

use craft_behavior::{DisplayOrder, IconId, ItemSource, Selection};
use craft_ui::choice::{Checkbox, Radio, RadioGroup};
use craft_ui::contract::{
    Bind, FieldLayout, NoValue, Outcome, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, SideLabel, Sizing,
};
use craft_ui::dialog::{
    ButtonPlace, Dialog, DialogId, DialogOutput, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, StackDialog, dialog_id, serde_fields,
    set_serde_field,
};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::text::TextField;
use egui::{Context, Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The dialog's words, English by default.
    pub struct HyperlinkWords {
        title: "hyperlink.title" = "Insert Hyperlink";
        edit_title: "hyperlink.editTitle" = "Edit Hyperlink";
        link_to: "hyperlink.linkTo" = "Link to:";
        web_page: "hyperlink.webPage" = "Existing File or Web Page";
        place: "hyperlink.place" = "Place in This Document";
        email: "hyperlink.email" = "E-mail Address";
        text_to_display: "hyperlink.textToDisplay" = "Text to display:";
        address: "hyperlink.address" = "Address:";
        email_address: "hyperlink.emailAddress" = "E-mail address:";
        subject: "hyperlink.subject" = "Subject:";
        select_place: "hyperlink.selectPlace" = "Select a place in this document:";
        top_of_document: "hyperlink.topOfDocument" = "Top of the Document";
        screen_tip: "hyperlink.screenTip" = "ScreenTip:";
        highlight_click: "hyperlink.highlightClick" = "Highlight click";
        remove: "hyperlink.remove" = "Remove Link";
        fields: "hyperlink.fields" = "Link";
    }
}

/// Where a link goes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkTarget {
    /// A web address or file (`https://…`).
    Url(String),
    /// An email address and an optional subject, written as a `mailto:` link by the app.
    #[non_exhaustive]
    Email {
        /// The email address.
        address: String,
        /// The subject line, if any.
        subject: Option<String>,
    },
    /// The top of the document.
    Top,
    /// A place in the document: an index over the places of every group given to [`HyperlinkDialog::place_groups`],
    /// in group order; title rows are not counted (`[Headings: Intro, Method] [Bookmarks: fig1]`: fig1 is `Place(2)`).
    Place(usize),
}

impl LinkTarget {
    /// A link to the email address `address`, with the subject line `subject` if any.
    pub fn email(address: impl Into<String>, subject: Option<String>) -> Self {
        LinkTarget::Email { address: address.into(), subject }
    }
}

/// The link the dialog edits.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Hyperlink {
    /// Where the link goes.
    pub target: LinkTarget,
    /// The tooltip shown over the link.
    pub tooltip: String,
    /// Whether a click on the link highlights it.
    pub highlight_click: bool,
}

impl Hyperlink {
    /// A link to `target` with no tooltip and no highlight on click.
    pub fn new(target: LinkTarget) -> Self {
        Hyperlink { target, tooltip: String::new(), highlight_click: false }
    }

    /// The tooltip shown over the link.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = tooltip.into();
        self
    }
}

/// What the selection holds, which decides what OK does.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CurrentLink {
    /// Nothing linked: OK sets a new link (a caret at a word boundary inserts the display text).
    None,
    /// One link covers the selected text or every selected shape.
    One(Hyperlink),
    /// Several different links: OK replaces none of them until a new target is chosen.
    Mixed,
    /// A link this dialog doesn't edit (next slide, a program): kept unless a new target is chosen.
    Other,
}

/// OK's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HyperlinkAnswer {
    /// Write this link; `text` is the display text when the selection was a bare caret (insert it) or the user
    /// changed it.
    #[non_exhaustive]
    Set {
        /// The link to write.
        link: Hyperlink,
        /// The display text, when the selection was a bare caret or the user changed it.
        text: Option<String>,
    },
    /// Remove Link (only with a link to edit).
    Remove,
    /// OK changed nothing (a mixed or other link with no new target).
    Keep,
}

impl HyperlinkAnswer {
    /// Write `link`, with the display text `text` when it changed.
    pub fn set(link: Hyperlink, text: Option<String>) -> Self {
        HyperlinkAnswer::Set { link, text }
    }
}

/// What a hyperlink dialog reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct HyperlinkOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// OK's answer or Remove Link, the pass the dialog closed with one of them.
    pub answer: Option<HyperlinkAnswer>,
}

impl Outcome for HyperlinkOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Which kind of target the dialog edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Url,
    Email,
    Place,
}

/// A row of the places list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Spot {
    Top,
    /// The title row of the group at this index; a section of the list, never selected.
    Heading(usize),
    /// An index over the places of every group, in group order.
    Place(usize),
}

/// The dialog's fields.
#[derive(Clone, Debug, PartialEq)]
struct Form {
    mode: Mode,
    url: String,
    email: String,
    subject: String,
    place: Selection<Spot>,
    tooltip: String,
    highlight_click: bool,
    display: String,
}

const NEW_ADDRESS: &str = "https://";

impl Form {
    /// The fields a new link starts with, and the ones `current` fills in.
    fn of(current: &CurrentLink, text: Option<&str>) -> Form {
        let mut form = Form {
            mode: Mode::Url,
            url: NEW_ADDRESS.to_owned(),
            email: String::new(),
            subject: String::new(),
            place: Selection::default(),
            tooltip: String::new(),
            highlight_click: false,
            display: text.unwrap_or_default().to_owned(),
        };
        match current {
            CurrentLink::None => {}
            CurrentLink::Mixed | CurrentLink::Other => form.url.clear(),
            CurrentLink::One(link) => {
                form.tooltip.clone_from(&link.tooltip);
                form.highlight_click = link.highlight_click;
                match &link.target {
                    LinkTarget::Url(url) => form.url.clone_from(url),
                    LinkTarget::Email { address, subject } => {
                        form.mode = Mode::Email;
                        form.email.clone_from(address);
                        form.subject = subject.clone().unwrap_or_default();
                    }
                    LinkTarget::Top => {
                        form.mode = Mode::Place;
                        form.place = Selection::single(Spot::Top);
                    }
                    LinkTarget::Place(place) => {
                        form.mode = Mode::Place;
                        form.place = Selection::single(Spot::Place(*place));
                    }
                }
            }
        }
        form
    }

    fn place(&self) -> Option<Spot> {
        self.place.lead
    }
}

/// What the app gave the dialog and the fields it started from.
#[derive(Clone, Debug, PartialEq)]
struct Given {
    current: CurrentLink,
    text: Option<String>,
    groups: Vec<LinkPlaceGroup>,
    highlight: bool,
    seed: Form,
}

impl Given {
    fn contains_place(&self, place: usize) -> bool {
        place < self.groups.iter().map(|group| group.places.len()).sum::<usize>()
    }

    /// The target the fields name, if they name one.
    fn target(&self, form: &Form) -> Option<LinkTarget> {
        match form.mode {
            Mode::Url => Some(form.url.trim()).filter(|u| !u.is_empty() && *u != NEW_ADDRESS).map(|u| LinkTarget::Url(u.to_owned())),
            Mode::Email => Some(form.email.trim()).filter(|e| !e.is_empty()).map(|address| LinkTarget::Email {
                address: address.to_owned(),
                subject: Some(form.subject.trim()).filter(|s| !s.is_empty()).map(str::to_owned),
            }),
            Mode::Place => match form.place()? {
                Spot::Top => Some(LinkTarget::Top),
                Spot::Place(place) => self.contains_place(place).then_some(LinkTarget::Place(place)),
                // A title row is a section of the list: it is never the selection.
                Spot::Heading(_) => None,
            },
        }
    }

    /// Whether OK writes a link: always for a new link or one the dialog edits; for a link it holds as it is
    /// (several, or one it doesn't edit), only once a target differs from the seed.
    fn applies(&self, form: &Form) -> bool {
        if matches!(self.current, CurrentLink::None | CurrentLink::One(_)) {
            return true;
        }
        let seed = &self.seed;
        form.mode != seed.mode
            || match form.mode {
                Mode::Url => form.url != seed.url,
                Mode::Email => form.email != seed.email || form.subject != seed.subject,
                Mode::Place => form.place() != seed.place(),
            }
    }

    /// What OK answers; `None` while the fields name no target.
    fn answer(&self, form: &Form) -> Option<HyperlinkAnswer> {
        if !self.applies(form) {
            return Some(HyperlinkAnswer::Keep);
        }
        let link = Hyperlink { target: self.target(form)?, tooltip: form.tooltip.clone(), highlight_click: form.highlight_click };
        Some(HyperlinkAnswer::set(link, self.changed_text(form)))
    }

    /// The display text when the user typed or changed it.
    fn changed_text(&self, form: &Form) -> Option<String> {
        let original = self.text.as_deref()?;
        (form.display != original && !form.display.is_empty()).then(|| form.display.clone())
    }
}

/// The dialog's buttons: OK, Cancel, and Remove Link while a link is edited.
const OK: usize = 0;
const REMOVE: usize = 2;

/// Insert Hyperlink on the dialog stack.
///
/// - Link to: the three targets as a radio group at the left; a new link's address starts at `https://`. Address,
///   Email address, Subject, Text to display and ScreenTip are text fields.
/// - Place in This Document lists Top of the Document, then each of the [`place_groups`](Self::place_groups) as a
///   title row with its places under it, in a list (one Tab stop, the list keys, type-ahead; a title row is not
///   selectable). Top is [`LinkTarget::Top`]; the groups hold only the named places.
/// - With [`CurrentLink::Mixed`] or [`CurrentLink::Other`] the fields start empty and OK answers
///   [`HyperlinkAnswer::Keep`] until a target differs from the seed.
/// - Keys: Enter is OK unless a field owns it, Escape is Cancel. Remove Link shows while a link is edited.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::Pattern)]
pub struct HyperlinkDialog {
    key: Option<String>,
    given: Given,
    form: Form,
    open: bool,
    parts: HyperlinkParts,
    /// OK files its answer for the app instead of closing ([`held_ok`](Self::held_ok)).
    hold: bool,
    held: HeldAnswer<HyperlinkAnswer>,
}

/// One place in the document a link may go to.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LinkPlace {
    /// The place's name.
    pub name: String,
    /// How deep it is nested under its group's title; the list indents each level.
    pub level: u8,
}

impl LinkPlace {
    /// A place named `name` at nesting `level`.
    pub fn new(name: impl Into<String>, level: u8) -> Self {
        LinkPlace { name: name.into(), level }
    }
}

/// Places under a heading row in the Place in This Document list (Headings, Bookmarks).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LinkPlaceGroup {
    /// The heading row.
    pub title: Label,
    /// The group's places.
    pub places: Vec<LinkPlace>,
}

impl LinkPlaceGroup {
    /// A group of `places` under `title`.
    pub fn new(title: impl Into<Label>, places: Vec<LinkPlace>) -> Self {
        LinkPlaceGroup { title: title.into(), places }
    }
}

/// Which parts of the hyperlink dialog show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum HyperlinkParts {
    /// Every part.
    #[default]
    All,
    /// Without the ScreenTip row.
    NoScreenTip,
    /// The three targets, display text and ScreenTip, without Subject or Remove Link.
    Basic,
}

impl HyperlinkParts {
    fn screen_tip(self) -> bool {
        self != Self::NoScreenTip
    }

    fn subject(self) -> bool {
        self != Self::Basic
    }

    fn remove_link(self) -> bool {
        self != Self::Basic
    }
}

impl HyperlinkDialog {
    /// Associates the host's result, including cancellation, with this command key.
    #[must_use]
    pub fn key(mut self, key: String) -> Self {
        self.key = Some(key);
        self
    }

    /// The dialog over what the selection holds; `text` is the selected text shown in Text to display (`None` hides
    /// the field: a shape's click action).
    pub fn new(current: CurrentLink, text: Option<String>) -> Self {
        let form = Form::of(&current, text.as_deref());
        HyperlinkDialog {
            key: None,
            given: Given { current, text, groups: Vec::new(), highlight: false, seed: form.clone() },
            form,
            open: true,
            parts: HyperlinkParts::default(),
            hold: false,
            held: HeldAnswer::new(),
        }
    }

    /// The places in the document a link may go to, in groups under a heading each, after Top of the Document (which
    /// the dialog always lists, as [`LinkTarget::Top`]). [`LinkTarget::Place`] indexes the places in group order.
    #[must_use]
    pub fn place_groups(mut self, groups: Vec<LinkPlaceGroup>) -> Self {
        self.given.groups = groups;
        self
    }

    /// The place (a [`LinkTarget::Place`] index) the place list selects while the link names none, so OK is live as
    /// soon as the place mode shows: DeckCraft's first slide. Without it, nothing is selected until the user picks.
    /// Set it after [`place_groups`](Self::place_groups); a place outside them is ignored.
    #[must_use]
    pub fn starting_place(mut self, place: usize) -> Self {
        if self.form.place().is_none() && self.given.contains_place(place) {
            self.form.place = Selection::single(Spot::Place(place));
            self.given.seed.place = self.form.place.clone();
        }
        self
    }

    /// Which parts of the dialog show.
    #[must_use]
    pub fn parts(mut self, parts: HyperlinkParts) -> Self {
        self.parts = parts;
        self
    }

    /// Shows the Highlight click option.
    #[must_use]
    pub fn highlight_click(mut self, on: bool) -> Self {
        self.given.highlight = on;
        self
    }

    /// Shows the dialog.
    pub fn show(&mut self, ui: &mut Ui) -> HyperlinkOutput {
        let HyperlinkDialog { given, form, open, parts, hold, held, .. } = self;
        let env = Env::of(ui);
        let words = env.words::<HyperlinkWords>();
        let common = env.words::<CommonWords>();
        let editing = matches!(given.current, CurrentLink::One(_));
        let title = if editing { words.edit_title.clone() } else { words.title.clone() };
        let waiting = held.is_waiting();
        let refused = held.refusal().map(|(reason, answer)| (reason.clone(), answer.clone()));
        // What OK would answer with the fields as the body left them; `None` while they name no target.
        let current = RefCell::new(given.answer(form));
        let mut buttons = vec![
            FooterButton::new(common.ok.clone(), DialogRole::Accept).stays_open(*hold),
            FooterButton::new(common.cancel.clone(), DialogRole::Cancel),
        ];
        if editing && parts.remove_link() {
            buttons.push(FooterButton::new(words.remove.clone(), DialogRole::Destructive));
        }
        let dialog = Dialog::new(title)
            .button_place(ButtonPlace::Side)
            .buttons(buttons)
            .close_on_enter(true)
            .initial_focus(Initial::Default)
            .opened(Bind::bound(open))
            .refusal(|| refused.as_ref().filter(|(_, answer)| current.borrow().as_ref() == Some(answer)).map(|(reason, _)| reason.clone()))
            .settle_buttons(|_, buttons| {
                if let Some(accept) = buttons.get_mut(OK) {
                    accept.set_enabled(current.borrow().is_some() && !waiting);
                }
            });
        let given_ref = &*given;
        let parts = *parts;
        let shown = dialog.show(ui, |ui, _| {
            body(ui, given_ref, form, &words, parts);
            *current.borrow_mut() = given_ref.answer(form);
        });
        let DialogOutput { response, closed, picked, .. } = shown.output;
        // A refusal ends with the edit that changes the refused answer.
        if held.refusal().is_some_and(|(_, refused)| current.borrow().as_ref() != Some(refused)) {
            held.clear_refusal();
        }
        let confirmed = matches!(closed, Some(CloseReason::Activated | CloseReason::Enter));
        let answer = match picked {
            Some(REMOVE) if editing && parts.remove_link() && confirmed => Some(HyperlinkAnswer::Remove),
            Some(OK) if confirmed && !*hold => given.answer(form),
            _ => None,
        };
        if *hold
            && picked == Some(OK)
            && !waiting
            && let Some(filed) = given.answer(form)
        {
            held.file(filed);
        }
        HyperlinkOutput { response, closed, answer }
    }
}

fn body(ui: &mut Ui, given: &Given, form: &mut Form, words: &HyperlinkWords, parts: HyperlinkParts) {
    Row::new().show(ui, |ui, _| {
        RadioGroup::new(words.link_to.clone(), Bind::bound(&mut form.mode)).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, cx| {
                Text::new(words.link_to.clone()).show(ui);
                let options = [(Mode::Url, &words.web_page, "globe"), (Mode::Email, &words.email, "mail"), (Mode::Place, &words.place, "bookmark")];
                for (at, (mode, label, icon)) in options.into_iter().enumerate() {
                    let side = SideLabel::new().layout(FieldLayout::After).icon(IconId::new(icon));
                    cx.labelled(ui, at, label.clone(), side, Radio::new(mode));
                }
            });
        });
        Stack::new().show(ui, |ui, _| {
            FieldGroup::new(words.fields.clone()).show(ui, |ui, _| {
                if given.text.is_some() {
                    text_field(ui, "display", &words.text_to_display, &mut form.display, false);
                }
                match form.mode {
                    Mode::Url => text_field(ui, "url", &words.address, &mut form.url, true),
                    Mode::Email => {
                        text_field(ui, "email", &words.email_address, &mut form.email, true);
                        if parts.subject() {
                            text_field(ui, "subject", &words.subject, &mut form.subject, false);
                        }
                    }
                    Mode::Place => place_list(ui, given, form, words),
                }
                if parts.screen_tip() {
                    text_field(ui, "tip", &words.screen_tip, &mut form.tooltip, false);
                }
            });
            if given.highlight {
                Checkbox::new(Bind::bound(&mut form.highlight_click)).label(words.highlight_click.clone()).show(ui);
            }
        });
    });
}

/// A labelled text field; `default_stop` marks the field the dialog opens on: the address of the link's kind.
fn text_field(ui: &mut Ui, salt: &'static str, label: &Label, value: &mut String, default_stop: bool) {
    Field::new(label.clone()).id_salt(salt).show(ui, |ui, _| {
        let field = TextField::new(label.clone(), Bind::bound(value));
        if default_stop { field.default_stop().select_on_focus() } else { field }.show(ui);
    });
}

/// The rows of the places list: Top of the Document, then each group's title row and its places. A place's index
/// counts places only, across the groups in order, so it is the one [`LinkTarget::Place`] carries.
struct PlaceSpots<'a> {
    spots: Vec<Spot>,
    places: Vec<&'a LinkPlace>,
    top: &'a str,
}

impl<'a> PlaceSpots<'a> {
    fn new(given: &'a Given, words: &'a HyperlinkWords) -> Self {
        let mut spots = vec![Spot::Top];
        let mut places = Vec::new();
        for (at, group) in given.groups.iter().enumerate() {
            spots.push(Spot::Heading(at));
            for place in &group.places {
                spots.push(Spot::Place(places.len()));
                places.push(place);
            }
        }
        PlaceSpots { spots, places, top: words.top_of_document.as_str() }
    }
}

impl DisplayOrder<Spot> for PlaceSpots<'_> {
    fn len(&self) -> usize {
        self.spots.len()
    }

    fn key(&self, at: usize) -> Spot {
        self.spots.get(at).copied().unwrap_or(Spot::Top)
    }

    fn is_section(&self, at: usize) -> bool {
        matches!(self.spots.get(at), Some(Spot::Heading(_)))
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        match self.spots.get(at)? {
            Spot::Top => Some(Cow::Borrowed(self.top)),
            Spot::Place(place) => self.places.get(*place).map(|place| Cow::Borrowed(place.name.as_str())),
            Spot::Heading(_) => None,
        }
    }
}

impl ItemSource<Spot> for PlaceSpots<'_> {}

fn place_list(ui: &mut Ui, given: &Given, form: &mut Form, words: &HyperlinkWords) {
    Text::new(words.select_place.clone()).show(ui);
    let source = PlaceSpots::new(given, words);
    List::new(words.select_place.clone())
        .select(SelectMode::Single)
        .type_ahead(true)
        .sizing(Sizing::Content)
        .natural_height(true)
        .selection(Bind::bound(&mut form.place))
        .show_items(ui, &source, &mut |spot, _| match spot {
            Spot::Top => ListRow::new(words.top_of_document.clone()),
            // The spots are built from `given.groups`, so each index names an entry.
            Spot::Heading(group) => ListRow::new(given.groups[*group].title.clone()).heading(),
            // A place sits one step under its group's title row, and `level` steps more.
            Spot::Place(place) => {
                let place = source.places[*place];
                ListRow::new(place.name.clone()).depth(usize::from(place.level) + 1)
            }
        });
}

impl HyperlinkDialog {
    /// OK files its answer for the app to accept or refuse before the dialog closes. The dialog runs on the dialog
    /// stack, which finishes it once the app accepted the answer.
    #[must_use]
    pub fn held_ok(mut self) -> Self {
        self.hold = true;
        self
    }

    /// The answer OK filed, once, for the app to judge.
    pub fn take_ok(&mut self) -> Option<HyperlinkAnswer> {
        self.held.take()
    }

    /// The app's answer to the filed answer: `Ok` closes the dialog with it, `Err` shows the reason and enables OK.
    pub fn answer_ok(&mut self, answer: Result<(), Label>) {
        self.held.answer(answer);
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
enum JsonTop {
    #[serde(rename = "top")]
    Top,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum JsonPlace {
    Top(JsonTop),
    Index(usize),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct JsonFields {
    mode: Mode,
    url: String,
    email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    place: Option<JsonPlace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tip: Option<String>,
    display: String,
    highlight_click: bool,
}

impl HyperlinkDialog {
    fn fields(&self) -> JsonFields {
        JsonFields {
            mode: self.form.mode,
            url: self.form.url.clone(),
            email: self.form.email.clone(),
            subject: self.parts.subject().then(|| self.form.subject.clone()),
            place: match self.form.place() {
                Some(Spot::Top) => Some(JsonPlace::Top(JsonTop::Top)),
                Some(Spot::Place(at)) => Some(JsonPlace::Index(at)),
                _ => None,
            },
            tip: self.parts.screen_tip().then(|| self.form.tooltip.clone()),
            display: self.form.display.clone(),
            highlight_click: self.form.highlight_click,
        }
    }
}

impl StackDialog for HyperlinkDialog {
    type Result = HyperlinkAnswer;

    fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// The dialog's visible fields for automation.
    fn json_fields(&self) -> Option<serde_json::Value> {
        serde_fields(&self.fields())
    }

    /// Sets a visible field, refusing hidden fields and place indices outside the document.
    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        let mut fields = self.fields();
        set_serde_field(&mut fields, field, value.clone())?;
        if matches!(fields.place.as_ref(), Some(JsonPlace::Index(at)) if !self.given.contains_place(*at))
            || (self.parts.subject() && fields.subject.is_none())
            || (self.parts.screen_tip() && fields.tip.is_none())
        {
            return Err(FieldRefusal::Rejects(&value).message(field));
        }
        self.form.mode = fields.mode;
        self.form.url = fields.url;
        self.form.email = fields.email;
        if let Some(subject) = fields.subject {
            self.form.subject = subject;
        }
        self.form.place = match fields.place {
            Some(JsonPlace::Top(_)) => Selection::single(Spot::Top),
            Some(JsonPlace::Index(at)) => Selection::single(Spot::Place(at)),
            None => Selection::default(),
        };
        if let Some(tip) = fields.tip {
            self.form.tooltip = tip;
        }
        self.form.display = fields.display;
        self.form.highlight_click = fields.highlight_click;
        self.held.clear_refusal();
        Ok(())
    }

    /// Sets the fields in turn, each over the values the ones before it left. A refusal puts back the values as they
    /// were before the first, and with them the app's reason for refusing the held OK, when it shows one.
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        let before = (self.form.clone(), self.held.clone());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.form, self.held) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }

    fn id(&self) -> DialogId {
        dialog_id("hyperlink")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<HyperlinkAnswer>> {
        if let Some(answer) = self.held.finish() {
            return Some(DialogResult::Ok(answer));
        }
        let shown = HyperlinkDialog::show(self, ui);
        shown.closed?;
        Some(shown.answer.map_or(DialogResult::Cancel, DialogResult::Ok))
    }

    fn confirms_accepted(&self) -> bool {
        true
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    /// Answers OK as the button does. A held dialog files the answer for the app and answers none; once the app
    /// accepted it, this answers it.
    fn confirm(&mut self, _: &Context) -> Option<HyperlinkAnswer> {
        if self.held.is_accepted() {
            return self.held.finish();
        }
        if self.held.is_waiting() {
            return None;
        }
        let answer = self.given.answer(&self.form)?;
        if self.hold {
            self.held.file(answer);
            return None;
        }
        Some(answer)
    }
}
