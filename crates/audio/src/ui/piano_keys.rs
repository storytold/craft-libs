//! A piano key gutter: white keys with black keys over them, along either axis.

use std::ops::RangeInclusive;

use craft_behavior::nav::NavShape;
use craft_behavior::{HitLevel, HitPriority, Metrics, PartKey, PressPhase, PressState, Roving, Sense};
use craft_theme::{Flags, Opacity, over};
use craft_ui::contract::{
    Access, CollectionResponse, Common, Component, Cx, Focus as _, Input, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props,
    Role,
};
use craft_ui::primitives::{DataStrokeWidth, DataWidth, Draw, HAlign, PaintShape, StrokeWidth, TextRun, Wrap};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, StyleColor, StyleCx, TypeRole};
use egui::{CornerRadius, Rect, Response, Vec2, pos2, vec2};

use super::pads::momentary::{Momentary, MomentaryEvent};
use super::pads::{PadEvent, PadSlide};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// A key of the gutter: `KEY.at(n)`, `n` the MIDI number, so its automation key is `<key>.key<n>`.
const KEY: PartKey = PartKey::new("key");

/// A black key's share of a white key's breadth and of its length, as production's keys stood.
const BLACK_SHARE: f32 = 0.62;

/// The note letters from C, a sharp for a black key.
const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// A key's name when no `names` override gives one: its note letter and the octave `key / 12`, so 60 is C5. The one
/// name rule: the gutter's faces and access names call it through [`PianoKeys::name_of`], and a piano roll with no
/// gutter calls it directly.
pub(crate) fn note_name(key: u8) -> String {
    format!("{}{}", NOTE_NAMES[usize::from(key % 12)], key / 12)
}

/// Whether `key` is a black key.
pub(super) fn is_black(key: u8) -> bool {
    matches!(key % 12, 1 | 3 | 6 | 8 | 10)
}

/// The style of a key gutter.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PianoKeysStyle {
    /// The least size. The keys fill the whole rect: padding only makes the gutter larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A key's length, from its back edge to its front: a number field's width, room for a note name beside the black
    /// keys. It is also a vertical gutter's width and a horizontal keyboard's height.
    pub length: f32,
    /// A row's height in a vertical gutter that no roll gives rows: a text row's, so every white key is named.
    pub row: f32,
    /// A white key's breadth in a horizontal keyboard: a control's height.
    pub breadth: f32,
    /// The height of a name's line: a white key's row at least this tall is named.
    #[style(closed = "it is the line of the caption role, which the names are set in; a `TokenAdjust` changes both")]
    line: f32,
    /// The room between a name and its key's edge.
    pub gap: f32,
    /// A white key: light in every mode, as a piano's.
    pub white: StyleColor,
    /// A black key: dark in every mode, as a piano's.
    pub black: StyleColor,
    /// A white key of the highlighted scale: `white` under an accent tint.
    pub scale_white: StyleColor,
    /// A black key of the highlighted scale: `black` under an accent tint.
    pub scale_black: StyleColor,
    /// A name on a white key of the scale, made to read on `scale_white`: change the two together.
    pub scale_white_ink: StyleColor,
    /// A name on a black key of the scale, made to read on `scale_black`: change the two together.
    pub scale_black_ink: StyleColor,
    /// A black key's rim: the frame colour, so the key reads apart from the white ones around it.
    pub black_edge: StyleColor,
    /// A key the host holds: `accent.fill`.
    pub lit: StyleColor,
    /// Every key's edge: a control's boundary, so a key reads apart from its neighbours whatever their fills.
    pub edge: StyleColor,
    /// A name on a white key, made to read on `white`: change the two together.
    pub white_ink: StyleColor,
    /// A name on a black key, made to read on `black`: change the two together.
    pub black_ink: StyleColor,
    /// A name on a held key: `text.on_accent_fill`.
    pub lit_ink: StyleColor,
}

/// A key gutter with black keys over white rows. Inside a [`PianoRoll`](super::piano_roll::PianoRoll) it takes its rows
/// from the roll; alone it has its own. A press sounds a key and slides to the key the held pointer moves onto; `held`
/// lights every key the host holds. A key's name is its note letter, a sharp for a black key, and the octave `key / 12`
/// (60 is C5); `names` overrides a key's name. One part per key with automation key `<key>.key<n>`, `n` the MIDI number.
/// The keys keep their physical layout under a right-to-left interface, as the roll's rows do.
#[must_use = "show the keys"]
#[derive(Component, Props)]
pub struct PianoKeys<'a> {
    #[common]
    common: Common,
    keys: RangeInclusive<u8>,
    pads: Option<(PadSlide, &'a CollectionResponse<u8, PadEvent>)>,
    names: Option<&'a dyn Fn(u8) -> Option<String>>,
    /// The rows a roll gives the gutter; none when the gutter is alone.
    rows: PitchRows,
    /// The strikes and releases of this pass, in the order they happened.
    edges: Vec<KeyEdge>,
    /// The keys the host holds, lit.
    #[prop]
    held: &'a [u8],
    /// The axis the keys run along.
    #[prop]
    axis: PianoKeysAxis,
}

impl<'a> PianoKeys<'a> {
    /// A key gutter named `label` over the MIDI keys `keys`.
    pub fn new(label: impl Into<Label>, keys: RangeInclusive<u8>) -> Self {
        PianoKeys {
            common: Common::new(),
            keys,
            pads: None,
            names: None,
            rows: PitchRows::default(),
            edges: Vec::new(),
            held: &[],
            axis: PianoKeysAxis::Vertical,
        }
        .label(label)
        .ltr_axis()
    }

    /// Names the keys: `names` gives a key's name, or `None` for its note name (pad names).
    pub fn names(mut self, names: &'a dyn Fn(u8) -> Option<String>) -> Self {
        self.names = Some(names);
        self
    }

    /// Play these keys and a [pad bank](super::pads::PadGrid::slide_with_keys) as a single surface. A held press
    /// can start on either, slide between them and release when it leaves both. Pads use the same strike axis as keys.
    pub fn with_pads(mut self, slide: PadSlide, pads: &'a CollectionResponse<u8, PadEvent>) -> Self {
        self.pads = Some((slide, pads));
        self
    }

    /// Lays the keys out on the rows `rows` of a piano roll, so they stand level with its rows.
    pub(crate) fn rows(mut self, rows: PitchRows) -> Self {
        self.rows = rows;
        self
    }

    /// The name of `key`: the `names` override, else its note name.
    pub(crate) fn name_of(&self, key: u8) -> String {
        self.override_name(key).unwrap_or_else(|| note_name(key))
    }

    /// The name `names` gives `key`, when it gives one.
    fn override_name(&self, key: u8) -> Option<String> {
        self.names.and_then(|names| names(key))
    }

    /// The MIDI keys the gutter covers.
    pub(crate) fn range(&self) -> RangeInclusive<u8> {
        self.keys.clone()
    }

    /// The keys shown: the gutter's own, within the keys the roll's rows cover when a roll gives rows.
    fn shown(&self) -> RangeInclusive<u8> {
        let keys = self.range();
        let rows = &self.rows;
        if rows.key_height > 0.0 { *keys.start().max(rows.keys.start())..=*keys.end().min(rows.keys.end()) } else { keys }
    }

    /// The keys laid out in `rect`, white keys first and black keys after them, so the black keys stand and are hit
    /// over the white ones. A key out of `rect` is left out; one partly in it is cut to it.
    fn laid(&self, rect: Rect) -> Vec<LaidKey> {
        let rows = &self.rows;
        let keys = self.shown();
        let count = keys.clone().count();
        if count == 0 || !rect.is_positive() {
            return Vec::new();
        }
        let mut laid: Vec<LaidKey> = Vec::with_capacity(count);
        match self.axis {
            PianoKeysAxis::Vertical => {
                // A roll's rows put `top_key`'s row top at the gutter's top; alone, the keys share the height, the
                // highest at the top.
                let (top, height) =
                    if rows.key_height > 0.0 { (rows.top_key, rows.key_height) } else { (f32::from(*keys.end()), rect.height() / count as f32) };
                for key in keys {
                    let row = Rect::from_min_size(pos2(rect.left(), rect.top() + (top - f32::from(key)) * height), vec2(rect.width(), height));
                    let shown = row.intersect(rect);
                    if shown.is_positive() {
                        laid.push(LaidKey { key, rect: shown, black: is_black(key) });
                    }
                }
            }
            PianoKeysAxis::Horizontal => {
                let whites = keys.clone().filter(|key| !is_black(*key)).count().max(1);
                let breadth = rect.width() / whites as f32;
                let mut before = 0.0;
                for key in keys {
                    let left = rect.left() + before * breadth;
                    if is_black(key) {
                        // A black key stands over the line between the white keys beside it, at their back.
                        let black = Rect::from_min_size(
                            pos2(left - breadth * BLACK_SHARE / 2.0, rect.top()),
                            vec2(breadth * BLACK_SHARE, rect.height() * BLACK_SHARE),
                        );
                        laid.push(LaidKey { key, rect: black.intersect(rect), black: true });
                    } else {
                        laid.push(LaidKey { key, rect: Rect::from_min_size(pos2(left, rect.top()), vec2(breadth, rect.height())), black: false });
                        before += 1.0;
                    }
                }
            }
        }
        laid.retain(|key| key.rect.is_positive());
        laid.sort_by_key(|key| key.black);
        laid
    }
}

/// One key as laid out in a pass: its rect, the whole row of a vertical gutter or the key's face of a horizontal one.
#[derive(Clone, Copy, Debug)]
struct LaidKey {
    key: u8,
    rect: Rect,
    black: bool,
}

/// The key under `pos` and its rect, black keys first: the one hit rule, which the part priorities follow.
fn key_at(laid: &[LaidKey], pos: egui::Pos2) -> Option<(u8, Rect)> {
    let blacks = laid.iter().filter(|key| key.black);
    let whites = laid.iter().filter(|key| !key.black);
    blacks.chain(whites).find(|key| key.rect.contains(pos)).map(|key| (key.key, key.rect))
}

/// The axis a key gutter runs along.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PianoKeysAxis {
    /// The keys stand one over another, each along x.
    #[default]
    Vertical,
    /// White keys side by side, black keys over them narrower and shorter and hit first.
    Horizontal,
}

/// A key struck or released.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum KeyEdge {
    /// `key` went down on the pass of a press, or the held pointer moved onto it.
    Strike {
        /// The MIDI key.
        key: u8,
        /// Where along the key's length the press is, 0 at its back edge (where the black keys sit) to 1 at its front.
        at: f32,
    },
    /// `key` came up: the press ended or was cancelled, however long it was held, or the pointer slid off it.
    Release {
        /// The MIDI key.
        key: u8,
    },
}

/// What a key gutter reported this pass.
#[non_exhaustive]
pub struct PianoKeysOutput {
    /// The gutter's response.
    pub response: Response,
    /// The strikes and releases of this pass in the order they happened: a slide onto another key releases the key left
    /// and strikes the key reached, and a tap both strikes and releases inside one pass.
    pub edges: Vec<KeyEdge>,
}

impl Outcome for PianoKeysOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A keyboard fitted into a small editor can have rows shorter than two ordinary strokes.
/// Leave at least half of the face visible, for both the key and the note it plays.
pub(super) fn row_edge(draw: &Draw<'_>, fitted: bool, rect: Rect, width: StrokeWidth) -> DataStrokeWidth {
    if fitted { DataWidth::points(draw.width(width).min(rect.height() * 0.25)).into() } else { width.into() }
}

/// The rows a piano roll publishes to the key gutter inside it, so the keys stand level with the roll's rows. The
/// gutter's top is the rows' top.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PitchRows {
    /// The key whose row's top edge lies at the rows' top, fractional while the rows are scrolled part of a row.
    pub top_key: f32,
    /// A row's height; 0 means no roll gives rows.
    pub key_height: f32,
    /// Whether a roll is fitting all rows even in a short viewport.
    pub fitted: bool,
    /// The keys the rows cover.
    pub keys: RangeInclusive<u8>,
    /// Pitch classes the roll tints on the keys, starting at C.
    pub scale: Option<[bool; 12]>,
}

// `RangeInclusive` has no `Default`: the root value is no rows over an empty range.
impl Default for PitchRows {
    fn default() -> Self {
        Self { top_key: 0.0, key_height: 0.0, fitted: false, keys: RangeInclusive::new(1, 0), scale: None }
    }
}

impl Component for PianoKeys<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_moves();
    type Style = PianoKeysStyle;
    type Output = PianoKeysOutput;

    fn style(cx: &StyleCx<'_>, _: PianoKeysStyleKey) -> PianoKeysStyle {
        let colors = &cx.tokens.color;
        let white = cx.color(colors.data.key_white);
        let black = cx.color(colors.data.key_black);
        let tint = colors.accent.fill.faded(Opacity::TINT);
        let scale_white = cx.color(over(tint, colors.data.key_white));
        let scale_black = cx.color(over(tint, colors.data.key_black));
        PianoKeysStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            length: cx.tokens.size.length.number.md,
            row: cx.tokens.size.row.text,
            breadth: cx.control().height,
            line: cx.tokens.typography.get(TypeRole::Caption).line_height,
            gap: cx.tokens.space.gap.tight,
            white,
            black,
            scale_white,
            scale_black,
            scale_white_ink: cx.ink_on(DataColor::new(scale_white.egui())),
            scale_black_ink: cx.ink_on(DataColor::new(scale_black.egui())),
            black_edge: cx.color(colors.line.frame),
            lit: cx.color(colors.accent.fill),
            edge: cx.color(colors.line.control_edge),
            white_ink: cx.ink_on(DataColor::new(white.egui())),
            black_ink: cx.ink_on(DataColor::new(black.egui())),
            lit_ink: cx.color(colors.text.on_accent_fill),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let keys = self.shown();
        match self.axis {
            PianoKeysAxis::Vertical => {
                let row = if self.rows.key_height > 0.0 { self.rows.key_height } else { style.row };
                vec2(style.length, keys.count() as f32 * row)
            }
            PianoKeysAxis::Horizontal => vec2(keys.filter(|key| !is_black(*key)).count() as f32 * style.breadth, style.length),
        }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        for laid in self.laid(rect) {
            // Black keys rank above white ones, so a press where a black key stands over a white one is the black key's.
            let mut hit = laid.rect;
            // The grid starts exactly where its gutter ends. Rect includes both edges, so the keys,
            // which are drawn last, would otherwise take a click on the first tick of the grid.
            if self.rows.key_height > 0.0 && matches!(self.axis, PianoKeysAxis::Vertical) {
                hit.max.x = hit.right().next_down().max(hit.left());
            }
            let part = cx
                .part(KEY.at(u64::from(laid.key)), hit)
                .sense(Sense::CLICK | Sense::DRAG | Sense::FOCUS)
                .focusable()
                .exact_hit()
                .priority(HitPriority::new(HitLevel::Body, u8::from(laid.black)));
            if self.held.contains(&laid.key) {
                part.flags(Flags::CHECKED);
            }
        }
        cx.roving(Roving::new(NavShape::Spatial));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let laid = self.laid(cx.rect);
        // The press is the one open on a key's part: the key it began on holds it while it slides. A key out of view
        // still reads the press it holds, so every key of the range is asked.
        let press = self
            .range()
            .filter_map(|key| cx.part_if_declared(KEY.at(u64::from(key))).map(|result| result.press))
            .find(|press| press.phase.is_press())
            .or_else(|| self.pads.as_ref().map(|(slide, _)| slide.press))
            .unwrap_or(PressState::IDLE);
        // The pass's own movement: a pass that runs again within a frame reads no new Down, move or Release, so it
        // strikes and releases nothing twice.
        let delta = match press.phase {
            PressPhase::Drag { delta, .. } => delta,
            PressPhase::DragStart { start, pos, .. } => pos - start.origin,
            _ => Vec2::ZERO,
        };
        let lead = cx
            .active_part()
            .filter(|part| part.key == KEY)
            .and_then(|part| part.index)
            .and_then(|index| laid.iter().find(|key| u64::from(key.key) == index))
            .map(|key| (key.key, key.rect));
        // Enter and Space sound the focused key until they come up. An AccessKit click on a key, focused or not, sounds
        // that key: no key-up follows it, so it strikes and releases at once.
        let clicked =
            laid.iter().find(|key| matches!(cx.part_activated(KEY.at(u64::from(key.key))), Some(FireSource::Access))).map(|key| (key.key, key.rect));
        let activated = clicked.is_some() || cx.activation().is_some_and(|activation| activation.by_key);
        let lead = clicked.or(lead);
        let hit = |pos| {
            key_at(&laid, pos).or_else(|| {
                let (_, pads) = self.pads.as_ref()?;
                pads.shown.iter().find(|pad| pad.rect.contains(pos)).map(|pad| (pad.key, pad.rect))
            })
        };
        let events = Momentary::new().slides(true).read(&cx.ctx, &press, delta, hit, lead, activated);
        // Every event of the pass is reported, so a tap that strikes and releases inside one pass still sounds.
        for event in events {
            self.edges.push(match event {
                MomentaryEvent::Strike { key, at } => KeyEdge::Strike {
                    key,
                    at: match self.axis {
                        PianoKeysAxis::Vertical => at.x,
                        PianoKeysAxis::Horizontal => 1.0 - at.y,
                    },
                },
                MomentaryEvent::Release(key) => KeyEdge::Release { key },
            });
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for laid in self.laid(cx.rect) {
            let node = access.node(KEY.at(u64::from(laid.key)), Role::BUTTON);
            node.name = Name::Text(self.name_of(laid.key));
            node.automation_key(&format!("key{}", laid.key));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        for laid in self.laid(cx.rect) {
            let lit = self.held.contains(&laid.key);
            let named = self.override_name(laid.key);
            let hovered = cx.part_if_declared(KEY.at(u64::from(laid.key))).is_some_and(|result| result.hovered);
            let row = laid.rect;
            // The key's face and where its name stands.
            let (face, fill, ink, name_room) = match self.axis {
                PianoKeysAxis::Vertical => {
                    let (white, black, white_ink, black_ink) = if self.rows.scale.is_some_and(|mask| mask[usize::from(laid.key % 12)]) {
                        (style.scale_white, style.scale_black, style.scale_white_ink, style.scale_black_ink)
                    } else {
                        (style.white, style.black, style.white_ink, style.black_ink)
                    };
                    let back = Rect::from_min_max(row.min, pos2(row.left() + row.width() * BLACK_SHARE, row.bottom()));
                    // A black key's row is white beside the key; a black key a name overrides is a whole row, so the
                    // name shows whole, as a kit's pad does.
                    if laid.black && named.is_none() {
                        let base = PaintShape::Rect(row, CornerRadius::ZERO);
                        draw.fill(&base, white);
                        draw.stroke(&base, row_edge(&draw, self.rows.fitted, row, StrokeWidth::Thin), style.edge);
                        let fill = if lit { style.lit } else { black };
                        (back, fill, if lit { style.lit_ink } else { black_ink }, None)
                    } else {
                        let fill = if lit { style.lit } else { white };
                        let ink = if lit { style.lit_ink } else { white_ink };
                        let room = if named.is_some() { row } else { Rect::from_min_max(pos2(back.right(), row.top()), row.max) };
                        (row, fill, ink, Some(room))
                    }
                }
                PianoKeysAxis::Horizontal => {
                    let fill = match (lit, laid.black) {
                        (true, _) => style.lit,
                        (false, true) => style.black,
                        (false, false) => style.white,
                    };
                    let ink = match (lit, laid.black) {
                        (true, _) => style.lit_ink,
                        (false, true) => style.black_ink,
                        (false, false) => style.white_ink,
                    };
                    let room = Rect::from_min_max(
                        pos2(row.left(), (row.bottom() - style.line - style.gap).max(row.top())),
                        pos2(row.right(), row.bottom() - style.gap),
                    );
                    (row, fill, ink, Some(room))
                }
            };
            let shape = PaintShape::Rect(face, CornerRadius::ZERO);
            draw.fill(&shape, fill);
            let dark = laid.black && (self.axis == PianoKeysAxis::Horizontal || named.is_none());
            let rim = if dark { style.black_edge } else { style.edge };
            let width = if hovered { StrokeWidth::Medium } else { StrokeWidth::Thin };
            draw.stroke(&shape, row_edge(&draw, self.rows.fitted, row, width), if hovered { ink } else { rim });
            // Every C and every key a name overrides is named; in a vertical gutter whose rows are tall enough to read,
            // every white key is.
            let tall = self.axis == PianoKeysAxis::Vertical && !laid.black && row.height() >= style.line;
            let Some(room) = name_room.filter(|_| named.is_some() || laid.key % 12 == 0 || tall) else { continue };
            // Short fitted rows still have spoken names. Keep only octave labels while those fit.
            if self.rows.fitted && row.height() < style.line && (named.is_some() || row.height() * 12.0 < style.line) {
                continue;
            }
            let name = named.unwrap_or_else(|| note_name(laid.key));
            let run = TextRun::new(name.as_str()).role(TypeRole::Caption).color(ink).align(HAlign::Center).wrap(Wrap::Elide);
            draw.text(room.shrink2(vec2(style.gap, 0.0)), &run);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PianoKeysOutput {
        PianoKeysOutput { response: cx.response.clone(), edges: self.edges }
    }
}
