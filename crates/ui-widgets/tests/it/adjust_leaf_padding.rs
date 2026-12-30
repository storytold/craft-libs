//! The padding an app gives the style of a component whose height follows its width goes around it: the component is
//! measured in the room the padding leaves, as it is drawn.

use craft_behavior::{Flow, IconId, Insets, Proposal};
use craft_theme::variant::Tone;
use craft_ui::choice::{Segmented, SegmentedLayout, SegmentedStyle};
use craft_ui::contract::{Bind, Entry, Props as _, Show, ShowContainer as _, Sizing};
use craft_ui::display::{Elide, Picture, PictureSize, PictureStyle, Text, TextStyle};
use craft_ui::fonts::FontRef;
use craft_ui::layout_components::Stack;
use craft_ui::list::ThumbAspect;
use craft_ui::notices::{Notice, NoticeLayout, NoticeStyle};
use craft_ui::primitives::DocRun;
use craft_ui::runtime::env::{Direction, Overrides, with_env};
use craft_ui::style::{Adjust, DataColor, TypeRole};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{DetailText, DetailTextStyle, RunWord, SelectableStyle, SelectableText, WordRun, WordRunStyle, WordState};
use egui::{Color32, Rect, Ui, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The size of `SIDES`.
const AROUND: Vec2 = vec2(60.0, 12.0);
const SIDES: Insets = Insets::new(42.0, 18.0, 8.0, 4.0);
const WORDS: &str = "Check that the website is signed in before you go on with this";

static TEXT: Adjust<TextStyle> = Adjust::new("test.text-sides", |style, _| style.metrics.padding = SIDES);
static DETAIL: Adjust<DetailTextStyle> = Adjust::new("test.detail-sides", |style, _| style.metrics.padding = SIDES);
static SELECTABLE: Adjust<SelectableStyle> = Adjust::new("test.selectable-sides", |style, _| style.metrics.padding = SIDES);
static RUN: Adjust<WordRunStyle> = Adjust::new("test.run-sides", |style, _| style.metrics.padding = SIDES);
static PICTURE: Adjust<PictureStyle> = Adjust::new("test.picture-around", |style, _| style.metrics.padding = Insets::uniform(12.0));

fn padded(scope: &mut Overrides) {
    scope.adjust(&TEXT).adjust(&DETAIL).adjust(&SELECTABLE).adjust(&RUN).adjust(&PICTURE);
}

/// A text of `WORDS` and where it shows it.
type Shown = fn(&mut Ui) -> Rect;

const TEXTS: [(&str, Shown); 5] = [
    ("Text", |ui| Text::new(WORDS).show(ui).rect),
    ("Text that grows", |ui| Text::new(WORDS).grow_to(TypeRole::Title).show(ui).rect),
    ("DetailText", |ui| DetailText::new(WORDS, "Details").wraps().show(ui).rect),
    ("SelectableText", |ui| SelectableText::new("Hint", WORDS).multiline().show(ui).rect),
    ("WordRun", |ui| {
        let word = |(key, text): (usize, &str)| RunWord { key, text: text.to_owned(), state: WordState::Normal };
        let words: Vec<RunWord<usize>> = WORDS.split(' ').enumerate().map(word).collect();
        WordRun::new("Hint", &words, Bind::given(None)).show(ui).edit.response.rect
    }),
];

/// Every line of a padded text lies inside the padding, and the container sized from its content holds the text's rect,
/// in each width from one that breaks the text often to one that doesn't, in both directions.
#[trial]
fn a_padded_text_holds_its_lines_in_a_container_sized_by_it() {
    let cases = [Direction::Ltr, Direction::Rtl].into_iter().flat_map(|direction| TEXTS.map(|(name, show)| (direction, name, show)));
    for (direction, name, show) in cases {
        let mut heights = Vec::new();
        for width in (200..=560).step_by(90) {
            let seen = Rc::new(Cell::new([Rect::NOTHING; 2]));
            let out = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                with_env(ui, padded, |ui| {
                    let stack = Stack::new().sizing(Sizing::Content).show(ui, |ui, _| show(ui));
                    out.set([stack.output.rect, stack.inner.expect("the body runs")]);
                });
            });
            fixture.room(vec2(width as f32, 400.0)).direction(direction).settle();
            let [stack, text] = seen.get();
            let inside = Flow::new(text, direction == Direction::Rtl).inset(SIDES).expand(0.5);
            let drawn = fixture.texts().iter().fold(Rect::NOTHING, |all, run| all.union(run.rect));
            assert!(inside.contains_rect(drawn), "{name} {direction:?} at {width}: the lines {drawn:?} lie in {inside:?} of {text:?}");
            assert!(stack.expand(0.5).contains_rect(text), "{name} {direction:?} at {width}: {text:?} lies in its container {stack:?}");
            heights.push(text.height());
        }
        assert!(heights[0] > 1.5 * heights[heights.len() - 1], "{name}: the widths break it: {heights:?}");
    }
}

/// A padded text that a notice hosts takes the lines it shows, also one that grows to a larger role.
#[trial]
fn a_padded_text_in_a_notice_takes_the_lines_it_shows() {
    for largest in [TypeRole::Body, TypeRole::Title] {
        for width in (260..=600).step_by(20) {
            let mut fixture = Fixture::new(move |ui| {
                with_env(ui, padded, |ui| {
                    let notice = Notice::new(Tone::Info, "Low").layout(NoticeLayout::Card).sizing(Sizing::FillWidth);
                    let _ = notice.content(Text::new(WORDS).grow_to(largest), |_| ()).show(ui);
                });
            });
            fixture.window(vec2(width as f32, 400.0)).settle();
            let text = fixture.by_label(WORDS).expect("the hosted text").rect;
            let drawn = fixture.texts().iter().find(|run| run.text == WORDS).expect("the painted text").rect;
            assert!(text.expand(0.5).contains_rect(drawn), "{largest:?} at {width}: the lines {drawn:?} lie in the text {text:?}");
        }
    }
}

/// A picture that fits its room, or stands in the middle of it, stays in the room with its padding.
#[trial]
fn a_padded_picture_stays_in_its_room() {
    for extent in [PictureSize::Fit, PictureSize::FitCentred] {
        for size in [vec2(300.0, 120.0), vec2(120.0, 300.0)] {
            let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
            let out = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                with_env(ui, padded, |ui| {
                    let drawn = Cell::new(Rect::NOTHING);
                    let shown = ui.allocate_ui(size, |ui| {
                        let room = ui.available_rect_before_wrap();
                        let picture = Picture::painter("Preview", ThumbAspect::new(1, 1), |_, rect| drawn.set(rect)).extent(extent).show(ui);
                        [room, picture.rect]
                    });
                    let [room, picture] = shown.inner;
                    out.set([room, picture, drawn.get()]);
                });
            });
            fixture.room(Vec2::splat(600.0)).settle();
            let [room, picture, drawn] = seen.get();
            assert!(room.expand(0.02).contains_rect(picture), "{extent:?} in {size:?}: {picture:?} stays in {room:?}");
            assert!(drawn.is_positive() && picture.shrink(11.98).contains_rect(drawn), "{extent:?} in {size:?}: {drawn:?} in {picture:?}");
        }
    }
}

static SEGMENTED: Adjust<SegmentedStyle> = Adjust::new("test.segmented-sides", |style, _| style.metrics.padding = SIDES);
static NOTICE: Adjust<NoticeStyle> = Adjust::new("test.notice-sides", |style, _| {
    style.metrics.padding.start += SIDES.start;
    style.metrics.padding.end += SIDES.end;
    style.metrics.padding.top += SIDES.top;
    style.metrics.padding.bottom += SIDES.bottom;
});

/// How a host sizes a component `width` points wide at most.
#[derive(Clone, Copy, Debug)]
enum Host {
    /// A column that takes its width from its content offers the component no width of its own.
    ContentColumn,
    /// A place in the flow with a width.
    Flow,
    /// A composite asks for the size at a width.
    Width,
    /// A composite asks for the size in a room.
    Size,
}

/// Measures the component at a proposal, or shows it.
type Item = fn(&mut Ui, Option<Proposal>) -> Vec2;

fn item(ui: &mut Ui, at: Option<Proposal>, mut item: impl Show) -> Vec2 {
    match at {
        Some(proposal) => item.measure_in(ui, proposal),
        None => {
            let _ = item.show(ui);
            Vec2::ZERO
        }
    }
}

fn segmented(ui: &mut Ui, at: Option<Proposal>, layout: SegmentedLayout) -> Vec2 {
    let entries = ["Left", "Centre", "Right", "Justified"].map(|word| Entry::new(word, word));
    item(ui, at, Segmented::new("Align", Bind::given("Left"), &entries).layout(layout))
}

/// Every component of this crate that measures at the column's width where its parent offers none, except those whose
/// shared style has a padding there (`StatusCard`, an inset `SelectableText`).
const ITEMS: [(&str, Item); 11] = [
    ("Text", |ui, at| item(ui, at, Text::new(WORDS))),
    ("Text that grows", |ui, at| item(ui, at, Text::new(WORDS).grow_to(TypeRole::Title))),
    ("Text of spans", |ui, at| item(ui, at, Text::spans(&[DocRun::new(WORDS, FontRef::proportional(), 11.0, DataColor::new(Color32::GRAY))]))),
    ("Text on one line", |ui, at| item(ui, at, Text::new(WORDS).elide(Elide::End))),
    ("DetailText", |ui, at| item(ui, at, DetailText::new(WORDS, "Details").wraps())),
    ("SelectableText", |ui, at| item(ui, at, SelectableText::new("Hint", WORDS).multiline())),
    ("WordRun", |ui, at| {
        let word = |(key, text): (usize, &str)| RunWord { key, text: text.to_owned(), state: WordState::Normal };
        let words: Vec<RunWord<usize>> = WORDS.split(' ').enumerate().map(word).collect();
        item(ui, at, WordRun::new("Hint", &words, Bind::given(None)))
    }),
    ("Segmented", |ui, at| segmented(ui, at, SegmentedLayout::Wrap)),
    ("Segmented that folds", |ui, at| segmented(ui, at, SegmentedLayout::fold(IconId::new("more")))),
    ("Notice", |ui, at| item(ui, at, Notice::new(Tone::Info, WORDS))),
    ("Centred notice", |ui, at| item(ui, at, Notice::new(Tone::Info, WORDS).layout(NoticeLayout::Centred))),
];

/// The size `host` gives `show` in `width`, with the style `scope` sets.
fn size_in(host: Host, width: f32, scope: fn(&mut Overrides), show: Item) -> Vec2 {
    let seen = Rc::new(Cell::new(Vec2::ZERO));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        with_env(ui, scope, |ui| {
            out.set(match host {
                Host::Width => show(ui, Some(Proposal::Width(width))),
                Host::Size => show(ui, Some(Proposal::Size(vec2(width, 400.0)))),
                Host::Flow => ui.allocate_ui(vec2(width, 400.0), |ui| show(ui, None)).response.rect.size(),
                Host::ContentColumn => Stack::new().sizing(Sizing::Content).show(ui, |ui, _| show(ui, None)).output.rect.size(),
            });
        });
    });
    fixture.room(vec2(width, 400.0)).settle();
    seen.get()
}

/// A component with a padding, in a width larger by that padding, is larger by the padding and nothing else.
#[trial]
fn a_padding_adds_its_own_size_and_no_more() {
    let sides = |scope: &mut Overrides| {
        padded(scope);
        scope.adjust(&SEGMENTED).adjust(&NOTICE);
    };
    let mut wrong = Vec::new();
    for (name, show) in ITEMS {
        for host in [Host::ContentColumn, Host::Flow, Host::Width, Host::Size] {
            for width in [90.0, 210.0] {
                let plain = size_in(host, width, |_| (), show);
                let around = size_in(host, width + AROUND.x, sides, show);
                let more = around - plain - AROUND;
                if more.abs().max_elem() > 1.0 {
                    wrong.push(format!("{name}, {host:?} {width}: {plain:?}, with the padding {around:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
