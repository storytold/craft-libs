//! The free bin: the flow of unplaced cards.

use craft_behavior::{DisplayOrder, EditEvent, GesturePhase, ItemSource, Selection};
use craft_browse::ui::freebin::{FreeBin, FreeBinMove, FreePlacement, FreeformCard};
use craft_ui::contract::{Bind, CollectionEvent, Props as _, ShowCollection as _, request_rename};
use craft_ui::list::ThumbAspect;
use craft_ui::runtime::env::{Direction, Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::focus::take_submit;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, Frames, input, pointer, trial};
use craft_ui::tile_grid::{CaptionPlace, Tile, TileStyle};
use egui::{Id, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = offset(700.0, 400.0);

/// A position or displacement in the bin's coordinates, named so a trial's geometry reads as inputs.
const fn offset(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}
/// A picture side that keeps cards small enough to leave room between them in `VIEW`.
const ZOOM: f32 = 0.5;

/// Cards keyed by position.
struct Count(usize);

impl DisplayOrder<usize> for Count {
    fn len(&self) -> usize {
        self.0
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0).then_some(*key)
    }
}

impl ItemSource<usize> for Count {}

/// What the host keeps and where the bin showed each card.
#[derive(Default)]
struct Scene {
    cards: RefCell<Vec<FreeformCard<usize>>>,
    moving: RefCell<Option<FreeBinMove<usize>>>,
    rects: RefCell<Vec<(usize, Rect)>>,
    selection: RefCell<Selection<usize>>,
    phases: RefCell<Vec<GesturePhase>>,
    moves: RefCell<Vec<(usize, Vec2)>>,
    placement: FreePlacement,
    card_size: Option<f32>,
    grid: Option<f32>,
    rtl: bool,
}

impl Scene {
    fn with_cards(cards: Vec<FreeformCard<usize>>) -> Self {
        Scene { cards: RefCell::new(cards), ..Scene::default() }
    }

    fn rect(&self, key: usize) -> Rect {
        self.rects.borrow().iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect).expect("the card was shown")
    }
}

fn card(key: usize) -> Tile<'static> {
    Tile::new(format!("Clip {}", key + 1)).thumb(ThumbAspect::new(1, 1), |_, _| {})
}

fn show_bin(ui: &mut Ui, count: usize, scene: &Scene, region: Rect) {
    if scene.rtl {
        return with_env(ui, |o| o.direction = Some(Direction::Rtl), |ui| show_bin_in(ui, count, scene, region));
    }
    show_bin_in(ui, count, scene, region);
}

fn show_bin_in(ui: &mut Ui, count: usize, scene: &Scene, region: Rect) {
    in_region(ui, region, |ui| {
        let cards = scene.cards.borrow().clone();
        let mut selection = scene.selection.borrow_mut();
        let mut bin = FreeBin::new("Clips", &cards)
            .id_salt("bin")
            .zoom(ZOOM)
            .placement(scene.placement)
            .selection(Bind::bound(&mut *selection))
            .drop_into(|key| *key == 1);
        if let Some(side) = scene.card_size {
            bin = bin.card_size(side);
        }
        if let Some(step) = scene.grid {
            bin = bin.grid(step);
        }
        if let Some(live) = scene.moving.borrow().clone() {
            bin = bin.moving(live);
        }
        let out = bin.show_items(ui, &Count(count), &mut |key, cx| {
            let mut rects = scene.rects.borrow_mut();
            rects.retain(|(held, _)| held != key);
            rects.push((*key, cx.rect));
            card(*key)
        });
        *scene.moving.borrow_mut() = out.moving;
        for event in &out.response.events {
            if let CollectionEvent::Move(edit) = event
                && let Some(phase) = edit.phase()
            {
                scene.phases.borrow_mut().push(phase);
            }
        }
        scene.moves.borrow_mut().extend(out.moved.iter().copied());
        for (key, pos) in &out.moved {
            let mut cards = scene.cards.borrow_mut();
            match cards.iter_mut().find(|held| held.key == *key) {
                Some(held) => held.pos = *pos,
                None => cards.push(FreeformCard::new(*key, *pos)),
            }
        }
    });
}

/// Stored and reported positions use the same units as the chosen placement.
#[trial]
fn canvas_placement_scales_positions_with_zoom() {
    let start = offset(180.0, 120.0);
    let by = offset(80.0, 40.0);
    for (placement, scale) in [(FreePlacement::View, 1.0), (FreePlacement::Canvas, ZOOM)] {
        let scene = Scene { placement, ..Scene::with_cards(vec![FreeformCard::new(0, start)]) };
        let mut frames = Frames::new();
        let discard = Cell::new(false);
        let mut show = |ui: &mut Ui| {
            show_bin(ui, 1, &scene, bin_region());
            if discard.get() && ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the release frame runs twice");
            }
        };
        frames.idle(4, &mut show);
        let rect = scene.rect(0);
        assert!((rect.min - ORIGIN - start * scale).length() < 1.0, "{placement:?}: {rect:?}");
        let from = rect.center();
        frames.frame(vec![pointer::moved(from)], &mut show);
        frames.frame(vec![pointer::press(from)], &mut show);
        for step in 1..=4 {
            frames.frame(vec![pointer::moved(from + by * (step as f32 / 4.0))], &mut show);
        }
        discard.set(true);
        let passes = frames.frame(vec![pointer::release(from + by)], &mut show);
        discard.set(false);
        frames.idle(1, &mut show);
        assert_eq!(passes, 2, "the release frame reruns");
        assert_eq!(scene.moves.borrow().len(), 1, "the release applies in its own pass only");
        let moved = scene.cards.borrow()[0].pos - start;
        assert!((moved * scale - by).length() < 1.0, "{placement:?}: {moved:?}");
    }
}

/// A sweep from empty space selects cards; the same movement from a card moves it.
#[trial]
fn a_marquee_selects_cards_and_moves_none() {
    let scene = Scene::with_cards(vec![FreeformCard::new(0, offset(80.0, 80.0)), FreeformCard::new(1, offset(260.0, 80.0))]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_bin(ui, 2, &scene, bin_region());
    frames.idle(4, &mut show);
    let from = scene.rect(0).min - offset(10.0, 10.0);
    let to = scene.rect(1).center();
    pointer::drag(&mut frames, from, to - from, &mut show);
    assert!(scene.selection.borrow().items.contains(&0) && scene.selection.borrow().items.contains(&1));
    assert!(scene.moves.borrow().is_empty(), "a marquee commits no moves");
    let from = scene.rect(0).center();
    pointer::drag(&mut frames, from, offset(70.0, 50.0), &mut show);
    assert!(!scene.moves.borrow().is_empty(), "a card drag commits a move");
}

/// Cancelling a live move restores its position and leaves the next drag usable.
#[trial]
fn escape_mid_move_puts_the_cards_back_and_the_next_move_works() {
    let start = offset(100.0, 100.0);
    let scene = Scene::with_cards(vec![FreeformCard::new(0, start)]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_bin(ui, 1, &scene, bin_region());
    frames.idle(4, &mut show);
    let from = scene.rect(0).center();
    let by = offset(90.0, 60.0);
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![pointer::moved(from + by * (step as f32 / 4.0))], &mut show);
    }
    assert!(scene.moving.borrow().is_some(), "the move is live");
    frames.frame(vec![input::key_press(Key::Escape, Modifiers::NONE)], &mut show);
    frames.frame(vec![pointer::release(from + by)], &mut show);
    frames.idle(2, &mut show);
    assert!(scene.phases.borrow().contains(&GesturePhase::Cancel));
    assert!(scene.moving.borrow().is_none());
    assert_eq!(scene.cards.borrow()[0].pos, start);
    assert!(scene.moves.borrow().is_empty());
    pointer::drag(&mut frames, scene.rect(0).center(), by, &mut show);
    assert_ne!(scene.cards.borrow()[0].pos, start);
}

fn bin_region() -> Rect {
    Rect::from_min_size(ORIGIN, VIEW)
}

/// A card without a position never lands on a placed card: it takes the next cell of the flow that is free.
#[trial]
fn an_unplaced_card_skips_the_cells_of_placed_cards() {
    let flowing = Scene::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_bin(ui, 3, &flowing, bin_region());
    frames.idle(4, &mut show);
    let first_cell = flowing.rect(0);
    let placed = Scene::with_cards(vec![FreeformCard::new(0, first_cell.min - ORIGIN)]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_bin(ui, 3, &placed, bin_region());
    frames.idle(4, &mut show);
    assert_eq!(placed.rect(0), first_cell, "the placed card keeps its place");
    assert!(!placed.rect(1).intersects(placed.rect(0)), "the next card does not cover the placed one");
    assert_eq!(placed.rect(1), flowing.rect(1), "it takes the second cell of the flow");
    assert_eq!(placed.rect(2), flowing.rect(2), "the third card follows it");
}

/// The bin's card size sets every card's picture side, the same for every card, and the flow spaces the cards by it.
#[trial]
fn the_card_size_sizes_every_card_of_the_bin() {
    let shown = |card_size: f32| {
        let scene = Scene { card_size: Some(card_size), ..Scene::default() };
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| show_bin(ui, 3, &scene, bin_region());
        frames.idle(4, &mut show);
        [scene.rect(0), scene.rect(1), scene.rect(2)]
    };
    let small = shown(80.0);
    let large = shown(160.0);
    for cards in [small, large] {
        assert!(cards.iter().all(|card| (card.size() - cards[0].size()).length() < 0.5), "one size for the bin: {cards:?}");
    }
    // The picture grows by the size step at the bin's zoom; what the tile adds around it stays.
    let grown = large[0].width() - small[0].width();
    assert!((grown - 80.0 * ZOOM).abs() < 1.0, "{grown}");
    assert!(large[1].min.x - large[0].min.x > small[1].min.x - small[0].min.x, "the flow makes room for the larger cards");
}

/// The grid lines run through the cards' places: a card on a grid point has a line along its start edge and its top,
/// scrolled down with the cards and, under right-to-left, counted from the right edge as the cards' places are.
#[trial]
fn grid_lines_follow_the_cards_through_scrolling_and_right_to_left() {
    const STEP: f32 = 45.0;
    for rtl in [false, true] {
        // The second card lies below the view, so the bin scrolls.
        let cards = vec![FreeformCard::new(0, offset(2.0 * STEP, 8.0 * STEP)), FreeformCard::new(1, offset(4.0 * STEP, 20.0 * STEP))];
        let scene = Scene { grid: Some(STEP), rtl, ..Scene::with_cards(cards) };
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| show_bin(ui, 2, &scene, bin_region());
        frames.idle(4, &mut show);
        let before = scene.rect(0);
        frames.frame(vec![pointer::moved(bin_region().center()), pointer::wheel(-130.0)], &mut show);
        frames.idle(4, &mut show);
        let shapes = frames.frame_shapes(&mut show);
        let card = scene.rect(0);
        assert!(card.top() < before.top() - 1.0, "rtl={rtl}: the bin scrolled: {before:?} then {card:?}");
        let (mut upright, mut level) = (Vec::new(), Vec::new());
        for shape in &shapes {
            if let egui::Shape::LineSegment { points: [a, b], .. } = shape {
                if (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() > STEP {
                    upright.push(a.x);
                } else if (a.y - b.y).abs() < 0.01 && (a.x - b.x).abs() > STEP {
                    level.push(a.y);
                }
            }
        }
        let start = if rtl { card.right() } else { card.left() };
        assert!(upright.iter().any(|x| (x - start).abs() <= 1.0), "rtl={rtl}: a line along the card's start edge {start}: {upright:?}");
        assert!(level.iter().any(|y| (y - card.top()).abs() <= 1.0), "rtl={rtl}: a line along the card's top {}: {level:?}", card.top());
    }
}

/// Every Enter in the field that renames a card is the rename's, also with Shift, which leaves the field open. The default
/// button of a dialog around the bin takes none of them.
#[trial]
fn no_enter_in_a_cards_rename_reaches_the_default_button() {
    let id = Id::unique("bin");
    let (names, defaults) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(0_u32)));
    let (held, pressed) = (Rc::clone(&names), Rc::clone(&defaults));
    let mut fixture = Fixture::new(move |ui| {
        in_region(ui, bin_region(), |ui| {
            let out = FreeBin::new("Clips", &[]).id(id).show_items(ui, &Count(2), &mut |key, _| card(*key));
            for event in out.response.events {
                if let CollectionEvent::Rename(EditEvent::Commit { after, .. }) = event {
                    held.borrow_mut().push(after.name);
                }
            }
        });
        pressed.set(pressed.get() + u32::from(take_submit(ui.ctx())));
    });
    fixture.settle();
    request_rename(fixture.ctx(), id, &0_usize);
    fixture.settle();
    for (name, modifiers, committed) in [("First", Modifiers::SHIFT, 1), ("Second", Modifiers::NONE, 2)] {
        fixture.key(Key::A, Modifiers::COMMAND).type_text(name).key(Key::Enter, modifiers).settle();
        assert_eq!(*names.borrow(), ["First", "Second"][..committed], "after Enter on {name}");
        assert_eq!(defaults.get(), 0, "the Enter on {name} presses no default button");
    }
}

static BIG_DETAIL: Adjust<TileStyle> = Adjust::new("test.big-detail", |style, _| style.detail.scale = 4.0);

/// The bin keeps room for a detail an app enlarged where it stands beside the name: the next card lies further down.
#[trial]
fn a_card_grows_with_an_enlarged_detail_beside_the_name() {
    let pitch = |change: fn(&mut Overrides)| {
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, offset(230.0, 900.0)), |ui| {
                with_env(ui, change, |ui| {
                    let bin = FreeBin::new("Clips", &[]).caption(CaptionPlace::BelowInline);
                    drop(bin.show_items(ui, &Count(2), &mut |key, _| Tile::new(format!("Name {key}")).detail("Detail")));
                });
            });
        });
        fixture.settle();
        let top = |name: &str| fixture.texts().iter().find(|text| text.text == name).expect("the name is painted").rect.center().y;
        top("Name 1") - top("Name 0")
    };
    let (plain, grown) = (pitch(|_| {}), pitch(|scope| _ = scope.adjust(&BIG_DETAIL)));
    assert!(grown > plain + 10.0, "{grown} with a detail four times as large, {plain} without");
}
