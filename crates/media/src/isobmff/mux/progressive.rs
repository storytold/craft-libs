//! The progressive writer: [`Mp4Writer`], with optional faststart.

use super::SubtitleOptions;
use super::boxes::{movie_duration, presentation_duration, write_ftyp, write_mvhd, write_trak, write_udta};
use super::{
    BoxBuf, Brand, Chapter, CodecConfig, Edit, Error, Handler, Read, Result, SampleEntry, Seek, SeekFrom, Tables, TimecodeConfig, TrackConfig,
    WTrack, Write, WriteSample, WriterOptions, handler_of, normalize_chapters, pcm_chunk_frames, rescale, same_codec, subtitle_sample_size,
    text_sample, text_sample_entry_payload, too_many_samples, validate_track,
};

/// The position after `bytes` more. A writer that takes bytes past the last position a file can
/// have is an error here, not an overflow.
fn advance(pos: u64, bytes: usize) -> Result<u64> {
    pos.checked_add(bytes as u64).ok_or_else(|| Error::Mux("the file would end past the last position".into()))
}

/// The movie duration the chapter track spans: the longest presented duration among the enabled
/// tracks. A disabled track is in the movie but ignored by default, so it must not stretch a
/// chapter interval past the 32-bit sample duration. With no enabled track the full movie
/// duration is used, so chapters are not dropped.
fn chapter_duration(tracks: &[WTrack], movie_ts: u32) -> u64 {
    tracks.iter().filter(|t| t.enabled).map(|t| presentation_duration(t, movie_ts)).max().unwrap_or_else(|| movie_duration(tracks, movie_ts))
}

/// Progressive MP4/MOV writer: `ftyp`, then one `mdat` streamed to `W`, then `moov` at [`finish`](Self::finish)
/// (or moved in front of `mdat` by [`finish_faststart`](Self::finish_faststart)).
pub struct Mp4Writer<W: Write + Seek> {
    w: W,
    opts: WriterOptions,
    /// Seconds since 1904, 0 for unknown.
    creation_time: u64,
    tracks: Vec<WTrack>,
    /// The writer's position when the file was begun: chunk offsets count from here, the first
    /// byte of the file, wherever in the writer that is.
    start: u64,
    /// Offset of the placeholder box (8 bytes) preceding the mdat header.
    pad_pos: u64,
    mdat_pos: u64,
    pos: u64,
    last_track: Option<usize>,
    /// Chapters as written (normalized against the movie duration at finish).
    chapters: Vec<Chapter>,
}

impl<W: Write + Seek> Mp4Writer<W> {
    /// Start a file at the writer's current position: writes `ftyp`, a placeholder box and the
    /// `mdat` header.
    pub fn new(mut w: W, opts: WriterOptions) -> Result<Self> {
        let start = w.stream_position()?;
        let mut b = BoxBuf::new();
        write_ftyp(&mut b, opts.brand, &opts.compatible_brands);
        let pad = b.len() as u64;
        b.leaf(if opts.brand == Brand::Mov { b"wide" } else { b"free" }, &[]);
        let mdat = b.len() as u64;
        b.leaf(b"mdat", &[]);
        // A writer positioned at the very end of what a position can count has no room for the
        // header; the positions below are sums that would overflow.
        let pos = start.checked_add(b.len() as u64).ok_or_else(|| Error::Mux("the writer's position leaves no room for a file".into()))?;
        let (pad_pos, mdat_pos) = (start + pad, start + mdat);
        w.write_all(&b.buf)?;
        Ok(Mp4Writer { w, opts, creation_time: 0, tracks: Vec::new(), start, pad_pos, mdat_pos, pos, last_track: None, chapters: Vec::new() })
    }

    /// Set the creation and modification time of the movie and its tracks (`mvhd`, `tkhd`, `mdhd`),
    /// in seconds since 1904-01-01 00:00 UTC: Unix time plus
    /// [`SECONDS_FROM_1904_TO_1970`](crate::isobmff::SECONDS_FROM_1904_TO_1970). `None`, the
    /// default, writes 0, for unknown.
    pub fn set_creation_time(&mut self, created: Option<u64>) {
        self.creation_time = created.unwrap_or(0);
    }

    /// Add a track; returns its index (track ids are index + 1).
    pub fn add_track(&mut self, cfg: TrackConfig) -> Result<usize> {
        let pcm = validate_track(&cfg.entry, cfg.timescale)?;
        let handler = handler_of(&cfg.entry);
        let mut t = Tables::new();
        t.const_size = pcm;
        self.tracks.push(WTrack {
            id: self.tracks.len() as u32 + 1,
            handler,
            pcm_frame_bytes: pcm,
            t,
            cfg,
            tmcd_ref: None,
            tmcd_source: None,
            chap_ref: None,
            auto_subtitles: None,
            enabled: true,
        });
        Ok(self.tracks.len() - 1)
    }

    /// Set the `tkhd` enabled flag of a track added with [`add_track`](Self::add_track): an
    /// enabled track is presented by default, a disabled one is in the movie but not presented
    /// unless a player selects it. The writer's own chapter track is always disabled.
    pub fn set_track_enabled(&mut self, track: usize, enabled: bool) -> Result<()> {
        let t = self.tracks.get_mut(track).ok_or(Error::NoSuchTrack(track))?;
        t.enabled = enabled;
        Ok(())
    }

    /// Replace a track's sample entry before the file is finished (the `moov` is written last), for
    /// codecs whose configuration is only complete at the end, like the FLAC STREAMINFO in `dfLa`.
    /// The new entry must keep the codec and, for PCM, the frame size.
    pub fn set_sample_entry(&mut self, track: usize, entry: SampleEntry) -> Result<()> {
        let t = self.tracks.get_mut(track).ok_or(Error::NoSuchTrack(track))?;
        if handler_of(&entry) != t.handler
            || !same_codec(&entry.codec, &t.cfg.entry.codec)
            || validate_track(&entry, t.cfg.timescale)? != t.pcm_frame_bytes
        {
            return Err(Error::Mux("replacement sample entry changes the track's codec or PCM layout".into()));
        }
        t.cfg.entry = entry;
        Ok(())
    }

    /// Add a QuickTime timecode track referenced by `video_track`. Its single sample (the start
    /// frame number) is written at finish, spanning the video track's duration.
    pub fn add_timecode_track(&mut self, video_track: usize, tc: TimecodeConfig, start_frame: u32) -> Result<usize> {
        if video_track >= self.tracks.len() {
            return Err(Error::NoSuchTrack(video_track));
        }
        if tc.timescale == 0 || tc.frame_duration == 0 || tc.frames_per_second == 0 {
            return Err(Error::Mux("timecode needs timescale, frame duration and fps".into()));
        }
        let entry = SampleEntry {
            format: crate::isobmff::bytes::FourCc(*b"tmcd"),
            data_reference_index: 1,
            codec: CodecConfig::Timecode(tc.clone()),
            video: None,
            audio: None,
            bitrate: None,
        };
        let idx = self.add_track(TrackConfig::new(entry, tc.timescale))?;
        self.tracks[idx].tmcd_source = Some((video_track, start_frame));
        let id = self.tracks[idx].id;
        self.tracks[video_track].tmcd_ref = Some(id);
        Ok(idx)
    }

    /// Add a subtitle track carrying already encoded timed samples (3GPP `tx3g`, say, from
    /// `craft_captions::mov_text::write_sample` per cue), each `(start, duration, data)` in
    /// `opts.timescale` ticks. The entry is the caller's ([`SampleEntry::tx3g_raw`]); its type is
    /// what gives the track the `text` handler a subtitle track needs, so anything else is refused.
    ///
    /// Samples are sorted by start and overlaps are cut (a sample keeps what is left of it after
    /// the previous one ends, and one left with no time is dropped). Their bytes are written at
    /// [`finish`](Self::finish), like a chapter track's, with an empty sample (`[0, 0]`, a sample
    /// holding no text) for each silent gap (before the first sample and between samples), so the
    /// starts and durations given are the ones the sample table holds and the track lasts until
    /// its last sample ends. Samples must not also be written to the returned track with
    /// `write_sample`. An error is returned when no sample remains to write, a sample is
    /// longer than 2^32 bytes, or a sample or a silence before it is longer than 2^32 track
    /// ticks; a rejected track leaves the writer unchanged (no track added, nothing written). Deciding cue times, converting them to
    /// the track timescale and encoding the samples are the caller's; font substitution likewise.
    pub fn add_subtitle_track(&mut self, entry: SampleEntry, samples: Vec<(u64, u32, Vec<u8>)>, opts: SubtitleOptions) -> Result<usize> {
        if entry.format != b"tx3g" {
            return Err(Error::Mux("a subtitle track needs a tx3g sample entry".into()));
        }
        if opts.timescale == 0 {
            return Err(Error::Mux("subtitle timescale must be non-zero".into()));
        }
        let mut samples = samples;
        samples.sort_by_key(|&(start, _, _)| start);
        let mut encoded: Vec<(u64, u32, Vec<u8>)> = Vec::with_capacity(samples.len());
        for (mut start, duration, data) in samples {
            if duration == 0 {
                continue;
            }
            // The sample's own end: cutting its start (below) shortens it, never moves it.
            let end = start.saturating_add(u64::from(duration));
            if let Some(&(prev_start, prev_duration, _)) = encoded.last() {
                let prev_end = prev_start.saturating_add(u64::from(prev_duration));
                if start < prev_end {
                    start = prev_end;
                }
            }
            if end <= start {
                continue;
            }
            let remaining = end - start;
            let prev_end = encoded.last().map_or(0, |(s, d, _)| s.saturating_add(u64::from(*d)));
            if remaining > u64::from(u32::MAX) || start - prev_end > u64::from(u32::MAX) {
                return Err(Error::Mux("subtitle sample or the silence before it is longer than 2^32 track ticks".into()));
            }
            // The sample's size must fit the 32-bit `stsz` entry it will be written as: reject
            // it here, at admission, so a bad track never reaches the writer and a later
            // `finish` cannot fail after writing the preceding tracks' payloads.
            subtitle_sample_size(data.len() as u64)?;
            encoded.push((start, remaining as u32, data));
        }
        if encoded.is_empty() {
            return Err(Error::Mux("subtitle track has no samples to write".into()));
        }
        let mut cfg = TrackConfig::new(entry, opts.timescale);
        cfg.language = opts.language;
        cfg.handler_name = opts.handler_name;
        let idx = self.add_track(cfg)?;
        self.tracks[idx].enabled = opts.enabled;
        self.tracks[idx].auto_subtitles = Some(encoded);
        Ok(idx)
    }

    /// Write the encoded cue samples of every automatic subtitle track, with an empty sample for
    /// each silent gap (before the first cue and between cues), as consecutive samples at the end
    /// of `mdat` in one chunk per track. The track lasts until its last cue ends.
    fn write_auto_subtitles(&mut self) -> Result<()> {
        for i in 0..self.tracks.len() {
            let Some(cues) = self.tracks[i].auto_subtitles.take() else { continue };
            // The full sample sequence, gaps included, so the timing below is one pass.
            let mut samples: Vec<(u32, Vec<u8>)> = Vec::with_capacity(cues.len() * 2);
            let mut prev_end = 0u64;
            for (start, duration, data) in cues {
                if start > prev_end {
                    let gap = start - prev_end;
                    let gap = u32::try_from(gap).map_err(|_| Error::Mux("subtitle silence longer than 2^32 track ticks".into()))?;
                    samples.push((gap, vec![0, 0])); // an empty timed-text sample: no text, no boxes
                }
                samples.push((duration, data));
                prev_end = start.saturating_add(u64::from(duration));
            }
            // Every size is checked before a single byte is written or table mutated: an
            // oversized sample is an error with the writer untouched, never a truncated `stsz`.
            for (_, data) in &samples {
                subtitle_sample_size(data.len() as u64)?;
            }
            let off = self.pos - self.start;
            let t = &mut self.tracks[i].t;
            for (duration, data) in &samples {
                self.w.write_all(data)?;
                self.pos = advance(self.pos, data.len())?;
                Tables::push_run(&mut t.stts, 1, *duration);
                Tables::push_run(&mut t.ctts, 1, 0);
                t.sizes.push(subtitle_sample_size(data.len() as u64)?);
                t.sample_count += 1;
                t.sync.push(t.sample_count as u32);
                t.media_duration += u64::from(*duration);
            }
            t.comp_end = t.media_duration;
            if !samples.is_empty() {
                t.chunks.push((off, samples.len() as u32));
            }
            self.last_track = None;
        }
        Ok(())
    }

    /// Append one sample to track `track` (decode order). For PCM tracks `data` may hold any whole
    /// number of audio frames.
    pub fn write_sample(&mut self, track: usize, s: WriteSample) -> Result<()> {
        let tr = self.tracks.get(track).ok_or(Error::NoSuchTrack(track))?;
        if tr.tmcd_source.is_some() || tr.handler == Handler::Text || tr.auto_subtitles.is_some() {
            return Err(Error::Mux("timecode, chapter and automatic subtitle track samples are written automatically".into()));
        }
        let (count, dur) = match tr.pcm_frame_bytes {
            Some(fb) => {
                if !s.data.len().is_multiple_of(fb as usize) {
                    return Err(Error::Mux("PCM data is not a whole number of frames".into()));
                }
                (s.data.len() as u64 / u64::from(fb), 1u32)
            }
            None => {
                if s.data.len() > u32::MAX as usize {
                    return Err(Error::Mux("sample larger than 4 GiB".into()));
                }
                (1, s.duration)
            }
        };
        if count == 0 {
            return Ok(());
        }
        if tr.t.sample_count + count > u64::from(u32::MAX) {
            return Err(too_many_samples());
        }
        self.w.write_all(s.data)?;
        let offset = self.pos - self.start;
        self.pos = advance(self.pos, s.data.len())?;
        let contiguous = self.last_track == Some(track);
        self.last_track = Some(track);
        let tr = &mut self.tracks[track];
        let t = &mut tr.t;
        Tables::push_run(&mut t.stts, count, dur);
        Tables::push_run(&mut t.ctts, count, if tr.pcm_frame_bytes.is_some() { 0 } else { s.composition_offset });
        if tr.pcm_frame_bytes.is_none() {
            t.sizes.push(s.data.len() as u32);
            if s.is_sync {
                t.sync.push(t.sample_count as u32 + 1);
            } else {
                t.all_sync = false;
            }
        }
        t.sample_count += count;
        let ct = if tr.pcm_frame_bytes.is_some() { 0 } else { s.composition_offset as i64 };
        t.comp_end = t.comp_end.max((t.media_duration as i64 + ct + count as i64 * dur as i64).max(0) as u64);
        t.media_duration += count * dur as u64;
        match tr.pcm_frame_bytes {
            Some(fb) => t.push_chunks(offset, count, u64::from(fb), contiguous, pcm_chunk_frames(fb)),
            None => t.push_chunks(offset, count, s.data.len() as u64, contiguous, u32::MAX),
        }
        Ok(())
    }

    fn finish_mdat(&mut self) -> Result<()> {
        // Timecode samples.
        for i in 0..self.tracks.len() {
            let Some((vi, start)) = self.tracks[i].tmcd_source else { continue };
            let v = &self.tracks[vi];
            let vd = v.t.media_duration;
            let vts = v.cfg.timescale;
            let tts = self.tracks[i].cfg.timescale;
            let tc_dur = match &self.tracks[i].cfg.entry.codec {
                CodecConfig::Timecode(tc) => tc.frame_duration,
                _ => 1,
            };
            let d = rescale(vd, vts, tts).max(tc_dur as u64).min(u32::MAX as u64) as u32;
            self.w.write_all(&start.to_be_bytes())?;
            let off = self.pos - self.start;
            self.pos = advance(self.pos, 4)?;
            self.last_track = None;
            let t = &mut self.tracks[i].t;
            t.stts.push((1, d));
            t.sizes.push(4);
            t.sync.push(1);
            t.sample_count = 1;
            t.media_duration = d as u64;
            t.chunks.push((off, 1));
        }
        self.write_auto_subtitles()?;
        self.write_chapter_track()?;
        let size = self.pos - self.mdat_pos;
        if size <= u32::MAX as u64 {
            self.w.seek(SeekFrom::Start(self.mdat_pos))?;
            self.w.write_all(&(size as u32).to_be_bytes())?;
        } else {
            // Merge the placeholder into a 16-byte large-size mdat header.
            let mut h = [0u8; 16];
            h[..4].copy_from_slice(&1u32.to_be_bytes());
            h[4..8].copy_from_slice(b"mdat");
            h[8..].copy_from_slice(&(self.pos - self.pad_pos).to_be_bytes());
            self.w.seek(SeekFrom::Start(self.pad_pos))?;
            self.w.write_all(&h)?;
        }
        self.w.seek(SeekFrom::Start(self.pos))?;
        Ok(())
    }

    /// Add the QuickTime chapter track and its samples (one per chapter, each lasting until the next
    /// chapter or the end of the movie), referenced by `tref/chap` from the first video or audio
    /// track. A first chapter after the start is placed with an empty edit.
    fn write_chapter_track(&mut self) -> Result<()> {
        let ts = self.opts.movie_timescale.max(1);
        let duration = chapter_duration(&self.tracks, ts);
        self.chapters = normalize_chapters(&self.opts.chapters, Some(duration));
        let Some(first) = self.chapters.first().map(|c| c.start) else { return Ok(()) };
        let Some(host) = self.tracks.iter().position(|t| matches!(t.handler, Handler::Video | Handler::Audio)) else {
            // nothing to hang a QuickTime chapter track on; `chpl` still carries the chapters
            return Ok(());
        };
        // Every sample is built and every `u32` field it will be written as is checked before a
        // byte is written or a table mutated: a chapter interval past 2^32 movie ticks is an
        // error that leaves the output as it was, never a half-written chapter track after the
        // media and subtitle bytes.
        let mut samples: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(self.chapters.len());
        for (i, c) in self.chapters.iter().enumerate() {
            let end = self.chapters.get(i + 1).map_or(duration, |n| n.start);
            let d = u32::try_from(end.saturating_sub(c.start)).map_err(|_| Error::Mux("chapter longer than 2^32 movie ticks".into()))?;
            let data = text_sample(&c.title);
            let size = u32::try_from(data.len()).map_err(|_| Error::Mux("chapter title sample is too long".into()))?;
            samples.push((d, size, data));
        }
        let entry = SampleEntry {
            format: crate::isobmff::bytes::FourCc(*b"text"),
            data_reference_index: 1,
            codec: CodecConfig::Unknown { fourcc: crate::isobmff::bytes::FourCc(*b"text"), raw: text_sample_entry_payload() },
            video: None,
            audio: None,
            bitrate: None,
        };
        let mut cfg = TrackConfig::new(entry, ts);
        if first > 0 {
            cfg.edits = vec![
                Edit { segment_duration: first, media_time: -1, media_rate: 0x10000 },
                Edit { segment_duration: duration.saturating_sub(first), media_time: 0, media_rate: 0x10000 },
            ];
        }
        let id = self.tracks.len() as u32 + 1;
        let mut t = Tables::new();
        let off = self.pos - self.start;
        for (d, size, data) in &samples {
            self.w.write_all(data)?;
            self.pos = advance(self.pos, data.len())?;
            Tables::push_run(&mut t.stts, 1, *d);
            Tables::push_run(&mut t.ctts, 1, 0);
            t.sizes.push(*size);
            t.sample_count += 1;
            t.sync.push(t.sample_count as u32);
            t.media_duration += u64::from(*d);
        }
        t.comp_end = t.media_duration;
        t.chunks.push((off, self.chapters.len() as u32));
        self.last_track = None;
        self.tracks.push(WTrack {
            cfg,
            id,
            handler: Handler::Text,
            pcm_frame_bytes: None,
            t,
            tmcd_ref: None,
            tmcd_source: None,
            chap_ref: None,
            auto_subtitles: None,
            enabled: false,
        });
        if let Some(h) = self.tracks.get_mut(host) {
            h.chap_ref = Some(id);
        }
        Ok(())
    }

    fn build_moov(&self, shift: u64, force_co64: bool) -> Result<Vec<u8>> {
        let qt = self.opts.brand == Brand::Mov;
        let ts = self.opts.movie_timescale.max(1);
        let mut b = BoxBuf::new();
        let m = b.start(b"moov");
        write_mvhd(&mut b, ts, self.creation_time, movie_duration(&self.tracks, ts), self.tracks.len() as u32 + 1);
        for t in &self.tracks {
            write_trak(&mut b, t, ts, self.creation_time, qt, shift, force_co64)?;
        }
        write_udta(&mut b, &self.opts.metadata, &self.chapters, ts);
        b.end(m);
        Ok(b.buf)
    }

    /// Finish the file with `moov` after `mdat`. Returns the underlying writer.
    pub fn finish(mut self) -> Result<W> {
        self.finish_mdat()?;
        let moov = self.build_moov(0, false)?;
        self.w.write_all(&moov)?;
        self.w.flush()?;
        Ok(self.w)
    }
}

impl<W: Read + Write + Seek> Mp4Writer<W> {
    /// Finish with `moov` in front of `mdat` ("fast start"): media data is shifted forward in place.
    pub fn finish_faststart(mut self) -> Result<W> {
        self.move_index_to_front(|_, _| true)?;
        Ok(self.w)
    }

    /// Finish with the index in front, reporting `(bytes_moved, total_bytes)` before moving
    /// media data and after each chunk. The counts cover the bytes shifted in place.
    ///
    /// Return `false` from `progress` to stop. `Ok(None)` means the output is incomplete and
    /// must be discarded. I/O and muxing errors are still returned as errors.
    pub fn finish_faststart_with_progress(mut self, progress: impl FnMut(u64, u64) -> bool) -> Result<Option<W>> {
        self.move_index_to_front(progress).map(|finished| finished.then_some(self.w))
    }

    fn move_index_to_front(&mut self, mut progress: impl FnMut(u64, u64) -> bool) -> Result<bool> {
        self.finish_mdat()?;
        let (start, end) = (self.pad_pos, self.pos);
        let total = end - start;
        if !progress(0, total) {
            return Ok(false);
        }
        let mut moov = self.build_moov(0, false)?;
        let mut force = false;
        loop {
            let shift = moov.len() as u64;
            let next = self.build_moov(shift, force)?;
            if next.len() == moov.len() {
                moov = next;
                break;
            }
            // Offsets crossed the 32-bit boundary: switch to co64 (size only grows, so this converges).
            force = true;
            moov = next;
        }
        let shift = moov.len() as u64;
        let mut buf = vec![0u8; 1 << 20];
        let mut cur = end;
        while cur > start {
            let n = (cur - start).min(buf.len() as u64) as usize;
            cur -= n as u64;
            self.w.seek(SeekFrom::Start(cur))?;
            self.w.read_exact(&mut buf[..n])?;
            self.w.seek(SeekFrom::Start(cur + shift))?;
            self.w.write_all(&buf[..n])?;
            if !progress(end - cur, total) {
                return Ok(false);
            }
        }
        self.w.seek(SeekFrom::Start(start))?;
        self.w.write_all(&moov)?;
        self.w.seek(SeekFrom::Start(end + shift))?;
        self.w.flush()?;
        Ok(true)
    }
}
