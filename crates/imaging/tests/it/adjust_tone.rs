//! The Levels editor and panel, the Curves panel's point helper and the tone pickers, driven through the public
//! widgets as a host would show them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{CurvesPanel, Levels, LevelsEditor, LevelsPanel, ToneChannels, ToneCurves, ToneSpace};
use craft_imaging::ui::curve::Curve;
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

fn grey(v: f32) -> Srgba {
    Srgba { r: v, g: v, b: v, a: 1.0 }
}

fn rgb() -> ToneChannels {
    ToneChannels::of(ToneSpace::Rgb, false)
}

/// A host whose numbers are written as in `en-US`, so a field's text doesn't follow the region of the machine that
/// runs the trial.
fn decimal_point() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// Auto clips a tenth of a percent at both ends, back to gamma 1, outputs kept.
#[trial]
fn auto_follows_the_clip_rule_at_both_ends() {
    let start = Levels::new(3.0, 0.5, 100.0, 7.0, 9.0);
    assert_eq!(start.auto(&[0; 256]), start, "with no sample there is nothing to measure: the levels come back as they were");

    let mut counts = [0u32; 256];
    counts[0] = 20;
    counts[1] = 1;
    counts[255] = 12;
    counts[254] = 8;
    counts[253] = 1;
    counts[128] = 20000 - 42;
    let auto = start.auto(&counts);
    assert_eq!((auto.in_black, auto.in_white), (1.0, 253.0));
}

/// Clicks Auto on a Levels panel whose four channels all start at `start`, over `counts` for every channel: the levels
/// after the click, and whether the panel reported an edit.
fn click_auto(start: Levels, counts: [u32; 256]) -> (Vec<Levels>, bool) {
    let state = Rc::new(RefCell::new(vec![start; 4]));
    let edited = Rc::new(Cell::new(false));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&edited));
    let mut fixture = Fixture::new(move |ui| {
        let out = LevelsPanel::new("Levels", Bind::bound(&mut *held.borrow_mut()), rgb()).histograms(&[counts; 4]).show(ui);
        seen.set(seen.get() || !out.edit.is_empty());
    });
    fixture.room(Vec2::new(800.0, 600.0));
    fixture.settle();
    let auto = fixture.by_label("Auto").expect("the panel has an Auto button");
    fixture.click(&auto);
    fixture.settle();
    let levels = state.borrow().clone();
    (levels, edited.get())
}

/// Auto on a histogram with no sample (a selection or mask that excludes every pixel) changes nothing and reports no edit:
/// the levels, and with them the host's history, stay as they were. With samples the same click does edit.
#[trial]
fn auto_without_samples_leaves_the_levels_alone() {
    let start = Levels::new(3.0, 0.5, 100.0, 7.0, 9.0);
    let (levels, edited) = click_auto(start, [0; 256]);
    assert_eq!(levels, vec![start; 4], "the levels are as they were");
    assert!(!edited, "no edit is reported");

    let mut counts = [0u32; 256];
    counts[40] = 500;
    counts[200] = 500;
    let (levels, edited) = click_auto(start, counts);
    assert!(edited && levels[0] != start, "with samples Auto edits the shown channel");
}

/// The output at the sampled input is the curve's as drawn: each run between corner points is sampled on its own.
#[trial]
fn a_sample_reads_each_corner_run_on_its_own() {
    // A sampler that draws the chord from a run's first to its last point.
    let chord = |points: &[[f32; 2]]| {
        let (a, b) = (points[0], points[points.len() - 1]);
        (0..=255).map(|x| if x as f32 <= a[0] { a[1] } else { a[1] + (b[1] - a[1]) * ((x as f32 - a[0]) / (b[0] - a[0])).min(1.0) }).collect()
    };
    let mut curves = ToneCurves::identity(&rgb());
    curves.curves[0] = Curve::from_parts(vec![[0.0, 0.0], [100.0, 200.0], [255.0, 255.0]], vec![false, true, false]);
    let at = CurvesPanel::add_point_from_sample(&mut curves, &rgb(), 0, grey(0.5), false, &chord);
    assert_eq!(at, Some(2));
    let Some(points) = curves.curves[0].points() else { panic!("still a point curve") };
    assert_eq!(points[2], [128.0, 210.0], "the chord of the run from the corner at 100, not of the whole curve");
}

/// A curves point from a sample goes on the shown channel, or with Shift on each of Red, Green and Blue at that
/// channel's own level, leaving the composite alone.
#[trial]
fn a_curves_point_from_a_sample_goes_on_the_shown_channel_or_on_each_colour() {
    let identity = |_: &[[f32; 2]]| (0..=255).map(|x| x as f32).collect::<Vec<f32>>();
    let sample = Srgba { r: 0.2, g: 0.6, b: 0.4, a: 1.0 };
    let xs = |curves: &ToneCurves, channel: usize| -> Vec<f32> {
        curves.curves[channel].points().map(|points| points.iter().map(|point| point[0]).collect()).unwrap_or_default()
    };

    let mut curves = ToneCurves::identity(&rgb());
    let shown = CurvesPanel::add_point_from_sample(&mut curves, &rgb(), 0, sample, true, &identity);
    assert_eq!(shown, None, "the composite is not one of the three, so no point of it is selected");
    assert_eq!(xs(&curves, 0), [0.0, 255.0], "the composite keeps its two points");
    assert_eq!(xs(&curves, 1), [0.0, 51.0, 255.0], "Red takes its own level");
    assert_eq!(xs(&curves, 2), [0.0, 153.0, 255.0], "Green takes its own level");
    assert_eq!(xs(&curves, 3), [0.0, 102.0, 255.0], "Blue takes its own level");

    let mut curves = ToneCurves::identity(&rgb());
    let shown = CurvesPanel::add_point_from_sample(&mut curves, &rgb(), 2, sample, false, &identity);
    assert_eq!(shown, Some(1), "the point is selected by its index on the curve, not by the channel number");
    assert_eq!(xs(&curves, 2), [0.0, 153.0, 255.0]);
    assert_eq!((xs(&curves, 1).len(), xs(&curves, 3).len()), (2, 2), "the other colours stay as they were");
}

/// The plot's transfer curve and the gamma thumb agree: at the input level where the thumb sits, the curve is halfway
/// between the output ends. The curve climbs to the output white, falls for an inverted output, and holds the output
/// ends outside the input ends.
#[trial]
fn the_transfer_curve_crosses_half_the_output_at_the_gamma_thumb() {
    let (black, white) = (40.0, 200.0);
    for gamma in [0.4, 1.0, 2.5] {
        for (out_black, out_white) in [(10.0, 240.0), (230.0, 20.0)] {
            let levels = Levels::new(black, gamma, white, out_black, out_white);
            let thumb = black + (white - black) * 0.5f64.powf(gamma);
            let middle = (out_black + out_white) / 2.0;
            let crossed = levels.transfer_at(thumb);
            assert!((crossed - middle).abs() < 1e-9, "gamma {gamma}: {crossed} at the thumb, the middle is {middle}");

            let samples: Vec<f64> = (0..=64).map(|i| levels.transfer_at(black + (white - black) * f64::from(i) / 64.0)).collect();
            let rising = out_black < out_white;
            assert!(
                samples.windows(2).all(|pair| if rising { pair[1] >= pair[0] } else { pair[1] <= pair[0] }),
                "gamma {gamma}: the curve follows the output's direction"
            );
            assert!(samples.first() != samples.last(), "gamma {gamma}: the curve spans the output");
            assert_eq!(levels.transfer_at(black - 30.0), out_black, "below the input black the output black holds");
            assert_eq!(levels.transfer_at(white + 30.0), out_white, "above the input white the output white holds");
        }
    }
}

/// Every value field of the editor holds its value whole: the gamma at both ends of its range and the levels at both
/// ends of theirs lie inside the field, not cut by its edge.
#[trial]
fn the_levels_fields_hold_their_values_whole() {
    for (levels, shown) in
        [(Levels::new(0.0, 1.0, 255.0, 0.0, 255.0), ["0", "1.00", "255"]), (Levels::new(255.0, 9.99, 255.0, 255.0, 255.0), ["255", "9.99", "255"])]
    {
        let state = Rc::new(RefCell::new(levels));
        let held = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let _ = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).show(ui);
        });
        fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
        fixture.settle();
        for value in shown {
            let painted: Vec<_> = fixture.texts().iter().filter(|text| text.text == value).collect();
            assert!(!painted.is_empty(), "{value} is painted");
            for text in painted {
                assert!(!text.elided, "{value} is not elided");
                assert!(text.clip.contains_rect(text.rect), "{value} {:?} lies inside its field's clip {:?}", text.rect, text.clip);
            }
        }
    }
}

/// Smooth is an icon in the mode row beside the two mode icons (#9220): it keeps its name for assistive tech and its
/// tooltip, paints no word, and in pencil mode a click still smooths the drawn curve.
#[trial]
fn smooth_is_an_icon_button_that_still_smooths_the_drawn_curve() {
    use craft_imaging::ui::adjust::CurvesMode;
    let bumpy: Vec<f32> = (0..=255).map(|level| (level as f32 + if level % 2 == 0 { 12.0 } else { -12.0 }).clamp(0.0, 255.0)).collect();
    let channels = rgb();
    let curves = Rc::new(RefCell::new(ToneCurves { curves: vec![Curve::Map(bumpy.clone()); channels.len()], mode: CurvesMode::Pencil }));
    let shown = Rc::clone(&curves);
    let mut fixture = Fixture::new(move |ui| {
        let _ = CurvesPanel::new("Curves", Bind::bound(&mut *shown.borrow_mut()), rgb()).show(ui);
    });
    fixture.room(Vec2::new(600.0, 700.0));
    fixture.settle();
    let smooth = fixture.by_label("Smooth").expect("the Smooth button keeps its accessible name");
    assert!(fixture.texts().iter().all(|text| text.text != "Smooth"), "Smooth paints an icon, not its name");
    let points = fixture.by_label("Edit points to modify the curve").expect("the Edit points icon").rect;
    assert!((smooth.rect.height() - smooth.rect.width()).abs() < 1.0, "Smooth is a square icon button: {:?}", smooth.rect);
    assert!((smooth.rect.height() - points.height()).abs() < 1.0, "Smooth matches the mode icons' size: {:?} {points:?}", smooth.rect);
    fixture.click(&smooth).settle();
    let Curve::Map(map) = &curves.borrow().curves[0] else { panic!("the drawn curve stays a map") };
    let roughness = |map: &[f32]| map.windows(2).map(|pair| (pair[1] - pair[0]).abs()).sum::<f32>();
    assert!(roughness(map) < roughness(&bumpy), "a click on Smooth smooths the drawn curve");
}

/// A disabled Curves panel ignores its host's Smooth press, as its own Smooth icon would (#9220).
#[trial]
fn a_disabled_panel_ignores_a_footer_smooth_press() {
    use craft_imaging::ui::adjust::CurvesMode;
    let bumpy: Vec<f32> = (0..=255).map(|level| (level as f32 + if level % 2 == 0 { 12.0 } else { -12.0 }).clamp(0.0, 255.0)).collect();
    let channels = rgb();
    let curves = Rc::new(RefCell::new(ToneCurves { curves: vec![Curve::Map(bumpy.clone()); channels.len()], mode: CurvesMode::Pencil }));
    let shown = Rc::clone(&curves);
    let mut fixture = Fixture::new(move |ui| {
        let _ = CurvesPanel::new("Curves", Bind::bound(&mut *shown.borrow_mut()), rgb()).enabled(false).footer_smooth(true).show(ui);
    });
    fixture.room(Vec2::new(600.0, 700.0));
    fixture.settle();
    assert!(curves.borrow().curves[0] == Curve::Map(bumpy), "a disabled panel leaves the drawn curve as it was");
}
