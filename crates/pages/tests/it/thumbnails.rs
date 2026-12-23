//! The page thumbnails: the New Slide row is a row of the grid and asks for a new page; the current page follows a
//! move; an Organize check toggles its page.

use craft_behavior::{Selection, SelectionChange};
use craft_pages::ui::PageSource;
use craft_pages::ui::fixtures::{DemoPages, PAPER};
use craft_pages::ui::{PageThumbnails, ThumbnailArrangement, ThumbnailEvent, ThumbnailSection, moved_page};
use craft_ui::contract::{ReorderMove, Role, Show as _};
use craft_ui::primitives::textures::{FakeThumbSource, Revision, ThumbRender, ThumbRequest, ThumbSource};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct RecordedPages {
    pages: DemoPages,
    sides: Rc<RefCell<Vec<u32>>>,
}

impl craft_ui::primitives::textures::ThumbSource<usize> for RecordedPages {
    fn revision(&self, key: &usize, request: &craft_ui::primitives::textures::ThumbRequest) -> craft_ui::primitives::textures::Revision {
        self.pages.revision(key, request)
    }

    fn render(&self, key: &usize, request: &craft_ui::primitives::textures::ThumbRequest) -> craft_ui::primitives::textures::ThumbRender {
        self.sides.borrow_mut().push(request.side);
        self.pages.render(key, request)
    }
}

impl craft_pages::ui::PageSource for RecordedPages {
    fn page_count(&self) -> usize {
        self.pages.page_count()
    }

    fn page_size(&self, page: usize) -> craft_behavior::kurbo::Size {
        self.pages.page_size(page)
    }
}

#[trial]
fn zoomed_grid_requests_a_picture_at_the_drawn_size() {
    let sides = Rc::new(RefCell::new(Vec::new()));
    let pages = RecordedPages { pages: DemoPages::new(1), sides: Rc::clone(&sides) };
    let mut picked = Selection::default();
    let mut zoom = 3.0;
    let mut fixture = Fixture::new(move |ui| {
        let _ = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).arrangement(ThumbnailArrangement::Organize).size(&mut zoom).show(ui);
    });
    fixture.room(vec2(16000.0, 12000.0));
    fixture.ctx().set_pixels_per_point(16.0);
    fixture.settle();
    let side = sides.borrow().iter().copied().max().expect("render requested") as f32;
    assert!(side > craft_ui::primitives::textures::ThumbnailOptions::new().max_side as f32, "the zoomed page requested only {side} pixels");
}

/// A wide side panel keeps its page strip in one vertical column.
#[trial]
fn a_wide_thumbnail_strip_keeps_pages_in_one_column() {
    let pages = DemoPages::new(3);
    let mut picked = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).show(ui);
    });
    fixture.room(vec2(500.0, 800.0)).settle();
    let first = fixture.by_label("Page 1").expect("first page").rect;
    let second = fixture.by_label("Page 2").expect("second page").rect;
    assert!(second.top() >= first.bottom(), "the strip stays in page order vertically: {first:?}, {second:?}");
}

/// A strip that fills its width shows one column as wide as a narrow panel, and pages side by side to the edge of a wide
/// one or at a smaller size.
#[trial]
fn a_strip_that_fills_its_width_puts_pages_side_by_side() {
    let zoom = Rc::new(Cell::new(1.0));
    let size = Rc::clone(&zoom);
    let pages = DemoPages::new(8);
    let mut picked = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut zoom = size.get();
        let _ = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).size(&mut zoom).fill_width(true).show(ui);
    });
    let page = |fixture: &Fixture, n: usize| fixture.by_label(&format!("Page {n}")).expect("the page").rect;
    let beside =
        |fixture: &Fixture| (page(fixture, 2).top() - page(fixture, 1).top()).abs() < 1.0 && page(fixture, 2).left() > page(fixture, 1).right();
    fixture.room(vec2(250.0, 800.0)).settle();
    assert!(page(&fixture, 2).top() >= page(&fixture, 1).bottom(), "one column in a narrow panel");
    let narrow = page(&fixture, 1).width();
    assert!(narrow > 200.0, "as wide as the panel: {narrow}");
    zoom.set(0.5);
    fixture.settle();
    assert!(beside(&fixture), "side by side at a smaller size");
    zoom.set(1.0);
    fixture.room(vec2(700.0, 800.0)).settle();
    assert!(beside(&fixture), "side by side in a wide panel");
    let top = page(&fixture, 1).top();
    let row_end = (1..=8).map(|n| page(&fixture, n)).filter(|r| (r.top() - top).abs() < 1.0).map(|r| r.right()).fold(0.0, f32::max);
    assert!(row_end > 650.0, "the row reaches the panel's edge: {row_end}");
}

#[trial]
fn organize_keeps_room_above_and_below_landscape_pages() {
    struct Landscape(DemoPages);
    impl craft_ui::primitives::textures::ThumbSource<usize> for Landscape {
        fn revision(&self, key: &usize, request: &craft_ui::primitives::textures::ThumbRequest) -> craft_ui::primitives::textures::Revision {
            self.0.revision(key, request)
        }
        fn render(&self, key: &usize, request: &craft_ui::primitives::textures::ThumbRequest) -> craft_ui::primitives::textures::ThumbRender {
            self.0.render(key, request)
        }
    }
    impl craft_pages::ui::PageSource for Landscape {
        fn page_count(&self) -> usize {
            1
        }
        fn page_size(&self, _: usize) -> craft_behavior::kurbo::Size {
            craft_behavior::kurbo::Size::new(792.0, 612.0)
        }
    }
    let pages = Landscape(DemoPages::new(1));
    let mut picked = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).arrangement(ThumbnailArrangement::Organize).show(ui);
    });
    fixture.room(vec2(600.0, 600.0)).settle();
    let page = fixture.by_label("Page 1").expect("page tile").rect;
    assert!(page.height() > page.width(), "the tile reserves room for its check and actions: {page:?}");
}

/// A click on the New Slide row asks for a new page and goes to no page.
#[trial]
fn the_new_slide_row_asks_for_a_new_page() {
    let events: Rc<RefCell<Vec<ThumbnailEvent>>> = Rc::default();
    let seen = Rc::clone(&events);
    let pages = DemoPages::new(2);
    let mut picked = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let out = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).new_page_row(true).show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(vec2(300.0, 600.0));
    fixture.settle();
    let row = fixture.by_label("New Slide").expect("the New Slide row");
    fixture.click(&row).settle();
    let events = events.borrow();
    assert!(events.iter().any(|event| matches!(event, ThumbnailEvent::NewPage)), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, ThumbnailEvent::Go(_) | ThumbnailEvent::Activate(_))), "{events:?}");
}

/// Each page's index after a move, for a block moved to the end and for one page moved to the front.
#[trial]
fn a_moved_page_keeps_its_identity_across_a_move() {
    let count = 5;
    // Pages 1 and 2 go after the rest: 0, 3, 4, 1, 2.
    let to_end = ReorderMove { key: 1_usize, keys: vec![1, 2], to: 3, copy: false, parent: None };
    let moved: Vec<usize> = (0..count).map(|page| moved_page(&to_end, page, count)).collect();
    assert_eq!(moved, vec![0, 3, 4, 1, 2]);
    // Page 3 goes first: 3, 0, 1, 2, 4.
    let to_front = ReorderMove { key: 3_usize, keys: vec![3], to: 0, copy: false, parent: None };
    let moved: Vec<usize> = (0..count).map(|page| moved_page(&to_front, page, count)).collect();
    assert_eq!(moved, vec![1, 2, 3, 0, 4]);
}

/// A value the rig and its trial share.
type Shared<T> = Rc<RefCell<T>>;

/// An Organize grid of `count` pages with id `id` and current page `current`; the events it reports and the picked set.
fn organize_rig(count: usize, id: egui::Id, current: usize) -> (Fixture, Shared<Vec<ThumbnailEvent>>, Shared<Selection<usize>>) {
    let events: Rc<RefCell<Vec<ThumbnailEvent>>> = Rc::default();
    let seen = Rc::clone(&events);
    let picked: Rc<RefCell<Selection<usize>>> = Rc::default();
    let held = Rc::clone(&picked);
    let pages = DemoPages::new(count);
    let mut fixture = Fixture::new(move |ui| {
        let mut picked = held.borrow_mut();
        let out = PageThumbnails::new("Pages", &pages, &mut picked, current, PAPER).arrangement(ThumbnailArrangement::Organize).id(id).show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(vec2(600.0, 600.0));
    fixture.settle();
    (fixture, events, picked)
}

/// The middle of page `n`'s tile (counted from 1).
fn tile(fixture: &Fixture, n: usize) -> egui::Pos2 {
    fixture.by_label(&format!("Page {n}")).expect("a tile per page").center()
}

#[trial]
fn escape_clears_the_focused_thumbnail_selection() {
    let (mut fixture, _, picked) = organize_rig(4, egui::Id::unique("organize"), 0);
    fixture.click_at(tile(&fixture, 2)).settle();
    assert!(picked.borrow().contains(&1));
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(!picked.borrow().contains(&1), "Escape clears the pick");
}

#[trial]
fn delete_over_unfocused_thumbnails_acts_on_the_pick() {
    let events: Rc<RefCell<Vec<ThumbnailEvent>>> = Rc::default();
    let seen = Rc::clone(&events);
    let pages = DemoPages::new(4);
    let mut picked = Selection::default();
    let mut text = String::from("draft");
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::buttons::Button::new("Other").show(ui);
        craft_ui::text::TextField::new("Draft", craft_ui::contract::Bind::bound(&mut text)).show(ui);
        let out = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(vec2(600.0, 600.0)).settle();
    fixture.click_at(tile(&fixture, 2)).settle();
    let other = fixture.by_label("Other").expect("other control");
    for _ in 0..3 {
        if craft_ui::testing::access::focused_key(fixture.tree()) == other.node {
            break;
        }
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    }
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), other.node, "the other control owns focus");
    let at = tile(&fixture, 2);
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).key(egui::Key::Delete, egui::Modifiers::NONE).settle();
    assert!(
        events.borrow().iter().any(|event| matches!(event, ThumbnailEvent::Delete(pages) if pages.as_slice() == [1])),
        "Delete reaches the picked page"
    );
    let deletes = events.borrow().iter().filter(|event| matches!(event, ThumbnailEvent::Delete(_))).count();
    let field = fixture.by_label("Draft").expect("text field");
    fixture.click(&field).settle();
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).key(egui::Key::Backspace, egui::Modifiers::NONE).settle();
    assert_eq!(
        events.borrow().iter().filter(|event| matches!(event, ThumbnailEvent::Delete(_))).count(),
        deletes,
        "the text field keeps its editing key"
    );
}

#[trial]
fn delete_over_unfocused_thumbnails_uses_the_current_page_when_unpicked() {
    let events: Rc<RefCell<Vec<ThumbnailEvent>>> = Rc::default();
    let seen = Rc::clone(&events);
    let pages = DemoPages::new(4);
    let mut picked = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::buttons::Button::new("Other").show(ui);
        let out = PageThumbnails::new("Pages", &pages, &mut picked, 1, PAPER).show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(vec2(600.0, 600.0)).settle();
    let other = fixture.by_label("Other").expect("other control");
    for _ in 0..3 {
        if craft_ui::testing::access::focused_key(fixture.tree()) == other.node {
            break;
        }
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    }
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), other.node);
    let at = tile(&fixture, 2);
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).key(egui::Key::Delete, egui::Modifiers::NONE).settle();
    assert!(
        events.borrow().iter().any(|event| matches!(event, ThumbnailEvent::Delete(pages) if pages.as_slice() == [1])),
        "Delete reaches the current page"
    );
}

/// What besides pages a dragged strip shows, and how wide its pages are.
#[derive(Clone, Copy, Debug, Default)]
struct Dragged {
    fill_width: bool,
    sections: bool,
    new_page_row: bool,
}

/// A strip of four pages in one column, shown as `with` says, and the drags' landings: the place of the dragged page.
fn dragged_strip(with: Dragged) -> (Fixture, impl Fn() -> Vec<usize>) {
    let events: Rc<RefCell<Vec<ThumbnailEvent>>> = Rc::default();
    let seen = Rc::clone(&events);
    let pages = DemoPages::new(4);
    let mut picked = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let sections = [("First", 0), ("Second", 2)].map(|(name, first)| ThumbnailSection { name: name.to_owned(), first, count: 2, open: true });
        let out = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER)
            .fill_width(with.fill_width)
            .sections(if with.sections { &sections } else { &[] })
            .new_page_row(with.new_page_row)
            .show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(vec2(220.0, 1600.0)).settle();
    let landed = move || {
        let landed = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                ThumbnailEvent::Reorder(craft_behavior::EditEvent::Set { after, .. } | craft_behavior::EditEvent::Commit { after, .. }) => {
                    Some(after.to)
                }
                _ => None,
            })
            .collect();
        events.borrow_mut().clear();
        landed
    };
    (fixture, landed)
}

/// One column takes a drop by a page's upper and lower halves, whatever else the strip shows; between two pages there is
/// no drop.
#[trial]
fn strip_drag_inserts_after_the_lower_half_of_a_page() {
    for fill_width in [false, true] {
        for (sections, new_page_row) in [(false, false), (true, false), (false, true)] {
            let with = Dragged { fill_width, sections, new_page_row };
            let (mut fixture, landed) = dragged_strip(with);
            let from = tile(&fixture, 1);
            let rect = fixture.by_label("Page 2").expect("second page").rect;
            let mut drop = |down: f32| {
                let to = egui::pos2(rect.left() + rect.width() * 0.25, rect.top() + rect.height() * down);
                fixture.drag_at(from, to - from).settle();
                landed()
            };
            assert_eq!(drop(0.25), Vec::<usize>::new(), "{with:?}: before the next page, where it is");
            // A grid's positions count its headers: with sections, the end of the first one.
            assert_eq!(drop(0.75), [if sections { 2 } else { 1 }], "{with:?}: after the next page");
        }
    }
}

/// In one column a page dropped anywhere on a section's header lands first in the section, and one dropped between two
/// pages stays.
#[trial]
fn a_one_column_strip_keeps_its_headers_and_gaps() {
    let (mut fixture, landed) = dragged_strip(Dragged { fill_width: true, sections: true, ..Dragged::default() });
    let from = tile(&fixture, 1);
    let (above, below) = (fixture.by_label("Page 2").expect("second page").rect, fixture.by_label("Page 3").expect("third page").rect);
    let header = (above.bottom() + below.top()) / 2.0;
    let mut drop = |y: f32| {
        fixture.drag_at(from, egui::pos2(above.center().x, y) - from).settle();
        landed()
    };
    // The first section's header and page, then the second's header: past the end of the first section, which is 2.
    for half in [-5.0, 5.0] {
        assert_eq!(drop(header + half), [3], "{half} from the middle of the header");
    }
    let (mut fixture, landed) = dragged_strip(Dragged { fill_width: true, ..Dragged::default() });
    let from = tile(&fixture, 1);
    let (above, below) = (fixture.by_label("Page 2").expect("second page").rect, fixture.by_label("Page 3").expect("third page").rect);
    assert!(below.top() - above.bottom() > 1.0, "a gap: {above:?}, {below:?}");
    fixture.drag_at(from, egui::pos2(above.center().x, (above.bottom() + below.top()) / 2.0) - from).settle();
    assert_eq!(landed(), Vec::<usize>::new(), "between two pages");
}

/// A drag the host ends with `cancel_press` (its pages changed under it) lands nothing on its release, and the next
/// drag lands its move on its release as any drag does.
#[trial]
fn after_a_cancelled_drag_the_next_drag_lands_its_move() {
    let id = egui::Id::unique("organize");
    let (mut fixture, events, _) = organize_rig(4, id, 0);
    let (from, to) = (tile(&fixture, 1), tile(&fixture, 3));
    let reorders = |events: &RefCell<Vec<ThumbnailEvent>>| events.borrow().iter().filter(|event| matches!(event, ThumbnailEvent::Reorder(_))).count();
    fixture.drag_hold_at(from, to - from);
    PageThumbnails::cancel_press(fixture.ctx(), id);
    fixture.frame(Vec::new());
    fixture.release_at(to).settle();
    assert_eq!(reorders(&events), 0, "the cancelled drag lands nothing: {:?}", events.borrow());
    fixture.drag_at(from, to - from).settle();
    assert_eq!(reorders(&events), 1, "the next drag lands its move: {:?}", events.borrow());
}

/// With no page picked, the current page counts as picked: a Cmd/Ctrl-click on another page picks both, and a
/// Shift-click picks the run from the current page.
#[trial]
fn a_modified_click_on_an_empty_pick_starts_from_the_current_page() {
    for (modifiers, want) in [(egui::Modifiers::COMMAND, vec![1, 3]), (egui::Modifiers::SHIFT, vec![1, 2, 3])] {
        let (mut fixture, _, picked) = organize_rig(5, egui::Id::unique("organize"), 1);
        let page = tile(&fixture, 4);
        fixture.hold(modifiers).click_at(page).settle();
        fixture.hold(egui::Modifiers::NONE);
        let picked = picked.borrow();
        let got: Vec<usize> = (0..5).filter(|page| picked.contains(page)).collect();
        assert_eq!(got, want, "{modifiers:?}-click on page 4 with page 2 current");
    }
}

/// In Organize a click on a page's check adds it to the picked pages without a modifier, and goes to it.
#[trial]
fn an_organize_check_toggles_its_page_without_modifiers_and_goes_to_it() {
    let events: Rc<RefCell<Vec<ThumbnailEvent>>> = Rc::default();
    let seen = Rc::clone(&events);
    let picked: Rc<RefCell<Selection<usize>>> = Rc::default();
    let held = Rc::clone(&picked);
    let pages = DemoPages::new(3);
    let mut fixture = Fixture::new(move |ui| {
        let mut picked = held.borrow_mut();
        let out = PageThumbnails::new("Pages", &pages, &mut picked, 2, PAPER).arrangement(ThumbnailArrangement::Organize).show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(vec2(600.0, 600.0));
    fixture.settle();
    for page in [0, 1] {
        let checks = fixture.by_role(Role::CHECK_BOX);
        let check = checks.get(page).cloned().expect("a check box on each page");
        fixture.click(&check).settle();
    }
    let events = events.borrow();
    for page in [0_usize, 1] {
        let expected = [ThumbnailEvent::Selection(SelectionChange::Toggle(page)), ThumbnailEvent::Go(page)];
        assert!(events.windows(2).any(|pair| pair == expected), "page {page}: {events:?}");
    }
    let picked = picked.borrow();
    assert!(picked.contains(&0) && picked.contains(&1) && !picked.contains(&2), "both checked pages are picked: {picked:?}");
}

/// Each open of the Organize grid reveals the page the host asks for, once: the second open too, after a click
/// picked a page of the first and the grid was hidden in between.
#[trial]
fn every_open_of_the_grid_reveals_the_asked_page() {
    let open = Rc::new(std::cell::Cell::new(true));
    let reveal = Rc::new(std::cell::Cell::new(Some(30_usize)));
    let current = Rc::new(std::cell::Cell::new(30_usize));
    let navigated = Rc::new(std::cell::Cell::new(false));
    let observed = Rc::clone(&navigated);
    let picked: Rc<RefCell<Selection<usize>>> = Rc::default();
    let (shown, asked, at, held) = (Rc::clone(&open), Rc::clone(&reveal), Rc::clone(&current), Rc::clone(&picked));
    let pages = DemoPages::new(60);
    let mut zoom = 1.0;
    let mut fixture = Fixture::new(move |ui| {
        if shown.get() {
            let mut picked = held.borrow_mut();
            let out = PageThumbnails::new("Pages", &pages, &mut picked, at.get(), PAPER)
                .arrangement(ThumbnailArrangement::Organize)
                .size(&mut zoom)
                .reveal(asked.take())
                .show(ui);
            for event in out.events {
                if let ThumbnailEvent::Go(page) = event {
                    observed.set(true);
                    at.set(page);
                }
            }
        }
    });
    fixture.room(vec2(600.0, 600.0));
    fixture.settle();
    assert!(!navigated.get(), "revealing the current page does not navigate the document");
    let in_view = |fixture: &Fixture, n: usize| {
        let grid = fixture.by_role(Role::LIST_BOX).first().map(|node| node.rect).expect("the grid");
        fixture.by_label(&format!("Page {n}")).is_some_and(|node| grid.contains_rect(node.rect))
    };
    assert!(in_view(&fixture, 31), "the first open shows page 31");
    let page = tile(&fixture, 32);
    fixture.click_at(page).settle();
    open.set(false);
    fixture.settle();
    current.set(45);
    *picked.borrow_mut() = Selection::default();
    open.set(true);
    reveal.set(Some(45));
    fixture.settle();
    assert!(in_view(&fixture, 46), "the second open shows page 46");
    assert!(!in_view(&fixture, 31), "and not the first open's pages");
}

/// The grid reports its latched middle-button auto-scroll while it runs, so a host can show and end it.
#[trial]
fn the_grid_reports_its_latched_auto_scroll() {
    let latched = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::clone(&latched);
    let pages = DemoPages::new(60);
    let mut picked = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let out = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER)
            .arrangement(ThumbnailArrangement::Organize)
            .middle_button(craft_behavior::MiddleButton::AutoScroll)
            .show(ui);
        seen.set(out.auto_scrolling);
    });
    fixture.room(vec2(600.0, 600.0));
    fixture.settle();
    let at = tile(&fixture, 2);
    let middle = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Middle, pressed, modifiers: egui::Modifiers::NONE };
    fixture.frame(vec![egui::Event::PointerMoved(at), middle(true)]);
    fixture.frame(vec![middle(false)]);
    fixture.frame(Vec::new());
    assert!(latched.get(), "a middle click latches the grid's auto-scroll");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    fixture.frame(Vec::new());
    assert!(!latched.get(), "Escape ends it");
}

/// In the strip the picked pages are kept beside the current page: Cmd/Ctrl- and Shift-clicks change them without
/// going to a page, and a plain click goes to its page and empties them; the next Shift-click ranges from there.
#[trial]
fn strip_picks_stay_beside_the_current_page() {
    let picked: Rc<RefCell<Selection<usize>>> = Rc::default();
    let held = Rc::clone(&picked);
    let current = Rc::new(std::cell::Cell::new(0_usize));
    let shown = Rc::clone(&current);
    let pages = DemoPages::new(5);
    let mut fixture = Fixture::new(move |ui| {
        let mut picked = held.borrow_mut();
        let out = PageThumbnails::new("Pages", &pages, &mut picked, shown.get(), PAPER).picks_beside_current(true).show(ui);
        for event in out.events {
            if let ThumbnailEvent::Go(page) = event {
                shown.set(page);
            }
        }
    });
    fixture.room(vec2(300.0, 1600.0));
    fixture.settle();
    let got = |picked: &RefCell<Selection<usize>>| (0..5).filter(|page| picked.borrow().contains(page)).collect::<Vec<_>>();

    let page = tile(&fixture, 3);
    fixture.hold(egui::Modifiers::COMMAND).click_at(page).settle();
    fixture.hold(egui::Modifiers::NONE);
    assert_eq!(got(&picked), [0, 2], "a Cmd/Ctrl-click picks the page beside the current one");
    assert_eq!(current.get(), 0, "a Cmd/Ctrl-click does not go to the page");

    let page = tile(&fixture, 2);
    fixture.click_at(page).settle();
    assert_eq!(current.get(), 1, "a plain click goes to the page");
    assert!(got(&picked).is_empty(), "a plain click empties the pick: {:?}", got(&picked));

    let page = tile(&fixture, 4);
    fixture.hold(egui::Modifiers::SHIFT).click_at(page).settle();
    fixture.hold(egui::Modifiers::NONE);
    assert_eq!(got(&picked), [1, 2, 3], "a Shift-click ranges from the page the plain click went to");
    assert_eq!(current.get(), 1, "a Shift-click does not go to the page");
}

/// Two pages of `width` by `height` points, their pictures rendered in that shape.
struct SizedPages {
    fake: FakeThumbSource<usize>,
    sizes: [kurbo::Size; 2],
}

impl SizedPages {
    fn new(width: u16, height: u16) -> Self {
        let size = kurbo::Size::new(f64::from(width), f64::from(height));
        SizedPages { fake: FakeThumbSource::new().aspect(u32::from(width), u32::from(height)), sizes: [size, size] }
    }

    /// Every picture fails to render.
    fn failing(width: u16, height: u16) -> Self {
        let size = kurbo::Size::new(f64::from(width), f64::from(height));
        Self::failing_sizes([size, size])
    }

    /// Every picture fails to render, and page `n` has `sizes[n]` (any number, however hostile).
    fn failing_sizes(sizes: [kurbo::Size; 2]) -> Self {
        SizedPages { fake: FakeThumbSource::new().failing(0..2), sizes }
    }
}

impl ThumbSource<usize> for SizedPages {
    fn revision(&self, key: &usize, request: &ThumbRequest) -> Revision {
        self.fake.revision(key, request)
    }

    fn render(&self, key: &usize, request: &ThumbRequest) -> ThumbRender {
        self.fake.render(key, request)
    }
}

impl PageSource for SizedPages {
    fn page_count(&self) -> usize {
        2
    }

    fn page_size(&self, at: usize) -> kurbo::Size {
        self.sizes.get(at).copied().unwrap_or_default()
    }
}

/// The rects painted in the unselected second page's tile of a two-page grid in `arrangement`, and the colour of the
/// panel the grid lies on.
fn rects_of_second_page(pages: impl PageSource + 'static, arrangement: ThumbnailArrangement) -> (Vec<egui::epaint::RectShape>, egui::Color32) {
    let (rects, panel, _) = shapes_of_second_page(pages, arrangement);
    (rects, panel)
}

/// [`rects_of_second_page`] and the bounds of the textured meshes (icons, pictures) painted in the same tile.
fn shapes_of_second_page(
    pages: impl PageSource + 'static,
    arrangement: ThumbnailArrangement,
) -> (Vec<egui::epaint::RectShape>, egui::Color32, Vec<egui::Rect>) {
    shapes_of_second_page_at(pages, arrangement, View::default())
}

/// How a grid is shown: its zoom, the theme's card thumbnail side when it is not the default (the theme allows up to
/// 512), the room it has and whether the strip fills it. The room is wide enough for the zoomed card, which a narrow
/// room would shrink.
#[derive(Clone, Copy)]
struct View {
    zoom: f64,
    card: Option<f32>,
    room: egui::Vec2,
    fill_width: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { zoom: 1.0, card: None, room: vec2(300.0, 800.0), fill_width: false }
    }
}

/// [`shapes_of_second_page`] shown as `view` says.
fn shapes_of_second_page_at(
    pages: impl PageSource + 'static,
    arrangement: ThumbnailArrangement,
    view: View,
) -> (Vec<egui::epaint::RectShape>, egui::Color32, Vec<egui::Rect>) {
    let mut zoom = view.zoom;
    let mut picked = Selection::default();
    let panel = Rc::new(std::cell::Cell::new(egui::Color32::TRANSPARENT));
    let seen = Rc::clone(&panel);
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = craft_ui::runtime::env::Env::of(ui).tokens.tokens().color.surface.panel.0;
        seen.set(egui::Color32::from_rgba_unmultiplied(r, g, b, a));
        let _ = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).arrangement(arrangement).size(&mut zoom).show(ui);
    });
    let mut root = craft_ui::runtime::env::RootEnv::default();
    if let Some(card) = view.card {
        root.sizes =
            std::sync::Arc::new(craft_theme::AppSizes::parse(format!(r#"{{"all":{{"size.thumb.card":{card}}}}}"#).as_bytes()).expect("sizes"));
    }
    fixture.root(root).room(view.room).settle();
    // Page 2 is neither current nor picked, and the pointer is away.
    let tile = fixture.by_label("Page 2").expect("second page").rect;
    let shapes = fixture.frame_shapes();
    // Nothing painted anywhere is NaN or infinite (checked before the tile filter below, which a NaN rect never passes).
    // Rects and meshes are checked on their raw numbers: visual bounds skip a NaN vertex and an invisible rect. Every
    // other shape is checked by its bounds, where an empty shape has none (not NaN).
    for shape in &shapes {
        match shape {
            egui::Shape::Rect(rect) => assert!(rect.rect.min.is_finite() && rect.rect.max.is_finite(), "a rect is finite: {rect:?}"),
            egui::Shape::Mesh(mesh) => assert!(mesh.vertices.iter().all(|vertex| vertex.pos.is_finite()), "a mesh is finite"),
            other => {
                let bounds = other.visual_bounding_rect();
                assert!(bounds == egui::Rect::NOTHING || (bounds.min.is_finite() && bounds.max.is_finite()), "a shape is finite: {other:?}");
            }
        }
    }
    let rects: Vec<_> = shapes
        .iter()
        .filter_map(|shape| if let egui::Shape::Rect(rect) = shape { Some(rect.clone()) } else { None })
        .filter(|rect| tile.contains_rect(rect.rect))
        .collect();
    let meshes = shapes
        .iter()
        .filter_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh.calc_bounds()) } else { None })
        .filter(|bounds| tile.contains_rect(*bounds))
        .collect();
    (rects, panel.get(), meshes)
}

/// The frame and the paper of the unselected second page of a two-page grid in `arrangement`, and the colour of the
/// panel the grid lies on.
fn frame_of_second_page(
    pages: impl PageSource + 'static,
    arrangement: ThumbnailArrangement,
) -> (egui::epaint::RectShape, egui::epaint::RectShape, egui::Color32) {
    let (rects, panel) = rects_of_second_page(pages, arrangement);
    // The picture is the biggest painted fill in the tile; the frame is a visible line stroked round it (not a
    // check box's edge or the selection border, which is clear at rest). A picture is snapped to whole pixels, so its
    // frame may be a fraction of a pixel inside it: the frame contains the picture to within half a pixel (a pixel for a sliver: its frame is about a pixel thin).
    let paper = rects.iter().filter(|rect| rect.fill.a() > 0).max_by(|a, b| a.rect.area().total_cmp(&b.rect.area())).cloned().expect("the picture");
    // Pixel snapping moves the picture by up to half a pixel; a sliver's frame is itself only about a pixel thin, so the
    // snap can move it a whole pixel off the picture.
    let slack = if paper.rect.size().min_elem() < 4.0 { 1.0 } else { 0.5 };
    let frame = rects
        .iter()
        .find(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.expand(slack).contains_rect(paper.rect))
        .cloned()
        .expect("a visible line round the picture");
    (frame, paper, panel)
}

/// The frame of the unselected second page when its picture failed, and the placeholder in its place: every visible
/// line as long as a page's edge is one rect (no second outline), and the placeholder fills it. Also asserts the page
/// reached `Failed` (the warning icon is painted, a square no wider than the placeholder's short side, at its centre) and that nothing painted
/// is NaN or infinite. Returns the frame.
fn one_outline_filled_by_the_placeholder(label: &str, pages: SizedPages, arrangement: ThumbnailArrangement) -> egui::Rect {
    one_outline_filled_by_the_placeholder_at(label, pages, arrangement, View::default())
}

/// [`one_outline_filled_by_the_placeholder`] at a grid zoom and theme card side (see [`shapes_of_second_page_at`]).
fn one_outline_filled_by_the_placeholder_at(label: &str, pages: SizedPages, arrangement: ThumbnailArrangement, view: View) -> egui::Rect {
    let (rects, _, meshes) = shapes_of_second_page_at(pages, arrangement, view);
    // The visible lines as long as a page's edge (the check box's is short).
    let lines: Vec<_> =
        rects.iter().filter(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.size().max_elem() > 40.0).collect();
    assert!(!lines.is_empty(), "{label}: a line is drawn round the page");
    let first = lines[0].rect;
    let off_by = |a: egui::Rect, b: egui::Rect| [a.left() - b.left(), a.top() - b.top(), a.right() - b.right(), a.bottom() - b.bottom()];
    for line in &lines {
        let off = off_by(line.rect, first);
        assert!(off.iter().all(|gap| gap.abs() <= 1.0), "{label}: the lines {:?} and {:?} are one rect (off by {off:?})", line.rect, first);
    }
    let placeholder = rects
        .iter()
        .filter(|rect| rect.fill.a() > 0 && rect.rect.size().max_elem() > 40.0)
        .max_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        .expect("the placeholder")
        .rect;
    let off = off_by(placeholder, first);
    assert!(off.iter().all(|gap| gap.abs() <= 1.0), "{label}: the placeholder {placeholder:?} fills the frame {first:?} (off by {off:?})");
    // The icon is a square no wider than the placeholder's short side, centred, and smaller than the placeholder in at
    // least one direction (so a fill mesh as big as the placeholder is not taken for it). On a narrow placeholder it can
    // be exactly as wide as the placeholder.
    let short_side = placeholder.width().min(placeholder.height());
    let warning = meshes.iter().find(|mesh| {
        (mesh.center() - placeholder.center()).length() <= 1.0
            && (mesh.width() - mesh.height()).abs() <= 0.5
            && mesh.width() <= short_side + 0.5
            && (mesh.width() < placeholder.width() - 0.5 || mesh.height() < placeholder.height() - 0.5)
    });
    // A sliver of a page leaves no room for an icon; every other placeholder carries it.
    assert!(
        placeholder.height().min(placeholder.width()) < 8.0 || warning.is_some(),
        "{label}: the page failed, so the warning icon is painted at the placeholder's centre ({meshes:?})"
    );
    first
}

/// While a page's picture failed, the placeholder in its place is the page's shape, so Organize's frame (which hugs
/// the page) and the placeholder's own edge are one line: no grey block stands taller than the frame and covers
/// its top and bottom lines.
#[trial]
fn the_organize_frame_hugs_a_placeholder_too() {
    one_outline_filled_by_the_placeholder("842x595", SizedPages::failing(842, 595), ThumbnailArrangement::Organize);
    one_outline_filled_by_the_placeholder("595x842", SizedPages::failing(595, 842), ThumbnailArrangement::Organize);
}

/// The strip's frame is the whole cell (the first page's shape), so a failed page of another shape has a placeholder
/// that fills the cell, not a shorter sunken rect inside the frame (a second outline).
#[trial]
fn the_strip_placeholder_fills_the_cell_frame() {
    let portrait = kurbo::Size::new(595.0, 842.0);
    let landscape = kurbo::Size::new(842.0, 595.0);
    one_outline_filled_by_the_placeholder(
        "landscape page 2 in a portrait strip",
        SizedPages::failing_sizes([portrait, landscape]),
        ThumbnailArrangement::Strip,
    );
}

/// The frame's width and height agree with `ratio` (width over height): within 3% where the shorter side is
/// several pixels, else (a sliver) the frame is thin: its shorter side is under 4 pixels and its longer one spans the cell.
fn assert_frame_ratio(label: &str, frame: egui::Rect, ratio: f64) {
    let (wide, high) = (f64::from(frame.width()), f64::from(frame.height()));
    let (long, short) = (wide.max(high), wide.min(high));
    // A nearly square page may lean either way once its frame is snapped to pixels.
    if (ratio - 1.0).abs() > 0.01 {
        assert!((wide > high) == (ratio > 1.0), "{label}: the frame {frame:?} leans the way the page's ratio {ratio} does");
    } else {
        assert!((wide - high).abs() <= 1.0, "{label}: the frame {frame:?} is square to within a pixel for the page's ratio {ratio}");
    }
    if ratio.max(1.0 / ratio) * 8.0 > long {
        assert!(short < 4.0 && long > 40.0, "{label}: the frame {frame:?} is a thin sliver for the page's ratio {ratio}");
    } else {
        let shown = wide / high;
        assert!((shown - ratio).abs() <= 0.03 * ratio, "{label}: the frame {frame:?} has the page's ratio {ratio} (is {shown})");
    }
}

/// A page size that is tiny, huge, zero or not a number still gives a placeholder the frame agrees with, and nothing
/// painted is NaN or infinite. The frame has the page's true ratio (0.4 x 0.3 is 4:3, 2.4 x 0.6 is 4:1, 200000 x 100000
/// is 2:1), a sliver stays a thin frame leaning the page's way (the ratios of the 1e39 sizes only give that way), and a
/// size that is not finite and positive is square.
#[trial]
fn hostile_page_sizes_keep_the_placeholder_and_frame_in_agreement() {
    let cases = [
        (1e39, 1.0, 1e39),
        (1.0, 1e39, 1e-39),
        (1e-6, 0.4, 2.5e-6),
        (f64::NAN, f64::NAN, 1.0),
        (f64::INFINITY, 1.0, 1.0),
        (0.0, 0.0, 1.0),
        (0.4, 0.3, 4.0 / 3.0),
        (0.8, 0.6, 4.0 / 3.0),
        (2.4, 0.6, 4.0),
        (200_000.0, 100_000.0, 2.0),
        (3e-3, 1e-3, 3.0),
        (612.0, 60000.0, 612.0 / 60000.0),
        // Past the tile's own ratio limit: the tile is still built and framed, thin and leaning the page's way.
        (1.0, 1000.0, 1e-3),
        (14400.0, 3.0, 4800.0),
    ];
    for (width, height, ratio) in cases {
        let label = format!("{width} x {height}");
        let size = kurbo::Size::new(width, height);
        let pages = SizedPages::failing_sizes([kurbo::Size::new(595.0, 842.0), size]);
        let frame = one_outline_filled_by_the_placeholder(&label, pages, ThumbnailArrangement::Organize);
        assert_frame_ratio(&label, frame, ratio);
    }
}

/// A page far longer than it is wide (1:98) still gets a frame with its own shape, not a flatter one: the frame is as
/// thin as the page, so it hugs the picture fitted to the page's true ratio. A large card thumbnail lowers the tile's
/// limit, so there the page is 1:50, which the limit still allows.
#[trial]
fn the_organize_frame_of_a_very_long_page_has_the_pages_own_shape() {
    let large = View { zoom: 1.0, card: Some(512.0), room: vec2(900.0, 2000.0), ..View::default() };
    // The tolerance on the frame's short side: the default view keeps the old one. In the large view the picture is
    // snapped to whole pixels over a taller frame, so its short side is off by up to a pixel.
    for (view, long_side, short_side, slack) in [(View::default(), 60000.0, 612.0, 0.25), (large, 60000.0, 1200.0, 1.0)] {
        for (width, height) in [(short_side, long_side), (long_side, short_side)] {
            let pages = SizedPages::failing_sizes([kurbo::Size::new(595.0, 842.0), kurbo::Size::new(width, height)]);
            let frame = one_outline_filled_by_the_placeholder_at(&format!("{width} x {height}"), pages, ThumbnailArrangement::Organize, view);
            let (long, short) = (frame.width().max(frame.height()), frame.width().min(frame.height()));
            let page = (width.min(height) / width.max(height)) as f32;
            assert!(
                (short - long * page).abs() <= slack,
                "{width} x {height}: the frame {frame:?} is as thin as the page ({page}) to within {slack} px"
            );
            assert!((frame.width() > frame.height()) == (width > height), "{width} x {height}: the frame {frame:?} leans the page's way");
        }
    }
}

/// A very long page keeps its tile at Organize's largest zoom and the theme's largest card thumbnail: the tile's height
/// is its width over the page's ratio, and a tile taller than the contract's size limit is left blank and unnamed, so
/// the ratio limit follows the tile's width.
#[trial]
fn a_very_long_page_keeps_its_tile_at_the_largest_zoom_and_card() {
    for (width, height) in [(1.0, 128.0), (1.0, 1000.0), (14400.0, 3.0)] {
        let pages = SizedPages::failing_sizes([kurbo::Size::new(595.0, 842.0), kurbo::Size::new(width, height)]);
        let frame = one_outline_filled_by_the_placeholder_at(
            &format!("{width} x {height}"),
            pages,
            ThumbnailArrangement::Organize,
            View { zoom: 3.0, card: Some(512.0), room: vec2(4000.0, 6000.0), ..View::default() },
        );
        assert!((frame.width() > frame.height()) == (width > height), "{width} x {height}: the frame {frame:?} leans the page's way");
    }
}

/// The strip's first card when the first page is `first` and the grid is shown as `view` (the second page is a normal
/// one), or `None` when there is none by that name.
fn first_card(first: kurbo::Size, view: View) -> Option<egui::Rect> {
    let pages = SizedPages::failing_sizes([first, kurbo::Size::new(595.0, 842.0)]);
    let mut picked = Selection::default();
    let mut zoom = view.zoom;
    let mut fixture = Fixture::new(move |ui| {
        let _ = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER)
            .arrangement(ThumbnailArrangement::Strip)
            .size(&mut zoom)
            .fill_width(view.fill_width)
            .show(ui);
    });
    let mut root = craft_ui::runtime::env::RootEnv::default();
    if let Some(card) = view.card {
        root.sizes =
            std::sync::Arc::new(craft_theme::AppSizes::parse(format!(r#"{{"all":{{"size.thumb.card":{card}}}}}"#).as_bytes()).expect("sizes"));
    }
    fixture.root(root).room(view.room).settle();
    fixture.by_label("Page 1").map(|node| node.rect)
}

/// The height of the strip's first card when the first page is `first`.
fn first_card_height(first: kurbo::Size) -> f32 {
    let tile = first_card(first, View::default()).expect("first page");
    assert!(tile.min.is_finite() && tile.max.is_finite(), "{first:?}: the card {tile:?} is finite");
    tile.height()
}

/// A very long first page keeps the strip's card at the strip's largest zoom and the theme's largest card thumbnail:
/// the card is drawn at the card thumbnail times the zoom (in a room wide enough for it), so the ratio limit follows
/// that side, not the card thumbnail alone. At a zoom below 1 the card is still found: the measure stays at card x zoom.
#[trial]
fn a_very_long_first_page_keeps_the_strip_card_at_the_largest_zoom_and_card() {
    for (zoom, width, height) in [(1.5, 1.0, 64.0), (1.5, 1.0, 1000.0), (0.5, 1.0, 1000.0)] {
        let view = View { zoom, card: Some(512.0), room: vec2(4000.0, 6000.0), ..View::default() };
        let tile = first_card(kurbo::Size::new(width, height), view);
        assert!(
            tile.is_some_and(|tile| tile.height() > tile.width()),
            "zoom {zoom}, {width} x {height}: the first card is found and tall ({tile:?})"
        );
        if zoom > 1.0 {
            // The card is drawn at the zoomed side (the card's padding makes it a little wider).
            assert!(
                tile.is_some_and(|tile| tile.width() >= 512.0 * zoom as f32 - 1.0),
                "zoom {zoom}, {width} x {height}: the card {tile:?} is as wide as the zoomed side"
            );
        }
        if zoom < 1.0 {
            // The strip's cell is the card times the zoom wide, so a smaller zoom makes a narrower card, and a
            // taller one for its width: the limit follows the zoomed side. Measured at the unzoomed card instead,
            // the limit (and so the card's shape) would be the zoom 1 card's.
            let full = first_card(kurbo::Size::new(width, height), View { zoom: 1.0, ..view });
            let (small, full) = (tile.expect("the zoomed card"), full.expect("the unzoomed card"));
            assert!(small.width() < full.width(), "zoom {zoom}: the card {small:?} is narrower than the unzoomed {full:?}");
            assert!(
                small.height() / small.width() > full.height() / full.width(),
                "zoom {zoom}: the card {small:?} is taller for its width than the unzoomed {full:?}"
            );
        }
    }
}

/// A strip that fills its width draws a card wider than the zoomed side, nearly twice as wide just before a second
/// column fits: a very long first page keeps its card there too.
#[trial]
fn a_very_long_first_page_keeps_its_card_widened_to_fill_the_strip() {
    for room in [900.0, 1500.0, 4000.0] {
        let view = View { zoom: 1.5, card: Some(512.0), room: vec2(room, 6000.0), fill_width: true };
        let card = |view: View| first_card(kurbo::Size::new(1.0, 1000.0), view).unwrap_or_else(|| panic!("a card in a panel {room} wide"));
        let (tile, plain) = (card(view), card(View { fill_width: false, ..view }));
        assert!(tile.width() > plain.width() + 10.0, "{room}: {tile:?} is wider than {plain:?}");
        assert!(tile.height() > tile.width() && tile.height() <= craft_ui::contract::MAX_EXTENT, "{room}: {tile:?}");
    }
}

/// The strip's cards take the first page's shape, so a hostile first page must not make every card millions of points
/// tall: a thin first page makes a taller card than a normal one, but all the thin ones (however thin) make the same
/// bounded card.
#[trial]
fn a_hostile_first_page_keeps_the_strip_cards_bounded() {
    let normal = first_card_height(kurbo::Size::new(595.0, 842.0));
    // 1 x 100 is thinner than the card clamp but within the tile's own clamp, so only the card clamp bounds it.
    let thin =
        [(1e-6, 0.4), (1.0, 1e39), (1.0, 1e5), (1.0, 1e3), (1.0, 100.0)].map(|(width, height)| first_card_height(kurbo::Size::new(width, height)));
    assert!(thin[0] > normal, "a thin page's card {} is taller than a normal one's {normal}", thin[0]);
    for height in thin {
        assert!((height - thin[0]).abs() <= 1.0, "every thin first page gives one bounded card height: {thin:?}");
    }
    let square = first_card_height(kurbo::Size::new(f64::NAN, 1.0));
    assert!(square <= normal, "an unreadable size is square, no taller than a portrait card: {square} vs {normal}");
}

/// An unselected thumbnail is framed at rest: a line is stroked round its picture that shows against the panel and
/// against the paper, so a white page stays outlined on a light panel instead of fading into it. Both the strip and
/// Organize.
#[trial]
fn an_unselected_thumbnail_is_framed_at_rest() {
    for arrangement in [ThumbnailArrangement::Strip, ThumbnailArrangement::Organize] {
        let (frame, paper, panel) = frame_of_second_page(DemoPages::new(2), arrangement);
        assert!(frame.stroke.color != panel, "{arrangement:?}: the line differs from the panel it lies on: {frame:?} / {panel:?}");
        assert!(frame.stroke.color != paper.fill, "{arrangement:?}: the line differs from the paper it frames: {frame:?} / {paper:?}");
    }
}

/// Organize gives every page the same portrait cell, but a page's picture is only as large as it fits: the frame
/// hugs that page on all four sides, for a tall page (A4) and a wide one, with no empty band between line and paper.
#[trial]
fn the_organize_frame_hugs_the_page_it_frames() {
    // The 1:98 pages only check that the frame and picture coincide to a pixel (on a 1.5 pt picture that is loose);
    // `the_organize_frame_of_a_very_long_page_has_the_pages_own_shape` checks their shape.
    for (width, height) in [(595, 842), (842, 595), (612, 60000), (60000, 612)] {
        let (frame, paper, _) = frame_of_second_page(SizedPages::new(width, height), ThumbnailArrangement::Organize);
        let off = [
            frame.rect.left() - paper.rect.left(),
            frame.rect.top() - paper.rect.top(),
            frame.rect.right() - paper.rect.right(),
            frame.rect.bottom() - paper.rect.bottom(),
        ];
        assert!(
            off.iter().all(|gap| gap.abs() <= 1.0),
            "{width}x{height}: the frame {:?} hugs the paper {:?} (off by {off:?})",
            frame.rect,
            paper.rect
        );
    }
}

/// The accent ring of the current page stands off its picture, and the caption under the picture starts below the
/// ring, so the ring does not run into the page's label.
#[trial]
fn the_current_pages_ring_clears_its_caption() {
    let pages = DemoPages::new(2);
    let mut picked = Selection::default();
    let accent = Rc::new(std::cell::Cell::new(egui::Color32::TRANSPARENT));
    let seen = Rc::clone(&accent);
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = craft_ui::runtime::env::Env::of(ui).tokens.tokens().color.accent.indicator.0;
        seen.set(egui::Color32::from_rgba_unmultiplied(r, g, b, a));
        let _ = PageThumbnails::new("Pages", &pages, &mut picked, 0, PAPER).show(ui);
    });
    fixture.room(vec2(300.0, 800.0)).settle();
    let tile = fixture.by_label("Page 1").expect("first page").rect;
    let shapes = fixture.frame_shapes();
    let ring = shapes
        .iter()
        .filter_map(|shape| if let egui::Shape::Rect(rect) = shape { Some(rect) } else { None })
        .find(|rect| rect.stroke.color == accent.get() && rect.stroke.width > 0.0 && tile.contains_rect(rect.rect))
        .expect("the current page's accent ring");
    let caption = fixture.texts().iter().filter(|text| tile.contains_rect(text.rect)).map(|text| text.rect).next().expect("the page's label");
    let outer = ring.rect.bottom()
        + match ring.stroke_kind {
            egui::StrokeKind::Outside => ring.stroke.width,
            egui::StrokeKind::Middle => ring.stroke.width / 2.0,
            egui::StrokeKind::Inside => 0.0,
        };
    assert!(outer <= caption.top(), "the ring ({outer}) clears the label ({caption:?})");
}
