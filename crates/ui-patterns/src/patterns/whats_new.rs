//! What's New: the list of a version's main new features, with an unread dot on the button that opens it.
//!
//! The app ships the entries with its release and gives them to [`WhatsNew::new`], already in the user's language. It
//! also does what Show Me and Turn On ask for. This module draws the list ([`WhatsNewDialog`]) and the buttons that
//! open it ([`WhatsNewButton`]), and keeps which entries the user has seen. It reads nothing from the network.
//!
//! One command, [`WhatsNewCommand::Open`] (`help.whatsNew`), opens the list from the title bar, the Help menu, the
//! start screen and a shortcut. The app publishes [`WhatsNew::command_state`] for it, which puts the dot on every icon
//! button bound to the command. An app without entries gets no button, a disabled command and an empty dialog that does
//! not show.
//!
//! ```ignore
//! // Before the frame: the command's state.
//! states.set(WhatsNewCommand::Open, whats_new.command_state(ctx));
//! // In the title bar's tools:
//! WhatsNewButton::new(&whats_new).show(ui);
//! // When the command fires, set `open`. Then, each pass:
//! let setting = |id: &str| settings.shown_for(id);
//! let out = WhatsNewDialog::new(&whats_new).opened(Bind::bound(&mut open)).settings(setting).show(ui);
//! if let Some(id) = out.show_me {
//!     open_feature(&id);
//! }
//! if let Some((id, on)) = out.set {
//!     settings.set_for(&id, on);
//! }
//! ```

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::buttons::{Button, IconButton, Link};
use crate::choice::{Checkbox, Switch};
use crate::contract::{Bind, CommandSet, Gap, IdSource, LeastWidth, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use crate::dialog::Dialog;
use crate::display::{Badge, EmptyFace, Picture, PictureSize, Text};
use crate::layout_components::{Row, Stack};
use crate::list::{ThumbAspect, ThumbSize};
use crate::primitives::{ContentPainterCx, PaintShape, StrokeWidth};
use crate::runtime::commands::CommandState;
use crate::runtime::env::Env;
use crate::runtime::memory::{SaveKey, key_salt, saved_value, set_saved_value};
use crate::runtime::open::{OpenRequest, request_open};
use crate::runtime::overlay::CloseReason;
use crate::runtime::words::CommonWords;
use crate::sections::{DialogRole, FooterButton, HeaderStrength, Section};
use crate::style::TypeRole;
use craft_behavior::IconId;
use craft_theme::Mode;
use craft_theme::variant::{Emphasis, Tone, Variant};
use egui::{Color32, ColorImage, Context, CornerRadius, Rangef, Ui, ViewportId};
use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fmt;
use std::panic::RefUnwindSafe;
use std::sync::Arc;

craft_ui::words! {
    /// The words of What's New. `{name}` is an entry's name; the count is of unread entries.
    pub struct WhatsNewWords {
        title: "whatsNew.title" = "What's New";
        /// The mark on an entry the user has not seen before.
        new: "whatsNew.new" = "New";
        show_me: "whatsNew.showMe" = "Show Me";
        /// The button's name for a screen reader; it starts with the visible label.
        show_me_name: template "whatsNew.showMeName" = "Show Me: {name}";
        turn_on: "whatsNew.turnOn" = "Turn On";
        /// Beside the switch of an entry whose setting is off, then on.
        off: "whatsNew.off" = "Off";
        on: "whatsNew.on" = "On";
        release_notes: "whatsNew.releaseNotes" = "Release Notes";
        show_dot: "whatsNew.showDot" = "Show a dot when there is something new";
        unread: count "whatsNew.unread" = "{n} new feature" | "{n} new features";
    }
}

/// The command that opens the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "help")]
#[non_exhaustive]
pub enum WhatsNewCommand {
    /// Opens What's New.
    #[command(label = "What's New…", icon = "bell", id = "help.whatsNew")]
    Open,
}

/// Most ids of seen entries kept: enough for the entries of several versions, so one app run beside an older copy of
/// itself does not mark the same entries unread again.
const MAX_SEEN: usize = 256;

fn seen_key() -> SaveKey {
    SaveKey::new("craft_ui.whats_new_seen")
}

fn dot_off_key() -> SaveKey {
    SaveKey::new("craft_ui.whats_new_dot_off")
}

/// Whether unread entries put a dot on the icon button: the user's setting, on until they turn it off. The dialog has a
/// check box for it; an app can show it in its own settings too. The labelled button's count does not depend on it.
pub fn dot_enabled(ctx: &Context) -> bool {
    !saved_value::<bool>(ctx, &dot_off_key())
}

/// Sets [`dot_enabled`]. It is stored with the app's settings. Call it from inside a frame: before the first one the
/// settings are not loaded, so a change holds for this run only and the stored value is not read. A call that repeats
/// the value [`dot_enabled`] gives does nothing: turning the dot on before the first frame, when it is on by default,
/// leaves the stored value to load with that frame. A change asks for a frame, for which the app publishes the
/// command's state again.
pub fn set_dot_enabled(ctx: &Context, on: bool) {
    if on == dot_enabled(ctx) {
        return;
    }
    set_saved_value(ctx, &dot_off_key(), !on);
    crate::runtime::frame::request_repaint(ctx);
}

/// An entry's picture. It is decoration: the entry's name and line say what it shows.
#[derive(Clone)]
#[non_exhaustive]
pub struct WhatsNewPicture {
    light: Art,
    dark: Option<Art>,
}

#[derive(Clone)]
enum Art {
    Svg(&'static [u8]),
    Image(Arc<ColorImage>),
    Decoded(Arc<dyn Fn() -> Arc<ColorImage> + Send + Sync + RefUnwindSafe>),
}

impl WhatsNewPicture {
    /// An SVG file built into the app.
    pub fn svg(svg: &'static [u8]) -> Self {
        WhatsNewPicture { light: Art::Svg(svg), dark: None }
    }

    /// A decoded picture. Its texture is kept under the entry's id, so an entry's picture stays the same while the app
    /// runs.
    pub fn image(image: Arc<ColorImage>) -> Self {
        WhatsNewPicture { light: Art::Image(image), dark: None }
    }

    /// The picture `decode` gives, for a long list: it is called when the entry scrolls into view, for the theme in use,
    /// and again after the texture was dropped or for another size. As with [`image`](Self::image), an entry's picture
    /// stays the same while the app runs.
    pub fn decoded(decode: impl Fn() -> Arc<ColorImage> + Send + Sync + RefUnwindSafe + 'static) -> Self {
        WhatsNewPicture { light: Art::Decoded(Arc::new(decode)), dark: None }
    }

    /// The picture for dark themes, in place of this one.
    #[must_use]
    pub fn dark(mut self, dark: WhatsNewPicture) -> Self {
        self.dark = Some(dark.light);
        self
    }

    /// Shows the picture of the entry `id`. One that is not `in_view` takes its room without asking for its image.
    fn show(&self, ui: &mut Ui, id: &str, in_view: bool) {
        let dark = Env::of(ui).view().mode() == Mode::Dark;
        let (art, in_dark) = match &self.dark {
            Some(art) if dark => (art, true),
            _ => (&self.light, false),
        };
        let key = key_salt(&("craft_ui.whats_new", id, in_dark));
        let picture = match art {
            Art::Svg(svg) => Picture::svg("", svg),
            Art::Image(image) => Picture::sized("", key, |side| reduced(image, side)),
            Art::Decoded(decode) => Picture::sized("", key, |side| reduced(&decode(), side)),
        };
        let picture = if in_view { picture } else { picture.empty_face(EmptyFace::Waiting) };
        // A picture of the interface can have the dialog's own background: the frame shows where it ends.
        let frame = |cx: &ContentPainterCx, rect| {
            cx.with_draw(|draw| {
                let line = draw.role(|colors| colors.line.frame);
                draw.stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), StrokeWidth::Thin, line);
            });
        };
        picture.extent(PictureSize::Sample(ThumbSize::Large)).aspect(ThumbAspect::new(3, 2)).over(frame).show(ui);
    }
}

/// `image` reduced to the size it is drawn at in a 3:2 slot `side` pixels wide, each pixel the average of the area it
/// covers: a texture has no mipmaps, so one drawn much smaller than it is would lose thin lines. An image that is not
/// larger stays as it is.
fn reduced(image: &ColorImage, side: usize) -> ColorImage {
    let [width, height] = image.size;
    let scale = (side as f32 / width as f32).min(side as f32 / 1.5 / height as f32);
    if !(scale > 0.0 && scale < 1.0) || image.pixels.len() != width * height {
        return image.clone();
    }
    let to = |length: usize| ((length as f32 * scale).round() as usize).max(1);
    let (across, down) = (spans(width, to(width)), spans(height, to(height)));
    let mut pixels = Vec::with_capacity(across.len() * down.len());
    for rows in &down {
        for columns in &across {
            let (mut sum, mut area) = ([0.0_f32; 4], 0.0_f32);
            for &(y, tall) in rows {
                for &(x, wide) in columns {
                    let part = tall * wide;
                    for (total, channel) in sum.iter_mut().zip(image.pixels[y * width + x].to_array()) {
                        *total += f32::from(channel) * part;
                    }
                    area += part;
                }
            }
            // The channels are premultiplied, so a transparent pixel adds nothing to the color.
            let [r, g, b, a] = sum.map(|total| (total / area).round() as u8);
            pixels.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    ColorImage::new([across.len(), down.len()], pixels)
}

/// For each of `to` equal parts of a line of `from` pixels, the pixels it covers and how much of each.
fn spans(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
    let step = from as f32 / to as f32;
    (0..to)
        .map(|part| {
            let (start, end) = (part as f32 * step, (part + 1) as f32 * step);
            let covered = |at: &usize| end.min((at + 1) as f32) - start.max(*at as f32);
            (start as usize..from.min(end.ceil() as usize)).map(|at| (at, covered(&at))).filter(|(_, share)| *share > 0.0).collect()
        })
        .collect()
}

impl fmt::Debug for WhatsNewPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WhatsNewPicture").field("dark", &self.dark.is_some()).finish_non_exhaustive()
    }
}

/// One new feature.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct WhatsNewEntry {
    id: Arc<str>,
    name: String,
    line: String,
    picture: WhatsNewPicture,
    section: Option<String>,
}

impl WhatsNewEntry {
    /// The feature `name` with one `line` about it, both in the user's language, and its `picture`. `id` is the same in
    /// every release and language: the list keeps it to know the entry was seen, and the dialog's output names the entry
    /// by it.
    pub fn new(id: impl Into<Arc<str>>, name: impl Into<String>, line: impl Into<String>, picture: WhatsNewPicture) -> Self {
        WhatsNewEntry { id: id.into(), name: name.into(), line: line.into(), picture, section: None }
    }

    /// Puts the entry under the heading `title`, in the user's language. Entries with the same heading that follow one
    /// another stand under one, so a long list keeps the entries of a section together.
    #[must_use]
    pub fn section(mut self, title: impl Into<String>) -> Self {
        self.section = Some(title.into());
        self
    }

    /// The entry's id.
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// Why [`WhatsNew`] did not take what the app gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WhatsNewError {
    /// An entry has an empty id.
    EmptyId,
    /// Two entries have this id.
    RepeatedId(Arc<str>),
    /// The release notes address is not an `https` address.
    ReleaseNotes(String),
}

impl fmt::Display for WhatsNewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WhatsNewError::EmptyId => f.write_str("a What's New entry has an empty id"),
            WhatsNewError::RepeatedId(id) => write!(f, "two What's New entries have the id {id:?}"),
            WhatsNewError::ReleaseNotes(url) => write!(f, "the release notes address is not an https address: {url:?}"),
        }
    }
}

impl std::error::Error for WhatsNewError {}

/// The entries of this version, in the order the list shows them. The default has none.
#[derive(Clone, Debug, Default)]
pub struct WhatsNew {
    entries: Vec<WhatsNewEntry>,
    release_notes: Option<String>,
}

impl WhatsNew {
    /// The list of `entries`. An empty id or an id two entries share is an error.
    pub fn new(entries: impl IntoIterator<Item = WhatsNewEntry>) -> Result<Self, WhatsNewError> {
        let entries: Vec<WhatsNewEntry> = entries.into_iter().collect();
        let mut ids = HashSet::new();
        for entry in &entries {
            if entry.id.is_empty() {
                return Err(WhatsNewError::EmptyId);
            }
            if !ids.insert(Arc::clone(&entry.id)) {
                return Err(WhatsNewError::RepeatedId(Arc::clone(&entry.id)));
            }
        }
        Ok(WhatsNew { entries, release_notes: None })
    }

    /// Adds a link to the full release notes at `url` under the list. An address that is not `https` is an error.
    pub fn release_notes(mut self, url: impl Into<String>) -> Result<Self, WhatsNewError> {
        let url = url.into();
        match url.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") && !rest.is_empty() => {
                self.release_notes = Some(url);
                Ok(self)
            }
            _ => Err(WhatsNewError::ReleaseNotes(url)),
        }
    }

    /// The entries, in order.
    pub fn entries(&self) -> &[WhatsNewEntry] {
        &self.entries
    }

    /// Whether there is nothing to show.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The ids of the entries the user has not seen, in order.
    fn unread_ids(&self, ctx: &Context) -> Vec<Arc<str>> {
        let seen: Vec<String> = saved_value(ctx, &seen_key());
        self.entries.iter().filter(|entry| !seen.iter().any(|id| **id == *entry.id)).map(|entry| Arc::clone(&entry.id)).collect()
    }

    /// How many entries the user has not seen.
    pub fn unread(&self, ctx: &Context) -> usize {
        self.unread_ids(ctx).len()
    }

    /// Marks every entry seen. The dialog does this when it shows; an app calls it in a frame of its first run, when
    /// every feature is new to the user and none is news. Before the first frame the settings are not loaded, so a call
    /// then holds for this run only: nothing is stored, and the stored ids are not read. A change asks for a frame, for
    /// which the app publishes the command's state again.
    pub fn mark_seen(&self, ctx: &Context) {
        if self.unread(ctx) == 0 {
            return;
        }
        let mut seen: Vec<String> = saved_value(ctx, &seen_key());
        seen.retain(|id| !self.entries.iter().any(|entry| *entry.id == **id));
        let room = MAX_SEEN.saturating_sub(self.entries.len());
        seen.drain(..seen.len().saturating_sub(room));
        seen.extend(self.entries.iter().map(|entry| entry.id.to_string()));
        set_saved_value(ctx, &seen_key(), seen);
        crate::runtime::frame::request_repaint(ctx);
    }

    /// The state of [`WhatsNewCommand::Open`] for the app to publish each frame: enabled while there are entries. While
    /// some are unread, its description gives their number in the language of the root scope, and it is marked with a dot
    /// when [`dot_enabled`] is on.
    ///
    /// Before the first frame the settings are not loaded, so the state has no dot, and it asks for a second frame, for
    /// which the app publishes the state again.
    pub fn command_state(&self, ctx: &Context) -> CommandState {
        let state = CommandState::new().enabled(!self.is_empty());
        if ctx.cumulative_pass_nr_for(ViewportId::ROOT) == 0 {
            if !self.is_empty() {
                crate::runtime::frame::request_repaint(ctx);
            }
            return state;
        }
        match self.told(ctx, &Env::of_root(ctx)) {
            // The hint stands with the dot off too: a memoized view that shows the labelled button's count runs again
            // when the state of the button's command changes, and by nothing else the count changes with.
            Some(unread) => state.marked(dot_enabled(ctx)).hint(unread),
            None => state,
        }
    }

    /// The number of unread entries in the words of `env`, `None` while there are none.
    fn told(&self, ctx: &Context, env: &Env) -> Option<String> {
        let unread = self.unread(ctx) as u64;
        (unread > 0).then(|| env.words::<WhatsNewWords>().unread.text(unread, &env.format().integer(unread)))
    }
}

/// A button that opens What's New by running [`WhatsNewCommand::Open`]: a bell for a title bar, or a button with text for
/// a start screen. The bell's dot is the one of the state the app publishes for the command
/// ([`WhatsNew::command_state`]). It shows nothing without entries.
#[must_use = "show the button with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct WhatsNewButton<'a> {
    whats_new: &'a WhatsNew,
    /// Shows the command's label, and the number of unread entries beside it, in place of the icon with its dot. The
    /// number shows whether or not [`dot_enabled`] is on.
    #[prop(flag)]
    labelled: bool,
}

impl<'a> WhatsNewButton<'a> {
    /// The icon button for `whats_new`.
    pub fn new(whats_new: &'a WhatsNew) -> Self {
        WhatsNewButton { whats_new, labelled: false }
    }

    /// Shows the button. The app learns of a click from the command it runs, as it does of the Help menu's row.
    pub fn show(self, ui: &mut Ui) {
        if self.whats_new.is_empty() {
            return;
        }
        if !self.labelled {
            IconButton::command(IconId::new("bell"), WhatsNewCommand::Open).show(ui);
            return;
        }
        let unread = self.whats_new.told(ui.ctx(), &Env::of(ui));
        Row::new().show(ui, |ui, _| {
            Button::command(WhatsNewCommand::Open).show(ui);
            if let Some(unread) = &unread {
                new_badge(unread.clone()).show(ui);
            }
        });
    }
}

fn new_badge(text: impl Into<crate::runtime::env::Label>) -> Badge {
    Badge::new(text).variant(Variant::look(Emphasis::Soft, Tone::Accent))
}

/// What [`WhatsNewDialog`] reports.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct WhatsNewOutput {
    /// Show Me was picked for the entry with this id: the app opens the tool, panel, dialog or setting. The dialog has
    /// closed.
    pub show_me: Option<Arc<str>>,
    /// The Turn On switch of the entry with this id was set: the app sets the entry's setting.
    pub set: Option<(Arc<str>, bool)>,
    /// Why the dialog closed in this pass.
    pub closed: Option<CloseReason>,
}

/// The answer to whether an entry has a setting, and whether that is on.
type SettingFn<'a> = Box<dyn Fn(&str) -> Option<bool> + 'a>;

/// The What's New list: for each entry its picture, its name (with a New badge the first time it is shown), its line
/// and Show Me. An entry with a setting also has a badge that says whether the setting is on and a Turn On switch. The
/// pictures have the shape 3:2 and the height of the theme's large sample (`size.thumb.sample.lg`). The list scrolls
/// when it is taller than its room; the check box for the dot and the link to the release notes stay in the footer. A
/// heading stands over the entries of a section ([`WhatsNewEntry::section`]).
///
/// It leaves the app usable behind it. Showing it marks every entry seen; the badges stay until it closes. Without
/// entries it does not show.
#[must_use = "show the dialog with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct WhatsNewDialog<'a> {
    whats_new: &'a WhatsNew,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// Gives the setting that turns an entry's feature on: `settings` gets an entry's id and returns whether its setting
    /// is on, or `None` for an entry without one.
    #[prop(boxed = "Fn(&str) -> Option<bool> + 'a")]
    settings: Option<SettingFn<'a>>,
}

/// The entries that were unread when the dialog opened, kept while it is open.
#[derive(Clone, Default)]
struct Fresh(Vec<Arc<str>>);

impl<'a> WhatsNewDialog<'a> {
    /// The dialog over `whats_new`.
    pub fn new(whats_new: &'a WhatsNew) -> Self {
        WhatsNewDialog { whats_new, open: None, settings: None }
    }

    /// Shows the dialog.
    pub fn show(self, ui: &mut Ui) -> WhatsNewOutput {
        let WhatsNewDialog { whats_new, open, settings } = self;
        if whats_new.is_empty() {
            return WhatsNewOutput::default();
        }
        let env = Env::of(ui);
        let words = env.words::<WhatsNewWords>();
        let common = env.words::<CommonWords>();
        let ctx = ui.ctx().clone();
        let close = FooterButton::new(common.close.clone(), DialogRole::Accept);
        let mut dialog = Dialog::new(words.title.clone())
            .id_source(IdSource::AutoFor(TypeId::of::<WhatsNewDialog<'static>>()))
            .automation_key("whatsNew")
            .modeless()
            // The width a page of two columns needs: a picture, and a line of text of a comfortable length beside it.
            .least_width(LeastWidth::Points(env.tokens.size.dialog.columns.round() as u16))
            .close_on_enter(true)
            .buttons([close])
            .footer(|ui, _| {
                Row::new().fill_width().gap(Gap::Section).center_line().wrap(true).show(ui, |ui, _| {
                    let before = dot_enabled(ui.ctx());
                    let mut dot = before;
                    Checkbox::new(Bind::bound(&mut dot)).label(words.show_dot.clone()).show(ui);
                    if dot != before {
                        set_dot_enabled(ui.ctx(), dot);
                    }
                    // A new tab, so the web build keeps the app and its documents open: a `Link` with a `url` replaces them.
                    if let Some(url) = &whats_new.release_notes
                        && clicked(&Link::new(words.release_notes.clone()).show(ui))
                    {
                        request_open(ui.ctx(), OpenRequest::url(url.clone(), true));
                    }
                });
            });
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        let shown = Cell::new(false);
        let out = RefCell::new(WhatsNewOutput::default());
        let result = dialog.show(ui, |ui, cx| {
            // A sizing or measuring run shows the user nothing.
            if !ui.is_sizing_pass() && crate::runtime::measure::effect(ui.ctx(), "whats_new_seen") {
                shown.set(true);
            }
            let unread = whats_new.unread_ids(ui.ctx());
            let fresh = cx.memory::<Fresh>();
            for id in unread {
                if !fresh.0.contains(&id) {
                    fresh.0.push(id);
                }
            }
            let fresh = fresh.0.clone();
            let show_all = |ui: &mut Ui, entries: &[WhatsNewEntry]| {
                Stack::new().gap(Gap::Section).fill_width().show(ui, |ui, _| {
                    for entry in entries {
                        let on = settings.as_ref().and_then(|setting| setting(&entry.id));
                        show_entry(ui, entry, fresh.contains(&entry.id), on, &words, &out);
                    }
                });
            };
            Stack::new().gap(Gap::Section).fill_width().show(ui, |ui, _| {
                for (at, entries) in whats_new.entries.chunk_by(|a, b| a.section == b.section).enumerate() {
                    let Some((first, title)) = entries.first().and_then(|first| Some((first, first.section.clone()?))) else {
                        show_all(ui, entries);
                        continue;
                    };
                    let mut section =
                        Section::fixed(title).strength(HeaderStrength::Heading).header_gap(Gap::Section).id_salt(("section", &first.id));
                    if at == 0 {
                        // The dialog's own title row ends in a rule.
                        section = section.quiet_header();
                    }
                    section.show(ui, |ui, _| show_all(ui, entries));
                }
            });
            if out.borrow().show_me.is_some() {
                cx.request_close();
            }
        });
        if shown.get() {
            whats_new.mark_seen(&ctx);
        }
        let mut out = out.into_inner();
        out.closed = result.output.closed;
        out
    }
}

/// One entry: the picture at the start edge, and beside it the name with its badges, the line and the controls.
fn show_entry(ui: &mut Ui, entry: &WhatsNewEntry, fresh: bool, setting: Option<bool>, words: &WhatsNewWords, out: &RefCell<WhatsNewOutput>) {
    // The picture starts where the row does. One out of view is not decoded; one a picture's height from it is, so it
    // is there when it scrolls in.
    let height = Env::of(ui).tokens.size.thumb.sample.lg;
    let (top, view) = (ui.cursor().min.y, ui.clip_rect().y_range().expand(height));
    let in_view = view.intersects(Rangef::new(top, top + height));
    Row::new().gap(Gap::Section).fill_width().id_salt(&entry.id).label(entry.name.clone()).show(ui, |ui, _| {
        entry.picture.show(ui, &entry.id, in_view);
        Stack::new().fill_width().show(ui, |ui, _| {
            Row::new().fill_width().wrap(true).show(ui, |ui, _| {
                Text::new(entry.name.clone()).role(TypeRole::BodyStrong).show(ui);
                if fresh {
                    new_badge(words.new.clone()).show(ui);
                }
                if let Some(on) = setting {
                    let state = if on { words.on.clone() } else { words.off.clone() };
                    Badge::new(state).variant(Variant::look(Emphasis::Soft, Tone::Neutral)).show(ui);
                }
            });
            Text::new(entry.line.clone()).show(ui);
            Row::new().gap(Gap::Item).fill_width().wrap(true).show(ui, |ui, _| {
                let name = words.show_me_name.fill(&[("name", &entry.name)]);
                if clicked(&Button::new(name).painted(words.show_me.clone()).show(ui)) {
                    out.borrow_mut().show_me = Some(Arc::clone(&entry.id));
                }
                if let Some(before) = setting {
                    let mut on = before;
                    Switch::new(Bind::bound(&mut on)).label(words.turn_on.clone()).description(entry.name.clone()).show(ui);
                    if on != before {
                        out.borrow_mut().set = Some((Arc::clone(&entry.id), on));
                    }
                }
            });
        });
    });
}
