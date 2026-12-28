//! The histogram: how tall the bins are drawn, how overlapping channels combine, the selection band and what the
//! plot reports for the pointer, the keys and the stale mark.

use std::cell::RefCell;

use craft_imaging::ui::histogram::paint::{HistogramInks, PlotOrientation, outline_shapes, plot_shapes, rgb_heights, rgb_mesh, tone_heights};
use craft_imaging::ui::histogram::{Blend, ChannelColor, Histogram, HistogramAxis, HistogramData, HistogramLook, HistogramScale, LevelRange};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::Env;
use craft_ui::style::{DataChannel, StyleCx};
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
    let channels = [(&counts[..], ChannelColor::Channel(DataChannel::Red))];
    let peak = HistogramData::channels(&channels).scale(HistogramScale::Peak);
    let clipped = HistogramData::channels(&channels).scale(HistogramScale::ClipSpikes);
    assert_ne!(tone_heights(&bins, HistogramScale::Peak), tone_heights(&bins, HistogramScale::ClipSpikes));

    let rect = rect();
    Frames::new().idle(1, |ui: &mut Ui| {
        let env = Env::of(ui);
        let inks = HistogramInks::new(&StyleCx::of_env(ui.ctx(), &env));
        assert_eq!(
            outline_shapes(rect, &clipped, &bins, ChannelColor::Channel(DataChannel::Red), &inks, HistogramAxis::LevelsAcross),
            outline_shapes(rect, &peak, &bins, ChannelColor::Channel(DataChannel::Red), &inks, HistogramAxis::LevelsAcross),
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
            let data = HistogramData::tone(&[1_u32, 1, 10, 10], ChannelColor::Channel(DataChannel::Red));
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
    let data = HistogramData::tone(counts.as_slice(), ChannelColor::Channel(DataChannel::Luma));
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

// storytold/photocraft#26666: a bar look gives the first and the last level a whole slot each, where the area look
// gives each of them half a slot before it slopes to its neighbour.
#[trial]
fn the_bar_look_draws_the_first_and_last_bins_as_wide_as_any_other() {
    let rect = rect();
    let mut counts = [0u32; 256];
    (counts[0], counts[100], counts[255]) = (50, 50, 50);
    let data = HistogramData::tone(&counts, ChannelColor::Channel(DataChannel::Luma));
    let slot = rect.width() / 256.0;
    // Just under the top of the bars, a tenth of a slot inside each edge of the slots of levels 0, 100 and 255.
    let y = rect.bottom() - 0.9 * tone_heights(&counts.map(|count| count as f32), HistogramScale::Peak)[0] * rect.height();
    let edges = |level: f32| [pos2(rect.left() + (level + 0.1) * slot, y), pos2(rect.left() + (level + 0.9) * slot, y)];
    Frames::new().idle(1, |ui: &mut Ui| {
        let env = Env::of(ui);
        let inks = HistogramInks::new(&StyleCx::of_env(ui.ctx(), &env));
        let mesh_of = |look: HistogramLook| match plot_shapes(rect, &data, look, &inks, PlotOrientation::default()).as_slice() {
            [Shape::Mesh(mesh)] => Mesh::clone(mesh),
            other => panic!("the plot is one mesh: {other:?}"),
        };
        let bars = mesh_of(HistogramLook::Bars);
        for level in [0.0, 100.0, 255.0] {
            for point in edges(level) {
                assert!(color_at(&bars, point).is_some(), "the bar of level {level} fills its slot at {point:?}");
            }
        }
        for outside in [edges(1.0)[0], edges(99.0)[1], edges(101.0)[0], edges(254.0)[1]] {
            assert!(color_at(&bars, outside).is_none(), "an empty level beside a bar stays empty at {outside:?}");
        }
        let area = mesh_of(HistogramLook::Tone);
        assert!(color_at(&area, edges(0.0)[1]).is_none() && color_at(&area, edges(255.0)[0]).is_none(), "the area look slopes inside the end slots");
    });
}

// The full scale stands the tallest bin at the top of the plot; the peak scale leaves it short of the top.
#[trial]
fn the_full_scale_stands_the_tallest_bin_at_the_top() {
    let mut bins = flat(256, 10.0);
    bins[255] = 400.0;
    let full = tone_heights(&bins, HistogramScale::Full);
    let peak = tone_heights(&bins, HistogramScale::Peak);
    assert_eq!(full[255], 1.0, "the tallest bin reaches the top");
    assert!(peak[255] < full[255], "the peak scale keeps headroom over the tallest bin: {}", peak[255]);
    assert!(full[10] > peak[10] && full[10] < full[255], "the other bins keep their proportion: {} of {}", full[10], full[255]);
    let rgb = rgb_heights(&[bins.clone(), flat(256, 5.0), flat(256, 5.0)], HistogramScale::Full);
    assert_eq!(rgb[0][100], 1.0, "ribbons stand their tallest interior bin at the top");
}
