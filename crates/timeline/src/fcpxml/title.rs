//! `<title>` elements, read as clips of an [`ItemKind::Uncarried`] `"title"` item with a [`TITLE`] effect.
//!
//! The text is that of every run, and the style that of the first one: its `text-style-def`, then the
//! attributes of the run itself. The position is the title's `Position` parameter. A title template's own
//! look and animation, and styling the effect has no parameter for, are reported.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::HashMap;

use craft_xml::Node as XmlNode;

use super::{Ctx, Imp, LocalTiming, attr_time, flag};
use crate::build::MAX_IMPORTED_TRACKS;
use crate::interchange::{ClipId, EffectInstance, ItemId, ItemKind, Label, Param, ParamValue, Sequence, TrackKind, Vec2};
use crate::rate::plausible_rate;
use crate::rates::FrameRate;
use crate::time::Tick;
use crate::xml::{Node, child, children};

/// The effect a title clip carries: `text` (text), `position` (point, pixels: where the text is centred),
/// `size` (float, pixels), and when the document says so `font` and `font_style` (text), `color` (RGBA),
/// `bold` and `italic` (true, and only when `font_style` does not name them already) and `alignment`
/// (text: `left`, `center`, `right` or `justified`).
pub const TITLE: &str = "fcpxml_title";

/// The `what` of the [`ItemKind::Uncarried`] items title clips show (one per frame size and rate).
pub const TITLE_ITEM: &str = "title";

/// Longest style attribute read, in bytes. Any number of titles can refer to one definition, and each
/// title clip has its own copy of the values.
const MAX_STYLE_VALUE: usize = 256;

/// Lines the sizes and positions of a title are given for, whatever the height of the frame.
const TITLE_LINES: f64 = 1080.0;

/// The attributes of a `<text-style>`, as written.
#[derive(Clone, Copy, Default, PartialEq)]
struct TextStyle<'a> {
    font: Option<&'a str>,
    size: Option<&'a str>,
    face: Option<&'a str>,
    color: Option<&'a str>,
    bold: Option<&'a str>,
    italic: Option<&'a str>,
    alignment: Option<&'a str>,
    /// It has styling the title effect has no parameter for.
    other: bool,
    /// A value was longer than [`MAX_STYLE_VALUE`].
    too_long: bool,
}

impl<'a> TextStyle<'a> {
    fn of(n: Node<'a>) -> Self {
        let mut style = Self::default();
        for (name, value) in &n.0.attrs {
            let field = match name.as_str() {
                "font" => &mut style.font,
                "fontSize" => &mut style.size,
                "fontFace" => &mut style.face,
                "fontColor" => &mut style.color,
                "bold" => &mut style.bold,
                "italic" => &mut style.italic,
                "alignment" => &mut style.alignment,
                "ref" => continue,
                _ => {
                    style.other = true;
                    continue;
                }
            };
            if value.len() > MAX_STYLE_VALUE {
                style.too_long = true;
            } else {
                *field = Some(value.trim());
            }
        }
        style
    }

    /// This style, with what it leaves out taken from `base`.
    fn over(self, base: Self) -> Self {
        Self {
            font: self.font.or(base.font),
            size: self.size.or(base.size),
            face: self.face.or(base.face),
            color: self.color.or(base.color),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            alignment: self.alignment.or(base.alignment),
            other: self.other || base.other,
            too_long: self.too_long || base.too_long,
        }
    }

    /// Whether the font face names one of `words` (in lower case).
    fn face_names(self, words: &[&str]) -> bool {
        self.face.is_some_and(|f| {
            let face = f.to_ascii_lowercase();
            words.iter().any(|w| face.contains(w))
        })
    }
}

/// The text styles defined in `defs`, by id. The first definition of an id counts.
fn styles_of<'a>(defs: impl Iterator<Item = Node<'a>>) -> HashMap<&'a str, TextStyle<'a>> {
    let mut styles = HashMap::new();
    for def in defs.filter(|d| d.has_tag_name("text-style-def")) {
        if let Some(id) = def.attribute("id") {
            styles.entry(id).or_insert_with(|| child(def, "text-style").map(TextStyle::of).unwrap_or_default());
        }
    }
    styles
}

/// Every text style of the document, collected when the first title asks for one it does not define itself.
#[derive(Default)]
pub(super) struct DocumentStyles<'a> {
    /// The root element, until its styles are collected.
    root: Option<Node<'a>>,
    styles: HashMap<&'a str, TextStyle<'a>>,
}

impl<'a> DocumentStyles<'a> {
    pub(super) fn new(root: Node<'a>) -> Self {
        Self { root: Some(root), styles: HashMap::new() }
    }

    fn get(&mut self, id: &str) -> Option<TextStyle<'a>> {
        if let Some(root) = self.root.take() {
            self.styles = styles_of(root.descendants());
        }
        self.styles.get(id).copied()
    }
}

/// The words of a title and how they look.
#[derive(Default)]
struct TitleText<'a> {
    text: String,
    /// The style of the first run that is not blank.
    style: Option<TextStyle<'a>>,
    /// A later run looks different.
    mixed: bool,
    /// A run refers to a style that is not in the document.
    missing: bool,
}

impl<'a> TitleText<'a> {
    fn run(&mut self, field: &mut String, text: &str, style: TextStyle<'a>) {
        field.push_str(text);
        if !text.trim().is_empty() {
            self.mixed |= *self.style.get_or_insert(style) != style;
        }
    }

    /// Each `<text>` is a text field of its own in the title, so it starts a new line.
    fn end_field(&mut self, field: &str) {
        if field.trim().is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(&field.replace("\r\n", "\n").replace('\r', "\n"));
    }
}

/// Text directly in a `<text>`, without the layout of an indented document. A parsed document no longer tells a line
/// break that was typed from one that lays out the elements, so what follows decides: at either end of the text, the
/// last line break is layout when spaces or tabs come after it, and part of the title when nothing does.
fn unindent(s: &str) -> String {
    let body = s.trim();
    let (lead, tail) = s.split_once(body).filter(|_| !body.is_empty()).unwrap_or((s, ""));
    [without_layout(lead), body, without_layout(tail)].concat()
}

fn without_layout(blank: &str) -> &str {
    match blank.rsplit_once('\n') {
        Some((before, indent)) if !indent.is_empty() && indent.chars().all(|c| matches!(c, ' ' | '\t')) => before,
        _ => blank,
    }
}

/// `N` finite numbers separated by white space, or fewer when `least` allows it: the numbers and how many.
fn numbers<const N: usize>(v: &str, least: usize) -> Option<([f64; N], usize)> {
    let mut out = [0.0; N];
    let mut fields = v.split_whitespace();
    let mut count = 0;
    for slot in &mut out {
        let Some(field) = fields.next() else { break };
        *slot = field.parse::<f64>().ok().filter(|x| x.is_finite())?;
        count += 1;
    }
    (count >= least && fields.next().is_none()).then_some((out, count))
}

/// An FCPXML colour, `r g b a` or `r g b`, limited to 0..=1.
fn color(v: &str) -> Option<[f32; 4]> {
    let ([r, g, b, a], count) = numbers::<4>(v, 3)?;
    Some([r, g, b, if count == 4 { a } else { 1.0 }].map(|c| c.clamp(0.0, 1.0) as f32))
}

impl<'a> Imp<'a, '_, '_> {
    /// Lay out the title `el` at timeline time `t0`. One that gives no clip is reported.
    pub(super) fn title(&mut self, seq: &mut Sequence, ctx: &Ctx, el: Node<'a>, t0: Tick, lane: i32, primary: bool) -> Option<ClipId> {
        let name = el.attribute("name").unwrap_or("Title");
        let duration = attr_time(el, "duration").unwrap_or(Tick::ZERO);
        let words = self.title_text(el);
        let problem = if duration <= Tick::ZERO {
            Some("has no duration")
        } else if lane < 0 {
            Some("is below the primary storyline")
        } else if words.text.is_empty() {
            Some("has no text")
        } else {
            None
        };
        if let Some(problem) = problem {
            self.report.warn_limited(self.report_limit, format!("FCPXML <title> \"{name}\" {problem} and was skipped"));
            return None;
        }
        let effect = self.title_effect(name, el, words, ctx.frame);
        let item = self.title_item(ctx.frame, ctx.seq_rate, duration);
        let mut clip = self.b.clip(item, TrackKind::Video, name, t0, duration, Tick::ZERO);
        clip.effects.push(effect);
        clip.enabled = flag(el, "enabled").unwrap_or(true);
        if let Some(label) = el.attribute("label").and_then(Label::from_name) {
            clip.label = label;
        }
        let local_start = attr_time(el, "start").unwrap_or(Tick::ZERO);
        self.adjustments(&mut clip, el, LocalTiming { local_start, src_in: Tick::ZERO, speed: 1.0 }, ctx, TrackKind::Video, false);
        if !primary {
            clip.markers = self.markers(el, local_start, Tick::ZERO, 1.0, ctx.seq_rate);
        }
        let id = clip.id;
        if self.b.place(seq, TrackKind::Video, lane.unsigned_abs() as usize, clip).is_none() {
            self.report
                .warn_limited(self.report_limit, format!("FCPXML Video lane exceeds the {MAX_IMPORTED_TRACKS}-track import limit; clip was skipped"));
            return None;
        }
        self.report.info_limited(
            self.report_limit,
            "FCPXML <title> elements were imported with their text, font, size, colour, alignment and position; the title template's look and animation were not",
        );
        Some(id)
    }

    /// The item the titles of one frame size and rate show, at least `duration` long.
    fn title_item(&mut self, (width, height): (u32, u32), rate: FrameRate, duration: Tick) -> ItemId {
        // `Imported::bound` gives the sequence the default rate then, and reports it
        let rate = if plausible_rate(rate) { rate } else { FrameRate::default() };
        let key = format!("fcpxml-title:{width}x{height}@{}/{}", rate.num, rate.den);
        let Some(id) = self.b.find_media(&key) else {
            let kind = ItemKind::Uncarried { what: TITLE_ITEM.into(), width, height, rate, duration };
            let id = self.b.p.add_item("Title", Label::Rose, kind, None);
            self.b.register_media(&key, id);
            return id;
        };
        // `Builder::finish` grows media items only
        if let Some(ItemKind::Uncarried { duration: longest, .. }) = self.b.p.item_mut(id).map(|i| &mut i.kind) {
            *longest = (*longest).max(duration);
        }
        id
    }

    fn title_text(&mut self, el: Node<'a>) -> TitleText<'a> {
        let own = styles_of(el.children());
        let mut out = TitleText::default();
        for text in children(el, "text") {
            let mut field = String::new();
            for node in &text.0.children {
                match node {
                    XmlNode::Text(t) | XmlNode::CData(t) => out.run(&mut field, &unindent(t), TextStyle::default()),
                    XmlNode::El(run) if run.local() == "text-style" => {
                        let run = Node(run);
                        let mut style = TextStyle::of(run);
                        if let Some(id) = run.attribute("ref") {
                            match own.get(id).copied().or_else(|| self.text_styles.get(id)) {
                                Some(base) => style = style.over(base),
                                None => out.missing = true,
                            }
                        }
                        let words: String = run
                            .0
                            .children
                            .iter()
                            .filter_map(|c| if let XmlNode::Text(t) | XmlNode::CData(t) = c { Some(t.as_str()) } else { None })
                            .collect();
                        out.run(&mut field, &words, style);
                    }
                    _ => {}
                }
            }
            out.end_field(&field);
        }
        out
    }

    fn title_effect(&mut self, name: &str, el: Node<'a>, words: TitleText<'a>, frame: (u32, u32)) -> EffectInstance {
        let style = words.style.unwrap_or_default();
        let (width, height) = (f64::from(frame.0), f64::from(frame.1));
        let scale = height / TITLE_LINES;
        let mut unread = Vec::new();
        let mut effect = EffectInstance { effect: TITLE.into(), enabled: true, params: Default::default(), ext: None };
        let mut set = |id: &str, value: ParamValue| {
            effect.params.insert(id.into(), Param::new(value));
        };
        set("text", ParamValue::Text(words.text));

        let position = children(el, "param").find(|p| p.attribute("name").is_some_and(|n| n.eq_ignore_ascii_case("position")));
        // pixels from the centre of the frame, y up
        let offset = position.map(|p| {
            let first = || child(p, "keyframeAnimation").and_then(|a| child(a, "keyframe")).and_then(|k| k.attribute("value"));
            p.attribute("value").or_else(first).and_then(|v| numbers::<2>(v, 2))
        });
        if offset == Some(None) {
            unread.push("position");
        }
        let [x, y] = offset.flatten().map_or([0.0; 2], |(v, _)| v.map(|c| c.clamp(-1e6, 1e6)));
        set("position", ParamValue::Vec2(Vec2::new(width / 2.0 + x * scale, height / 2.0 - y * scale)));

        let size = style.size.map(|v| numbers::<1>(v, 1).map(|([s], _)| s).filter(|s| *s > 0.0));
        if size == Some(None) {
            unread.push("font size");
        }
        set("size", ParamValue::Float(size.flatten().map_or(height / 10.0, |s| s * scale).clamp(1.0, 2000.0)));

        for (id, value) in [("font", style.font), ("font_style", style.face)] {
            if let Some(v) = value.filter(|v| !v.is_empty()) {
                set(id, ParamValue::Text(v.into()));
            }
        }
        match style.color.map(color) {
            Some(Some(c)) => set("color", ParamValue::Color(c)),
            Some(None) => unread.push("font colour"),
            None => {}
        }
        for (id, value, words) in [("bold", style.bold, &["bold", "heavy", "black"][..]), ("italic", style.italic, &["italic", "oblique"][..])] {
            match value.map(str::to_ascii_lowercase).as_deref() {
                Some("1" | "true") if !style.face_names(words) => set(id, ParamValue::Bool(true)),
                None | Some("0" | "1" | "false" | "true") => {}
                Some(_) => unread.push(id),
            }
        }
        match style.alignment {
            Some(a @ ("left" | "center" | "right" | "justified")) => set("alignment", ParamValue::Text(a.into())),
            Some(_) => unread.push("alignment"),
            None => {}
        }

        if style.too_long {
            unread.push("text style (over 256 bytes)");
        }
        for what in unread {
            self.report.warn_limited(self.report_limit, format!("FCPXML <title> \"{name}\" has a {what} value that cannot be read; it was left out"));
        }
        if words.missing {
            self.report.warn_limited(self.report_limit, format!("FCPXML <title> \"{name}\" refers to a text style that is not in the document"));
        }
        if words.mixed {
            self.report.warn_limited(
                self.report_limit,
                format!("FCPXML <title> \"{name}\" has runs with different styles; the style of the first one was used for all of its text"),
            );
        }
        if style.other {
            self.report
                .warn_limited(self.report_limit, "FCPXML <title> styling such as outline, shadow and spacing is not supported and was left out");
        }
        effect
    }
}
