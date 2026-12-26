//! Trials of the level meter and the meter bridge.

use std::cell::Cell;
use std::rc::Rc;

use craft_audio::ui::meter::{ChannelLevel, LevelMeter, LoudnessReadout, MeterBridge, MeterLook, MeterScale, ScaleSide};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, pos2, vec2};

fn fills(shapes: &[Shape], out: &mut Vec<(Rect, Color32)>) {
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => fills(shapes, out),
            Shape::Rect(rect) if rect.fill.a() > 0 => out.push((rect.rect, rect.fill)),
            _ => {}
        }
    }
}

/// Where a meter's bars stand in a well over `rect` under the built-in theme `craft.<theme>`: inside the well's edge.
fn inside_well(theme: &str, rect: Rect) -> Rect {
    use craft_theme::{Contrast, ControlSize, Mode, Variant};
    use craft_ui::style::{Flags, State, StateMix, StateSet};
    let tokens = craft_ui::testing::style::tokens_named(theme, Mode::Light, Contrast::Standard);
    craft_ui::testing::style::with_cx(&egui::Context::default(), &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
        let rest = StateSet::new(State::Rest, Flags::empty(), StateMix::REST);
        craft_ui::display::bar_well(cx, egui::CornerRadius::ZERO).content_rect(cx.tokens, &rest, rect, 1.0)
    })
}

static CHANNELS: [ChannelLevel; 6] = [ChannelLevel { level: -12.0, peak: Some(-6.0) }; 6];

fn bridge(channels: usize) -> MeterBridge<'static> {
    MeterBridge::new("Meters", &CHANNELS[..channels])
        .names(["L", "R", "C", "LFE", "Ls", "Rs"].into_iter().take(channels).map(Into::into).collect())
        .scale(MeterScale { range: -57.0..=0.0, steps: &[3.0, 6.0, 12.0, 24.0], side: ScaleSide::End })
        .readout(LoudnessReadout { momentary: -18.0, short_term: -19.0, integrated: -20.0, true_peak: -2.0, true_peak_danger: -1.0 })
        .automation_key("meters")
}

fn text_shapes(shapes: &[Shape], out: &mut Vec<Rect>) {
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => text_shapes(shapes, out),
            Shape::Text(text) => out.push(Rect::from_min_size(text.pos, text.galley.size())),
            _ => {}
        }
    }
}

fn ink_shapes(shapes: &[Shape], out: &mut Vec<Rect>) {
    for shape in shapes {
        match shape {
            Shape::Vec(shapes) => ink_shapes(shapes, out),
            Shape::Text(text) if !text.galley.text().trim().is_empty() => out.push(text.visual_bounding_rect()),
            _ => {}
        }
    }
}

/// As width is lost, units go first, followed by the readout and the scale.
#[trial]
fn a_narrowing_bridge_drops_readout_units_then_readout_then_scale() {
    let width = Rc::new(Cell::new(220.0));
    let shown = width.clone();
    let mut fixture = Fixture::new(move |ui| {
        bridge(2).show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(shown.get(), 400.0)));
    });
    fixture.room(vec2(300.0, 450.0));
    let mut stages = Vec::new();
    let mut first_width = None;
    for w in (10..=220).rev() {
        width.set(w as f32);
        fixture.frame(Vec::new());
        let tree = fixture.tree();
        let readout = tree.find_key("meters.loudness");
        let scale = !tree.find_key("meters.scale").is_empty();
        let stage = if let Some(node) = readout.first() {
            let width = tree.bounds_of(*node).expect("readout bounds").width();
            let initial = *first_width.get_or_insert(width);
            if width < initial { 1 } else { 0 }
        } else if scale {
            2
        } else {
            3
        };
        if stages.last() != Some(&stage) {
            stages.push(stage);
        }
        assert_eq!(tree.find_key("meters.channel.L").len(), 1);
        assert_eq!(tree.find_key("meters.channel.R").len(), 1);
    }
    assert_eq!(stages, [0, 1, 2, 3]);
}

/// A surround bridge narrows the gaps between its six bars before its scale goes: it keeps the scale in a width where
/// six bars with full gaps between them would not leave the scale room (a 5.1 Mix strip's meter).
#[trial]
fn a_narrow_surround_bridge_keeps_its_scale_by_narrowing_its_gaps() {
    let width = Rc::new(Cell::new(220.0));
    let shown = width.clone();
    let mut fixture = Fixture::new(move |ui| {
        bridge(6).show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(shown.get(), 400.0)));
    });
    fixture.room(vec2(300.0, 450.0));
    // The narrowest width at which the bridge still shows its scale.
    let mut least_with_scale = None;
    for w in (10..=220).rev() {
        width.set(w as f32);
        fixture.frame(Vec::new());
        let tree = fixture.tree();
        if tree.find_key("meters.scale").is_empty() {
            break;
        }
        let bars: Vec<Rect> = ["L", "R", "C", "LFE", "Ls", "Rs"]
            .iter()
            .map(|name| tree.bounds_of(tree.find_key(&format!("meters.channel.{name}"))[0]).expect("bar bounds"))
            .collect();
        let narrowest_gap = bars.windows(2).map(|pair| pair[1].left() - pair[0].right()).fold(f32::INFINITY, f32::min);
        least_with_scale = Some((w as f32, narrowest_gap, bars[0].width()));
    }
    let (least, gap, bar) = least_with_scale.expect("the bridge shows its scale when wide");
    let stereo_gap = {
        let mut wide = Fixture::new(|ui| {
            bridge(2).show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(220.0, 400.0)));
        });
        wide.room(vec2(300.0, 450.0));
        wide.frame(Vec::new());
        let tree = wide.tree();
        let [l, r] = ["L", "R"].map(|name| tree.bounds_of(tree.find_key(&format!("meters.channel.{name}"))[0]).expect("bar bounds"));
        r.left() - l.right()
    };
    assert!(gap < stereo_gap, "at its narrowest with a scale the surround bridge's gaps have narrowed: {gap} against {stereo_gap}");
    assert!(gap > 0.0 && bar > 0.0, "its bars stay apart and shown: gap {gap}, bar {bar} at width {least}");
}

/// A surround strip's six-bar bridge beside its fader narrows to the room the strip leaves it rather than running past
/// the strip's edge, so the bridge keeps its scale inside the strip (a 5.1 Mix strip's meter).
#[trial]
fn a_surround_strips_bridge_keeps_its_scale_inside_the_strip() {
    use craft_audio::ui::controls::Fader;
    use craft_audio::ui::mixer::{ChannelStrip, fader_meter};
    use craft_ui::contract::Bind;
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut volume = 0.0;
        let fader = move |ui: &mut egui::Ui| {
            Fader::new("Volume", Bind::bound(&mut volume), -96.0..=15.0).marks(vec![15.0, 0.0, -30.0, -96.0]).show(ui);
        };
        let meter = |ui: &mut egui::Ui| {
            bridge(6).show(ui);
        };
        let strip = ChannelStrip::new("Mix", "").fader_meter(fader_meter(fader, meter)).show(ui);
        out.set(strip.response.rect);
    });
    fixture.room(vec2(600.0, 500.0)).settle();
    let strip = seen.get();
    let tree = fixture.tree();
    let scale = tree.find_key("meters.scale").first().and_then(|node| tree.bounds_of(*node)).expect("the strip's bridge keeps its scale");
    assert!(scale.max.x <= strip.max.x + 0.5, "the scale stands inside the strip: {scale:?} in {strip:?}");
}

/// A shorter bridge uses fewer scale labels and eventually hides the scale and feet.
#[trial]
fn a_shortening_bridge_thins_its_scale_then_hides_it_and_the_feet() {
    let height = Rc::new(Cell::new(500.0));
    let shown = height.clone();
    let mut fixture = Fixture::new(move |ui| {
        bridge(2).show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(200.0, shown.get())));
    });
    fixture.room(vec2(250.0, 550.0));
    let mut counts = Vec::new();
    let mut saw_feet = false;
    let mut lost_feet = false;
    for h in (10..=500).rev().step_by(2) {
        height.set(h as f32);
        let shapes = fixture.frame_shapes();
        let tree = fixture.tree();
        let count = tree.find_key("meters.scale").first().and_then(|n| tree.name_of(*n)).map_or(0, |s| s.split_whitespace().count());
        if counts.last() != Some(&count) {
            counts.push(count);
        }
        let mut texts = Vec::new();
        text_shapes(&shapes, &mut texts);
        let bar = tree.find_key("meters.channel.L").first().and_then(|n| tree.bounds_of(*n)).expect("channel");
        let feet = texts.iter().any(|r| r.min.y >= bar.max.y && r.max.y <= 20.0 + h as f32);
        saw_feet |= feet;
        lost_feet |= saw_feet && !feet;
    }
    assert!(counts.iter().any(|n| *n > 4) && counts.iter().any(|n| *n > 0 && *n < 4) && counts.contains(&0), "{counts:?}");
    assert!(saw_feet && lost_feet);
}

/// Every text and meter remains inside the room and distinct at stereo and surround widths.
#[trial]
fn no_part_of_a_bridge_overlaps_at_any_size() {
    let size = Rc::new(Cell::new(vec2(200.0, 400.0)));
    let count = Rc::new(Cell::new(2));
    let (shown_size, shown_count) = (size.clone(), count.clone());
    let mut fixture = Fixture::new(move |ui| {
        bridge(shown_count.get()).show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), shown_size.get()));
    });
    fixture.room(vec2(450.0, 850.0));
    for channels in [2, 6] {
        count.set(channels);
        for w in (20..=400).step_by(19) {
            for h in (10..=800).step_by(37) {
                let room = Rect::from_min_size(pos2(20.0, 20.0), vec2(w as f32, h as f32));
                size.set(room.size());
                let shapes = fixture.frame_shapes();
                let mut texts = Vec::new();
                text_shapes(&shapes, &mut texts);
                let bars: Vec<_> = ["L", "R", "C", "LFE", "Ls", "Rs"]
                    .iter()
                    .take(channels)
                    .filter_map(|name| fixture.tree().find_key(&format!("meters.channel.{name}")).first().and_then(|n| fixture.tree().bounds_of(*n)))
                    .collect();
                assert_eq!(bars.len(), channels);
                for (i, a) in texts.iter().enumerate() {
                    assert!(room.contains_rect(*a), "{room:?}: {a:?}");
                    for b in texts.iter().skip(i + 1).chain(bars.iter()) {
                        let overlap = a.intersect(*b);
                        assert!(overlap.width() <= 0.0 || overlap.height() <= 0.0, "{room:?}: {a:?} overlaps {b:?}");
                    }
                }
            }
        }
    }
}

/// The fill follows the level and the peak and clip indications change at their own thresholds.
#[trial]
fn a_level_shows_its_share_in_its_zones_and_a_hot_peak_turns_bad() {
    let level = Rc::new(Cell::new(-1.0_f32));
    let peak = Rc::new(Cell::new(-1.0_f32));
    let (shown_level, shown_peak) = (level.clone(), peak.clone());
    let room = Rect::from_min_size(pos2(30.0, 30.0), vec2(20.0, 200.0));
    let mut fixture = Fixture::new(move |ui| {
        LevelMeter::new("Level", shown_level.get()).peak(shown_peak.get()).clip_light(0.0).show_at(ui, room);
    });
    fixture.room(vec2(120.0, 260.0)).settle();
    let painted = |fixture: &mut Fixture| {
        let mut result = Vec::new();
        fills(&fixture.frame_shapes(), &mut result);
        result.into_iter().filter(|(rect, _)| room.contains_rect(*rect)).collect::<Vec<_>>()
    };
    let warm = painted(&mut fixture);
    let cell = Rect::from_min_size(room.min, vec2(room.width(), room.width()));
    let cell_color = |shapes: &[(Rect, Color32)]| shapes.iter().find(|(rect, _)| *rect == cell).map(|(_, color)| *color);
    let off = cell_color(&warm).expect("the clip cell is painted");
    let bar = Rect::from_min_max(pos2(room.min.x, cell.max.y), room.max);
    // The fills stand inside the well's edge (the fixture's default theme, ArtCraft).
    let inside = inside_well("artcraft", bar);
    let peak_rect = |shapes: &[(Rect, Color32)]| {
        shapes
            .iter()
            .filter(|(rect, _)| rect.width() == inside.width() && rect.height() > 0.0 && inside.contains_rect(*rect))
            .min_by(|a, b| a.0.height().total_cmp(&b.0.height()))
            .map(|(rect, _)| *rect)
    };
    let warm_peak = peak_rect(&warm).expect("peak line");
    let zones: Vec<_> = warm.iter().filter(|(rect, _)| rect.width() == inside.width() && *rect != warm_peak && inside.contains_rect(*rect)).collect();
    assert!(zones.len() >= 3, "the filled level has three zones: {zones:?}");
    assert!(zones.iter().any(|(rect, _)| (rect.max.y - inside.max.y).abs() < 0.1), "fill starts at the bottom");
    let good = zones.iter().find(|(rect, _)| (rect.max.y - inside.max.y).abs() < 0.1).expect("good zone");
    let warning = zones.iter().find(|(rect, _)| (rect.max.y - good.0.min.y).abs() < 0.1).expect("warning follows good");
    let bad = zones.iter().find(|(rect, _)| (rect.max.y - warning.0.min.y).abs() < 0.1).expect("bad follows warning");
    assert_ne!(good.1, warning.1);
    assert_ne!(warning.1, bad.1);
    assert!((bad.0.min.y - (inside.min.y + inside.height() / 60.0)).abs() < 1.0, "fill ends at the level");
    peak.set(0.0);
    let hot = painted(&mut fixture);
    assert_eq!(cell_color(&hot), Some(bad.1), "the clip cell takes the bad tone at the threshold");
    assert_ne!(cell_color(&hot), Some(off), "the clip cell changes at the threshold");
    let peak_color =
        |shapes: &[(Rect, Color32)]| peak_rect(shapes).and_then(|peak| shapes.iter().find(|(rect, _)| *rect == peak).map(|(_, color)| *color));
    assert_eq!(peak_color(&warm), Some(warning.1));
    assert_eq!(peak_color(&hot), Some(bad.1));
    level.set(f32::NAN);
    peak.set(f32::NAN);
    let silent = painted(&mut fixture);
    assert!(silent.len() < warm.len(), "a non-finite level leaves its zones empty");
}

/// Assistive tools hear a level inside the range the meter declares: silence below the floor reads as the floor, a level
/// over the end as the end, and only a level that is no number reports none.
#[trial]
fn a_meter_reports_its_level_inside_its_range() {
    let level = Rc::new(Cell::new(-90.0_f32));
    let shown = level.clone();
    let room = Rect::from_min_size(pos2(30.0, 30.0), vec2(20.0, 200.0));
    let mut fixture = Fixture::new(move |ui| {
        LevelMeter::new("Level", shown.get()).range(-57.0..=0.0).automation_key("level").show_at(ui, room);
    });
    fixture.room(vec2(120.0, 260.0));
    let mut reported = |value: f32| {
        level.set(value);
        let tree = fixture.settle().tree();
        let node = tree.find_key("level").first().copied().expect("the meter has a node");
        let numeric = tree.numeric_of(node).expect("the meter reports a range");
        assert_eq!(numeric.range, -57.0..=0.0, "{value}: the declared range");
        numeric.value
    };
    assert_eq!(reported(-90.0), Some(-57.0), "silence below the floor reads as the floor");
    assert_eq!(reported(f32::NEG_INFINITY), Some(-57.0), "no signal at all reads as the floor");
    assert_eq!(reported(-12.0), Some(-12.0), "a level inside the range reads as itself");
    assert_eq!(reported(3.0), Some(0.0), "a level over the end reads as the end");
    assert_eq!(reported(f32::NAN), None, "a level that is no number reports none");
}

/// A scale takes the room its own labels need: a bridge whose range ends at -57 keeps its scale narrower than one whose
/// labels run to -100.
#[trial]
fn a_bridge_keeps_its_scale_while_its_own_labels_fit() {
    let narrowest = |range: std::ops::RangeInclusive<f32>| {
        let width = Rc::new(Cell::new(200.0_f32));
        let shown = width.clone();
        let mut fixture = Fixture::new(move |ui| {
            MeterBridge::new("Meters", &CHANNELS[..2])
                .scale(MeterScale { range: range.clone(), steps: &[3.0, 6.0, 12.0, 24.0, 48.0], side: ScaleSide::End })
                .automation_key("meters")
                .show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(shown.get(), 400.0)));
        });
        fixture.room(vec2(300.0, 450.0));
        let narrowest = (10..=200)
            .rev()
            .map(|w| w as f32)
            .take_while(|w| {
                width.set(*w);
                fixture.frame(Vec::new());
                !fixture.tree().find_key("meters.scale").is_empty()
            })
            .last()
            .expect("a wide bridge shows its scale");
        width.set(narrowest);
        fixture.frame(Vec::new());
        let cut: Vec<&str> = fixture.texts().iter().filter(|text| text.elided).map(|text| text.text.as_str()).collect();
        assert!(cut.is_empty(), "every scale label it keeps is whole: {cut:?}");
        narrowest
    };
    assert!(narrowest(-57.0..=0.0) < narrowest(-100.0..=0.0), "two-digit labels keep the scale at a narrower width");
}

/// The ink of the painted text run whose text starts with `start`.
fn ink_of(shapes: &[Shape], start: &str) -> Option<Color32> {
    shapes.iter().find_map(|shape| match shape {
        Shape::Vec(shapes) => ink_of(shapes, start),
        Shape::Text(text) if text.galley.text().starts_with(start) => {
            let vertex = text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).map(|vertex| vertex.color).next();
            Some(text.override_text_color.or(vertex.filter(|color| *color != Color32::PLACEHOLDER)).unwrap_or(text.fallback_color))
        }
        _ => None,
    })
}

/// A true peak over the readout's danger line reads in a red ink on the panel, apart from the plain readout rows; one
/// under it reads as they do.
#[trial]
fn a_true_peak_over_its_limit_reads_red_on_the_panel() {
    let ink = |true_peak: f64| {
        let mut fixture = Fixture::new(move |ui| {
            MeterBridge::new("Meters", &CHANNELS[..2])
                .readout(LoudnessReadout { momentary: -18.0, short_term: -19.0, integrated: -20.0, true_peak, true_peak_danger: -1.0 })
                .show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(220.0, 400.0)));
        });
        fixture.room(vec2(300.0, 450.0));
        let shapes = fixture.frame_shapes();
        (ink_of(&shapes, &format!("{true_peak:.1}")).expect("the true peak is shown"), ink_of(&shapes, "-18.0").expect("the momentary row"))
    };
    let (under, plain) = ink(-2.0);
    assert_eq!(under, plain, "a true peak under the limit reads as the other rows");
    let (over, plain) = ink(-0.4);
    assert_ne!(over, plain, "a true peak over the limit stands apart");
    assert!(over.r() > over.g() && over.r() > over.b(), "and reads red: {over:?}");
}

/// In the video look nothing of a bridge overlaps at any size either: its well's inset and its centred scale numbers
/// stay inside the room, and the numbers' figures never touch.
#[trial]
fn no_part_of_a_video_bridge_overlaps_at_any_size() {
    let size = Rc::new(Cell::new(vec2(200.0, 400.0)));
    let count = Rc::new(Cell::new(2));
    let (shown_size, shown_count) = (size.clone(), count.clone());
    let mut fixture = Fixture::new(move |ui| {
        bridge(shown_count.get()).show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), shown_size.get()));
    });
    fixture.root_value(MeterLook::Video);
    fixture.room(vec2(450.0, 850.0));
    for channels in [2, 6] {
        count.set(channels);
        for w in (20..=400).step_by(19) {
            for h in (10..=800).step_by(37) {
                let room = Rect::from_min_size(pos2(20.0, 20.0), vec2(w as f32, h as f32));
                size.set(room.size());
                let shapes = fixture.frame_shapes();
                // The figures' ink: the scale's numbers stand closer than their line boxes, as production's did.
                let mut texts = Vec::new();
                ink_shapes(&shapes, &mut texts);
                let bars: Vec<_> = ["L", "R", "C", "LFE", "Ls", "Rs"]
                    .iter()
                    .take(channels)
                    .filter_map(|name| fixture.tree().find_key(&format!("meters.channel.{name}")).first().and_then(|n| fixture.tree().bounds_of(*n)))
                    .collect();
                assert_eq!(bars.len(), channels);
                for (i, a) in texts.iter().enumerate() {
                    assert!(room.expand(0.5).contains_rect(*a), "{room:?}: {a:?}");
                    for b in texts.iter().skip(i + 1).chain(bars.iter()) {
                        let overlap = a.intersect(*b);
                        assert!(overlap.width() <= 0.0 || overlap.height() <= 0.0, "{room:?}: {a:?} overlaps {b:?}");
                    }
                }
            }
        }
    }
}

/// The video look (FilmCraft's Audio Meters, as production drew them) holds the bars and the scale in one well that
/// reaches past them, and shades the good zone from a darker tone at the floor up to the good tone.
#[trial]
fn a_video_bridge_holds_bars_and_scale_in_one_well_and_shades_its_good_zone() {
    static LOUD: [ChannelLevel; 2] = [ChannelLevel { level: -6.0, peak: Some(-6.0) }; 2];
    let room = Rect::from_min_size(pos2(20.0, 20.0), vec2(120.0, 400.0));
    let mut fixture = Fixture::new(move |ui| {
        MeterBridge::new("Meters", &LOUD)
            .names(vec!["L".into(), "R".into()])
            .scale(MeterScale { range: -57.0..=0.0, steps: &[3.0, 6.0, 12.0, 24.0], side: ScaleSide::End })
            .automation_key("meters")
            .show_at(ui, room);
    });
    fixture.root_value(MeterLook::Video);
    fixture.room(vec2(300.0, 450.0)).settle();
    let shapes = fixture.frame_shapes();
    let mut painted = Vec::new();
    fills(&shapes, &mut painted);
    let tree = fixture.tree();
    let bounds = |key: &str| tree.find_key(key).first().and_then(|node| tree.bounds_of(*node)).unwrap_or_else(|| panic!("{key} shows"));
    let (left, right, scale) = (bounds("meters.channel.L"), bounds("meters.channel.R"), bounds("meters.scale"));
    let held = left.union(right).union(scale);
    let well = painted.iter().find(|(rect, _)| rect.contains_rect(held)).map(|(rect, _)| *rect).expect("one well holds the bars and the scale");
    assert!(well.min.y < left.min.y && well.min.x < left.min.x && well.max.y > left.max.y, "the well reaches past the bars: {well:?} {left:?}");
    let shades: Vec<_> = painted.iter().filter(|(rect, _)| left.contains_rect(*rect) && (rect.width() - left.width()).abs() < 0.5).collect();
    let lowest = shades.iter().max_by(|a, b| a.0.max.y.total_cmp(&b.0.max.y)).expect("the bar is filled");
    let below_warning = shades.iter().filter(|(rect, _)| rect.max.y <= lowest.0.max.y).filter(|(_, color)| color.g() > color.r()).collect::<Vec<_>>();
    let top = below_warning.iter().min_by(|a, b| a.0.min.y.total_cmp(&b.0.min.y)).expect("the good zone shows");
    let luma = |color: Color32| u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b());
    assert!(below_warning.len() > 2, "the good zone shades in steps: {below_warning:?}");
    assert!(luma(lowest.1) < luma(top.1), "the floor of the good zone is darker than its top: {:?} {:?}", lowest.1, top.1);
}

/// The video look's scale numbers stand centred on their levels and need only their figures' height apart, so a short
/// bridge keeps a denser scale than the standard look's (production's short meter read every 6 dB).
#[trial]
fn a_short_video_bridge_keeps_a_denser_scale_than_the_standard_one() {
    let step = |look: MeterLook, height: f32| {
        let mut fixture = Fixture::new(move |ui| {
            MeterBridge::new("Meters", &CHANNELS[..2])
                .scale(MeterScale { range: -57.0..=0.0, steps: &[3.0, 6.0, 12.0, 24.0], side: ScaleSide::End })
                .automation_key("meters")
                .show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(116.0, height)));
        });
        fixture.root_value(look);
        fixture.room(vec2(200.0, height + 60.0)).settle();
        let tree = fixture.tree();
        let numbers: Vec<i32> = tree
            .find_key("meters.scale")
            .first()
            .and_then(|node| tree.name_of(*node).map(str::to_owned))
            .map(|name| name.split_whitespace().filter_map(|n| n.parse().ok()).collect())
            .unwrap_or_default();
        match numbers.as_slice() {
            [a, b, ..] => a - b,
            _ => 99,
        }
    };
    let mut denser = false;
    for height in (80..=320).step_by(20) {
        let (video, standard) = (step(MeterLook::Video, height as f32), step(MeterLook::Standard, height as f32));
        assert!(video <= standard, "{height}: the video scale steps {video} dB, the standard {standard}");
        denser |= video < standard;
    }
    assert!(denser, "some short bridge keeps a denser video scale");
}

/// The fill painted at `cell` (within rounding), the last one painted there.
fn fill_at(fixture: &mut Fixture, cell: Rect) -> Option<Color32> {
    let mut painted = Vec::new();
    fills(&fixture.frame_shapes(), &mut painted);
    painted.into_iter().filter(|(rect, _)| rect.min.distance(cell.min) < 0.5 && rect.max.distance(cell.max) < 0.5).map(|(_, color)| color).next_back()
}

/// A click on the clip cell of a meter with a bound latch clears the latch, once, in the pass that took the click: the
/// frame's pass run again has no click of its own and leaves a latch set before it alone. The cell shows the latch. A
/// meter with a clip light and no latch has no clip part, and a click on its cell leaves its light as its peak sets it.
#[trial]
fn a_click_on_the_clip_cell_clears_only_a_bound_latch() {
    use craft_ui::contract::Bind;
    let latch = Rc::new(Cell::new(true));
    let cleared = Rc::new(Cell::new(0_u32));
    let rerun = Rc::new(Cell::new(true));
    let (held, count, again) = (latch.clone(), cleared.clone(), rerun.clone());
    let latched_room = Rect::from_min_size(pos2(30.0, 30.0), vec2(20.0, 200.0));
    let lamp_room = Rect::from_min_size(pos2(80.0, 30.0), vec2(20.0, 200.0));
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.get();
        LevelMeter::new("Latched", -9.0).peak(-5.0).clip_latch(Bind::bound(&mut value)).automation_key("latched").show_at(ui, latched_room);
        LevelMeter::new("Lamp", -9.0).peak(0.0).clip_light(0.0).automation_key("lamp").show_at(ui, lamp_room);
        if held.get() && !value {
            count.set(count.get() + 1);
            if again.replace(false) {
                // A new clip latches before the frame runs this pass again, which has no click of its own to clear it.
                value = true;
                ui.ctx().request_discard("the trial runs this pass again");
            }
        }
        held.set(value);
    });
    fixture.room(vec2(160.0, 260.0)).settle();
    assert!(fixture.tree().find_key("lamp.clip").is_empty(), "a clip light alone is no clip part");
    let cell = |fixture: &Fixture| {
        fixture.tree().find_key("latched.clip").first().and_then(|node| fixture.target(*node)).expect("a bound latch is a clip part")
    };
    let target = cell(&fixture);
    assert!(latched_room.contains_rect(target.rect), "the clip cell stands in its meter: {:?}", target.rect);
    fixture.click(&target);
    assert_eq!(cleared.get(), 1, "the click clears the latch in one pass");
    assert!(latch.get(), "the pass run again takes no click: the latch set before it stays set");
    let lit = fill_at(&mut fixture, target.rect).expect("the clip cell is painted");
    let second = cell(&fixture);
    fixture.click(&second);
    assert_eq!(cleared.get(), 2, "a second click clears the latch again");
    assert!(!latch.get(), "and it stays clear");
    let clear = fill_at(&mut fixture, target.rect).expect("the clip cell is painted");
    assert_ne!(lit, clear, "the cell shows the latch");
    // The lamp's cell is the top square of its bar.
    let lamp_cell = Rect::from_min_size(lamp_room.min, vec2(lamp_room.width(), lamp_room.width()));
    let lamp_before = fill_at(&mut fixture, lamp_cell).expect("the clip light is painted");
    fixture.click_at(lamp_cell.center());
    assert_eq!(fill_at(&mut fixture, lamp_cell), Some(lamp_before), "a click leaves the clip light as its peak sets it");
    assert_eq!((cleared.get(), latch.get()), (2, false), "and writes no latch");
}

/// The desk look holds every bar in one well, a hairline apart, with no scale and no names though the bridge is given
/// both, and shades its warning zone in steps as it does its good zone.
#[trial]
fn a_desk_bridge_is_one_well_of_bars_with_no_scale_or_names() {
    static LEVELS: [ChannelLevel; 2] = [ChannelLevel { level: -4.0, peak: None }; 2];
    let room = Rect::from_min_size(pos2(20.0, 20.0), vec2(160.0, 400.0));
    let shown = |look: MeterLook| {
        let mut fixture = Fixture::new(move |ui| {
            MeterBridge::new("Meters", &LEVELS)
                .names(vec!["L".into(), "R".into()])
                .scale(MeterScale { range: -57.0..=0.0, steps: &[3.0, 6.0, 12.0, 24.0], side: ScaleSide::End })
                .automation_key("meters")
                .show_at(ui, room);
        });
        fixture.root_value(look);
        fixture.room(vec2(300.0, 450.0)).settle();
        let shapes = fixture.frame_shapes();
        let mut painted = Vec::new();
        fills(&shapes, &mut painted);
        let mut texts = Vec::new();
        text_shapes(&shapes, &mut texts);
        let tree = fixture.tree();
        let bounds = |key: &str| tree.find_key(key).first().and_then(|node| tree.bounds_of(*node)).unwrap_or_else(|| panic!("{key} shows"));
        let (left, right) = (bounds("meters.channel.L"), bounds("meters.channel.R"));
        let scale = !tree.find_key("meters.scale").is_empty();
        (left, right, scale, texts, painted)
    };
    let (standard_left, standard_right, standard_scale, standard_texts, standard_painted) = shown(MeterLook::Standard);
    assert!(standard_scale && !standard_texts.is_empty(), "the standard bridge shows the scale and names it is given");
    let (left, right, scale, texts, painted) = shown(MeterLook::Desk);
    assert!(!scale, "the desk bridge has no scale node");
    assert!(texts.is_empty(), "the desk bridge paints no scale, unit or names: {texts:?}");
    let bars = left.union(right);
    assert!(painted.iter().any(|(rect, _)| rect.contains_rect(bars) && room.contains_rect(*rect)), "one well in the room holds both bars");
    let gap = right.left() - left.right();
    assert!(gap > 0.0, "the bars stand apart: {gap}");
    assert!(gap < standard_right.left() - standard_left.right(), "the desk bars stand closer than the standard ones: {gap}");
    // −12 dB, where the warning zone starts, on a bar over −57…0.
    let warn_y = left.max.y - left.height() * 45.0 / 57.0;
    let warning: Vec<Color32> = painted
        .iter()
        .filter(|(rect, _)| left.contains_rect(*rect) && (rect.width() - left.width()).abs() < 0.5 && rect.max.y <= warn_y + 0.5)
        .map(|(_, color)| *color)
        .collect();
    assert!(warning.len() > 1 && warning.windows(2).any(|pair| pair[0] != pair[1]), "the warning zone shades in steps: {warning:?}");
    // LoopCraft's K35: the desk meter is the accent's, not the status tones a standard meter fills in.
    let zone_fills = |painted: &[(Rect, Color32)], bar: Rect| -> Vec<Color32> {
        painted
            .iter()
            .filter(|(rect, _)| bar.contains_rect(*rect) && (rect.width() - bar.width()).abs() < 0.5 && rect.height() < bar.height() - 0.5)
            .map(|(_, color)| *color)
            .collect()
    };
    let (desk, standard) = (zone_fills(&painted, left), zone_fills(&standard_painted, standard_left));
    assert!(!standard.is_empty() && !desk.is_empty(), "both bars fill zones");
    assert!(desk.iter().all(|color| !standard.contains(color)), "the desk zones {desk:?} take none of the standard tones {standard:?}");
}

/// Every painted zone, including the shaded floor, must stand out from the empty track.
#[trial]
fn meter_zones_contrast_with_the_well() {
    use craft_theme::variant::{Emphasis, Tone};
    use craft_theme::{Contrast, Mode, Rgba, Variant, contrast_ratio, ensure_contrast, non_text_contrast_min};

    let room = Rect::from_min_size(pos2(20.0, 20.0), vec2(20.0, 400.0));
    let mut failures = Vec::new();
    // Change environments on the same context to exercise style cache invalidation.
    let mut fixture = Fixture::new(move |ui| {
        LevelMeter::new("Level", 0.0).show_at(ui, room);
    });
    for theme in craft_theme::builtins() {
        for mode in [Mode::Light, Mode::Dark] {
            for contrast in [Contrast::Standard, Contrast::High] {
                let tokens = craft_ui::testing::style::tokens_named(theme.id.as_str().trim_start_matches("craft."), mode, contrast);
                let expected = [Tone::Good, Tone::Warn, Tone::Bad].map(|tone| {
                    let solid = Variant::look(Emphasis::Solid, tone).resolve(tokens.tokens()).fill.rest;
                    ensure_contrast(solid, tokens.tokens().color.surface.sunken, non_text_contrast_min(contrast))
                });
                for look in [MeterLook::Standard, MeterLook::Video] {
                    fixture.root_value(look);
                    fixture.room(vec2(120.0, 450.0)).theme_id(theme.id.clone()).theme(mode, contrast).settle();
                    let mut painted = Vec::new();
                    fills(&fixture.frame_shapes(), &mut painted);
                    // The well is painted first; the zones stand inside its edge.
                    let &(well_rect, well) = painted.iter().find(|(rect, _)| room.contains_rect(*rect)).expect("empty track");
                    let inside = inside_well(theme.id.as_str().trim_start_matches("craft."), room);
                    let zones: Vec<_> = painted
                        .iter()
                        .filter(|(r, _)| inside.contains_rect(*r) && *r != well_rect && r.width() == inside.width())
                        .map(|(_, fill)| Rgba::from(*fill))
                        .collect();
                    assert_eq!(zones.len(), if look == MeterLook::Video { 34 } else { 3 });
                    // The video gradient ends at the same good tone. Already passing tones stay exact.
                    assert_eq!(&zones[zones.len() - 3..], &expected, "{} {mode:?} {contrast:?} {look:?}", theme.id.as_str());
                    for fill in zones {
                        let ratio = contrast_ratio(fill, Rgba::from(well));
                        if ratio < non_text_contrast_min(contrast) {
                            failures.push(format!("{} {mode:?} {contrast:?} {look:?} {fill:?} on {well:?} {ratio:.2}", theme.id.as_str()));
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} failing fills: {:?}", failures.len(), &failures[..failures.len().min(5)]);
}

/// Zone boundaries stay readable without hue, even if the good and warning
/// colours look the same. The longer notch starts the danger zone.
#[trial]
fn meter_marks_zone_changes_without_relying_on_colour() {
    use craft_behavior::Axis;
    for axis in [Axis::X, Axis::Y] {
        let size = if axis == Axis::X { vec2(300., 24.) } else { vec2(24., 300.) };
        let room = Rect::from_min_size(pos2(20., 20.), size);
        let mut fixture = Fixture::new(move |ui| {
            LevelMeter::new("Level", 0.).axis(axis).show_at(ui, room);
        });
        fixture.room(vec2(360., 360.)).settle();
        let mut painted = Vec::new();
        fills(&fixture.frame_shapes(), &mut painted);
        // The well is painted first; the bars and their notches stand inside its edge.
        let &(well_rect, well) = painted.iter().find(|(rect, _)| room.contains_rect(*rect)).expect("the well");
        let inside = inside_well("artcraft", room);
        let ticks: Vec<_> =
            painted.iter().filter(|(rect, ink)| *ink == well && *rect != well_rect && room.contains_rect(*rect)).map(|(r, _)| *r).collect();
        assert_eq!(ticks.len(), 2);
        let cross = |r: Rect| if axis == Axis::X { r.height() } else { r.width() };
        assert!(cross(ticks[0]) < cross(ticks[1]) && cross(ticks[1]) < cross(room));
        let length = if axis == Axis::X { inside.width() } else { inside.height() };
        for (tick, fraction) in ticks.iter().zip([0.8, 0.95]) {
            let at = if axis == Axis::X { tick.left() - inside.left() } else { inside.bottom() - tick.bottom() };
            assert!((at - length * fraction).abs() < 0.01, "a notch at {fraction} of the bar: {at} of {length}");
        }
    }
}

#[trial]
fn disabled_video_keeps_the_original_shading() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::runtime::env::Env;
    let room = Rect::from_min_size(pos2(20., 20.), vec2(20., 400.));
    let shadow = Rc::new(Cell::new(Color32::TRANSPARENT));
    let capture = shadow.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, _] = Env::of(ui).tokens.tokens().color.surface.shadow.0;
        capture.set(Color32::from_rgb(r, g, b));
        LevelMeter::new("Level", 0.).enabled(false).show_at(ui, room);
    });
    fixture.room(vec2(120., 450.)).theme(Mode::Dark, Contrast::High);
    fixture.root_value(MeterLook::Video);
    fixture.settle();
    let mut painted = Vec::new();
    fills(&fixture.frame_shapes(), &mut painted);
    let bars: Vec<_> = painted.iter().filter(|(r, _)| room.contains_rect(*r) && *r != room).map(|(_, c)| *c).collect();
    assert_eq!(bars.len(), 34);
    let top = bars[31];
    assert_eq!(bars[0], top.lerp_to_gamma(shadow.get(), 0.28).lerp_to_gamma(top, 1. / 32.));
}

#[trial]
fn the_meter_bridge_hint_reaches_each_channel() {
    let mut fixture = Fixture::new(|ui| {
        bridge(2).tooltip("Output level in dB").show_at(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(220.0, 400.0)));
    });
    fixture.room(vec2(300.0, 450.0)).settle();
    let tree = fixture.tree();
    for key in ["meters.channel.L", "meters.channel.R"] {
        let node = tree.find_key(key).first().copied().expect("channel meter");
        assert!(tree.hinted(node), "{key} should have the bridge hint");
    }
}
