//! Top-level decoder: NAL dispatch, picture boundaries, POC, DPB and output.
//!
//! The calling thread parses headers and does all DPB / reference list bookkeeping (which only needs
//! header information). Macroblock decoding of each picture runs as a job — on a thread pool with the
//! `threads` feature — that publishes finished macroblock rows into the picture's shared [`Frame`];
//! jobs of later pictures block per row on the reference data they need, so several pictures decode
//! concurrently (frame-level parallelism).

use crate::h264::decode::dpb::{DecodedField, Dpb, Output, OutputMeta, RefMark};
use crate::h264::decode::error::{Error, Result, ensure, invalid, unsupported};
use crate::h264::decode::params::{Pps, Sps};
use crate::h264::decode::picture::{Frame, FrameRef, MbKind, MbState, Planes, RefPic, RefSrc, Stored, chroma_crop};
use crate::h264::decode::pixel::{PicFormat, Pixel};
use crate::h264::decode::slice::{NalHeader, Poc, PocState, SliceHeader, SliceType, is_new_picture, nal_type};
use crate::h264::decode::slicedec::{PicState, SliceDecoder};
use crate::h264::decode::transform::LevelScale;
use crate::h264::decode::{ChromaFormat, ColorInfo, DecodedPicture, Picture};
use craft_media::bitstream::{BitReader, annexb_nals, length_prefixed_nals, unescape_rbsp};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Most pictures one `decode` call may start: a chunk is an access unit, or a few in a transport
/// stream packet. Each picture is a full frame, and small slices make them cheap to ask for.
const MAX_PICTURES_PER_CALL: usize = 64;

/// The decoder supports at most 16 reference pictures, so constructing more
/// inferred gap pictures cannot improve a usable reference list.
const MAX_INFERRED_GAP_FRAMES: u32 = 16;

/// One slice of a picture job.
struct SliceJob {
    sh: SliceHeader,
    pps: Arc<Pps>,
    sps: Arc<Sps>,
    rbsp: Vec<u8>,
    refs: [Vec<RefPic>; 2],
    ls: Arc<LevelScale>,
}

/// A picture whose slices are being collected.
struct PendingPic {
    frame: FrameRef,
    sps: Arc<Sps>,
    first: SliceHeader,
    poc: Poc,
    pts: i64,
    key: bool,
    slices: Vec<SliceJob>,
}

/// Counters describing what the decoder has seen (useful to check test coverage).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecodeStats {
    pub pictures: u64,
    pub slices_cavlc: u64,
    pub slices_cabac: u64,
    pub slices_i: u64,
    pub slices_p: u64,
    pub slices_b: u64,
    pub mb_i4x4: u64,
    pub mb_i8x8: u64,
    pub mb_i16x16: u64,
    pub mb_pcm: u64,
    pub mb_p_skip: u64,
    pub mb_b_skip: u64,
    pub mb_b_direct16x16: u64,
    pub mb_inter: u64,
    /// Inter macroblocks using the 8x8 transform.
    pub mb_inter_8x8_transform: u64,
    pub mmco_ops: u64,
    pub long_term_marks: u64,
    pub frame_num_gaps: u64,
    pub weighted_slices: u64,
    pub temporal_direct_slices: u64,
    /// Non-reference pictures decoded in draft mode (deblocking skipped).
    pub draft_pictures: u64,
}

/// State shared with decoding jobs.
#[derive(Default)]
struct Shared {
    error: Mutex<Option<Error>>,
    stats: Mutex<DecodeStats>,
    /// Recycled picture buffers of 8-bit pictures.
    pool: Mutex<Vec<PicState<u8>>>,
    /// Recycled picture buffers of pictures with samples above 8 bits (`u16`).
    pool_wide: Mutex<Vec<PicState<u16>>>,
    /// Set by [`Decoder::reset`]: jobs still running stop at the next macroblock row.
    cancel: Arc<AtomicBool>,
    /// Jobs that panicked. Each also reports an internal error, which an earlier error can hide.
    panics: AtomicU64,
}

/// H.264 decoder.
pub struct Decoder {
    spss: Vec<Option<Arc<Sps>>>,
    ppss: Vec<Option<Arc<Pps>>>,
    nal_length_size: Option<usize>,
    dpb: Dpb<Stored>,
    poc_state: PocState,
    prev_ref_frame_num: u32,
    /// An MBAFF frame was refused since the last IDR picture that was started: the pictures after it lack a reference.
    frame_refused: bool,
    /// Pictures started by the current `decode` call (see [`MAX_PICTURES_PER_CALL`]).
    call_pictures: usize,
    pending: Option<PendingPic>,
    next_id: u32,
    active_sps: Option<Arc<Sps>>,
    ls_cache: Vec<(Arc<Pps>, Arc<LevelScale>)>,
    /// Pictures leaving the DPB, converted once their decoding job has finished.
    out_queue: VecDeque<Output<Stored>>,
    /// Queued entries per frame id and their summed bytes, kept in step with `out_queue` so the
    /// budget check does not rescan it.
    queued_ids: HashMap<u32, u64>,
    queued_bytes: u64,
    shared: Arc<Shared>,
    #[cfg(feature = "threads")]
    pool: Option<rayon::ThreadPool>,
    in_flight: VecDeque<FrameRef>,
    max_in_flight: usize,
    /// Bytes the picture store may take ([`crate::budget`]).
    memory_budget: u64,
    threads: usize,
    /// Maximum reconstructed luma samples in one picture.
    max_luma_samples: u64,
    /// Draft mode: skip deblocking of non-reference pictures ([`Decoder::set_draft`]).
    draft: bool,
    /// The current call is [`Decoder::decode_pictures`]: every format it handles is decoded, not
    /// only 8-bit 4:2:0.
    any_format: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// The worker threads [`Decoder::new`] uses: the available cores (at most 16) with the `threads`
/// feature on native targets, 1 otherwise.
pub fn default_threads() -> usize {
    #[cfg(all(feature = "threads", not(target_arch = "wasm32")))]
    {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(16)
    }
    #[cfg(not(all(feature = "threads", not(target_arch = "wasm32"))))]
    {
        1
    }
}

impl Decoder {
    /// A decoder using all available cores (with the `threads` feature).
    pub fn new() -> Self {
        Self::with_threads(default_threads())
    }

    /// A decoder using up to `threads` worker threads (1 = decode on the calling thread).
    pub fn with_threads(threads: usize) -> Self {
        crate::h264::decode::cavlc::init_tables();
        #[cfg(feature = "threads")]
        let pool = if threads > 1 && cfg!(not(target_arch = "wasm32")) {
            rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("h264-{i}")).build().ok()
        } else {
            None
        };
        #[cfg(feature = "threads")]
        let workers = if pool.is_some() { threads } else { 1 };
        #[cfg(not(feature = "threads"))]
        let workers = 1;
        Decoder {
            spss: vec![None; 32],
            ppss: vec![None; 256],
            nal_length_size: None,
            dpb: Dpb::new(),
            poc_state: PocState::default(),
            prev_ref_frame_num: 0,
            frame_refused: false,
            call_pictures: 0,
            pending: None,
            next_id: 1,
            active_sps: None,
            ls_cache: Vec::new(),
            out_queue: VecDeque::new(),
            queued_ids: HashMap::new(),
            queued_bytes: 0,
            shared: Arc::new(Shared::default()),
            #[cfg(feature = "threads")]
            pool,
            in_flight: VecDeque::new(),
            max_in_flight: threads.max(1) + 2,
            memory_budget: crate::budget::DECODE_MEMORY_BUDGET,
            threads: workers,
            max_luma_samples: super::params::MAX_LUMA_SAMPLES,
            draft: false,
            any_format: false,
        }
    }

    /// Worker threads decoding pictures (1: on the calling thread).
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Draft mode (off by default) for reduced-resolution playback: pictures submitted from now
    /// on that are non-reference pictures (`nal_ref_idc` 0) skip the deblocking filter (8.7).
    /// Nothing predicts from a non-reference picture (and deblocking never changes the motion
    /// data used for direct prediction), so every other picture stays bit-exact; the draft
    /// pictures themselves are approximate and flagged [`Picture::draft`]. Never use it for
    /// export or for a frame shown while paused.
    pub fn set_draft(&mut self, on: bool) {
        self.draft = on;
    }

    pub fn draft(&self) -> bool {
        self.draft
    }

    /// Forget the stream (parameter sets, `avcC` configuration, reference pictures and pending
    /// output) as if the decoder were new, e.g. to seek. Unlike making a new decoder, this keeps the
    /// worker threads, the draft setting and the recycled picture buffers, and the pictures still
    /// being decoded stop at their next macroblock row instead of running to the end.
    pub fn reset(&mut self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
        let pool = self.shared.pool.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        let pool_wide = self.shared.pool_wide.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        self.shared = Arc::new(Shared { pool: Mutex::new(pool), pool_wide: Mutex::new(pool_wide), ..Shared::default() });
        self.spss.fill(None);
        self.ppss.fill(None);
        self.nal_length_size = None;
        self.dpb = Dpb::new();
        self.poc_state = PocState::default();
        self.prev_ref_frame_num = 0;
        self.frame_refused = false;
        self.pending = None;
        self.active_sps = None;
        self.ls_cache.clear();
        self.out_queue.clear();
        self.queued_ids.clear();
        self.queued_bytes = 0;
    }

    /// Configure from an `avcC` (AVCDecoderConfigurationRecord) box payload.
    pub fn from_avcc(avcc: &[u8]) -> Result<Self> {
        let mut d = Decoder::new();
        d.configure_avcc(avcc)?;
        Ok(d)
    }

    /// Parse an `avcC` record: SPS/PPS and the NAL length size used by [`Decoder::decode`].
    pub fn configure_avcc(&mut self, avcc: &[u8]) -> Result<()> {
        ensure!(avcc.len() >= 7, "avcC too short");
        ensure!(avcc[0] == 1, "unsupported avcC version {}", avcc[0]);
        let mut pos = 5;
        let mut sets = Vec::new();
        let read_sets = |pos: &mut usize, count: usize, sets: &mut Vec<(usize, usize)>| -> Result<()> {
            for _ in 0..count {
                ensure!(*pos + 2 <= avcc.len(), "avcC truncated");
                let len = u16::from_be_bytes([avcc[*pos], avcc[*pos + 1]]) as usize;
                *pos += 2;
                ensure!(*pos + len <= avcc.len(), "avcC truncated");
                sets.push((*pos, len));
                *pos += len;
            }
            Ok(())
        };
        let nsps = (avcc[pos] & 0x1f) as usize;
        pos += 1;
        read_sets(&mut pos, nsps, &mut sets)?;
        ensure!(pos < avcc.len(), "avcC truncated");
        let npps = avcc[pos] as usize;
        pos += 1;
        read_sets(&mut pos, npps, &mut sets)?;
        // Every entry is checked before any is handled: a record that carries anything but an
        // SPS in its first list and a PPS in its second (a picture slice, say) starts no picture.
        for (i, (start, len)) in sets.iter().enumerate() {
            let nal = &avcc[*start..*start + *len];
            let header = nal.first().copied().ok_or_else(|| Error::Invalid("empty avcC parameter set".into()))?;
            let expected = if i < nsps { nal_type::SPS } else { nal_type::PPS };
            ensure!(header & 0x1f == expected, "avcC parameter set has NAL type {}, expected {expected}", header & 0x1f);
        }
        for (start, len) in sets {
            self.handle_nal(&avcc[start..start + len], 0)?;
        }
        self.nal_length_size = Some((avcc[4] & 3) as usize + 1);
        Ok(())
    }

    /// Length of NAL length prefixes (from avcC), or None for Annex-B input.
    pub fn nal_length_size(&self) -> Option<usize> {
        self.nal_length_size
    }

    /// Decode one access unit (all NAL units of one picture, Annex-B or length-prefixed per
    /// configuration; a byte stream with several complete access units is accepted too). Returns
    /// pictures that became ready for output, in output order; `pts` travels with the picture of
    /// this access unit through reordering.
    ///
    /// Only 8-bit 4:2:0 streams decode here; others fail as [`Error::Unsupported`]
    /// ([`Decoder::decode_pictures`] decodes 4:2:2 and higher bit depths too). Do not mix the two
    /// entry points on one stream: a picture of another format that an earlier
    /// `decode_pictures` call left queued (in the reorder buffer or the output queue) cannot be
    /// returned here. It is left out and reported as [`Error::Unsupported`] through
    /// [`Decoder::take_error`], which the next call also returns.
    pub fn decode(&mut self, data: &[u8], pts: i64) -> Result<Vec<Picture>> {
        self.any_format = false;
        self.decode_with(data, pts, make_picture)
    }

    /// [`Decoder::decode`] for any format the decoder handles: 4:2:0 and 4:2:2 (High 10, High
    /// 4:2:2 and the 8-bit profiles), 8 to 10 bits. 8-bit pictures (luma and chroma) have
    /// [`Plane::U8`](super::Plane::U8) planes, others [`Plane::U16`](super::Plane::U16).
    pub fn decode_pictures(&mut self, data: &[u8], pts: i64) -> Result<Vec<DecodedPicture>> {
        self.any_format = true;
        self.decode_with(data, pts, |o| Some(make_decoded_picture(o)))
    }

    /// Output all remaining pictures (end of stream) as [`DecodedPicture`]s, see
    /// [`Decoder::decode_pictures`].
    pub fn flush_pictures(&mut self) -> Vec<DecodedPicture> {
        self.flush_with(|o| Some(make_decoded_picture(o)))
    }

    /// Decode `data` and convert the pictures ready for output with `out` (`None` leaves one out,
    /// see [`Decoder::report_left_out`]).
    fn decode_with<P>(&mut self, data: &[u8], pts: i64, out: impl Fn(&Output<Stored>) -> Option<P>) -> Result<Vec<P>> {
        let nals = match self.nal_length_size {
            Some(n) => length_prefixed_nals(data, n)?,
            None => annexb_nals(data),
        };
        self.call_pictures = 0;
        let mut result = Ok(());
        for nal in nals {
            if let Err(e) = self.handle_nal(nal, pts) {
                result = Err(e);
                break;
            }
        }
        // The access unit is complete: hand its picture to a decoding job.
        self.submit_pending()?;
        if let Some(e) = self.take_error() {
            result = result.and(Err(e));
        }
        result?;
        // Return finished pictures without blocking on frames still being decoded (bounded latency).
        let max_queue = self.max_in_flight * 2;
        let mut pics = Vec::new();
        let mut left_out = 0;
        while let Some(o) = self.out_queue.front() {
            if !o.frame.is_complete() && self.out_queue.len() <= max_queue {
                break;
            }
            let Some(o) = self.pop_out() else { break };
            // (also the rows the crop leaves out: the error is recorded before the last row)
            o.frame.wait_complete();
            match out(&o) {
                Some(p) => pics.push(p),
                None => left_out += 1,
            }
        }
        self.report_left_out(left_out);
        Ok(pics)
    }

    /// Output all remaining pictures (end of stream). Pictures that are not 8-bit 4:2:0 (decoded
    /// by [`Decoder::decode_pictures`]) cannot be returned here: they are left out and reported as
    /// [`Error::Unsupported`] through [`Decoder::take_error`]; use [`Decoder::flush_pictures`]
    /// for streams that may hold them.
    pub fn flush(&mut self) -> Vec<Picture> {
        self.flush_with(make_picture)
    }

    /// Output all remaining pictures, converted with `out` while later ones still decode (`None`
    /// leaves one out, see [`Decoder::report_left_out`]).
    fn flush_with<P>(&mut self, out: impl Fn(&Output<Stored>) -> Option<P>) -> Vec<P> {
        let _ = self.submit_pending();
        let mut outs = Vec::new();
        self.dpb.flush(&mut outs);
        self.emit(outs);
        let mut left_out = 0;
        let pics: Vec<P> = std::iter::from_fn(|| self.pop_out())
            .filter_map(|o| {
                let p = out(&o);
                left_out += usize::from(p.is_none());
                p
            })
            .collect();
        self.report_left_out(left_out);
        while let Some(f) = self.in_flight.pop_front() {
            f.wait_complete();
        }
        pics
    }

    /// Decoding jobs that panicked so far (counted when the job ends: call after [`Decoder::flush`]).
    #[cfg(test)]
    pub(crate) fn caught_panics(&self) -> u64 {
        self.shared.panics.load(Ordering::Relaxed)
    }

    /// Report `n` pictures that [`Decoder::decode`] or [`Decoder::flush`] left out because they
    /// return 8-bit 4:2:0 pictures only, as an error for [`Decoder::take_error`] (unless an
    /// earlier one is still there).
    fn report_left_out(&self, n: usize) {
        if n == 0 {
            return;
        }
        if let Ok(mut slot) = self.shared.error.lock() {
            slot.get_or_insert(Error::Unsupported(format!(
                "{n} queued picture(s) not 8-bit 4:2:0 left out: Decoder::decode and Decoder::flush return 8-bit 4:2:0 pictures only (use Decoder::decode_pictures and Decoder::flush_pictures for this stream)"
            )));
        }
    }

    /// Statistics accumulated so far (macroblock counts include finished pictures only).
    pub fn stats(&self) -> DecodeStats {
        self.shared.stats.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn stat(&self, f: impl FnOnce(&mut DecodeStats)) {
        if let Ok(mut s) = self.shared.stats.lock() {
            f(&mut s);
        }
    }

    /// First error reported since the last call (also returned by [`Decoder::decode`]): by a
    /// decoding job, or for pictures [`Decoder::decode`] or [`Decoder::flush`] left out because
    /// they are not 8-bit 4:2:0. If there was an internal error after it, that one is returned
    /// instead. The error of a picture is there before the picture comes out, so none is missed
    /// after [`Decoder::flush`].
    pub fn take_error(&mut self) -> Option<Error> {
        self.shared.error.lock().ok().and_then(|mut e| e.take())
    }

    fn handle_nal(&mut self, nal: &[u8], pts: i64) -> Result<()> {
        if nal.is_empty() {
            return Ok(());
        }
        let hdr = NalHeader::parse(nal[0])?;
        match hdr.nal_unit_type {
            nal_type::SPS => {
                let sps = Sps::parse(&unescape_rbsp(&nal[1..]))?;
                let id = sps.id as usize;
                self.spss[id] = Some(Arc::new(sps));
            }
            nal_type::PPS => {
                let rbsp = unescape_rbsp(&nal[1..]);
                let spss: Vec<Option<Sps>> = self.spss.iter().map(|s| s.as_ref().map(|s| (**s).clone())).collect();
                let pps = Pps::parse(&rbsp, &spss)?;
                let id = pps.id as usize;
                self.ppss[id] = Some(Arc::new(pps));
            }
            nal_type::SLICE | nal_type::IDR => self.handle_slice(nal, hdr, pts)?,
            nal_type::SLICE_DPA | nal_type::SLICE_DPB | nal_type::SLICE_DPC => {
                return unsupported("data partitioning (Extended profile)");
            }
            nal_type::END_SEQ | nal_type::END_STREAM => self.submit_pending()?,
            // SEI, AUD, filler, SPS extension, prefix NAL, subset SPS, auxiliary and extension slices: skipped.
            _ => {}
        }
        Ok(())
    }

    fn level_scale(&mut self, pps: &Arc<Pps>) -> Arc<LevelScale> {
        if let Some((_, ls)) = self.ls_cache.iter().find(|(p, _)| Arc::ptr_eq(p, pps)) {
            return ls.clone();
        }
        let ls: Arc<LevelScale> = Arc::from(LevelScale::new(&pps.scaling));
        self.ls_cache.retain(|(p, _)| self.ppss.iter().flatten().any(|q| Arc::ptr_eq(p, q)));
        self.ls_cache.push((pps.clone(), ls.clone()));
        ls
    }

    fn handle_slice(&mut self, nal: &[u8], hdr: NalHeader, pts: i64) -> Result<()> {
        let rbsp = unescape_rbsp(&nal[1..]);
        let ppss = &self.ppss;
        let spss = &self.spss;
        let mut found: Option<(Arc<Pps>, Arc<Sps>)> = None;
        let (sh, _, _) = SliceHeader::parse(&rbsp, hdr, |id| {
            let pps = ppss[id as usize].as_ref().ok_or_else(|| Error::MissingParameterSet(format!("PPS {id}")))?;
            let sps = spss[pps.sps_id as usize].as_ref().ok_or_else(|| Error::MissingParameterSet(format!("SPS {}", pps.sps_id)))?;
            // Before the header fields that depend on the SPS: they are validated for the streams
            // we decode (a 10-bit slice may have a QP below 0), so a stream we cannot decode must
            // fail as unsupported here, not as invalid there (#626).
            sps.check_supported_with_limit(self.max_luma_samples, self.any_format)?;
            found = Some((pps.clone(), sps.clone()));
            Ok((&**pps, &**sps))
        })?;
        let Some((pps, sps)) = found else {
            return Err(Error::MissingParameterSet("PPS".into()));
        };
        if pps.num_slice_groups > 1 {
            return unsupported("slice groups (FMO)");
        }
        // An interlaced SPS (frame_mbs_only_flag 0) is accepted. Its frame pictures without
        // macroblock-adaptive frame/field coding decode like progressive ones (7.4.3: MbaffFrameFlag
        // is 0, every macroblock is a frame macroblock), and its field pictures as half-height
        // pictures of their own.
        if sps.mb_adaptive_frame_field && !sh.field_pic {
            self.frame_refused = true;
            return unsupported("interlaced MBAFF frames (mb_adaptive_frame_field_flag)");
        }
        if self.frame_refused && !sh.idr {
            return unsupported("field pictures after an MBAFF frame, which may be predicted from it");
        }
        if matches!(sh.slice_type, SliceType::Sp | SliceType::Si) {
            return unsupported("SP/SI slices");
        }
        if sh.redundant_pic_cnt > 0 {
            return Ok(()); // redundant slices are ignored
        }
        let new_pic = match &self.pending {
            None => true,
            Some(p) => is_new_picture(&p.first, &sh, &sps) || sh.first_mb_in_slice == 0 || !Arc::ptr_eq(&p.sps, &sps),
        };
        if new_pic {
            self.submit_pending()?;
            if sh.first_mb_in_slice != 0 && self.active_sps.is_none() {
                return invalid("stream does not start with the first slice of a picture");
            }
            self.start_picture(&sh, &sps, pts)?;
        }
        let ls = self.level_scale(&pps);
        let Some(pending) = self.pending.as_mut() else {
            return invalid("slice without a started picture");
        };
        let refs = self.dpb.build_field_ref_lists(&sh, pending.poc.frame(), sps.max_frame_num(), |e, parity| match parity {
            None => frame_ref(&e.frame, e.mark == RefMark::Long, e.poc, e.field_poc),
            Some(p) => field_ref(&e.frame, p, sh.bottom_field as usize, e.field_mark[p] == RefMark::Long, e.field_poc[p]),
        })?;
        if !sh.slice_type.is_intra() {
            ensure!(!refs[0].is_empty(), "no reference pictures available for inter slice");
            if sh.slice_type.is_b() {
                ensure!(!refs[1].is_empty(), "empty RefPicList1 in B slice");
            }
        }
        let weighted = (pps.weighted_pred && sh.slice_type.is_p()) || (pps.weighted_bipred_idc != 0 && sh.slice_type.is_b());
        let temporal = sh.slice_type.is_b() && !sh.direct_spatial_mv_pred;
        let (cabac, st, mmcos, lt) = (
            pps.entropy_coding_mode,
            sh.slice_type,
            sh.mmcos.len() as u64,
            sh.long_term_reference as u64 + sh.mmcos.iter().filter(|m| m.op == 3 || m.op == 6).count() as u64,
        );
        pending.slices.push(SliceJob { sh, pps, sps, rbsp, refs, ls });
        self.stat(|s| {
            if cabac {
                s.slices_cabac += 1;
            } else {
                s.slices_cavlc += 1;
            }
            match st {
                SliceType::I | SliceType::Si => s.slices_i += 1,
                SliceType::P | SliceType::Sp => s.slices_p += 1,
                SliceType::B => s.slices_b += 1,
            }
            s.weighted_slices += weighted as u64;
            s.temporal_direct_slices += temporal as u64;
            s.mmco_ops += mmcos;
            s.long_term_marks += lt;
        });
        Ok(())
    }

    /// Cap the bytes of decoded pictures (current, references, in flight) this decoder may hold.
    pub fn set_memory_budget(&mut self, bytes: u64) {
        self.memory_budget = bytes;
    }

    /// Set the maximum luma sample count allowed in a single decoded picture.
    ///
    /// The default is 2^25 samples. This is a per-picture geometry guard; the separate
    /// memory budget controls aggregate decoded picture storage.
    pub fn set_max_picture_luma_samples(&mut self, samples: u64) {
        self.max_luma_samples = samples;
    }

    /// Refuse an SPS whose pictures would not fit the memory budget, before anything is allocated.
    fn check_budget(&self, sps: &Sps) -> Result<()> {
        let chroma = sps.chroma_array_type();
        let shape = crate::budget::PictureShape {
            width: u64::from(sps.width()),
            height: u64::from(sps.height()),
            shift_x: u32::from(chroma != 3),
            shift_y: u32::from(chroma == 1),
            chroma_planes: if chroma == 0 { 0 } else { 2 },
            bytes_per_sample: pic_format(sps).sample_bytes(),
        };
        // Pictures already held count at their own size, not the incoming SPS's: after a
        // resolution change, larger pictures of the old size can still be in the DPB or waiting
        // for output (one decode call may carry many access units). A buffer shared with a DPB
        // entry is counted once.
        let pic = shape.bytes().unwrap_or(u64::MAX);
        // Queued bytes minus the queue entries that share a DPB frame (each distinct DPB frame once).
        let mut ids: Vec<(u32, u64)> = self.dpb.entries.iter().map(|e| (e.frame.id(), e.frame.bytes())).collect();
        ids.sort_unstable();
        ids.dedup();
        let shared = ids.iter().fold(0u64, |n, (id, b)| n.saturating_add(self.queued_ids.get(id).copied().unwrap_or(0).saturating_mul(*b)));
        let queued = self.queued_bytes.saturating_sub(shared);
        // (a field held for direct output, C.4.5.2, counts with the DPB)
        let in_dpb = self.dpb.entries.iter().fold(self.dpb.held().map_or(0, |f| f.bytes()), |n, e| n.saturating_add(e.frame.bytes()));
        let dpb = sps.max_dpb_frames().max(self.dpb.entries.len()) as u64;
        // The DPB (the larger of its new slots and what it holds now), the picture being decoded,
        // and what is in flight or queued.
        let bytes = pic.saturating_mul(dpb).max(in_dpb).saturating_add(pic).saturating_add(pic.saturating_mul(self.max_in_flight as u64).max(queued));
        ensure!(bytes <= self.memory_budget, "{}x{} pictures with {bytes} bytes in the decoder exceed the memory budget", sps.width(), sps.height());
        Ok(())
    }

    fn start_picture(&mut self, sh: &SliceHeader, sps: &Arc<Sps>, pts: i64) -> Result<()> {
        self.check_budget(sps)?;
        self.call_pictures += 1;
        if self.call_pictures > MAX_PICTURES_PER_CALL {
            return Err(Error::Invalid("too many pictures in one chunk".into()));
        }
        // Activate SPS; a change of resolution or sample format flushes the DPB. The pictures before
        // the change are output even when an IDR picture asks for none (C.4.4 infers
        // no_output_of_prior_pics_flag 1 for the HRD there; its NOTE 3 asks decoders to do better).
        let fmt = pic_format(sps);
        let changed = match &self.active_sps {
            None => true,
            Some(a) => a.width() != sps.width() || a.height() != sps.height() || a.max_dpb_frames() != sps.max_dpb_frames() || pic_format(a) != fmt,
        };
        if changed && self.active_sps.is_some() {
            let mut outs = Vec::new();
            self.dpb.flush(&mut outs);
            self.emit(outs);
            self.dpb.entries.clear();
        }
        self.active_sps = Some(sps.clone());
        self.dpb.capacity = sps.max_dpb_frames();
        self.dpb.max_reorder = sps.max_num_reorder_frames().min(self.dpb.capacity);
        self.dpb.poc_type0 = sps.pic_order_cnt_type == 0;
        let mb_w = sps.pic_width_in_mbs as usize;
        let mb_h = sps.frame_height_in_mbs() as usize;
        if sh.idr {
            let mut outs = Vec::new();
            self.dpb.idr(sh.no_output_of_prior_pics, &mut outs);
            self.emit(outs);
            self.prev_ref_frame_num = 0;
            // here, past every check that can refuse the IDR picture: the old references are gone
            self.frame_refused = false;
        } else {
            let max = sps.max_frame_num();
            if sh.frame_num != self.prev_ref_frame_num && sh.frame_num != (self.prev_ref_frame_num + 1) % max {
                let gap = (sh.frame_num + max - self.prev_ref_frame_num - 1) % max;
                if gap > MAX_INFERRED_GAP_FRAMES {
                    return Err(Error::Invalid("frame number gap exceeds the supported reference limit".into()));
                }
                // frame_num gap (8.2.5.2): insert "non-existing" frames. Their samples are never used by
                // conforming streams; copy the latest decoded frame for concealment.
                let meta = Arc::new(output_meta(sps, pts, false));
                let next_id = &mut self.next_id;
                let poc_state = Cell::new(self.poc_state);
                let last = self.dpb.entries.iter().filter(|e| !e.non_existing).max_by_key(|e| e.frame.id()).map(|e| e.frame.clone());
                let mut make = |fnum: u32| {
                    let id = *next_id;
                    *next_id += 1;
                    let frame = if fmt.wide() {
                        gap_frame::<u16>(id, last.as_ref(), (mb_w, mb_h), fmt)
                    } else {
                        gap_frame::<u8>(id, last.as_ref(), (mb_w, mb_h), fmt)
                    };
                    (Stored::Frame(Arc::new(frame)), poc_state.get().gap_frame_poc(fnum, sps), meta.clone())
                };
                let mut upd = |fnum: u32| {
                    let mut state = poc_state.get();
                    state.update_gap_frame(fnum, sps);
                    poc_state.set(state);
                };
                self.shared.stats.lock().map(|mut s| s.frame_num_gaps += 1).ok();
                self.dpb.fill_frame_num_gap(self.prev_ref_frame_num, sh.frame_num, max, sps.max_num_ref_frames as usize, &mut make, &mut upd);
                self.poc_state = poc_state.get();
                self.prev_ref_frame_num = (sh.frame_num + max - 1) % max;
            }
        }
        let poc = self.poc_state.compute(sh, sps);
        // The picture decodes with its own order count; MMCO 5 makes it relative to itself
        // (tempPicOrderCnt) only after decoding, when it is stored (8.2.1).
        let frame_poc = poc.frame();
        let id = self.next_id;
        self.next_id += 1;
        // A field is a picture of its own with every other line of the frame (frame_height_in_mbs
        // is even when frame_mbs_only_flag is 0).
        let pic_mb_h = if sh.field_pic { mb_h / 2 } else { mb_h };
        let frame = Arc::new(Frame::new(id, frame_poc, mb_w, pic_mb_h, fmt));
        self.pending = Some(PendingPic { frame, sps: sps.clone(), first: sh.clone(), poc, pts, key: sh.idr, slices: Vec::new() });
        Ok(())
    }

    /// Start decoding the pending picture and do its reference marking / DPB insertion.
    fn submit_pending(&mut self) -> Result<()> {
        let Some(p) = self.pending.take() else { return Ok(()) };
        let PendingPic { frame, sps, first, poc, pts, key, slices } = p;
        let draft = self.draft && first.nal_ref_idc == 0;
        self.dispatch(frame.clone(), slices, draft);
        self.poc_state.update(&first, &poc);
        if first.nal_ref_idc != 0 {
            self.prev_ref_frame_num = if first.has_mmco5() { 0 } else { first.frame_num };
        }
        let meta = Arc::new(OutputMeta { draft, ..output_meta(&sps, pts, key) });
        let mut outs = Vec::new();
        let limits = (sps.max_frame_num(), sps.max_num_ref_frames as usize);
        let stored = if first.field_pic {
            let parity = first.bottom_field as usize;
            let fpoc = if first.has_mmco5() { 0 } else { frame.poc };
            let mut fields = [None, None];
            fields[parity] = Some(frame.clone());
            let size = (frame.mb_w, frame.mb_h());
            let fits = |stored: &Stored| stored.pictures().all(|f| (f.mb_w, f.mb_h()) == size);
            let field = DecodedField { frame: Stored::Fields(fields), poc: fpoc, meta };
            self.dpb.store_field(&first, field, limits, &mut outs, fits, |stored, _| {
                if let Stored::Fields(f) = stored {
                    f[parity] = Some(frame);
                }
            })
        } else {
            // MMCO5 makes both field order counts relative to the frame's (8.2.1).
            let base = if first.has_mmco5() { poc.frame() } else { 0 };
            let field_poc = [poc.top.saturating_sub(base), poc.bottom.saturating_sub(base)];
            self.dpb.store_frame(&first, Stored::Frame(frame), field_poc, limits, meta, &mut outs)
        };
        // pictures output before a failure still go out
        self.emit(outs);
        stored
    }

    fn dispatch(&mut self, frame: FrameRef, slices: Vec<SliceJob>, draft: bool) {
        let shared = self.shared.clone();
        #[cfg(feature = "threads")]
        if let Some(pool) = &self.pool {
            self.in_flight.retain(|f| !f.is_published(f.mb_h() - 1));
            while self.in_flight.len() >= self.max_in_flight {
                if let Some(f) = self.in_flight.pop_front() {
                    f.wait_complete();
                }
            }
            self.in_flight.push_back(frame.clone());
            pool.spawn_fifo(move || run_job(frame, slices, &shared, draft));
            return;
        }
        run_job(frame, slices, &shared, draft);
    }

    fn emit(&mut self, outs: Vec<Output<Stored>>) {
        for o in &outs {
            *self.queued_ids.entry(o.frame.id()).or_insert(0) += 1;
            self.queued_bytes = self.queued_bytes.saturating_add(o.frame.bytes());
        }
        self.out_queue.extend(outs);
    }

    fn pop_out(&mut self) -> Option<Output<Stored>> {
        let o = self.out_queue.pop_front()?;
        if let Some(n) = self.queued_ids.get_mut(&o.frame.id()) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.queued_ids.remove(&o.frame.id());
            }
        }
        self.queued_bytes = self.queued_bytes.saturating_sub(o.frame.bytes());
        Some(o)
    }

    /// Recycled picture buffers held: of 8-bit pictures, and of pictures with wider samples.
    #[cfg(test)]
    pub(super) fn recycled_buffers(&self) -> (usize, usize) {
        let narrow = self.shared.pool.lock().map(|p| p.len()).unwrap_or(0);
        let wide = self.shared.pool_wide.lock().map(|p| p.len()).unwrap_or(0);
        (narrow, wide)
    }
}

/// The sample layout of the pictures of `sps`.
fn pic_format(sps: &Sps) -> PicFormat {
    PicFormat {
        c422: sps.chroma_array_type() == 2,
        bit_depth_luma: sps.bit_depth_luma.clamp(8, 14) as u8,
        bit_depth_chroma: sps.bit_depth_chroma.clamp(8, 14) as u8,
    }
}

/// A "non-existing" frame for a frame_num gap (8.2.5.2): never used by conforming streams; a copy
/// of the latest decoded frame `last` (gray without one of the same size and format) conceals.
fn gap_frame<T: Pixel>(id: u32, last: Option<&Stored>, (mb_w, mb_h): (usize, usize), fmt: PicFormat) -> Frame {
    let planes = match last {
        Some(f) if f.mb_size() == (mb_w, mb_h) && f.format() == fmt => {
            let mut p = Planes::<T>::new(mb_w * 16, mb_h * 16, fmt);
            let (y, u, v) = f.copy_cropped((0, 0, mb_w * 16, mb_h * 16));
            p.y = y;
            p.cb = u;
            p.cr = v;
            p
        }
        _ => Planes::gray(mb_w * 16, mb_h * 16, fmt),
    };
    Frame::from_planes(id, 0, &planes)
}

/// Decode all slices of one picture and publish its rows.
fn run_job(frame: FrameRef, slices: Vec<SliceJob>, shared: &Shared, draft: bool) {
    // Buffers of the other sample type cannot be reused: free them when the stream switches type.
    if frame.fmt.wide() {
        if let Ok(mut p) = shared.pool.lock() {
            p.clear();
        }
        run_job_t::<u16>(frame, slices, shared, draft, &shared.pool_wide);
    } else {
        if let Ok(mut p) = shared.pool_wide.lock() {
            p.clear();
        }
        run_job_t::<u8>(frame, slices, shared, draft, &shared.pool);
    }
}

fn run_job_t<T: Pixel>(frame: FrameRef, slices: Vec<SliceJob>, shared: &Shared, draft: bool, pool: &Mutex<Vec<PicState<T>>>) {
    // The picture state is set up inside the guard too: a panic there must not escape the job.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let reuse = pool.lock().ok().and_then(|mut p| p.pop());
        let mut pic = match reuse {
            Some(mut p) if p.mb_w == frame.mb_w && p.mb_h == frame.mb_h() && p.planes.fmt == frame.fmt => {
                p.reset(frame.clone());
                p
            }
            _ => PicState::new(frame.clone()),
        };
        pic.skip_deblock = draft;
        pic.cancel = Some(shared.cancel.clone());
        let mut first_err = None;
        for s in &slices {
            if pic.cancelled() {
                break;
            }
            if let Err(e) = decode_slice(s, &mut pic) {
                first_err.get_or_insert(e);
            }
        }
        if pic.cancelled() {
            // Nothing will show this picture: publish the remaining rows as they are.
            pic.skip_deblock = true;
        }
        // before the last row: whoever waits for the picture finds its error
        if let (Some(e), Ok(mut slot)) = (first_err, shared.error.lock()) {
            slot.get_or_insert(e);
        }
        pic.flush_rows(true);
        pic
    }));
    let pic = match result {
        Ok(pic) => Some(pic),
        Err(_) => {
            shared.panics.fetch_add(1, Ordering::Relaxed);
            // (an error of damaged data must not hide this one)
            if let Ok(mut slot) = shared.error.lock() {
                *slot = Some(Error::Invalid("internal error while decoding a picture".into()));
            }
            // Make sure readers never block on this frame.
            let fallback = Planes::<T>::gray(frame.width, frame.height, frame.fmt);
            let blank = vec![MbState::default(); frame.mb_w * frame.mb_h()];
            for r in 0..frame.mb_h() {
                if !frame.is_published(r) {
                    frame.publish(r, Frame::make_row(&fallback, r, &blank, &|_, _, _| u64::MAX));
                }
            }
            None
        }
    };
    if let Ok(mut s) = shared.stats.lock() {
        s.pictures += 1;
        s.draft_pictures += draft as u64;
        for st in pic.iter().flat_map(|pic| &pic.mbs) {
            match st.kind {
                MbKind::I4x4 => s.mb_i4x4 += 1,
                MbKind::I8x8 => s.mb_i8x8 += 1,
                MbKind::I16x16 => s.mb_i16x16 += 1,
                MbKind::IPcm => s.mb_pcm += 1,
                MbKind::PSkip => s.mb_p_skip += 1,
                MbKind::BSkip => s.mb_b_skip += 1,
                MbKind::BDirect16x16 => s.mb_b_direct16x16 += 1,
                MbKind::Inter => s.mb_inter += 1,
                MbKind::None => {}
            }
            if st.transform_8x8 && !st.kind.is_intra() {
                s.mb_inter_8x8_transform += 1;
            }
        }
    }
    if let (Some(pic), Ok(mut p)) = (pic, pool.lock())
        && p.len() < 4
    {
        p.push(pic);
    }
}

fn decode_slice<T: Pixel>(s: &SliceJob, pic: &mut PicState<T>) -> Result<()> {
    let mut sd = SliceDecoder::new(&s.sh, &s.pps, &s.sps, pic, &s.refs, &s.ls)?;
    if s.pps.entropy_coding_mode {
        sd.decode_cabac(&s.rbsp)
    } else {
        let mut r = BitReader::new(&s.rbsp);
        r.seek_bits(s.sh.header_bits);
        sd.decode_cavlc(&mut r)
    }
}

/// A stored picture as a reference of a frame: the frame itself, or a field pair woven. A
/// non-paired field (only reachable through the fallback for missing list entries of
/// non-conforming streams) stands for both fields, so it has the height of a frame.
fn frame_ref(stored: &Stored, long_term: bool, poc: i32, field_poc: [i32; 2]) -> RefPic {
    let src = match stored {
        Stored::Frame(f) => RefSrc::Whole(f.clone()),
        Stored::Fields([Some(t), Some(b)]) => RefSrc::Pair(t.clone(), b.clone()),
        Stored::Fields([Some(f), None] | [None, Some(f)]) => RefSrc::Pair(f.clone(), f.clone()),
        Stored::Fields([None, None]) => RefSrc::Whole(Arc::new(Frame::from_planes(0, poc, &Planes::<u8>::gray(16, 16, PicFormat::default())))),
    };
    RefPic::new(src, long_term, poc, field_poc, stored.view_key(None))
}

/// Field `parity` of a stored picture as a reference of a field of parity `cur`: a field of a
/// frame, or a decoded field. A missing field (only reachable through the fallback for missing
/// list entries of non-conforming streams) is replaced by the other one, whose parity then sets
/// the view key and the chroma offset.
fn field_ref(stored: &Stored, parity: usize, cur: usize, long_term: bool, poc: i32) -> RefPic {
    let (src, parity) = match stored {
        Stored::Frame(f) => (RefSrc::FieldOf(f.clone(), parity), parity),
        Stored::Fields(fields) => match [parity, parity ^ 1].into_iter().find_map(|p| fields[p].as_ref().map(|f| (f, p))) {
            Some((f, p)) => (RefSrc::Whole(f.clone()), p),
            None => (RefSrc::Whole(Arc::new(Frame::from_planes(0, poc, &Planes::<u8>::gray(16, 16, PicFormat::default())))), parity),
        },
    };
    let mut r = RefPic::new(src, long_term, poc, [poc; 2], stored.view_key(Some(parity)));
    // Table 8-10: a top field referencing a bottom field moves chroma up by a quarter chroma
    // sample (-2 in 1/8 units), a bottom field referencing a top field down.
    r.chroma_dy = match (parity, cur) {
        (1, 0) => -2,
        (0, 1) => 2,
        _ => 0,
    };
    r
}

fn output_meta(sps: &Sps, pts: i64, key: bool) -> OutputMeta {
    let vui = sps.vui.clone().unwrap_or_default();
    OutputMeta {
        pts,
        key,
        crop: sps.crop_rect(),
        full_range: vui.full_range,
        colour_primaries: vui.colour_primaries,
        transfer_characteristics: vui.transfer_characteristics,
        matrix_coefficients: vui.matrix_coefficients,
        sar: vui.sar,
        draft: false,
    }
}

/// The output picture of `o` for [`Decoder::decode`]: `None` for a picture that is not 8-bit
/// 4:2:0.
fn make_picture(o: &Output<Stored>) -> Option<Picture> {
    if o.frame.format() != PicFormat::default() {
        return None;
    }
    let (cx, cy, cw, ch) = o.meta.crop;
    let (cx, cy, cw, ch) = (cx as usize, cy as usize, cw as usize, ch as usize);
    let (y, u, v) = o.frame.copy_cropped::<u8>((cx, cy, cw, ch));
    let (ccw, cch) = (cw.div_ceil(2), ch.div_ceil(2));
    Some(Picture {
        width: cw as u32,
        height: ch as u32,
        chroma_width: ccw as u32,
        chroma_height: cch as u32,
        y,
        u,
        v,
        y_stride: cw,
        uv_stride: ccw,
        pts: o.meta.pts,
        poc: o.poc,
        key: o.meta.key,
        color: ColorInfo {
            full_range: o.meta.full_range,
            primaries: o.meta.colour_primaries,
            transfer: o.meta.transfer_characteristics,
            matrix: o.meta.matrix_coefficients,
        },
        sar: o.meta.sar,
        draft: o.meta.draft,
        structure: o.frame.structure(),
    })
}

/// The output picture of `o` for [`Decoder::decode_pictures`].
fn make_decoded_picture(o: &Output<Stored>) -> DecodedPicture {
    let fmt = o.frame.format();
    let (cx, cy, cw, ch) = o.meta.crop;
    let crop = (cx as usize, cy as usize, cw as usize, ch as usize);
    let (y, u, v) = if fmt.wide() {
        let (y, u, v) = o.frame.copy_cropped::<u16>(crop);
        (u16::into_plane(y), u16::into_plane(u), u16::into_plane(v))
    } else {
        let (y, u, v) = o.frame.copy_cropped::<u8>(crop);
        (u8::into_plane(y), u8::into_plane(u), u8::into_plane(v))
    };
    let (_, _, ccw, cch) = chroma_crop(crop, fmt);
    DecodedPicture {
        width: cw,
        height: ch,
        chroma_width: ccw as u32,
        chroma_height: cch as u32,
        chroma: if fmt.c422 { ChromaFormat::C422 } else { ChromaFormat::C420 },
        bit_depth: u32::from(fmt.bit_depth_luma),
        bit_depth_chroma: u32::from(fmt.bit_depth_chroma),
        y,
        u,
        v,
        y_stride: crop.2,
        uv_stride: ccw,
        pts: o.meta.pts,
        poc: o.poc,
        key: o.meta.key,
        color: ColorInfo {
            full_range: o.meta.full_range,
            primaries: o.meta.colour_primaries,
            transfer: o.meta.transfer_characteristics,
            matrix: o.meta.matrix_coefficients,
        },
        sar: o.meta.sar,
        draft: o.meta.draft,
        structure: o.frame.structure(),
    }
}
