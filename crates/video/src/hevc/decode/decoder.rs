//! Top-level decoder: NAL dispatch, picture boundaries, POC / RPS / DPB management and output.
//!
//! The calling thread parses parameter sets and slice headers and does all POC, RPS and DPB
//! bookkeeping. The CTU layer of each picture runs as a job (on a thread pool with the `threads`
//! feature) that publishes finished CTB rows into the picture's shared [`Frame`]; jobs of later pictures
//! block per row on the reference data they read, so several pictures decode concurrently.

use crate::hevc::decode::dpb::{Dpb, Output, OutputMeta, PocState, RefPicSet, build_ref_lists};
use crate::hevc::decode::error::{Error, Result, ensure, invalid, unsupported};
#[cfg(feature = "threads")]
use crate::hevc::decode::parallel_scratch::ScratchBudget;
use crate::hevc::decode::params::{Layout, Pps, Sps, Vps};
use crate::hevc::decode::picture::{Frame, FrameRef, Sample, stores_u8};
use crate::hevc::decode::slice::{NalHeader, SliceHeader, nal_type};
use crate::hevc::decode::slicedec::{Blk, F_INTRA, F_SKIP, PicState, SliceDecoder, SliceJob, prepare_slices};
use crate::hevc::decode::{ChromaFormat, ColorInfo, Picture};
use craft_media::bitstream::{annexb_nals, length_prefixed_nals, unescape_rbsp};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

/// Completed pictures failed `decode` calls leave queued for the next call (older ones are dropped),
/// besides those an earlier successful call left queued.
const MAX_QUEUED_AFTER_ERROR: usize = 32;
/// Most pictures one `decode` call may start: a chunk is an access unit, or a few in a transport
/// stream packet. Each picture is a full frame, and small slices make them cheap to ask for.
const MAX_PICTURES_PER_CALL: usize = 64;

/// A picture whose slices are being collected.
struct PendingPic {
    frame: FrameRef,
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    layout: Arc<Layout>,
    /// Header of the latest independent slice segment (for dependent slice segments).
    last_sh: SliceHeader,
    first_sh: SliceHeader,
    rps: RefPicSet<FrameRef>,
    poc: i32,
    output: bool,
    meta: Arc<OutputMeta>,
    slices: Vec<SliceJob>,
}

/// Counters describing what the decoder has seen (useful to check test coverage).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecodeStats {
    pub pictures: u64,
    pub slices_i: u64,
    pub slices_p: u64,
    pub slices_b: u64,
    pub dependent_slices: u64,
    pub idr: u64,
    pub cra: u64,
    pub skipped_rasl: u64,
    pub intra_4x4_blocks: u64,
    pub skip_4x4_blocks: u64,
    pub inter_4x4_blocks: u64,
    pub weighted_slices: u64,
    pub tmvp_slices: u64,
    pub sao_slices: u64,
    pub deblock_disabled_slices: u64,
    pub tiles_pictures: u64,
    pub wpp_pictures: u64,
    pub scaling_list_pictures: u64,
    pub transform_skip_pictures: u64,
    pub long_term_slices: u64,
    pub missing_refs: u64,
    /// Pictures decoded in draft mode without in-loop filters ([`Decoder::set_draft`]).
    pub draft_pictures: u64,
    /// Pictures decoded through the thread-pool job: wavefront rows or tiles decoded by several
    /// threads, or other pictures parsed in order on the job thread with their in-loop filters on
    /// other threads.
    pub parallel_pictures: u64,
}

/// State shared by the decoder and its decoding jobs.
pub(crate) struct Shared {
    stats: Mutex<DecodeStats>,
    #[cfg(feature = "threads")]
    pub(super) scratch: Arc<ScratchBudget>,
}

/// Set by a picture's decoding job when it has reported: the first error it found. The decoder
/// waits for these in the order the jobs started ([`Decoder::collect_oldest`]).
pub(crate) type Outcome = Arc<OnceLock<Option<Error>>>;

impl Shared {
    /// A picture is done: count it and its blocks, then leave its first error in `outcome`. The
    /// statistics come first, so they count the picture once the decoder has collected it.
    pub(crate) fn report<S: Sample>(&self, pic: Option<&PicState<S>>, err: Option<Error>, parallel: bool, outcome: &Outcome) {
        {
            let mut s = self.stats.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            s.pictures += 1;
            s.parallel_pictures += parallel as u64;
            let [intra, skip, inter] = pic.map_or([0; 3], |pic| block_counts(&pic.blk));
            s.intra_4x4_blocks += intra;
            s.skip_4x4_blocks += skip;
            s.inter_4x4_blocks += inter;
        }
        // set once: should a split picture report twice (a panic after it finished), the first stands
        let _ = outcome.set(err);
    }
}

/// H.265 / HEVC decoder.
pub struct Decoder {
    vpss: Vec<Option<Arc<Vps>>>,
    spss: Vec<Option<Arc<Sps>>>,
    ppss: Vec<Option<Arc<Pps>>>,
    nal_length_size: Option<usize>,
    dpb: Dpb<FrameRef>,
    poc_state: PocState,
    pending: Option<PendingPic>,
    next_id: u32,
    active_sps: Option<Arc<Sps>>,
    /// One lazily allocated gray backing for unavailable references in the active format.
    gray_reference: Option<Frame>,
    first_picture: bool,
    /// Pictures started by the current `decode` call (see [`MAX_PICTURES_PER_CALL`]).
    call_pictures: usize,
    after_eos: bool,
    /// RASL pictures associated with the last IRAP are skipped (it had NoRaslOutputFlag = 1).
    skip_rasl: bool,
    layout_cache: Vec<(Arc<Pps>, Arc<Sps>, Arc<Layout>, Option<Arc<Vec<Vec<u8>>>>)>,
    out_queue: VecDeque<Output<FrameRef>>,
    /// Pictures at the front of `out_queue` that the last successful `decode` call left there
    /// because they were still being decoded. Which ones depends on thread timing, so a failed
    /// call never drops them.
    held_over: usize,
    shared: Arc<Shared>,
    /// The first error of a collected job, not returned yet.
    error: Option<Error>,
    #[cfg(feature = "threads")]
    pool: Option<rayon::ThreadPool>,
    in_flight: VecDeque<FrameRef>,
    max_in_flight: usize,
    /// The outcomes of the jobs not collected yet, oldest first.
    outcomes: VecDeque<Outcome>,
    /// Bytes the picture store may take ([`crate::budget`]).
    memory_budget: u64,
    /// Threads a picture may use beyond its own job (0 without a pool).
    helpers: usize,
    /// Decode inside pictures on several threads: None = with 4 threads or more.
    intra_parallel: Option<bool>,
    draft: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Pool threads beyond a picture's own job from which pictures are also decoded in parallel
/// inside (wavefront rows, tiles, in-loop filters next to parsing) by default.
const MIN_INTRA_HELPERS: usize = 3;

fn default_threads() -> usize {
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
        #[cfg(feature = "threads")]
        let pool = if threads > 1 && cfg!(not(target_arch = "wasm32")) {
            rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("hevc-{i}")).build().ok()
        } else {
            None
        };
        #[cfg(feature = "threads")]
        let helpers = if pool.is_some() { threads - 1 } else { 0 };
        #[cfg(not(feature = "threads"))]
        let helpers = 0;
        Decoder {
            vpss: vec![None; 16],
            spss: vec![None; 16],
            ppss: vec![None; 64],
            nal_length_size: None,
            dpb: Dpb::default(),
            poc_state: PocState::default(),
            pending: None,
            next_id: 1,
            active_sps: None,
            gray_reference: None,
            first_picture: true,
            call_pictures: 0,
            after_eos: false,
            skip_rasl: false,
            layout_cache: Vec::new(),
            out_queue: VecDeque::new(),
            held_over: 0,
            shared: Arc::new(Shared {
                stats: Mutex::default(),
                #[cfg(feature = "threads")]
                scratch: Arc::new(ScratchBudget::new(2 * threads.min(64))),
            }),
            error: None,
            #[cfg(feature = "threads")]
            pool,
            in_flight: VecDeque::new(),
            max_in_flight: threads.max(1) + 2,
            outcomes: VecDeque::new(),
            memory_budget: crate::budget::DECODE_MEMORY_BUDGET,
            helpers,
            intra_parallel: None,
            draft: false,
        }
    }

    /// Configure from an `hvcC` (HEVCDecoderConfigurationRecord) box payload.
    pub fn from_hvcc(hvcc: &[u8]) -> Result<Self> {
        let mut d = Decoder::new();
        d.configure_hvcc(hvcc)?;
        Ok(d)
    }

    /// Parse an `hvcC` record: parameter-set arrays and the NAL length size used by [`Decoder::decode`].
    pub fn configure_hvcc(&mut self, hvcc: &[u8]) -> Result<()> {
        ensure!(hvcc.len() >= 23, "hvcC too short");
        ensure!(hvcc[0] == 1, "unsupported hvcC version {}", hvcc[0]);
        let num_arrays = hvcc[22] as usize;
        // Two passes: the first checks every array, so a record that carries anything but
        // parameter sets and SEI (a picture slice, say) is refused before any NAL is handled.
        for pass in 0..2 {
            let mut pos = 23;
            for _ in 0..num_arrays {
                ensure!(pos <= hvcc.len() && hvcc.len() - pos >= 3, "hvcC truncated");
                let array_type = hvcc[pos] & 0x3f;
                let n = u16::from_be_bytes([hvcc[pos + 1], hvcc[pos + 2]]) as usize;
                pos += 3;
                for _ in 0..n {
                    ensure!(pos <= hvcc.len() && hvcc.len() - pos >= 2, "hvcC truncated");
                    let len = u16::from_be_bytes([hvcc[pos], hvcc[pos + 1]]) as usize;
                    pos += 2;
                    ensure!(len <= hvcc.len() - pos, "hvcC truncated");
                    let nal = &hvcc[pos..pos + len];
                    if pass == 0 {
                        let header = NalHeader::parse(nal)?;
                        ensure!(
                            [nal_type::VPS, nal_type::SPS, nal_type::PPS, nal_type::PREFIX_SEI, nal_type::SUFFIX_SEI].contains(&array_type),
                            "hvcC array has unsupported NAL type {array_type}"
                        );
                        ensure!(header.nal_type == array_type, "hvcC array type {array_type} disagrees with NAL header type {}", header.nal_type);
                    } else {
                        self.handle_nal(nal, 0)?;
                    }
                    pos += len;
                }
            }
        }
        self.nal_length_size = Some((hvcc[21] & 3) as usize + 1);
        Ok(())
    }

    /// Length of NAL length prefixes (from hvcC), or None for Annex-B input.
    pub fn nal_length_size(&self) -> Option<usize> {
        self.nal_length_size
    }

    /// Decode one access unit (all NAL units of one picture, Annex-B or length-prefixed per
    /// configuration; a byte stream with several complete access units is accepted too). Returns
    /// pictures that became ready for output, in output order; `pts` travels with the picture of this
    /// access unit through reordering.
    ///
    /// A failed call returns no pictures; later calls do, but while calls keep failing only the
    /// newest 32 of the pictures that became ready meanwhile are kept. With worker threads, an error
    /// found while decoding a picture comes back from the call that starts decoding the picture
    /// twice the in-flight limit (the thread count plus two) after it (a skipped picture does not
    /// count), or from [`Decoder::take_error`] after
    /// [`Decoder::flush`]: which call depends on the input and the thread count, not on how fast
    /// the workers are, nor on whether the picture was split over several threads. When the errors
    /// of several pictures come back together, only the first is returned. A call that fails on its
    /// own input returns that error instead, and the picture's error comes from the next call or
    /// from [`Decoder::take_error`].
    pub fn decode(&mut self, data: &[u8], pts: i64) -> Result<Vec<Picture>> {
        let nals = match self.nal_length_size {
            Some(n) => match length_prefixed_nals(data, n) {
                Ok(nals) => nals,
                Err(e) => {
                    self.trim_queue_after_error();
                    return Err(e.into());
                }
            },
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
        self.submit_pending();
        // A call that fails on its own input returns that error; a picture's error collected
        // meanwhile stays for the next call or `take_error`, rather than being dropped.
        if result.is_ok()
            && let Some(e) = self.take_error()
        {
            result = Err(e);
        }
        if result.is_err() {
            self.trim_queue_after_error();
        }
        result?;
        let max_queue = self.max_in_flight * 2;
        let mut pics = Vec::new();
        while let Some(o) = self.out_queue.front() {
            if !o.frame.is_complete() && self.out_queue.len() <= max_queue {
                break;
            }
            let Some(o) = self.out_queue.pop_front() else { break };
            pics.push(make_picture(&o));
        }
        self.held_over = self.out_queue.len();
        Ok(pics)
    }

    /// A caller that keeps feeding data after errors never drains the queue: of the pictures
    /// queued since the last successful call, keep the newest few. Those that call left queued
    /// stay: they are bounded by its output, and whether a picture was still being decoded then
    /// (and so left queued) is a matter of timing.
    fn trim_queue_after_error(&mut self) {
        let from = self.held_over.min(self.out_queue.len());
        let excess = (self.out_queue.len() - from).saturating_sub(MAX_QUEUED_AFTER_ERROR);
        self.out_queue.drain(from..from + excess);
    }

    /// Output all remaining pictures (end of stream).
    pub fn flush(&mut self) -> Vec<Picture> {
        self.submit_pending();
        let mut outs = Vec::new();
        self.dpb.flush(&mut outs);
        self.out_queue.extend(outs);
        let pics = self.out_queue.drain(..).map(|o| make_picture(&o)).collect();
        self.held_over = 0;
        while let Some(f) = self.in_flight.pop_front() {
            f.wait_complete();
        }
        // Every job has reported after this (rows are published before the report, so waiting for
        // the rows alone can read the statistics and the error too early): `take_error` has the
        // first error among them that no call returned.
        while self.collect_oldest() {}
        // no picture is in flight now; the cache refills with the next picture
        #[cfg(feature = "threads")]
        self.shared.scratch.clear_cache();
        self.first_picture = true;
        self.gray_reference = None;
        pics
    }

    /// Statistics accumulated so far.
    pub fn stats(&self) -> DecodeStats {
        self.shared.stats.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn stat(&self, f: impl FnOnce(&mut DecodeStats)) {
        if let Ok(mut s) = self.shared.stats.lock() {
            f(&mut s);
        }
    }

    /// The first error found while decoding a picture that no call has returned yet (a failed
    /// [`Decoder::decode`] returns it); errors of other pictures collected before it is returned
    /// are not kept. After [`Decoder::flush`] every picture has been decoded, so no error is still
    /// to come.
    pub fn take_error(&mut self) -> Option<Error> {
        self.error.take()
    }

    /// Draft mode for reduced-resolution playback (off by default): sub-layer non-reference
    /// pictures of the highest temporal sub-layer (pictures nothing predicts from) skip
    /// deblocking and SAO and come out flagged [`Picture::draft`]; every other picture is
    /// unchanged.
    pub fn set_draft(&mut self, on: bool) {
        self.draft = on;
    }

    #[cfg(test)]
    pub(crate) fn draft(&self) -> bool {
        self.draft
    }

    /// Force decoding inside pictures (wavefront rows, tiles, filters next to parsing) on or off;
    /// None (the default) decides per picture. Has no effect without a thread pool. For tests and
    /// benchmarks.
    #[doc(hidden)]
    pub fn set_intra_picture_parallel(&mut self, on: Option<bool>) {
        self.intra_parallel = on;
    }

    fn handle_nal(&mut self, nal: &[u8], pts: i64) -> Result<()> {
        if nal.len() < 2 {
            return Ok(());
        }
        let hdr = NalHeader::parse(nal)?;
        if hdr.layer_id != 0 {
            return Ok(());
        }
        match hdr.nal_type {
            nal_type::VPS => {
                let v = Vps::parse(&unescape_rbsp(&nal[2..]))?;
                let id = v.id as usize;
                self.vpss[id] = Some(Arc::new(v));
            }
            nal_type::SPS => {
                let s = Sps::parse(&unescape_rbsp(&nal[2..]))?;
                let id = s.id as usize;
                self.spss[id] = Some(Arc::new(s));
            }
            nal_type::PPS => {
                let p = Pps::parse(&unescape_rbsp(&nal[2..]))?;
                let id = p.id as usize;
                self.ppss[id] = Some(Arc::new(p));
            }
            nal_type::EOS | nal_type::EOB => {
                self.submit_pending();
                self.after_eos = true;
            }
            0..=9 | 16..=21 => self.handle_slice(nal, hdr, pts)?,
            // AUD, SEI, filler, reserved and unspecified NAL units are skipped
            _ => {}
        }
        Ok(())
    }

    fn layout_for(&mut self, pps: &Arc<Pps>, sps: &Arc<Sps>) -> Result<(Arc<Layout>, Option<Arc<Vec<Vec<u8>>>>)> {
        if let Some((_, _, l, s)) = self.layout_cache.iter().find(|(p, s, _, _)| Arc::ptr_eq(p, pps) && Arc::ptr_eq(s, sps)) {
            return Ok((l.clone(), s.clone()));
        }
        let layout = Arc::new(Layout::new(sps, pps)?);
        let scaling = if sps.scaling_list_enabled {
            let list = pps
                .scaling_list
                .as_ref()
                .or(sps.scaling_list.as_ref())
                .cloned()
                .unwrap_or_else(crate::hevc::decode::params::ScalingList::default_lists);
            let mut v = Vec::with_capacity(24);
            for size in 0..4 {
                for m in 0..6 {
                    v.push(list.factor(size, m));
                }
            }
            Some(Arc::new(v))
        } else {
            None
        };
        if self.layout_cache.len() > 8 {
            self.layout_cache.remove(0);
        }
        self.layout_cache.push((pps.clone(), sps.clone(), layout.clone(), scaling.clone()));
        Ok((layout, scaling))
    }

    fn handle_slice(&mut self, nal: &[u8], hdr: NalHeader, pts: i64) -> Result<()> {
        let (rbsp, epb) = unescape_with_positions(&nal[2..]);
        // a first_slice_segment_in_pic_flag of 1 starts a new picture
        let first = rbsp.first().is_some_and(|b| b & 0x80 != 0);
        if first {
            self.submit_pending();
        }
        if hdr.is_rasl() && (self.skip_rasl || self.first_picture) {
            if first {
                self.stat(|s| s.skipped_rasl += 1);
            }
            return Ok(());
        }
        let ppss = &self.ppss;
        let spss = &self.spss;
        let prev = self.pending.as_ref().map(|p| &p.last_sh);
        let (sh, pps, sps) = SliceHeader::parse(
            &rbsp,
            hdr,
            |id| {
                let pps = ppss[id as usize].as_ref().ok_or_else(|| Error::MissingParameterSet(format!("PPS {id}")))?;
                let sps = spss[pps.sps_id as usize].as_ref().ok_or_else(|| Error::MissingParameterSet(format!("SPS {}", pps.sps_id)))?;
                Ok((pps.clone(), sps.clone()))
            },
            prev,
        )?;
        sps.check_supported()?;
        pps.check_supported()?;
        // `start_picture` creates the frame and DPB state. Do not allocate those for a NAL that
        // contains only a syntactically valid slice header and no CABAC payload.
        ensure!(sh.data_offset < rbsp.len(), "empty slice segment data");
        if first {
            self.start_picture(&sh, &sps, &pps, pts)?;
        } else {
            let Some(p) = &self.pending else { return invalid("slice segment without the first slice of its picture") };
            ensure!(Arc::ptr_eq(&p.pps, &pps), "PPS changed within a picture");
        }
        let Some(pending) = self.pending.as_mut() else {
            return invalid("slice segment without the first slice of its picture");
        };
        let refs = build_ref_lists(&sh, &pending.rps)?;
        if !sh.dependent {
            pending.last_sh = sh.clone();
        }
        let (st, dependent, weighted, tmvp, sao, dbk_off, lt) =
            (sh.slice_type, sh.dependent, sh.pwt.is_some(), sh.temporal_mvp, sh.sao_luma || sh.sao_chroma, sh.deblocking_disabled, !sh.lt.is_empty());
        pending.slices.push(SliceJob { sh, pps, sps, rbsp, epb, refs });
        self.stat(|s| {
            match st {
                crate::hevc::decode::slice::SliceType::I => s.slices_i += 1,
                crate::hevc::decode::slice::SliceType::P => s.slices_p += 1,
                crate::hevc::decode::slice::SliceType::B => s.slices_b += 1,
            }
            s.dependent_slices += dependent as u64;
            s.weighted_slices += weighted as u64;
            s.tmvp_slices += tmvp as u64;
            s.sao_slices += sao as u64;
            s.deblock_disabled_slices += dbk_off as u64;
            s.long_term_slices += lt as u64;
        });
        Ok(())
    }

    /// Cap the bytes of decoded pictures (current, references, in flight) this decoder may hold.
    pub fn set_memory_budget(&mut self, bytes: u64) {
        self.memory_budget = bytes;
    }

    /// Cap worker-window scratch and cached window buffers, separately from the decoded
    /// picture store. Defaults to 512 MiB on 64-bit and 128 MiB on 32-bit targets.
    /// Pictures that cannot reserve their scratch are decoded on one thread, with the same result.
    /// Lowering the cap evicts idle buffers and applies to subsequent reservations.
    #[cfg(feature = "threads")]
    pub fn set_parallel_scratch_budget(&mut self, bytes: u64) {
        self.shared.scratch.set_limit(bytes);
    }

    /// Refuse an SPS whose pictures would not fit the memory budget, before anything is allocated.
    fn check_budget(&self, sps: &Sps) -> Result<()> {
        let chroma = sps.chroma_array_type();
        let shape = crate::budget::PictureShape {
            width: u64::from(sps.width),
            height: u64::from(sps.height),
            shift_x: u32::from(sps.sub_width_c() == 2),
            shift_y: u32::from(sps.sub_height_c() == 2),
            chroma_planes: if chroma == 0 { 0 } else { 2 },
            bytes_per_sample: 2,
        };
        let frame_bytes = |f: &Frame| {
            (f.width as u64)
                .saturating_mul(f.height as u64)
                .saturating_add((f.cwidth as u64).saturating_mul(f.cheight as u64).saturating_mul(2))
                .saturating_mul(2)
        };
        // Output frames waiting to be returned stay allocated after they leave the DPB, at their
        // own size: a resolution change in this call can leave pictures of the previous SPS.
        let queued: u64 = self
            .out_queue
            .iter()
            .filter(|o| !self.dpb.entries.iter().any(|e| Arc::ptr_eq(&e.frame, &o.frame)) && !self.in_flight.iter().any(|f| Arc::ptr_eq(f, &o.frame)))
            .map(|o| frame_bytes(&o.frame))
            .fold(0, u64::saturating_add);
        // Frames the DPB holds now count at their own size too (an SPS change flushes them into the
        // queue before the new pictures are made): the DPB part is the larger of its new slots and that.
        let held: u64 = self.dpb.entries.iter().map(|e| frame_bytes(&e.frame)).fold(0, u64::saturating_add);
        // A queued frame still being decoded is one of the in-flight pictures already reserved, so the
        // queue and the in-flight reservation overlap: charge the larger, not both.
        let pictures = u64::from(sps.max_dec_pic_buffering) + 1 + self.max_in_flight as u64;
        let slots = shape.store_bytes(u64::from(sps.max_dec_pic_buffering));
        let flight = shape.store_bytes(self.max_in_flight as u64);
        let total = shape
            .store_bytes(1)
            .zip(slots)
            .zip(flight)
            .map(|((one, slots), flight)| slots.max(held).saturating_add(one).saturating_add(flight).saturating_add(queued));
        ensure!(
            total.is_some_and(|b| b <= self.memory_budget),
            "{}x{} pictures with {pictures} in the decoder and {queued} bytes queued exceed the memory budget",
            sps.width,
            sps.height
        );
        Ok(())
    }

    fn start_picture(&mut self, sh: &SliceHeader, sps: &Arc<Sps>, pps: &Arc<Pps>, pts: i64) -> Result<()> {
        self.check_budget(sps)?;
        ensure!(sh.first_slice_segment_in_pic && !sh.dependent, "invalid first slice segment");
        self.call_pictures += 1;
        ensure!(self.call_pictures <= MAX_PICTURES_PER_CALL, "too many pictures in one chunk");
        let hdr = sh.nal;
        let changed = match &self.active_sps {
            None => true,
            Some(a) => {
                a.width != sps.width
                    || a.height != sps.height
                    || a.chroma_format_idc != sps.chroma_format_idc
                    || a.bit_depth_luma != sps.bit_depth_luma
                    || a.bit_depth_chroma != sps.bit_depth_chroma
                    || a.log2_ctb != sps.log2_ctb
            }
        };
        let mut outs = Vec::new();
        if changed && self.active_sps.is_some() {
            self.dpb.flush(&mut outs);
        }
        if changed {
            self.gray_reference = None;
        }
        self.active_sps = Some(sps.clone());
        self.dpb.max_dec_pic_buffering = sps.max_dec_pic_buffering as usize;
        self.dpb.max_num_reorder = sps.max_num_reorder as usize;
        self.dpb.max_latency = if sps.max_latency_increase_plus1 != 0 { sps.max_num_reorder + sps.max_latency_increase_plus1 - 1 } else { 0 };
        let irap_no_rasl = hdr.is_irap() && (hdr.is_idr() || hdr.is_bla() || self.first_picture || self.after_eos);
        if hdr.is_irap() {
            self.skip_rasl = irap_no_rasl;
            self.stat(|s| {
                if hdr.is_idr() {
                    s.idr += 1;
                } else {
                    s.cra += 1;
                }
            });
        }
        let max_lsb = sps.max_poc_lsb();
        let poc = self.poc_state.compute(sh, max_lsb, irap_no_rasl);
        let (w, h) = (sps.width as usize, sps.height as usize);
        let Some(chroma) = ChromaFormat::from_idc(sps.chroma_array_type()) else {
            return unsupported(format!("chroma_format_idc {}", sps.chroma_format_idc));
        };
        let template = Frame::new(0, 0, w, h, chroma, sps.log2_ctb, sps.bit_depth_luma, sps.bit_depth_chroma);
        let next_id = &mut self.next_id;
        let gray_reference = &mut self.gray_reference;
        let mut missing = 0u64;
        let mut make_missing = |p: i32| -> FrameRef {
            missing += 1;
            let id = *next_id;
            *next_id += 1;
            let gray = gray_reference.get_or_insert_with(|| Frame::gray(0, 0, &template));
            Arc::new(gray.with_identity(id, p))
        };
        let rps = self.dpb.apply_rps(sh, poc, max_lsb, irap_no_rasl, &mut make_missing)?;
        if missing > 0 {
            self.stat(|s| s.missing_refs += missing);
        }
        if irap_no_rasl && !self.first_picture {
            if sh.no_output_of_prior_pics && hdr.is_idr() {
                self.dpb.clear();
            } else {
                self.dpb.flush(&mut outs);
            }
        } else {
            self.dpb.bump_before_decode(&mut outs);
        }
        self.out_queue.extend(outs);
        let (layout, scaling) = self.layout_for(pps, sps)?;
        let _ = scaling;
        let id = self.next_id;
        self.next_id += 1;
        let frame = Arc::new(Frame::new(id, poc, w, h, chroma, sps.log2_ctb, sps.bit_depth_luma, sps.bit_depth_chroma));
        let output = sh.pic_output && !(hdr.is_rasl() && self.skip_rasl);
        // Draft mode: a sub-layer non-reference picture of the highest sub-layer is never used
        // for prediction, so its in-loop filters can be left out without changing anything else.
        let draft = self.draft && hdr.is_sub_layer_non_ref() && hdr.temporal_id as u32 >= sps.max_sub_layers_minus1;
        if draft {
            self.stat(|s| s.draft_pictures += 1);
        }
        let meta = Arc::new(output_meta(sps, pts, hdr.is_irap(), draft));
        self.pending = Some(PendingPic {
            frame,
            sps: sps.clone(),
            pps: pps.clone(),
            layout,
            last_sh: sh.clone(),
            first_sh: sh.clone(),
            rps,
            poc,
            output,
            meta,
            slices: Vec::new(),
        });
        self.first_picture = false;
        self.after_eos = false;
        self.stat(|s| {
            s.tiles_pictures += pps.tiles_enabled as u64;
            s.wpp_pictures += pps.entropy_coding_sync as u64;
            s.scaling_list_pictures += sps.scaling_list_enabled as u64;
            s.transform_skip_pictures += pps.transform_skip as u64;
        });
        Ok(())
    }

    /// Start decoding the pending picture and insert it into the DPB.
    fn submit_pending(&mut self) {
        let Some(p) = self.pending.take() else { return };
        let PendingPic { frame, sps, pps, layout, first_sh, poc, output, meta, slices, .. } = p;
        let scaling =
            self.layout_cache.iter().find(|(pp, ss, _, _)| Arc::ptr_eq(pp, &pps) && Arc::ptr_eq(ss, &sps)).and_then(|(_, _, _, s)| s.clone());
        // With 2 or 3 threads, decoding pictures concurrently keeps the threads busy and the
        // intra-picture split only adds its copies (measured: up to 11 % slower at 2 threads).
        let on = self.intra_parallel.unwrap_or(self.helpers >= MIN_INTRA_HELPERS);
        let helpers = if on { self.helpers } else { 0 };
        self.dispatch(PicJob { frame: frame.clone(), sps, pps, layout, scaling, slices, draft: meta.draft, helpers });
        self.poc_state.update(&first_sh, poc);
        let mut outs = Vec::new();
        self.dpb.insert(frame, poc, output, meta, &mut outs);
        self.out_queue.extend(outs);
    }

    fn dispatch(&mut self, job: PicJob) {
        let shared = self.shared.clone();
        let outcome = self.job_started();
        #[cfg(feature = "threads")]
        if let Some(pool) = &self.pool {
            self.in_flight.retain(|f| !f.is_complete());
            while self.in_flight.len() >= self.max_in_flight {
                if let Some(f) = self.in_flight.pop_front() {
                    f.wait_complete();
                }
            }
            self.in_flight.push_back(job.frame.clone());
            pool.spawn_fifo(move || run_job(job, &shared, outcome));
            // Jobs are collected in the order they started, a fixed number of pictures later, not
            // as they happen to end: which call reports a picture's error depends on the input
            // alone. As many pictures later as the output queue holds: collecting each one an
            // in-flight limit later often had to wait for a picture still being decoded (1080p on
            // 16 threads decoded about 13 % slower).
            while self.outcomes.len() > self.max_in_flight * 2 {
                self.collect_oldest();
            }
            return;
        }
        run_job(PicJob { helpers: 0, ..job }, &shared, outcome);
        while self.collect_oldest() {}
    }

    /// A picture job is about to be dispatched: the cell its [`Shared::report`] fills.
    fn job_started(&mut self) -> Outcome {
        let outcome = Outcome::default();
        self.outcomes.push_back(outcome.clone());
        outcome
    }

    /// Wait for the oldest started job to report and keep its error; false if none is left.
    fn collect_oldest(&mut self) -> bool {
        let Some(outcome) = self.outcomes.pop_front() else { return false };
        if let Some(e) = outcome.wait() {
            self.error.get_or_insert_with(|| e.clone());
        }
        true
    }
}

/// Unescape a NAL unit payload (7.4.2), also returning for each removed emulation prevention
/// byte the number of payload bytes before it.
fn unescape_with_positions(data: &[u8]) -> (Vec<u8>, Vec<u32>) {
    let mut out = Vec::with_capacity(data.len());
    let mut removed = Vec::new();
    let mut zeros = 0;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            removed.push(out.len() as u32);
            continue;
        }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    (out, removed)
}

/// Everything needed to decode one picture on a worker.
struct PicJob {
    frame: FrameRef,
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    layout: Arc<Layout>,
    scaling: Option<Arc<Vec<Vec<u8>>>>,
    slices: Vec<SliceJob>,
    draft: bool,
    /// Helper threads for the intra-picture split (0 = decode the picture on this thread).
    helpers: usize,
}

/// Decode all slices of one picture and publish its rows, in the picture's sample type; the first
/// error found goes to `outcome`.
fn run_job(job: PicJob, shared: &Arc<Shared>, outcome: Outcome) {
    if stores_u8(job.frame.bit_depth, job.frame.bit_depth_c) {
        run_job_as::<u8>(job, shared, outcome)
    } else {
        run_job_as::<u16>(job, shared, outcome)
    }
}

fn run_job_as<S: Sample>(job: PicJob, shared: &Arc<Shared>, outcome: Outcome) {
    let PicJob { frame, sps, pps, layout, scaling, slices, draft, helpers } = job;
    // The picture state is set up inside the guard too: a panic there must not escape the job.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut pic = PicState::<S>::new(frame.clone(), sps, pps, layout, scaling);
        pic.draft = draft;
        let metas = prepare_slices(&mut pic, &slices);
        // wavefront rows / tiles on several threads; the job reports itself
        #[cfg(feature = "threads")]
        if helpers > 0 {
            let (wpp, tiles) = (pic.pps.entropy_coding_sync, pic.pps.tiles_enabled);
            let plan = crate::hevc::decode::parallel::Plan::new(&pic.layout, wpp, tiles, &slices)
                .or_else(|| crate::hevc::decode::parallel::Plan::serial(&pic.layout, tiles));
            if let Some(plan) = plan
                && let Some(scratch) = plan.reserve_scratch(&pic, &shared.scratch)
            {
                crate::hevc::decode::parallel::Job::run(pic, slices, metas, plan, helpers, (shared.clone(), outcome.clone()), scratch);
                return None;
            }
        }
        let _ = helpers;
        let mut first_err = None;
        for (s, &meta) in slices.iter().zip(&metas) {
            if let Err(e) = SliceDecoder::decode(&mut pic, s, meta) {
                first_err.get_or_insert(e);
            }
        }
        crate::hevc::decode::filter::finish(&mut pic);
        Some((pic, first_err))
    }));
    let (pic, err) = match result {
        Ok(None) => return,
        Ok(Some((pic, err))) => (Some(pic), err),
        Err(_) => {
            // make sure readers never block on this frame
            frame.publish_gray();
            (None, Some(Error::Invalid("internal error while decoding a picture".into())))
        }
    };
    shared.report(pic.as_ref(), err, false, &outcome);
}

/// Intra, skipped and other inter 4x4 blocks of a picture, branch-free (one pass over every
/// block): intra blocks have F_INTRA, skipped ones F_SKIP without it, inter ones any other flags.
fn block_counts(blk: &[Blk]) -> [u64; 3] {
    let (mut intra, mut skip, mut coded) = (0u64, 0u64, 0u64);
    for b in blk {
        intra += (b.flags & F_INTRA != 0) as u64;
        skip += (b.flags & (F_INTRA | F_SKIP) == F_SKIP) as u64;
        coded += (b.flags != 0) as u64;
    }
    [intra, skip, coded.saturating_sub(intra + skip)]
}

fn output_meta(sps: &Sps, pts: i64, key: bool, draft: bool) -> OutputMeta {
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
        bit_depth: sps.bit_depth_luma,
        draft,
    }
}

fn make_picture(o: &Output<FrameRef>) -> Picture {
    let (cx, cy, cw, ch) = o.meta.crop;
    let (cx, cy, cw, ch) = (cx as usize, cy as usize, cw as usize, ch as usize);
    let chroma = o.frame.chroma;
    let (ccw, cch) = (cw.div_ceil(chroma.sub_width()), ch.div_ceil(chroma.sub_height()));
    let bd = o.meta.bit_depth;
    let (y, u, v) = o.frame.cropped_planes((cx, cy, cw, ch), bd <= 8);
    Picture {
        width: cw as u32,
        height: ch as u32,
        chroma_width: ccw as u32,
        chroma_height: cch as u32,
        chroma,
        bit_depth: bd,
        bit_depth_chroma: o.frame.bit_depth_c,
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Queue `n` output pictures that are still being decoded (no row published).
    fn queue_unfinished(decoder: &mut Decoder, n: usize) {
        let meta = Arc::new(OutputMeta {
            pts: 0,
            key: false,
            crop: (0, 0, 16, 16),
            full_range: false,
            colour_primaries: 2,
            transfer_characteristics: 2,
            matrix_coefficients: 2,
            sar: (1, 1),
            bit_depth: 8,
            draft: false,
        });
        for id in 0..n as u32 {
            let frame = Arc::new(Frame::new(id, id as i32, 16, 16, ChromaFormat::C420, 4, 8, 8));
            decoder.out_queue.push_back(Output { frame, poc: id as i32, meta: meta.clone() });
        }
    }

    fn decoder_with_full_queue() -> Decoder {
        let mut decoder = Decoder::new();
        queue_unfinished(&mut decoder, MAX_QUEUED_AFTER_ERROR * 4);
        decoder
    }

    #[test]
    /// Output pictures queued after they left the DPB count against the memory budget.
    fn queued_output_counts_against_the_memory_budget() {
        let nal = crate::hevc::decode::synth_tests::sps(true);
        let sps = Sps::parse(&unescape_rbsp(&nal[6..])).unwrap();
        let mut decoder = Decoder::with_threads(1);
        // 96x64 4:2:0 in 16-bit samples: the DPB, the current picture and threads + 2 in flight.
        let one = (96 * 64 + 2 * 48 * 32) * 2;
        decoder.set_memory_budget((u64::from(sps.max_dec_pic_buffering) + 1 + decoder.max_in_flight as u64) * one);
        assert!(decoder.check_budget(&sps).is_ok());
        let meta = Arc::new(OutputMeta {
            pts: 0,
            key: false,
            crop: (0, 0, 16, 16),
            full_range: false,
            colour_primaries: 2,
            transfer_characteristics: 2,
            matrix_coefficients: 2,
            sar: (1, 1),
            bit_depth: 8,
            draft: false,
        });
        decoder.out_queue.push_back(Output { frame: Arc::new(Frame::new(0, 0, 16, 16, ChromaFormat::C420, 4, 8, 8)), poc: 0, meta });
        assert!(decoder.check_budget(&sps).is_err());
    }

    #[test]
    /// A failed decode call does not let completed pictures pile up in the output queue.
    fn failed_decode_bounds_the_output_queue() {
        let mut decoder = decoder_with_full_queue();
        // a VPS NAL (type 32) with a truncated payload fails to parse
        assert!(decoder.decode(&[0, 0, 1, 0x40, 0x01, 0xFF], 0).is_err());
        assert_eq!(decoder.out_queue.len(), MAX_QUEUED_AFTER_ERROR);
    }

    #[test]
    /// A truncated length-prefixed sample fails before any NAL is handled and still trims the queue.
    fn framing_error_bounds_the_output_queue() {
        let mut decoder = decoder_with_full_queue();
        decoder.nal_length_size = Some(4);
        assert!(decoder.decode(&[0, 0, 0, 9, 1, 2], 0).is_err());
        assert_eq!(decoder.out_queue.len(), MAX_QUEUED_AFTER_ERROR);
    }

    #[test]
    /// Pictures a successful call left queued because they were still being decoded (with
    /// faster workers it would have returned them) are not dropped by a failed call after it.
    fn a_failed_call_keeps_the_pictures_the_last_successful_call_left_decoding() {
        let mut decoder = Decoder::with_threads(16);
        let decoding = MAX_QUEUED_AFTER_ERROR + 2;
        assert!(decoding <= decoder.max_in_flight * 2, "a successful call can leave them all queued");
        queue_unfinished(&mut decoder, decoding);
        assert!(decoder.decode(&[], 0).unwrap().is_empty());
        // a VPS NAL (type 32) with a truncated payload fails to parse
        assert!(decoder.decode(&[0, 0, 1, 0x40, 0x01, 0xFF], 0).is_err());
        for o in &decoder.out_queue {
            o.frame.publish_gray();
        }
        assert_eq!(decoder.flush().len(), decoding);
    }

    /// A picture whose slice data is cut short: its header parses, and its decoding job fails.
    fn cut_picture(poc: u32) -> Vec<u8> {
        let mut stream = crate::hevc::decode::synth_tests::missing_reference_picture(poc, &[]);
        stream.truncate(stream.len() - 4000);
        stream
    }

    #[test]
    /// A picture's error found in a call that also fails on its own input is not lost: the call
    /// returns its input error, and the picture's error is still there afterwards.
    fn a_pictures_error_found_in_a_call_that_fails_on_its_input_is_kept() {
        // one thread: the cut picture is decoded and collected within the call
        let mut decoder = Decoder::with_threads(1);
        let mut chunk = cut_picture(0);
        // a VPS NAL (type 32) with a truncated payload fails to parse
        chunk.extend_from_slice(&[0, 0, 1, 0x40, 0x01, 0xFF]);
        assert!(decoder.decode(&chunk, 0).is_err());
        assert!(decoder.take_error().is_some(), "the cut picture's error");
        assert!(decoder.take_error().is_none());
        // without `take_error`, the next call returns it
        let mut decoder = Decoder::with_threads(1);
        assert!(decoder.decode(&chunk, 0).is_err());
        let next = crate::hevc::decode::synth_tests::missing_reference_picture(1, &[]);
        assert!(decoder.decode(&next, 1).is_err(), "the cut picture's error");
        assert!(decoder.decode(&[], 2).is_ok());
    }

    /// Keep every worker of `decoder`'s pool busy until the returned barrier is waited on, so the
    /// jobs the decoder starts meanwhile cannot run.
    #[cfg(feature = "threads")]
    fn hold_workers(decoder: &Decoder) -> Arc<std::sync::Barrier> {
        let pool = decoder.pool.as_ref().expect("a decoder with worker threads");
        let gate = Arc::new(std::sync::Barrier::new(pool.current_num_threads() + 1));
        for _ in 0..pool.current_num_threads() {
            let gate = gate.clone();
            pool.spawn_fifo(move || {
                gate.wait();
            });
        }
        gate
    }

    #[cfg(feature = "threads")]
    #[test]
    /// Which call reports a picture whose decoding failed depends on the input, not on whether its
    /// job ended before the next call (fast workers) or long after (busy workers), whether each
    /// picture is decoded on one thread or split over several.
    fn a_failed_pictures_error_comes_from_the_same_call_however_fast_the_workers_are() {
        let chunks: Vec<Vec<u8>> = (0..12)
            .map(|poc| if poc == 0 { cut_picture(0) } else { crate::hevc::decode::synth_tests::missing_reference_picture(poc, &[]) })
            .collect();
        let run = |busy: bool, split: bool| {
            let mut decoder = Decoder::with_threads(2);
            decoder.set_intra_picture_parallel(Some(split));
            let mut gate = busy.then(|| hold_workers(&decoder));
            let (mut calls, mut pocs) = (Vec::new(), Vec::new());
            for (i, chunk) in chunks.iter().enumerate() {
                match decoder.decode(chunk, i as i64) {
                    Ok(pictures) => {
                        calls.push(true);
                        pocs.extend(pictures.iter().map(|p| p.poc));
                    }
                    Err(_) => calls.push(false),
                }
                // Busy: free the workers before the decoder has to wait for one of its pictures (it
                // does when it starts one with the in-flight limit of them not finished).
                if i + 1 == decoder.max_in_flight
                    && let Some(gate) = gate.take()
                {
                    gate.wait();
                }
                while !busy && decoder.stats().pictures <= i as u64 {
                    std::thread::yield_now();
                }
            }
            pocs.extend(decoder.flush().iter().map(|p| p.poc));
            assert_eq!(decoder.stats().parallel_pictures > 0, split, "pictures split over threads");
            (calls, pocs, decoder.take_error())
        };
        for split in [false, true] {
            let fast = run(false, split);
            assert!(fast.0.contains(&false) || fast.2.is_some(), "the cut picture is reported (split: {split})");
            assert_eq!(fast, run(true, split), "split: {split}");
        }
    }

    #[cfg(feature = "threads")]
    #[test]
    /// The error of the last picture is there after flush, also when its job ends only after it
    /// has published every row (which is all flush waited for), whether the picture is decoded on
    /// one thread or split over several.
    fn flush_reports_the_last_pictures_error_when_its_job_ends_after_its_rows() {
        for split in [false, true] {
            let mut decoder = Decoder::with_threads(2);
            decoder.set_intra_picture_parallel(Some(split));
            let gate = hold_workers(&decoder);
            assert!(decoder.decode(&cut_picture(0), 0).is_ok());
            // The job counts its picture in the stats after publishing its rows and before reporting.
            let shared = decoder.shared.clone();
            let stats = shared.stats.lock().unwrap();
            gate.wait();
            let (flushed, done) = std::sync::mpsc::channel();
            let flushing = std::thread::spawn(move || {
                let pictures = decoder.flush();
                let _ = flushed.send(());
                (pictures.len(), decoder.take_error(), decoder.stats().parallel_pictures)
            });
            // Give flush the time to return early: it does when it only waits for the rows.
            let _ = done.recv_timeout(std::time::Duration::from_millis(50));
            drop(stats);
            let (pictures, error, parallel) = flushing.join().unwrap();
            assert_eq!(pictures, 1);
            assert!(error.is_some(), "the cut picture's error (split: {split})");
            assert_eq!(parallel > 0, split, "the picture split over threads");
        }
    }

    #[test]
    /// A chunk may start only so many pictures, however cheap each one is to ask for.
    fn a_chunk_with_too_many_pictures_is_refused() {
        let one = crate::hevc::decode::synth_tests::missing_reference_picture(0, &[]);
        let mut decoder = Decoder::new();
        let ok: Vec<u8> = (0..MAX_PICTURES_PER_CALL).flat_map(|_| one.iter().copied()).collect();
        assert!(decoder.decode(&ok, 0).is_ok());
        let mut decoder = Decoder::new();
        let too_many: Vec<u8> = (0..=MAX_PICTURES_PER_CALL).flat_map(|_| one.iter().copied()).collect();
        assert!(decoder.decode(&too_many, 0).is_err());
    }

    fn missing_refs(decoder: &mut Decoder, poc: u32, deltas: &[i32]) -> Vec<FrameRef> {
        let stream = crate::hevc::decode::synth_tests::missing_reference_picture(poc, deltas);
        for nal in annexb_nals(&stream) {
            decoder.handle_nal(nal, i64::from(poc)).unwrap();
        }
        decoder.pending.as_ref().unwrap().rps.st_curr_before.iter().map(|r| r.frame.clone()).collect()
    }

    fn assert_shared_gray_rows(a: &Frame, b: &Frame) {
        fn check<S: Sample>(a: &Frame, b: &Frame) {
            let (gy, gc) = (1u16 << (a.bit_depth - 1), 1u16 << (a.bit_depth_c - 1));
            for row in 0..a.num_rows() {
                let a = a.row::<S>(row).unwrap();
                let b = b.row::<S>(row).unwrap();
                assert!(a.y.iter().all(|v| v.to_u16() == gy));
                assert!(a.cb.iter().chain(a.cr.iter()).all(|v| v.to_u16() == gc));
                assert!(a.col.iter().all(|v| v.flags == 0));
                assert!(std::ptr::eq(a.y.as_ref(), b.y.as_ref()), "missing references duplicated luma row {row}");
                assert!(std::ptr::eq(a.cb.as_ref(), b.cb.as_ref()), "missing references duplicated Cb row {row}");
                assert!(std::ptr::eq(a.cr.as_ref(), b.cr.as_ref()), "missing references duplicated Cr row {row}");
                assert!(std::ptr::eq(a.col.as_ref(), b.col.as_ref()), "missing references duplicated motion row {row}");
            }
        }
        assert_eq!(a.num_rows(), b.num_rows());
        assert!(a.is_complete() && b.is_complete());
        assert_eq!((a.width, a.height, a.log2_ctb, a.bit_depth, a.bit_depth_c), (b.width, b.height, b.log2_ctb, b.bit_depth, b.bit_depth_c));
        if stores_u8(a.bit_depth, a.bit_depth_c) {
            check::<u8>(a, b);
        } else {
            check::<u16>(a, b);
        }
    }

    fn backing(frame: &Frame) -> usize {
        if stores_u8(frame.bit_depth, frame.bit_depth_c) {
            frame.row::<u8>(0).unwrap().y.as_ptr() as usize
        } else {
            frame.row::<u16>(0).unwrap().y.as_ptr() as usize
        }
    }

    /// `flush` drops the cached window buffers, so memory of a large parallel picture is not kept.
    #[test]
    #[cfg(feature = "threads")]
    fn flush_releases_cached_window_buffers() {
        use crate::hevc::decode::slicedec::{WinBufs, WindowSizes};

        let mut decoder = Decoder::with_threads(4);
        let sizes = WindowSizes { planes: [8, 4, 4], blocks: 2 };
        let mut reservation = decoder.shared.scratch.reserve(sizes.bytes::<u8>().unwrap()).unwrap();
        reservation.put_bufs(WinBufs::<u8>::with_sizes(sizes));
        let buffer = decoder.shared.scratch.take_bufs::<u8>(sizes).unwrap();
        drop(reservation);
        let mut reservation = decoder.shared.scratch.reserve(sizes.bytes::<u8>().unwrap()).unwrap();
        reservation.put_bufs(buffer);
        drop(reservation);
        decoder.flush();
        assert!(decoder.shared.scratch.take_bufs::<u8>(sizes).is_none());
    }

    /// `flush` returns only after every dispatched picture job has reported its statistics and
    /// error, not just once its rows are published (the report comes after the last row). The job
    /// is held back by a channel, not by a sleep: while it has not reported, `flush` must not return.
    #[test]
    fn flush_waits_for_every_dispatched_job_to_report() {
        use std::sync::mpsc::{RecvTimeoutError, channel};
        use std::time::Duration;
        let mut decoder = Decoder::with_threads(1);
        let (go_tx, go_rx) = channel::<()>();
        let (returned_tx, returned_rx) = channel::<(usize, bool)>();
        let outcome = decoder.job_started();
        let shared = decoder.shared.clone();
        let job = std::thread::spawn(move || {
            go_rx.recv().ok();
            // the statistics and the error are stored before the job counts as reported
            shared.report::<u8>(None, Some(Error::Invalid("report held back".into())), false, &outcome);
        });
        let flusher = std::thread::spawn(move || {
            decoder.flush();
            returned_tx.send((decoder.stats().pictures as usize, decoder.take_error().is_some())).ok();
        });
        // a flush that does not wait for the report returns within microseconds
        assert_eq!(
            returned_rx.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout),
            "flush returned before the dispatched job reported"
        );
        go_tx.send(()).unwrap();
        let (pictures, error) = returned_rx.recv().unwrap();
        assert_eq!(pictures, 1, "the picture's statistics were not stored when flush returned");
        assert!(error, "the picture's error was not stored when flush returned");
        job.join().unwrap();
        flusher.join().unwrap();
        // with nothing in flight it does not wait
        Decoder::with_threads(1).flush();
    }

    #[test]
    /// Missing references keep their identities while sharing one small immutable gray backing.
    fn missing_reference_rows_are_shared_with_distinct_identities() {
        for threads in [1, 4] {
            let mut decoder = Decoder::with_threads(threads);
            let refs = missing_refs(&mut decoder, 4, &[-1, -2]);
            assert_eq!(refs.len(), 2);
            assert_eq!((refs[0].poc, refs[1].poc), (3, 2));
            assert_ne!(refs[0].id, refs[1].id);
            assert_shared_gray_rows(&refs[0], &refs[1]);
        }
    }

    #[test]
    /// Concurrent/pending pictures must not each allocate their own full gray samples.
    fn missing_reference_rows_are_shared_across_pictures() {
        for threads in [1, 4] {
            let mut decoder = Decoder::with_threads(threads);
            let first = missing_refs(&mut decoder, 4, &[-1, -2]);
            let second = missing_refs(&mut decoder, 5, &[-2, -3]);
            assert_eq!((first.len(), second.len()), (2, 2));
            assert_eq!((second[0].poc, second[1].poc), (3, 2));
            let ids: std::collections::HashSet<_> = first.iter().chain(second.iter()).map(|f| f.id).collect();
            assert_eq!(ids.len(), 4);
            for frame in first.iter().chain(second.iter()) {
                assert_shared_gray_rows(&first[0], frame);
            }
            let pictures = decoder.flush();
            assert_eq!(pictures.len(), 2);
            for picture in pictures {
                assert!(picture.y.as_u8().unwrap().iter().chain(picture.u.as_u8().unwrap()).chain(picture.v.as_u8().unwrap()).all(|&v| v == 128));
            }
            assert!(decoder.take_error().is_none());
            assert_eq!(decoder.stats().missing_refs, 4);
        }
    }

    #[test]
    /// Geometry and independent plane-depth changes replace the cache without invalidating readers.
    fn missing_reference_cache_tracks_format_and_keeps_old_rows_alive() {
        let mut decoder = Decoder::with_threads(1);
        let mut held = missing_refs(&mut decoder, 4, &[-1, -2]);
        let original = decoder.pending.take().unwrap();
        let mut previous = (96, 64, 4, 8, 8);
        let formats = [
            (96, 64, 4, 8, 8),
            (128, 64, 4, 8, 8),
            (128, 32, 4, 8, 8),
            (128, 32, 5, 8, 8),
            (128, 32, 5, 10, 8),
            (128, 32, 5, 10, 10),
            (128, 32, 5, 8, 10),
            (128, 32, 5, 8, 8),
        ];
        for format in formats {
            let mut sps = (*original.sps).clone();
            (sps.width, sps.height, sps.log2_ctb, sps.bit_depth_luma, sps.bit_depth_chroma) = format;
            decoder.start_picture(&original.first_sh, &Arc::new(sps), &original.pps, 0).unwrap();
            let pending = decoder.pending.take().unwrap();
            let refs: Vec<_> = pending.rps.st_curr_before.iter().map(|r| r.frame.clone()).collect();
            assert_shared_gray_rows(&refs[0], &refs[1]);
            if format == previous {
                assert_eq!(backing(held.last().unwrap()), backing(&refs[0]));
            } else {
                assert_ne!(backing(held.last().unwrap()), backing(&refs[0]));
            }
            assert_ne!(held.last().unwrap().id, refs[0].id);
            held.extend(refs);
            previous = format;
        }
        for frame in held {
            assert_shared_gray_rows(&frame, &frame);
        }
    }

    #[test]
    /// Ordinary streams allocate no gray cache; flush releases it even with retained reference rows.
    fn missing_reference_cache_is_lazy_and_released_on_flush() {
        let mut decoder = Decoder::with_threads(1);
        let stream = crate::hevc::decode::synth_tests::missing_reference_picture(0, &[]);
        let mut pictures = decoder.decode(&stream, 0).unwrap();
        assert!(decoder.gray_reference.is_none());
        pictures.extend(decoder.flush());
        assert_eq!(pictures.len(), 1);
        let refs = missing_refs(&mut decoder, 4, &[-1, -2]);
        assert!(decoder.gray_reference.is_some());
        assert_eq!(decoder.flush().len(), 1);
        assert!(decoder.gray_reference.is_none());
        let next = missing_refs(&mut decoder, 7, &[-1, -2]);
        assert_ne!(backing(&refs[0]), backing(&next[0]));
        assert_shared_gray_rows(&refs[0], &refs[1]);
        assert_shared_gray_rows(&next[0], &next[1]);
    }

    /// The branch-free block counts classify every flag combination as the if / else-if chain did.
    #[test]
    fn block_counts_match_the_classification_chain() {
        let blk: Vec<Blk> = (0..=255u8).flat_map(|f| [Blk { flags: f, ..Blk::default() }; 3]).collect();
        let mut want = [0u64; 3];
        for b in &blk {
            if b.flags & F_INTRA != 0 {
                want[0] += 1;
            } else if b.flags & F_SKIP != 0 {
                want[1] += 1;
            } else if b.flags != 0 {
                want[2] += 1;
            }
        }
        assert_eq!(block_counts(&blk), want);
        assert_eq!(block_counts(&[]), [0; 3]);
    }
}

#[cfg(test)]
mod config_tests {
    use super::Decoder;

    #[test]
    fn hvcc_skips_prefix_and_suffix_sei_arrays() {
        let mut config = vec![0; 23];
        config[0] = 1;
        config[22] = 2;
        config.extend_from_slice(&[39, 0, 1, 0, 2, 0x4e, 0x01]);
        config.extend_from_slice(&[40, 0, 1, 0, 2, 0x50, 0x01]);

        let decoder = Decoder::from_hvcc(&config);
        assert!(decoder.is_ok());
    }

    #[test]
    fn hvcc_array_type_must_match_its_nal_headers() {
        let mut config = vec![0; 23];
        config[0] = 1;
        config[22] = 1;
        // An array announced as VPS (32) holding a NAL whose header says SPS (33).
        config.extend_from_slice(&[32, 0, 1, 0, 2, 0x42, 0x01]);
        assert!(Decoder::from_hvcc(&config).is_err());
    }
}
