//! The readout: values beside the pointer during a canvas gesture ("W 120 px", "Angle 15 deg").

use super::words::CanvasWords;
use crate::contract::ghost::{ReadoutCorner, ReadoutLead};
use crate::contract::{CxCore, ghost};
use crate::runtime::env::{Env, EnvValue, Label, Units};
use egui::{Context, Pos2};

/// The one Show Transformation Values gate: while it holds `false` in the root env, [`readout`] and the tool host's
/// paint of a tool's readout rows paint nothing. [`hud`] is never gated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, crate::contract::MemoProps)]
pub struct ShowReadouts(pub bool);

impl EnvValue for ShowReadouts {
    fn root() -> Self {
        ShowReadouts(true)
    }
}

/// Paints rows of a label and a value beside the pointer at `at` ([`ghost::readout_at`]), at the root env's
/// [`ReadoutCorner`], in the env of `cx`'s region, for this pass only: a gesture calls it each pass it runs. The readout
/// takes no input. No rows paint nothing.
pub fn readout(cx: &CxCore<'_>, at: Pos2, rows: &[(Label, String)]) {
    if !shown(&cx.ctx) {
        return;
    }
    ghost::readout_at(&cx.ctx, &cx.env, at, rows, corner(&cx.ctx));
}

/// [`readout`] for rows that start with a label or an icon ([`ghost::readout_rows_at`]).
pub fn readout_rows(cx: &CxCore<'_>, at: Pos2, rows: &[(ReadoutLead, String)]) {
    if !shown(&cx.ctx) {
        return;
    }
    ghost::readout_rows_at(&cx.ctx, &cx.env, at, rows, corner(&cx.ctx));
}

/// The root env's [`ReadoutCorner`]: where the value readouts the Show Transformation Values gate lets paint sit from
/// the pointer, shared by [`readout`] and the tool host. [`hud`] keeps [`ReadoutCorner::Beside`].
pub(super) fn corner(ctx: &Context) -> ReadoutCorner {
    Env::of_root(ctx).view().get::<ReadoutCorner>()
}

/// Whether the root env's [`ShowReadouts`] lets value readouts paint: the one reading of the gate, shared by [`readout`]
/// and the tool host.
pub(super) fn shown(ctx: &Context) -> bool {
    Env::of_root(ctx).view().get::<ShowReadouts>().0
}

/// The canvas's one angle readout row ("Angle:" and the degrees), shared by the crop overlay and the Rotate View tool.
pub(crate) fn angle_row(words: &CanvasWords, units: &Units, degrees: f64) -> Vec<(Label, String)> {
    let number = units.number_ungrouped(degrees, 1..=1);
    vec![(Label::from(words.crop_angle.as_str().to_owned()), format!("{number}°"))]
}

/// [`readout`] that the Show Transformation Values gate ([`ShowReadouts`]) never silences: brush size readouts.
pub fn hud(cx: &CxCore<'_>, at: Pos2, rows: &[(Label, String)]) {
    ghost::readout(&cx.ctx, &cx.env, at, rows);
}
