//! The comment balloons: stacking, floating, selecting and replying, the buttons of the selected card, and long bodies.

use std::cell::RefCell;
use std::rc::Rc;

use craft_i18n::{DateStyle, DateTime, TimeZone};
use craft_pages::ui::PlacedPage;
use craft_review::comments::{CommentAnchor, CommentMessage, CommentThread, ThreadId};
use craft_review::ui::{BalloonItem, BalloonPlace, CommentBalloons, CommentEdit, CommentsPanelState, CommentsWords};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::{Direction, Env};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Pos2, Rect, Vec2, pos2, vec2};

fn thread(id: u64, text: &str) -> CommentThread {
    CommentThread {
        id: ThreadId(id),
        anchor: CommentAnchor::Page { page: 0, at: [0.0, 0.0] },
        kind: None,
        color: None,
        messages: vec![CommentMessage {
            author: "Ana".into(),
            created: 0,
            modified: None,
            text: text.into(),
            reactions: Vec::new(),
            read: true,
            deletable: true,
        }],
        statuses: Vec::new(),
        reply_statuses: Vec::new(),
        marked: false,
        locked: false,
        resolved: false,
    }
}

fn reply(author: &str, text: &str, created: i64) -> CommentMessage {
    CommentMessage { author: author.into(), created, modified: None, text: text.into(), reactions: Vec::new(), read: true, deletable: true }
}

/// A panel state with thread `id` selected.
fn selecting(id: u64) -> CommentsPanelState {
    let mut state = CommentsPanelState::default();
    state.selected = craft_behavior::Selection::single(ThreadId(id));
    state
}

/// The page at (20, 20), 200 wide, at one screen point per page point.
fn page() -> PlacedPage {
    PlacedPage::new(0, Rect::from_min_size(pos2(20.0, 20.0), vec2(200.0, 1200.0)), 1.0, (0.0, 1200.0))
}

/// Balloons over `threads`, each anchored at the page height beside it, with what a pass reported kept.
struct Shown {
    fixture: Fixture,
    state: Rc<RefCell<CommentsPanelState>>,
    edits: Rc<RefCell<Vec<CommentEdit>>>,
    cards: Rc<RefCell<Vec<(ThreadId, Rect)>>>,
}

impl Shown {
    fn new(threads: Vec<(CommentThread, f32)>, state: CommentsPanelState, place: BalloonPlace, room: Vec2, direction: Direction) -> Shown {
        Shown::with(threads, state, place, room, direction, false)
    }

    /// [`Shown::new`] with the balloons `read_only` or not.
    fn with(
        threads: Vec<(CommentThread, f32)>,
        state: CommentsPanelState,
        place: BalloonPlace,
        room: Vec2,
        direction: Direction,
        read_only: bool,
    ) -> Shown {
        let state = Rc::new(RefCell::new(state));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let cards = Rc::new(RefCell::new(Vec::new()));
        let (shown_state, shown_edits, shown_cards) = (state.clone(), edits.clone(), cards.clone());
        let pages = [page()];
        let mut fixture = Fixture::new(move |ui| {
            let items: Vec<BalloonItem<'_>> = threads.iter().map(|(thread, y)| BalloonItem::thread(thread, 0, Pos2::new(30.0, *y))).collect();
            let mut state = shown_state.borrow_mut();
            let out = CommentBalloons::new("Comments", &pages, &items, &mut state).place(place).now(Some(3_600)).read_only(read_only).show(ui);
            shown_edits.borrow_mut().extend(out.edits);
            *shown_cards.borrow_mut() = out.cards;
        });
        fixture.room(room).direction(direction).settle();
        Shown { fixture, state, edits, cards }
    }

    fn card(&self, id: u64) -> Rect {
        let cards = self.cards.borrow();
        cards.iter().find(|(thread, _)| *thread == ThreadId(id)).map(|(_, rect)| *rect).expect("the thread's card")
    }
}

fn room() -> Vec2 {
    vec2(900.0, 900.0)
}

/// The cards of three threads whose anchors are 100, 110 and 400 down the page, given in the order 400, 100, 110:
/// they stack in anchor order, the second is pushed below the first, and the late one stays at its anchor.
#[trial]
fn cards_stack_down_a_page_in_anchor_order_without_overlap_and_a_late_anchor_keeps_its_place() {
    let threads = vec![(thread(3, "Late"), 400.0), (thread(1, "First"), 100.0), (thread(2, "Second"), 110.0)];
    let shown = Shown::new(threads, CommentsPanelState::default(), BalloonPlace::Column, room(), Direction::Ltr);
    let (first, second, late) = (shown.card(1), shown.card(2), shown.card(3));
    assert!((first.top() - 120.0).abs() < 0.5, "the first card sits at its anchor: {first:?}");
    assert!(second.top() >= first.bottom(), "the second card does not overlap the first: {first:?} {second:?}");
    assert!(second.top() > 130.0, "the second card was pushed below its own anchor: {second:?}");
    assert!(late.top() >= second.bottom(), "the late card does not overlap the second: {second:?} {late:?}");
    assert!((late.top() - 420.0).abs() < 0.5, "a card whose anchor lies below the card before keeps its anchor: {late:?}");
}

/// Cards near the foot of a short page run past it; the next page's card, anchored near its top, goes below them in
/// the shared column rather than over them, and every card stays at or below its anchor.
#[trial]
fn cards_that_run_past_a_page_push_the_next_pages_cards_down() {
    let anchors = [(1, 0, 150.0), (2, 0, 160.0), (3, 0, 170.0), (4, 1, 5.0)];
    let threads: Vec<(CommentThread, usize, f32)> = anchors.iter().map(|&(id, page, y)| (thread(id, "A comment"), page, y)).collect();
    let pages = [
        PlacedPage::new(0, Rect::from_min_size(pos2(20.0, 20.0), vec2(200.0, 200.0)), 1.0, (0.0, 200.0)),
        PlacedPage::new(1, Rect::from_min_size(pos2(20.0, 230.0), vec2(200.0, 200.0)), 1.0, (0.0, 200.0)),
    ];
    let cards = Rc::new(RefCell::new(Vec::new()));
    let shown_cards = cards.clone();
    let shown_pages = pages.clone();
    let mut fixture = Fixture::new(move |ui| {
        let items: Vec<BalloonItem<'_>> = threads.iter().map(|(thread, page, y)| BalloonItem::thread(thread, *page, Pos2::new(30.0, *y))).collect();
        let mut state = CommentsPanelState::default();
        let out = CommentBalloons::new("Comments", &shown_pages, &items, &mut state).place(BalloonPlace::Column).now(Some(3_600)).show(ui);
        *shown_cards.borrow_mut() = out.cards;
    });
    fixture.room(room()).settle();
    let mut cards = cards.borrow().clone();
    assert_eq!(cards.len(), anchors.len(), "every thread has a card: {cards:?}");
    let anchor = |id: ThreadId| anchors.iter().find(|a| ThreadId(a.0) == id).map(|&(_, page, y)| pages[page].rect.top() + y).expect("an anchor");
    assert!(
        cards.iter().filter(|(id, _)| *id != ThreadId(4)).any(|(_, rect)| rect.bottom() > pages[1].rect.top()),
        "the first page's cards run past its foot: {cards:?}"
    );
    cards.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    for pair in cards.windows(2) {
        assert!(pair[1].1.top() >= pair[0].1.bottom(), "no card lies over another: {cards:?}");
    }
    assert!(cards.iter().all(|(id, rect)| rect.top() + 0.5 >= anchor(*id)), "each card is at or below its anchor: {cards:?}");
}

/// Two pages side by side share one column: the right page's card, anchored near the top, keeps its place above the
/// left page's cards that sit near the foot, and no card lies over another.
#[trial]
fn a_card_beside_a_spread_keeps_its_anchor_when_the_other_pages_cards_are_lower() {
    let anchors = [(1, 0, 150.0), (2, 0, 160.0), (3, 1, 5.0)];
    let threads: Vec<(CommentThread, usize, f32)> = anchors.iter().map(|&(id, page, y)| (thread(id, "A comment"), page, y)).collect();
    let pages = [
        PlacedPage::new(0, Rect::from_min_size(pos2(20.0, 20.0), vec2(200.0, 200.0)), 1.0, (0.0, 200.0)),
        PlacedPage::new(1, Rect::from_min_size(pos2(230.0, 20.0), vec2(200.0, 200.0)), 1.0, (0.0, 200.0)),
    ];
    let cards = Rc::new(RefCell::new(Vec::new()));
    let shown_cards = cards.clone();
    let shown_pages = pages.clone();
    let mut fixture = Fixture::new(move |ui| {
        let items: Vec<BalloonItem<'_>> = threads.iter().map(|(thread, page, y)| BalloonItem::thread(thread, *page, Pos2::new(30.0, *y))).collect();
        let mut state = CommentsPanelState::default();
        let out = CommentBalloons::new("Comments", &shown_pages, &items, &mut state).place(BalloonPlace::Column).now(Some(3_600)).show(ui);
        *shown_cards.borrow_mut() = out.cards;
    });
    fixture.room(room()).settle();
    let mut cards = cards.borrow().clone();
    assert_eq!(cards.len(), anchors.len(), "every thread has a card: {cards:?}");
    let right = cards.iter().find(|(id, _)| *id == ThreadId(3)).map(|(_, rect)| *rect).expect("the right page's card");
    assert!((right.top() - 25.0).abs() < 0.5, "the right page's card keeps its anchor: {cards:?}");
    cards.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    for pair in cards.windows(2) {
        assert!(pair[1].1.top() >= pair[0].1.bottom(), "no card lies over another: {cards:?}");
    }
}

/// Floating cards sit beside the page when the room allows and over its edge when it does not.
#[trial]
fn a_floating_card_sits_beside_the_page_when_there_is_room_and_over_its_edge_when_not() {
    let page = page().rect;
    let at = |width: f32| {
        let shown =
            Shown::new(vec![(thread(1, "Hello"), 100.0)], CommentsPanelState::default(), BalloonPlace::Floating, vec2(width, 600.0), Direction::Ltr);
        shown.card(1)
    };
    let wide = at(900.0);
    assert!(wide.left() >= page.right(), "with room the card is beside the page: {wide:?} {page:?}");
    let narrow = at(300.0);
    assert!(narrow.left() < page.right() && narrow.right() > page.right(), "without room the card overlaps the page's edge: {narrow:?} {page:?}");
}

/// A click on a card selects it; a reply typed in the selected card goes into the state's reply, and Post reports it.
#[trial]
fn selecting_a_card_and_posting_a_reply_report_the_matching_edits() {
    let threads = vec![(thread(1, "First"), 100.0), (thread(2, "Second"), 400.0)];
    let mut shown = Shown::new(threads, CommentsPanelState::default(), BalloonPlace::Column, room(), Direction::Ltr);
    let words = CommentsWords::default();
    let card = shown.card(1);
    shown.fixture.click_at(card.center()).settle();
    assert!(
        shown.edits.borrow().iter().any(|edit| matches!(edit, CommentEdit::Select(threads) if threads == &[ThreadId(1)])),
        "a click on a card reports its selection: {:?}",
        shown.edits.borrow()
    );
    assert_eq!(shown.state.borrow().selected.lead, Some(ThreadId(1)));
    let reply = shown.fixture.by_label(words.reply.as_str()).expect("the selected card's reply field");
    shown.fixture.click(&reply).settle();
    shown.fixture.type_text("Thanks").settle();
    assert_eq!(shown.state.borrow().reply, "Thanks", "the typed reply goes into the bound reply");
    let post = shown.fixture.by_label(words.post.as_str()).expect("the reply's Post");
    shown.fixture.click(&post).settle();
    assert!(
        shown.edits.borrow().iter().any(|edit| matches!(edit, CommentEdit::Reply { thread, text, .. } if *thread == ThreadId(1) && text == "Thanks")),
        "Post reports the reply: {:?}",
        shown.edits.borrow()
    );
    assert!(shown.state.borrow().reply.is_empty(), "a posted reply clears the binding");
}

/// An edit draft the app could not write back stays when its card is selected again, as the old WordCraft kept a
/// refused draft for when its balloon was selected again; selecting another card drops it.
#[trial]
fn reselecting_a_card_keeps_its_edit_draft() {
    let threads = vec![(thread(1, "First"), 100.0), (thread(2, "Second"), 400.0)];
    // The app left the balloon (no card selected) and kept the draft the document refused.
    let mut left = CommentsPanelState::default();
    left.editing = Some((ThreadId(1), 0, "Edited".into()));
    let mut shown = Shown::new(threads, left, BalloonPlace::Column, room(), Direction::Ltr);
    // A click on the card's heading, above the open edit's field.
    let card = shown.card(1);
    shown.fixture.click_at(card.left_top() + vec2(30.0, 8.0)).settle();
    assert_eq!(shown.state.borrow().selected.lead, Some(ThreadId(1)), "the click selects the card");
    assert_eq!(shown.state.borrow().editing, Some((ThreadId(1), 0, "Edited".into())), "the card's own draft survives its selection");

    let other = shown.card(2);
    shown.fixture.click_at(other.center()).settle();
    assert_eq!(shown.state.borrow().selected.lead, Some(ThreadId(2)));
    assert_eq!(shown.state.borrow().editing, None, "selecting another card drops the draft, as before");
}

/// The inline editor takes the keyboard in the pass it opens, so typing needs no second click on its field, as the
/// old WordCraft's balloon took typing once selected. An editor that stays open does not take the keyboard back.
/// While the edit is open the card offers no reply, so the keyboard goes elsewhere through a field of the host.
#[trial]
fn an_edit_that_opens_takes_the_keyboard() {
    let threads = [(thread(1, "First"), 100.0)];
    let state = Rc::new(RefCell::new(selecting(1)));
    let host = Rc::new(RefCell::new(String::new()));
    let (shown_state, shown_host) = (state.clone(), host.clone());
    let pages = [page()];
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Elsewhere", Bind::bound(&mut shown_host.borrow_mut())).show(ui);
        let items: Vec<BalloonItem<'_>> = threads.iter().map(|(thread, y)| BalloonItem::thread(thread, 0, Pos2::new(30.0, *y))).collect();
        let mut state = shown_state.borrow_mut();
        let _ = CommentBalloons::new("Comments", &pages, &items, &mut state).place(BalloonPlace::Column).now(Some(3_600)).show(ui);
    });
    fixture.room(room()).settle();
    let words = CommentsWords::default();
    // The app opens the edit of the selected card's comment, as on a click on its balloon.
    state.borrow_mut().editing = Some((ThreadId(1), 0, "First".into()));
    fixture.settle();
    fixture.type_text("!").settle();
    let draft = || state.borrow().editing.as_ref().map(|(.., text)| text.clone());
    assert!(draft().is_some_and(|text| text.contains('!') && text.len() == "First!".len()), "typing reaches the edit that opened: {:?}", draft());
    assert!(fixture.by_label(words.reply.as_str()).is_none(), "the card offers no reply field while the edit is open");
    assert!(fixture.by_label(words.reply_button.as_str()).is_none(), "nor the Reply button that focuses it");
    assert!(fixture.by_label(words.resolve.as_str()).is_some(), "Resolve stays");

    // Another field takes the keyboard; the open edit does not take it back.
    let elsewhere = fixture.by_label("Elsewhere").expect("the host's field");
    fixture.click(&elsewhere).settle();
    fixture.idle(3);
    fixture.type_text("x").settle();
    assert_eq!(host.borrow().as_str(), "x", "the other field keeps the keyboard");
    assert!(draft().is_some_and(|text| !text.contains('x')), "the edit does not take the keyboard back: {:?}", draft());
}

/// Guards `CommentBalloons::read_only`: while comments cannot change, a selected card takes no typing, as the panel's
/// rows do: it shows no reply field, and text typed after a click on it reaches no reply.
#[trial]
fn a_read_only_card_takes_no_typing() {
    let threads = vec![(thread(1, "First"), 100.0)];
    let selected = selecting(1);
    let mut shown = Shown::with(threads, selected, BalloonPlace::Column, room(), Direction::Ltr, true);
    let words = CommentsWords::default();
    assert!(shown.fixture.by_label(words.reply.as_str()).is_none(), "a read-only card shows no reply field");
    let card = shown.card(1);
    shown.fixture.click_at(card.center()).settle();
    shown.fixture.type_text("Thanks").settle();
    assert!(shown.state.borrow().reply.is_empty(), "typing reaches no reply: {:?}", shown.state.borrow().reply);
    assert!(!shown.edits.borrow().iter().any(|edit| matches!(edit, CommentEdit::Reply { .. })), "no reply is reported: {:?}", shown.edits.borrow());
}

/// The selected card's buttons: Reply puts the focus in the reply field, Resolve and Reopen report `Resolve`, Delete reports
/// `Delete` of the whole thread.
#[trial]
fn a_selected_card_in_buttons_form_reports_reply_resolve_reopen_and_delete() {
    let words = CommentsWords::default();
    let selected = || selecting(1);
    let open = vec![(thread(1, "Open"), 100.0)];
    let mut shown = Shown::new(open.clone(), selected(), BalloonPlace::Column, room(), Direction::Ltr);

    let reply = shown.fixture.by_label(words.reply_button.as_str()).expect("the Reply button");
    shown.fixture.click(&reply).settle();
    shown.fixture.type_text("x").settle();
    assert_eq!(shown.state.borrow().reply, "x", "Reply puts the focus in the reply field");

    let resolve = shown.fixture.by_label(words.resolve.as_str()).expect("the Resolve button");
    shown.fixture.click(&resolve).settle();
    assert!(
        shown.edits.borrow().iter().any(|edit| matches!(edit, CommentEdit::Resolve { thread, resolved: true, .. } if *thread == ThreadId(1))),
        "Resolve reports resolved: {:?}",
        shown.edits.borrow()
    );

    let delete = shown.fixture.by_label(words.delete.as_str()).expect("the Delete button");
    shown.fixture.click(&delete).settle();
    assert!(
        shown.edits.borrow().iter().any(|edit| matches!(edit, CommentEdit::Delete { thread, index: 0, .. } if *thread == ThreadId(1))),
        "Delete reports the thread: {:?}",
        shown.edits.borrow()
    );

    let mut done = thread(1, "Done");
    done.resolved = true;
    let mut shown = Shown::new(vec![(done, 100.0)], selected(), BalloonPlace::Column, room(), Direction::Ltr);
    assert!(shown.fixture.by_label(words.resolve.as_str()).is_none(), "a resolved thread offers Reopen, not Resolve");
    let reopen = shown.fixture.by_label(words.reopen.as_str()).expect("the Reopen button");
    shown.fixture.click(&reopen).settle();
    assert!(
        shown.edits.borrow().iter().any(|edit| matches!(edit, CommentEdit::Resolve { thread, resolved: false, .. } if *thread == ThreadId(1))),
        "Reopen reports not resolved: {:?}",
        shown.edits.borrow()
    );
}

#[trial]
fn a_host_can_require_reopening_a_balloon_before_replying() {
    let mut closed = thread(1, "Resolved");
    closed.resolved = true;
    let host = RefCell::new((closed, selecting(1)));
    let pages = [page()];
    let mut fixture = Fixture::new(move |ui| {
        let (thread, state) = &mut *host.borrow_mut();
        let items = [BalloonItem::thread(thread, 0, Pos2::new(30.0, 100.0))];
        let out = CommentBalloons::new("Comments", &pages, &items, state).reply_to_resolved(false).show(ui);
        if out.edits.iter().any(|edit| matches!(edit, CommentEdit::Resolve { thread: ThreadId(1), resolved: false, .. })) {
            thread.resolved = false;
        }
    });
    fixture.room(room()).settle();
    let words = CommentsWords::default();
    assert!(fixture.by_label(words.reply_button.as_str()).is_none());
    assert!(fixture.by_label(words.reply.as_str()).is_none());
    assert!(fixture.by_label(words.post.as_str()).is_none());
    assert!(fixture.by_label(words.delete.as_str()).is_some());
    let reopen = fixture.by_label(words.reopen.as_str()).expect("Reopen is still offered");
    fixture.click(&reopen).settle();
    assert!(fixture.by_label(words.reply.as_str()).is_some(), "the reopened thread offers a reply field");
}

/// Long bodies are cut to ten rows by the text layout (`Wrap::Clamp`), selected or not, so the next card stays in view; a locked card's text stays in its
/// card; under right-to-left a card's text starts at its right edge.
#[trial]
fn balloons_stack_without_overlap_clip_long_bodies_and_keep_the_next_card_in_view() {
    let long = "lorem ipsum dolor ".repeat(120);
    let mut locked = thread(4, "Locked body");
    locked.locked = true;
    let threads = vec![(thread(1, &long), 100.0), (thread(2, "Short."), 110.0), (thread(3, &long), 120.0), (locked, 130.0)];
    let state = selecting(3);
    let shown = Shown::new(threads, state, BalloonPlace::Column, vec2(900.0, 1100.0), Direction::Ltr);
    let texts = shown.fixture.texts().to_vec();
    let line = texts.iter().find(|text| text.text == "Short.").map(|text| text.rect.height()).expect("the short card's body");
    assert!(line > 0.0, "a row of text has a height");

    let cards: Vec<Rect> = (1..=4).map(|id| shown.card(id)).collect();
    for pair in cards.windows(2) {
        assert!(pair[1].top() >= pair[0].bottom(), "the cards do not overlap: {cards:?}");
    }
    for id in [1, 3] {
        let card = shown.card(id);
        let body = texts
            .iter()
            .find(|text| text.text.starts_with("lorem") && text.rect.min.y >= card.top() - 1.0 && text.rect.min.y <= card.bottom())
            .expect("the long body of the card");
        assert!(body.rect.height() <= 10.0 * line + 1.0, "card {id}: the body is cut to ten rows: {:?} for a row of {line}", body.rect);
        assert!(body.rect.height() >= 9.0 * line, "card {id}: ten rows of the body show: {:?}", body.rect);
        assert!(body.elided, "card {id}: the cut body says it is cut");
    }
    let last = cards[3];
    assert!(last.bottom() <= 1100.0, "the card after the long ones stays in view: {last:?}");

    let own = texts.iter().find(|text| text.text == "Locked body").expect("the locked card's body");
    assert!(cards[3].contains_rect(own.rect), "a read-only card's text stays inside its rect: {:?} in {:?}", own.rect, cards[3]);

    // The card's own padding, read from a left-to-right twin: the text starts that far in from the edge it starts at.
    let ltr = Shown::new(vec![(thread(1, "الهامش ضيق"), 100.0)], CommentsPanelState::default(), BalloonPlace::Column, room(), Direction::Ltr);
    let ltr_body = ltr.fixture.texts().iter().find(|text| text.text == "الهامش ضيق").expect("the left-to-right body").clone();
    let pad = ltr_body.rect.min.x - ltr.card(1).min.x;
    let rtl = Shown::new(vec![(thread(1, "الهامش ضيق"), 100.0)], CommentsPanelState::default(), BalloonPlace::Column, room(), Direction::Rtl);
    let card = rtl.card(1);
    let body = rtl.fixture.texts().iter().find(|text| text.text == "الهامش ضيق").expect("the right-to-left body").clone();
    assert!(body.rect.max.x >= card.max.x - pad - 0.5, "a right-to-left card's text starts at its right edge: {:?} in {card:?}", body.rect);
}

/// Balloons show the local date and minute on the root and on each reply, even after a week, and omit it for an
/// undated message.
#[trial]
fn balloons_show_the_local_date_and_minute_on_the_root_and_each_reply() {
    const STAMP: i64 = 1_800_000_045;
    const REPLY_STAMP: i64 = STAMP + 20 * 60;
    const LATER: i64 = STAMP + 30 * 24 * 60 * 60;

    let mut first = thread(1, "Root body");
    first.messages[0].created = STAMP;
    first.messages.push(reply("Bo", "Reply body", REPLY_STAMP));
    let threads = [(first, 100.0)];
    let expected = Rc::new(RefCell::new(None));
    let shown = expected.clone();
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let dates = env.dates();
        *shown.borrow_mut() = Some((
            dates.format(DateTime::from_unix(STAMP, TimeZone::Local), DateStyle::DATE_TIME),
            dates.format(DateTime::from_unix(REPLY_STAMP, TimeZone::Local), DateStyle::DATE_TIME),
            dates.format(DateTime::from_unix(STAMP, TimeZone::Local), DateStyle::DATE),
        ));
        let pages = [page()];
        let items: Vec<BalloonItem<'_>> = threads.iter().map(|(thread, y)| BalloonItem::thread(thread, 0, Pos2::new(30.0, *y))).collect();
        let mut state = CommentsPanelState::default();
        let _ = CommentBalloons::new("Comments", &pages, &items, &mut state).place(BalloonPlace::Column).now(Some(LATER)).show(ui);
    });
    fixture.room(room()).settle();
    let (root, reply_stamp, date_only) = expected.borrow().clone().expect("formatted timestamps");
    assert_ne!(root, reply_stamp, "the root and reply show distinct timestamps");
    assert_ne!(root, date_only, "the timestamp keeps the time of day after a week");
    let texts = fixture.texts();
    assert!(texts.iter().any(|run| run.text == root && !run.elided), "the root timestamp is painted: {texts:?}");
    assert!(texts.iter().any(|run| run.text == reply_stamp && !run.elided), "the reply timestamp is painted: {texts:?}");

    let mut undated = thread(2, "Undated body");
    undated.messages.push(reply("Bo", "Undated reply", 0));
    let threads = [(undated, 100.0)];
    let epoch = Rc::new(RefCell::new(None));
    let shown = epoch.clone();
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        *shown.borrow_mut() = Some(env.dates().format(DateTime::from_unix(0, TimeZone::Local), DateStyle::DATE_TIME));
        let pages = [page()];
        let items: Vec<BalloonItem<'_>> = threads.iter().map(|(thread, y)| BalloonItem::thread(thread, 0, Pos2::new(30.0, *y))).collect();
        let mut state = CommentsPanelState::default();
        let _ = CommentBalloons::new("Comments", &pages, &items, &mut state).place(BalloonPlace::Column).now(Some(STAMP)).show(ui);
    });
    fixture.room(room()).settle();
    let epoch = epoch.borrow().clone().expect("the epoch timestamp");
    let texts = fixture.texts();
    assert!(texts.iter().any(|run| run.text == "Undated body"), "the undated body is painted");
    assert!(texts.iter().any(|run| run.text == "Undated reply"), "the undated reply is painted");
    assert!(texts.iter().all(|run| run.text != epoch), "an undated message shows no timestamp: {texts:?}");
    assert!(texts.iter().all(|run| run.text != "Just now"), "an undated message shows no relative age: {texts:?}");
}

/// At the narrow dock width the balloon timestamp wraps in full and the card grows to keep the next card below it.
#[trial]
fn a_narrow_balloon_wraps_the_timestamp_instead_of_cutting_it() {
    const STAMP: i64 = 1_800_000_045;
    const REPLY_STAMP: i64 = STAMP + 20 * 60;

    let mut first = thread(1, "First body");
    first.messages[0].created = STAMP;
    let mut second = thread(2, "Second body");
    second.messages[0].created = STAMP;
    second.messages.push(reply("Bo", "Reply body", REPLY_STAMP));
    let threads = [(first, 100.0), (second, 110.0)];
    let expected = Rc::new(RefCell::new(None));
    let shown = expected.clone();
    let cards = Rc::new(RefCell::new(Vec::new()));
    let shown_cards = cards.clone();
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let dates = env.dates();
        *shown.borrow_mut() = Some((
            dates.format(DateTime::from_unix(STAMP, TimeZone::Local), DateStyle::DATE_TIME),
            dates.format(DateTime::from_unix(REPLY_STAMP, TimeZone::Local), DateStyle::DATE_TIME),
        ));
        let pages = [page()];
        let items: Vec<BalloonItem<'_>> = threads.iter().map(|(thread, y)| BalloonItem::thread(thread, 0, Pos2::new(30.0, *y))).collect();
        let mut state = CommentsPanelState::default();
        let out = CommentBalloons::new("Comments", &pages, &items, &mut state)
            .place(BalloonPlace::Column)
            .width(120.0)
            .now(Some(STAMP + 30 * 24 * 60 * 60))
            .show(ui);
        *shown_cards.borrow_mut() = out.cards;
    });
    fixture.room(room()).settle();
    let (root, reply) = expected.borrow().clone().expect("formatted timestamps");
    let cards = cards.borrow().clone();
    assert_eq!(cards.len(), 2, "both threads have a card: {cards:?}");
    for text in [&root, &reply] {
        let run = fixture.texts().iter().find(|run| run.text == *text).unwrap_or_else(|| panic!("the full timestamp {text:?} is painted"));
        assert!(!run.elided, "the timestamp wraps instead of being cut: {run:?}");
        assert!(cards.iter().any(|(_, rect)| rect.contains_rect(run.rect)), "the timestamp stays inside its card: {run:?} in {cards:?}");
    }
    let mut sorted = cards.clone();
    sorted.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    assert!(sorted[1].1.top() >= sorted[0].1.bottom(), "the wrapped timestamp grows the card and pushes the next one down: {cards:?}");
}
