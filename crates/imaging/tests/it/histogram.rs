//! The histogram: how tall the bins are drawn, how overlapping channels combine, the selection band and what the
//! plot reports for the pointer, the keys and the stale mark.

use craft_imaging::ui::histogram::paint::{rgb_heights, rgb_mesh, tone_heights};
use craft_imaging::ui::histogram::{Blend, ChannelColor, Histogram, HistogramAxis, HistogramData, HistogramScale};
use craft_ui::contract::Show as _;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Mesh, Pos2, Rect, Shape, Vec2, pos2};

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
                _ => unreachable!(),
            };
            mesh.vertices
                .iter()
                .filter_map(|vertex| {
                    let (along, count) = match axis {
                        HistogramAxis::LevelsAcross => (vertex.pos.x, rect.bottom() - vertex.pos.y),
                        HistogramAxis::LevelsUp => (vertex.pos.y, vertex.pos.x - rect.left()),
                        _ => unreachable!(),
                    };
                    ((along - coordinate).abs() < 0.1).then_some(count)
                })
                .fold(0.0f32, f32::max)
        };
        assert!(reach(0.875) > reach(0.125), "larger counts extend further along the count axis");
    }
}
