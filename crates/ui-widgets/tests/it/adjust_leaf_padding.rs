//! The padding an app gives the style of a text or a picture goes around it: it is measured in the room the padding
//! leaves, as it is drawn.

use craft_behavior::Insets;
use craft_theme::variant::Tone;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Picture, PictureSize, PictureStyle, Text, TextStyle};
use craft_ui::layout_components::Stack;
use craft_ui::list::ThumbAspect;
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::style::{Adjust, TypeRole};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{DetailText, DetailTextStyle, RunWord, SelectableStyle, SelectableText, WordRun, WordRunStyle, WordState};
use egui::{Rect, Ui, Vec2, vec2};
use std::cell::Cell;
use std::rc::Rc;

const SIDES: Insets = Insets::horizontal(30.0);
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
type Show = fn(&mut Ui) -> Rect;

const TEXTS: [(&str, Show); 5] = [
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

/// Every line of a padded text lies in the text's rect, and the container sized from its content holds that rect, in
/// each width from one that breaks the text often to one that doesn't.
#[trial]
fn a_padded_text_holds_its_lines_in_a_container_sized_by_it() {
    for (name, show) in TEXTS {
        let mut heights = Vec::new();
        for width in (200..=560).step_by(20) {
            let seen = Rc::new(Cell::new([Rect::NOTHING; 2]));
            let out = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                with_env(ui, padded, |ui| {
                    let stack = Stack::new().sizing(Sizing::Content).show(ui, |ui, _| show(ui));
                    out.set([stack.output.rect, stack.inner.expect("the body runs")]);
                });
            });
            fixture.room(vec2(width as f32, 400.0)).settle();
            let [stack, text] = seen.get();
            let drawn = fixture.texts().iter().fold(Rect::NOTHING, |all, run| all.union(run.rect));
            assert!(text.expand(0.5).contains_rect(drawn), "{name} at {width}: the lines {drawn:?} lie in the text {text:?}");
            assert!(stack.expand(0.5).contains_rect(text), "{name} at {width}: the text {text:?} lies in its container {stack:?}");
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
