//! The parameter sets the decoder keeps, and which NAL units it takes.

use crate::access_unit::{ParameterSets, Unit, slice_start};
use crate::frame::ColorTags;
use crate::h264::decode::error::{Error, Result, invalid, unsupported};
use crate::h264::decode::params::{Pps, Sps};
use crate::h264::decode::slice::{NalHeader, SliceHeader, nal_type};
use craft_media::bitstream::unescape_rbsp;
use std::sync::Arc;

pub(crate) struct Sets {
    spss: Vec<Option<Arc<Sps>>>,
    pub(super) ppss: Vec<Option<Arc<Pps>>>,
}

impl Default for Sets {
    fn default() -> Self {
        Sets { spss: vec![None; 32], ppss: vec![None; 256] }
    }
}

impl Sets {
    /// The PPS `pps_id` and the SPS it names.
    pub(super) fn named_by(&self, pps_id: u32) -> Result<(&Arc<Pps>, &Arc<Sps>)> {
        let pps = self.ppss[pps_id as usize].as_ref().ok_or_else(|| Error::MissingParameterSet(format!("PPS {pps_id}")))?;
        let sps = self.spss[pps.sps_id as usize].as_ref().ok_or_else(|| Error::MissingParameterSet(format!("SPS {}", pps.sps_id)))?;
        Ok((pps, sps))
    }
}

impl ParameterSets for Sets {
    type Header = NalHeader;
    type Error = Error;

    fn take(&mut self, nal: &[u8]) -> Result<Unit<Self>> {
        let Some((&header, payload)) = nal.split_first() else { return Ok(Unit::Other) };
        let header = NalHeader::parse(header)?;
        Ok(match header.nal_unit_type {
            nal_type::SPS => {
                let sps = Sps::parse(&unescape_rbsp(payload))?;
                let (id, color) = (sps.id as usize, sps.color());
                self.spss[id] = Some(Arc::new(sps));
                Unit::Sps(color)
            }
            nal_type::PPS => {
                let pps = Pps::parse_with(&unescape_rbsp(payload), |sps_id| self.spss[sps_id as usize].as_deref())?;
                let id = pps.id as usize;
                self.ppss[id] = Some(Arc::new(pps));
                Unit::Other
            }
            nal_type::SLICE | nal_type::IDR => Unit::Slice(header),
            nal_type::SLICE_DPA | nal_type::SLICE_DPB | nal_type::SLICE_DPC => return unsupported("data partitioning (Extended profile)"),
            nal_type::END_SEQ | nal_type::END_STREAM => Unit::EndOfSequence,
            // SEI, AUD, filler, SPS extension, prefix NAL, subset SPS, auxiliary and extension slices: skipped.
            _ => Unit::Other,
        })
    }

    fn pps_id(nal: &[u8], header: NalHeader) -> Option<u32> {
        let mut id = None;
        let start = slice_start(nal.get(1..)?);
        let _ = SliceHeader::parse(&start, header, |pps_id| {
            id = Some(pps_id);
            invalid("the rest of the header isn't wanted")
        });
        id
    }

    fn color(&self, pps_id: u32) -> Option<ColorTags> {
        self.named_by(pps_id).ok().map(|(_, sps)| sps.color())
    }
}
