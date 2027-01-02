//! The preview's zoom row and the picture point a click reports.

use craft_behavior::CanvasTransform;
use craft_ui::contract::Show as _;
use craft_ui::patterns::form_dialogs::{PreviewPane, PreviewView, PreviewZoom};
use craft_ui::runtime::env::{ZoomPrecision, with_env};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::load::SizedTexture;
use egui::{Key, Modifiers, Pos2, Rect, TextureId, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Zooms closer than this are the same zoom.
const SAME: f32 = 1e-4;

fn type_zoom(fixture: &mut Fixture, text: &str) {
    let field = fixture.by_label("Zoom").expect("the row has a zoom field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

// An empty preview shows its placeholder inside the well and no progress line: it is no render under way.
#[trial]
fn an_empty_preview_shows_its_placeholder_and_no_progress() {
    let mut fixture = Fixture::new(|ui| {
        let view = PreviewView::fitting();
        let _ = PreviewPane::state("Preview", craft_ui::patterns::form_dialogs::PreviewState::Empty("No file selected".into()), &view).show(ui);
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    let pane = fixture.by_label("Preview").expect("the pane");
    let placeholder = fixture.by_label("No file selected").expect("the placeholder is shown");
    assert!(pane.rect.contains_rect(placeholder.rect), "the placeholder sits in the well");
    assert!(fixture.by_label("Rendering preview").is_none(), "an empty preview has no progress line");
}

// A typed zoom sets the view's zoom, inside the view's zoom range.
#[trial]
fn a_typed_zoom_sets_the_preview_zoom_inside_its_range() {
    let view = Rc::new(RefCell::new(PreviewView::new(CanvasTransform::new(1.0, Vec2::ZERO))));
    let shown = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let current = shown.borrow().clone();
        if let Some(next) = PreviewZoom::new(&current).show(ui).view {
            *shown.borrow_mut() = next;
        }
    });
    fixture.settle();

    type_zoom(&mut fixture, "200");
    assert!((view.borrow().transform.scale - 2.0).abs() < SAME, "{:?}", view.borrow().transform);
    assert!(!view.borrow().fit);

    type_zoom(&mut fixture, "5000");
    let end = *view.borrow().range.end();
    assert!((view.borrow().transform.scale - end).abs() < SAME, "a zoom past the range stops at its end: {:?}", view.borrow().transform);

    type_zoom(&mut fixture, "-50");
    assert!((view.borrow().transform.scale - 0.5).abs() < SAME, "the preview filters the minus sign");
}

/// A typed zoom that Escape cancels, or whose text is deleted, puts back the zoom from before the typing and whether the
/// view followed the well. A fit that the app sets during the typing stays, and the zoom is held to a range that the app
/// narrows during it.
#[trial]
fn a_canceled_zoom_puts_the_fit_back() {
    /// A zoom and whether the view follows the well.
    type Zoom = (f32, bool);
    /// The zoom at the start, what the app does during the typing, whether the text is deleted, and the zoom at the end.
    type Case = (Zoom, fn(&mut PreviewView), bool, Zoom);
    let cases: [Case; 5] = [
        ((0.3, true), |_| {}, false, (0.3, true)),
        ((0.3, true), |_| {}, true, (0.3, true)),
        ((0.3, false), |_| {}, false, (0.3, false)),
        ((0.3, false), |view| view.fit = true, false, (2.0, true)),
        ((4.0, false), |view| view.range = 0.5..=3.0, false, (3.0, false)),
    ];
    for (start, app, emptied, expected) in cases {
        let case = format!("start: {start:?}, emptied: {emptied}, expected: {expected:?}");
        let (scale, fit) = start;
        let mut start = PreviewView::fitting();
        start.transform.scale = scale;
        start.fit = fit;
        let view = Rc::new(RefCell::new(start));
        let shown = view.clone();
        let mut fixture = Fixture::new(move |ui| {
            let current = shown.borrow().clone();
            if let Some(next) = PreviewZoom::new(&current).show(ui).view {
                *shown.borrow_mut() = next;
            }
        });
        fixture.settle();
        let zoom = || (view.borrow().transform.scale, view.borrow().fit);
        let field = fixture.by_label("Zoom").expect("the row has a zoom field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("200").settle();
        assert_eq!(zoom(), (2.0, false), "{case}: the typed zoom applies");
        app(&mut view.borrow_mut());
        fixture.settle();
        if emptied {
            fixture.key(Key::A, Modifiers::COMMAND);
            fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
        } else {
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        }
        assert_eq!(zoom(), expected, "{case}");
    }
}

/// The picture the click trials show.
const PICTURE: Vec2 = vec2(64.0, 48.0);

/// What a pane at `scale`, centring on a click or not, reports for a click at `from_centre` points from the well's
/// centre: the picture point and whether the view moved.
fn click(scale: f32, centres: bool, from_centre: Vec2) -> (Option<Pos2>, bool) {
    let seen = Rc::new(Cell::new((None, false)));
    let out = seen.clone();
    let view = PreviewView::new(CanvasTransform::new(scale, Vec2::ZERO));
    let mut fixture = Fixture::new(move |ui| {
        let shown = PreviewPane::new("Preview", SizedTexture::new(TextureId::default(), PICTURE), &view).click_centres(centres).show(ui);
        if shown.clicked.is_some() || shown.view.is_some() {
            out.set((shown.clicked, shown.view.is_some()));
        }
    });
    fixture.settle();
    let well = fixture.by_label("Preview").expect("the pane").rect;
    fixture.click_at(well.center() + from_centre).settle();
    seen.get()
}

// A click reports the picture point under it, centring the view or not; a click beside the picture reports none.
#[trial]
fn a_click_reports_the_picture_point_under_it() {
    let near = |a: Option<Pos2>, b: Pos2| a.is_some_and(|a| (a - b).length() < 0.5);
    // At half size the picture sits in the middle of the well: a point 8 to the right is 16 picture pixels.
    let (point, _) = click(0.5, true, vec2(8.0, -4.0));
    assert!(near(point, pos2(PICTURE.x / 2.0 + 16.0, PICTURE.y / 2.0 - 8.0)), "{point:?}");
    // The half-size picture's edge is 16 points right of the centre.
    let (beside, _) = click(0.5, true, vec2(PICTURE.x / 4.0 + 4.0, 0.0));
    assert_eq!(beside, None, "a click in the well beside the picture");

    // Zoomed in, the picture overflows the well: a click centres the view unless the pane is told not to.
    let (centred, moved) = click(8.0, true, vec2(16.0, 8.0));
    assert!(near(centred, pos2(PICTURE.x / 2.0 + 2.0, PICTURE.y / 2.0 + 1.0)) && moved, "{centred:?} {moved}");
    let (kept, moved) = click(8.0, false, vec2(16.0, 8.0));
    assert!(near(kept, pos2(PICTURE.x / 2.0 + 2.0, PICTURE.y / 2.0 + 1.0)) && !moved, "{kept:?} {moved}");
}

/// Pixel-aligned painting covers either settled pan edge and keeps a fitting axis on the device-pixel grid in a
/// fractional-sized room.
#[trial]
fn pixel_aligned_pictures_cover_pan_edges_and_align_the_fitting_axis() {
    let view = Rc::new(RefCell::new(PreviewView::new(CanvasTransform::new(1.0, Vec2::ZERO))));
    let shown_view = Rc::clone(&view);
    let painted = Rc::new(RefCell::new(None::<(Rect, Rect, Rect, f32, f32)>));
    let overlay_paint = Rc::new(RefCell::new(None::<(Rect, Rect, f32, f32)>));
    let observed_paint = Rc::clone(&overlay_paint);
    let observed = Rc::clone(&painted);
    let mut fixture = Fixture::new(move |ui| {
        let view = shown_view.borrow().clone();
        let observed_paint = Rc::clone(&observed_paint);
        let pane = PreviewPane::new("Preview", SizedTexture::new(TextureId::default(), vec2(800.0, 120.0)), &view)
            .pixel_aligned_origin(true)
            .overlay(move |painter, _, picture| {
                *observed_paint.borrow_mut() =
                    Some((painter.painter.clip_rect(), picture, painter.pixels_per_point(), painter.style_cx().tokens.stroke.thin));
            });
        let output = pane.show(ui);
        if let Some((parent_clip, picture, pixels_per_point, thin)) = overlay_paint.borrow_mut().take() {
            *observed.borrow_mut() = Some((output.response.rect, parent_clip, picture, pixels_per_point, thin));
        }
    });
    fixture.room(vec2(400.3, 300.3)).pixels_per_point(2.0).settle();

    let observation = || painted.borrow().expect("the preview overlay sees the painted picture");
    let on_device_pixel = |origin: f32, pixels_per_point: f32| (origin * pixels_per_point - (origin * pixels_per_point).round()).abs() < 0.01;
    let (rect, parent_clip, fitted, pixels_per_point, thin) = observation();
    let clip = rect.shrink(thin).intersect(parent_clip);
    assert!(fitted.height() < clip.height(), "the vertical axis fits: {fitted:?} in {clip:?}");
    assert_eq!(fitted.size(), vec2(800.0, 120.0), "pixel alignment does not change the picture scale");
    assert!(on_device_pixel(fitted.min.y, pixels_per_point), "the fitting axis aligns: {fitted:?}");

    view.borrow_mut().transform.offset.x = 10_000.0;
    fixture.settle();
    let (rect, parent_clip, leading, pixels_per_point, thin) = observation();
    let clip = rect.shrink(thin).intersect(parent_clip);
    assert!(leading.width() > clip.width(), "the horizontal axis overflows: {leading:?} in {clip:?}");
    assert_eq!(leading.size(), fitted.size(), "panning preserves the picture scale");
    assert!(leading.min.x <= clip.min.x, "the leading edge stays covered: {leading:?} in {clip:?}");
    assert!(on_device_pixel(leading.min.x, pixels_per_point), "the leading edge aligns: {leading:?}");

    view.borrow_mut().transform.offset.x = -10_000.0;
    fixture.settle();
    let (rect, parent_clip, trailing, pixels_per_point, thin) = observation();
    let clip = rect.shrink(thin).intersect(parent_clip);
    assert!(trailing.width() > clip.width(), "the horizontal axis still overflows: {trailing:?} in {clip:?}");
    assert_eq!(trailing.size(), fitted.size(), "panning preserves the picture scale");
    assert!(trailing.max.x >= clip.max.x, "the trailing edge stays covered: {trailing:?} in {clip:?}");
    assert!(on_device_pixel(trailing.min.y, pixels_per_point), "the fitting axis remains aligned: {trailing:?}");
}

#[trial]
fn pixel_aligned_click_uses_the_painted_origin_without_changing_the_view() {
    let clicked = Rc::new(Cell::new(None::<Pos2>));
    let painted = Rc::new(Cell::new(None::<CanvasTransform>));
    let click_result = Rc::clone(&clicked);
    let painted_result = Rc::clone(&painted);
    let view = PreviewView::new(CanvasTransform::new(0.8, Vec2::new(0.137, -0.219)));
    let original = view.transform;
    let view_for_pane = view.clone();
    let texture = SizedTexture::new(TextureId::User(5), PICTURE);
    let mut fixture = Fixture::new(move |ui| {
        let transform = Rc::clone(&painted_result);
        let out = PreviewPane::new("Preview", texture, &view_for_pane)
            .pixel_aligned_origin(true)
            .overlay(move |_, painted, _| {
                transform.set(Some(painted));
            })
            .show(ui);
        if out.clicked.is_some() {
            click_result.set(out.clicked);
        }
    });
    fixture.room(vec2(420.0, 300.0)).pixels_per_point(1.65).settle();
    let well = fixture.by_label("Preview").expect("the preview well").rect;
    fixture.click_at(well.center() + vec2(8.0, -4.0)).settle();
    let clicked = clicked.get();
    let painted = painted.get().expect("the painted transform is reported");
    let expected = (well.center() + vec2(8.0, -4.0) - well.center() - painted.offset) / painted.scale + PICTURE / 2.0;
    assert!(
        clicked.is_some_and(|point| (point - expected.to_pos2()).length() < 0.5),
        "click maps through the painted transform: {clicked:?} vs {expected:?}"
    );
    assert_eq!(view.transform, original, "pixel snapping does not change the stored view");
}

/// The zoom text the row shows for `scale`, under the env's zoom precision when one is given.
fn shown_zoom(scale: f32, precision: Option<ZoomPrecision>) -> Vec<String> {
    let view = PreviewView::new(CanvasTransform::new(scale, Vec2::ZERO));
    let mut fixture = Fixture::new(move |ui| {
        let show = |ui: &mut egui::Ui| {
            PreviewZoom::new(&view).show(ui);
        };
        match precision {
            Some(precision) => with_env(
                ui,
                |overrides| {
                    overrides.values.set(precision);
                },
                show,
            ),
            None => show(ui),
        }
    });
    fixture.settle();
    fixture.texts().iter().map(|run| run.text.clone()).collect()
}

/// Under the env's whole zoom precision, a fractional zoom shows with no decimals.
#[trial]
fn a_whole_zoom_precision_shows_the_preview_zoom_without_decimals() {
    let shown = shown_zoom(0.9415, Some(ZoomPrecision::Whole));
    assert!(shown.iter().any(|text| text == "94"), "the zoom shows as 94: {shown:?}");
    assert!(!shown.iter().any(|text| text.contains('.') || text.contains(',')), "no decimals shown: {shown:?}");
}

/// Without a precision set, a fractional zoom step keeps its decimals, as image apps need.
#[trial]
fn a_default_preview_zoom_keeps_a_fractional_step() {
    let shown = shown_zoom(0.125, None);
    assert!(shown.iter().any(|text| text.starts_with("12") && text.len() > 2), "the zoom keeps its decimals: {shown:?}");
}

/// The zooms a zoom row over `view` reaches as its buttons are pressed in the order of `presses` (`true` is zoom in).
fn stepped(view: PreviewView, presses: &[bool]) -> Vec<f32> {
    let view = Rc::new(RefCell::new(view));
    let shown = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let current = shown.borrow().clone();
        if let Some(next) = PreviewZoom::new(&current).show(ui).view {
            *shown.borrow_mut() = next;
        }
    });
    fixture.settle();
    presses
        .iter()
        .map(|zoom_in| {
            let button = fixture.by_label(if *zoom_in { "Zoom in" } else { "Zoom out" }).expect("the row has the button");
            fixture.click(&button).settle();
            view.borrow().transform.scale
        })
        .collect()
}

fn assert_zooms(reached: &[f32], expected: &[f32]) {
    assert_eq!(reached.len(), expected.len(), "{reached:?}");
    for (reached_zoom, expected_zoom) in reached.iter().zip(expected) {
        assert!((reached_zoom - expected_zoom).abs() < SAME, "the buttons reach {expected:?}: {reached:?}");
    }
}

// A host that names its zoom levels has the zoom buttons step through those, not the pane's own; the range's ends
// stay the first and last level, and a view that names none steps as before.
#[trial]
fn the_zoom_buttons_step_through_the_levels_the_host_names() {
    let named = PreviewView::default().zoom_levels([2.0, 0.67, 3.0, 1.0, f32::NAN, 0.0]);
    let bounded = named.clone().zoom_range(0.67..=3.0);
    assert_zooms(&stepped(bounded.clone(), &[true, true, true, false, false, false, false]), &[2.0, 3.0, 3.0, 2.0, 1.0, 0.67, 0.67]);
    assert!(!bounded.zoomed_to(3.0).can_zoom_in() && !bounded.zoomed_to(0.67).can_zoom_out(), "the buttons end at the range's ends");

    // In the default range the named levels are followed by the range's ends.
    let ends = stepped(named, &[true, true, true, false, false, false, false, false]);
    assert_zooms(&ends[..2], &[2.0, 3.0]);
    assert!(ends[2] > 3.0 + SAME, "past the last named level the next step is the range's end: {ends:?}");
    assert_zooms(&ends[3..7], &[3.0, 2.0, 1.0, 0.67]);
    assert!(ends[7] < 0.67 - SAME, "below the first named level the next step is the range's start: {ends:?}");

    // No named levels, or an empty list: the pane's own, which have a step between 100 % and 200 %.
    for own in [PreviewView::default(), PreviewView::default().zoom_levels([])] {
        let reached = stepped(own, &[true, false, false]);
        assert!(reached[0] > 1.0 + SAME && reached[0] < 2.0 - SAME, "the pane's own levels step between 100 % and 200 %: {reached:?}");
        assert!(reached[2] > 0.67 + SAME && reached[2] < 1.0 - SAME, "and between 67 % and 100 %: {reached:?}");
    }
}
