//! NAL unit header and slice header parsing (7.3.1, 7.3.3).

use crate::h264::decode::error::{Result, ensure};
use crate::h264::decode::params::{Pps, Sps};
use craft_media::bitstream::BitReader;

/// NAL unit types used by the decoder.
pub mod nal_type {
    pub const SLICE: u8 = 1;
    pub const SLICE_DPA: u8 = 2;
    pub const SLICE_DPB: u8 = 3;
    pub const SLICE_DPC: u8 = 4;
    pub const IDR: u8 = 5;
    pub const SEI: u8 = 6;
    pub const SPS: u8 = 7;
    pub const PPS: u8 = 8;
    pub const AUD: u8 = 9;
    pub const END_SEQ: u8 = 10;
    pub const END_STREAM: u8 = 11;
    pub const FILLER: u8 = 12;
    pub const SPS_EXT: u8 = 13;
    pub const PREFIX: u8 = 14;
    pub const SUBSET_SPS: u8 = 15;
    pub const AUX_SLICE: u8 = 19;
    pub const SLICE_EXT: u8 = 20;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NalHeader {
    pub nal_ref_idc: u8,
    pub nal_unit_type: u8,
}

impl NalHeader {
    pub fn parse(b: u8) -> Result<Self> {
        ensure!(b & 0x80 == 0, "forbidden_zero_bit set");
        Ok(Self { nal_ref_idc: (b >> 5) & 3, nal_unit_type: b & 0x1f })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceType {
    P,
    B,
    I,
    Sp,
    Si,
}

impl SliceType {
    fn from_raw(v: u32) -> Result<Self> {
        Ok(match v % 5 {
            0 => SliceType::P,
            1 => SliceType::B,
            2 => SliceType::I,
            3 => SliceType::Sp,
            _ => SliceType::Si,
        })
    }
    pub fn is_intra(self) -> bool {
        matches!(self, SliceType::I | SliceType::Si)
    }
    pub fn is_b(self) -> bool {
        self == SliceType::B
    }
    pub fn is_p(self) -> bool {
        matches!(self, SliceType::P | SliceType::Sp)
    }
}

/// One entry of ref_pic_list_modification().
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefPicListMod {
    pub idc: u32,
    /// abs_diff_pic_num_minus1 or long_term_pic_num.
    pub value: u32,
}

/// memory_management_control_operation entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mmco {
    pub op: u32,
    pub difference_of_pic_nums_minus1: u32,
    pub long_term_pic_num: u32,
    pub long_term_frame_idx: u32,
    pub max_long_term_frame_idx_plus1: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeightEntry {
    pub luma_weight: i32,
    pub luma_offset: i32,
    pub luma_flag: bool,
    pub chroma_weight: [i32; 2],
    pub chroma_offset: [i32; 2],
    pub chroma_flag: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PredWeightTable {
    pub luma_log2_denom: u32,
    pub chroma_log2_denom: u32,
    pub l0: Vec<WeightEntry>,
    pub l1: Vec<WeightEntry>,
}

#[derive(Clone, Debug)]
pub struct SliceHeader {
    pub nal_ref_idc: u8,
    pub nal_unit_type: u8,
    pub idr: bool,
    pub first_mb_in_slice: u32,
    pub slice_type_raw: u32,
    pub slice_type: SliceType,
    pub pps_id: u32,
    pub colour_plane_id: u32,
    pub frame_num: u32,
    pub field_pic: bool,
    pub bottom_field: bool,
    pub idr_pic_id: u32,
    pub pic_order_cnt_lsb: u32,
    pub delta_pic_order_cnt_bottom: i32,
    pub delta_pic_order_cnt: [i32; 2],
    pub redundant_pic_cnt: u32,
    pub direct_spatial_mv_pred: bool,
    pub num_ref_idx_active: [u32; 2],
    pub ref_pic_list_mod: [Vec<RefPicListMod>; 2],
    pub pred_weight_table: Option<PredWeightTable>,
    pub no_output_of_prior_pics: bool,
    pub long_term_reference: bool,
    pub adaptive_ref_pic_marking: bool,
    pub mmcos: Vec<Mmco>,
    pub cabac_init_idc: u32,
    pub slice_qp_delta: i32,
    pub sp_for_switch: bool,
    pub slice_qs_delta: i32,
    pub disable_deblocking_filter_idc: u32,
    pub slice_alpha_c0_offset_div2: i32,
    pub slice_beta_offset_div2: i32,
    pub slice_group_change_cycle: u32,
    /// Bit offset of slice_data() within the RBSP.
    pub header_bits: usize,
}

impl SliceHeader {
    pub fn qp(&self, pps: &Pps) -> i32 {
        pps.pic_init_qp.saturating_add(self.slice_qp_delta)
    }
    pub fn has_mmco5(&self) -> bool {
        self.mmcos.iter().any(|m| m.op == 5)
    }

    /// ref_pic_list_modification() for both lists (7.3.3.1).
    fn parse_ref_pic_list_mods(r: &mut BitReader, slice_type: SliceType) -> Result<[Vec<RefPicListMod>; 2]> {
        let mut ref_pic_list_mod = [Vec::new(), Vec::new()];
        for (list, mods) in ref_pic_list_mod.iter_mut().enumerate() {
            let present = if list == 0 { !slice_type.is_intra() } else { slice_type.is_b() };
            if present && r.read_flag()? {
                loop {
                    let idc = r.read_ue()?;
                    ensure!(idc <= 5, "modification_of_pic_nums_idc out of range");
                    if idc == 3 {
                        break;
                    }
                    let value = r.read_ue()?;
                    mods.push(RefPicListMod { idc, value });
                    ensure!(mods.len() <= 66, "too many ref_pic_list_modification entries");
                }
            }
        }
        Ok(ref_pic_list_mod)
    }

    /// One pred_weight_table() entry (7.3.3.2).
    fn parse_weight_entry(r: &mut BitReader, has_chroma: bool, luma_log2_denom: u32, chroma_log2_denom: u32) -> Result<WeightEntry> {
        let mut e = WeightEntry { luma_weight: 1 << luma_log2_denom, chroma_weight: [1 << chroma_log2_denom; 2], ..Default::default() };
        if r.read_flag()? {
            e.luma_flag = true;
            e.luma_weight = r.read_se()?;
            e.luma_offset = r.read_se()?;
            ensure!((-128..=127).contains(&e.luma_weight) && (-128..=127).contains(&e.luma_offset), "luma weight out of range");
        }
        if has_chroma && r.read_flag()? {
            e.chroma_flag = true;
            for j in 0..2 {
                e.chroma_weight[j] = r.read_se()?;
                e.chroma_offset[j] = r.read_se()?;
                ensure!((-128..=127).contains(&e.chroma_weight[j]) && (-128..=127).contains(&e.chroma_offset[j]), "chroma weight out of range");
            }
        }
        Ok(e)
    }

    /// pred_weight_table() (7.3.3.2).
    fn parse_pred_weight_table(r: &mut BitReader, sps: &Sps, slice_type: SliceType, num_ref_idx_active: [u32; 2]) -> Result<PredWeightTable> {
        let luma_log2_denom = r.read_ue()?;
        ensure!(luma_log2_denom <= 7, "luma_log2_weight_denom out of range");
        let has_chroma = sps.chroma_array_type() != 0;
        let mut chroma_log2_denom = 0;
        if has_chroma {
            chroma_log2_denom = r.read_ue()?;
            ensure!(chroma_log2_denom <= 7, "chroma_log2_weight_denom out of range");
        }
        let mut lists = [Vec::new(), Vec::new()];
        let nlists = if slice_type.is_b() { 2 } else { 1 };
        for (l, entries) in lists.iter_mut().enumerate().take(nlists) {
            for _ in 0..num_ref_idx_active[l] {
                entries.push(Self::parse_weight_entry(r, has_chroma, luma_log2_denom, chroma_log2_denom)?);
            }
        }
        let [l0, l1] = lists;
        Ok(PredWeightTable { luma_log2_denom, chroma_log2_denom, l0, l1 })
    }

    /// The memory_management_control_operation list of dec_ref_pic_marking() (7.3.3.3).
    fn parse_mmcos(r: &mut BitReader) -> Result<Vec<Mmco>> {
        let mut mmcos = Vec::new();
        loop {
            let op = r.read_ue()?;
            ensure!(op <= 6, "memory_management_control_operation out of range");
            if op == 0 {
                return Ok(mmcos);
            }
            let mut m = Mmco { op, difference_of_pic_nums_minus1: 0, long_term_pic_num: 0, long_term_frame_idx: 0, max_long_term_frame_idx_plus1: 0 };
            if op == 1 || op == 3 {
                m.difference_of_pic_nums_minus1 = r.read_ue()?;
            }
            if op == 2 {
                m.long_term_pic_num = r.read_ue()?;
            }
            if op == 3 || op == 6 {
                m.long_term_frame_idx = r.read_ue()?;
            }
            if op == 4 {
                m.max_long_term_frame_idx_plus1 = r.read_ue()?;
            }
            mmcos.push(m);
            ensure!(mmcos.len() <= 66, "too many MMCOs");
        }
    }

    /// Parse the slice header. `pps_lookup` resolves pic_parameter_set_id to (PPS, SPS).
    pub fn parse<'a>(
        rbsp: &[u8],
        nal: NalHeader,
        pps_lookup: impl FnOnce(u32) -> Result<(&'a Pps, &'a Sps)>,
    ) -> Result<(SliceHeader, &'a Pps, &'a Sps)> {
        let mut r = BitReader::new(rbsp);
        let idr = nal.nal_unit_type == nal_type::IDR;
        let first_mb_in_slice = r.read_ue()?;
        let slice_type_raw = r.read_ue()?;
        ensure!(slice_type_raw <= 9, "slice_type out of range");
        let slice_type = SliceType::from_raw(slice_type_raw)?;
        let pps_id = r.read_ue()?;
        ensure!(pps_id < 256, "pic_parameter_set_id out of range");
        let (pps, sps) = pps_lookup(pps_id)?;
        let mut colour_plane_id = 0;
        if sps.separate_colour_plane {
            colour_plane_id = r.read_bits(2)?;
        }
        let frame_num = r.read_bits(sps.log2_max_frame_num)?;
        let mut field_pic = false;
        let mut bottom_field = false;
        if !sps.frame_mbs_only {
            field_pic = r.read_flag()?;
            if field_pic {
                bottom_field = r.read_flag()?;
            }
        }
        let idr_pic_id = if idr { r.read_ue()? } else { 0 };
        let mut pic_order_cnt_lsb = 0;
        let mut delta_pic_order_cnt_bottom = 0;
        let mut delta_pic_order_cnt = [0; 2];
        if sps.pic_order_cnt_type == 0 {
            pic_order_cnt_lsb = r.read_bits(sps.log2_max_poc_lsb)?;
            if pps.bottom_field_pic_order_in_frame_present && !field_pic {
                delta_pic_order_cnt_bottom = r.read_se()?;
            }
        }
        if sps.pic_order_cnt_type == 1 && !sps.delta_pic_order_always_zero {
            delta_pic_order_cnt[0] = r.read_se()?;
            if pps.bottom_field_pic_order_in_frame_present && !field_pic {
                delta_pic_order_cnt[1] = r.read_se()?;
            }
        }
        let redundant_pic_cnt = if pps.redundant_pic_cnt_present { r.read_ue()? } else { 0 };
        let direct_spatial_mv_pred = if slice_type.is_b() { r.read_flag()? } else { false };
        let mut num_ref_idx_active = [pps.num_ref_idx_l0_default_active, pps.num_ref_idx_l1_default_active];
        if !slice_type.is_intra() && r.read_flag()? {
            num_ref_idx_active[0] = r.read_ue_plus(1)?;
            if slice_type.is_b() {
                num_ref_idx_active[1] = r.read_ue_plus(1)?;
            }
        }
        if !slice_type.is_b() {
            num_ref_idx_active[1] = 0;
        }
        if slice_type.is_intra() {
            num_ref_idx_active[0] = 0;
        }
        // checked after the lists a slice does not use are cleared: a P frame of an interlaced
        // stream keeps a PPS default for list 1 of up to 32
        let max = if field_pic { 32 } else { 16 };
        ensure!(num_ref_idx_active[0] <= max && num_ref_idx_active[1] <= max, "num_ref_idx_active out of range");
        ensure!(nal.nal_unit_type != 20 && nal.nal_unit_type != 21, "MVC slices are not supported");
        let ref_pic_list_mod = Self::parse_ref_pic_list_mods(&mut r, slice_type)?;
        let mut pred_weight_table = None;
        if (pps.weighted_pred && slice_type.is_p()) || (pps.weighted_bipred_idc == 1 && slice_type.is_b()) {
            pred_weight_table = Some(Self::parse_pred_weight_table(&mut r, sps, slice_type, num_ref_idx_active)?);
        }
        let mut no_output_of_prior_pics = false;
        let mut long_term_reference = false;
        let mut adaptive_ref_pic_marking = false;
        let mut mmcos = Vec::new();
        if nal.nal_ref_idc != 0 {
            if idr {
                no_output_of_prior_pics = r.read_flag()?;
                long_term_reference = r.read_flag()?;
            } else {
                adaptive_ref_pic_marking = r.read_flag()?;
                if adaptive_ref_pic_marking {
                    mmcos = Self::parse_mmcos(&mut r)?;
                }
            }
        }
        let mut cabac_init_idc = 0;
        if pps.entropy_coding_mode && !slice_type.is_intra() {
            cabac_init_idc = r.read_ue()?;
            ensure!(cabac_init_idc <= 2, "cabac_init_idc out of range");
        }
        let slice_qp_delta = r.read_se()?;
        let Some(qp) = pps.pic_init_qp.checked_add(slice_qp_delta) else { return crate::h264::decode::error::invalid("slice QP out of range") };
        // SliceQPY lies in −QpBdOffsetY..=51 (7.4.3)
        let qp_bd_offset = 6 * sps.bit_depth_luma.saturating_sub(8) as i32;
        ensure!((-qp_bd_offset..=51).contains(&qp), "slice QP {qp} out of range");
        let mut sp_for_switch = false;
        let mut slice_qs_delta = 0;
        if matches!(slice_type, SliceType::Sp | SliceType::Si) {
            if slice_type == SliceType::Sp {
                sp_for_switch = r.read_flag()?;
            }
            slice_qs_delta = r.read_se()?;
        }
        let mut disable_deblocking_filter_idc = 0;
        let mut slice_alpha_c0_offset_div2 = 0;
        let mut slice_beta_offset_div2 = 0;
        if pps.deblocking_filter_control_present {
            disable_deblocking_filter_idc = r.read_ue()?;
            ensure!(disable_deblocking_filter_idc <= 2, "disable_deblocking_filter_idc out of range");
            if disable_deblocking_filter_idc != 1 {
                slice_alpha_c0_offset_div2 = r.read_se()?;
                slice_beta_offset_div2 = r.read_se()?;
                ensure!(
                    (-6..=6).contains(&slice_alpha_c0_offset_div2) && (-6..=6).contains(&slice_beta_offset_div2),
                    "deblocking offsets out of range"
                );
            }
        }
        let mut slice_group_change_cycle = 0;
        if pps.num_slice_groups > 1 && (3..=5).contains(&pps.slice_group_map_type) {
            // Ceil(Log2(PicSizeInMapUnits / SliceGroupChangeRate + 1)); rate is not retained, so read
            // conservatively using the picture size (FMO is unsupported for decoding anyway).
            let pic_size = sps.pic_width_in_mbs * sps.pic_height_in_map_units;
            let bits = 32 - pic_size.leading_zeros();
            slice_group_change_cycle = r.read_bits(bits)?;
        }
        let header_bits = r.position();
        Ok((
            SliceHeader {
                nal_ref_idc: nal.nal_ref_idc,
                nal_unit_type: nal.nal_unit_type,
                idr,
                first_mb_in_slice,
                slice_type_raw,
                slice_type,
                pps_id,
                colour_plane_id,
                frame_num,
                field_pic,
                bottom_field,
                idr_pic_id,
                pic_order_cnt_lsb,
                delta_pic_order_cnt_bottom,
                delta_pic_order_cnt,
                redundant_pic_cnt,
                direct_spatial_mv_pred,
                num_ref_idx_active,
                ref_pic_list_mod,
                pred_weight_table,
                no_output_of_prior_pics,
                long_term_reference,
                adaptive_ref_pic_marking,
                mmcos,
                cabac_init_idc,
                slice_qp_delta,
                sp_for_switch,
                slice_qs_delta,
                disable_deblocking_filter_idc,
                slice_alpha_c0_offset_div2,
                slice_beta_offset_div2,
                slice_group_change_cycle,
                header_bits,
            },
            pps,
            sps,
        ))
    }
}

/// POC decoding state carried between pictures (8.2.1).
#[derive(Clone, Copy, Debug, Default)]
pub struct PocState {
    /// PicOrderCntMsb / pic_order_cnt_lsb of the previous reference picture (type 0).
    prev_ref_msb: i32,
    prev_ref_lsb: i32,
    /// FrameNumOffset / frame_num of the previous picture (types 1 and 2).
    prev_frame_num_offset: i32,
    prev_frame_num: u32,
}

/// Is `sh` the first slice of a new primary coded picture relative to `prev` (7.4.1.2.4)?
pub fn is_new_picture(prev: &SliceHeader, sh: &SliceHeader, sps: &Sps) -> bool {
    if sh.frame_num != prev.frame_num
        || sh.pps_id != prev.pps_id
        || sh.field_pic != prev.field_pic
        || sh.bottom_field != prev.bottom_field
        || (sh.nal_ref_idc == 0) != (prev.nal_ref_idc == 0)
        || sh.idr != prev.idr
        || (sh.idr && prev.idr && sh.idr_pic_id != prev.idr_pic_id)
    {
        return true;
    }
    if sps.pic_order_cnt_type == 0
        && (sh.pic_order_cnt_lsb != prev.pic_order_cnt_lsb || sh.delta_pic_order_cnt_bottom != prev.delta_pic_order_cnt_bottom)
    {
        return true;
    }
    if sps.pic_order_cnt_type == 1 && sh.delta_pic_order_cnt != prev.delta_pic_order_cnt {
        return true;
    }
    false
}

/// Output of POC computation. For a field picture `top` and `bottom` both hold the field's own
/// order count, so [`Poc::frame`] is PicOrderCnt of the current picture either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Poc {
    pub top: i32,
    pub bottom: i32,
    msb: i32,
    frame_num_offset: i32,
}

impl Poc {
    pub fn frame(&self) -> i32 {
        self.top.min(self.bottom)
    }
}

/// expectedPicOrderCnt of a picture with POC type 1 (8.2.1.2, 8-7 to 8-9).
fn expected_order_count(frame_num_offset: i32, frame_num: u32, is_ref: bool, sps: &Sps) -> i64 {
    let n = sps.offset_for_ref_frame.len() as i64;
    let mut abs_frame_num = if n != 0 { i64::from(frame_num_offset) + i64::from(frame_num) } else { 0 };
    if !is_ref && abs_frame_num > 0 {
        abs_frame_num -= 1;
    }
    let mut expected = 0i64;
    if abs_frame_num > 0 {
        let cycle_cnt = (abs_frame_num - 1) / n;
        let in_cycle = (abs_frame_num - 1) % n;
        let delta_cycle = sps.offset_for_ref_frame.iter().map(|&o| i64::from(o)).sum::<i64>();
        expected = cycle_cnt.saturating_mul(delta_cycle);
        for &o in &sps.offset_for_ref_frame[..=in_cycle as usize] {
            expected = expected.saturating_add(i64::from(o));
        }
    }
    if is_ref { expected } else { expected.saturating_add(i64::from(sps.offset_for_non_ref_pic)) }
}

/// TopFieldOrderCnt and BottomFieldOrderCnt of a frame with POC type 1 from its
/// expectedPicOrderCnt and delta_pic_order_cnt (8.2.1.2, 8-9). The real frames of
/// [`PocState::compute`] and the "non-existing" frames of [`PocState::gap_frame_poc`] share it, so
/// both narrow to `i32` at the same steps.
fn frame_order_counts(expected: i64, delta: [i32; 2], sps: &Sps) -> [i32; 2] {
    let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let top = clamp(expected.saturating_add(i64::from(delta[0])));
    let bottom = clamp(i64::from(top).saturating_add(i64::from(sps.offset_for_top_to_bottom_field)).saturating_add(i64::from(delta[1])));
    [top, bottom]
}

impl PocState {
    /// Compute TopFieldOrderCnt/BottomFieldOrderCnt of a frame, or the order count of a field
    /// (8.2.1.1-8.2.1.3).
    pub fn compute(&self, sh: &SliceHeader, sps: &Sps) -> Poc {
        match sps.pic_order_cnt_type {
            0 => {
                let (prev_msb, prev_lsb) = if sh.idr { (0, 0) } else { (self.prev_ref_msb, self.prev_ref_lsb) };
                let max_lsb = 1i32 << sps.log2_max_poc_lsb;
                let lsb = sh.pic_order_cnt_lsb as i32;
                let msb = if lsb < prev_lsb && prev_lsb.saturating_sub(lsb) >= max_lsb / 2 {
                    prev_msb.saturating_add(max_lsb)
                } else if lsb > prev_lsb && lsb.saturating_sub(prev_lsb) > max_lsb / 2 {
                    prev_msb.saturating_sub(max_lsb)
                } else {
                    prev_msb
                };
                let top = msb.saturating_add(lsb);
                // (8-5): a bottom field's count is PicOrderCntMsb + pic_order_cnt_lsb as well
                let bottom = if sh.field_pic { top } else { top.saturating_add(sh.delta_pic_order_cnt_bottom) };
                Poc { top, bottom, msb, frame_num_offset: 0 }
            }
            1 => {
                let frame_num_offset = self.frame_num_offset(sh.idr, sh.frame_num, sps);
                let expected = expected_order_count(frame_num_offset, sh.frame_num, sh.nal_ref_idc != 0, sps);
                let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                if sh.field_pic {
                    // (8-10): a bottom field adds offset_for_top_to_bottom_field and its own
                    // delta_pic_order_cnt[0]
                    let offset = if sh.bottom_field { i64::from(sps.offset_for_top_to_bottom_field) } else { 0 };
                    let v = clamp(expected.saturating_add(offset).saturating_add(i64::from(sh.delta_pic_order_cnt[0])));
                    return Poc { top: v, bottom: v, msb: 0, frame_num_offset };
                }
                let [top, bottom] = frame_order_counts(expected, sh.delta_pic_order_cnt, sps);
                Poc { top, bottom, msb: 0, frame_num_offset }
            }
            _ => {
                let frame_num_offset = self.frame_num_offset(sh.idr, sh.frame_num, sps);
                let temp = if sh.idr {
                    0
                } else if sh.nal_ref_idc == 0 {
                    2i32.saturating_mul(frame_num_offset.saturating_add(sh.frame_num as i32)).saturating_sub(1)
                } else {
                    2i32.saturating_mul(frame_num_offset.saturating_add(sh.frame_num as i32))
                };
                Poc { top: temp, bottom: temp, msb: 0, frame_num_offset }
            }
        }
    }

    fn frame_num_offset(&self, idr: bool, frame_num: u32, sps: &Sps) -> i32 {
        if idr {
            0
        } else if self.prev_frame_num > frame_num {
            self.prev_frame_num_offset.saturating_add(sps.max_frame_num() as i32)
        } else {
            self.prev_frame_num_offset
        }
    }

    /// Update after a picture has been decoded. `poc` is the value returned by [`PocState::compute`]
    /// (before any MMCO5 adjustment).
    pub fn update(&mut self, sh: &SliceHeader, poc: &Poc) {
        let mmco5 = sh.has_mmco5();
        if sh.nal_ref_idc != 0 {
            if mmco5 {
                self.prev_ref_msb = 0;
                self.prev_ref_lsb = poc.top.saturating_sub(poc.frame());
            } else {
                self.prev_ref_msb = poc.msb;
                self.prev_ref_lsb = sh.pic_order_cnt_lsb as i32;
            }
        }
        if mmco5 {
            self.prev_frame_num_offset = 0;
            self.prev_frame_num = 0;
        } else {
            self.prev_frame_num_offset = poc.frame_num_offset;
            self.prev_frame_num = sh.frame_num;
        }
    }

    /// PicOrderCnt of the "non-existing" frame `frame_num` of the frame_num gap process: that of a
    /// reference frame whose delta_pic_order_cnt are 0 (8.2.5.2). Type 0 gives these frames no
    /// order count and keeps them out of the lists that are ordered by it; it is 0 here.
    pub fn gap_frame_poc(&self, frame_num: u32, sps: &Sps) -> i32 {
        let frame_num_offset = self.frame_num_offset(false, frame_num, sps);
        match sps.pic_order_cnt_type {
            0 => 0,
            1 => {
                let [top, bottom] = frame_order_counts(expected_order_count(frame_num_offset, frame_num, true, sps), [0, 0], sps);
                top.min(bottom)
            }
            _ => 2i32.saturating_mul(frame_num_offset.saturating_add(frame_num as i32)),
        }
    }

    /// Account for a "non-existing" frame inferred by the frame_num gap process (8.2.5.2).
    pub fn update_gap_frame(&mut self, frame_num: u32, sps: &Sps) {
        let off = self.frame_num_offset(false, frame_num, sps);
        self.prev_frame_num_offset = off;
        self.prev_frame_num = frame_num;
    }
}

#[cfg(test)]
mod poc_tests {
    use super::*;
    use craft_media::bitstream::BitWriter;

    fn sps(poc_type: u32) -> Sps {
        let mut w = BitWriter::new();
        w.write_bits(66, 8);
        w.write_bits(0, 8);
        w.write_bits(30, 8);
        w.write_ue(0); // sps id
        w.write_ue(0); // log2_max_frame_num - 4
        w.write_ue(poc_type);
        match poc_type {
            0 => w.write_ue(0),
            _ => {
                w.write_bit(false);
                w.write_se(i32::MAX); // offset_for_non_ref_pic
                w.write_se(i32::MAX); // offset_for_top_to_bottom_field
                w.write_ue(1);
                w.write_se(i32::MAX);
            }
        }
        w.write_ue(1); // max_num_ref_frames
        w.write_bit(false);
        w.write_ue(0);
        w.write_ue(0);
        w.write_bit(true);
        w.write_bit(true);
        w.write_bit(false);
        w.write_bit(false);
        w.rbsp_trailing();
        Sps::parse(&w.finish()).expect("sps")
    }

    fn header(frame_num: u32, lsb: u32, delta_bottom: i32, delta: [i32; 2], nal_ref_idc: u8) -> SliceHeader {
        SliceHeader {
            nal_ref_idc,
            nal_unit_type: 1,
            idr: false,
            first_mb_in_slice: 0,
            slice_type_raw: 0,
            slice_type: SliceType::P,
            pps_id: 0,
            colour_plane_id: 0,
            frame_num,
            field_pic: false,
            bottom_field: false,
            idr_pic_id: 0,
            pic_order_cnt_lsb: lsb,
            delta_pic_order_cnt_bottom: delta_bottom,
            delta_pic_order_cnt: delta,
            redundant_pic_cnt: 0,
            direct_spatial_mv_pred: false,
            num_ref_idx_active: [1, 0],
            ref_pic_list_mod: [Vec::new(), Vec::new()],
            pred_weight_table: None,
            no_output_of_prior_pics: false,
            long_term_reference: false,
            adaptive_ref_pic_marking: false,
            mmcos: Vec::new(),
            cabac_init_idc: 0,
            slice_qp_delta: 0,
            sp_for_switch: false,
            slice_qs_delta: 0,
            disable_deblocking_filter_idc: 0,
            slice_alpha_c0_offset_div2: 0,
            slice_beta_offset_div2: 0,
            slice_group_change_cycle: 0,
            header_bits: 0,
        }
    }

    #[test]
    fn extreme_bottom_delta_saturates_instead_of_reversing_picture_order() {
        let sps = sps(0);
        let sh = header(0, 1, i32::MAX, [0, 0], 1);
        let poc = PocState::default().compute(&sh, &sps);
        assert_eq!((poc.top, poc.bottom), (1, i32::MAX));
    }

    /// Offsets and deltas are se(v) values that a stream may set anywhere in the i32 range.
    #[test]
    fn poc_does_not_overflow_on_extreme_deltas() {
        for poc_type in 0..=1 {
            let sps = sps(poc_type);
            for nal_ref_idc in [0, 1] {
                let mut state = PocState::default();
                for frame_num in 0..4 {
                    for delta in [i32::MIN, -1, 1, i32::MAX] {
                        let sh = header(frame_num, 5, delta, [delta, delta], nal_ref_idc);
                        let poc = state.compute(&sh, &sps);
                        let _ = poc.frame();
                        state.update(&sh, &poc);
                    }
                }
            }
        }
    }

    /// An MMCO5 reference picture can leave `prev_ref_lsb` far below zero; the next type 0
    /// picture's MSB comparison (`lsb - prev_lsb`) must not overflow.
    #[test]
    fn poc_type0_tolerates_negative_prev_ref_lsb() {
        let sps = sps(0);
        let sh = header(1, 5, 0, [0, 0], 1);
        let mut state = PocState { prev_ref_msb: i32::MAX, prev_ref_lsb: i32::MIN, ..PocState::default() };
        let poc = state.compute(&sh, &sps);
        let _ = poc.frame();
        state.update(&sh, &poc);
    }

    #[test]
    fn poc_type1_cancellation_happens_before_clamping() {
        let sps = sps(1);
        let sh = header(0, 0, 0, [-i32::MAX, 0], 1);
        let state = PocState { prev_frame_num_offset: 2, ..PocState::default() };
        let poc = state.compute(&sh, &sps);
        assert_eq!(poc.top, i32::MAX);
    }

    /// A "non-existing" frame has the order count of a reference frame without deltas (8.2.5.2),
    /// across a frame_num wrap too, and where the top field's count saturates.
    #[test]
    fn a_gap_frame_has_the_order_count_of_a_reference_frame() {
        for (poc_type, offsets, bottom_offset) in [(1, vec![4, 6], 3), (1, vec![4, 6], -3), (1, vec![i32::MAX, 1], -2), (2, vec![4, 6], 0)] {
            let mut sps = sps(1);
            sps.pic_order_cnt_type = poc_type;
            sps.offset_for_ref_frame = offsets;
            sps.offset_for_top_to_bottom_field = bottom_offset;
            let mut state = PocState::default();
            for frame_num in (0..16).chain(0..4) {
                let sh = header(frame_num, 0, 0, [0, 0], 1);
                let poc = state.compute(&sh, &sps);
                assert_eq!(state.gap_frame_poc(frame_num, &sps), poc.frame(), "type {poc_type} frame_num {frame_num}");
                state.update_gap_frame(frame_num, &sps);
            }
            assert!(state.prev_frame_num_offset > 0);
        }
    }

    #[test]
    fn poc_type1_saturates_only_after_wide_cycle_arithmetic_exceeds_i64() {
        let mut sps = sps(1);
        sps.offset_for_ref_frame = vec![i32::MAX; 255];
        let sh = header(u32::MAX, 0, 0, [0, 0], 1);
        let state = PocState { prev_frame_num_offset: i32::MAX, ..PocState::default() };
        let poc = state.compute(&sh, &sps);
        assert_eq!(poc.top, i32::MAX);
    }
}
