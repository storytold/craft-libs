//! QuickDraw's transfer modes, played on the pixels a record draws, by *Imaging With QuickDraw*,
//! chapter 3 (pattern modes) and chapter 4 (Boolean modes with color pixels, arithmetic modes and
//! highlighting).
//!
//! A mode that depends only on the source becomes pixels: a color where it paints, clear where it
//! leaves the destination alone. A mode that reads the destination becomes pixels and a [`Blend`].

/// How an item mixes with what is drawn below it, channel by channel on RGB values from 0 to 1:
/// `s` is the item's color and `d` what is below. The item's alpha weighs the result as usual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Blend {
    /// `min(s, d)`
    Darken,
    /// `max(s, d)`
    Lighten,
    /// `s · d`
    Multiply,
    /// `s + d - s · d`
    Screen,
    /// `|s - d|`: white inverts what is below.
    Difference,
}

pub(super) type Rgb = [u8; 3];

const WHITE: Rgb = [255; 3];
const BLACK: Rgb = [0; 3];

/// The colors of the port a mode reads.
#[derive(Clone, Copy)]
pub(super) struct Inks {
    pub fg: Rgb,
    pub bg: Rgb,
    /// `OpColor`; None is a basic port's limits (white for addPin, black for subPin) and weight (50%).
    pub op: Option<Rgb>,
    /// `HiliteColor`; None inverts, as highlighting does without Color QuickDraw.
    pub hilite: Option<Rgb>,
    /// A `HiliteMode` opcode came before this drawing: inverting highlights.
    pub hilite_next: bool,
    /// Can the caller blend items? Without it, a mode that needs a blend is drawn opaque.
    pub blends: bool,
}

/// How recolored pixels go onto what is below them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Mix {
    pub blend: Option<Blend>,
    /// A color the result is held to over the whole shape, by a second blend: addPin's and
    /// subPin's `OpColor`.
    pub limit: Option<(Rgb, Blend)>,
    /// The result can differ from QuickDraw's.
    pub approximate: bool,
}

/// The source mode of a pen mode: pattern modes are source modes plus 8, and `transparent`, the
/// other arithmetic modes and `hilite` may have `patCopy` (8) added. A source mode in the pen
/// (1 to 7) reads as the pattern mode of the same action.
pub(super) fn of_pen(mode: u16) -> u16 {
    match mode & !64 {
        m @ (8..=15 | 40..=47 | 58) => m - 8,
        m => m,
    }
}

/// Does `mode` read a 1-bit source as black and white, and color it itself? The other modes take
/// its foreground and background colors.
pub(super) fn colors_bits(mode: u16) -> bool {
    matches!(mode, 1..=7 | 50)
}

/// Apply source mode `mode` (without `ditherCopy`) to straight RGBA pixels.
pub(super) fn apply(px: &mut [u8], mode: u16, inks: &Inks) -> Mix {
    let px = px.as_chunks_mut::<4>().0;
    let mut mix = Mix::default();
    match mode {
        0 => {}
        1 | 5 => px.iter_mut().for_each(|p| ink(p, mode == 5, inks.fg)),
        3 | 7 => px.iter_mut().for_each(|p| ink(p, mode == 7, inks.bg)),
        2 | 6 | 50 => {
            let from = if mode == 6 { WHITE } else { BLACK };
            let hilite = inks.hilite.filter(|_| mode == 50 || inks.hilite_next);
            // Inverting white paper leaves black.
            let to = hilite.unwrap_or(if inks.blends { WHITE } else { BLACK });
            for p in px.iter_mut() {
                let hit = p[..3] == from;
                p[..3].copy_from_slice(&to);
                if !hit {
                    p[3] = 0;
                }
            }
            // Highlighting turns the background color into the highlight color. Multiplying does
            // that to white, and keeps black.
            mix.blend = Some(if hilite.is_some() { Blend::Multiply } else { Blend::Difference });
            mix.approximate = hilite.is_some() && inks.bg != WHITE;
        }
        4 => {
            for p in px.iter_mut() {
                for ((c, fg), bg) in p.iter_mut().zip(inks.fg).zip(inks.bg) {
                    let s = u32::from(*c);
                    *c = ((u32::from(bg) * (255 - s) + u32::from(fg) * s + 127) / 255) as u8;
                }
            }
        }
        32 => {
            let w = inks.op.unwrap_or([128; 3]);
            let mean = w.iter().map(|w| u32::from(*w)).sum::<u32>().div_ceil(3).min(255);
            px.iter_mut().for_each(|p| fade(p, mean));
            mix.approximate = w[0] != w[1] || w[1] != w[2];
        }
        33 => {
            mix.approximate = between(px);
            mix.blend = Some(Blend::Screen);
            mix.limit = inks.op.filter(|c| *c != WHITE).map(|c| (c, Blend::Darken));
        }
        35 => {
            mix.approximate = between(px);
            px.iter_mut().for_each(invert);
            mix.blend = Some(Blend::Multiply);
            mix.limit = inks.op.filter(|c| *c != BLACK).map(|c| (c, Blend::Lighten));
        }
        // The sum and the difference wrap around. Over white and over black they leave the source
        // and its inverse, and a black source leaves the destination alone.
        34 | 38 => {
            for p in px.iter_mut() {
                if p[..3] == BLACK {
                    p[3] = 0;
                } else if mode == 38 {
                    invert(p);
                }
            }
            mix.approximate = true;
        }
        36 => px.iter_mut().filter(|p| p[..3] == inks.bg).for_each(|p| p[3] = 0),
        37 => mix.blend = Some(Blend::Lighten),
        39 => mix.blend = Some(Blend::Darken),
        49 => px.iter_mut().for_each(|p| fade(p, 128)),
        _ => mix.approximate = true,
    }
    // A bitmap is held to its limit over its whole place, clear pixels too.
    mix.approximate |= mix.limit.is_some() && px.iter().any(|p| p[3] < 255);
    if !inks.blends && mix.blend.is_some() {
        mix = Mix { blend: None, limit: None, approximate: true };
    }
    mix
}

/// Paint `to` as far as the pixel is black (white when `not`), and leave the rest clear: over
/// white, each channel is the pixel's own mix of `to` and white.
fn ink(p: &mut [u8; 4], not: bool, to: Rgb) {
    let k = [p[0], p[1], p[2]].map(|c| u32::from(if not { c } else { 255 - c }));
    let a = k.iter().copied().max().unwrap_or(0);
    if a == 0 {
        *p = [255, 255, 255, 0];
        return;
    }
    for ((c, k), to) in p.iter_mut().zip(k).zip(to) {
        *c = (255 - (k * (255 - u32::from(to)) + a / 2) / a) as u8;
    }
    fade(p, a);
}

fn fade(p: &mut [u8; 4], by: u32) {
    p[3] = ((u32::from(p[3]) * by + 127) / 255) as u8;
}

fn invert(p: &mut [u8; 4]) {
    p[..3].iter_mut().for_each(|c| *c = 255 - *c);
}

/// Does a pixel that shows have a channel that is neither 0 nor full? Screen is a sum held to
/// white, and Multiply by the inverse a difference held to black, only for channels that are.
fn between(px: &[[u8; 4]]) -> bool {
    px.iter().any(|p| p[3] > 0 && p[..3].iter().any(|c| !matches!(c, 0 | 255)))
}
