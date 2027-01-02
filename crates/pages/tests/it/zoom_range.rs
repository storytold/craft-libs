//! Zoom steps of a real page view at the interface scales 1, 1.5, 2, 2.5 and 3: the keys and the wheel step as they did up
//! to 6400 %, the view opted into deep zoom goes on to 64000 %, and fits, go-to rectangles and a view that has not
//! opted in stay at 6400 %.

use craft_behavior::kurbo;
use craft_pages::layout::{Fit, LayoutOptions};
use craft_pages::ui::fixtures::{DemoPages, PAPER};
use craft_pages::ui::{GoTo, PageSource};
use craft_pages::ui::{PageView, PageViewState};
use craft_ui::canvas::{NavigationOptions, WheelScheme};
use craft_ui::primitives::textures::{Revision, ThumbRender, ThumbRequest, ThumbSource};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, pos2, vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The interface scales the key tables below were taken at.
const KEY_SCALES: [f32; 4] = [1.0, 1.5, 2.0, 3.0];

/// The interface scales the zoom is checked at.
const SCALES: [f32; 5] = [1.0, 1.5, 2.0, 2.5, 3.0];

/// A page view of three pages, at the interface scale `ppp` and the zoom `from`, with the canvas focused and the wheel's
/// zoom `eased` or not.
fn view_at(ppp: f32, from: f64, deep: bool, eased: bool) -> (Fixture, Rc<RefCell<PageViewState>>) {
    let start = PageViewState { fit: Fit::None, zoom: from, ..PageViewState::default() };
    let state = Rc::new(RefCell::new(start));
    let kept = Rc::clone(&state);
    let pages = DemoPages::new(3);
    let mut navigation = NavigationOptions::default();
    navigation.wheel = WheelScheme::Acrobat;
    navigation.eased_wheel_zoom = eased;
    let mut fixture = Fixture::new(move |ui| {
        let mut now = kept.borrow().clone();
        let view = PageView::new("Pages", &pages, &mut now, PAPER).options(LayoutOptions::ACROBAT).navigation(navigation);
        let view = if deep { view.deep_zoom(true) } else { view };
        view.show(ui, |_, _| ());
        *kept.borrow_mut() = now;
    });
    fixture.pixels_per_point(ppp).room(vec2(900.0, 600.0));
    fixture.settle();
    for _ in 0..4 {
        if fixture.focused_role().is_some_and(|role| role.nudge) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE);
    }
    (fixture, state)
}

/// The zoom after Ctrl+= (`larger`) or Ctrl+- once from `from`.
fn after_key(ppp: f32, from: f64, larger: bool, deep: bool) -> f64 {
    let (mut fixture, state) = view_at(ppp, from, deep, false);
    fixture.key(if larger { Key::Equals } else { Key::Minus }, Modifiers::COMMAND);
    fixture.settle();
    state.borrow().zoom
}

/// The zooms Ctrl+wheel turns by `notches` of a point-unit wheel step each, up (`delta` positive) or down, from `from`.
fn wheel_run(ppp: f32, from: f64, delta: f32, notches: usize, deep: bool, eased: bool) -> Vec<f64> {
    let (mut fixture, state) = view_at(ppp, from, deep, eased);
    let mods = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let mut seen = Vec::new();
    for _ in 0..notches {
        fixture.frame(vec![
            egui::Event::ModifiersChanged(mods),
            egui::Event::PointerMoved(pos2(450.0, 300.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, delta),
                modifiers: mods,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ]);
        fixture.settle();
        seen.push(state.borrow().zoom);
    }
    seen
}

/// The zooms the keys step from, as zooms (1.0 is 100 %); the last is 6400 %.
const FROMS: [f64; 12] = [0.5, 1.0, 8.0, 16.0, 24.0, 32.0, 40.0, 42.0, 48.0, 56.0, 60.0, 64.0];

/// What Ctrl+- gave from each of `FROMS` before the range grew, per scale (taken by running this probe on the commit
/// before the change).
const OUT: [[f64; 12]; 4] = [
    [1.0 / 3.0, 2.0 / 3.0, 7.0, 12.0, 16.0, 16.0, 32.0, 32.0, 32.0, 32.0, 32.0, 32.0],
    [
        2.0 / 4.5,
        2.0 / 3.0,
        16.0 / 3.0,
        32.0 / 3.0,
        64.0 / 3.0,
        64.0 / 3.0,
        64.0 / 3.0,
        64.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
    ],
    [1.0 / 3.0, 0.5, 6.0, 8.0, 16.0, 16.0, 32.0, 32.0, 32.0, 32.0, 32.0, 32.0],
    [1.0 / 3.0, 2.0 / 3.0, 16.0 / 3.0, 32.0 / 3.0, 64.0 / 3.0, 64.0 / 3.0, 64.0 / 3.0, 64.0 / 3.0, 64.0 / 3.0, 64.0 / 3.0, 64.0 / 3.0, 64.0 / 3.0],
];

/// What Ctrl+= gave from each of `FROMS` before the range grew, per scale.
const IN: [[f64; 12]; 4] = [
    [2.0 / 3.0, 2.0, 12.0, 32.0, 32.0, 64.0, 64.0, 64.0, 64.0, 64.0, 64.0, 64.0],
    [2.0 / 3.0, 4.0 / 3.0, 32.0 / 3.0, 64.0 / 3.0, 128.0 / 3.0, 128.0 / 3.0, 128.0 / 3.0, 128.0 / 3.0, 64.0, 64.0, 64.0, 64.0],
    [1.0, 1.5, 16.0, 32.0, 32.0, 64.0, 64.0, 64.0, 64.0, 64.0, 64.0, 64.0],
    [
        2.0 / 3.0,
        4.0 / 3.0,
        32.0 / 3.0,
        64.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
        128.0 / 3.0,
    ],
];

/// What Ctrl+= gives where the old step made no upward progress or fell back (indices into `FROMS`, per scale): from
/// 6400 % the next rung, and at 3 px per point from 4800 % up the view's old limit was 4267 %, so it goes to 6400 %.
const PROGRESS: [&[(usize, f64)]; 4] = [&[(11, 128.0)], &[(11, 128.0 / 1.5)], &[(11, 128.0)], &[(8, 64.0), (9, 64.0), (10, 64.0), (11, 128.0 / 1.5)]];

/// Ctrl+wheel up from 2000 % in 14 notches of 20 points, before the range grew, up to its last value below 6400 %.
const WHEEL_UP: [f64; 11] = [
    22.103419303894043,
    24.42805724618779,
    26.9971796046008,
    29.83649904115139,
    32.97443244334009,
    36.44238533015367,
    40.27506616932318,
    44.510833751631395,
    49.192081098911395,
    54.36565974801997,
    60.08334865716599,
];

/// Ctrl+wheel down from 6400 % in 14 notches of 20 points, before the range grew (at 1, 1.5 and 2 px per point).
const WHEEL_DOWN: [f64; 14] = [
    57.909595489501946,
    52.39876952746475,
    47.41236792942383,
    42.90048512488077,
    38.81796468570689,
    35.12394738554778,
    31.78146226705659,
    28.75705662422057,
    26.02046119652056,
    23.544287224074807,
    21.303752331794076,
    19.27643249910514,
    17.442037632872935,
    15.782208497380342,
];

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

#[trial]
fn the_zoom_keys_step_as_they_did_up_to_6400_percent_at_every_interface_scale() {
    for (s, ppp) in KEY_SCALES.into_iter().enumerate() {
        for (i, from) in FROMS.into_iter().enumerate() {
            let out = after_key(ppp, from, false, true);
            assert!(near(out, OUT[s][i]), "zoom out from {from} at {ppp} px per point: {out}, was {}", OUT[s][i]);
            let inn = after_key(ppp, from, true, true);
            match PROGRESS[s].iter().find(|(at, _)| *at == i) {
                Some((_, wanted)) => assert!(near(inn, *wanted), "zoom in from {from} at {ppp} px per point: {inn}, wanted {wanted}"),
                None => assert!(near(inn, IN[s][i]), "zoom in from {from} at {ppp} px per point: {inn}, was {}", IN[s][i]),
            }
        }
    }
}

/// The zoom keys at 2.5 px per point, where the base maximum is 5120 %, step as the view that has not opted in steps
/// wherever that view's step stays below its maximum.
#[trial]
fn the_zoom_keys_at_2_5_px_per_point_step_as_the_view_that_has_not_opted_in_below_its_maximum() {
    let base_max = 128.0 / 2.5;
    for from in FROMS.into_iter().filter(|from| *from < base_max * 0.99) {
        for larger in [false, true] {
            let (deep, base) = (after_key(2.5, from, larger, true), after_key(2.5, from, larger, false));
            if base < base_max * 0.999 {
                assert!(near(deep, base), "{larger} from {from} at 2.5 px per point: {deep}, the base {base}");
            }
        }
    }
}

/// The zooms Ctrl+wheel up from 2000 % gives, and the notch each view reaches 6400 % on.
fn up_run(ppp: f32, deep: bool, eased: bool) -> Vec<f64> {
    wheel_run(ppp, 20.0, 20.0, 14, deep, eased)
}

#[trial]
fn the_wheel_zooms_as_it_did_up_to_the_last_notch_before_6400_percent_and_ends_a_notch_on_it() {
    for eased in [false, true] {
        for ppp in SCALES {
            let up = up_run(ppp, true, eased);
            let base = up_run(ppp, false, eased);
            let at = up.iter().position(|z| near(*z, 64.0)).unwrap_or_else(|| panic!("the wheel at {ppp} reaches 6400 %: {up:?}"));
            assert!(at >= 8, "the wheel does not start on 6400 % at {ppp}: {up:?}");
            assert!(up[..at].iter().all(|z| *z < 64.0 - 1e-9), "no notch before the one reaching 6400 % is past it at {ppp}, eased {eased}: {up:?}");
            assert!(up[at + 1] > 64.0, "the notch after 6400 % goes past it at {ppp} px per point, eased {eased}: {up:?}");
            // Where the base view has not yet reached its own maximum, the notches are the same.
            for (i, (got, was)) in up.iter().zip(&base).enumerate().take_while(|(i, (_, was))| *i < at && **was < 128.0 / f64::from(ppp) * 0.9) {
                assert!(near(*got, *was), "wheel notch {i} up at {ppp} px per point, eased {eased}: {got}, the base {was}");
            }
            if !eased && KEY_SCALES.contains(&ppp) {
                let kept = if ppp == 3.0 { 7 } else { WHEEL_UP.len() };
                for (i, (got, was)) in up.iter().zip(WHEEL_UP).take(kept).enumerate() {
                    assert!(near(*got, was), "wheel notch {i} up at {ppp} px per point: {got}, was {was}");
                }
                assert_eq!(at, 11, "6400 % is the twelfth notch at {ppp} px per point");
            }
            let down = wheel_run(ppp, 64.0, -20.0, 14, true, eased);
            if !eased && KEY_SCALES.contains(&ppp) {
                for (i, (got, was)) in down.iter().zip(WHEEL_DOWN).enumerate() {
                    assert!(near(*got, was), "wheel notch {i} down at {ppp} px per point: {got}, was {was}");
                }
            }
            if eased && ppp <= 2.0 {
                let base_down = wheel_run(ppp, 64.0, -20.0, 14, false, true);
                for (i, (got, was)) in down.iter().zip(&base_down).enumerate() {
                    assert!(near(*got, *was), "eased wheel notch {i} down at {ppp} px per point: {got}, the base {was}");
                }
            }
        }
    }
}

#[trial]
fn the_keys_climb_in_rungs_from_6400_percent_to_64000_percent_and_stop() {
    for ppp in SCALES {
        let mut seen = vec![64.0];
        let mut zoom = 64.0;
        for _ in 0..12 {
            let next = after_key(ppp, zoom, true, true);
            if near(next, zoom) {
                break;
            }
            assert!(next > zoom && next <= zoom * 2.0 + 1e-9, "a step from {zoom} at {ppp} px per point goes to {next}");
            seen.push(next);
            zoom = next;
        }
        assert!(near(zoom, 640.0), "the keys end at 64000 % at {ppp} px per point: {seen:?}");
        for rung in [128.0, 256.0, 512.0] {
            assert!(seen.iter().any(|z| near(*z, rung)) || [1.5, 2.5, 3.0].contains(&ppp), "the rung {rung} is a stop at {ppp}: {seen:?}");
        }
        assert!(seen.len() >= 4, "{seen:?}");
    }
}

/// A source of `count` pages `side` points square.
struct Squares {
    count: usize,
    side: f64,
    paint: DemoPages,
}

impl Squares {
    fn new(count: usize, side: f64) -> Self {
        Squares { count, side, paint: DemoPages::new(count) }
    }
}

impl ThumbSource<usize> for Squares {
    fn revision(&self, key: &usize, request: &ThumbRequest) -> Revision {
        self.paint.revision(key, request)
    }
    fn render(&self, key: &usize, request: &ThumbRequest) -> ThumbRender {
        self.paint.render(key, request)
    }
}

impl PageSource for Squares {
    fn page_count(&self) -> usize {
        self.count
    }
    fn page_size(&self, _: usize) -> kurbo::Size {
        kurbo::Size::new(self.side, self.side)
    }
}

/// The zoom of a view of `pages` in a 900 by 600 window, after `change` set its state, with deep zoom on or off.
fn shown(pages: Squares, deep: bool, change: impl FnOnce(&mut PageViewState)) -> f64 {
    let mut start = PageViewState::default();
    change(&mut start);
    let state = Rc::new(RefCell::new(start));
    let kept = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = kept.borrow().clone();
        let view = PageView::new("Pages", &pages, &mut now, PAPER).options(LayoutOptions::ACROBAT);
        let view = if deep { view.deep_zoom(true) } else { view };
        view.show(ui, |_, _| ());
        *kept.borrow_mut() = now;
    });
    fixture.room(vec2(900.0, 600.0));
    fixture.idle(3);
    state.borrow().zoom
}

#[trial]
fn fits_and_a_go_to_rectangle_stay_within_6400_percent_on_a_deep_zoom_view() {
    for side in [1.0, 3.0, 5.0] {
        for fit in [Fit::Width, Fit::Page] {
            let zoom = shown(Squares::new(2, side), true, |s| s.fit = fit);
            assert!(zoom <= 64.0 + 1e-9, "{fit:?} of a page {side} points square shows {zoom}");
            assert!(zoom > 1.0, "{fit:?} of a page {side} points square magnifies it: {zoom}");
        }
        let zoom = shown(Squares::new(2, 600.0), true, |s| {
            s.fit = Fit::None;
            s.go_to = Some(GoTo::Rect { page: 0, rect: kurbo::Rect::new(10.0, 10.0, 10.0 + side * 0.4, 10.0 + side * 0.4), margin: 10.0 });
        });
        assert!(zoom <= 64.0 + 1e-9, "a go-to rectangle {} points wide shows {zoom}", side * 0.4);
    }
}

#[trial]
fn a_zoom_written_to_a_view_that_has_not_opted_in_stays_within_6400_percent() {
    for written in [100.0, 640.0, 1.0e9] {
        let zoom = shown(Squares::new(1, 600.0), false, |s| {
            s.fit = Fit::None;
            s.zoom = written;
        });
        assert!(near(zoom, 64.0), "{written} on a view that has not opted in shows {zoom}");
        let deep = shown(Squares::new(1, 600.0), true, |s| {
            s.fit = Fit::None;
            s.zoom = written;
        });
        assert!(near(deep, written.min(640.0)), "{written} on a deep zoom view shows {deep}");
    }
    for written in [0.5, 8.0, 64.0] {
        let zoom = shown(Squares::new(1, 600.0), false, |s| {
            s.fit = Fit::None;
            s.zoom = written;
        });
        assert!(near(zoom, written), "{written} shows {zoom}");
    }
}

#[trial]
fn hidden_white_space_clips_the_bodies_at_the_scale_the_pages_are_placed_at() {
    let bodies = [(0.0, 4.5); 3];
    for (deep, zoom) in [(true, 128.0), (false, 32.0)] {
        let pages = Squares::new(3, 5.0);
        let state = Rc::new(RefCell::new(PageViewState { fit: Fit::None, zoom, hide_white_space: true, ..PageViewState::default() }));
        let kept = Rc::clone(&state);
        let seen = Rc::new(RefCell::new(None));
        let saw = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = kept.borrow().clone();
            let view = PageView::new("Pages", &pages, &mut now, PAPER).options(LayoutOptions::ACROBAT).bodies(&bodies);
            let view = if deep { view.deep_zoom(true) } else { view };
            view.show(ui, |_, body| {
                if let Some(page) = body.pages.first().filter(|p| p.page == 0) {
                    *saw.borrow_mut() = Some((page.rect.height(), f64::from(page.band.1)));
                }
            });
            *kept.borrow_mut() = now;
        });
        fixture.room(vec2(900.0, 600.0));
        fixture.idle(3);
        let Some((height, bottom)) = *seen.borrow() else { panic!("page 0 is on screen at {zoom}") };
        assert!(bottom >= 0.89 * f64::from(height), "zoom {zoom}: the body of page 0 shows to {bottom} of {height}");
    }
}
