//! The histogram: how tall the bins are drawn, how overlapping channels combine, the selection band and what the
//! plot reports for the pointer, the keys and the stale mark.

use std::cell::RefCell;

use craft_imaging::ui::histogram::paint::{HistogramInks, PlotOrientation, outline_shapes, plot_shapes, rgb_heights, rgb_mesh, tone_heights};
use craft_imaging::ui::histogram::{Blend, ChannelColor, Histogram, HistogramAxis, HistogramData, HistogramLook, HistogramScale, LevelRange};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::Env;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, Frames, pointer, trial};
use egui::{Color32, Mesh, Pos2, Rect, Shape, Ui, Vec2, pos2};

const PLOT: Vec2 = Vec2::new(256.0, 100.0);
const TOLERANCE: f32 = 1e-5;

fn rect() -> Rect {
    Rect::from_min_size(pos2(10.0, 20.0), PLOT)
}

fn flat(n: usize, v: f32) -> Vec<f32> {
    vec![v; n]
}

/// The colour of the mesh's triangle containing `point`.
fn color_at(mesh: &Mesh, point: Pos2) -> Option<Color32> {
    mesh.indices.as_chunks::<3>().0.iter().find_map(|t| {
        let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[t[i] as usize].pos);
        let cross = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;
        if cross(b - a, c - a).abs() < 1e-5 {
            return None;
        }
        let sides = [cross(b - a, point - a), cross(c - b, point - b), cross(a - c, point - c)];
        (sides.iter().all(|&s| s >= -1e-5) || sides.iter().all(|&s| s <= 1e-5)).then_some(mesh.vertices[t[0] as usize].color)
    })
}

#[trial]
fn a_narrow_bordered_histogram_shows_both_endpoint_peaks() {
    let mut counts = [0_u32; 256];
    counts[0] = 5_000;
    counts[255] = 5_000;
    let data = HistogramData::tone(&counts, ChannelColor::Neutral);
    let mut frames = Frames::new();
    let rect = Rect::from_min_size(pos2(10.0, 20.0), Vec2::new(228.0, 96.0));
    let shapes = frames.frame_shapes(|ui| {
        Histogram::new("Histogram", &data).bordered().show_at(ui, rect);
    });
    let mesh = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(mesh),
            _ => None,
        })
        .max_by_key(|mesh| mesh.vertices.len())
        .expect("histogram mesh");
    // The frame covers the outer pixel on either side. Sample the first unoccluded column on each side
    // half way down, where a peak is visible but the empty middle of the histogram has no ink.
    let y = rect.center().y;
    for x in [rect.left() + 1.5, rect.right() - 1.5] {
        assert!(color_at(mesh, pos2(x, y)).is_some(), "endpoint peak has no ink at x={x}");
    }
    assert!(color_at(mesh, rect.center()).is_none(), "the empty middle has no ink");
}

#[trial]
fn the_typical_scale_runs_spikes_off_the_top() {
    let mut bins = flat(256, 100.0);
    bins[128] = 100_000.0;
    let heights = tone_heights(&bins, HistogramScale::Typical);
    assert!((heights[50] - 100.0 / 150.0).abs() < TOLERANCE, "{}", heights[50]);
    assert_eq!(heights[128], 1.0);
    assert!(tone_heights(&bins, HistogramScale::Peak)[50] < 0.01, "Peak keeps the spike on the plot");
    let mut channel = flat(256, 100.0);
    channel[100] = 50_000.0;
    let rgb = rgb_heights(&[channel.clone(), channel.clone(), channel], HistogramScale::Typical);
    assert!((rgb[0][30] - 2.0 / 3.0).abs() < 0.01 && rgb[0][100] == 1.0, "{}", rgb[0][30]);
}

#[trial]
fn isolated_spikes_do_not_flatten_levels() {
    let mut bins = flat(256, 100.0);
    bins[..5].fill(100_000.0);
    let heights = tone_heights(&bins, HistogramScale::ClipSpikes);
    assert!(heights[50] > 0.25);
    assert!(heights[..5].iter().all(|&height| height == 1.0));
    bins[5] = 100_000.0;
    assert!(tone_heights(&bins, HistogramScale::ClipSpikes)[50] < 0.01, "six tall bins count as the peak");
}

#[trial]
fn sparse_levels_histograms_keep_the_peak_scale() {
    let mut bins = flat(256, 0.0);
    assert_eq!(tone_heights(&bins, HistogramScale::ClipSpikes), bins);
    bins[10] = 5.0;
    bins[20] = 7.0;
    bins[30] = 1_000.0;
    let heights = tone_heights(&bins, HistogramScale::ClipSpikes);
    assert_eq!(heights, tone_heights(&bins, HistogramScale::Peak));
    assert!(heights[10] < 0.01);
}

#[trial]
fn six_unequal_bins_keep_the_peak_scale() {
    let mut bins = flat(256, 0.0);
    bins[..5].fill(1_000.0);
    bins[5] = 1.0;
    let sparse = tone_heights(&bins, HistogramScale::ClipSpikes);
    assert_eq!(sparse, tone_heights(&bins, HistogramScale::Peak));
    assert!(sparse[5] < 0.01, "a single sample remains short at the six-bin boundary");
    bins[6] = 1.0;
    let denser = tone_heights(&bins, HistogramScale::ClipSpikes);
    assert!(denser[5] > 0.25, "seven occupied bins use the sixth-ranked count");
}

#[trial]
fn channels_outline_and_ribbon_both_keep_the_peak_scale_with_clip_spikes() {
    let mut counts = vec![100_u32; 256];
    counts[128] = 100_000;
    let bins: Vec<f32> = counts.iter().map(|&count| count as f32).collect();
    let channels = [(&counts[..], ChannelColor::Red)];
    let peak = HistogramData::channels(&channels).scale(HistogramScale::Peak);
    let clipped = HistogramData::channels(&channels).scale(HistogramScale::ClipSpikes);
    assert_ne!(tone_heights(&bins, HistogramScale::Peak), tone_heights(&bins, HistogramScale::ClipSpikes));

    let rect = rect();
    Frames::new().idle(1, |ui: &mut Ui| {
        let env = Env::of(ui);
        let inks = HistogramInks::new(&StyleCx::of_env(ui.ctx(), &env));
        assert_eq!(
            outline_shapes(rect, &clipped, &bins, ChannelColor::Red, &inks, HistogramAxis::LevelsAcross),
            outline_shapes(rect, &peak, &bins, ChannelColor::Red, &inks, HistogramAxis::LevelsAcross),
        );
        assert_eq!(
            plot_shapes(rect, &clipped, HistogramLook::Rgb, &inks, PlotOrientation::default()),
            plot_shapes(rect, &peak, HistogramLook::Rgb, &inks, PlotOrientation::default())
        );
    });
}

#[trial]
fn crossing_channels_keep_the_overlap_colour_under_both() {
    let rect = rect();
    let colors = [Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 255, 0), Color32::from_rgb(0, 0, 255)];
    let mesh = rgb_mesh(rect, &[vec![0.9, 0.9, 0.1, 0.1], vec![0.1, 0.1, 0.9, 0.9], flat(4, 0.0)], &colors, Blend::Add, HistogramAxis::LevelsAcross);
    for x in [0.1, 0.3, 0.5, 0.7, 0.9] {
        let point = pos2(rect.left() + x * rect.width(), rect.bottom() - 0.05 * rect.height());
        assert_eq!(color_at(&mesh, point), Some(Color32::from_rgb(255, 255, 0)), "x = {x}");
    }
}

#[trial]
fn levels_up_runs_the_bins_bottom_to_top_with_counts_to_the_right() {
    for axis in [HistogramAxis::LevelsAcross, HistogramAxis::LevelsUp] {
        let mut fixture = Fixture::new(move |ui| {
            let data = HistogramData::tone(&[1_u32, 1, 10, 10], ChannelColor::Red);
            Histogram::new("Histogram", &data).axis(axis).show(ui);
        });
        fixture.settle();
        let rect = fixture.by_label("Histogram").expect("histogram").rect;
        let shapes = fixture.frame_shapes();
        let mesh = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Mesh(mesh) => Some(mesh),
                _ => None,
            })
            .max_by_key(|mesh| mesh.vertices.len())
            .expect("histogram mesh");
        let reach = |fraction: f32| {
            let coordinate = match axis {
                HistogramAxis::LevelsAcross => rect.left() + fraction * rect.width(),
                HistogramAxis::LevelsUp => rect.bottom() - fraction * rect.height(),
            };
            mesh.vertices
                .iter()
                .filter_map(|vertex| {
                    let (along, count) = match axis {
                        HistogramAxis::LevelsAcross => (vertex.pos.x, rect.bottom() - vertex.pos.y),
                        HistogramAxis::LevelsUp => (vertex.pos.y, vertex.pos.x - rect.left()),
                    };
                    ((along - coordinate).abs() < 0.1).then_some(count)
                })
                .fold(0.0f32, f32::max)
        };
        assert!(reach(0.875) > reach(0.125), "larger counts extend further along the count axis");
    }
}

/// A drag over the plot selects the whole bins under its two ends, whichever way it runs, and a click on a plot that
/// shows a selection clears it.
#[trial]
fn a_drag_selects_a_level_range_and_a_click_clears_it() {
    // Few bins, so each slot is many points wide and a drag's ends lie inside slots, not on their edges.
    let bins = 16;
    let counts = vec![1u32; bins];
    let data = HistogramData::tone(counts.as_slice(), ChannelColor::Neutral);
    let rect = rect();
    let selection = RefCell::new(None::<LevelRange>);
    let mut show = |ui: &mut Ui| {
        let _ = Histogram::new("Histogram", &data).selection(Bind::bound(&mut *selection.borrow_mut())).show_at(ui, rect);
    };
    let slot = |x: f32| ((x - rect.left()) / rect.width() * bins as f32).floor();
    let (low, high) = (rect.left() + 0.2 * rect.width(), rect.left() + 0.7 * rect.width());
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    for (from, to) in [(low, high), (high, low)] {
        pointer::drag(&mut frames, pos2(from, rect.center().y), Vec2::new(to - from, 0.0), &mut show);
        let selected = *selection.borrow();
        assert_eq!(selected, Some(LevelRange::new(slot(low), slot(high))), "the drag from {from} to {to} selects the whole bins under its ends");
    }
    pointer::click(&mut frames, rect.center(), &mut show);
    assert_eq!(*selection.borrow(), None, "a click clears the selection the plot shows");
}

#[trial]
fn shrinking_a_bordered_plot_during_a_drag_keeps_the_keyboard_usable() {
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    use std::rc::Rc;

    let bounds = Rc::new(Cell::new(rect()));
    let initial = Some(LevelRange::new(2.0, 5.0));
    let selection = Rc::new(RefCell::new(initial));
    let (area, shown) = (Rc::clone(&bounds), Rc::clone(&selection));
    let mut fixture = Fixture::new(move |ui| {
        let data = HistogramData::tone(&[1_u32; 16], ChannelColor::Neutral);
        Histogram::new("Histogram", &data).bordered().selection(Bind::bound(&mut *shown.borrow_mut())).show_at(ui, area.get());
    });
    fixture.settle();
    let from = rect().center();
    let to = from + Vec2::new(60.0, 0.0);
    fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]).frame(vec![pointer::moved(to)]);
    bounds.set(Rect::from_min_size(rect().min, Vec2::new(1.0, PLOT.y)));
    fixture.frame(vec![pointer::release(to)]);
    bounds.set(rect());
    fixture.settle();
    assert_eq!(*selection.borrow(), initial, "a collapsed plot cancels the drag");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(*selection.borrow(), Some(LevelRange::new(2.0, 6.0)));
}
