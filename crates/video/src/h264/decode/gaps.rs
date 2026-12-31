//! [`GapWatch`]: whether a stream has lost a picture others predict from, read from the slice headers alone, so that it
//! also serves where another decoder (a hardware one) makes the pictures.

use crate::h264::decode::params::{Pps, Sps};
use crate::h264::decode::slice::{NalHeader, SliceHeader, SliceType, nal_type};
use craft_media::bitstream::{annexb_nals, length_prefixed_nals, unescape_rbsp};

/// Follows `frame_num` (7.4.3) from reference picture to reference picture. A step other than one, in a stream that
/// does not allow gaps, means that a reference picture is missing: what is decoded from there on may be predicted from
/// the wrong pictures, up to the next picture that uses no other (an IDR or an I slice). Each picture is looked at
/// once, by its first slice. A run that starts at an I picture that is no IDR (an open restart point) may lack the
/// pictures coded after it and shown before it, so one step behind that picture is no loss.
#[derive(Clone)]
pub struct GapWatch {
    spss: Vec<Option<Sps>>,
    ppss: Vec<Option<Pps>>,
    nal_length_size: usize,
    /// `frame_num` of the last reference picture; `None` at the start of a run.
    previous: Option<u32>,
    lost: bool,
    /// The run started at an I picture that is no IDR, and no other reference picture followed yet.
    opened: bool,
}

impl GapWatch {
    /// A watch for the stream of `avcc` (the `avcC` record), or `None` when it cannot be read.
    pub fn new(avcc: &[u8]) -> Option<GapWatch> {
        let mut watch = GapWatch {
            spss: vec![None; 32],
            ppss: vec![None; 256],
            nal_length_size: usize::from(avcc.get(4)? & 3) + 1,
            previous: None,
            lost: false,
            opened: false,
        };
        let mut rest = avcc.get(5..)?;
        for mask in [0x1fu8, 0xff] {
            let (&count, mut after) = rest.split_first()?;
            for _ in 0..count & mask {
                let (length, tail) = after.split_first_chunk::<2>()?;
                let (nal, next) = tail.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
                watch.nal(nal);
                after = next;
            }
            rest = after;
        }
        Some(watch)
    }

    /// Follow the access unit `sample` (length-prefixed), the next in decoding order. Returns whether its picture may
    /// be predicted from pictures that are not there.
    pub fn sample(&mut self, sample: &[u8]) -> bool {
        for nal in length_prefixed_nals(sample, self.nal_length_size).unwrap_or_else(|_| annexb_nals(sample)) {
            self.nal(nal);
        }
        self.lost
    }

    /// A run starts somewhere else in the stream.
    pub fn reset(&mut self) {
        self.previous = None;
        self.lost = false;
        self.opened = false;
    }

    /// Parameter sets and slice headers; what cannot be read is left to the decoder to report.
    fn nal(&mut self, nal: &[u8]) {
        let Some(&first) = nal.first() else { return };
        let Ok(header) = NalHeader::parse(first) else { return };
        let body = || unescape_rbsp(nal.get(1..).unwrap_or_default());
        match header.nal_unit_type {
            nal_type::SPS => {
                if let Ok(sps) = Sps::parse(&body())
                    && let Some(slot) = self.spss.get_mut(sps.id as usize)
                {
                    *slot = Some(sps);
                }
            }
            nal_type::PPS => {
                if let Ok(pps) = Pps::parse(&body(), &self.spss)
                    && let Some(slot) = self.ppss.get_mut(pps.id as usize)
                {
                    *slot = Some(pps);
                }
            }
            nal_type::SLICE | nal_type::IDR => self.slice(&body(), header),
            _ => {}
        }
    }

    fn slice(&mut self, rbsp: &[u8], header: NalHeader) {
        let (ppss, spss) = (&self.ppss, &self.spss);
        let (mut max, mut allowed) = (0, false);
        let parsed = SliceHeader::parse(rbsp, header, |id| {
            let missing = || crate::h264::decode::Error::MissingParameterSet("parameter set".into());
            let pps = ppss.get(id as usize).and_then(Option::as_ref).ok_or_else(missing)?;
            let sps = spss.get(pps.sps_id as usize).and_then(Option::as_ref).ok_or_else(missing)?;
            (max, allowed) = (sps.max_frame_num(), sps.gaps_in_frame_num_allowed);
            Ok((pps, sps))
        });
        let Ok((sh, _, _)) = parsed else { return };
        // the later slices say the same, and a counter reset (memory operation 5) holds from the next picture on
        if allowed || sh.first_mb_in_slice != 0 {
            return;
        }
        let intra = matches!(sh.slice_type, SliceType::I);
        if sh.idr || intra {
            self.lost = false;
        } else if let Some(previous) = self.previous
            && !self.opened
            && max > 0
            && sh.frame_num != previous
            && sh.frame_num != (previous + 1) % max
        {
            self.lost = true;
        }
        if sh.nal_ref_idc != 0 {
            self.opened = intra && !sh.idr && self.previous.is_none();
            self.previous = Some(if sh.has_mmco5() { 0 } else { sh.frame_num });
        }
    }
}
