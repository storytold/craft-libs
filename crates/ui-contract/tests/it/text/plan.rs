//! The texts of a row plan are painted at the size they were measured at, in one context and in another set up alike, and
//! a measure tells when its fonts are not those of another.

use craft_behavior::{
    BlockExtent, ExtentKey, FixedPart, Insets, MeasureId, PartKey, PlanBlock, PlanMemo, RowPlan, TextExtent, TextMeasure, TextSpan, TextSpec,
    TextWrap,
};
use craft_fonts_build::{EmbeddedFace, PackedFace, PackedFont};
use craft_host::{AppInfo, Host, InlineJobs, Jobs};
use craft_i18n::{Direction, I18n};
use craft_theme::variant::Tone;
use craft_theme::{LetterCase, TextSize, TypeRole};
use craft_ui::fonts::{FaceList, Family, FontRef, I18nScripts, SEMIBOLD, SystemFonts, UiFonts, deflated_default_definitions};
use craft_ui::primitives::{Draw, FontsMeasure, HAlign, MarkKind, PlanText, Span, SpanPaint, TextLayout, TextRun, Wrap};
use craft_ui::runtime::env::RootEnv;
use craft_ui::style::{Ink, UiTokens};
use craft_ui::testing::style::paint_frame;
use craft_ui::testing::{Frames, trial};
use egui::{Align, FontData, Rect, Shape, pos2, vec2};
use std::sync::{Arc, OnceLock};

use crate::fonts::synthetic_ttf;

const ARABIC: &[u8] = include_bytes!("../../fonts/NotoSansArabic-test.ttf");
const CJK: &[u8] = include_bytes!("../../fonts/NotoSansCJKsc-test.otf");
const THAI: &[u8] = include_bytes!("../../../../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");

const WIDTHS: [f32; 4] = [120.0, 300.0, 560.0, 820.3];
const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
const HEBREW: &str = "אבגדהוזחטיכלמנסעפצקרשתםןץףך";
/// With a symbol that the Thai face has too, as faces of different scripts share symbols.
const DEVANAGARI: &str = "अआइकखगचजटडतदनपबमयरलवशसहािीुूेोंः्▲";

/// Where the faces for scripts that the interface's own faces lack come from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fallback {
    /// They are in the families from the start.
    Installed,
    /// They are packed: the stack unpacks each for the first character that needs it.
    Packed,
    /// A font provider finds each for the characters that need it.
    Found,
    /// There are none but those for symbols: other characters draw as boxes.
    Missing,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Setup {
    pub(super) fallback: Fallback,
    pub(super) language: &'static str,
    pub(super) direction: Direction,
    pub(super) scale: f32,
    pub(super) text_size: TextSize,
}

pub(super) const PLAIN: Setup =
    Setup { fallback: Fallback::Installed, language: "en", direction: Direction::Ltr, scale: 1.0, text_size: TextSize::Small };

/// Boxes for Hebrew and for Devanagari: no test face of ours has them.
fn boxes(script: &'static str) -> &'static [u8] {
    static MADE: OnceLock<[Vec<u8>; 2]> = OnceLock::new();
    let all =
        MADE.get_or_init(|| [HEBREW, DEVANAGARI].map(|text| synthetic_ttf("Boxes", &text.chars().map(|c| (c, true)).collect::<Vec<_>>(), false)));
    if script == "Hebr" { &all[0] } else { &all[1] }
}

pub(super) fn faces() -> [EmbeddedFace; 5] {
    let face = |family, scripts, bytes| EmbeddedFace { family, style: "Regular", scripts, bytes, index: 0, role: None };
    [
        face("Test Arabic", &["Arab"], ARABIC),
        face("Test CJK", &["Hans", "Latn"], CJK),
        face("Test Thai", &["Thai"], THAI),
        face("Test Hebrew", &["Hebr"], boxes("Hebr")),
        face("Test Devanagari", &["Deva"], boxes("Deva")),
    ]
}

/// [`faces`] as a build packs them.
fn packed() -> &'static [PackedFace] {
    static MADE: OnceLock<Vec<PackedFace>> = OnceLock::new();
    MADE.get_or_init(|| {
        let pack =
            |face: &EmbeddedFace| PackedFace::new(face.family, face.style, face.scripts, PackedFont::leaked(face.bytes).expect("the face packs"));
        faces().iter().map(pack).collect()
    })
}

pub(super) fn stack(setup: Setup) -> UiFonts<'static> {
    let own = |name: &str| (**deflated_default_definitions().font_data.get(name).expect("a default face")).clone();
    let fonts = UiFonts::new(&I18nScripts)
        .app_face("Inter", own("Inter-Regular"), &[FontRef::proportional()])
        .app_face("Inter strong", own("Inter-SemiBold"), &[FontRef::named(SEMIBOLD)])
        .app_face("Mono", own("Hack"), &[FontRef::monospace()])
        .family(Family::named(SEMIBOLD).weight(600))
        .languages(&["en", "tr", "de", "ar"])
        .ui_language(setup.language);
    match setup.fallback {
        Fallback::Installed => fonts.craft_faces(&faces()).system_fonts(SystemFonts::Off),
        Fallback::Packed => fonts.packed_faces(packed()).system_fonts(SystemFonts::Off),
        Fallback::Missing => fonts.system_fonts(SystemFonts::Off),
        Fallback::Found => {
            let mut found = FaceList::default();
            // The Thai face is asked last: it has Latin letters and symbols too.
            let names = ["Test Arabic", "Test CJK", "Test Hebrew", "Test Devanagari", "Test Thai"];
            faces().iter().for_each(|face| found.insert(face.family, FontData::from_static(face.bytes)));
            found.set_chain(FontRef::proportional(), names.map(str::to_owned).into());
            fonts.system_provider(Arc::new(found))
        }
    }
}

/// A context set up as an app sets up its window's, and a worker its own.
pub(super) struct App {
    pub(super) frames: Frames,
    tokens: Arc<UiTokens>,
    direction: Direction,
}

impl App {
    pub(super) fn new(setup: Setup) -> Self {
        Self::with_fonts(setup, &stack(setup))
    }

    pub(super) fn with_fonts(setup: Setup, fonts: &UiFonts<'_>) -> Self {
        Self::on(Frames::new(), setup, fonts)
    }

    /// The app on `frames`, whose context may have its fonts already.
    pub(super) fn on(frames: Frames, setup: Setup, fonts: &UiFonts<'_>) -> Self {
        Self::with_jobs(frames, setup, fonts, Arc::new(InlineJobs))
    }

    pub(super) fn with_jobs(mut frames: Frames, setup: Setup, fonts: &UiFonts<'_>, jobs: Arc<dyn Jobs>) -> Self {
        let catalogs = ["tr", "de", "ar"].map(|code| (code.to_owned(), String::new(), "\tCut\tCut it\n".to_owned()));
        let (i18n, _) = I18n::from_owned(catalogs, &["tr", "de", "ar"]);
        let i18n = Arc::new(i18n);
        let language = i18n.from_code(setup.language).expect("a language of the app");
        let host = Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(i18n).jobs(jobs).build();
        frames.host(Arc::new(host.with_lang(language)));
        let mut root = RootEnv::new().direction(setup.direction);
        root.text_size = setup.text_size;
        frames.root(root);
        frames.pixels_per_point(setup.scale);
        fonts.install(&frames.ctx);
        let mut shown = None;
        frames.idle(2, |ui| shown = Some(Arc::clone(&craft_ui::runtime::env::Env::of(ui).tokens)));
        App { frames, tokens: shown.expect("a frame ran"), direction: setup.direction }
    }

    /// Runs a pass in which `f` measures and paints with the context's fonts; also returns the texts painted.
    pub(super) fn pass<R>(&mut self, mut f: impl FnMut(&mut FontsMeasure, &Draw<'_>) -> R) -> (R, Vec<(egui::Pos2, Arc<egui::Galley>)>) {
        let (ctx, tokens, direction) = (self.frames.ctx.clone(), Arc::clone(&self.tokens), self.direction);
        let mut out = None;
        let (shapes, _) = paint_frame(&mut self.frames, &self.tokens, direction, Ink::default(), |draw| {
            out = Some(f(&mut FontsMeasure::new(&ctx, Arc::clone(&tokens), direction), draw));
        });
        let texts = shapes.into_iter().filter_map(|shape| if let Shape::Text(text) = shape { Some((text.pos, text.galley)) } else { None });
        (out.expect("the pass ran"), texts.collect())
    }

    pub(super) fn identity(&mut self) -> MeasureId {
        self.pass(|measure, _| id(measure)).0
    }

    pub(super) fn measured(&mut self, cases: &[(TextSpec, f32)]) -> (MeasureId, Vec<TextExtent>) {
        self.pass(|measure, _| {
            let sizes = cases.iter().map(|(text, width)| measure.measure(text, *width)).collect();
            (id(measure), sizes)
        })
        .0
    }
}

pub(super) fn id(measure: &FontsMeasure) -> MeasureId {
    measure.identity().expect("a measure of a context knows its fonts")
}

/// All that a painter can add to a stretch.
fn loud(paint: u32) -> SpanPaint {
    let mut look = SpanPaint::new().highlight().underline().strikethrough().flag(Tone::Bad);
    look = look.tone(Tone::Warn).background(Tone::Accent).dotted(Tone::Info);
    look.muted = paint % 2 == 1;
    look.shortcut = paint % 3 == 1;
    look.link = !paint.is_multiple_of(5);
    look
}

/// Paints `text` in `room` with its top left at `at`, and returns the layout.
fn paint(draw: &Draw<'_>, at: egui::Pos2, room: f32, text: &PlanText<'_>) -> TextLayout {
    draw.plan_text(Rect::from_min_size(at, vec2(room, 10.0)), room, text)
}

fn span(text: &str, set: impl FnOnce(&mut TextSpan)) -> TextSpan {
    let mut span = TextSpan::new(text);
    span.paint = text.len() as u32;
    set(&mut span);
    span
}

/// Texts of every kind a row can hold, each with its name.
pub(super) fn texts() -> Vec<(&'static str, TextSpec)> {
    let plain = |text: &str| TextSpec::spans(vec![span(text, |_| {})]);
    let prose = "The quick brown fox jumps over the lazy dog, then reads “a well-known/path” twice; naïve façades cost €12.50. ";
    let mut all: Vec<(&'static str, TextSpec)> = vec![
        ("latin", plain(&prose.repeat(4))),
        ("cyrillic and greek", plain(&"Съешь же ещё этих мягких булок. Ξεσκεπάζω την ψυχοφθόρα βδελυγμία. ".repeat(3))),
        ("long word", plain(&format!("see {} there", "abcdefghij".repeat(30)))),
        ("only a long word", plain(&"Wmil".repeat(90))),
        ("empty", plain("")),
        ("no spans", TextSpec::spans(Vec::new())),
        ("empty spans", TextSpec::spans(vec![span("", |_| {}), span("", |span| span.mono = true)])),
        ("spaces", plain("     ")),
        ("trailing newline", plain("one line and another\n")),
        ("only newlines", plain("\n\n\n")),
        ("crlf", plain("first line\r\nsecond line\r\n\r\nfourth")),
        ("lone cr", plain("first\rsecond\rthird\r")),
        ("form feed and vertical tab", plain("first\u{0C}second\u{0B}third\u{85}fourth\u{0C}")),
        ("line and paragraph separators", plain("first\u{2028}second\u{2029}third\u{2028}")),
        ("arabic", plain(&"في عام العربي مرة عالم ".repeat(12))),
        ("hebrew and latin", plain(&"שלום world, קובץ report.pdf נשמר. ".repeat(6))),
        ("devanagari", plain(&"नमस्ते दुनिया यह एक लंबा वाक्य है ".repeat(6))),
        ("thai", plain(&"ภาษาไทยเป็นภาษาที่ไม่มีช่องว่างระหว่างคำ".repeat(5))),
        ("cjk", plain(&"漢文名称の中文本件、語アイフル한。".repeat(8))),
        ("emoji", plain(&"Done 🎉 ok 👍🏽 family 👨‍👩‍👧‍👦 flag 🇩🇪 heart ❤️ ☰ ⊞ 🔍 ⇧ ▸ ".repeat(4))),
        ("isolates", plain("\u{2068}שלום\u{2069} and \u{2066}left\u{2069} \u{200f}mark")),
        ("mixed paragraphs", plain("English first\nשלום עולם\n\n123\nالعربي في\nlast one")),
        ("zero width and soft hyphens", plain(&"zero\u{200b}width\u{00ad}soft\u{2060}joined\u{feff} ".repeat(9))),
    ];
    all.push(("capitals of a role", plain(&"istanbul ılık straße ŉ ﬁle ".repeat(5)).role(TypeRole::SectionCaption)));
    let mut capitals = plain(&"istanbul ılık straße groß ﬂ ".repeat(5));
    capitals.case = Some(LetterCase::Upper);
    all.push(("capitals of a text", capitals));
    let code = |text: &str| TextSpec::spans(vec![span(text, |span| span.mono = true)]);
    let mut lines = code("fn main() {\n\tlet x = \"tab\there\";\n\t\tcall(x,\ty);\n}\n").wrap(TextWrap::Line);
    lines.ltr = true;
    all.push(("code", lines));
    all.push(("code with arabic and emoji", code("let s = \"العربي\"; // 漢文 🔍 ☰\n\tnext(s);")));
    let mut rich = TextSpec::spans(vec![
        span("Plain, ", |_| {}),
        span("bold and ", |span| span.strong = true),
        span("italic", |span| span.italic = true),
        span("let code = 1;", |span| span.mono = true),
        span(" at size ", |span| (span.mono, span.role_size) = (true, true)),
        span("12:34 ", |span| span.tabular = true),
        span("both of them with a line that goes on. ", |span| (span.strong, span.italic) = (true, true)),
        span("漢文 العربي ไทย ", |span| span.strong = true),
    ]);
    let twice = [rich.spans.clone(), rich.spans.clone(), rich.spans].concat();
    rich.spans = twice;
    all.push(("bold, italic and mono", rich.clone()));
    all.push(("a title", rich.role(TypeRole::Title)));
    let sized = |text: &str, role, mono| {
        span(text, |span| {
            (span.role, span.mono, span.role_size) = (Some(role), mono, mono);
        })
    };
    let sizes = vec![
        sized("Small words first, ", TypeRole::Caption, false),
        sized("then a heading 漢文 ", TypeRole::Heading, false),
        sized("code_of_its_size() ", TypeRole::Body, true),
        span("and the rest in the size of the text, until the line is full. ", |_| {}),
    ];
    all.push(("several sizes in a line", TextSpec::spans([sizes.clone(), sizes].concat()).role(TypeRole::Label)));
    all.extend(mixed(24));
    all
}

/// `count` texts put together from pieces of every script, in stretches of any style.
fn mixed(count: usize) -> Vec<(&'static str, TextSpec)> {
    const PIECES: [&str; 18] = [
        "word ",
        "of ",
        "supercalifragilisticexpialidocious",
        "\n",
        "\t",
        "a-b/c.d,",
        "عام ",
        "العربي",
        "שלום ",
        "नमस्ते ",
        "ภาษาไทย",
        "漢文名称",
        "🎉",
        "👍🏽",
        "e\u{301}\u{323}",
        " ",
        "12:45 ",
        "\r\n",
    ];
    let roles = [TypeRole::Body, TypeRole::Label, TypeRole::Heading, TypeRole::SectionCaption, TypeRole::BodyStrong];
    // The same draws in every run.
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut draw = move |most: usize| {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        ((state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % most
    };
    let one = |_| {
        let spans = (0..1 + draw(6)).map(|_| {
            let text: String = (0..draw(12)).map(|_| PIECES[draw(PIECES.len())]).collect();
            let style = draw(64);
            span(&text, |span| {
                (span.strong, span.italic, span.mono) = (style % 4 == 0, style % 5 == 0, style % 3 == 0);
                (span.role_size, span.tabular) = (style % 2 == 0, style % 7 == 0);
                span.role = roles.get(style % 11).copied();
            })
        });
        let mut text = TextSpec::spans(spans.collect()).role(roles[draw(roles.len())]);
        text.ltr = draw(4) == 0;
        ("mixed", text)
    };
    (0..count).map(one).collect()
}

/// [`texts`] with every wrap, and with sizes, line spacings and alignments that go round.
fn cases() -> Vec<(&'static str, TextSpec)> {
    let wraps = [TextWrap::Wrap, TextWrap::Line, TextWrap::Elide, TextWrap::Clamp(1), TextWrap::Clamp(3)];
    let spacings = [None, Some(1.4), Some(0.8), None, Some(1.0), Some(f32::NAN), Some(2.5)];
    let aligns = [Align::Min, Align::Center, Align::Max];
    let mut all = Vec::new();
    for (name, text) in texts() {
        for wrap in wraps {
            let mut text = text.clone().wrap(wrap);
            let at = all.len();
            text.line_spacing = spacings[at % spacings.len()];
            text.scale = [1.0, 1.3, 0.77][at % 3 * (at % 2)];
            text.align = aligns[at % aligns.len()];
            all.push((name, text));
        }
    }
    all
}

/// What is wrong with a text measured as `measured` and laid out by the painter as `painted`.
fn mismatch(measured: &TextExtent, painted: &TextLayout) -> Option<String> {
    let rows = &painted.galley.rows;
    if measured.size() != painted.size() || measured.lines() as usize != rows.len() {
        return Some(format!("measured {:?} in {} lines, painted {:?} in {}", measured.size(), measured.lines(), painted.size(), rows.len()));
    }
    for (at, row) in rows.iter().enumerate() {
        let end = measured.line_end(at)?;
        let next = rows.get(at + 1).map_or(painted.size().y, |next| next.pos.y);
        // A row's height and its place are rounded apart.
        if end != next || (row.pos.y + row.size.y - end).abs() > 0.1 {
            return Some(format!("line {at} of {} from {} ends at {end}, and the next is at {next}", row.size.y, row.pos.y));
        }
    }
    None
}

/// Every text, wrap, width, scale and direction, with each setup of fonts in turn: the painter's layout has the size, the
/// lines and the line ends that were measured, whatever it paints the text in, and so has a measure in another context on
/// another thread.
#[trial]
fn a_text_is_painted_at_the_size_it_was_measured_at_here_and_on_a_worker() {
    let mut wrong = Vec::new();
    let both = SCALES.into_iter().flat_map(|scale| [(scale, Direction::Ltr), (scale, Direction::Rtl)]);
    for (at, (scale, direction)) in both.enumerate() {
        let fallback = [Fallback::Installed, Fallback::Found, Fallback::Missing, Fallback::Packed][(at + at / 4) % 4];
        let setup = Setup { fallback, language: ["en", "tr", "de", "ar"][at / 2 % 4], direction, scale, ..PLAIN };
        let cases = cases();
        let sized: Vec<(TextSpec, f32)> = WIDTHS.iter().flat_map(|width| cases.iter().map(|(_, text)| (text.clone(), *width))).collect();
        let names: Vec<&str> = WIDTHS.iter().flat_map(|_| cases.iter().map(|(name, _)| *name)).collect();
        let mut app = App::new(setup);
        let ((id, here, painted), _) = app.pass(|measure, draw| {
            let here: Vec<TextExtent> = sized.iter().map(|(text, width)| measure.measure(text, *width)).collect();
            let painted: Vec<TextLayout> =
                sized.iter().map(|(text, width)| paint(draw, pos2(7.77, 0.0), *width, &PlanText::new(text, loud))).collect();
            (id(measure), here, painted)
        });
        for (at, (measured, painted)) in here.iter().zip(&painted).enumerate() {
            if let Some(why) = mismatch(measured, painted) {
                wrong.push(format!("{setup:?}, {} {:?} in {}: {why}", names[at], sized[at].0.wrap, sized[at].1));
            }
        }
        let (worker_id, there) = std::thread::scope(|scope| scope.spawn(|| App::new(setup).measured(&sized)).join().expect("the worker ran"));
        assert_eq!(id, worker_id, "{setup:?}");
        for (at, (here, there)) in here.iter().zip(&there).enumerate() {
            if here != there {
                wrong.push(format!("{setup:?}, {} {:?} in {}: {here:?} here and {there:?} on a worker", names[at], sized[at].0.wrap, sized[at].1));
            }
        }
    }
    assert!(wrong.is_empty(), "{} texts, the first: {:#?}", wrong.len(), &wrong[..wrong.len().min(12)]);
}

/// Paints the texts of `blocks` where the plan has them, in a row `width` wide whose reading start is at the side
/// `direction` gives. Returns each block with its rect and its layout.
fn paint_texts<'e>(
    draw: &Draw<'_>,
    (blocks, places): (&[PlanBlock], &'e [BlockExtent]),
    (left, right, top): (f32, f32, f32),
    direction: Direction,
    painted: &mut Vec<(&'e BlockExtent, Rect, TextLayout)>,
) {
    for (block, at) in blocks.iter().zip(places) {
        let edge = |from: f32| if direction == Direction::Rtl { right - from } else { left + from };
        let (start, end) = (edge(at.start), edge(at.start + at.room));
        let rect = Rect::from_x_y_ranges(start.min(end)..=start.max(end), top + at.top..=top + at.top + at.extent);
        match block {
            PlanBlock::Text(text) => painted.push((at, rect, draw.plan_text(rect, at.room, &PlanText::new(text, loud)))),
            PlanBlock::Code { text, .. } => {
                let (text, whole) = (text.unwrapped(), &at.children[0]);
                let rect = Rect::from_min_size(rect.min, vec2(whole.width, whole.extent));
                painted.push((whole, rect, draw.plan_text(rect, whole.room, &PlanText::new(&text, loud))));
            }
            PlanBlock::Lead { blocks, .. } => {
                paint_texts(draw, (blocks, &at.children[1..]), (rect.left(), rect.right(), rect.top()), direction, painted);
            }
            PlanBlock::Card { blocks, .. } | PlanBlock::Clamp { blocks, .. } => {
                paint_texts(draw, (blocks, &at.children), (rect.left(), rect.right(), rect.top()), direction, painted);
            }
            _ => {}
        }
    }
}

/// Rows of the texts, some in a card, painted where the plan has them: each text covers the rect of its block, and the row
/// ends where the last one does.
#[trial]
fn a_row_painted_from_its_plan_is_as_high_as_the_plan_says() {
    let part = |extent| PlanBlock::Fixed(FixedPart { extent, part: PartKey::new("part").into() });
    for (scale, direction) in SCALES.into_iter().flat_map(|scale| [(scale, Direction::Ltr), (scale, Direction::Rtl)]) {
        let mut app = App::new(Setup { fallback: Fallback::Installed, direction, scale, ..PLAIN });
        let cases = cases();
        for (at, row) in cases.chunks(6).enumerate() {
            let mut texts: Vec<PlanBlock> = row.iter().map(|(_, text)| PlanBlock::Text(text.clone())).collect();
            if let Some(PlanBlock::Text(text)) = texts.get_mut(1) {
                (text.indent, text.max_width) = (17.3, Some(211.7));
            }
            // At least one text stays out of the card, and ends the row.
            let mut inside = texts.split_off(texts.len().div_ceil(2));
            // One is code, and one is open under its "Show less" beside a lead.
            if let Some(PlanBlock::Text(text)) = inside.pop() {
                inside.push(PlanBlock::Code { text, bar: 8.0, part: PartKey::new("code").into() });
            }
            if let Some(first) = inside.first_mut() {
                let more = FixedPart { extent: 12.0, part: PartKey::new("more").into() };
                let open = PlanBlock::Clamp { max_extent: 30.0, more, is_open: true, blocks: vec![first.clone()].into() };
                *first = PlanBlock::Lead { size: vec2(15.0, 19.0), part: PartKey::new("icon").into(), gap: 6.0, blocks: vec![open].into() };
            }
            let card = PlanBlock::Card { inset: Insets::new(9.0, 7.5, 6.0, 5.25), max_width: Some(400.0), paint: 0, blocks: inside.into() };
            let plan = RowPlan::new([vec![part(11.4), card, PlanBlock::Gap(3.3)], texts].concat());
            let width = WIDTHS[at % WIDTHS.len()];
            let ((placed, painted), shown) = app.pass(|measure, draw| {
                let key = ExtentKey::new(width, scale, id(measure)).faces(measure.faces());
                let placed = plan.extent_for(&key, measure, &mut PlanMemo::default()).expect("no face is loaded").into_placed();
                let mut painted = Vec::new();
                paint_texts(draw, (&plan.blocks, &placed.blocks), (0.0, key.width(), 0.0), direction, &mut painted);
                let painted: Vec<_> = painted.into_iter().map(|(at, rect, layout)| (at.clone(), rect, layout)).collect();
                (placed, painted)
            });
            for (block, rect, layout) in &painted {
                let what = || format!("{direction:?} at {scale} in {width}: {:?}", layout.galley.text());
                assert_eq!((layout.size().y, layout.galley.rows.len()), (block.extent, block.lines as usize), "{}", what());
                assert_eq!(layout.size().x.min(block.room), block.width, "{}", what());
                // What draws nothing is not painted.
                if let Some((at, _)) = shown.iter().find(|(_, galley)| Arc::ptr_eq(galley, &layout.galley)) {
                    assert_eq!(at.y, rect.top(), "{}", what());
                }
            }
            let last = placed.blocks.last().expect("a block");
            let (_, rect, layout) = painted.last().expect("a text");
            assert_eq!(placed.extent, last.top + last.extent);
            assert_eq!(rect.top() + layout.size().y, placed.extent, "{direction:?} at {scale} in {width}");
        }
    }
}

/// Texts cut into stretches of one style where a look can change: pairs that kern, words that join, and a text that wraps.
fn cut_texts() -> Vec<TextSpec> {
    let cut = |pieces: &[&str]| TextSpec::spans(pieces.iter().map(|piece| TextSpan::new(*piece)).collect());
    let kerned = "To AV Ty We. LT AWAY Yo, fjord office Tr".repeat(5);
    let letters: Vec<String> = kerned.chars().map(String::from).collect();
    let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
    let words: Vec<&str> = kerned.split_inclusive(' ').flat_map(|word| word.split_at_checked(1).map_or(vec![word], |(a, b)| vec![a, b])).collect();
    let arabic = ["الع", "ربي", " في ", "عا", "م م", "رة "].repeat(8);
    vec![
        cut(&["T", "o AV"]),
        cut(&["A", "V", "A"]),
        cut(&words),
        cut(&letters),
        cut(&arabic),
        cut(&["", "To", "", " AV", ""]),
        cut(&["e", "\u{301}T", "o"]),
    ]
}

/// Whatever each stretch is painted in, a text keeps the size and the lines that were measured, in every width: also where
/// a look ends in the middle of a kerned pair or of a word whose letters join.
#[trial]
fn no_look_of_a_stretch_changes_a_size() {
    let plain = SpanPaint::new;
    let looks = [
        plain(),
        plain().muted(),
        plain().shortcut(),
        plain().highlight(),
        plain().underline(),
        plain().strikethrough(),
        plain().link(),
        plain().flag(Tone::Bad),
        plain().tone(Tone::Accent),
        plain().background(Tone::Warn),
        plain().dotted(Tone::Info),
    ];
    let mut app = App::new(PLAIN);
    let wrong = app.pass(|measure, draw| {
        let mut wrong = Vec::new();
        for mut text in cut_texts() {
            text.spans.iter_mut().enumerate().for_each(|(at, span)| span.paint = at as u32);
            let widths: Vec<f32> = if text.spans.len() < 9 { vec![20.0, 300.0] } else { (150..=700).map(|width| width as f32).collect() };
            for (at, width) in widths.into_iter().enumerate() {
                for wrap in [TextWrap::Wrap, TextWrap::Elide] {
                    // Every look in turn over all the widths, and all of them in a short text.
                    let looks = if text.spans.len() < 9 { &looks[..] } else { &looks[at % looks.len()..][..1] };
                    let text = text.clone().wrap(wrap);
                    let measured = measure.measure(&text, width);
                    for look in looks {
                        let some = |paint: u32| if paint % 2 == 1 { *look } else { SpanPaint::new() };
                        let marks = [(1..4, MarkKind::Match), (3..9, MarkKind::CurrentMatch), (0..usize::MAX, MarkKind::Located)];
                        let colored = PlanText::new(&text, some).link_color(egui::Color32::RED).marks(marks);
                        wrong.extend(
                            mismatch(&measured, &paint(draw, pos2(0.0, 0.0), width, &colored)).map(|why| format!("{look:?} in {width}: {why}")),
                        );
                    }
                }
            }
        }
        wrong
    });
    assert!(wrong.0.is_empty(), "{} texts, the first: {:#?}", wrong.0.len(), &wrong.0[..wrong.0.len().min(6)]);
}

/// A mark covers the letters it is of and no others, whatever spans, lines and capitals they are in, and is painted under
/// them: the galley of the text is the same one.
#[trial]
fn a_mark_covers_its_letters_and_lays_nothing_out() {
    let mut text = TextSpec::spans(vec![TextSpan::new("see the stra"), TextSpan::new("ße and "), TextSpan::new("the end")]);
    let written: String = text.spans.iter().map(|span| span.text.as_str()).collect();
    for case in [None, Some(LetterCase::Upper)] {
        text.case = case;
        let ((plain, marked), shown) = App::new(PLAIN).pass(|_, draw| {
            let at = |word: &str| written.find(word).map(|from| from..from + word.len()).expect("a word of the text");
            let marks = [(at("straße"), MarkKind::Match), (at("and"), MarkKind::CurrentMatch), (at("end"), MarkKind::Located)];
            let plain = PlanText::new(&text, |_| SpanPaint::new());
            // In this room there is a line for about two words.
            let (layout, marked) = (paint(draw, pos2(0.0, 0.0), 90.0, &plain), plain.clone().marks(marks));
            let under = paint(draw, pos2(0.0, 0.0), 90.0, &marked);
            let places = marked.mark_rects(&under);
            (layout, (under, places))
        });
        let (layout, places) = marked;
        assert!(Arc::ptr_eq(&plain.galley, &layout.galley), "{case:?}: the text was laid out again");
        assert_eq!(shown.iter().filter(|(_, galley)| Arc::ptr_eq(galley, &layout.galley)).count(), 2);
        // The letters in the middle of each mark, by the galley.
        let covered = |nth: usize| -> String {
            let rects: Vec<Rect> = places.iter().filter(|((mark, _), _)| *mark == nth).map(|(_, rect)| *rect).collect();
            let rows = layout.galley.rows.iter();
            let glyphs = rows.flat_map(|row| {
                row.glyphs.iter().map(move |glyph| (glyph.chr, row.pos + vec2(glyph.pos.x + glyph.advance_width / 2.0, row.size.y / 2.0)))
            });
            glyphs.filter(|(_, at)| rects.iter().any(|rect| rect.contains(*at))).map(|(chr, _)| chr).collect()
        };
        let words = if case.is_none() { ["straße", "and", "end"] } else { ["STRASSE", "AND", "END"] };
        assert_eq!([covered(0), covered(1), covered(2)], words, "{case:?}: {places:?}");
    }
}

/// A text whose longest line fills its room to the last bit keeps its lines wherever it is painted: the edges of its rect
/// are rounded, and their difference can be less than the room.
#[trial]
fn a_text_that_just_fits_keeps_its_lines_wherever_it_is_painted() {
    let prose = "Every line of this text ends where the next word would not fit any more, and one of them fills the room. ".repeat(3);
    for scale in [1.0, 1.25, 1.5] {
        let mut app = App::new(Setup { scale, ..PLAIN });
        app.pass(|measure, draw| {
            for wrap in [TextWrap::Wrap, TextWrap::Clamp(3), TextWrap::Elide, TextWrap::Line] {
                let text = if wrap == TextWrap::Elide { TextSpec::new("A name that fits") } else { TextSpec::new(prose.as_str()) }.wrap(wrap);
                for from in (100..420).step_by(3) {
                    // As wide as the longest line, so that one fits exactly.
                    let first = if wrap == TextWrap::Elide { f32::INFINITY } else { from as f32 };
                    let room = measure.measure(&text, first).size().x;
                    let measured = measure.measure(&text, room);
                    // A cut line takes in less of the text where the ellipsis has less room.
                    assert!(measured.size().x == room || matches!(wrap, TextWrap::Clamp(_)), "{wrap:?} from {from} at {scale}");
                    for left in [0.0, 100.3, 7.77, 1234.567] {
                        let at = pos2(left, 0.0);
                        let painted = paint(draw, at, room, &PlanText::new(&text, loud));
                        assert_eq!(mismatch(&measured, &painted), None, "{wrap:?} in {room} at {left}, scale {scale}");
                        let other = draw.text(Rect::from_x_y_ranges(left..=left + room, 0.0..=10.0), &TextRun::new(prose.as_str()).wrap(Wrap::Wrap));
                        let whole = draw.text(Rect::from_x_y_ranges(0.0..=room, 0.0..=10.0), &TextRun::new(prose.as_str()).wrap(Wrap::Wrap));
                        assert_eq!(other.size(), whole.size(), "a run in {room} at {left}, scale {scale}");
                    }
                }
            }
        });
    }
}

/// The size of a text does not depend on where its lines sit, and a spec is laid out as its fields say.
#[trial]
fn a_plan_text_is_laid_out_as_its_fields_say() {
    let mut app = App::new(PLAIN);
    app.pass(|measure, _| {
        for (name, text) in cases() {
            let mut moved = text.clone();
            let sizes = [Align::Min, Align::Center, Align::Max].map(|align| {
                moved.align = align;
                measure.measure(&moved, 300.0)
            });
            assert!(sizes.iter().all(|size| *size == sizes[0]), "{name}");
        }
    });
    let mut text = TextSpec::spans(vec![
        span("a", |span| (span.strong, span.italic) = (true, true)),
        span("b", |span| (span.mono, span.role_size, span.tabular) = (true, true, true)),
    ]);
    let all = |run: TextRun<'static>, align: HAlign| {
        let mut run = run.role(TypeRole::Title).align(align).size_scale(1.3).line_spacing(1.4);
        run.ltr = true;
        run
    };
    (text.role, text.scale, text.line_spacing, text.ltr) = (TypeRole::Title, 1.3, Some(1.4), true);
    let spans = || vec![Span::new("a").strong().italic(), Span::new("b").mono().at_role_size().tabular()];
    let pairs = [
        (TextWrap::Wrap, Wrap::Wrap, Align::Min, HAlign::Start),
        (TextWrap::Line, Wrap::Line, Align::Center, HAlign::Center),
        (TextWrap::Elide, Wrap::Elide, Align::Max, HAlign::End),
        (TextWrap::Clamp(3), Wrap::Clamp(3), Align::Min, HAlign::Start),
    ];
    for (planned, wrap, from, align) in pairs {
        (text.wrap, text.align) = (planned, from);
        let (jobs, shown) = app.pass(|_, draw| {
            let planned = paint(draw, pos2(3.0, 0.0), 200.0, &PlanText::new(&text, |_| SpanPaint::new()));
            let rect = Rect::from_min_size(pos2(3.0, 0.0), vec2(200.0, 0.0));
            let run = draw.text(rect, &all(TextRun::spans(spans()), align).wrap(wrap));
            (planned.galley.job.clone(), run.galley.job.clone())
        });
        assert_eq!(jobs.0, jobs.1, "{planned:?}");
        assert_eq!(shown[0].0, shown[1].0, "the place of {planned:?} at {from:?}");
    }
    text.case = Some(LetterCase::Upper);
    let ((capitals, given), _) = app.pass(|_, draw| {
        let planned = paint(draw, pos2(0.0, 0.0), 200.0, &PlanText::new(&text, |_| SpanPaint::new()));
        (planned.galley.text().to_owned(), planned.galley.job.sections.len())
    });
    assert_eq!((capitals.as_str(), given), ("AB", 2));
}

/// Two contexts set up alike have measures of one identity, and one of another language, direction, scale or text size has
/// another. A measure made from what a `Ui` shows is the one of its context.
#[trial]
fn a_measure_is_known_by_all_that_changes_a_size() {
    let mut ids = vec![
        PLAIN,
        Setup { language: "tr", ..PLAIN },
        Setup { direction: Direction::Rtl, ..PLAIN },
        Setup { scale: 1.25, ..PLAIN },
        Setup { text_size: TextSize::Large, ..PLAIN },
        Setup { fallback: Fallback::Missing, ..PLAIN },
    ]
    .into_iter()
    .map(|setup| {
        let mut app = App::new(setup);
        let id = app.identity();
        assert_eq!(id, App::new(setup).identity(), "{setup:?}");
        let mut of = None;
        app.frames.frame(Vec::new(), |ui| of = FontsMeasure::of(ui).identity());
        assert_eq!(of, Some(id), "{setup:?}");
        id.0
    })
    .collect::<Vec<_>>();
    let mut app = App::new(PLAIN);
    let mut named = None;
    app.frames.frame(Vec::new(), |ui| named = FontsMeasure::of(ui).line_breaker("words 1").identity().map(|id| id.0));
    ids.extend(named);
    // Fonts that egui is told to place on whole pixels only.
    app.frames.ctx.all_styles_mut(|style| style.visuals.text_options.subpixel_binning = !style.visuals.text_options.subpixel_binning);
    app.frames.idle(1, |_| {});
    ids.push(app.identity().0);
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
}
