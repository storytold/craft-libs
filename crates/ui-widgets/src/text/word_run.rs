//! `WordRun`: a wrapping run of pickable words in one Tab stop.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Role, SetPosition, Styled as _,
};
use crate::primitives::{PaintShape, Span, TextRun};
use crate::runtime::env::Label;
use crate::runtime::focus::KeyUse;
use crate::style::{ComponentStyle, Flags, FocusLook, StyleColor, StyleCx, TextLook, TypeRole, UiTokens};
use craft_behavior::nav::step;
use craft_behavior::{Flow, Metrics, NavMove, NavOutline, NavShape, NavState, NavStep, PartKey, PartRef, Proposal, Roving, Sense, Value};
use craft_theme::{Rgba, Stateful, States};
use egui::{CornerRadius, Rect, Response, Vec2, pos2, vec2};
use std::ops::Deref;
use std::sync::Arc;

/// A word of the run: its text on its fill.
const WORD: PartKey = PartKey::new("word");

/// A picked span of words by key across every run of one text. Keys must be unique and increase in reading order.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct WordRange<K> {
    /// The word the pick started at.
    pub anchor: K,
    /// The word the pick was extended to.
    pub end: K,
}

impl<K> WordRange<K> {
    /// A range with the given anchor and end.
    pub const fn new(anchor: K, end: K) -> Self {
        Self { anchor, end }
    }
}

impl<K: Ord + Clone> WordRange<K> {
    /// A range of the one word `key`.
    pub fn one(key: K) -> Self {
        Self { anchor: key.clone(), end: key }
    }

    /// The first word of the range in key order.
    pub fn first(&self) -> &K {
        std::cmp::min(&self.anchor, &self.end)
    }

    /// The last word of the range in key order.
    pub fn last(&self) -> &K {
        std::cmp::max(&self.anchor, &self.end)
    }

    /// Whether `key` is in the range.
    pub fn contains(&self, key: &K) -> bool {
        self.first() <= key && key <= self.last()
    }
}

/// How a word of a `WordRun` shows.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordState {
    /// Plain.
    #[default]
    Normal,
    /// Struck through, in the faint text colour.
    Struck,
    /// Underlined.
    Underlined,
    /// A search match, on the match fill under the range's selection fill.
    Match,
}

/// A word of a `WordRun`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunWord<K> {
    /// What the word is picked as.
    pub key: K,
    /// The word's text.
    pub text: String,
    /// How the word shows.
    pub state: WordState,
}

/// The style of a word run: the body role in the normal text colour, a struck word in the faint one, and the fill
/// under each word, clear until hovered and the text-selection fill under the picked word.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct WordRunStyle {
    /// The padding around the run, and the least size; words on a line sit the font's own space apart.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A word's text. The words sit a space of it apart.
    #[style(text)]
    pub text: TextLook,
    /// The ink of a struck word and its line.
    #[style(text)]
    pub faint: TextLook,
    /// The ink of the current word.
    #[style(text)]
    pub accent: TextLook,
    /// The fill under a word.
    pub fill: Stateful<StyleColor>,
    /// The fill beneath a search match.
    pub match_fill: StyleColor,
    /// The corners of a word's fill.
    pub radius: CornerRadius,
}

/// A wrapping run of pickable words in one Tab stop: the arrows move focus over the words in reading order, Home and
/// End to the first and last, and Space, Enter or a click picks the focused word into `selected`. Tab enters the run
/// on the picked word, else on the first. Its node is a list box with an option per word.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(probe(WordRun<'static, usize>))]
pub struct WordRun<'a, K: Value + 'static> {
    #[common]
    common: Common,
    words: &'a [RunWord<K>],
    range: Bind<'a, Option<WordRange<K>>>,
    /// The key of the word picked this pass; set by `update`.
    picked: Option<K>,
    /// Sets the current word, whose text uses the accent ink.
    #[prop(optional)]
    current: Option<K>,
    /// Keys each word `<prefix>.<word key>` as a whole, not under the run's key: a host that splits one list of words
    /// over several runs (a transcript's paragraphs) keeps one key per word across them.
    #[prop(into)]
    word_keys: Option<Arc<str>>,
}

impl<'a, K: Value + 'static> WordRun<'a, K> {
    /// A run named `label` of `words`; the picked span of words is `range`.
    pub fn new(label: impl Into<Label>, words: &'a [RunWord<K>], range: Bind<'a, Option<WordRange<K>>>) -> Self {
        WordRun { common: Common::new(), words, range, picked: None, current: None, word_keys: None }.label(label)
    }

    fn part(at: usize) -> PartRef {
        WORD.at(at as u64)
    }
}

/// What a `WordRun` returns.
#[non_exhaustive]
pub struct WordRunOutput<K> {
    /// The edit response of the picked range.
    pub edit: EditResponse<Option<WordRange<K>>>,
    /// The word picked or extended in this pass.
    pub picked: Option<K>,
}

impl<K> Deref for WordRunOutput<K> {
    type Target = EditResponse<Option<WordRange<K>>>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

impl<K: Value> Outcome for WordRunOutput<K> {
    type Value = Option<WordRange<K>>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The look of `word` in a run whose current word is `current`: a struck word's faint, unless it is the current one.
fn look_of<'s, K: PartialEq>(style: &'s WordRunStyle, word: &RunWord<K>, current: Option<&K>) -> &'s TextLook {
    if current == Some(&word.key) {
        &style.accent
    } else if word.state == WordState::Struck {
        &style.faint
    } else {
        &style.text
    }
}

/// The text of `word` in `look`, underlined or struck through as the word's state says.
fn word_text<'w, K>(word: &'w RunWord<K>, look: &TextLook) -> TextRun<'w> {
    let span = Span::new(word.text.as_str());
    let span = match word.state {
        WordState::Underlined => span.underline(),
        WordState::Struck => span.strikethrough(),
        WordState::Match => span,
        _ => span,
    };
    TextRun::spans(vec![span]).look(look)
}

/// The position of the picked word, when `selected` names one of `words`.
fn picked_at<K: PartialEq>(words: &[RunWord<K>], selected: Option<&Option<WordRange<K>>>) -> Option<usize> {
    let key = &selected?.as_ref()?.end;
    words.iter().position(|word| word.key == *key)
}

/// The word Tab enters the run on: the picked word, else the first. Read from the bound value each pass.
fn lead<K: PartialEq>(words: &[RunWord<K>], selected: Option<&Option<WordRange<K>>>) -> Option<usize> {
    (!words.is_empty()).then(|| picked_at(words, selected).unwrap_or(0))
}

/// Where the words sit: each word's line and its start offset in the line, for widths in reading order.
struct Placement {
    /// Each word's width, cut to the line.
    widths: Vec<f32>,
    cells: Vec<(usize, f32)>,
    lines: usize,
    /// The extent of the longest line.
    extent: f32,
}

struct WordOutline(usize);

impl NavOutline for WordOutline {
    fn len(&self) -> usize {
        self.0
    }
    fn depth(&self, _: usize) -> usize {
        0
    }
    fn has_children(&self, _: usize) -> bool {
        false
    }
    fn open(&self, _: usize) -> bool {
        false
    }
    fn is_section(&self, _: usize) -> bool {
        false
    }
    fn enabled(&self, _: usize) -> bool {
        true
    }
}

/// Flows words `wants` wide into lines `room` wide, `gap` apart: a word that does not fit what is left of a line
/// starts the next, and a word wider than a line is cut to the line. With widths 30, 40 and 50 in a room of 80 and a
/// gap of 5 the first two share line 0 (at 0 and 35, ending at 75) and the third starts line 1 at 0.
fn place(wants: &[f32], room: f32, gap: f32) -> Placement {
    let mut cells = Vec::with_capacity(wants.len());
    let mut widths = Vec::with_capacity(wants.len());
    let (mut line, mut at, mut extent) = (0, 0.0_f32, 0.0_f32);
    for &want in wants {
        let width = want.min(room);
        if at > 0.0 && at + width > room {
            line += 1;
            at = 0.0;
        }
        cells.push((line, at));
        widths.push(width);
        extent = extent.max(at + width);
        at += width + gap;
    }
    let lines = if wants.is_empty() { 0 } else { line + 1 };
    Placement { widths, cells, lines, extent }
}

/// The words measured and placed.
struct Arranged {
    /// The width each word wants: its text.
    wants: Vec<f32>,
    /// A line's height: the tallest word.
    line: f32,
    placement: Placement,
}

impl Arranged {
    fn size(&self) -> Vec2 {
        Vec2::new(self.placement.extent, self.placement.lines as f32 * self.line)
    }

    /// The rect of word `at` in `content`, its line's start edge the reading start.
    fn rect(&self, at: usize, content: Rect, rtl: bool) -> Rect {
        let (line, start) = self.placement.cells[at];
        let top = content.min.y + line as f32 * self.line;
        let line = Rect::from_min_size(pos2(content.min.x, top), vec2(content.width(), self.line));
        Flow::new(line, rtl).span(start, self.placement.widths[at])
    }
}

/// Measures `words` in the looks they show in (`look_of`) and flows them into `room`, a space of the run's text apart,
/// as text sets its words. At the least proposal the room follows `MeasureCx::least_band` and the extent is capped at the
/// widest word.
fn arrange<K: Value + Ord + std::fmt::Display>(cx: &MeasureCx<'_, WordRun<'_, K>>, words: &[RunWord<K>], current: Option<&K>, room: f32) -> Arranged {
    let look = &cx.style.text;
    let sizes: Vec<Vec2> = words.iter().map(|word| cx.layout_at(&word_text(word, look_of(cx.style, word, current)), f32::INFINITY).size()).collect();
    let wants: Vec<f32> = sizes.iter().map(|size| size.x).collect();
    let one = cx.layout_at(&TextRun::new("x").look(look), f32::INFINITY).size();
    // The space's own advance: a lone or trailing space may be laid out as nothing, so it is read between two letters.
    let space = (cx.layout_at(&TextRun::new("x x").look(look), f32::INFINITY).size().x - 2.0 * one.x).max(0.0);
    let line = sizes.iter().map(|size| size.y).fold(one.y, f32::max);
    let widest = (cx.proposal == Proposal::Min).then(|| wants.iter().copied().fold(0.0, f32::max));
    let mut placement = place(&wants, widest.map_or(room, |width| cx.least_band(width.min(room))), space);
    if let Some(width) = widest {
        // The band can be wider than the room: a filled column's width past the reading-width cap.
        placement.extent = placement.extent.min(width.min(room));
    }
    Arranged { placement, wants, line }
}

impl<K: Value + Ord + std::fmt::Display + 'static> Component for WordRun<'_, K> {
    const ROLE: Role = Role::LIST_BOX;
    const OVERLAYS: bool = false;
    const SINGLE_VALUE: bool = true;
    const KEYS: KeyUse = KeyUse::of(Self::INPUT).with_moves();
    type Style = WordRunStyle;
    type Output = WordRunOutput<K>;

    fn style(cx: &StyleCx<'_>, _: WordRunStyleKey<K>) -> WordRunStyle {
        let (color, state) = (&cx.tokens.color.text, &cx.tokens.color.state);
        let off = cx.color(color.disabled);
        let ink = cx.color(color.normal);
        let faint = cx.color(color.faint);
        let clear = cx.color(Rgba::TRANSPARENT);
        let picked = cx.color(state.text_selection);
        // A picked word's text is selected text: the ink paired with the selection fill.
        let picked_ink = cx.color(state.text_selection_ink);
        let fill = Stateful::new(clear)
            .off(States::new(clear, cx.color(state.hover), cx.color(state.pressed), clear))
            .on(States::new(picked, picked, picked, picked));
        // A word's fill lies under its text alone, as a text selection does; the words keep text spacing.
        WordRunStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            text: TextLook::new(
                TypeRole::Body,
                Stateful::new(ink).off(States::new(ink, ink, ink, off)).on(States::new(picked_ink, picked_ink, picked_ink, off)),
            ),
            faint: TextLook::new(
                TypeRole::Body,
                Stateful::new(faint).off(States::new(faint, faint, faint, off)).on(States::new(picked_ink, picked_ink, picked_ink, off)),
            ),
            accent: TextLook::new(
                TypeRole::Body,
                Stateful::new(cx.color(cx.tokens.color.accent.text)).off(States::new(
                    cx.color(cx.tokens.color.accent.text),
                    cx.color(cx.tokens.color.accent.text),
                    cx.color(cx.tokens.color.accent.text),
                    off,
                )),
            ),
            fill,
            match_fill: cx.color(state.r#match),
            radius: UiTokens::corner(cx.tokens.shape.radius.sm),
        }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    /// The lines the words take in the column's room; the framework reuses the measure while its inputs hold.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        arrange(cx, self.words, self.current.as_ref(), cx.content_room().unwrap_or(f32::INFINITY)).size()
    }

    /// A focusable part per word, one roving group, entered on the picked word or the first. A word cut to its line
    /// shows its whole text as its tooltip.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let content = cx.content_rect;
        let arranged = arrange(cx, self.words, self.current.as_ref(), content.width());
        let rtl = cx.flow.is_rtl();
        let range = cx.value().and_then(Option::as_ref).cloned();
        let lead = lead(self.words, cx.value());
        for (at, word) in self.words.iter().enumerate() {
            let mut part = cx.part(Self::part(at), arranged.rect(at, content, rtl)).sense(Sense::CLICK | Sense::FOCUS).focusable();
            if arranged.placement.widths[at] < arranged.wants[at] {
                part = part.tooltip(Label::from(word.text.clone()));
            }
            if range.as_ref().is_some_and(|range| range.contains(&word.key)) {
                part = part.flags(Flags::SELECTED);
            }
            if lead == Some(at) {
                part.selected();
            }
        }
        if !self.words.is_empty() {
            cx.roving(Roving::new(NavShape::Flat).keeps_extend_moves());
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, Option<WordRange<K>>>> {
        Some(self.range.reborrow())
    }

    /// A click on a word, or Space or Enter on the focused one, picks it and reports it; the bound key changes only
    /// when it names another word. The activation is the pass's own input, which egui gives only to a frame's first
    /// pass, so a second pass of the frame picks nothing again.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some((at, source)) = (0..self.words.len()).find_map(|at| cx.part_activated(Self::part(at)).map(|source| (at, source))) {
            let key = self.words[at].key.clone();
            let extend = matches!(source, crate::runtime::commands::FireSource::Pointer)
                && craft_behavior::keys::extends_selection(cx.part(Self::part(at)).press.mods);
            let range = if extend {
                cx.value()
                    .and_then(Option::as_ref)
                    .map(|old| WordRange { anchor: old.anchor.clone(), end: key.clone() })
                    .unwrap_or_else(|| WordRange::one(key.clone()))
            } else {
                WordRange::one(key.clone())
            };
            self.picked = Some(key);
            if matches!(source, crate::runtime::commands::FireSource::Pointer) {
                cx.focus_part(Self::part(at));
            }
            if cx.value() != Some(&Some(range.clone())) {
                cx.set(Some(range));
            }
        }
        while let Some((mut mv, mods)) = cx.intents().take_move_where(|_, mods| mods.extend) {
            let Some(from) = picked_at(self.words, cx.value()).or_else(|| cx.active_part().and_then(|part| part.index).map(|at| at as usize)) else {
                continue;
            };
            if cx.flow.is_rtl() {
                mv = match mv {
                    NavMove::Back => NavMove::Forward,
                    NavMove::Forward => NavMove::Back,
                    other => other,
                };
            }
            let mut state = NavState::at(from);
            if let NavStep::Moved(target) = step(NavShape::Flat, &WordOutline(self.words.len()), &mut state, mv, mods) {
                let key = self.words[target].key.clone();
                let anchor = cx.value().and_then(Option::as_ref).map(|range| range.anchor.clone()).unwrap_or_else(|| self.words[from].key.clone());
                let range = WordRange { anchor, end: key.clone() };
                self.picked = Some(key);
                if cx.value() != Some(&Some(range.clone())) {
                    cx.set(Some(range));
                }
                cx.focus_part(Self::part(target));
            }
        }
    }

    /// Each word is an option named by its text, at its place in the run; the picked one is selected. Under the run's
    /// automation key a word is `<run key>.word.<word key>`; with `word_keys` it is `<prefix>.<word key>`.
    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        let count = self.words.len();
        for (at, word) in self.words.iter().enumerate() {
            let node = access.node(Self::part(at), Role::LIST_BOX_OPTION);
            match &self.word_keys {
                Some(prefix) => node.full_key(format!("{prefix}.{}", word.key)),
                None => node.automation_key(&format!("word.{}", word.key)),
            };
            node.name = Name::Text(word.text.clone());
            node.position = Some(SetPosition::new(at).of(count));
        }
    }

    /// Each word's fill, then its text: a struck word in the faint colour with a line through it, an underlined word
    /// with its underline.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        for (at, word) in self.words.iter().enumerate() {
            let part = Self::part(at);
            // `None` means `parts` declared no rect for this word, so there is nothing to paint.
            let Some(rect) = cx.part_if_declared(part).map(|result| result.rect) else { continue };
            if word.state == WordState::Match {
                draw.fill(&PaintShape::Rect(rect, style.radius), style.match_fill);
            }
            draw.fill(&PaintShape::Rect(rect, style.radius), cx.resolve_part(part, &style.fill));
            let look = look_of(style, word, self.current.as_ref());
            let color = cx.resolve_part(part, &look.color);
            let run = word_text(word, look).color(color).elide();
            draw.text(rect, &run);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> WordRunOutput<K> {
        WordRunOutput { picked: self.picked.clone(), edit: cx.edit_response() }
    }
}
