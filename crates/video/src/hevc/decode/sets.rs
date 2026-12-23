//! The parameter sets the decoder keeps, and which NAL units it takes.

use crate::access_unit::{ParameterSets, Unit};
use crate::hevc::decode::error::{Error, Result};
use crate::hevc::decode::params::{Pps, Sps, Vps};
use crate::hevc::decode::slice::{NalHeader, nal_type};
use craft_media::bitstream::unescape_rbsp;
use std::sync::Arc;

pub(crate) struct Sets {
    vpss: Vec<Option<Arc<Vps>>>,
    spss: Vec<Option<Arc<Sps>>>,
    ppss: Vec<Option<Arc<Pps>>>,
}

impl Default for Sets {
    fn default() -> Self {
        Sets { vpss: vec![None; 16], spss: vec![None; 16], ppss: vec![None; 64] }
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
        let Some((_, payload)) = nal.split_at_checked(2) else { return Ok(Unit::Other) };
        let header = NalHeader::parse(nal)?;
        if header.layer_id != 0 {
            return Ok(Unit::Other);
        }
        Ok(match header.nal_type {
            nal_type::VPS => {
                let vps = Vps::parse(&unescape_rbsp(payload))?;
                let id = vps.id as usize;
                self.vpss[id] = Some(Arc::new(vps));
                Unit::Other
            }
            nal_type::SPS => {
                let sps = Sps::parse(&unescape_rbsp(payload))?;
                let id = sps.id as usize;
                self.spss[id] = Some(Arc::new(sps));
                Unit::Other
            }
            nal_type::PPS => {
                let pps = Pps::parse(&unescape_rbsp(payload))?;
                let id = pps.id as usize;
                self.ppss[id] = Some(Arc::new(pps));
                Unit::Other
            }
            nal_type::EOS | nal_type::EOB => Unit::EndOfSequence,
            nal_type::TRAIL_N..=nal_type::RASL_R | nal_type::BLA_W_LP..=nal_type::CRA => Unit::Slice(header),
            // AUD, SEI, filler, reserved and unspecified NAL units are skipped
            _ => Unit::Other,
        })
    }
}
