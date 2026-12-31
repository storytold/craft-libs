//! `CanvasScrollbars`: the clamp of the view and the bars' drag and page press.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{Axis, CancelReason, CanvasView, PartKey, PointerButton};
use craft_ui::canvas::{
    Canvas, CanvasScrollbars, CanvasTool, CoveredEdges, NavigationOptions, RotateView, RotateViewStyle, Rulers, ScrollBounds, ScrollbarsStyle,
    ShownBars, ToolAction, ToolContext, ToolHost, ToolPath, ToolPointer, ViewTarget, canvas_space, tool_pass,
};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, THUMB};
use craft_ui::primitives::Draw;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::env::{Label, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::input::slop;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Rect, Shape, Vec2, pos2, vec2};

/// The view's rect in the fixture, in points.
const VIEW: Rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(400.0, 300.0));

/// The slack of a rect comparison after f32 maths, in points.
const TOLERANCE: f32 = 0.01;

fn view_at(center: Point, zoom: f64) -> CanvasView {
    CanvasView::new(VIEW, center, zoom)
}

#[trial]
fn a_rotated_view_is_clamped_by_the_document_as_it_is_shown() {
    let doc = DocRect::new(0.0, 0.0, 1000.0, 800.0);
    let mut view = view_at(Point::new(-50.0, 100.0), 1.0).rotation(90.0);
    assert!(CanvasScrollbars::clamp(&mut view, doc));
    let quad = view.quad(doc);
    let shown = quad.iter().skip(1).fold(Rect::from_min_max(quad[0], quad[0]), |rect, &corner| rect.union(Rect::from_min_max(corner, corner)));
    assert!(shown.expand(TOLERANCE).contains_rect(VIEW), "the turned document covers the view: {shown:?}");
}

#[trial]
fn overscroll_off_below_fit_keeps_the_image_centred() {
    let shown = |view: &CanvasView, doc: DocRect| {
        let quad = view.quad(doc);
        quad.iter().skip(1).fold(Rect::from_min_max(quad[0], quad[0]), |rect, &corner| rect.union(Rect::from_min_max(corner, corner)))
    };
    // Narrower and shorter than the view on both axes, zoomed out off centre, level and turned.
    let small = DocRect::new(0.0, 0.0, 200.0, 100.0);
    for rotation in [0.0, 30.0] {
        let mut view = view_at(Point::new(-60.0, 140.0), 1.0).rotation(rotation);
        assert!(CanvasScrollbars::clamp(&mut view, small));
        let image = shown(&view, small);
        assert!((image.center() - VIEW.center()).length() < TOLERANCE, "rotation {rotation}: {image:?} is centred in {VIEW:?}");
    }
    // Wider than the view but shorter: the wide axis keeps its edge, the short one is centred.
    let wide = DocRect::new(0.0, 0.0, 1000.0, 100.0);
    let mut view = view_at(Point::new(-60.0, 140.0), 1.0);
    assert!(CanvasScrollbars::clamp(&mut view, wide));
    let image = shown(&view, wide);
    assert!((image.left() - VIEW.left()).abs() < TOLERANCE, "the wide axis stops at its edge: {image:?}");
    assert!((image.center().y - VIEW.center().y).abs() < TOLERANCE, "the short axis is centred: {image:?}");
}

/// A slide editor's canvas ([`ScrollBounds::FitMargin`]) scrolls a document larger than its view up to the fit inset
/// past an edge with Overscroll off, as production DeckCraft's slide scrolled, so a zoom out about a point near that
/// edge keeps the point under the pointer; the default stops at the edge.
#[trial]
fn fit_margin_bounds_let_a_larger_document_scroll_the_fit_inset_past_its_edge() {
    const INSET: f32 = 40.0;
    let document = Size::new(1600.0, 900.0);
    let room = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    // The room the shown document's right edge leaves inside the view's, for a view given `past` points past that edge.
    let gap = |scroll: ScrollBounds, past: f64| {
        let mut sizes = craft_theme::AppSizes::default();
        sizes.all.insert("space.inset.fit".to_owned(), craft_theme::SizeValue::Number(INSET));
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = Arc::new(sizes);
        let center = Point::new(document.width - f64::from(room.width()) / 2.0 + past, document.height / 2.0);
        let view = Rc::new(Cell::new(CanvasView::new(room, center, 1.0)));
        let shown = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let given = shown.get();
            let target = ViewTarget::new(document).scroll(scroll);
            let output = Canvas::new("Document").document(target).view(given).show_at(ui, room, |_, _| {}).output;
            shown.set(output.view.unwrap_or(given));
        });
        fixture.root(root).room(room.size()).settle();
        let view = view.get();
        view.rect.right() - view.to_screen(Point::new(document.width, document.height / 2.0)).x
    };
    let near = f64::from(INSET) / 2.0;
    let stopped = gap(ScrollBounds::Document, near);
    assert!(stopped.abs() < 0.5, "by default the view stops at the document's edge: {stopped}");
    let kept = gap(ScrollBounds::FitMargin, near);
    assert!((kept - INSET / 2.0).abs() < 0.5, "a view inside the fit inset stays where it was: {kept}");
    let far = gap(ScrollBounds::FitMargin, 3.0 * f64::from(INSET));
    assert!(far > INSET / 2.0 && far < INSET + 0.5, "a view past the fit inset stops at it: {far}");
}

/// A slide show's canvas ([`ScrollBounds::Fitted`]) keeps a zoomed-in slide over the picture the fitted slide filled:
/// its top edge stops at the letterbox's edge, not the window's, and the sides, where fitting left no band, stop at
/// the window's edges.
#[trial]
fn fitted_bounds_keep_a_zoomed_document_over_its_fitted_picture() {
    let document = Size::new(1600.0, 900.0);
    let room = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    // The room the shown document's top and left edges leave inside the view, for a view given well past both.
    let gaps = |scroll: ScrollBounds| {
        let center = Point::new(f64::from(room.width()) / 2.0 - 300.0, f64::from(room.height()) / 2.0 - 300.0);
        let view = Rc::new(Cell::new(CanvasView::new(room, center, 1.0)));
        let shown = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let given = shown.get();
            let target = ViewTarget::new(document).scroll(scroll);
            let output = Canvas::new("Slide show").document(target).view(given).show_at(ui, room, |_, _| {}).output;
            shown.set(output.view.unwrap_or(given));
        });
        fixture.room(room.size()).settle();
        let corner = view.get().to_screen(Point::ZERO);
        (corner.y - room.top(), corner.x - room.left())
    };
    let fit = (f64::from(room.width()) / document.width).min(f64::from(room.height()) / document.height);
    let band = ((f64::from(room.height()) - document.height * fit) / 2.0) as f32;
    let (top, _) = gaps(ScrollBounds::Document);
    assert!(top.abs() < 0.5, "by default the top edge stops at the window's: {top}");
    let (top, left) = gaps(ScrollBounds::Fitted);
    assert!(band > 1.0 && (top - band).abs() < 0.5, "the top edge stops at the letterbox's edge: {top} against {band}");
    assert!(left.abs() < 0.5, "a side with no band stops at the window's edge: {left}");
}

const FITTING_DOCUMENT: Size = Size::new(400.0, 300.0);
const DOCUMENT_WINDOW: Rect = Rect::from_min_max(Pos2::new(12.0, 12.0), Pos2::new(732.0, 512.0));

fn document_scrollbars() -> (Fixture, Rc<Cell<CanvasView>>, Rc<Cell<bool>>) {
    let over = Rc::new(Cell::new(false));
    let observed_over = Rc::clone(&over);
    let view = Rc::new(Cell::new(CanvasView::new(DOCUMENT_WINDOW, Point::new(200.0, 150.0), 1.0)));
    let observed = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = true;
        let mut zero = Point::ZERO;
        let rulers = Rulers::new("Rulers", Bind::bound(&mut zero));
        let mut next = observed.get();
        Canvas::new("Document").document(FITTING_DOCUMENT).view(next).navigation(navigation).with_rulers(Some(rulers)).show_at(
            ui,
            DOCUMENT_WINDOW,
            |_, body| {
                if let Some(space) = canvas_space(&body.env) {
                    next = space.view;
                }
            },
        );
        let doc = DocRect::from_origin_size(Point::ZERO, FITTING_DOCUMENT);
        let bars = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc).overscroll(true).document_chrome().show_at(ui, DOCUMENT_WINDOW);
        observed_over.set(bars.over);
        observed.set(next);
    });
    fixture.room(vec2(760.0, 560.0)).settle();
    (fixture, view, over)
}

/// #15529: the document bars leave room for arrows and a corner, and put a thinner thumb inside each track.
#[trial]
fn document_bars_show_arrows_and_an_inset_thumb_for_a_fitting_image() {
    let (mut fixture, view, _) = document_scrollbars();
    let horizontal = fixture.by_label("Horizontal scroll bar").expect("the horizontal bar").rect;
    let vertical = fixture.by_label("Vertical scroll bar").expect("the vertical bar").rect;
    assert!((horizontal.height() - 16.0).abs() < TOLERANCE, "horizontal track: {horizontal:?}");
    assert!((vertical.width() - 16.0).abs() < TOLERANCE, "vertical track: {vertical:?}");

    let left = fixture.by_label("Scroll left").expect("the left arrow").rect;
    let right = fixture.by_label("Scroll right").expect("the right arrow").rect;
    let up = fixture.by_label("Scroll up").expect("the up arrow").rect;
    let down = fixture.by_label("Scroll down").expect("the down arrow").rect;
    assert!((left.right() - horizontal.left()).abs() < TOLERANCE && (right.left() - horizontal.right()).abs() < TOLERANCE);
    assert!((up.bottom() - vertical.top()).abs() < TOLERANCE && (down.top() - vertical.bottom()).abs() < TOLERANCE);
    assert!((up.top() - DOCUMENT_WINDOW.top()).abs() < TOLERANCE, "the bar starts beside the ruler row");
    assert!(up.top() < view.get().rect.top(), "the visible document starts below the ruler row");

    let corner = Rect::from_min_size(pos2(right.right(), down.bottom()), Vec2::splat(16.0));
    let shapes = fixture.frame_shapes();
    assert!(shapes.iter().any(|shape| matches!(shape, Shape::Rect(paint) if paint.rect == corner && paint.fill.a() > 0)), "the corner is painted");
    assert!(
        shapes.iter().any(|shape| matches!(shape, Shape::Rect(paint)
            if horizontal.contains_rect(paint.rect)
                && (paint.rect.top() - horizontal.top() - 2.0).abs() < TOLERANCE
                && (paint.rect.height() - 12.0).abs() < TOLERANCE
                && paint.rect.width() < horizontal.width()
                && paint.fill.a() > 0)),
        "the fitting document's thumb is shorter than the track and inset on both sides",
    );
}

/// #2980: docked canvas scrollbars (without document chrome) provide comfortable thickness
/// (`size.icon.md` / 16 pt) and a breathing margin along the viewport edge.
#[trial]
fn docked_canvas_scrollbars_provide_comfortable_thickness_and_edge_margin() {
    let large = Size::new(4000.0, 3000.0);
    let view = Rc::new(Cell::new(CanvasView::new(DOCUMENT_WINDOW, Point::new(2000.0, 1500.0), 1.0)));
    let observed = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut next = observed.get();
        let doc = DocRect::from_origin_size(Point::ZERO, large);
        let _ = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc).show_at(ui, DOCUMENT_WINDOW);
        observed.set(next);
    });
    fixture.room(vec2(760.0, 560.0)).settle();

    let horizontal = fixture.by_label("Horizontal scroll bar").expect("the horizontal bar").rect;
    let vertical = fixture.by_label("Vertical scroll bar").expect("the vertical bar").rect;

    // Comfortable desktop thickness (16 pt in standard compact density, matching size.icon.md):
    assert!(vertical.width() >= 14.0, "vertical bar width should be comfortable (>= 14 pt): {vertical:?}");
    assert!(horizontal.height() >= 14.0, "horizontal bar height should be comfortable (>= 14 pt): {horizontal:?}");

    // Breathing room along viewport edge (not merging directly into window border):
    assert!(vertical.right() < DOCUMENT_WINDOW.right(), "vertical bar has margin from right edge: {vertical:?} vs {DOCUMENT_WINDOW:?}");
    assert!(vertical.right() >= DOCUMENT_WINDOW.right() - 4.0, "vertical bar margin is subtle: {vertical:?}");
    assert!(horizontal.bottom() < DOCUMENT_WINDOW.bottom(), "horizontal bar has margin from bottom edge: {horizontal:?} vs {DOCUMENT_WINDOW:?}");
    assert!(horizontal.bottom() >= DOCUMENT_WINDOW.bottom() - 4.0, "horizontal bar margin is subtle: {horizontal:?}");
}

/// #15529: a press is one small step, a held press repeats, and the rest of the track still pages.
#[trial]
fn a_document_scroll_arrow_steps_and_repeats_while_its_track_pages() {
    let (mut fixture, view, _) = document_scrollbars();
    let start = view.get().center;
    let arrow = fixture.by_label("Scroll right").expect("the right arrow").center();
    fixture.frame(vec![pointer::moved(arrow)]).frame(vec![pointer::press(arrow)]);
    let stepped = view.get().center;
    assert!((stepped.x - start.x - 16.0).abs() < f64::from(TOLERANCE), "the arrow moves 16 screen pixels at 100%: {start:?} -> {stepped:?}");
    assert_eq!(stepped.y, start.y);
    fixture.advance(0.05).frame(vec![]);
    assert_eq!(view.get().center, stepped, "the first step precedes the hold delay");
    fixture.advance(0.5).frame(vec![]);
    let repeated = view.get().center;
    assert!(repeated.x > stepped.x && repeated.y == start.y, "the held arrow repeats on its own axis");
    fixture.frame(vec![pointer::release(arrow)]).advance(1.0).frame(vec![]);
    assert_eq!(view.get().center, repeated, "releasing the arrow stops the repeat");

    let track = fixture.by_label("Horizontal scroll bar").expect("the horizontal track").rect;
    fixture.click_at(pos2(track.right() - 8.0, track.center().y));
    fixture.settle();
    assert!(view.get().center.x > repeated.x + 16.0, "the track still pages instead of stepping");
}

#[trial]
fn the_scrollbar_corner_keeps_pointer_presses_off_the_canvas() {
    let (mut fixture, view, over) = document_scrollbars();
    let right = fixture.by_label("Scroll right").expect("the right arrow").rect;
    let down = fixture.by_label("Scroll down").expect("the down arrow").rect;
    let corner = pos2(right.right() + 4.0, down.bottom() + 4.0);
    fixture.frame(vec![pointer::moved(corner)]);
    assert!(over.get(), "the corner belongs to the scrollbars");
    let center = view.get().center;
    fixture.frame(vec![pointer::press(corner)]);
    assert!(over.get(), "a press on the corner must not reach the document");
    assert_eq!(view.get().center, center, "the corner never scrolls");
    fixture.frame(vec![pointer::release(corner)]).frame(vec![pointer::moved(DOCUMENT_WINDOW.center())]);
    assert!(!over.get(), "the document area still receives pointer input");
}

/// The document the bar trials scroll: ten times the view's height, so a page is a third of a thumb's travel or less.
const DOCUMENT: DocRect = DocRect::new(0.0, 0.0, 1000.0, 1000.0);

type BarsRig = (Fixture, Rc<Cell<CanvasView>>, Rc<RefCell<Vec<Option<Axis>>>>);

/// Scroll bars over [`DOCUMENT`] in a canvas of [`VIEW`] at zoom 1, the view at the document's top left, so both thumbs
/// sit at the start of their tracks; `tip` is the bars' tip. The fixture, the bars' view as they set it, and the thumb
/// each pass reported dragging.
fn bars_rig(tip: Option<&'static str>) -> BarsRig {
    let view = Rc::new(Cell::new(view_at(Point::new(200.0, 150.0), 1.0)));
    let dragging = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (Rc::clone(&view), Rc::clone(&dragging));
    let mut fixture = Fixture::new(move |ui| {
        let current = shown.get();
        let mut bar_view = current;
        let mut reported = None;
        let _ = Canvas::new("Document").document(Size::new(DOCUMENT.width(), DOCUMENT.height())).view(current).show_at(ui, VIEW, |ui, body| {
            let text = |_: &CanvasView| Label::from(tip.unwrap_or_default());
            let mut bars = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut bar_view), DOCUMENT);
            if tip.is_some() {
                bars = bars.tip(&text);
            }
            reported = bars.show_at(ui, body.rect).dragging;
        });
        seen.borrow_mut().push(reported);
        shown.set(bar_view);
    });
    fixture.room(VIEW.size());
    fixture.settle();
    (fixture, view, dragging)
}

/// The track of the bar along `axis`, from the access tree.
fn track(fixture: &Fixture, axis: Axis) -> Rect {
    let bars = fixture.by_role(Role::SCROLL_BAR);
    let along = |rect: &Rect| if axis == Axis::Y { rect.height() > rect.width() } else { rect.width() > rect.height() };
    bars.into_iter().map(|bar| bar.rect).find(along).expect("the bars show both tracks")
}

/// Assistive technology sets a bar's number, the start of what shows, and the view scrolls along that bar alone, inside
/// the document. A request on either bar is dropped while its thumb is held.
#[trial]
fn a_set_value_request_on_a_bar_scrolls_the_view_along_it() {
    let (mut fixture, view, _) = bars_rig(None);
    let start = view.get();
    let bars = fixture.by_role(Role::SCROLL_BAR);
    let vertical = *bars.iter().find(|bar| bar.rect.height() > bar.rect.width()).expect("the vertical bar");
    let horizontal = *bars.iter().find(|bar| bar.rect.width() > bar.rect.height()).expect("the horizontal bar");
    let shown = |fixture: &Fixture| fixture.tree().numeric_of(vertical.node).expect("the bar has a range");
    let most = *shown(&fixture).range.end();
    assert!(most > 100.0, "the document is longer than the view: {most}");
    for (asked, expected) in [(100.0, 100.0), (most * 2.0, most), (-5.0, 0.0)] {
        fixture.access(AccessActionKind::SetValue(asked), &vertical).settle();
        let value = shown(&fixture).value.expect("the bar has a position");
        assert!((value - expected).abs() < 0.5, "{asked}: {value}, expected {expected}");
        assert!((view.get().center.x - start.center.x).abs() < 1e-6 && view.get().zoom == start.zoom, "{:?}", view.get());
    }

    let before = view.get();
    let position = shown(&fixture).value.expect("the bar has a position");
    fixture.access(AccessActionKind::SetValue(position), &vertical).settle();
    assert_eq!(view.get(), before);

    let threshold = slop(fixture.ctx());
    fixture.drag_hold_at(grip(vertical.rect, Axis::Y, threshold), Vec2::new(0.0, 3.0 * threshold));
    let held = view.get();
    fixture.access(AccessActionKind::SetValue(most), &vertical).settle();
    assert_eq!(view.get(), held, "a request while the thumb is dragged is dropped");
    let across = *fixture.tree().numeric_of(horizontal.node).expect("the horizontal bar has a range").range.end();
    assert!(across > 100.0, "the document is wider than the view: {across}");
    fixture.access(AccessActionKind::SetValue(across), &horizontal).settle();
    assert_eq!(view.get(), held, "and so is one on the other bar");
}

/// Where a thumb at the start of the track `track` along `axis` is gripped: a little past the track's start.
fn grip(track: Rect, axis: Axis, slop: f32) -> Pos2 {
    if axis == Axis::Y { track.center_top() + Vec2::new(0.0, slop) } else { track.left_center() + Vec2::new(slop, 0.0) }
}

#[trial]
fn a_track_press_pages_with_overlap_and_a_press_beside_the_bar_does_not() {
    let (mut fixture, view, dragging) = bars_rig(None);
    let start = view.get();
    let bar = track(&fixture, Axis::Y);
    let below_thumb = Pos2::new(bar.center().x, bar.top() + bar.height() * 0.75);

    dragging.borrow_mut().clear();
    fixture.click_at(below_thumb);
    let paged = view.get();
    let page = f64::from(VIEW.height() - 16.0) / start.zoom;
    assert!((paged.center.y - start.center.y - page).abs() < 0.5, "a track press pages down with overlap: {start:?} -> {paged:?}");
    assert_eq!(paged.center.x, start.center.x, "and not sideways");
    assert!(dragging.borrow().iter().all(Option::is_none), "a page press is no thumb drag");

    // A press beside the bar, dragged onto its track and let go there, pages nothing.
    let beside = Pos2::new(bar.left() - 20.0, below_thumb.y);
    fixture.drag_at(beside, Vec2::new(20.0 + bar.width() / 2.0, 0.0));
    assert_eq!(view.get().center, paged.center, "a press that began beside the bar pages nothing");
    fixture.click_at(beside);
    assert_eq!(view.get().center, paged.center, "nor does a click beside it");

    // The thumb drag is reported while it runs and not after.
    let (mut fixture, _, dragging) = bars_rig(None);
    let threshold = slop(fixture.ctx());
    let bar = track(&fixture, Axis::Y);
    fixture.drag_hold_at(grip(bar, Axis::Y, threshold), Vec2::new(0.0, 3.0 * threshold));
    assert_eq!(dragging.borrow().last().copied().flatten(), Some(Axis::Y), "a held thumb drag is reported on its axis");
    fixture.release_at(grip(bar, Axis::Y, threshold) + Vec2::new(0.0, 3.0 * threshold));
    assert_eq!(dragging.borrow().last().copied().flatten(), None, "the released thumb drags no more");
}

#[trial]
fn a_dragged_vertical_thumb_shows_the_tip_beside_it_and_nothing_when_it_is_not_dragged() {
    const TIP: &str = "Page 3 of 12";
    let shows_tip = |fixture: &Fixture| fixture.texts().iter().find(|text| text.text == TIP).map(|text| text.rect);

    let (mut fixture, _, _) = bars_rig(Some(TIP));
    assert_eq!(shows_tip(&fixture), None, "no tip while nothing drags");
    let threshold = slop(fixture.ctx());
    let bar = track(&fixture, Axis::Y);
    let from = grip(bar, Axis::Y, threshold);
    let by = Vec2::new(0.0, 3.0 * threshold);
    fixture.drag_hold_at(from, by);
    let tip = shows_tip(&fixture).expect("the dragged vertical thumb shows the tip");
    assert!(tip.right() <= bar.left() + 0.5, "the tip is beside the bar on the reading-start side: {tip:?} by {bar:?}");
    assert!(tip.bottom() > bar.top() && tip.top() < bar.bottom(), "level with the track: {tip:?}");
    fixture.release_at(from + by);
    // The tip leaves as every popup does, through its exit fade; the fixture's clock moves only when told to.
    fixture.advance(1.0).settle();
    assert_eq!(shows_tip(&fixture), None, "the release ends the tip");
    fixture.idle(2);
    assert_eq!(shows_tip(&fixture), None, "nothing is kept after it");

    let bottom = track(&fixture, Axis::X);
    let from = grip(bottom, Axis::X, threshold);
    fixture.drag_hold_at(from, Vec2::new(3.0 * threshold, 0.0));
    assert_eq!(shows_tip(&fixture), None, "a horizontal thumb drag shows no tip");
    fixture.release_at(from + Vec2::new(3.0 * threshold, 0.0));

    // Without a tip the drag paints no more text than the bars at rest.
    let (mut fixture, _, _) = bars_rig(None);
    let at_rest = fixture.texts().len();
    let bar = track(&fixture, Axis::Y);
    fixture.drag_hold_at(grip(bar, Axis::Y, threshold), by);
    assert_eq!(fixture.texts().len(), at_rest, "bars with no tip show none");
    assert_eq!(shows_tip(&fixture), None);
}

/// The step arrows scroll under the pointer but take no keyboard focus: Tab never stops on them, so the canvas keeps
/// its own keys and an Escape reaches what the canvas shows (a tool's edit), as in the reference application.
#[trial]
fn the_document_scroll_arrows_take_no_keyboard_focus() {
    let (mut fixture, view, _) = document_scrollbars();
    let start = view.get().center;
    let arrow = fixture.by_label("Scroll right").expect("the right arrow").center();
    fixture.frame(vec![pointer::moved(arrow)]).frame(vec![pointer::press(arrow)]).frame(vec![pointer::release(arrow)]);
    assert!(view.get().center.x > start.x, "the arrow still steps");
    for step in 0..8 {
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        let on_arrow = fixture
            .focused_stop()
            .and_then(|(_, part)| part)
            .is_some_and(|part| matches!(format!("{:?}", part.key).as_str(), "PartKey(\"vertical\")" | "PartKey(\"horizontal\")"));
        assert!(!on_arrow, "Tab {step} stopped on a scroll bar part: {:?}", fixture.focused_stop());
    }
}

/// Document scroll bars over a document larger than the window, at 100%, with or without the document chrome.
fn large_document_scrollbars(chrome: bool) -> (Fixture, Rc<Cell<CanvasView>>) {
    let large = Size::new(4000.0, 3000.0);
    let view = Rc::new(Cell::new(CanvasView::new(DOCUMENT_WINDOW, Point::new(2000.0, 1500.0), 1.0)));
    let observed = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut next = observed.get();
        Canvas::new("Document").document(large).view(next).show_at(ui, DOCUMENT_WINDOW, |_, body| {
            if let Some(space) = canvas_space(&body.env) {
                next = space.view;
            }
        });
        let doc = DocRect::from_origin_size(Point::ZERO, large);
        let bars = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc);
        let bars = if chrome { bars.document_chrome() } else { bars };
        let _ = bars.show_at(ui, DOCUMENT_WINDOW);
        observed.set(next);
    });
    fixture.room(vec2(760.0, 560.0)).settle();
    (fixture, view)
}

/// The bar parts a #4146 trial presses: the vertical thumb, its track below the thumb, and the down arrow when the
/// document chrome shows one.
const BAR_PARTS: [&str; 3] = ["thumb", "track", "arrow"];

/// Large document scroll bars with `part` pressed and released and the pointer then moved over the canvas, or `None`
/// for an arrow without the document chrome.
fn after_bar_press(chrome: bool, part: &str) -> Option<(Fixture, Rc<Cell<CanvasView>>)> {
    let (mut fixture, view) = large_document_scrollbars(chrome);
    let track = fixture.by_label("Vertical scroll bar").expect("the vertical track").rect;
    let at = match part {
        "thumb" => track.center(),
        "track" => pos2(track.center().x, track.bottom() - 4.0),
        _ => fixture.by_label("Scroll down")?.center(),
    };
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).settle();
    let canvas = view.get().rect.center();
    fixture.frame(vec![pointer::moved(canvas)]).settle();
    Some((fixture, view))
}

/// #4146: after a press on a bar's thumb, track or arrow, the wheel over the canvas still scrolls and zooms the view.
#[trial]
fn after_a_bar_press_the_wheel_over_the_canvas_still_scrolls_and_zooms() {
    for chrome in [false, true] {
        for part in BAR_PARTS {
            let Some((mut fixture, view)) = after_bar_press(chrome, part) else { continue };
            let before = view.get();
            fixture.frame(vec![pointer::wheel(-30.0)]).settle();
            let scrolled = view.get();
            assert!(scrolled.center.y > before.center.y, "chrome {chrome}, {part}: the wheel scrolls the canvas: {before:?} -> {scrolled:?}");

            fixture.frame(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, 1.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::ALT,
                source: egui::MouseWheelSource::Wheel,
            }]);
            fixture.settle();
            let zoomed = view.get();
            assert!(zoomed.zoom > scrolled.zoom, "chrome {chrome}, {part}: Alt + wheel zooms the canvas: {scrolled:?} -> {zoomed:?}");
        }
    }
}

/// #4146: after a press on a bar's thumb, track or arrow, Page Down still pages the canvas.
#[trial]
fn after_a_bar_press_page_down_still_pages_the_canvas() {
    for chrome in [false, true] {
        for part in BAR_PARTS {
            let Some((mut fixture, view)) = after_bar_press(chrome, part) else { continue };
            let before = view.get();
            fixture.key(egui::Key::PageDown, egui::Modifiers::NONE).settle();
            let paged = view.get();
            assert!(paged.center.y > before.center.y, "chrome {chrome}, {part}: Page Down pages the canvas: {before:?} -> {paged:?}");
        }
    }
}

/// photocraft#16006: a drag on a thumb moves the view on every pointer move until the release, not only on the first.
#[trial]
fn a_thumb_drag_follows_every_pointer_move() {
    for chrome in [false, true] {
        let (mut fixture, view) = large_document_scrollbars(chrome);
        let track = fixture.by_label("Horizontal scroll bar").expect("the horizontal track").rect;
        let start = pos2(track.center().x, track.center().y);
        let before = view.get().center;
        fixture.frame(vec![pointer::moved(start)]).frame(vec![pointer::press(start)]);
        let mut seen = vec![view.get().center.x];
        for step in 1..=10 {
            fixture.frame(vec![pointer::moved(start + vec2(20.0 * step as f32, 0.0))]);
            seen.push(view.get().center.x);
        }
        fixture.frame(vec![pointer::release(start + vec2(200.0, 0.0))]).settle();
        let moves = seen.windows(2).filter(|pair| pair[1] > pair[0]).count();
        assert!(moves >= 9, "chrome {chrome}: the view follows each of the ten moves: {seen:?} from {before:?}");
        assert_eq!(view.get().center.y, before.y, "chrome {chrome}: a horizontal drag keeps the vertical position");
    }
}

/// Document scroll bars over a `document` centred in the window at `zoom`, with the canvas and the bars following
/// `overscroll`.
fn centred_scrollbars(document: Size, zoom: f64, overscroll: bool) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(DOCUMENT_WINDOW, Point::new(document.width / 2.0, document.height / 2.0), zoom)));
    let observed = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut next = observed.get();
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = overscroll;
        Canvas::new("Document").document(document).view(next).navigation(navigation).show_at(ui, DOCUMENT_WINDOW, |_, body| {
            if let Some(space) = canvas_space(&body.env) {
                next = space.view;
            }
        });
        let doc = DocRect::from_origin_size(Point::ZERO, document);
        let _ =
            CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc).overscroll(overscroll).document_chrome().show_at(ui, DOCUMENT_WINDOW);
        observed.set(next);
    });
    fixture.room(vec2(760.0, 560.0)).settle();
    (fixture, view)
}

/// Presses the middle of the track `label` (where a centred view's thumb is), drags by `by` and lets go.
fn drag_thumb(fixture: &mut Fixture, label: &str, by: Vec2) {
    let track = fixture.by_label(label).expect("the track").rect;
    let start = track.center();
    fixture.frame(vec![pointer::moved(start)]).frame(vec![pointer::press(start)]);
    for step in 1..=20 {
        fixture.frame(vec![pointer::moved(start + by * (step as f32 / 20.0))]);
    }
    fixture.frame(vec![pointer::release(start + by)]).settle();
}

/// The first and last document coordinate the view shows along `axis`.
fn shown_range(view: &CanvasView, axis: Axis) -> (f64, f64) {
    let (center, size) = match axis {
        Axis::X => (view.center.x, f64::from(view.rect.width())),
        _ => (view.center.y, f64::from(view.rect.height())),
    };
    let half = size / view.zoom / 2.0;
    (center - half, center + half)
}

/// With Overscroll on, a thumb at either end of its track leaves 100 screen points of the document in view at the
/// opposite edge, as the reference application does, at any zoom, for documents larger and smaller than the window.
/// With Overscroll off the ends stay the document's own edges.
#[trial]
fn a_thumb_at_either_end_leaves_100_points_of_the_document_in_view_with_overscroll() {
    for (document, zoom) in
        [(Size::new(4000.0, 3000.0), 1.0), (Size::new(4000.0, 3000.0), 2.0), (Size::new(4000.0, 3000.0), 0.5), (Size::new(300.0, 200.0), 1.0)]
    {
        for (label, axis, toward_start, toward_end) in [
            ("Horizontal scroll bar", Axis::X, vec2(-3000.0, 0.0), vec2(3000.0, 0.0)),
            ("Vertical scroll bar", Axis::Y, vec2(0.0, -3000.0), vec2(0.0, 3000.0)),
        ] {
            let len = if axis == Axis::X { document.width } else { document.height };
            let kept = 100.0 / zoom;
            let (mut fixture, view) = centred_scrollbars(document, zoom, true);
            drag_thumb(&mut fixture, label, toward_start);
            let (_, last) = shown_range(&view.get(), axis);
            assert!((last - kept).abs() < 1.0, "{document:?} at {zoom}, {axis:?} start: the first {kept} units stay in view, shows up to {last}");
            let (mut fixture, view) = centred_scrollbars(document, zoom, true);
            drag_thumb(&mut fixture, label, toward_end);
            let (first, _) = shown_range(&view.get(), axis);
            assert!(
                (first - (len - kept)).abs() < 1.0,
                "{document:?} at {zoom}, {axis:?} end: the last {kept} units stay in view, shows from {first}"
            );
        }
    }
    let large = Size::new(4000.0, 3000.0);
    let (mut fixture, view) = centred_scrollbars(large, 1.0, false);
    drag_thumb(&mut fixture, "Horizontal scroll bar", vec2(-3000.0, 0.0));
    assert!(shown_range(&view.get(), Axis::X).0.abs() < 1.0, "Overscroll off stops at the document's left edge: {:?}", view.get());
    let (mut fixture, view) = centred_scrollbars(large, 1.0, false);
    drag_thumb(&mut fixture, "Horizontal scroll bar", vec2(3000.0, 0.0));
    assert!((shown_range(&view.get(), Axis::X).1 - large.width).abs() < 1.0, "and at its right edge: {:?}", view.get());
}

/// A thumb dragged past the end of its track and back in the same drag moves again once the pointer is back over it,
/// and lands where a drag straight to that point puts it: the thumb stays under the pointer, as in the reference
/// application.
#[trial]
fn a_thumb_dragged_past_the_end_and_back_follows_the_pointer_in_the_same_drag() {
    let large = Size::new(4000.0, 3000.0);
    let (mut fixture, straight) = centred_scrollbars(large, 1.0, true);
    drag_thumb(&mut fixture, "Horizontal scroll bar", vec2(60.0, 0.0));
    let straight = straight.get().center.x;

    let (mut fixture, view) = centred_scrollbars(large, 1.0, true);
    let track = fixture.by_label("Horizontal scroll bar").expect("the track").rect;
    let start = track.center();
    fixture.frame(vec![pointer::moved(start)]).frame(vec![pointer::press(start)]);
    let mut seen = Vec::new();
    for step in 1..=30 {
        fixture.frame(vec![pointer::moved(start + vec2(40.0 * step as f32, 0.0))]);
        seen.push(view.get().center.x);
    }
    let at_end = view.get().center.x;
    let mut back = Vec::new();
    for step in (0..30).rev() {
        fixture.frame(vec![pointer::moved(start + vec2(40.0 * step as f32 + 60.0, 0.0))]);
        back.push(view.get().center.x);
    }
    fixture.frame(vec![pointer::release(start + vec2(60.0, 0.0))]).settle();
    assert!(back.iter().any(|&x| x < at_end - 1.0), "the drag moves back: past the end {seen:?}, back {back:?}");
    assert!((view.get().center.x - straight).abs() < 1.0, "back where a straight drag puts it: {} vs {straight}", view.get().center.x);
}

/// A thumb's pressed extent lasts only as long as its press: after the release the bars follow the view again. Here
/// the view zooms out after a thumb drag, and page presses on the track reach the new end (100 screen points of the
/// document left in view), as they do when no drag came first. The kept extent used to hold the range at the drag's
/// zoom (photocraft#16328).
#[trial]
fn after_a_thumb_drag_the_bars_follow_a_new_zoom() {
    let large = Size::new(4000.0, 3000.0);
    let zoomed_out = |view: CanvasView| CanvasView::new(view.rect, Point::new(large.width / 2.0, large.height / 2.0), 0.25);
    let page_to_the_end = |fixture: &mut Fixture| {
        let track = fixture.by_label("Horizontal scroll bar").expect("the track").rect;
        for _ in 0..40 {
            fixture.click_at(pos2(track.right() - 3.0, track.center().y));
            fixture.settle();
        }
    };
    let (mut fixture, view) = centred_scrollbars(large, 1.0, true);
    view.set(zoomed_out(view.get()));
    fixture.settle();
    page_to_the_end(&mut fixture);
    let fresh = shown_range(&view.get(), Axis::X).0;
    assert!((fresh - (large.width - 400.0)).abs() < 1.0, "paging reaches the end: the last 400 units stay in view, shows from {fresh}");

    let (mut fixture, view) = centred_scrollbars(large, 1.0, true);
    drag_thumb(&mut fixture, "Horizontal scroll bar", vec2(40.0, 0.0));
    view.set(zoomed_out(view.get()));
    fixture.settle();
    page_to_the_end(&mut fixture);
    let first = shown_range(&view.get(), Axis::X).0;
    assert!((first - fresh).abs() < 1.0, "after a thumb drag paging reaches the same end: shows from {first}, without the drag {fresh}");
}

#[trial]
fn a_fitted_document_shows_no_bar_and_a_zoomed_one_shows_its_overflowing_axes() {
    let doc = DocRect::new(0.0, 0.0, 800.0, 300.0);
    let view = Rc::new(Cell::new(view_at(doc.center(), 0.4)));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown, owner) = (Rc::clone(&view), Rc::clone(&id));
    let mut fixture = Fixture::new(move |ui| {
        let mut next = shown.get();
        let output =
            CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc).bars(ShownBars::Overflowing).document_chrome().show_at(ui, VIEW);
        owner.set(output.response.id);
        shown.set(next);
    });
    fixture.room(VIEW.size()).settle();
    let horizontal = PartKey::new("horizontal");
    let vertical = PartKey::new("vertical");
    let corner = PartKey::new("corner");
    assert!(fixture.by_role(Role::SCROLL_BAR).is_empty(), "a centred fitting document has no scroll bars");
    assert!(fixture.part_rect(id.get(), corner).is_none(), "no bars means no corner");

    let mut next = view.get();
    next.zoom = 0.75;
    view.set(next);
    // Pointer-only parts are read from the previous pass's shape record.
    fixture.idle(2);
    assert!(fixture.part_rect(id.get(), horizontal).is_some(), "zooming past the width shows the horizontal bar");
    assert!(fixture.part_rect(id.get(), vertical).is_none(), "the fitting height has no bar");
    assert!(fixture.part_rect(id.get(), corner).is_none(), "one bar has no corner");

    let mut next = view.get();
    next.zoom = 1.5;
    next.aspect = 0.25;
    view.set(next);
    fixture.idle(2);
    assert!(fixture.part_rect(id.get(), horizontal).is_none(), "the narrow pixel aspect fits horizontally");
    assert!(fixture.part_rect(id.get(), vertical).is_some(), "the height alone overflows");
    assert!(fixture.part_rect(id.get(), corner).is_none(), "the vertical bar alone has no corner");

    let mut next = view.get();
    next.aspect = 1.0;
    next.zoom = 2.0;
    view.set(next);
    fixture.idle(2);
    assert!(fixture.part_rect(id.get(), horizontal).is_some() && fixture.part_rect(id.get(), vertical).is_some(), "both overflowing axes show");
    assert!(fixture.part_rect(id.get(), corner).is_some(), "two document bars share a corner");
    let thumb = fixture.part_rect(id.get(), horizontal.at(THUMB)).expect("the horizontal thumb");
    fixture.frame(vec![pointer::moved(thumb.center())]).frame(vec![pointer::press(thumb.center())]);
    let mut fitted = view.get();
    fitted.zoom = 0.4;
    fitted.center = doc.center();
    view.set(fitted);
    fixture.idle(2);
    assert!(fixture.part_rect(id.get(), horizontal).is_some(), "the held thumb keeps its bar when the host fits the document");
    assert!(fixture.part_rect(id.get(), vertical).is_none(), "an unheld axis follows the fit");
    assert!(fixture.part_rect(id.get(), corner).is_none(), "a held bar alone has no corner");
    fixture.frame(vec![pointer::release(thumb.center())]).idle(2);
    assert!(fixture.by_role(Role::SCROLL_BAR).is_empty(), "releasing the thumb lets the fitted bar disappear");
}

/// Records tool presses, drags and releases, including secondary presses that a bar must absorb.
struct BarTool(Rc<Cell<usize>>);

impl CanvasTool for BarTool {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.0.set(self.0.get() + 1);
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.0.set(self.0.get() + 1);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.0.set(self.0.get() + 1);
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn takes(&self, _: PointerButton, _: craft_keymap::Mods) -> bool {
        true
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Select Area command")
    }
}

#[trial]
fn a_press_on_a_bar_never_reaches_the_tool_and_only_the_primary_button_drags_a_thumb() {
    let doc = DocRect::new(0.0, 0.0, 1000.0, 1000.0);
    let view = Rc::new(Cell::new(view_at(doc.center(), 1.0)));
    let calls = Rc::new(Cell::new(0));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let dragging = Rc::new(Cell::new(None));
    let (shown, recorded, owner, active) = (Rc::clone(&view), Rc::clone(&calls), Rc::clone(&id), Rc::clone(&dragging));
    let mut tool = BarTool(recorded);
    let mut fixture = Fixture::new(move |ui| {
        let current = shown.get();
        let mut next = current;
        let output = Canvas::new("Document").document(Size::new(doc.width(), doc.height())).view(current).show_at(ui, VIEW, |ui, body| {
            let bars = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc).show_at(ui, body.rect);
            owner.set(bars.response.id);
            active.set(bars.dragging);
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut tool);
            }
        });
        shown.set(if next != current { next } else { output.output.view.unwrap_or(current) });
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the scrollbar press trial runs each frame twice");
        }
    });
    fixture.room(VIEW.size()).settle();
    // A background press proves the real host runs the recorder before bar presses are checked.
    fixture.click_at(VIEW.center());
    assert!(calls.get() > 0, "the background reaches the tool");
    calls.set(0);
    let horizontal = PartKey::new("horizontal");
    let thumb_rect = |fixture: &Fixture| fixture.part_rect(id.get(), horizontal.at(THUMB)).expect("the thumb's input region");
    let thumb = thumb_rect(&fixture);
    let unchanged = view.get();
    fixture.click_at(thumb.center());
    assert_eq!(view.get().center, unchanged.center, "a click with no drag moves nothing");

    // Start inside the thumb and release just outside it: a small drag must never become a track page.
    let threshold = slop(fixture.ctx());
    let from = pos2(thumb.right() - threshold * 0.5, thumb.center().y);
    let by = vec2(3.0 * threshold, 0.0);
    fixture.drag_at(from, by);
    let nudged = view.get();
    assert!(nudged.center.x > unchanged.center.x, "the primary drag nudges the view");
    assert!(nudged.center.x - unchanged.center.x < f64::from(VIEW.width()) / unchanged.zoom, "a nudge cannot page a screen");
    assert_eq!(nudged.center.y, unchanged.center.y, "a horizontal drag stays on its axis");
    assert_eq!(calls.get(), 0, "the thumb's click, drag and release never reach the tool");

    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let before = view.get();
        let at = thumb_rect(&fixture).center();
        let to = at + vec2(4.0 * threshold, 0.0);
        let event = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
        fixture.frame(vec![pointer::moved(at)]).frame(vec![event(at, true)]).frame(vec![pointer::moved(to)]);
        assert_eq!(dragging.get(), None, "a non-primary press owns no thumb drag");
        fixture.frame(vec![event(to, false)]);
        assert_eq!(view.get().center, before.center, "{button:?} after a primary drag leaves the view in place");
        assert_eq!(calls.get(), 0, "{button:?} belongs to the bar");
    }
    let track = fixture.part_rect(id.get(), horizontal).expect("the horizontal track");
    let thumb = thumb_rect(&fixture);
    let at = pos2((thumb.right() + track.right()) / 2.0, track.center().y);
    let before = view.get();
    fixture.click_at(at);
    assert!(view.get().center.x > before.center.x, "a primary track press still pages");
    assert_eq!(calls.get(), 0, "a track press never reaches the tool");
}

/// The Rotate View compass of a turned view, placed in `CanvasScrollbars::clear_of` the window, sits clear of the
/// vertical bar, and that rect stops above the horizontal bar, with or without the document chrome.
#[trial]
fn the_rotate_view_compass_placed_clear_of_the_bars_is_not_covered_by_them() {
    for chrome in [false, true] {
        let large = Size::new(4000.0, 3000.0);
        let clear = Rc::new(Cell::new(Rect::NOTHING));
        let seen = Rc::clone(&clear);
        let mut view = CanvasView::new(DOCUMENT_WINDOW, Point::new(2000.0, 1500.0), 1.0).rotation(30.0);
        let mut fixture = Fixture::new(move |ui| {
            let mut turn = view.rotation;
            Canvas::new("Document").document(large).view(view).show_at(ui, DOCUMENT_WINDOW, |ui, _| {
                let room = CanvasScrollbars::clear_of(ui, DOCUMENT_WINDOW, chrome, ShownBars::Both);
                seen.set(room);
                let _ = RotateView::new("Rotation", Bind::bound(&mut turn), false).show_at(ui, RotateView::compass_rect(ui, room));
            });
            let doc = DocRect::from_origin_size(Point::ZERO, large);
            let bars = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut view), doc);
            let bars = if chrome { bars.document_chrome() } else { bars };
            let _ = bars.show_at(ui, DOCUMENT_WINDOW);
        });
        fixture.room(vec2(760.0, 560.0)).settle();
        let compass = fixture.by_label("Rotation compass").expect("the compass").rect;
        let vertical = fixture.by_label("Vertical scroll bar").expect("the vertical bar").rect;
        let horizontal = fixture.by_label("Horizontal scroll bar").expect("the horizontal bar").rect;
        assert!(compass.right() <= vertical.left() + TOLERANCE, "chrome {chrome}: the compass {compass:?} reaches under the bar {vertical:?}");
        let room = clear.get();
        assert!(room.right() <= vertical.left() + TOLERANCE, "chrome {chrome}: {room:?} reaches the vertical bar {vertical:?}");
        assert!(room.bottom() <= horizontal.top() + TOLERANCE, "chrome {chrome}: {room:?} reaches the horizontal bar {horizontal:?}");
    }
}

/// Bars thicker than the shared ones and farther from the canvas's edge.
static THICK_BARS: Adjust<ScrollbarsStyle> = Adjust::new("test.thick-bars", |style, _| {
    style.look.thickness += 6.0;
    style.margin += 4.0;
});
/// A compass twice as large as the shared one.
static LARGE_COMPASS: Adjust<RotateViewStyle> = Adjust::new("test.large-compass", |style, _| style.side *= 2.0);

/// The rects a canvas works out before it shows its controls, the room beside the scroll bars and the compass's own,
/// follow an adjustment of the scope they are asked in.
#[trial]
fn the_room_beside_the_bars_and_the_compass_follow_an_adjusted_style() {
    let rects = |ui: &egui::Ui| {
        let room = |chrome| CanvasScrollbars::clear_of(ui, DOCUMENT_WINDOW, chrome, ShownBars::Both);
        [room(false), room(true), RotateView::compass_rect(ui, DOCUMENT_WINDOW)]
    };
    let seen = Rc::new(Cell::new([[Rect::NOTHING; 3]; 2]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let plain = rects(ui);
        let mut adjusted = plain;
        with_env(ui, |scope| _ = scope.adjust(&THICK_BARS).adjust(&LARGE_COMPASS), |ui| adjusted = rects(ui));
        out.set([plain, adjusted]);
    });
    fixture.settle();
    let [plain, adjusted] = seen.get();
    for (at, chrome) in [false, true].into_iter().enumerate() {
        let taken = plain[at].size() - adjusted[at].size();
        assert!((taken - Vec2::splat(10.0)).length() < TOLERANCE, "chrome {chrome}: the thicker bars take {taken:?} more");
    }
    let (small, large) = (plain[2], adjusted[2]);
    assert!((large.size() - small.size() * 2.0).length() < TOLERANCE, "{large:?} against {small:?}");
    assert!((large.right_top() - small.right_top()).length() < TOLERANCE, "the larger compass stays in its corner: {large:?}");
}

/// A document window's scroll bars cover the view's bottom and right edges ([`ViewTarget::covered`]): the first fit and
/// the Overscroll-off clamp centre the document in the part of the view they leave, and the view keeps its whole rect,
/// so the canvas still draws under them.
#[trial]
fn covered_edges_keep_a_fitted_and_a_clamped_document_centred_in_what_they_leave() {
    let room = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let bars = CoveredEdges::new(0.0, 0.0, 16.0, 16.0);
    let uncovered = bars.uncovered(room);
    // The view the canvas leaves for `document`, from `start`, and the rect the document shows in.
    let settle = |document: Size, start: CanvasView| {
        let view = Rc::new(Cell::new(start));
        let shown = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let given = shown.get();
            let target = ViewTarget::new(document).covered(bars);
            let output = Canvas::new("Document").document(target).view(given).show_at(ui, room, |_, _| {}).output;
            shown.set(output.view.unwrap_or(given));
        });
        fixture.room(room.size()).settle();
        let view = view.get();
        let quad = view.quad(DocRect::from_origin_size(Point::ZERO, document));
        let image = quad.iter().skip(1).fold(Rect::from_min_max(quad[0], quad[0]), |rect, &corner| rect.union(Rect::from_min_max(corner, corner)));
        (view, image)
    };
    // The first pass fits a large document on screen.
    let (fitted, image) = settle(Size::new(3000.0, 3000.0), CanvasView::new(Rect::ZERO, Point::ZERO, 1.0));
    assert!((fitted.rect.size() - room.size()).length() < TOLERANCE, "the view keeps its whole rect: {:?}", fitted.rect);
    assert!(uncovered.contains_rect(image), "the fitted document clears the bars: {image:?} in {uncovered:?}");
    assert!((image.center() - uncovered.center()).length() < 0.5, "and is centred in what they leave: {image:?} in {uncovered:?}");
    // With Overscroll off, a document smaller than the view is centred in what the bars leave, not under them.
    let (_, image) = settle(Size::new(200.0, 100.0), CanvasView::new(room, Point::new(-60.0, 140.0), 1.0));
    assert!((image.center() - uncovered.center()).length() < 0.5, "the clamp centres it in what they leave: {image:?} in {uncovered:?}");
}

#[trial]
fn covered_edges_leave_a_view_the_clamp_accepts_where_it_is() {
    let room = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let document = Size::new(2000.0, 2000.0);
    let start = CanvasView::new(room, Point::new(1000.0, 1000.0), 1.0);
    let view = Rc::new(Cell::new(start));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let given = shown.get();
        let target = ViewTarget::new(document).covered(CoveredEdges::new(0.0, 0.0, 16.0, 16.0));
        let output = Canvas::new("Document").document(target).view(given).show_at(ui, room, |_, _| {}).output;
        shown.set(output.view.unwrap_or(given));
    });
    fixture.room(room.size());
    for _ in 0..5 {
        fixture.frame(Vec::new());
    }
    let center = view.get().center;
    assert!((center - start.center).hypot() < 1e-6, "a scrolled view inside the document does not drift: {center:?}");
}

/// Bars that cover the view's bottom and right edges measure the part they leave ([`CanvasScrollbars::covered`]): a
/// thumb dragged to the end of its track shows the document's far edge clear of the bars, not under them.
#[trial]
fn a_thumb_at_its_end_shows_the_document_edge_clear_of_covering_bars() {
    let document = Size::new(4000.0, 3000.0);
    let bars = CoveredEdges::new(0.0, 0.0, 16.0, 16.0);
    let uncovered = bars.uncovered(DOCUMENT_WINDOW);
    for (label, by) in [("Horizontal scroll bar", vec2(3000.0, 0.0)), ("Vertical scroll bar", vec2(0.0, 3000.0))] {
        let view = Rc::new(Cell::new(CanvasView::new(DOCUMENT_WINDOW, Point::new(document.width / 2.0, document.height / 2.0), 1.0)));
        let observed = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let mut next = observed.get();
            let target = ViewTarget::new(document).covered(bars);
            Canvas::new("Document").document(target).view(next).show_at(ui, DOCUMENT_WINDOW, |_, body| {
                if let Some(space) = canvas_space(&body.env) {
                    next = space.view;
                }
            });
            let doc = DocRect::from_origin_size(Point::ZERO, document);
            let _ = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc).covered(bars).document_chrome().show_at(ui, DOCUMENT_WINDOW);
            observed.set(next);
        });
        fixture.room(vec2(760.0, 560.0)).settle();
        drag_thumb(&mut fixture, label, by);
        let corner = view.get().to_screen(Point::new(document.width, document.height));
        let (edge, clear) = if by.x > 0.0 { (corner.x, uncovered.right()) } else { (corner.y, uncovered.bottom()) };
        assert!((edge - clear).abs() < 1.0, "{label}: the document's far edge at {edge} meets the bars' edge {clear}");
    }
}

/// With Overscroll on, the wheel's limit is measured in the part of the view covering bars leave, as the bars measure
/// it: scrolled up as far as it goes, the document's top edge stops the bars' thickness higher than with no bars, so
/// the strip of document left in view is as tall as without them.
#[trial]
fn the_wheel_overscroll_limit_keeps_clear_of_covering_bars() {
    let document = Size::new(4000.0, 3000.0);
    let top_edge_at_the_limit = |covered: CoveredEdges| {
        let view = Rc::new(Cell::new(CanvasView::new(DOCUMENT_WINDOW, Point::new(document.width / 2.0, document.height / 2.0), 1.0)));
        let shown = Rc::clone(&view);
        let mut navigation = NavigationOptions::default();
        navigation.overscroll = true;
        navigation.animated_zoom = false;
        let mut fixture = Fixture::new(move |ui| {
            let given = shown.get();
            let target = ViewTarget::new(document).covered(covered);
            let output = Canvas::new("Document").document(target).view(given).navigation(navigation).show_at(ui, DOCUMENT_WINDOW, |_, _| {}).output;
            shown.set(output.view.unwrap_or(given));
        });
        fixture.room(vec2(760.0, 560.0)).settle();
        fixture.frame(vec![pointer::moved(DOCUMENT_WINDOW.center())]);
        for _ in 0..40 {
            fixture.frame(vec![pointer::wheel(400.0)]);
        }
        fixture.idle(3);
        view.get().to_screen(Point::ZERO).y
    };
    let bare = top_edge_at_the_limit(CoveredEdges::default());
    let covered = top_edge_at_the_limit(CoveredEdges::new(0.0, 0.0, 16.0, 16.0));
    assert!(bare > DOCUMENT_WINDOW.center().y, "the wheel scrolled the document down past the middle: {bare}");
    assert!((bare - covered - 16.0).abs() < 1.0, "the limit moves up by the bars' 16 points: {bare} without, {covered} with them");
}
