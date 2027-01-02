//! How a row too short for its children shares the shortfall: blank room in fields and selects goes before any
//! content, content made to be cut gives way before labels, and a wrapping text keeps its words whole; a row that
//! does not scroll drops a text it cannot show at its readable least. A `SpaceBetween` row that does not wrap takes
//! blank room first too, then narrows the texts that elide or wrap, and keeps the labels of its buttons, also of those
//! inside a container.

use craft_behavior::Proposal;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::{Button, Link};
use craft_ui::contract::{Bind, Entry, Gap, Props as _, RowAlign, Show as _, ShowContainer as _, Sizing, WrapWidth};
use craft_ui::display::{Elide, StatusCard, Text};
use craft_ui::fonts::FontRef;
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::primitives::{DocRun, Wrap};
use craft_ui::runtime::env::Env;
use craft_ui::style::{DataColor, TypeRole};
use craft_ui::testing::{Fixture, last_pass_measuring_runs, shrink_least_runs, trial};
use craft_ui::text::{DetailText, RunWord, SelectableText, TextField, WordRun, WordState};
use egui::{Color32, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const ROOM: Vec2 = Vec2::new(800.0, 600.0);
const SLACK: f32 = 0.5;

#[trial]
fn a_row_with_a_dropped_link_keeps_its_layout_between_frames() {
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            Button::new("Keep").show(ui);
            Link::new("A long elidable link").wrap(Wrap::ElidePath).show(ui);
        });
    });
    fixture.room(ROOM).settle();
    let keep_width = fixture.by_label("Keep").expect("the button is shown").rect.width();
    fixture.room(Vec2::new(keep_width + SLACK, ROOM.y)).settle();
    assert!(fixture.by_label("A long elidable link").is_none());
    assert!(fixture.by_label("Keep").is_some());
    fixture.frame(Vec::new());
    assert!(last_pass_measuring_runs(fixture.ctx()).is_empty());
}

/// The line beside the button of a row.
#[derive(Clone, Copy, Debug)]
enum Beside {
    Elided,
    Path,
    /// Document text cut to one line.
    ElidedSpans,
    Wrapped,
    /// Document text that wraps.
    Spans,
    WrappedLink,
    LinkInSentence,
    /// A link in Japanese, which a line breaks between two characters of.
    JapaneseLink,
    /// Selectable text of several lines.
    Selectable,
    Detail,
    /// A status card, whose text wraps inside its padding.
    Card,
    /// A search field, blank for the most part.
    Field,
    /// A search field that fills the row.
    FillingField,
}

const FOLDER: &str = "/Volumes/Shared Library/Typefaces/Licensed for Print/Condensed";
const SENTENCE: &str = "The fonts in this folder leave the list, and the files stay on the disk where they are.";
const JAPANESE: &str = "このフォルダーのフォントはリストから削除されますがファイルはディスクに残ります。";
const REMOVE: &str = "Remove Folder";

/// The lines that wrap.
const WRAPPING: [Beside; 8] = [
    Beside::Wrapped,
    Beside::Spans,
    Beside::WrappedLink,
    Beside::LinkInSentence,
    Beside::JapaneseLink,
    Beside::Selectable,
    Beside::Detail,
    Beside::Card,
];

/// `text` as document text.
fn spans(text: &'static str) -> Text {
    Text::spans(&[DocRun::new(text, FontRef::proportional(), 11.0, DataColor::new(Color32::GRAY))])
}

/// Shows the line `beside` and returns its rect.
fn show_line(ui: &mut egui::Ui, beside: Beside) -> Rect {
    match beside {
        Beside::Elided => Text::new(FOLDER).elide(Elide::End).show(ui).rect,
        Beside::Path => Link::new(FOLDER).wrap(Wrap::ElidePath).show(ui).rect,
        Beside::ElidedSpans => spans(FOLDER).elide(Elide::End).show(ui).rect,
        Beside::Wrapped => Text::new(SENTENCE).show(ui).rect,
        Beside::Spans => spans(SENTENCE).show(ui).rect,
        Beside::WrappedLink => Link::new(SENTENCE).wrap(Wrap::Wrap).show(ui).rect,
        Beside::LinkInSentence => {
            let (before, rest) = SENTENCE.split_at(SENTENCE.find("folder").expect("the sentence contains the link text 'folder'"));
            let (link, after) = rest.split_at("folder".len());
            Link::new(link).in_sentence(before, after).show(ui).rect
        }
        Beside::JapaneseLink => Link::new(JAPANESE).wrap(Wrap::Wrap).show(ui).rect,
        Beside::Selectable => SelectableText::new("Note", SENTENCE).multiline().show(ui).rect,
        Beside::Detail => DetailText::new(SENTENCE, "Details").wraps().show(ui).rect,
        Beside::Card => StatusCard::new(SENTENCE).role(TypeRole::Body).show(ui).rect,
        Beside::Field => TextField::search("Find", Bind::given(String::from("a"))).show(ui).response.rect,
        Beside::FillingField => TextField::search("Find", Bind::given(String::from("a"))).sizing(Sizing::FillWidth).show(ui).response.rect,
    }
}

/// `line_in_row` in a `SpaceBetween` row.
fn spread_line(width: f32, beside: Beside, button_first: bool, fill_row: bool) -> (Rect, Rect, bool, bool) {
    line_in_row(RowAlign::SpaceBetween, width, beside, button_first, fill_row)
}

/// The rects of the line and the button in a row `width` wide aligned by `align`, whether the button's label was cut,
/// and whether the settled frame measured.
fn line_in_row(align: RowAlign, width: f32, beside: Beside, button_first: bool, fill_row: bool) -> (Rect, Rect, bool, bool) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let row = Row::new().align(align);
        let row = if fill_row { row.fill_width() } else { row };
        let rects = row.show(ui, |ui, _| {
            let button = |ui: &mut egui::Ui| Button::new(REMOVE).show(ui).rect;
            let before = button_first.then(|| button(ui));
            let line = show_line(ui, beside);
            (line, before.unwrap_or_else(|| button(ui)))
        });
        if !ui.is_sizing_pass()
            && let Some(rects) = rects.inner
        {
            out.set(rects);
        }
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    let cut = !fixture.texts().iter().any(|text| text.text == REMOVE && !text.elided);
    let measured = !last_pass_measuring_runs(fixture.ctx()).is_empty();
    let (line, button) = seen.get();
    (line, button, cut, measured)
}

/// In a `SpaceBetween` row too short for a line and a button, the line gives way and the button keeps its label, on
/// either side of the line, also where the line alone would leave the button a part of its width.
#[trial]
fn a_line_gives_way_before_the_button_it_is_spread_from() {
    let cut = [Beside::Elided, Beside::Path, Beside::ElidedSpans, Beside::Field, Beside::FillingField];
    for beside in cut.into_iter().chain(WRAPPING) {
        for button_first in [false, true] {
            let (line, whole, cut, _) = spread_line(ROOM.x, beside, button_first, true);
            assert!(line.width() > 0.0 && whole.width() > 0.0 && !cut, "{beside:?}: both show whole in a wide row: {line:?} {whole:?}");
            for width in [280.0, 360.0, line.width() + whole.width() / 2.0] {
                let (short, button, cut, measured) = spread_line(width, beside, button_first, true);
                let dump = format!("{beside:?}, button first {button_first}, room {width}: line {short:?}, button {button:?}");
                assert!((button.width() - whole.width()).abs() <= SLACK && !cut, "the button is cut: {dump}");
                let (start, end) = if button_first { (button, short) } else { (short, button) };
                assert!(short.width() > 0.0 && start.right() <= end.left() && end.right() <= width + SLACK, "the row overlaps or overflows: {dump}");
                assert!(!measured, "a settled frame measures: {dump}");
            }
        }
    }
}

/// In a plain row too short for a text that wraps and a button, the text takes more lines and the button keeps its label.
#[trial]
fn a_text_wraps_before_the_button_beside_it_is_cut() {
    for beside in WRAPPING {
        for button_first in [false, true] {
            let (line, whole, cut, _) = line_in_row(RowAlign::Start, ROOM.x, beside, button_first, true);
            assert!(line.width() > 0.0 && whole.width() > 0.0 && !cut, "{beside:?}: both show whole in a wide row: {line:?} {whole:?}");
            for width in [280.0, 360.0, line.width() + whole.width() / 2.0] {
                let (short, button, cut, measured) = line_in_row(RowAlign::Start, width, beside, button_first, true);
                let dump = format!("{beside:?}, button first {button_first}, room {width}: line {short:?}, button {button:?}");
                assert!((button.width() - whole.width()).abs() <= SLACK && !cut, "the button is cut: {dump}");
                assert!(short.height() > line.height() && short.right().max(button.right()) <= width + SLACK, "the text does not wrap: {dump}");
                assert!(!measured, "a settled frame measures: {dump}");
            }
        }
    }
}

/// A button that is loading keeps its label as any other does, also with a second line under it that wraps.
#[trial]
fn a_text_wraps_before_the_label_of_a_loading_button_is_cut() {
    let shown = |room: f32| {
        let mut fixture = Fixture::new(|ui| {
            Row::new().fill_width().show(ui, |ui, _| {
                Text::new(SENTENCE).show(ui);
                Button::new(REMOVE).detail("Fonts stay on the disk").wrap_detail(true).loading(true).show(ui);
            });
        });
        fixture.room(Vec2::new(room, ROOM.y)).settle();
        fixture.by_label(REMOVE).map_or(0.0, |button| button.rect.width())
    };
    let whole = shown(ROOM.x);
    assert!(whole > 0.0, "the button shows in a wide row");
    for room in [300.0, 400.0, 500.0] {
        assert!((shown(room) - whole).abs() <= SLACK, "the button is {} of {whole} wide in {room}", shown(room));
    }
}

/// The least size of a status card counts the texts it reserves room for: a digit that reserves a sentence is as wide
/// as the sentence's widest word and as tall as the sentence broken there.
#[trial]
fn the_least_of_a_status_card_holds_the_texts_it_reserves() {
    let seen = Rc::new(Cell::new([Vec2::ZERO; 4]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let card = |text: &'static str| StatusCard::new(text).role(TypeRole::Body);
        let reserving = || card("3").reserve(TypeRole::Body, [SENTENCE]);
        out.set([
            card("3").measure_in(ui, Proposal::Min),
            card(SENTENCE).measure_in(ui, Proposal::Min),
            reserving().measure_in(ui, Proposal::Min),
            reserving().measure_in(ui, Proposal::Ideal),
        ]);
    });
    fixture.room(ROOM).settle();
    let [digit, sentence, least, ideal] = seen.get();
    assert!(digit.x > 0.0 && digit.x < sentence.x && digit.y < sentence.y, "a digit is smaller than a sentence: {digit:?} {sentence:?}");
    assert_eq!(least, sentence, "the reserved sentence sets the least");
    assert!(least.x < ideal.x && least.y > ideal.y, "the reserved sentence wraps at the least: {least:?} {ideal:?}");
}

/// A card as tall at its least as in a wide row, because it reserves room for a tall text, wraps before the button
/// beside it is cut.
#[trial]
fn a_card_that_reserves_a_tall_text_gives_way_before_the_button_beside_it() {
    for align in [RowAlign::Start, RowAlign::SpaceBetween] {
        let shown = |room: f32| {
            let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
            let out = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                Row::new().fill_width().align(align).show(ui, |ui, _| {
                    let card = StatusCard::new("Removing fonts").role(TypeRole::Body).reserve(TypeRole::Body, ["M\nM\nM\nM"]).show(ui).rect;
                    out.set((card, Button::new(REMOVE).show(ui).rect));
                });
            });
            fixture.room(Vec2::new(room, ROOM.y)).settle();
            seen.get()
        };
        let (card, whole) = shown(ROOM.x);
        assert!(card.width() > 0.0 && whole.width() > 0.0, "{align:?}: both show in a wide row: {card:?} {whole:?}");
        let (short, button) = shown(card.width() + whole.width() - 8.0);
        assert!((short.height() - card.height()).abs() <= SLACK, "{align:?}: the reserved text sets the height: {short:?} {card:?}");
        assert!(short.width() > 0.0 && short.width() < card.width(), "{align:?}: the card keeps its width: {short:?} {card:?}");
        assert!((button.width() - whole.width()).abs() <= SLACK, "{align:?}: the button is cut: {button:?} {whole:?}");
    }
}

/// A text that wraps and fills the height of a column takes no more of it than its lines at the column's width, so the
/// button under it stays inside the column.
#[trial]
fn a_wrapping_text_that_fills_a_column_leaves_room_for_the_button_under_it() {
    type Shows = fn(&mut egui::Ui) -> Rect;
    let members: [(&str, Shows); 8] = [
        ("text", |ui| Text::new(SENTENCE).sizing(Sizing::Fill).show(ui).rect),
        ("document text", |ui| spans(SENTENCE).sizing(Sizing::Fill).show(ui).rect),
        ("link", |ui| Link::new(SENTENCE).wrap(Wrap::Wrap).sizing(Sizing::Fill).show(ui).rect),
        ("selectable text", |ui| SelectableText::new("Note", SENTENCE).multiline().sizing(Sizing::Fill).show(ui).rect),
        ("detail text", |ui| DetailText::new(SENTENCE, "Details").wraps().sizing(Sizing::Fill).show(ui).rect),
        ("status card", |ui| StatusCard::new(SENTENCE).role(TypeRole::Body).sizing(Sizing::Fill).show(ui).rect),
        ("word run", |ui| {
            let words: Vec<RunWord<usize>> = (0..24).map(|key| RunWord { key, text: "Folder".to_owned(), state: WordState::Normal }).collect();
            WordRun::new("Folders", &words, Bind::given(None)).sizing(Sizing::Fill).show(ui).edit.response.rect
        }),
        ("button with wrapped detail", |ui| {
            Button::new("Folders").detail([SENTENCE; 4].join(" ")).wrap_detail(true).sizing(Sizing::Fill).show(ui).rect
        }),
    ];
    for (name, shows) in members {
        let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(700.0, 130.0));
            Stack::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| {
                out.set([room, shows(ui), Button::new(REMOVE).show(ui).rect]);
            });
        });
        fixture.room(ROOM).settle();
        let [room, member, button] = seen.get();
        assert!(member.is_positive() && button.is_positive(), "{name}: both show: {member:?} {button:?}");
        assert!(member.bottom() <= button.top() + SLACK && button.bottom() <= room.bottom() + SLACK, "{name}: {member:?} {button:?} in {room:?}");
    }
}

/// A word longer than the line length of a wide column does not make a run that fills the column wider than that line.
#[trial]
fn a_word_run_that_fills_a_wide_column_is_no_wider_at_its_least_than_a_line() {
    let seen = Rc::new(Cell::new((0.0, 0.0)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let line = WrapWidth::Column.points(&Env::of(ui).tokens);
        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(line * 2.0, 130.0));
        // The inner stack has its own width and inherits the line length of the one around it.
        Stack::new().wrap_width(WrapWidth::Column).show(ui, |ui, _| {
            Stack::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| {
                let words = [RunWord { key: 0, text: "Folder".repeat(100), state: WordState::Normal }];
                out.set((line, WordRun::new("Folders", &words, Bind::given(None)).sizing(Sizing::Fill).measure_in(ui, Proposal::Min).x));
            });
        });
    });
    fixture.room(Vec2::new(1600.0, ROOM.y)).settle();
    let (line, least) = seen.get();
    assert!(least > 0.0 && least <= line + SLACK, "the least width {least} is past the line length {line}");
}

/// A wrapping text with a sample fills a column at the height of its lines without overlapping the button below it.
#[trial]
fn a_wrapping_text_with_a_sample_keeps_its_lines_in_a_column() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(120.0, 58.0));
        Stack::new().sizing(Sizing::Fill).gap(Gap::None).show_at(ui, room, |ui, _| {
            let text = Text::new(SENTENCE).sample("Folder").sizing(Sizing::Fill).show(ui).rect;
            out.set((text, Button::new("OK").show(ui).rect));
        });
    });
    fixture.room(ROOM).settle();
    let (text, button) = seen.get();
    let painted = fixture.texts().iter().find(|text| text.text == SENTENCE).expect("the wrapping text is painted").rect;
    assert!(text.is_positive() && button.is_positive(), "both show: {text:?} {button:?}");
    assert!((text.height() - painted.height()).abs() <= SLACK, "the text needs its wrapped height: {text:?} {painted:?}");
    assert!(painted.bottom() <= button.top() + SLACK, "the text overlaps the button: {painted:?} {button:?}");
}

/// An end-elided text with a sample keeps one line when it fills a narrow column.
#[trial]
fn an_elided_text_with_a_sample_keeps_one_line_in_a_column() {
    let mut fixture = Fixture::new(|ui| {
        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(120.0, 58.0));
        Stack::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| {
            Text::new(SENTENCE).sample("Folder").elide(Elide::End).sizing(Sizing::Fill).show(ui);
        });
    });
    fixture.room(ROOM).settle();
    assert!(fixture.texts().iter().any(|text| text.text == SENTENCE && text.elided), "the text is elided in the narrow column");
    let rows = fixture.frame_shapes().iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text().starts_with("The") => Some(text.galley.rows.len()),
        _ => None,
    });
    assert_eq!(rows, Some(1), "the elided text is painted on one line");
}

/// A text that fills a column wider than the reading-width cap around it takes only the lines it paints, so the button
/// under it stays inside the column.
#[trial]
fn a_text_that_fills_a_wide_column_leaves_room_for_the_button_under_it() {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let height = Text::new(SENTENCE).measure_in(ui, Proposal::Ideal).y + Button::new("OK").measure_in(ui, Proposal::Ideal).y;
        Stack::new().wrap_width(WrapWidth::Column).show(ui, |ui, _| {
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(700.0, height));
            Stack::new().sizing(Sizing::Fill).gap(Gap::None).show_at_taking_room(ui, room, |ui, _| {
                out.set([room, Text::new(SENTENCE).sizing(Sizing::Fill).show(ui).rect, Button::new("OK").show(ui).rect]);
            });
        });
    });
    fixture.room(ROOM).settle();
    let [room, text, button] = seen.get();
    let painted = fixture.texts().iter().find(|text| text.text == SENTENCE).expect("the filling text is painted").rect;
    assert!(text.is_positive() && button.is_positive(), "both show: {text:?} {button:?}");
    assert!((text.height() - painted.height()).abs() <= SLACK, "the text takes its painted height: {text:?} {painted:?}");
    assert!(text.bottom() <= button.top() + SLACK && button.bottom() <= room.bottom() + SLACK, "{text:?} {button:?} in {room:?}");
}

/// A filling status card has a finite rect in a column narrower than its horizontal padding.
#[trial]
fn a_card_that_fills_a_column_narrower_than_its_padding_has_a_finite_rect() {
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(12.0, 100.0));
        Stack::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| {
            out.set(StatusCard::new("OK").role(TypeRole::Body).sizing(Sizing::Fill).show(ui).rect);
        });
    });
    fixture.room(ROOM).settle();
    let card = seen.get();
    assert!(card.is_finite() && card.is_positive(), "the card has a finite rect: {card:?}");
}

/// A card that fills the height of a column narrower than its word is as tall as the lines the word is split into.
#[trial]
fn a_card_that_fills_a_column_narrower_than_a_word_keeps_its_lines() {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let card = || StatusCard::new("Pneumonoultramicroscopicsilicovolcanoconiosis").role(TypeRole::Body);
        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(120.0, 60.0));
        let reference_room = Rect::from_min_size(room.right_top(), Vec2::new(room.width(), 300.0));
        let mut reference = Rect::NOTHING;
        Stack::new().sizing(Sizing::Fill).show_at(ui, reference_room, |ui, _| {
            reference = card().sizing(Sizing::FillWidth).show(ui).rect;
        });
        Stack::new().sizing(Sizing::Fill).show_at(ui, room, |ui, _| {
            out.set([reference, card().sizing(Sizing::Fill).show(ui).rect, Button::new("OK").show(ui).rect]);
        });
    });
    fixture.room(ROOM).settle();
    let [reference, card, button] = seen.get();
    assert!(reference.is_positive() && card.is_positive() && button.is_positive());
    assert!((card.width() - reference.width()).abs() <= SLACK, "compare cards at the same width: {card:?} {reference:?}");
    assert!((card.height() - reference.height()).abs() <= SLACK, "the card needs its wrapped height: {card:?} {reference:?}");
    assert!(card.bottom() <= button.top() + SLACK, "the card overlaps the button: {card:?} {button:?}");
}

/// These members keep one line in a short bar.
#[trial]
fn wrapping_members_keep_their_lines_in_a_short_bar() {
    for align in [RowAlign::Start, RowAlign::SpaceBetween] {
        for member in [Beside::WrappedLink, Beside::Spans, Beside::Selectable, Beside::Detail, Beside::Card] {
            let shown = |room: f32| {
                let seen = Rc::new(Cell::new(Rect::NOTHING));
                let out = Rc::clone(&seen);
                let mut fixture = Fixture::new(move |ui| {
                    Bar::new("Tools", BarKind::Tool).align(align).show(ui, |ui, _| {
                        out.set(show_line(ui, member));
                        Button::new(REMOVE).show(ui);
                    });
                });
                fixture.room(Vec2::new(room, ROOM.y)).settle();
                seen.get()
            };
            let (wide, short) = (shown(ROOM.x), shown(320.0));
            assert!(wide.height() > 0.0, "{align:?}: {member:?} shows in a wide bar");
            assert!((short.height() - wide.height()).abs() <= SLACK, "{align:?}: {member:?} is {short:?} in a short bar, {wide:?} in a wide one");
        }
    }
}

/// What holds the button at the end of a `SpaceBetween` row.
#[derive(Clone, Copy, Debug)]
enum Holds {
    Row,
    Stack,
    SpreadRow,
}

/// An elided line gives way to a button inside a container too, in a `SpaceBetween` row a few points too narrow for the
/// two, where the cut label would leave a part of the container's room blank. The row keeps that layout after it was
/// resized, and in a frame whose container is not measured again.
#[trial]
fn a_line_gives_way_before_a_button_in_a_container_it_is_spread_from() {
    for holds in [Holds::Row, Holds::Stack, Holds::SpreadRow] {
        let make = move || {
            Fixture::new(move |ui| {
                Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                    Text::new(FOLDER).elide(Elide::End).show(ui);
                    let button = |ui: &mut egui::Ui| Button::new(REMOVE).show(ui);
                    match holds {
                        Holds::Row => Row::new().show(ui, |ui, _| button(ui)).inner,
                        Holds::Stack => Stack::new().show(ui, |ui, _| button(ui)).inner,
                        Holds::SpreadRow => Row::new().align(RowAlign::SpaceBetween).show(ui, |ui, _| button(ui)).inner,
                    }
                });
            })
        };
        let widths = |fixture: &Fixture| {
            let line = fixture.texts().iter().find(|text| text.text == FOLDER).map_or(0.0, |text| text.rect.width());
            (line, fixture.by_label(REMOVE).map_or(0.0, |button| button.rect.width()))
        };
        let mut resized = make();
        resized.room(ROOM).settle();
        let (line, whole) = widths(&resized);
        assert!(line > 0.0 && whole > 0.0, "{holds:?}: both show in a wide row: {line} {whole}");
        for short in [1.0, 4.0, 8.0, 12.0, 16.0, 40.0] {
            let room = Vec2::new(line + whole - short, ROOM.y);
            resized.room(room).settle();
            let mut fresh = make();
            fresh.room(room).settle();
            for fixture in [&resized, &fresh] {
                let (elided, button) = widths(fixture);
                assert!((button - whole).abs() <= SLACK, "{holds:?}: the button is {button} of {whole} wide in a row {short} short");
                assert!(elided < line, "{holds:?}: the line keeps its width in a row {short} short");
                assert!(last_pass_measuring_runs(fixture.ctx()).is_empty(), "{holds:?}: a settled frame measures in a row {short} short");
            }
        }
    }
}

/// An elided line in a container shows more when the text beside the container narrows for it.
#[trial]
fn a_line_in_a_container_takes_the_width_its_spread_row_gives_it() {
    const NAME: &str = "Export_presets_for_print.json";
    // The container is a row with the line and the button, or a stack with the line, before the button.
    for stack in [false, true] {
        let shown = |room: f32| {
            let mut fixture = Fixture::new(move |ui| {
                Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                    Text::new(FOLDER).elide(Elide::End).show(ui);
                    if stack {
                        Stack::new().show(ui, |ui, _| Link::new(NAME).wrap(Wrap::Elide).show(ui));
                        Button::new(REMOVE).show(ui);
                    } else {
                        Row::new().show(ui, |ui, _| {
                            Text::new(NAME).elide(Elide::End).show(ui);
                            Button::new(REMOVE).show(ui);
                        });
                    }
                });
            });
            fixture.room(Vec2::new(room, ROOM.y)).settle();
            let width = |of: &str| fixture.texts().iter().find(|text| text.text == of).map_or(0.0, |text| text.rect.width());
            (width(FOLDER), width(NAME), fixture.by_label(REMOVE).map_or(0.0, |button| button.rect.width()))
        };
        let wide = shown(ROOM.x);
        assert!(wide.0 > 0.0 && wide.1 > 0.0 && wide.2 > 0.0, "all three show in a wide row: {wide:?}");
        // In some of these rooms the container first drops the line, and its button fits what is left.
        for room in [400.0, 440.0, 480.0, 510.0, 520.0, 530.0, 540.0] {
            let short = shown(room);
            let dump = format!("in a stack {stack}, room {room}: {short:?} of {wide:?}");
            assert!((short.1 - wide.1).abs() <= SLACK && (short.2 - wide.2).abs() <= SLACK, "the container is cut: {dump}");
            assert!(short.0 < wide.0, "the first line keeps its width: {dump}");
        }
    }
}

/// A field that asks to fill gives way to a button in a spread row sized from its content.
#[trial]
fn a_filling_field_leaves_room_for_the_button_in_a_content_sized_spread_row() {
    let (field, whole, cut, _) = spread_line(ROOM.x, Beside::FillingField, false, false);
    assert!(field.width() > 0.0 && whole.width() > 0.0 && !cut);
    let width = field.width() + whole.width() / 2.0;
    let (short, button, cut, _) = spread_line(width, Beside::FillingField, false, false);
    assert!(short.width() > 0.0 && short.width() < field.width() && short.right() <= button.left());
    assert!((button.width() - whole.width()).abs() <= SLACK && !cut, "the button is cut beside the field: {short:?} {button:?}");
}

/// A field that fills a spread row with room for both takes all the room that the button after it leaves.
#[trial]
fn a_filling_field_takes_the_room_a_button_leaves_in_a_spread_row() {
    let (narrower, ..) = spread_line(ROOM.x - 200.0, Beside::FillingField, false, true);
    let (wide, button, cut, _) = spread_line(ROOM.x, Beside::FillingField, false, true);
    assert!(narrower.width() > 0.0 && button.width() > 0.0 && !cut, "both show whole: {narrower:?} {button:?}");
    assert!((wide.width() - narrower.width() - 200.0).abs() <= SLACK, "the field leaves room blank: {narrower:?} {wide:?} {button:?}");
}

/// A spread row keeps the same layout after a resize as it does at that width from the start, even below its leasts.
#[trial]
fn a_spread_row_that_cannot_fit_its_leasts_settles_after_a_resize() {
    let make = || {
        let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
        let out = Rc::clone(&seen);
        let fixture = Fixture::new(move |ui| {
            let row = Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                [Text::new(FOLDER).elide(Elide::End).show(ui).rect, Button::new("Add").show(ui).rect, Button::new(REMOVE).show(ui).rect]
            });
            if !ui.is_sizing_pass()
                && let Some(rects) = row.inner
            {
                out.set(rects);
            }
        });
        (fixture, seen)
    };
    let (mut resized, seen) = make();
    for width in [40.0, 72.0, 120.0, 160.0, 40.0] {
        let room = Vec2::new(width, ROOM.y);
        resized.room(room).settle();
        let (mut fresh, fresh_rects) = make();
        fresh.room(room).settle();
        let rects = seen.get();
        assert!(
            last_pass_measuring_runs(resized.ctx()).is_empty() && last_pass_measuring_runs(fresh.ctx()).is_empty(),
            "room {width} still measures"
        );
        assert!(rects.iter().all(Rect::is_finite), "room {width} has non-finite children: {rects:?}");
        assert!(rects.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "room {width} has overlapping children: {rects:?}");
        assert_eq!(rects, fresh_rects.get(), "room {width} depends on earlier room");
    }
}

/// A button after an elided line in a `SpaceBetween` row, one that fills its slot too, keeps its label when the label
/// grows: the row narrows the line again.
#[trial]
fn a_label_that_grows_in_a_spread_row_takes_its_room_from_the_line_beside_it() {
    let (line, whole, ..) = spread_line(ROOM.x, Beside::Elided, false, true);
    for sizing in [Sizing::Content, Sizing::FillWidth] {
        let label = Rc::new(Cell::new("Cut"));
        let shown = Rc::clone(&label);
        let mut fixture = Fixture::new(move |ui| {
            Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                Text::new(FOLDER).elide(Elide::End).show(ui);
                Button::new(shown.get()).id_salt("action").sizing(sizing).show(ui);
            });
        });
        fixture.room(Vec2::new(line.width() + whole.width() / 2.0, ROOM.y)).settle();
        for next in ["Cut", REMOVE] {
            label.set(next);
            fixture.settle();
            let kept = fixture.texts().iter().any(|text| text.text == next && !text.elided);
            assert!(kept, "the label {next} is cut in a button of {sizing:?}: {:?}", fixture.texts());
        }
    }
}

/// An elided line and a row that holds a button, in a `SpaceBetween` row in a room `width` wide. A row that is not
/// `filled` is as wide as its content.
fn line_and_group(width: f32, filled: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let row = Row::new().align(RowAlign::SpaceBetween);
        let row = if filled { row.fill_width() } else { row };
        row.show(ui, |ui, _| {
            Text::new(FOLDER).elide(Elide::End).show(ui);
            Row::new().show(ui, |ui, _| Button::new(REMOVE).show(ui));
        });
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    fixture
}

/// A `SpaceBetween` row exactly as wide as its children, the last one a row, does not ask for their least widths. A row
/// that leaves the last one a sliver does, and the line gives way.
#[trial]
fn a_spread_row_that_fits_exactly_does_not_ask_for_leasts() {
    let whole = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|shown| shown.text == text && !shown.elided);
    let wide = line_and_group(ROOM.x, false);
    let line = wide.texts().iter().find(|text| text.text == FOLDER).map_or(Rect::NOTHING, |text| text.rect);
    let button = wide.by_label(REMOVE).map_or(Rect::NOTHING, |button| button.rect);
    assert!(line.width() > 0.0 && button.width() > 0.0 && line.right() <= button.left(), "both show in a wide row: {line:?} {button:?}");

    let width = button.right() - line.left();
    let exact = line_and_group(width, true);
    assert!(whole(&exact, FOLDER) && whole(&exact, REMOVE), "the row {width} wide cuts a child: {:?}", exact.texts());
    assert!(shrink_least_runs(exact.ctx()).is_empty(), "a row {width} wide that fits asks for leasts");
    assert!(last_pass_measuring_runs(exact.ctx()).is_empty(), "a settled frame measures");

    let narrow = line_and_group(line.width() + button.width() / 8.0, true);
    assert!(!whole(&narrow, FOLDER) && whole(&narrow, REMOVE), "the line does not give way: {:?}", narrow.texts());
    assert!(!shrink_least_runs(narrow.ctx()).is_empty(), "a short row asks for leasts");
}

/// Two groups of a word each in a `SpaceBetween` row too short for them, whose last group narrows to the rest of the
/// row: the first group keeps its place, and its word does not run over the next one.
#[trial]
fn a_group_that_cannot_narrow_does_not_run_over_the_next_one_in_a_short_spread_row() {
    const WORDS: [&str; 2] = ["Photographers", "Illustrations"];
    let words = |width: f32, filled: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let row = Row::new().align(RowAlign::SpaceBetween);
            let row = if filled { row.fill_width() } else { row };
            row.show(ui, |ui, _| {
                for word in WORDS {
                    Row::new().show(ui, |ui, _| Text::new(word).show(ui));
                }
            });
        });
        fixture.room(Vec2::new(width, ROOM.y)).settle();
        WORDS.map(|word| fixture.texts().iter().find(|text| text.text == word).map_or(Rect::NOTHING, |text| text.rect))
    };
    let [first, last] = words(ROOM.x, false);
    assert!(first.width() > 0.0 && last.width() > 0.0, "both words show in a wide row: {first:?} {last:?}");
    let width = last.right() - first.left() - last.width() / 4.0;
    let [short, next] = words(width, true);
    assert!(short.width() > 0.0 && next.width() > 0.0, "both words show in a row {width} wide: {short:?} {next:?}");
    assert!(short.right() <= next.left() + SLACK, "{short:?} runs over {next:?} in a row {width} wide");
}

/// A search field before an elided line in a `SpaceBetween` row gives its blank length first, so the line shows more.
#[trial]
fn a_field_gives_its_blank_length_to_an_elided_line_spread_from_it() {
    let shown = |width: f32| {
        let mut fixture = Fixture::new(|ui| {
            Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                TextField::search("Find", Bind::given(String::from("a"))).show(ui);
                Text::new(FOLDER).elide(Elide::End).show(ui);
            });
        });
        fixture.room(Vec2::new(width, ROOM.y)).settle();
        let field = fixture.by_label("Find").map_or(Rect::NOTHING, |target| target.rect);
        let line = fixture.texts().iter().find(|text| text.text == FOLDER).map_or((Rect::NOTHING, true), |text| (text.rect, text.elided));
        (field, line)
    };
    let (field, (line, cut)) = shown(ROOM.x);
    assert!(field.width() > 0.0 && line.width() > 0.0 && !cut, "both show whole in a wide row: {field:?} {line:?}");
    let width = field.width() + line.width();
    let (short, (line, cut)) = shown(width);
    assert!(short.width() > 0.0 && short.width() < field.width() - SLACK, "the field keeps its length or is gone: {short:?}");
    assert!(!cut, "the line {line:?} is cut beside the field {short:?} in a row {width} wide");
}

#[trial]
fn a_nested_search_field_gives_up_blank_width_before_the_line_elides() {
    let shown = |width: f32| {
        let mut fixture = Fixture::new(|ui| {
            Row::new().fill_width().align(RowAlign::SpaceBetween).gap(Gap::None).show(ui, |ui, _| {
                Text::new(FOLDER).elide(Elide::End).show(ui);
                Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                    TextField::search("Find", Bind::given(String::from("a"))).show(ui);
                });
            });
        });
        fixture.room(Vec2::new(width, ROOM.y)).settle();
        let field = fixture.by_label("Find").expect("the search field is shown").rect;
        let line = fixture.texts().iter().find(|text| text.text == FOLDER).expect("the line is shown");
        (field.width(), line.rect.width(), line.elided)
    };
    let (field, line, cut) = shown(ROOM.x);
    assert!(field > 0.0 && line > 0.0 && !cut, "both children fit in the wide row");
    let (short_field, short_line, cut) = shown(field + line - 4.0);
    assert!(short_field > 0.0 && short_field < field - SLACK, "the field keeps its blank width");
    assert!(!cut && (short_line - line).abs() <= SLACK, "the line loses width beside the field");
}

/// A sentence that wraps at the end of a `SpaceBetween` row leaves blank room, which goes between the children and not
/// out of the slot of a button that fills it.
#[trial]
fn the_room_a_wrapped_text_leaves_does_not_narrow_a_button_that_fills_its_slot() {
    let mut fixture = Fixture::new(|ui| {
        Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
            Button::new("Add").show(ui);
            Button::new(REMOVE).sizing(Sizing::FillWidth).show(ui);
            Text::new(SENTENCE).show(ui);
        });
    });
    for width in [340.0, 360.0, 380.0, 400.0] {
        fixture.room(Vec2::new(width, ROOM.y)).settle();
        let kept = fixture.texts().iter().any(|text| text.text == REMOVE && !text.elided);
        assert!(kept, "the button is cut in a row {width} wide: {:?}", fixture.texts());
    }
}

/// A sentence that wraps before a button that fills its slot leaves its blank room between the two: the button is as
/// wide as its content, and ends where the row does.
#[trial]
fn the_room_a_wrapped_text_leaves_does_not_widen_a_button_that_fills_its_slot() {
    let shown = |width: f32, sizing: Sizing| {
        let mut fixture = Fixture::new(move |ui| {
            Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                Text::new(SENTENCE).show(ui);
                Button::new(REMOVE).sizing(sizing).show(ui);
            });
        });
        fixture.room(Vec2::new(width, ROOM.y)).settle();
        let text = fixture.texts().iter().find(|text| text.text == SENTENCE).map_or(Rect::NOTHING, |text| text.rect);
        (text, fixture.by_label(REMOVE).map_or(Rect::NOTHING, |button| button.rect))
    };
    let mut gaps = Vec::new();
    for width in [300.0, 320.0, 340.0, 360.0, 380.0, 400.0] {
        let (_, content) = shown(width, Sizing::Content);
        let (text, button) = shown(width, Sizing::FillWidth);
        assert!(text.width() > 0.0 && content.width() > 0.0, "both show in a row {width} wide: {text:?} {content:?}");
        let dump = format!("the text is {text:?} and the button {button:?} in a row {width} wide, beside {content:?} for its content");
        assert!((button.width() - content.width()).abs() <= SLACK && (button.right() - content.right()).abs() <= SLACK, "{dump}");
        assert!((button.right() - width).abs() <= SLACK, "the button does not end where the row does: {dump}");
        gaps.push(button.left() - text.right());
    }
    let (least, most) = gaps.iter().fold((f32::INFINITY, 0.0_f32), |(least, most), gap| (least.min(*gap), most.max(*gap)));
    assert!(most > least + SLACK, "the text leaves no blank room at any of these widths: {gaps:?}");
}

/// The rect of the widget labelled `label` in a row of `children`, in a room `width` wide.
fn rect_in_row(width: f32, label: &'static str, children: impl Fn(&mut egui::Ui) + 'static) -> Rect {
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| children(ui));
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    fixture.by_label(label).map_or(Rect::NOTHING, |target| target.rect)
}

/// A wrapping text after a wide sibling, which leaves it less room than its widest word, breaks between words only:
/// it is at least as wide as that word, and the row narrows the sibling to make the room.
#[trial]
fn a_wrapping_text_in_a_short_row_is_never_narrower_than_its_widest_word() {
    const WORD: &str = "following";
    const TEXT: &str = "of the following rules:";
    const BUTTON: &str = "A button with a long label";
    let word = rect_in_row(ROOM.x, WORD, |ui| {
        Text::new(WORD).show(ui);
    });
    let button = rect_in_row(ROOM.x, BUTTON, |ui| {
        Button::new(BUTTON).show(ui);
    });
    assert!(word.width() > 0.0 && button.width() > 0.0, "both measure: {word:?}, {button:?}");
    // The button takes all but half the word's width.
    let width = button.width() + word.width() / 2.0;
    let text = rect_in_row(width, TEXT, |ui| {
        Button::new(BUTTON).show(ui);
        Text::new(TEXT).show(ui);
    });
    assert!(text.width() >= word.width() - SLACK, "the text {text:?} is narrower than its widest word {word:?}");
}

/// The rects of a select and a path link that elides, side by side in a labelled field, in a room `width` wide, and
/// whether the select's label was cut.
fn select_and_path(width: f32) -> (Rect, Rect, bool) {
    const PATH: &str = "[Comp Name].[fileExtension]";
    let mut fixture = Fixture::new(|ui| {
        Field::new("Output To").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                let entries = [Entry::new(0, "Comp name"), Entry::new(1, "Comp name and frame")];
                Select::new("Templates", Bind::given(0), &entries).show(ui);
                Link::new(PATH).wrap(Wrap::ElidePath).show(ui);
            });
        });
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    let rect = |label: &str| fixture.by_label(label).map_or(Rect::NOTHING, |target| target.rect);
    let label_cut = fixture.texts().iter().any(|text| text.text == "Comp name" && text.elided);
    (rect("Templates"), rect(PATH), label_cut)
}

/// A select beside a path link that elides: in a row too short for both, the select gives only its blank length,
/// then the path gives way and the select's label stays whole.
#[trial]
fn a_path_that_elides_gives_way_before_a_select_beside_it() {
    let (select, path, _) = select_and_path(ROOM.x);
    assert!(select.width() > 0.0 && path.width() > 0.0, "both measure: {select:?}, {path:?}");
    // The select's whole width is missing: more than its blank length.
    let width = path.right() - select.width();
    let (short, cut, label_cut) = select_and_path(width);
    assert!(short.width() > 0.0 && short.width() < select.width() - SLACK, "the select gives its blank length alone: {short:?}");
    assert!(!label_cut, "the select's label is cut");
    assert!(cut.right() <= width + SLACK && cut.width() < path.width(), "the path elides inside the room {width}: {cut:?}");
}

/// The rects of a search field and of the count after it, in a row `width` wide, and whether the settled frame ran a
/// measuring run.
fn field_and_count(width: f32) -> (Rect, Rect, bool) {
    const COUNT: &str = "1 of 3";
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            TextField::search("Find", Bind::given(String::from("craft"))).show(ui);
            Text::new(COUNT).show(ui);
        });
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    let count = fixture.texts().iter().find(|text| text.text == COUNT).map_or(Rect::NOTHING, |text| text.rect);
    let measured = !last_pass_measuring_runs(fixture.ctx()).is_empty();
    (fixture.by_label("Find").map_or(Rect::NOTHING, |target| target.rect), count, measured)
}

/// A search field at its field length beside a count (FindBar): a row short by less than the field's blank length
/// narrows the field, and the count stays on one line. A settled frame measures nothing.
#[trial]
fn a_field_gives_its_blank_length_before_a_readout_beside_it_wraps() {
    let (field, count, _) = field_and_count(ROOM.x);
    assert!(field.width() > 0.0 && count.width() > 0.0, "both measure: {field:?}, {count:?}");
    let width = count.right() - count.width() / 2.0;
    let (short, line, measured) = field_and_count(width);
    assert!(short.width() > 0.0 && short.width() < field.width() - SLACK, "the field gives its blank length alone: {short:?}");
    assert!((line.height() - count.height()).abs() <= SLACK && line.width() >= count.width() - SLACK, "the count {line:?} wraps");
    assert!(line.right() <= width + SLACK, "the count ends at {} past the room {width}", line.right());
    assert!(!measured, "a settled frame measures");
}

const COUNT: &str = "1,234 presets";

/// The rects of the New and Edit buttons around a count that elides, in a row `width` wide, and the count's painted
/// rect, if it was painted.
fn count_row(width: f32) -> (Rect, Rect, Option<Rect>) {
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            Button::new("New").show(ui);
            Text::new(COUNT).elide(Elide::End).show(ui);
            Button::new("Edit").show(ui);
        });
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    let rect = |label: &str| fixture.by_label(label).map_or(Rect::NOTHING, |target| target.rect);
    let count = fixture.texts().iter().find(|text| text.text == COUNT).map(|text| text.rect);
    (rect("New"), rect("Edit"), count)
}

/// A row that does not scroll and cannot show an elided text at its readable least drops the text: the controls
/// keep their width inside the room and nothing overlaps.
#[trial]
fn a_row_drops_a_text_it_cannot_show_at_its_readable_least() {
    let (new, edit, count) = count_row(ROOM.x);
    let count = count.expect("the count shows in a wide row");
    // Room for the buttons and a sliver of the count, less than any readable least.
    let width = edit.right() - count.width() + 6.0;
    let (short_new, short_edit, dropped) = count_row(width);
    assert!(dropped.is_none(), "the count shows at {dropped:?} in a row {width} wide");
    assert!((short_new.width() - new.width()).abs() <= SLACK && (short_edit.width() - edit.width()).abs() <= SLACK, "a button narrowed");
    assert!(
        short_new.right() <= short_edit.left() && short_edit.right() <= width + SLACK,
        "the buttons {short_new:?} {short_edit:?} overlap or leave the room"
    );
}

/// In a row too short for the least widths of its children, only the text made to be cut leaves the row.
#[trial]
fn a_short_row_drops_its_eliding_text_and_keeps_its_wrapping_text_and_button() {
    // Too short a label to be cut.
    const SHORT: &str = "OK";
    const WORD: &str = "Folder";
    const WRAPPED: &str = "Folder Folder Folder Folder Folder";
    let pair = rect_in_row(ROOM.x, SHORT, |ui| {
        Text::new(WORD).show(ui);
        Button::new(SHORT).show(ui);
    });
    assert!(pair.is_positive(), "the button is shown beside one word");
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            Text::new(FOLDER).elide(Elide::End).show(ui);
            Text::new(WRAPPED).show(ui);
            Button::new(SHORT).show(ui);
        });
    });
    let wrapped_height = |fixture: &Fixture| {
        let text = fixture.texts().iter().find(|text| text.text == WRAPPED).expect("the wrapping text is shown");
        assert!(!text.elided, "the wrapping text is whole");
        text.rect.height()
    };
    fixture.room(ROOM).settle();
    let one_line = wrapped_height(&fixture);
    assert!(fixture.texts().iter().any(|text| text.text == FOLDER && !text.elided), "the eliding text fits in the wide row");

    fixture.room(Vec2::new(pair.right() + 2.0, ROOM.y)).settle();
    assert!(!fixture.texts().iter().any(|text| text.text == FOLDER), "the eliding text is dropped");
    assert!(wrapped_height(&fixture) > one_line + SLACK, "the wrapping text takes several lines");
    assert!(fixture.texts().iter().any(|text| text.text == SHORT && !text.elided), "the button keeps its label");
}
