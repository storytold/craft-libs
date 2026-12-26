//! `TextBlock`: a long read-only text that scrolls in its own box and copies whole.

use craft_ui::contract::Role;
use craft_ui::contract::{Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::testing::{Fixture, input, pointer, trial};
use craft_ui::text::TextBlock;
use egui::{Event, Key, Modifiers, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The lines `range` of a log, each on its own line.
fn log(range: std::ops::Range<usize>) -> String {
    range.map(|line| format!("entry {line}")).collect::<Vec<_>>().join("\n")
}

/// Where the text of the block was painted, and what of it shows.
fn text(fixture: &Fixture) -> (Rect, Rect) {
    let texts = fixture.texts();
    let run = texts.iter().find(|run| run.text.starts_with("entry")).expect("the text is painted");
    (run.rect, run.rect.intersect(run.clip))
}

/// Turns the wheel by `delta` over `seen`.
fn wheel(fixture: &mut Fixture, seen: Rect, delta: Vec2) {
    let mut event = pointer::wheel(0.0);
    if let Event::MouseWheel { delta: turned, .. } = &mut event {
        *turned = delta;
    }
    fixture.frame(vec![pointer::moved(seen.center())]);
    fixture.frame(vec![event]);
    fixture.settle();
}

/// A page that scrolls, with a block of `block` over `text` on it.
fn page(text: String, block: impl Fn(TextBlock<'_>) -> TextBlock<'_> + 'static) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| {
            block(TextBlock::new("Log", &text)).show(ui);
        });
    });
    fixture.settle();
    fixture
}

/// The box is as high as a short text and shows its most lines of a long one, twelve unless the app says.
#[trial]
fn the_box_is_as_high_as_its_text_up_to_its_most_lines() {
    let shown = |entries, block: fn(TextBlock<'_>) -> TextBlock<'_>| text(&page(log(0..entries), block)).1.height();
    let line = shown(2, |block| block) - shown(1, |block| block);
    let same = |a: f32, b: f32| (a - b).abs() < 1.0;
    assert!(line > 1.0 && same(shown(3, |block| block.lines(8)), 3.0 * line));
    assert!(same(shown(8, |block| block.lines(8)), 8.0 * line) && same(shown(200, |block| block.lines(8)), 8.0 * line));
    assert!(same(shown(200, |block| block), 12.0 * line));
}

/// A log of any length shows, from its first line to its last.
#[trial]
fn a_very_long_log_shows_to_its_end() {
    let mut fixture = page(log(0..20_000), |block| block);
    let (whole, seen) = text(&fixture);
    assert!(whole.height() > 100.0 * seen.height() && (whole.top() - seen.top()).abs() < 1.0);
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::End, Modifiers::NONE);
    fixture.settle();
    let (whole, seen) = text(&fixture);
    assert!((whole.bottom() - seen.bottom()).abs() < 1.0 && seen.height() > 0.0);
}

/// Tab goes to the scrolling text, whose keys show its end and its start, and then to the Copy button.
#[trial]
fn the_keyboard_scrolls_the_text_and_copies_it() {
    let long = log(0..200);
    let mut fixture = page(long.clone(), |block| block.lines(8));
    let top = text(&fixture).0.top();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert_eq!(text(&fixture).0.top(), top, "the focus moves nothing");
    fixture.key(Key::PageDown, Modifiers::NONE);
    fixture.settle();
    let paged = text(&fixture).0.top();
    assert!(paged < top, "Page Down scrolls");
    fixture.key(Key::End, Modifiers::NONE);
    fixture.settle();
    let (whole, seen) = text(&fixture);
    assert!(whole.top() < paged && (whole.bottom() - seen.bottom()).abs() < 1.0, "End shows the last line");

    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.frame(vec![input::key_press(Key::Enter, Modifiers::NONE)]);
    assert_eq!(fixture.copied(), [long]);
}

/// The Copy button stays in place as the text scrolls, and the output says when it copied.
#[trial]
fn the_copy_button_stays_in_place_and_reports_its_copy() {
    let long = log(0..200);
    let copies = Rc::new(Cell::new(0));
    let seen = copies.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TextBlock::new("Log", &long).lines(8).show(ui);
        seen.set(seen.get() + usize::from(out.copied));
    });
    fixture.settle();
    let before = fixture.by_label("Copy").expect("a Copy button").rect;
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::End, Modifiers::NONE);
    fixture.settle();
    let button = fixture.by_label("Copy").expect("a Copy button");
    assert_eq!(button.rect, before);
    assert_eq!(copies.get(), 0);
    fixture.click(&button);
    assert_eq!(copies.get(), 1);
}

/// A block that fills takes the height it is given, however long or short its text.
#[trial]
fn a_block_that_fills_takes_its_room() {
    let room = Vec2::new(400.0, 300.0);
    for entries in [1, 2, 200] {
        let shown = log(0..entries);
        let heights = Rc::new(Cell::new((0.0, f32::NAN)));
        let measured = heights.clone();
        let mut fixture = Fixture::new(move |ui| {
            let given = ui.available_height();
            measured.set((given, TextBlock::new("Log", &shown).fills().show(ui).response.rect.height()));
        });
        fixture.room(room).settle();
        let (given, taken) = heights.get();
        assert!((given - taken).abs() < 1.0, "{taken} of {given} points taken");
        let block = fixture.by_label("Copy").expect("a Copy button");
        let (whole, seen) = text(&fixture);
        assert!(whole.height().min(room.y / 2.0) <= seen.height() && seen.bottom() < room.y && block.rect.bottom() < room.y);
        assert!(whole.top() < block.rect.bottom(), "the text starts at the top");
    }
}

/// At the end of the text the wheel goes on to the page around it, and so it does over a text that shows whole.
#[trial]
fn the_wheel_goes_on_to_the_page_at_the_end_of_the_text() {
    for (entries, first_scrolls) in [(200, true), (3, false)] {
        let shown = log(0..entries);
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| {
                TextBlock::new("Log", &shown).lines(4).show(ui);
                TextBlock::new("More", &"more\n".repeat(30)).lines(30).show(ui);
            });
        });
        fixture.room(Vec2::new(400.0, 200.0)).settle();
        let copy = |fixture: &Fixture| fixture.by_label("Copy").expect("a Copy button").rect.top();
        let (top, seen) = (copy(&fixture), text(&fixture).1);
        if first_scrolls {
            wheel(&mut fixture, seen, Vec2::new(0.0, -100_000.0));
            assert!((copy(&fixture) - top).abs() < 1.0, "the text scrolls, the page stays");
            fixture.advance(1.0);
        }
        wheel(&mut fixture, seen, Vec2::new(0.0, -60.0));
        assert!(copy(&fixture) < top - 1.0, "the page scrolls: {} from {top}, {entries} entries", copy(&fixture));
    }
}

/// The wheel leaves a text at its end also when the text is so long that its coordinates are rounded.
#[trial]
fn a_very_long_log_leaves_the_wheel_to_the_page_at_its_end() {
    for scale in [1.0, 1.5, 2.0] {
        check_long_log_leaves_the_wheel_at_its_end(scale);
    }
}

fn check_long_log_leaves_the_wheel_at_its_end(scale: f32) {
    let shown = log(0..40_001);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| {
            Text::new("Above").show(ui);
            TextBlock::new("Log", &shown).lines(5).show(ui);
            TextBlock::new("More", &"more\n".repeat(30)).lines(30).show(ui);
        });
    });
    fixture.pixels_per_point(scale).room(Vec2::new(400.0, 200.0)).settle();
    let seen = text(&fixture).1;
    let copy = |fixture: &Fixture| fixture.by_label("Copy").expect("a Copy button").rect.top();
    // The first turn leaves the text at a fraction of a point.
    for (turned, moves_page) in [(-10.3, false), (-1_000_000.0, false), (-7.0, true), (-20.0, true)] {
        let (text_before, page_before) = (text(&fixture).0.bottom(), copy(&fixture));
        wheel(&mut fixture, seen, Vec2::new(0.0, turned));
        assert!(text(&fixture).0.bottom() < text_before - 1.0, "the wheel moves the text, then the page: {turned} at {scale}");
        assert_eq!(copy(&fixture) < page_before - 1.0, moves_page, "the page waits for the end of the text: {turned} at {scale}");
        fixture.advance(1.0);
    }
}

/// The length of a log takes nothing off its room sideways: a small turn still shows the end of a line.
#[trial]
fn a_very_long_log_scrolls_sideways_to_the_end_of_a_line() {
    let shown = format!("entry {}\n{}", "with many words ".repeat(60), log(0..40_000));
    let mut fixture = page(shown, |block| block.wrap(false));
    let (whole, seen) = text(&fixture);
    wheel(&mut fixture, seen, Vec2::new(seen.right() - whole.right() + 0.25, 0.0));
    let left = text(&fixture).0.right() - seen.right();
    fixture.advance(1.0);
    wheel(&mut fixture, seen, Vec2::new(-5.0, 0.0));
    let end = text(&fixture).0.right() - seen.right();
    assert!(end < left && left < 1.0, "{left} points were left, now {end}");
}

/// A long line wraps in the box; without the wrap it stays one line and the box scrolls sideways to its end.
#[trial]
fn a_long_line_wraps_or_scrolls_sideways() {
    let line = format!("entry {}", "with many words ".repeat(60));
    let (wrapped, whole) = (page(line.clone(), |block| block), page(line, |block| block.wrap(false)));
    let ((wrapped, seen), (long, cut)) = (text(&wrapped), text(&whole));
    assert!((wrapped.width() - seen.width()).abs() < 1.0 && wrapped.height() > long.height() * 2.0);
    assert!(long.width() > cut.width() * 2.0);

    let mut whole = whole;
    wheel(&mut whole, cut, Vec2::new(-100_000.0, 0.0));
    let (long, seen) = text(&whole);
    assert!((long.right() - seen.right()).abs() < 1.0, "the end of the line shows");

    whole.key(Key::Tab, Modifiers::NONE);
    whole.key(Key::ArrowLeft, Modifiers::NONE);
    whole.settle();
    let (long, seen) = text(&whole);
    assert!(long.right() > seen.right() + 1.0, "the arrows scroll sideways too");
}

/// Shift turns the wheel sideways, also with the text at its end.
#[trial]
fn shift_turns_the_wheel_sideways() {
    let mut fixture = page(["with many words ".repeat(60).as_str(); 40].join("\nentry ").replacen("with", "entry", 1), |block| block.wrap(false));
    let seen = text(&fixture).1;
    wheel(&mut fixture, seen, Vec2::new(0.0, -100_000.0));
    fixture.advance(1.0);
    let before = text(&fixture).0;
    let mut turned = pointer::wheel(-120.0);
    if let Event::MouseWheel { modifiers, .. } = &mut turned {
        *modifiers = Modifiers::SHIFT;
    }
    fixture.hold(Modifiers::SHIFT);
    fixture.frame(vec![pointer::moved(seen.center())]);
    fixture.frame(vec![turned]);
    fixture.settle();
    let after = text(&fixture).0;
    assert!(after.left() < before.left() - 1.0 && (after.top() - before.top()).abs() < 1.0);
}

/// The bars stand clear of the text, on the side the direction gives them, and a drag of one scrolls it.
#[trial]
fn the_bars_scroll_the_text() {
    for direction in [craft_i18n::Direction::Ltr, craft_i18n::Direction::Rtl] {
        let mut fixture = page(["entry with many words ".repeat(20).as_str(); 40].join("\n"), |block| block.wrap(false));
        fixture.direction(direction).settle();
        let (whole, seen) = text(&fixture);
        let rtl = direction == craft_i18n::Direction::Rtl;
        let beside = if rtl { seen.left_top() + Vec2::new(-3.0, 6.0) } else { seen.right_top() + Vec2::new(3.0, 6.0) };
        fixture.drag_at(beside, Vec2::new(0.0, 40.0)).settle();
        let down = text(&fixture).0;
        assert!(down.top() < whole.top() - 40.0 && down.left() == whole.left());
        let under = if rtl { seen.right_bottom() + Vec2::new(-6.0, 3.0) } else { seen.left_bottom() + Vec2::new(6.0, 3.0) };
        fixture.drag_at(under, Vec2::new(if rtl { -40.0 } else { 40.0 }, 0.0)).settle();
        let along = text(&fixture).0;
        assert!((along.left() - down.left()).abs() > 40.0 && along.top() == down.top());
    }
}

/// A text of exactly the most lines shows whole at every scale: nothing is left to scroll.
#[trial]
fn a_text_of_the_most_lines_does_not_scroll() {
    for scale in [1.0, 1.1, 1.25, 4.0 / 3.0, 1.75] {
        let mut fixture = page(log(0..12), |block| block);
        fixture.pixels_per_point(scale).settle();
        let before = text(&fixture).0;
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.key(Key::End, Modifiers::NONE);
        fixture.settle();
        assert_eq!(text(&fixture).0, before, "at {scale}");
    }
}

/// Right to left, a line that is not wrapped opens at its start, the right, and scrolls to its end.
#[trial]
fn a_right_to_left_text_opens_at_its_start() {
    let line = format!("entry {}", "with many words ".repeat(60));
    let mut fixture = page(line, |block| block.wrap(false));
    fixture.direction(craft_i18n::Direction::Rtl).settle();
    let (long, seen) = text(&fixture);
    assert!(long.width() > seen.width() * 2.0 && (long.right() - seen.right()).abs() < 1.0);
    wheel(&mut fixture, seen, Vec2::new(100_000.0, 0.0));
    let (long, seen) = text(&fixture);
    assert!((long.left() - seen.left()).abs() < 1.0);
}

/// A live log shows its last line as it grows, and stays where the user scrolled it back to.
#[trial]
fn a_live_log_follows_its_end_until_the_user_scrolls_up() {
    let entries = Rc::new(RefCell::new(log(0..100)));
    let shown = entries.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextBlock::new("Log", &shown.borrow()).lines(8).follows_end().show(ui);
    });
    let below = |fixture: &Fixture| text(fixture).0.bottom() - text(fixture).1.bottom();
    fixture.settle();
    assert!(below(&fixture).abs() < 1.0, "it opens at the end");
    *entries.borrow_mut() = log(0..120);
    fixture.settle();
    assert!(below(&fixture).abs() < 1.0, "it follows new lines");

    let top = text(&fixture).0.top();
    let seen = text(&fixture).1;
    wheel(&mut fixture, seen, Vec2::new(0.0, 60.0));
    let scrolled = text(&fixture).0.top();
    assert!(scrolled > top);
    *entries.borrow_mut() = log(0..140);
    fixture.settle();
    assert!((text(&fixture).0.top() - scrolled).abs() < 1.0, "a new line doesn't move what the user reads");

    *entries.borrow_mut() = log(0..1);
    fixture.settle();
    *entries.borrow_mut() = log(0..100);
    fixture.settle();
    assert!(below(&fixture).abs() < 1.0, "a log that starts again is followed again");
}

/// The text's node has the block's name and the whole text as its value.
#[trial]
fn the_text_is_named_and_read_whole() {
    let long = log(0..200);
    let fixture = page(long.clone(), |block| block);
    let read = fixture.by_role(Role::LABEL).into_iter().find(|node| fixture.tree().value_of(node.node) == Some(long.as_str()));
    assert_eq!(fixture.tree().name_of(read.expect("a node with the text").node), Some("Log"));
}

/// A press selects in the text as in any selectable text, scrolled or not, and the standard keys copy the selection.
#[trial]
fn a_press_selects_in_the_text() {
    let mut fixture = page(log(0..200), |block| block);
    let seen = text(&fixture).1;
    wheel(&mut fixture, seen, Vec2::new(0.0, -100_000.0));
    let last = seen.left_bottom() + Vec2::new(4.0, -4.0);
    fixture.click_at(last).click_at(last);
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), ["entry"]);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), [log(0..200)]);
}
