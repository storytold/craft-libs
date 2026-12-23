//! Keeping every picture inside a decoder's buffer whose size the caller names
//! ([`EncoderConfig::vbv_buffer_bits`](super::EncoderConfig::vbv_buffer_bits)).
//!
//! What the buffer holds when a picture is decoded is known exactly ([`Vbv`]); what the picture will take is a guess of
//! the rate model until it is coded. So a picture gets a quantiser that leaves the pictures of the next second their
//! share as well, and one that comes out larger than guessed is coded again (`Core::keep_in_buffer`).

use std::collections::VecDeque;
use std::ops::RangeInclusive;

use crate::h264::encode::nal::SliceType;
use crate::vbv::Vbv;

/// The most of what the buffer holds that a picture is planned to take: the guess can be too low.
const SHARE: f64 = 0.8;

/// The most pictures a quantiser is planned for, however high the frame rate.
const MAX_AHEAD: f64 = 240.0;

/// What the rate model expects the pictures from the next one on to take, in bits times the qscale of a P frame, when
/// every one of them has the quantiser the next one's stands for: the next picture, a P or B frame after it (the mean
/// of a GOP's), and an I frame.
#[derive(Clone, Copy, Debug)]
pub struct Costs {
    pub next: f64,
    pub inter: f64,
    pub intra: f64,
}

pub struct Buffer {
    vbv: Vbv,
    /// Bits that enter the buffer in one picture interval, and the buffer's size.
    interval: f64,
    size: f64,
    /// Pictures a quantiser is planned for: those of a second.
    ahead: u64,
    keyint: u64,
    /// The expected sizes of the pictures that have a quantiser and are not in `vbv` yet, in coding order: the ones
    /// before the next in its batch of B-frames.
    queued: VecDeque<f64>,
    /// The complexity of the last picture of each type (0 before the first), indexed by `SliceType`.
    pub seen: [f64; 3],
}

impl Buffer {
    /// A buffer of `size` bits that fills at `kbps`.
    pub fn new(size: u32, kbps: u32, fps: (u32, u32), keyint: u32) -> Self {
        let vbv = Vbv::new(u64::from(size), u64::from(kbps) * 1000, fps, false, 0);
        let rate = f64::from(fps.0) / f64::from(fps.1.max(1));
        Buffer {
            interval: f64::from(kbps) * 1000.0 / rate,
            size: f64::from(size),
            ahead: rate.ceil().clamp(1.0, MAX_AHEAD) as u64,
            keyint: u64::from(keyint.max(1)),
            queued: VecDeque::new(),
            seen: [0.0; 3],
            vbv,
        }
    }

    /// The most bits the picture coded next may have.
    pub fn max_bits(&self) -> u64 {
        self.vbv.max_bits()
    }

    /// The first quantiser in `qps`, or its last, at which the picture planned next, and then the pictures of a second
    /// as `cost` expects them, find their bits in the buffer. An IDR picture comes `to_idr` pictures after the next
    /// one in coding order, and `qscale` is the qscale of the P frames that go with a QP of the next picture.
    pub fn plan(&self, qps: RangeInclusive<f64>, cost: &Costs, to_idr: u64, qscale: impl Fn(f64) -> f64) -> f64 {
        // input stops while the buffer is full, also between the pictures that are queued, and one that is expected to
        // take more than there is gets no more than that
        let level = self.queued.iter().fold(self.vbv.max_bits() as f64, |l, bits| ((l - bits).max(0.0) + self.interval).min(self.size));
        self.fit(level, self.ahead, qps, cost, to_idr, qscale)
    }

    /// [`Self::plan`] for the picture coded last, whatever has a quantiser after it, and for the quarter second from it
    /// on: the pictures after that are planned with what this one taught the rate model.
    pub fn plan_again(&self, qps: RangeInclusive<f64>, cost: &Costs, to_idr: u64, qscale: impl Fn(f64) -> f64) -> f64 {
        self.fit(self.vbv.max_bits() as f64, self.ahead.div_ceil(4), qps, cost, to_idr, qscale)
    }

    fn fit(&self, level: f64, ahead: u64, qps: RangeInclusive<f64>, cost: &Costs, to_idr: u64, qscale: impl Fn(f64) -> f64) -> f64 {
        let (mut qp, last) = qps.into_inner();
        while qp < last && !self.lasts(level, ahead, cost, to_idr, qscale(qp)) {
            qp = (qp + 0.25).min(last);
        }
        qp
    }

    /// Whether a buffer that holds `level` bits at the next picture's decoding time lasts for `ahead` pictures at
    /// `qscale`.
    fn lasts(&self, mut level: f64, ahead: u64, cost: &Costs, to_idr: u64, qscale: f64) -> bool {
        let next = cost.next / qscale;
        if next > SHARE * level {
            return false;
        }
        level -= next;
        for k in 1..ahead {
            level = (level + self.interval).min(self.size);
            let idr = k >= to_idr && (k - to_idr).is_multiple_of(self.keyint);
            level -= if idr { cost.intra } else { cost.inter } / qscale;
            if level < 0.0 {
                return false;
            }
        }
        true
    }

    /// The next picture has a quantiser at which it is expected to take `bits`.
    pub fn queue(&mut self, bits: f64) {
        self.queued.push_back(bits);
    }

    /// The oldest picture that has a quantiser, of type `t` and complexity `cplx`, takes `bits`: the decoder removes
    /// them from the buffer.
    pub fn remove(&mut self, t: SliceType, cplx: f64, bits: u64) {
        self.seen[t as usize] = cplx;
        self.queued.pop_front();
        self.vbv.remove(bits);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24 pictures a second into 1 Mbit at 2.4 Mbit/s (100 kbit a picture), an IDR picture every 12.
    fn buffer() -> Buffer {
        Buffer::new(1_000_000, 2400, (24, 1), 12)
    }

    /// A qscale of 1 at QP 0 that doubles every 6.
    fn qscale(qp: f64) -> f64 {
        (qp / 6.0).exp2()
    }

    fn plan(b: &Buffer, cost: Costs, to_idr: u64) -> f64 {
        b.plan(0.0..=51.0, &cost, to_idr, qscale)
    }

    #[test]
    fn a_picture_leaves_the_next_second_its_share() {
        // the same cost for all: a second of them has the buffer and 23 refills, 137.5 kbit each
        let all = |bits: f64| Costs { next: bits, inter: bits, intra: bits };
        assert_eq!(plan(&buffer(), all(137_000.0), 12), 0.0);
        assert_eq!(plan(&buffer(), all(275_000.0), 12), 6.0);
        // alone it could have most of the buffer
        assert_eq!(plan(&buffer(), Costs { next: 800_000.0, inter: 0.0, intra: 0.0 }, 12), 0.0);
        assert_eq!(plan(&buffer(), Costs { next: 1_600_000.0, inter: 0.0, intra: 0.0 }, 12), 6.0);
    }

    #[test]
    fn an_idr_picture_to_come_has_its_bits_kept_for_it() {
        let cost = Costs { next: 100_000.0, inter: 100_000.0, intra: 1_600_000.0 };
        // 11 pictures leave the buffer as it is; the I frame then has 1 Mbit
        let near = plan(&buffer(), cost, 11);
        assert!((4.0..=6.0).contains(&near), "{near}");
        assert_eq!(plan(&buffer(), cost, 1000), 0.0, "none within a second");
    }

    #[test]
    fn what_is_queued_and_what_is_removed_count() {
        let mut b = buffer();
        let one = Costs { next: 800_000.0, inter: 0.0, intra: 0.0 };
        b.queue(500_000.0);
        // 500 kbit left and 100 kbit more by its time
        assert!((plan(&b, one, 12) - 6.0 * (800.0f64 / 480.0).log2()).abs() < 0.25);
        // it took less than expected, and is accounted for once
        b.remove(SliceType::B, 1.0, 100_000);
        assert_eq!((b.max_bits(), plan(&b, one, 12)), (1_000_000, 0.0));
    }

    #[test]
    fn what_does_not_fit_a_full_buffer_is_lost_between_queued_pictures() {
        let mut b = buffer();
        b.queue(1_000.0);
        b.queue(800_000.0);
        // full again after the first; 300 kbit after the second, not 399
        let one = Costs { next: 480_000.0, inter: 0.0, intra: 0.0 };
        assert_eq!(plan(&b, one, 12), 6.0);
        // the third would take more than there is, and is made to fit: 100 kbit by the next one
        b.queue(900_000.0);
        assert_eq!(plan(&b, Costs { next: 160_000.0, ..one }, 12), 6.0);
    }

    #[test]
    fn a_huge_frame_rate_and_an_empty_buffer_end_at_the_coarsest_quantiser() {
        let mut b = Buffer::new(1, u32::MAX, (u32::MAX, 1), 1);
        b.remove(SliceType::I, 1.0, u64::MAX);
        assert_eq!(plan(&b, Costs { next: f64::MAX, inter: f64::MAX, intra: f64::MAX }, 1), 51.0);
    }
}
