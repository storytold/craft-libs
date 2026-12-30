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

/// The Channel select of a dialog's Curves and Levels panels shows, beside each entry, the key that picks it:
/// Photoshop's Alt+2 for the composite to Alt+5 for Blue. A panel whose host runs its own channel keys (Properties)
/// shows the host's commands' keys, and one with neither shows none.
#[trial]
fn the_channel_select_shows_the_key_of_each_entry() {
    use craft_host::target::Os;
    use craft_imaging::ui::adjust::{AdjustContext, LevelsPanel};
    use craft_ui::contract::Role;
    use craft_ui::runtime::commands::CommandRef;

    const CHANNELS: [&str; 4] = ["RGB", "Red", "Green", "Blue"];
    const DIALOG_KEYS: [&str; 4] = ["Alt+2", "Alt+3", "Alt+4", "Alt+5"];
    const HOST_KEYS: [&str; 4] = ["Alt+9", "Alt+7", "Alt+0", "Alt+8"];
    let host: &'static [CommandRef] = Box::leak(HostChannel::refs().into_boxed_slice());
    let cases = [
        (AdjustContext::dialog(true), None, false, DIALOG_KEYS.map(Some)),
        (AdjustContext::dialog(true), None, true, DIALOG_KEYS.map(Some)),
        (AdjustContext::properties(false), Some(host), false, HOST_KEYS.map(Some)),
        (AdjustContext::properties(false), None, false, [None; 4]),
    ];
    let cases = cases.into_iter().flat_map(|case| [(case, Os::Linux, "Alt+", "Alt+"), (case, Os::Mac, "⌥", "Option+")]);
    for ((context, keys, levels, expected), os, painted, spoken) in cases {
        let mut fixture = Fixture::new(move |ui| {
            if levels {
                let mut value = vec![Levels::identity(0.0..=255.0); 4];
                let mut panel = LevelsPanel::new("Levels", Bind::bound(&mut value), rgb()).context(context);
                if let Some(keys) = keys {
                    panel = panel.channel_keys(keys);
                }
                panel.show(ui);
            } else {
                let mut value = ToneCurves::identity(&rgb());
                let mut panel = CurvesPanel::new("Curves", Bind::bound(&mut value), rgb()).context(context);
                if let Some(keys) = keys {
                    panel = panel.channel_keys(keys);
                }
                panel.show(ui);
            }
        });
        fixture.os(os);
        fixture.settle();
        let select = fixture.by_label("Channel").expect("the Channel select");
        fixture.click(&select);
        fixture.settle();
        let rows = fixture.by_role(Role::LIST_BOX_OPTION);
        assert_eq!(rows.len(), CHANNELS.len());
        for ((row, label), key) in rows.iter().zip(CHANNELS).zip(expected) {
            assert_eq!(fixture.tree().name_of(row.node), Some(label), "the channels are in RGB order");
            // The panel's own texts lie under the open list too: the row's are those painted in the list's clip.
            let in_row: Vec<_> = fixture.texts().iter().filter(|text| row.rect.contains(text.rect.center())).collect();
            let clip = in_row.iter().find(|text| text.text == label).expect("the row's label is painted").clip;
            let shown: Vec<_> = in_row.iter().filter(|text| text.clip == clip && text.text != label).map(|text| text.text.as_str()).collect();
            let (heard, key) = (key.map(|key| key.replace("Alt+", spoken)), key.map(|key| key.replace("Alt+", painted)));
            assert_eq!(fixture.tree().description_of(row.node), heard.as_deref(), "a screen reader hears the key of {label} on {os:?}");
            assert_eq!(
                shown.as_slice(),
                key.as_deref().as_slice(),
                "the key beside {label} ({context:?}, host keys {}, levels {levels})",
                keys.is_some()
            );
        }
    }
}

/// The channel keys a Properties host runs itself, in the application's scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::CommandSet)]
#[command(prefix = "trialHostChannel", scope = "app")]
#[non_exhaustive]
enum HostChannel {
    #[command(label = "Composite", default = "Alt+9")]
    Composite,
    #[command(label = "First", default = "Alt+7")]
    First,
    #[command(label = "Second", default = "Alt+0")]
    Second,
    #[command(label = "Third", default = "Alt+8")]
    Third,
}

impl HostChannel {
    fn refs() -> Vec<craft_ui::runtime::commands::CommandRef> {
        [Self::Composite, Self::First, Self::Second, Self::Third].into_iter().map(Into::into).collect()
    }
}
