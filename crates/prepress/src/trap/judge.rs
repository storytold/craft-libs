//! What two region colors do where they meet: which gives ink to which, how far, and how much.

use std::sync::Arc;

use super::{ImagePlacement, MAX_TRAP_INKS, TrapInk, TrapInkType, TrapSettings};

/// Densities closer than this are equal, so rounding never decides between two inks of one density.
const EPS: f64 = 1e-9;

/// A tint per ink.
pub(super) type Color = [u8; MAX_TRAP_INKS];

/// A label a caller gives for "more images than labels": artwork.
const SHARED_LABEL: u16 = u16::MAX;

/// A pixel's image label, 0 for artwork.
pub(super) fn image_label(label: u16) -> u16 {
    if label == SHARED_LABEL { 0 } else { label }
}

/// One side of a boundary: its region color as [`Rules::seen`] gives it, and its image label.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Side {
    pub color: Color,
    pub label: u16,
}

/// The side whose support inks are held back from the boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Keepaway {
    #[default]
    None,
    Near,
    Far,
}

/// What happens at a boundary, for the pixels of its near side.
#[derive(Clone, Copy)]
pub(super) struct Verdict {
    /// How deep the far side's ink goes into the near side, in pixels.
    pub into_near: u32,
    /// How deep the near side's ink goes into the far side.
    pub into_far: u32,
    /// The least tint a near pixel under the strip has, per ink.
    pub strip: Color,
    /// The least tint a blended pixel of a near side that spreads has.
    pub own: Color,
    /// The side that is a black with support inks beside a lighter color.
    pub keepaway: Keepaway,
    /// The most tint a near pixel in the keepaway has.
    pub limit: Color,
    /// Whether the near side is the one that takes the trap, or the darker one of an even trap.
    pub near_yields: bool,
}

impl Verdict {
    const NOTHING: Self = Self {
        into_near: 0,
        into_far: 0,
        strip: [0; MAX_TRAP_INKS],
        own: [0; MAX_TRAP_INKS],
        keepaway: Keepaway::None,
        limit: [u8::MAX; MAX_TRAP_INKS],
        near_yields: false,
    };
}

/// What a boundary's labels make it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Artwork,
    ObjectToImage,
    ObjectToOneBit,
    ImageToImage,
    InsideImage,
}

/// A side's density and the rules that single it out.
struct Weight {
    density: f64,
    black: bool,
    opaque: bool,
}

/// One area's settings with the job's inks, ready to compare colors.
pub(super) struct Rules {
    pub settings: TrapSettings,
    /// The least tint difference, in bytes, that makes an edge.
    pub step: u8,
    /// The least tint, in bytes, that makes a dense ink a black.
    black_tint: u8,
    /// The inks that are compared and spread, in plate order.
    pub counting: Vec<usize>,
    /// The same inks in the trapping sequence.
    sequence: Vec<usize>,
    /// The counting inks that hide what is under them.
    opaque: Vec<usize>,
    /// Counting inks dense enough to be a black.
    dense: Vec<bool>,
    density: Ramps,
    one_bit: Arc<[u16]>,
}

/// A fraction as the least byte tint that reaches it, at least 1.
fn byte_at_least(fraction: f32) -> u8 {
    (f64::from(fraction) * 255.0 - 1e-4).ceil().clamp(1.0, 255.0) as u8
}

/// The neutral density of each tint of each ink, which all areas share.
pub(super) type Ramps = Arc<[[f64; 256]]>;

pub(super) fn density_ramps(inks: &[TrapInk]) -> Ramps {
    let ramp = |ink: &TrapInk| {
        let paper_hidden = 1.0 - 10f64.powf(-f64::from(ink.density));
        std::array::from_fn(|tint| -(1.0 - tint as f64 / 255.0 * paper_hidden).log10())
    };
    inks.iter().map(ramp).collect()
}

impl Rules {
    /// The settings and inks are checked by the caller; `one_bit` is sorted.
    pub fn new(settings: &TrapSettings, inks: &[TrapInk], density: &Ramps, one_bit: &Arc<[u16]>) -> Self {
        let counting: Vec<usize> =
            inks.iter().enumerate().filter(|(_, ink)| matches!(ink.ink_type, TrapInkType::Normal | TrapInkType::Opaque)).map(|(i, _)| i).collect();
        let mut sequence = counting.clone();
        sequence.sort_by_key(|i| inks[*i].order);
        Self {
            step: byte_at_least(settings.step),
            black_tint: byte_at_least(settings.black_color),
            opaque: counting.iter().copied().filter(|i| inks[*i].ink_type == TrapInkType::Opaque).collect(),
            dense: inks.iter().map(|ink| ink.density >= settings.black_density).collect(),
            density: density.clone(),
            settings: settings.clone(),
            one_bit: one_bit.clone(),
            counting,
            sequence,
        }
    }

    pub fn has_opaque_inks(&self) -> bool {
        !self.opaque.is_empty()
    }

    fn is_opaque(&self, color: &Color) -> bool {
        self.opaque.iter().any(|i| color[*i] >= self.step)
    }

    /// `color` as trapping sees it: only the counting inks, and only the opaque ones where one of those covers the rest.
    pub fn seen(&self, color: &Color) -> Color {
        let mut seen = [0; MAX_TRAP_INKS];
        let shown = if self.is_opaque(color) { &self.opaque } else { &self.counting };
        for &i in shown {
            seen[i] = color[i];
        }
        seen
    }

    /// Whether two colors, as [`seen`](Self::seen), are a step or more apart in some ink.
    pub fn differ(&self, a: &Color, b: &Color) -> bool {
        self.counting.iter().any(|i| a[*i].abs_diff(b[*i]) >= self.step)
    }

    fn class(&self, a: u16, b: u16) -> Class {
        let one_bit = |label: u16| self.one_bit.binary_search(&label).is_ok();
        match (a, b) {
            (0, 0) => Class::Artwork,
            (0, image) | (image, 0) if one_bit(image) => Class::ObjectToOneBit,
            (0, _) | (_, 0) => Class::ObjectToImage,
            _ if a == b => Class::InsideImage,
            _ => Class::ImageToImage,
        }
    }

    /// Whether boundaries between these labels are trapped at all.
    pub fn traps_labels(&self, a: u16, b: u16) -> bool {
        self.is_on(self.class(a, b))
    }

    fn is_on(&self, class: Class) -> bool {
        match class {
            Class::Artwork => true,
            Class::ObjectToImage => self.settings.objects_to_images,
            Class::ObjectToOneBit => self.settings.one_bit_images,
            Class::ImageToImage => self.settings.images_to_images,
            Class::InsideImage => self.settings.images_internally,
        }
    }

    fn density_of(&self, color: &Color) -> f64 {
        self.counting.iter().map(|i| self.density[*i][usize::from(color[*i])]).sum()
    }

    fn is_black_ink(&self, color: &Color, ink: usize) -> bool {
        self.dense[ink] && color[ink] >= self.black_tint
    }

    fn weigh(&self, color: &Color) -> Weight {
        Weight { density: self.density_of(color), black: self.counting.iter().any(|i| self.is_black_ink(color, *i)), opaque: self.is_opaque(color) }
    }

    /// Where in the trapping sequence the first ink comes that `a` has a step more of than `b`.
    fn first_excess(&self, a: &Color, b: &Color) -> Option<usize> {
        self.sequence.iter().position(|i| a[*i].saturating_sub(b[*i]) >= self.step)
    }

    /// What happens where `near` meets `far`.
    pub fn judge(&self, near: &Side, far: &Side) -> Verdict {
        let mut verdict = Verdict::NOTHING;
        let class = self.class(near.label, far.label);
        if !self.is_on(class) {
            return verdict;
        }
        let (a, b) = (self.weigh(&near.color), self.weigh(&far.color));
        if self.keeps_away(&a, &b) {
            verdict.keepaway = Keepaway::Near;
            verdict.limit = self.support_limit(&near.color, &far.color);
        } else if self.keeps_away(&b, &a) {
            verdict.keepaway = Keepaway::Far;
            verdict.limit = self.support_limit(&far.color, &near.color);
        }

        let (Some(near_first), Some(far_first)) = (self.first_excess(&near.color, &far.color), self.first_excess(&far.color, &near.color)) else {
            return verdict;
        };
        let shared: f64 = self.counting.iter().map(|i| self.density[*i][usize::from(near.color[*i].min(far.color[*i]))]).sum();
        if shared + EPS >= a.density.min(b.density) / 2.0 {
            return verdict;
        }
        let near_is_dark = if a.black != b.black {
            a.black
        } else if (a.density - b.density).abs() <= EPS {
            far_first < near_first
        } else {
            a.density > b.density
        };
        (verdict.into_near, verdict.into_far) = self.depths(class, near.label != 0, near_is_dark, &a, &b);
        verdict.near_yields =
            verdict.into_near > verdict.into_far || (verdict.into_near > 0 && verdict.into_near == verdict.into_far && near_is_dark);
        for &i in &self.counting {
            // An ink held back from the edge does not spread across it.
            if verdict.limit[i] < u8::MAX {
                continue;
            }
            let (n, f) = (near.color[i], far.color[i]);
            if f > n {
                verdict.strip[i] = self.lent(n, f);
            } else if n > f {
                verdict.own[i] = self.lent(f, n);
            }
        }
        verdict
    }

    /// The tint a region of tint `has` takes under a strip of tint `gets`.
    fn lent(&self, has: u8, gets: u8) -> u8 {
        let (has, gets) = (f64::from(has), f64::from(gets));
        (has + f64::from(self.settings.reduction) * (gets - has)).round().clamp(0.0, 255.0) as u8
    }

    /// How deep the strips go into the near and into the far side.
    fn depths(&self, class: Class, near_is_image: bool, near_is_dark: bool, near: &Weight, far: &Weight) -> (u32, u32) {
        let width = if near.black || far.black { self.settings.black_width } else { self.settings.width };
        match (near.opaque, far.opaque) {
            (true, true) => return (0, 0),
            (true, false) => return (0, width),
            (false, true) => return (width, 0),
            (false, false) => {}
        }
        let by_dark = |into_dark: u32, into_light: u32| if near_is_dark { (into_dark, into_light) } else { (into_light, into_dark) };
        let centered = by_dark(width.div_ceil(2), width / 2);
        let placement = if class == Class::ObjectToImage { self.settings.placement } else { ImagePlacement::NeutralDensity };
        match placement {
            ImagePlacement::Center => centered,
            ImagePlacement::Choke if near_is_image => (width, 0),
            ImagePlacement::Choke => (0, width),
            ImagePlacement::Spread if near_is_image => (0, width),
            ImagePlacement::Spread => (width, 0),
            ImagePlacement::NeutralDensity => {
                let (dark, light) = if near_is_dark { (near.density, far.density) } else { (far.density, near.density) };
                // A black is the dark side even next to a denser color.
                if light.min(dark) <= f64::from(self.settings.sliding) * dark + EPS { by_dark(width, 0) } else { centered }
            }
        }
    }

    fn keeps_away(&self, black: &Weight, other: &Weight) -> bool {
        black.black && !black.opaque && !other.black && other.density + EPS < black.density
    }

    /// The most tint `black`'s support inks keep beside `lighter`.
    fn support_limit(&self, black: &Color, lighter: &Color) -> Color {
        let mut limit = [u8::MAX; MAX_TRAP_INKS];
        for &i in &self.counting {
            if black[i] > lighter[i] && !self.is_black_ink(black, i) && !self.opaque.contains(&i) {
                limit[i] = lighter[i];
            }
        }
        limit
    }
}

/// Verdicts already reached: a page has few pairs of colors along its many boundary pixels.
pub(super) struct Judge<'a> {
    pub rules: &'a Rules,
    seats: Vec<Option<(Side, Side, Verdict)>>,
}

const SEATS: usize = 64;

impl<'a> Judge<'a> {
    pub fn new(rules: &'a Rules) -> Self {
        Self { rules, seats: vec![None; SEATS] }
    }

    pub fn judge(&mut self, near: &Side, far: &Side) -> Verdict {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut mix = |v: u64| hash = (hash ^ v).wrapping_mul(0x0100_0000_01b3);
        for &i in &self.rules.counting {
            mix((u64::from(near.color[i]) << 8) | u64::from(far.color[i]));
        }
        mix((u64::from(near.label) << 16) | u64::from(far.label));
        let seat = &mut self.seats[(hash >> 32) as usize % SEATS];
        match seat {
            Some((n, f, verdict)) if n == near && f == far => *verdict,
            _ => seat.insert((*near, *far, self.rules.judge(near, far))).2,
        }
    }
}
