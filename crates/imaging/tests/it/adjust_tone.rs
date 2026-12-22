//! The Levels editor and panel, the Curves panel's point helper and the tone pickers, driven through the public
//! widgets as a host would show them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{
    CurvesPanel, Levels, LevelsEditor, LevelsFields, LevelsOutputs, LevelsPanel, LevelsWords, ToneAutoCommands, ToneChannels, ToneCurves, ToneSpace,
};
use craft_imaging::ui::curve::Curve;
use craft_keymap::Overrides;
use craft_theme::Srgba;
use craft_ui::contract::{Bind, CommandSet, Show as _};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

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

/// Options… is opt-in and sits directly after Auto, as the next Tab stop, with the access key T that Alt+T presses. A
/// press is reported to the host and edits nothing: the host opens its options and runs Auto itself.
#[trial]
fn options_after_auto_is_opt_in_and_only_reports_its_press() {
    let mut counts = [0u32; 256];
    counts[40] = 500;
    counts[200] = 500;
    let start = Levels::new(3.0, 0.5, 100.0, 7.0, 9.0);
    let state = Rc::new(RefCell::new(vec![start; 4]));
    let offered = Rc::new(Cell::new(false));
    let usable = Rc::new(Cell::new(true));
    let seen = Rc::new(Cell::new((0, false)));
    let (held, offer, on, saw) = (Rc::clone(&state), Rc::clone(&offered), Rc::clone(&usable), Rc::clone(&seen));
    let mut fixture = Fixture::new(move |ui| {
        let out = LevelsPanel::new("Levels", Bind::bound(&mut *held.borrow_mut()), rgb())
            .histograms(&[counts; 4])
            .auto_options(offer.get())
            .enabled(on.get())
            .show(ui);
        let (asks, edited) = saw.get();
        saw.set((asks + usize::from(out.auto_options), edited || !out.edit.is_empty()));
    });
    fixture.room(Vec2::new(800.0, 600.0));
    fixture.settle();
    assert!(fixture.by_label("Options…").is_none(), "no Options… button unless the host asks for it");

    offered.set(true);
    fixture.settle();
    let auto = fixture.by_label("Auto").expect("the panel has an Auto button");
    let options = fixture.by_label("Options…").expect("the panel has an Options… button");
    assert!(options.rect.left() >= auto.rect.right(), "Options… follows Auto: {:?} {:?}", auto.rect, options.rect);
    assert_eq!(fixture.tree().access_key_of(options.node).map(|key| key.to_ascii_lowercase()), Some('t'));

    fixture.click(&options).settle();
    assert_eq!(seen.get(), (1, false), "one press is one ask, and no edit");
    assert_eq!(*state.borrow(), vec![start; 4], "the levels are as they were");

    fixture.access(AccessActionKind::Focus, &auto).idle(2);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(focus_in_field(&fixture, "Options…"), "Tab from Auto lands on Options…");
    assert_eq!(seen.get().0, 1, "the focus alone asks for nothing");

    fixture.key(Key::T, Modifiers::ALT).settle();
    assert_eq!(seen.get(), (2, false), "Alt+T presses Options…: one more ask, and no edit");

    usable.set(false);
    fixture.settle();
    fixture.key(Key::T, Modifiers::ALT).settle();
    assert_eq!(seen.get().0, 2, "a disabled panel does not report Alt+T");
    usable.set(true);

    offered.set(false);
    fixture.settle();
    fixture.access(AccessActionKind::Focus, &auto).idle(2);
    fixture.key(Key::T, Modifiers::ALT).settle();
    assert_eq!(seen.get().0, 2, "without Options… Alt+T asks for nothing");
}

/// An app's own command on Alt+T, as a host may bind it outside the adjustment panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "toneTrial")]
#[non_exhaustive]
enum AppKeys {
    #[command(label = "App Command", default = "Alt+T")]
    AltT,
}

/// Alt+T is Options…'s only in a panel that shows it: a Levels panel without Options… and a Curves panel leave the key
/// to the app's own binding. A rebound Options… reports its new letter, and that key presses it.
#[trial]
fn alt_t_is_options_only_where_the_panel_shows_it() {
    let mut counts = [0u32; 256];
    counts[40] = 500;
    counts[200] = 500;
    let levels = Rc::new(RefCell::new(vec![Levels::identity(0.0..=255.0); 4]));
    let curves = Rc::new(RefCell::new(ToneCurves::identity(&rgb())));
    let (offered, curved, asks) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
    let (held, drawn, offer, curve, asked) = (Rc::clone(&levels), Rc::clone(&curves), Rc::clone(&offered), Rc::clone(&curved), Rc::clone(&asks));
    let mut fixture = Fixture::new(move |ui| {
        if curve.get() {
            let _ = CurvesPanel::new("Curves", Bind::bound(&mut *drawn.borrow_mut()), rgb()).show(ui);
        } else {
            let out =
                LevelsPanel::new("Levels", Bind::bound(&mut *held.borrow_mut()), rgb()).histograms(&[counts; 4]).auto_options(offer.get()).show(ui);
            asked.set(asked.get() + usize::from(out.auto_options));
        }
    });
    fixture.room(Vec2::new(800.0, 700.0));
    fixture.settle();
    // The keyboard is in the panel, as in a dialog: Tab focuses the panel's first stop.
    let app_ran = |fixture: &mut Fixture, key: Key| {
        if fixture.focused().is_none() {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        }
        take_output(fixture.ctx());
        fixture.key(key, Modifiers::ALT).settle();
        take_output(fixture.ctx()).fired.iter().filter(|fired| fired.command == CommandRef::from(AppKeys::AltT)).count()
    };

    assert_eq!(app_ran(&mut fixture, Key::T), 1, "a Levels panel without Options… leaves Alt+T to the app");
    curved.set(true);
    fixture.settle();
    assert_eq!(app_ran(&mut fixture, Key::T), 1, "a Curves panel leaves Alt+T to the app");

    curved.set(false);
    offered.set(true);
    fixture.settle();
    assert_eq!(app_ran(&mut fixture, Key::T), 0, "with Options… shown, Alt+T is its press");
    assert_eq!(asks.get(), 1, "and asks once");

    let mut rebound = Overrides::default();
    rebound.insert(ToneAutoCommands::Options.id(), vec!["Alt+P".to_owned()]);
    fixture.overrides(Arc::new(rebound)).settle();
    let options = fixture.by_label("Options…").expect("the panel has an Options… button");
    assert_eq!(fixture.tree().access_key_of(options.node).map(|key| key.to_ascii_lowercase()), Some('p'), "the access key follows the binding");
    assert_eq!(app_ran(&mut fixture, Key::P), 0, "Alt+P is Options…'s now");
    assert_eq!(asks.get(), 2, "and presses it");
    assert_eq!(app_ran(&mut fixture, Key::T), 1, "Alt+T is the app's again");
    assert_eq!(asks.get(), 2, "and asks for nothing");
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

/// How many nodes are named `label`, a field's name: none while the editor's fields are closed.
fn named(fixture: &Fixture, label: &str) -> usize {
    let tree = fixture.tree();
    tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some(label)).count()
}

/// The accessible name of a thumb: its row's name, then its own. Its field has the thumb's own name alone.
fn thumb_name(row: &str, thumb: &str) -> String {
    format!("{row}, {thumb}")
}

/// Whether the focus is on the field named `label`.
fn focus_in_field(fixture: &Fixture, label: &str) -> bool {
    fixture.tree().name_of(fixture.tree().focused_key()) == Some(label)
}

/// With the fields on demand, a double click on a thumb or Enter on a focused one opens the five fields with the focus
/// in that thumb's field. Enter commits and closes them, Escape drops the draft and closes them, and the focus leaving
/// them closes them. The double click no longer resets the thumb (the Reset button does, as in production). Every frame runs
/// a second pass, which has no input of its own: it opens and closes nothing a second time.
#[trial]
fn on_demand_fields_open_on_a_thumb_double_click_and_close_on_commit_escape_or_blur() {
    let start = Levels::new(20.0, 1.25, 230.0, 0.0, 255.0);
    let words = LevelsWords::default();
    let (in_black, gamma_name, in_white) = (words.in_black.as_str(), words.gamma.as_str(), words.in_white.as_str());
    let state = Rc::new(RefCell::new(start));
    let held = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).fields(LevelsFields::OnDemand).show(ui);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns every pass");
        }
    });
    fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
    fixture.settle();
    let thumb =
        |fixture: &Fixture, label: &str| fixture.by_label(&thumb_name(words.input.as_str(), label)).unwrap_or_else(|| panic!("the {label} thumb"));

    assert_eq!(named(&fixture, in_black), 0, "closed, there is no field");
    let black = thumb(&fixture, in_black);
    let printed = fixture.texts().iter().any(|text| {
        text.text.parse::<f64>() == Ok(start.in_black)
            && text.rect.top() >= black.rect.bottom()
            && (text.rect.center().x - black.rect.center().x).abs() <= text.rect.width()
    });
    assert!(printed, "closed, the input black value prints under its thumb");

    // A double click opens the fields, focused in the thumb's own, and leaves the value alone.
    fixture.click(&black).click(&black).settle();
    assert_eq!(state.borrow().in_black, start.in_black, "a double click on the thumb opens rather than resets");
    assert!(named(&fixture, in_black) > 0, "the double click opens the fields");
    assert!(focus_in_field(&fixture, in_black), "the focus is in the input black field");

    // Enter commits the typed value and closes them.
    fixture.key(Key::A, Modifiers::COMMAND).type_text("40").key(Key::Enter, Modifiers::NONE).settle();
    assert!(state.borrow().in_black != start.in_black, "Enter commits the typed value");
    assert_eq!(named(&fixture, in_black), 0, "Enter closes the fields");

    // Enter on a focused thumb opens them; Escape drops the draft and closes them. A press on a thumb moves no focus, as
    // in production: the focus is given as assistive technology and the keyboard give it.
    let gamma = thumb(&fixture, gamma_name);
    fixture.access(AccessActionKind::Focus, &gamma).key(Key::Enter, Modifiers::NONE).settle();
    assert!(named(&fixture, gamma_name) > 0, "Enter on a thumb opens the fields");
    assert!(focus_in_field(&fixture, gamma_name), "the focus is in the gamma field");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(state.borrow().gamma, start.gamma, "Escape drops the typed draft");
    assert_eq!(named(&fixture, gamma_name), 0, "Escape closes the fields");

    // The focus leaving the fields closes them.
    let white = thumb(&fixture, in_white);
    fixture.access(AccessActionKind::Focus, &white).key(Key::Enter, Modifiers::NONE).settle();
    assert!(focus_in_field(&fixture, in_white), "Enter on the input white thumb opens its field");
    let plot = fixture.by_label(words.histogram.as_str()).expect("the plot");
    fixture.click(&plot).settle();
    assert_eq!(named(&fixture, in_white), 0, "a click away from the fields closes them");
}

/// A field left with text that is no number keeps the text and takes the focus back, the fields stay open and the
/// editor tells the host, until Escape puts the value back.
#[trial]
fn an_invalid_draft_keeps_its_field_and_the_focus_until_escape() {
    let start = Levels::new(20.0, 1.25, 230.0, 0.0, 255.0);
    let words = LevelsWords::default();
    let gamma_name = words.gamma.as_str();
    let state = Rc::new(RefCell::new(start));
    let invalid = Rc::new(Cell::new(false));
    let (held, flag) = (Rc::clone(&state), Rc::clone(&invalid));
    let mut fixture = Fixture::new(move |ui| {
        let shown = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).fields(LevelsFields::OnDemand).show(ui);
        flag.set(shown.invalid);
    });
    fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
    fixture.settle();
    let gamma = fixture.by_label(&thumb_name(words.input.as_str(), gamma_name)).expect("the gamma thumb");
    fixture.access(AccessActionKind::Focus, &gamma).key(Key::Enter, Modifiers::NONE).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("bad").settle();
    assert!(invalid.get(), "the host hears of the draft while it is typed");

    let plot = fixture.by_label(words.histogram.as_str()).expect("the plot");
    fixture.click(&plot).settle();
    assert!(named(&fixture, gamma_name) > 0, "the fields stay open");
    assert!(focus_in_field(&fixture, gamma_name), "the focus comes back to the gamma field");
    assert!(invalid.get(), "the draft is still there");
    assert_eq!(*state.borrow(), start, "the draft changed nothing");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!invalid.get(), "Escape drops the draft");
    assert_eq!(named(&fixture, gamma_name), 0, "Escape closes the fields");
    assert_eq!(*state.borrow(), start);
}

/// Outputs that keep their sides stop short of each other on the side each is on: an inverted pair stays inverted and
/// an upright pair upright, for a drag past the other thumb and for a typed value past it.
#[trial]
fn kept_side_outputs_stop_short_of_each_other_upright_or_inverted() {
    for (out_black, out_white) in [(200.0, 60.0), (60.0, 200.0)] {
        let inverted = out_black > out_white;
        let state = Rc::new(RefCell::new(Levels::new(0.0, 1.0, 255.0, out_black, out_white)));
        let held = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let _ = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).outputs(LevelsOutputs::KeepSides).show(ui);
        });
        fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
        fixture.settle();
        let kept = |state: &RefCell<Levels>| {
            let levels = *state.borrow();
            levels.out_black > levels.out_white
        };

        let words = LevelsWords::default();
        let thumb = fixture.by_label(&thumb_name(words.output.as_str(), words.out_black.as_str())).expect("the output black thumb");
        let past = if inverted { -1000.0 } else { 1000.0 };
        fixture.drag(&thumb, Vec2::new(past, 0.0)).settle();
        assert!(state.borrow().out_black != out_black, "the drag moves the output black thumb");
        assert_eq!(kept(&state), inverted, "a drag past the output white thumb stops short of it ({out_black}, {out_white})");

        let field = fixture.by_label(words.out_black.as_str()).expect("the output black field");
        let typed = if inverted { "0" } else { "255" };
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(kept(&state), inverted, "a typed value past the output white stops short of it ({out_black}, {out_white})");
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
