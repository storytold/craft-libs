//! A curve graph in a channel view: the tint of the histogram behind the curve and the ends of the tone bars.

use craft_imaging::ui::ChannelColor;
use craft_imaging::ui::curve::{Curve, CurveChannel, CurveGraph};
use craft_imaging::ui::histogram::HistogramData;
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::style::{DataChannel, rgba_color};
use craft_ui::testing::{Fixture, style, trial};
use egui::{Color32, Shape, vec2};

/// The vertex colours of every mesh in `shape`: the histogram and the tone bars.
fn mesh_colors(shape: Shape, out: &mut Vec<Color32>) {
    match shape {
        Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| mesh_colors(shape, out)),
        Shape::Mesh(mesh) => out.extend(mesh.vertices.iter().map(|vertex| vertex.color)),
        _ => {}
    }
}

/// The mesh colours of a graph with a histogram in the view of `channel`, in Studio's dark theme.
fn painted(channel: DataChannel) -> Vec<Color32> {
    let theme = craft_theme::ThemeId::parse("craft.studio").expect("a built-in theme");
    let channels = [CurveChannel::new("Channel", ChannelColor::Channel(channel))];
    let histogram = HistogramData::tone(&[1_u32, 4, 9, 2], ChannelColor::Channel(channel));
    let mut fixture = Fixture::new(move |ui| {
        let mut value = Curve::smooth(vec![[0.0, 0.0], [255.0, 255.0]]);
        CurveGraph::new("Curve", Bind::bound(&mut value)).channels(&channels).histogram(&histogram).show(ui);
    });
    fixture.theme_id(theme).theme(Mode::Dark, Contrast::Standard).room(vec2(400.0, 400.0));
    fixture.settle().record_paint();
    fixture.frame(Vec::new());
    let mut colors = Vec::new();
    for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
        mesh_colors(clipped.shape, &mut colors);
    }
    colors
}

#[trial]
fn only_a_red_green_or_blue_view_tints_the_histogram_and_its_tone_bars_end_in_white() {
    let tokens = style::themes_at(Contrast::Standard)
        .into_iter()
        .find_map(|(name, tokens)| (name == "studio.dark").then_some(tokens))
        .expect("Studio's dark tokens");
    let data = tokens.color.data;
    let gray = rgba_color(tokens.color.text.muted.with_alpha(0x80));
    for (channel, token) in [(DataChannel::Red, data.red), (DataChannel::Green, data.green), (DataChannel::Blue, data.blue)] {
        let (color, colors) = (rgba_color(token), painted(channel));
        assert!(colors.contains(&color.gamma_multiply(f32::from(0x80_u8) / 255.0)), "{channel:?}: the histogram is tinted in the channel's colour");
        assert!(!colors.contains(&gray), "{channel:?}: the histogram is not gray");
        assert!(colors.contains(&Color32::WHITE), "{channel:?}: the tone bars end in white");
        assert!(!colors.contains(&color), "{channel:?}: no tone bar ends in the channel's colour");
    }
    for (channel, end) in [(DataChannel::Luma, Color32::WHITE), (DataChannel::Cyan, rgba_color(data.cyan))] {
        let colors = painted(channel);
        assert!(colors.contains(&gray), "{channel:?}: the histogram stays gray");
        assert!(colors.contains(&end), "{channel:?}: the tone bars keep their light end");
    }
}
