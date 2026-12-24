//! `CanvasSpace::surround_color_at`: the colour the pasteboard shows at a point is the one painted there, on a dot of
//! the pattern, in a page's shadow and on its border line, and the plain fill elsewhere.

use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{CanvasView, PixelSize};
use craft_theme::{Mode, ThemeId};
use craft_ui::canvas::{AppPaint, ArtboardEdge, Canvas, CanvasSpace, PageBorder, PageFrame, Pasteboard, PasteboardColor, RasterDisplay};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::runtime::env::RootEnv;
use craft_ui::style::{DataColor, StyleCx, SurroundLook};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const PAGE: Rect = Rect::new(0.0, 0.0, 120.0, 90.0);

/// A canvas around one page, or around two artboards.
struct Shown {
    fixture: Fixture,
    space: Rc<Cell<Option<CanvasSpace>>>,
}

#[derive(Clone, Copy)]
struct Setup {
    dots: bool,
    border: PageBorder,
    color: PasteboardColor,
    rotation: f64,
    outlined: bool,
    artboards: bool,
    /// The surround lies under the pictures, artboards or not.
    outside: bool,
    /// The page has a fill of its own.
    filled: bool,
}

const PLAIN: Setup = Setup {
    dots: false,
    border: PageBorder::None,
    color: PasteboardColor::Default,
    rotation: 0.0,
    outlined: false,
    artboards: false,
    outside: false,
    filled: false,
};

/// A theme with a pattern, whose divider rule differs from its surround.
fn root(dots: bool) -> RootEnv {
    let mut root = RootEnv::default();
    root.set_theme(ThemeId::parse("craft.studio").expect("a built-in"));
    root.mode = Mode::Dark.into();
    root.canvas_pattern = dots;
    root
}

fn show(setup: Setup) -> Shown {
    let space = Rc::new(Cell::new(None));
    let seen = Rc::clone(&space);
    let pages = if setup.artboards {
        vec![PageFrame::new(Rect::new(0.0, 0.0, 50.0, 90.0)).active(true), PageFrame::new(Rect::new(70.0, 0.0, 120.0, 90.0)).active(false)]
    } else {
        let page = PageFrame::new(PAGE);
        vec![if setup.filled { page.fill(DataColor::new(Color32::WHITE)) } else { page }]
    };
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(60.0, 45.0), 1.0).rotation(setup.rotation);
        let shown = Canvas::new("Document").view(view).pasteboard(setup.color).show(ui, |ui, body| {
            let pasteboard = Pasteboard::new("Pasteboard", &pages).border(setup.border).artboard_edge(ArtboardEdge::Plain);
            if setup.outside { pasteboard.shows_outside() } else { pasteboard }.show_at(ui, body.rect);
            if setup.outlined {
                let nothing = AppPaint::new(|_, _| {});
                RasterDisplay::painted("Picture", PixelSize::new(120, 90), nothing).outlined().picture().show_at(ui, body.rect);
            }
        });
        seen.set(shown.space);
    });
    fixture.root(root(setup.dots));
    fixture.room(vec2(400.0, 300.0)).settle();
    Shown { fixture, space }
}

impl Shown {
    /// The colour at a document point.
    fn at(&self, x: f64, y: f64) -> Option<Color32> {
        self.at_screen(self.space().view.to_screen(Point::new(x, y)))
    }

    fn at_screen(&self, pos: Pos2) -> Option<Color32> {
        self.space().surround_color_at(self.fixture.ctx(), pos)
    }

    fn space(&self) -> CanvasSpace {
        self.space.get().expect("the canvas published its space")
    }

    fn look(&self) -> SurroundLook {
        StyleCx::with_root(self.fixture.ctx(), |style| SurroundLook::of(style.tokens))
    }

    /// The colours of a block of points left of the page, as large as a few dots of the pattern are apart.
    fn block(&self) -> Vec<Color32> {
        let corner = self.space().view.to_screen(Point::new(-70.0, 0.0));
        (0..50 * 50).map(|i| self.at_screen(corner + vec2((i % 50) as f32, (i / 50) as f32)).expect("the pasteboard shows there")).collect()
    }
}

fn light(color: Color32) -> u32 {
    color.to_array()[..3].iter().map(|&v| u32::from(v)).sum()
}

#[trial]
fn a_point_in_the_pages_shadow_is_darker_than_the_plain_surround() {
    for rotation in [0.0, 30.0] {
        let shown = show(Setup { border: PageBorder::DropShadow, rotation, ..PLAIN });
        let view = shown.space().view;
        // Just under the page's lowest corner side on screen, where the shadow falls in every turn.
        let below = view.to_screen(Point::new(60.0, 45.0)) + vec2(0.0, 300.0);
        let edge = (0..300).map(|up| below - vec2(0.0, up as f32)).find(|&pos| PAGE.contains(view.to_doc(pos))).expect("the page lies above");
        let (shadow, plain) = (shown.at_screen(edge + vec2(0.0, 1.5)).unwrap(), shown.at_screen(edge + vec2(0.0, 80.0)).unwrap());
        assert_eq!(plain, shown.look().fill, "{rotation}: the plain area is the fill");
        assert!(light(shadow) < light(plain), "{rotation}: {shadow:?} in the shadow, {plain:?} beside it");
    }
}

#[trial]
fn a_dot_of_the_pattern_shows_its_own_colour_and_only_with_the_pattern_on() {
    let shown = show(Setup { dots: true, ..PLAIN });
    let look = shown.look();
    let pattern = look.pattern.expect("the theme has a pattern");
    let block = shown.block();
    assert!(block.contains(&look.fill), "the fill shows between the dots");
    // A dot covers about a pixel in a tile of hundreds, and reaches toward the pattern's colour from the fill.
    let dots: Vec<_> = block.iter().filter(|&&color| color != look.fill).collect();
    assert!(!dots.is_empty() && dots.len() * 20 < block.len(), "{} of {} points are on a dot", dots.len(), block.len());
    let toward = light(pattern) > light(look.fill);
    assert!(dots.iter().all(|&&color| (light(color) > light(look.fill)) == toward), "{dots:?} from {:?} to {pattern:?}", look.fill);

    let custom = Color32::from_rgb(82, 100, 116);
    for (setup, fill) in [(PLAIN, look.fill), (Setup { dots: true, color: PasteboardColor::Custom(DataColor::new(custom)), ..PLAIN }, custom)] {
        assert!(show(setup).block().iter().all(|&color| color == fill), "with no pattern drawn every point is {fill:?}");
    }
}

#[trial]
fn the_outline_of_the_picture_shows_on_the_pixel_beside_the_page() {
    let beside = |outlined| show(Setup { outlined, ..PLAIN }).at(-0.5, 45.0).unwrap();
    let away = show(Setup { outlined: true, ..PLAIN }).at(-10.0, 45.0).unwrap();
    assert_ne!(beside(true), away, "the line is drawn just outside the page");
    assert_eq!(beside(false), away, "without it the surround shows there");
}

#[trial]
fn an_outline_turned_off_is_gone_from_a_sample_in_the_same_pass() {
    let outlined = Rc::new(Cell::new(true));
    // The colour beside the page and away from it, sampled after the canvas's body in every pass.
    let samples = Rc::new(RefCell::new(Vec::new()));
    let (on, seen) = (Rc::clone(&outlined), Rc::clone(&samples));
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(60.0, 45.0), 1.0);
        let shown = Canvas::new("Document").view(view).show(ui, |ui, body| {
            Pasteboard::new("Pasteboard", &[PageFrame::new(PAGE)]).border(PageBorder::None).show_at(ui, body.rect);
            let picture = |name| RasterDisplay::painted(name, PixelSize::new(120, 90), AppPaint::new(|_, _| {})).picture();
            let page = picture("Picture");
            if on.get() { page.outlined() } else { page }.show_at(ui, body.rect);
            // A second picture, never outlined, leaves the first one's outline alone.
            picture("Overlay").show_at(ui, body.rect);
        });
        let space = shown.space.expect("the canvas published its space");
        let at = |x| space.surround_color_at(ui.ctx(), space.view.to_screen(Point::new(x, 45.0)));
        seen.borrow_mut().push((at(-0.5), at(-10.0)));
    });
    fixture.root(root(false));
    fixture.room(vec2(400.0, 300.0)).settle();
    let (beside, away) = *samples.borrow().last().expect("a pass ran");
    assert_ne!(beside, away, "the outline shows beside the page");

    outlined.set(false);
    samples.borrow_mut().clear();
    fixture.frame(Vec::new());
    let samples = samples.borrow();
    assert!(!samples.is_empty() && samples.iter().all(|&(beside, now)| beside == away && now == away), "{samples:?}, the surround is {away:?}");
}

#[trial]
fn a_pasteboard_no_longer_shown_gives_no_surround_colour() {
    let pasteboard = Rc::new(Cell::new(true));
    let space = Rc::new(Cell::new(None));
    let (on, seen) = (Rc::clone(&pasteboard), Rc::clone(&space));
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(60.0, 45.0), 1.0);
        let shown = Canvas::new("Document").view(view).pasteboard(PasteboardColor::Default).show(ui, |ui, body| {
            if on.get() {
                Pasteboard::new("Pasteboard", &[PageFrame::new(PAGE)]).border(PageBorder::None).show_at(ui, body.rect);
            }
        });
        seen.set(shown.space);
    });
    fixture.root(root(false));
    fixture.room(vec2(400.0, 300.0)).settle();
    let sample = |fixture: &Fixture| {
        let space = space.get().expect("the canvas published its space");
        space.surround_color_at(fixture.ctx(), space.view.to_screen(Point::new(-10.0, 45.0)))
    };
    assert!(sample(&fixture).is_some(), "the pasteboard shows the surround while it is shown");

    pasteboard.set(false);
    for _ in 0..3 {
        fixture.frame(Vec::new());
    }
    assert_eq!(sample(&fixture), None, "the canvas stays, but the pasteboard no longer paints");
}

#[trial]
fn a_page_has_no_surround_colour_and_the_gap_between_artboards_does() {
    let page = show(Setup { border: PageBorder::DropShadow, ..PLAIN });
    assert_eq!(page.at(60.0, 45.0), None, "the picture shows on the page");
    assert_eq!(show(Setup { filled: true, ..PLAIN }).at(60.0, 45.0), None, "also on a page with a fill of its own");
    let boards = show(Setup { artboards: true, ..PLAIN });
    assert_eq!(boards.at(60.0, 45.0), Some(boards.look().fill), "the surround shows between the boards");
    assert_eq!(boards.at(25.0, 45.0), None, "and not on a board");
}

#[trial]
fn between_artboards_the_surround_hides_a_picture_outline_and_the_board_edges_show() {
    // The picture reaches from the first board to the second: its top edge crosses the gap between them.
    let boards = show(Setup { artboards: true, outlined: true, ..PLAIN });
    assert_eq!(boards.at(60.0, -0.5), Some(boards.look().fill), "the surround lies over the picture's outline");
    let beside = |outside| show(Setup { artboards: true, outside, ..PLAIN }).at(50.5, 45.0);
    assert_eq!(beside(false), Some(Color32::BLACK), "the active board's edge lies over the surround");
    assert_eq!(beside(true), beside(false), "also where the surround lies under the pictures");
}
