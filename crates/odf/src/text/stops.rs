//! Gradients of more than two colours. ODF 1.3's `draw:gradient` (§16.40) has two; LibreOffice
//! adds a `loext:gradient-stop` in it for each colour, with its `svg:offset` (0 to 1) from the
//! start colour's side, and keeps the first and last as the start and end colour for programs
//! that don't know them. Where the stops go was measured on LibreOffice 24.2's drawing.

use super::strokes::gradient_def;
use super::xml::{Attrs, get};
use craft_flow::parse_color;
use craft_wordmodel::fill::{Fill, Gradient, GradientKind};
use craft_wordmodel::wordart::{GradStop, MAX_STOPS};
use std::sync::Arc;

/// The stops of the `draw:gradient` being read.
#[derive(Default)]
pub(super) struct Reading {
    /// The gradient's name (`draw:name`).
    name: String,
    /// Its `draw:style`: an axial one runs from its middle to both sides, and those with a centre
    /// from their edge inwards.
    axial: bool,
    centred: bool,
    /// How much of its start side (an axial one's outer sides) stays plain, percent.
    border: f32,
    /// Offset (0–1) and colour.
    stops: Vec<(f32, craft_wordmodel::props::Rgb)>,
}

impl Reading {
    /// A gradient with attributes `a` starts.
    pub(super) fn start(a: &Attrs) -> Reading {
        let style = get(a, "draw:style").map(str::trim).unwrap_or_default();
        let border = get(a, "draw:border").and_then(|b| b.trim().strip_suffix('%')?.trim().parse::<f32>().ok()).filter(|b| b.is_finite());
        Reading {
            name: get(a, "draw:name").unwrap_or_default().to_string(),
            axial: style == "axial",
            centred: matches!(style, "radial" | "ellipsoid" | "square" | "rectangular"),
            border: border.unwrap_or(0.0).clamp(0.0, 100.0),
            stops: Vec::new(),
        }
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// Its next stop, with attributes `a`: `fill` (the gradient of its start and end colour) gets
    /// the stops there are so far, unless these are only those two colours.
    pub(super) fn stop(&mut self, a: &Attrs, fill: &mut Fill) {
        let offset = get(a, "svg:offset").and_then(|o| o.trim().parse::<f32>().ok()).filter(|o| o.is_finite());
        let Some((offset, color)) = offset.zip(get(a, "loext:color-value").and_then(parse_color)) else { return };
        // More than WordCraft keeps (an axial one has each on both sides): the last one stays the
        // end colour.
        let most = if self.axial { MAX_STOPS / 2 } else { MAX_STOPS };
        self.stops.truncate(most - 1);
        self.stops.push((offset.clamp(0.0, 1.0), color));
        let plain = self.stops.len() < 2 || (self.stops.len() == 2 && self.stops.iter().map(|s| s.0).eq([0.0, 1.0]));
        if plain {
            return;
        }
        if let Fill::Gradient(g) = fill {
            Arc::make_mut(g).stops = self.placed();
        }
    }

    /// The stops along the gradient as WordCraft has it, in order.
    fn placed(&self) -> Vec<GradStop> {
        let room = 100.0 - self.border;
        let stop = |pos: f32, color| GradStop { pos, color, transparency: 0.0 };
        if self.axial {
            let side = |sign: f32| self.stops.iter().map(move |(o, c)| stop(50.0 + sign * o * room / 2.0, *c));
            // The start colour, in the middle, once.
            let shared = usize::from(self.stops.first().is_some_and(|s| s.0 == 0.0));
            side(-1.0).rev().chain(side(1.0).skip(shared)).collect()
        } else if self.centred {
            self.stops.iter().rev().map(|(o, c)| stop(room - o * room, *c)).collect()
        } else {
            self.stops.iter().map(|(o, c)| stop(self.border + o * room, *c)).collect()
        }
    }
}

/// The `draw:gradient` named `name` for `g` when it needs more than ODF's two colours; `None` when
/// two will do ([`gradient_def`]).
pub(super) fn many_colors_def(name: &str, g: &Gradient) -> Option<String> {
    // The colours in turn, each with where it starts and ends.
    let mut runs: Vec<(craft_wordmodel::props::Rgb, f32, f32)> = Vec::new();
    for s in g.stops.iter().filter(|s| s.pos.is_finite()) {
        match runs.last_mut() {
            Some(run) if run.0 == s.color => run.2 = s.pos,
            _ => runs.push((s.color, s.pos, s.pos)),
        }
    }
    let linear = matches!(g.kind, GradientKind::Linear { .. });
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let two_will_do = match runs[..] {
        [] | [_] => true,
        // From one end to the other: neither colour stays plain.
        [a, b] => near(a.2, 0.0) && near(b.1, 100.0),
        // Out from the middle and back: an axial one.
        [a, mid, b] => linear && a.0 == b.0 && g.stops.len() == 3 && near(a.2, 0.0) && near(mid.1, 50.0) && near(b.1, 100.0),
        _ => false,
    };
    if two_will_do {
        return None;
    }
    let (mut first, mut last) = (*g.stops.first()?, *g.stops.last()?);
    (first.pos, last.pos) = (0.0, 100.0);
    let two = gradient_def(name, &Gradient { stops: vec![first, last], ..g.clone() })?;
    let mut def = format!("{}>", two.strip_suffix("/>")?);
    let mut push = |pos: f32, s: &GradStop| {
        let offset = (pos.clamp(0.0, 100.0) * 100.0).round() / 10_000.0;
        let color = s.color.hex().to_ascii_lowercase();
        def.push_str(&format!("<loext:gradient-stop svg:offset=\"{offset}\" loext:color-type=\"rgb\" loext:color-value=\"#{color}\"/>"));
    };
    let stops = g.stops.iter().filter(|s| s.pos.is_finite());
    if linear {
        stops.for_each(|s| push(s.pos, s));
    } else {
        // From the edge, where the start colour is.
        stops.rev().for_each(|s| push(100.0 - s.pos, s));
    }
    def.push_str("</draw:gradient>");
    Some(def)
}
