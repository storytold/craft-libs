//! The Marker dialog: the draft it edits, its result and the dialog itself.

use craft_behavior::IconId;
use craft_theme::variant::Tone;
use craft_ui::buttons::IconButton;
use craft_ui::choice::{Checkbox, Radio, RadioGroup, Swatch};
use craft_ui::contract::{Bind, Props, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::{Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::patterns::form_dialogs::{FormDialog, FormReset};
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::open::{OpenRequest, request_open};
use craft_ui::sections::{DialogRole, FooterButton, GroupBox};
use craft_ui::text::TextField;
use egui::{Color32, Ui};

use std::sync::Arc;

use craft_ui::runtime::env::Label;

use super::MarkerWords;
use crate::interchange::MarkerKind;
use crate::markers::{Marker, MarkerColor, MarkerId, Srgb8};
use crate::time::Tick;
use crate::timecode::{TimeFormat, format_time};
use crate::ui::{LabelPalette, TimecodeField, TimelineWords, label_palette};

/// The Comments field's height in lines (EffectCraft `markers_ui.rs:151`).
const COMMENT_ROWS: usize = 3;
/// The Review's Notes field's height in lines: FilmCraft's Notes box, about 120 px tall. The box keeps that height and
/// scrolls longer notes, so the dialog does not grow with them.
const NOTE_ROWS: usize = 7;
/// The sixteen label colours. In the colour group's one index space label `n` is member `n` and custom swatch `k` is
/// member `LABELS + k`.
const LABELS: u8 = 16;

/// The Type choices, each with its key part; `FlashCue` is no choice.
const KINDS: [(MarkerKind, &str); 4] = [
    (MarkerKind::Comment, "comment"),
    (MarkerKind::Chapter, "chapter"),
    (MarkerKind::Segmentation, "segmentation"),
    (MarkerKind::WebLink, "webLink"),
];

/// The rule that turns a URL field's text into the address Open Link opens.
type LinkRule = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The marker as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkerDraft {
    /// The marker's name.
    pub name: String,
    /// The marker's comment.
    pub comment: String,
    /// The marker's start time.
    pub start: Tick,
    /// The marker's duration; zero for a point marker.
    pub duration: Tick,
    /// The marker's colour label.
    pub color: MarkerColor,
    /// The marker's author.
    pub author: String,
    /// The marker's type.
    pub kind: MarkerKind,
    /// The marker's web address.
    pub url: String,
    /// Whether the marker is a range; off saves a duration of zero.
    pub range: bool,
    /// A colour of the marker's own, in place of its label's.
    pub custom: Option<Srgb8>,
}

/// Which fields the Marker dialog shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MarkerFields {
    /// Name, time, duration, comments and the label colours.
    #[default]
    Basic,
    /// Basic plus Author, Range, Type, URL with Open Link, custom swatches, the owner line and the start time in the
    /// title: one arrangement.
    Review,
}

/// What the Marker dialog answers with.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkerDialogResult {
    /// The marker the dialog edited.
    pub marker: MarkerId,
    /// What the user chose.
    pub action: MarkerDialogAction,
}

/// OK with the edited values, Delete, or Previous / Next (Premiere's: the edits are kept and the app opens the
/// dialog again on the neighbouring marker).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarkerDialogAction {
    /// OK: keep the edited values.
    Save(MarkerDraft),
    /// Remove the marker.
    Delete,
    /// Keep the edits and open the dialog on the previous marker.
    SaveAndPrevious(MarkerDraft),
    /// Keep the edits and open the dialog on the next marker.
    SaveAndNext(MarkerDraft),
}

/// Premiere's Marker dialog on the dialog host: Name, Time and Duration (timecode fields), Comments (multi-line),
/// Marker Color (the label swatches, one radio group), Delete, Previous and Next, and OK / Cancel. Enter in a
/// single-line field is OK; Escape is Cancel; Tab walks the fields in the order they show. While the Time or Duration
/// field holds text that is not a time, OK is off and Previous and Next keep the dialog open on its marker, the text
/// still in the field. Result: a [`MarkerDialogResult`].
///
/// With [`MarkerFields::Review`] it shows FilmCraft's arrangement: Done for OK, Previous, Next and Delete in that order,
/// the Name field focused on opening, the start time in the title, the owner line, Name,
/// Author, Time with the range check box and the duration on its row (off saves a duration of zero and keeps the
/// duration shown; checked on a point marker it starts one frame long), Notes, and a framed Options group: the colour
/// swatches with the custom ones after the labels and Add Color under them, then the four types, the Web Link row
/// holding the URL and Open Link (enabled where the [`link_rule`](Self::link_rule) gives an address; a non-empty URL it
/// refuses shows the invalid-address line).
/// Untouched, the draft keeps the marker's own start and duration ticks.
#[derive(Clone, craft_ui::contract::Pattern)]
pub struct MarkerDialog {
    id: MarkerId,
    draft: MarkerDraft,
    format: TimeFormat,
    fields: MarkerFields,
    custom_colors: Vec<(Label, Srgb8)>,
    owner: Option<Label>,
    neighbours: (bool, bool),
    link_rule: Option<LinkRule>,
    error: Option<Label>,
    automation_key: Option<Arc<str>>,
    add_color: bool,
    reset: FormReset<MarkerDraft>,
}

// The link rule is a closure: two dialogs hold the same rule when they hold the same `Arc`.
impl PartialEq for MarkerDialog {
    fn eq(&self, other: &Self) -> bool {
        let same_rule = match (&self.link_rule, &other.link_rule) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same_rule
            && self.id == other.id
            && self.draft == other.draft
            && self.format == other.format
            && self.fields == other.fields
            && self.custom_colors == other.custom_colors
            && self.owner == other.owner
            && self.neighbours == other.neighbours
            && self.error == other.error
            && self.automation_key == other.automation_key
            && self.add_color == other.add_color
            && self.reset.opening() == other.reset.opening()
    }
}

impl MarkerDialog {
    /// A dialog editing `marker`, with times shown in `format`.
    pub fn new(marker: &Marker, format: TimeFormat) -> Self {
        let draft = MarkerDraft {
            name: marker.name.clone(),
            comment: marker.comment.clone(),
            start: marker.start,
            duration: marker.duration,
            color: marker.color,
            author: String::new(),
            kind: MarkerKind::default(),
            url: String::new(),
            range: marker.is_range(),
            custom: marker.custom,
        };
        MarkerDialog {
            id: marker.id,
            reset: FormReset::new(draft.clone()),
            draft,
            format,
            fields: MarkerFields::Basic,
            custom_colors: Vec::new(),
            owner: None,
            neighbours: (true, true),
            link_rule: None,
            error: None,
            automation_key: None,
            add_color: false,
        }
    }

    /// Which fields the dialog shows.
    pub fn fields(mut self, fields: MarkerFields) -> Self {
        self.fields = fields;
        self
    }

    /// The draft the dialog starts from.
    pub fn draft(mut self, draft: MarkerDraft) -> Self {
        self.reset = FormReset::new(draft.clone());
        self.draft = draft;
        self
    }

    /// The custom swatches the Review fields offer, each named.
    pub fn custom_colors(mut self, colors: Vec<(Label, Srgb8)>) -> Self {
        self.custom_colors = colors;
        self
    }

    /// The owner line of the Review fields.
    pub fn owner(mut self, owner: Label) -> Self {
        self.owner = Some(owner);
        self
    }

    /// Whether Previous and Next have a marker to go to.
    pub fn neighbours(mut self, previous: bool, next: bool) -> Self {
        self.neighbours = (previous, next);
        self
    }

    /// The rule that turns the URL field's text into the address Open Link opens; `None` is an invalid address.
    pub fn link_rule(mut self, rule: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        self.link_rule = Some(Arc::new(rule));
        self
    }

    /// An error shown on the first pass.
    pub fn error(mut self, error: Label) -> Self {
        self.error = Some(error);
        self
    }

    /// The key of the dialog's form and the prefix of its fields' keys; OK is `<key>.apply`, the footer's other buttons
    /// `<key>.cancel`, `.delete`, `.previous` and `.next`.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Sets or clears the error line on the dialog held on the stack, as a link failure does.
    pub fn set_error(&mut self, error: Option<Label>) {
        self.error = error;
    }

    /// Whether Add Color was pressed since the last call.
    pub fn take_add_color(&mut self) -> bool {
        std::mem::take(&mut self.add_color)
    }

    /// Chooses `color` as the marker's custom colour; a colour the swatches lack joins them, named by its hex.
    pub fn choose_custom(&mut self, color: Srgb8) {
        if !self.custom_colors.iter().any(|(_, listed)| *listed == color) {
            self.custom_colors.push((Label::from(hex(color)), color));
        }
        self.draft.custom = Some(color);
    }

    /// The draft as the dialog holds it now.
    pub fn draft_value(&self) -> &MarkerDraft {
        &self.draft
    }

    /// The key of the dialog's part `part`; none without a dialog key.
    fn key(&self, part: &str) -> Option<Arc<str>> {
        self.automation_key.as_deref().map(|key| part_key(key, part))
    }

    /// The draft as it is saved: with the Review fields a range that is off lasts nothing; the Basic fields have no
    /// Range box, so the duration says whether it is a range.
    fn saved(&self, mut draft: MarkerDraft) -> MarkerDraft {
        match self.fields {
            MarkerFields::Review if !draft.range => draft.duration = Tick::ZERO,
            MarkerFields::Review => {}
            MarkerFields::Basic => draft.range = draft.duration > Tick::ZERO,
        }
        draft
    }
}

/// `component` keyed `key` when there is one.
fn keyed<P: Props>(component: P, key: Option<Arc<str>>) -> P {
    match key {
        Some(key) => component.automation_key(key),
        None => component,
    }
}

/// `color` as `#RRGGBB`.
fn hex([r, g, b]: Srgb8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// The colour group's member of the draft's colour: its custom swatch when one matches, else its label.
fn chosen_member(draft: &MarkerDraft, customs: &[(Label, Srgb8)]) -> u16 {
    draft
        .custom
        .and_then(|color| customs.iter().position(|(_, listed)| *listed == color))
        .and_then(|k| u16::try_from(k).ok())
        .map_or(u16::from(draft.color.0), |k| u16::from(LABELS) + k)
}

/// Sets the draft's colour from the colour group's `member`: a label clears the custom colour, a custom swatch sets it
/// and keeps the label.
fn choose_member(draft: &mut MarkerDraft, customs: &[(Label, Srgb8)], member: u16) {
    match member.checked_sub(u16::from(LABELS)) {
        None => {
            draft.color = MarkerColor(u8::try_from(member).unwrap_or_default());
            draft.custom = None;
        }
        Some(k) => {
            if let Some((_, color)) = customs.get(usize::from(k)) {
                draft.custom = Some(*color);
            }
        }
    }
}

/// The footer buttons beyond OK and Cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extra {
    Delete,
    Previous,
    Next,
}

impl StackDialog for MarkerDialog {
    type Result = MarkerDialogResult;

    fn id(&self) -> DialogId {
        dialog_id("timeline-marker")
    }

    /// The automation key the host gave the dialog, so the dialog host lists it under that key.
    fn key(&self) -> Option<&str> {
        self.automation_key.as_deref()
    }

    // effectcraft: crates/ui-egui/src/panels/markers_ui.rs:124 `dialog`, `:47` `MarkerDraft`; layout as Premiere's
    // Marker dialog.
    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<Self::Result>> {
        let env = Env::of(ui);
        let words = env.words::<MarkerWords>();
        let format = self.format;
        let review = self.fields == MarkerFields::Review;
        let (previous, next) = self.neighbours;
        // The Basic fields keep Delete first, then Previous and Next; the Review's footer reads Previous, Next, Delete.
        let extras = if review {
            [
                (Extra::Previous, &words.previous, "previous", previous),
                (Extra::Next, &words.next, "next", next),
                (Extra::Delete, &words.delete, "delete", true),
            ]
        } else {
            [
                (Extra::Delete, &words.delete, "delete", true),
                (Extra::Previous, &words.previous, "previous", previous),
                (Extra::Next, &words.next, "next", next),
            ]
        };
        let title = if review { Label::from(words.title_at.fill(&[("time", &format_time(self.draft.start, &format))])) } else { words.title.clone() };
        let fields = FieldKeys {
            name: self.key("name"),
            author: self.key("author"),
            time: self.key("time"),
            duration: self.key("duration"),
            comment: self.key("comment"),
            range: self.key("range"),
            kind: self.key("kind"),
            kinds: KINDS.map(|(_, part)| self.key(&format!("kind.{part}"))),
            url: self.key("url"),
            open_link: self.key("openLink"),
            add_color: self.key("addColor"),
        };
        // Preset keys use the English label names, so a key stays the same in every language.
        let english = TimelineWords::default();
        let presets: Vec<Option<Arc<str>>> = (0..LABELS).map(|n| self.key(&format!("preset.{}", english.label_name(MarkerColor(n))))).collect();
        let customs: Vec<Option<Arc<str>>> = self.custom_colors.iter().map(|(_, color)| self.key(&format!("custom.{}", hex(*color)))).collect();
        // The Review's buttons stand in a column beside the form, and across its foot in a window too narrow for two
        // columns, so the form keeps the width its rows need, as FilmCraft stacks the dialog there.
        let narrow = review && ui.ctx().content_rect().width() < env.tokens.size.dialog.columns;
        let place = if narrow { ButtonPlace::Foot } else { ButtonPlace::Side };
        let mut dialog = FormDialog::new(title, Bind::bound(&mut self.draft))
            .hosted_reset(&mut self.reset)
            .ok_key("apply")
            .outer_gesture(true)
            // A row of the buttons reads Done, Cancel, then the Review's own buttons in their order, as FilmCraft's.
            .extra_buttons(extras.iter().zip(2u8..).map(|((_, label, part, enabled), place)| {
                FooterButton::new((*label).clone(), DialogRole::Other).key(*part).enabled(*enabled).stays_open(true).start_place(place)
            }))
            .button_places(0, 1)
            .shaped(move |dialog| dialog.button_place(place));
        if review {
            // The Review answers Done, and opens to have its marker named: its Name field takes the focus whatever the
            // root's `DialogFocus` says, and keeps Done accented in a footer at the start edge, as FilmCraft draws it. The
            // Basic fields keep the dialog's OK and its focus.
            dialog = dialog.ok_label(words.done.clone()).opens_on_field(true).accent_ok(true);
        }
        if let Some(key) = &self.automation_key {
            dialog = dialog.automation_key(Arc::clone(key));
        }
        let (custom_colors, owner, error, link_rule) = (&self.custom_colors, &self.owner, &self.error, &self.link_rule);
        let mut add_color = false;
        // A time or duration field holding text that is not a time: OK is off, and Previous and Next keep the dialog.
        let mut unparsed = false;
        let shown = dialog.show(ui, |ui, form, draft| {
            unparsed = false;
            let timeline_words = Env::of(ui).words::<TimelineWords>();
            let palette = label_palette(&form.env);
            let swatches = Swatches { palette: &palette, words: &timeline_words, presets: &presets, customs: &customs, custom_colors };
            FieldGroup::new(words.title.clone()).show(ui, |ui, _| {
                if let Some(owner) = owner.as_ref().filter(|_| review) {
                    Text::new(owner.clone()).shade(Shade::Muted).show(ui);
                }
                Field::new(words.name.clone()).show(ui, |ui, _| {
                    keyed(TextField::new(words.name.clone(), Bind::bound(&mut draft.name)), fields.name.clone()).show(ui);
                });
                if review {
                    // No cap on the author: the host's save refuses one too long, and the dialog stays on the
                    // marker with the refusal.
                    Field::new(words.author.clone()).show(ui, |ui, _| {
                        keyed(TextField::new(words.author.clone(), Bind::bound(&mut draft.author)).limit(None), fields.author.clone()).show(ui);
                    });
                    // The Review's time row: the start, then the range check box and the duration it enables. In a
                    // narrow form the range and duration wrap under the start, so Time stays beside its field as the
                    // other labels do.
                    Field::new(words.time.clone()).show(ui, |ui, _| {
                        Row::new().wrap(true).show(ui, |ui, _| {
                            let time =
                                keyed(TimecodeField::new(words.time.clone(), Bind::bound(&mut draft.start), format), fields.time.clone()).show(ui);
                            unparsed |= time.error.is_some();
                            Row::new().show(ui, |ui, _| {
                                // Checking the range on a point marker makes it one frame long at the format's rate;
                                // unchecking keeps the duration, so checking again gives it back.
                                let range =
                                    keyed(Checkbox::new(Bind::bound(&mut draft.range)).label(words.range.clone()), fields.range.clone()).show(ui);
                                if range.events.committed() == Some(&true) && draft.duration <= Tick::ZERO {
                                    draft.duration = format.rate.frame_duration();
                                }
                                let field = TimecodeField::new(words.duration.clone(), Bind::bound(&mut draft.duration), format).enabled(draft.range);
                                unparsed |= keyed(field, fields.duration.clone()).show(ui).error.is_some();
                            });
                        });
                    });
                    Field::new(words.notes.clone()).show(ui, |ui, _| {
                        keyed(
                            TextField::new(words.notes.clone(), Bind::bound(&mut draft.comment)).lines(NOTE_ROWS).max_lines(NOTE_ROWS),
                            fields.comment.clone(),
                        )
                        .show(ui);
                    });
                    GroupBox::new(words.options.clone(), None).show(ui, |ui, _| {
                        Text::new(words.color_caption.clone()).show(ui);
                        swatches.show(ui, &words.color_caption, draft, true);
                        Row::new().wrap(true).show(ui, |ui, _| {
                            if clicked(&keyed(IconButton::new(IconId::new("plus")).label(words.add_color.clone()), fields.add_color.clone()).show(ui))
                            {
                                add_color = true;
                            }
                        });
                        // The group holds the type, so its rows read the type it had when the pass began.
                        let chosen = draft.kind;
                        keyed(RadioGroup::new(words.kind.clone(), Bind::bound(&mut draft.kind)), fields.kind.clone()).show(ui, |ui, _| {
                            let names = [&words.kind_comment, &words.kind_chapter, &words.kind_segmentation, &words.kind_web_link];
                            for (((kind, _), name), key) in KINDS.into_iter().zip(names).zip(fields.kinds.iter()) {
                                // Only a Web Link marker has an address to edit and open, on its type's row.
                                if kind != MarkerKind::WebLink || chosen != MarkerKind::WebLink {
                                    let _ = keyed(Radio::new(kind).label(name.clone()), key.clone()).show(ui);
                                    continue;
                                }
                                let address = link_rule.as_ref().and_then(|rule| rule(draft.url.as_str()));
                                Row::new().fill_width().show(ui, |ui, _| {
                                    let _ = keyed(Radio::new(kind).label(name.clone()), key.clone()).show(ui);
                                    keyed(TextField::new(words.url.clone(), Bind::bound(&mut draft.url)), fields.url.clone()).show(ui);
                                    // A click arrives in the pass that has the frame's input only, so the request is
                                    // queued once.
                                    let open = IconButton::new(IconId::new("open")).label(words.open_link.clone()).enabled(address.is_some());
                                    if clicked(&keyed(open, fields.open_link.clone()).show(ui))
                                        && let Some(url) = address.clone()
                                    {
                                        request_open(ui.ctx(), OpenRequest::url(url, true));
                                    }
                                });
                                if address.is_none() && !draft.url.trim().is_empty() {
                                    Text::new(words.invalid_url.clone()).tone(Tone::Bad).show(ui);
                                }
                            }
                        });
                    });
                } else {
                    Field::new(words.time.clone()).show(ui, |ui, _| {
                        let time = keyed(TimecodeField::new(words.time.clone(), Bind::bound(&mut draft.start), format), fields.time.clone()).show(ui);
                        unparsed |= time.error.is_some();
                    });
                    Field::new(words.duration.clone()).show(ui, |ui, _| {
                        let field = TimecodeField::new(words.duration.clone(), Bind::bound(&mut draft.duration), format);
                        unparsed |= keyed(field, fields.duration.clone()).show(ui).error.is_some();
                    });
                    Field::new(words.comment.clone()).show(ui, |ui, _| {
                        keyed(TextField::new(words.comment.clone(), Bind::bound(&mut draft.comment)).lines(COMMENT_ROWS), fields.comment.clone())
                            .show(ui);
                    });
                    Field::new(words.color.clone()).show(ui, |ui, _| swatches.show(ui, &words.color, draft, false));
                }
                if let Some(error) = error {
                    Text::new(error.clone()).tone(Tone::Bad).show(ui);
                }
            });
            !unparsed
        });
        if add_color {
            self.add_color = true;
        }
        let answer = |action| Some(DialogResult::Ok(MarkerDialogResult { marker: self.id, action }));
        if let Some((extra, ..)) = shown.picked.and_then(|at| extras.get(at.checked_sub(2)?)) {
            return match extra {
                Extra::Delete => answer(MarkerDialogAction::Delete),
                Extra::Previous | Extra::Next if unparsed => None,
                Extra::Previous => answer(MarkerDialogAction::SaveAndPrevious(self.saved(self.draft.clone()))),
                Extra::Next => answer(MarkerDialogAction::SaveAndNext(self.saved(self.draft.clone()))),
            };
        }
        match (shown.accepted, shown.closed) {
            (Some(draft), _) => answer(MarkerDialogAction::Save(self.saved(draft))),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn can_reset(&self) -> bool {
        self.reset.can_reset(&self.draft)
    }

    fn reset(&mut self, ctx: &egui::Context) -> bool {
        self.reset.reset(ctx, &mut self.draft)
    }
}

/// The colour swatches of one pass: the label colours, then with the Review fields the custom ones.
struct Swatches<'s> {
    palette: &'s LabelPalette,
    words: &'s TimelineWords,
    presets: &'s [Option<Arc<str>>],
    customs: &'s [Option<Arc<str>>],
    custom_colors: &'s [(Label, Srgb8)],
}

impl Swatches<'_> {
    /// The swatches as one radio group named `name`, choosing the draft's colour. With the Review fields they are a
    /// palette's square wells, not the app's lone colour button, wrap to the room, and the custom swatches follow the
    /// labels; the Basic fields keep the swatches' own look on one row.
    fn show(&self, ui: &mut Ui, name: &Label, draft: &mut MarkerDraft, review: bool) {
        let before = chosen_member(draft, self.custom_colors);
        let mut chosen = before;
        RadioGroup::new(name.clone(), Bind::bound(&mut chosen)).show(ui, |ui, _| {
            Row::new().wrap(review).show(ui, |ui, _| {
                for n in 0..LABELS {
                    let Some(&color) = self.palette.0.get(usize::from(n)) else { continue };
                    let swatch = Swatch::new(self.words.label_name(MarkerColor(n)).to_owned(), srgba(color));
                    let swatch = if review { swatch.cell().well() } else { swatch };
                    keyed(swatch, self.presets.get(usize::from(n)).cloned().flatten()).member(u16::from(n)).show(ui);
                }
                if review {
                    for (k, ((name, [r, g, b]), key)) in self.custom_colors.iter().zip(self.customs).enumerate() {
                        let member = u16::from(LABELS).saturating_add(u16::try_from(k).unwrap_or(u16::MAX));
                        let swatch = Swatch::new(name.clone(), srgba(Color32::from_rgb(*r, *g, *b))).cell().well();
                        keyed(swatch, key.clone()).member(member).show(ui);
                    }
                }
            });
        });
        // Only a pick changes the colour, so a custom colour the swatches lack stays until one is picked.
        if chosen != before {
            choose_member(draft, self.custom_colors, chosen);
        }
    }
}

/// The keys of the dialog's fields for one pass; each none without a dialog key.
struct FieldKeys {
    name: Option<Arc<str>>,
    author: Option<Arc<str>>,
    time: Option<Arc<str>>,
    duration: Option<Arc<str>>,
    comment: Option<Arc<str>>,
    range: Option<Arc<str>>,
    kind: Option<Arc<str>>,
    kinds: [Option<Arc<str>>; 4],
    url: Option<Arc<str>>,
    open_link: Option<Arc<str>>,
    add_color: Option<Arc<str>>,
}

/// `color` as the theme's colour type.
fn srgba(color: Color32) -> craft_theme::Srgba {
    let channel = |value: u8| f32::from(value) / 255.0;
    craft_theme::Srgba { r: channel(color.r()), g: channel(color.g()), b: channel(color.b()), a: channel(color.a()) }
}
