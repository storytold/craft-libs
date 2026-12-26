//! [`TrackDecoder`]: one track's packets in, planar `f32` in WAV channel order out, whatever the
//! codec. The file-level [`crate::decode`] and [`crate::Decoder`] use it for their native routes;
//! an app with its own demuxer (MXF, MPEG-TS, a network stream) uses it directly.

#[cfg(feature = "aac-decode")]
use crate::aac;
#[cfg(feature = "ac3-decode")]
use crate::ac3;
#[cfg(feature = "alac-decode")]
use crate::alac;
#[cfg(feature = "mp3-decode")]
use crate::mp3;
#[cfg(feature = "mpa-decode")]
use crate::mpa;
#[cfg(feature = "opus-decode")]
use crate::opus;
use crate::pcm::{PcmKind, deinterleave};
#[cfg(feature = "vorbis-decode")]
use crate::vorbis::decoder as vorbis;
use crate::{AudioBuffer, AudioError, ChannelLayout, CodecId, CodecParams, Result, SampleFormat};

#[cfg(feature = "flac-decode")]
mod flac_packet;

/// How many leading packets [`TrackDecoder::new`] looks at.
pub const LOOKAHEAD_PACKETS: usize = 8;

/// The codec-specific decoder behind a [`TrackDecoder`].
enum Inner {
    #[cfg(feature = "aac-decode")]
    Aac {
        /// The decoder, with SBR on for HE-AAC.
        dec: Box<aac::Decoder>,
        /// HE-AAC: 2048 samples per access unit, at twice the core rate.
        sbr: bool,
        order: Option<&'static [usize]>,
        /// The format ADTS packets must keep, when their headers gave the configuration.
        adts_format: Option<AdtsFormat>,
    },
    #[cfg(feature = "alac-decode")]
    Alac {
        dec: alac::Decoder,
        order: Option<&'static [usize]>,
        /// 2^-(bit depth - 1): full scale to ±1.
        scale: f64,
    },
    #[cfg(feature = "flac-decode")]
    Flac(Box<flac_packet::FlacTrack>),
    /// The decoder, and what the packets read so far say of the track's packets.
    #[cfg(feature = "ac3-decode")]
    Ac3(Box<ac3::Decoder>, Ac3Packets),
    /// A 7.1 E-AC-3 track: each complete six-block access unit (the independent 5.1 core and its
    /// dependent rear pair) decodes with the programme decoder. A unit it cannot assemble decodes
    /// as before, through the core decoder, and its programme is placed in the same eight channels.
    #[cfg(feature = "ac3-decode")]
    Eac3Programme {
        programme: Box<ac3::ProgrammeDecoder>,
        core: Box<ac3::Decoder>,
        shape: Ac3Packets,
        /// Whether the core decoder took the previous unit, whose overlap the next one continues.
        core_last: bool,
    },
    #[cfg(feature = "opus-decode")]
    Opus {
        dec: Box<opus::Decoder>,
        order: Option<&'static [usize]>,
    },
    /// The decoder, and whether a packet has held several frames.
    #[cfg(feature = "mpa-decode")]
    Mpa {
        dec: Box<mpa::Decoder>,
        several: bool,
    },
    /// The Layer III decoder, the samples per channel of a frame (1152, or 576 at the lower
    /// sampling frequencies), and whether a packet has held several frames.
    #[cfg(feature = "mp3-decode")]
    Mp3 {
        dec: Box<mp3::Decoder>,
        samples: usize,
        several: bool,
    },
    #[cfg(feature = "vorbis-decode")]
    Vorbis {
        dec: Box<vorbis::Decoder>,
        order: Option<&'static [usize]>,
    },
    Pcm {
        kind: PcmKind,
        channels: usize,
    },
}

/// Reads the frames a packet holds from its data, given the frames of a full packet.
#[cfg(feature = "decode-native")]
pub(crate) type PacketFrames = fn(&[u8], u64) -> Option<u64>;

/// Decodes the packets of one audio track to planar `f32`, in WAV channel order when
/// [`TrackDecoder::layout`] is ordered.
///
/// It takes the track's [`CodecParams`] (from `isobmff::Track::codec_params`,
/// `matroska::Track::codec_params`, `ogg::Stream::codec_params`, or built by hand for another
/// container) and decodes AAC (LC, and HE-AAC with its SBR high band), ALAC, FLAC, Opus, AC-3/E-AC-3,
/// MP1/MP2, MP3, Vorbis and PCM. Container timing (AAC priming, Opus pre-skip, end trimming) is the
/// caller's: every decoded sample is returned.
///
/// ```no_run
/// # fn demo(params: &craft_audio::CodecParams, packets: &[Vec<u8>]) -> craft_audio::Result<()> {
/// use craft_audio::TrackDecoder;
///
/// let lookahead: Vec<&[u8]> = packets.iter().take(8).map(Vec::as_slice).collect();
/// let mut dec = TrackDecoder::new(params, &lookahead)?;
/// println!("{} at {} Hz, {}", dec.codec().name(), dec.sample_rate(), dec.layout());
/// for p in packets {
///     let block = match dec.decode(p) {
///         Ok(block) => block,
///         Err(_) => dec.conceal(Some(p))?, // keep the timing across a damaged packet
///     };
///     // block.channels: one Vec<f32> per channel
/// }
/// # Ok(()) }
/// ```
pub struct TrackDecoder {
    inner: Inner,
    codec: CodecId,
    sample_rate: u32,
    layout: ChannelLayout,
    sample_format: SampleFormat,
    /// Frames of the last decoded packet, the length of a concealed one when the codec does not
    /// say.
    last_frames: usize,
}

impl std::fmt::Debug for TrackDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackDecoder")
            .field("codec", &self.codec)
            .field("sample_rate", &self.sample_rate)
            .field("layout", &self.layout)
            .finish_non_exhaustive()
    }
}

impl TrackDecoder {
    /// A decoder for the track `params` describes. `lookahead` holds the track's first packets
    /// (up to [`LOOKAHEAD_PACKETS`]; empty when they are not at hand): HE-AAC signalled only
    /// inside the stream is found in them, and AC-3 and MPEG audio take their rate and channel
    /// layout (MPEG audio its layer too) from the first frame. Without them those are taken from
    /// `params` and set from the first decoded packet.
    ///
    /// Streams without codec configuration are accepted where the packets carry it: AAC with
    /// empty `extradata` takes its configuration from the ADTS headers of the lookahead (MPEG-TS,
    /// raw `.aac`), the one most of them share, and ADTS headers are stripped from every packet;
    /// Opus with empty `extradata` and 1 or 2 `channels` (RTP, MPEG-TS) needs no `OpusHead`. Other
    /// missing configuration is [`AudioError::Malformed`].
    ///
    /// FLAC needs the `fLaC` magic and metadata blocks, starting with STREAMINFO, in `extradata`.
    /// ALAC needs its magic cookie in `extradata`, and Vorbis its three header packets
    /// (identification, comment and setup), Xiph-laced as Ogg and Matroska give them.
    ///
    /// Unavailable packet codecs return [`AudioError::Unsupported`].
    pub fn new(params: &CodecParams, lookahead: &[&[u8]]) -> Result<TrackDecoder> {
        #[cfg(not(feature = "aac-decode"))]
        let _ = lookahead;
        let rate = params.sample_rate.unwrap_or(0);
        let channels = usize::from(params.channels.unwrap_or(0));
        // AC-3 and MPEG audio read their parameters from the first frame; AAC reads the lookahead;
        // Opus needs none.
        #[cfg_attr(not(any(feature = "ac3-decode", feature = "mpa-decode")), allow(unused_variables))]
        let first = lookahead.first().copied().unwrap_or_default();
        // MP4 and Matroska packets may hold several MPEG audio frames: then they are not all
        // one frame long.
        #[cfg(feature = "mpa-decode")]
        let several = lookahead.iter().any(|p| mpa_packet_frames(p).0 > 1);
        let (inner, codec, sample_rate, layout, sample_format) = match params.codec {
            #[cfg(feature = "aac-decode")]
            CodecId::Aac | CodecId::HeAac => {
                // ADTS-framed packets (MPEG-TS, raw `.aac`) carry their configuration in each
                // header: without extradata, the headers of the lookahead give it.
                let payloads: Vec<&[u8]> = lookahead
                    .iter()
                    .take(LOOKAHEAD_PACKETS)
                    .flat_map(|p| adts_frames(p).map_or_else(|| vec![*p], |frames| frames.into_iter().map(|(_, unit)| unit).collect()))
                    .collect();
                let mut adts_format = None;
                let asc = if params.extradata.is_empty() {
                    let headers: Vec<aac::AdtsHeader> = lookahead.iter().filter_map(|p| aac::AdtsHeader::parse(p).ok()).collect();
                    let h = adts_stream_header(&headers).ok_or_else(|| {
                        AudioError::Malformed("AAC track without an AudioSpecificConfig (extradata), and its packets are not ADTS".into())
                    })?;
                    adts_format = Some(adts_format_of(&h));
                    adts_config(&h, &payloads)?
                } else {
                    params.extradata.clone()
                };
                let asc = asc.as_slice();
                let mut dec = aac::Decoder::new(asc)?;
                let out = aac::output_rate(asc, payloads.iter().copied()).unwrap_or(dec.sample_rate());
                let sbr = dec.sample_rate().checked_mul(2) == Some(out);
                let codec = if sbr { CodecId::HeAac } else { CodecId::Aac };
                // Only SBR at twice the core rate is decoded; any other signalled rate plays the core.
                dec.set_sbr(sbr);
                let out = dec.sample_rate();
                // a program config element that spells out a configuration has its speakers
                let cfg = aac::speaker_config(dec.config());
                let layout = aac_layout(cfg, dec.channels());
                let order = layout.is_ordered().then(|| aac::wav_order(cfg)).flatten();
                (Inner::Aac { dec: Box::new(dec), sbr, order, adts_format }, codec, out, layout, SampleFormat::Compressed)
            }
            #[cfg(feature = "alac-decode")]
            CodecId::Alac => {
                if params.extradata.is_empty() {
                    return Err(AudioError::Malformed("ALAC track without a magic cookie (extradata)".into()));
                }
                let dec = alac::Decoder::new(&params.extradata)?;
                let cfg = *dec.config();
                // The cookie's rate is the codec's; the container's stands in when it is 0.
                let rate = if cfg.sample_rate > 0 { cfg.sample_rate } else { rate };
                if rate == 0 {
                    return Err(AudioError::Malformed("ALAC track without a sample rate in its cookie or container".into()));
                }
                let (layout, order) = if cfg.has_standard_layout() {
                    (ChannelLayout::from_mask(alac::channel_mask(cfg.channels)), alac::wav_order(cfg.channels))
                } else {
                    (ChannelLayout::unordered(u16::from(cfg.channels)), None)
                };
                let sample_format = match cfg.bit_depth {
                    1..=8 => SampleFormat::Int8,
                    9..=16 => SampleFormat::Int16,
                    17..=24 => SampleFormat::Int24,
                    _ => SampleFormat::Int32,
                };
                let scale = 2f64.powi(1 - i32::from(cfg.bit_depth));
                (Inner::Alac { dec, order, scale }, CodecId::Alac, rate, layout, sample_format)
            }
            #[cfg(feature = "flac-decode")]
            CodecId::Flac => {
                let (track, layout) = flac_packet::FlacTrack::new(&params.extradata)?;
                let rate = track.info.sample_rate;
                let sample_format = match track.info.bits_per_sample {
                    4..=8 => SampleFormat::Int8,
                    9..=16 => SampleFormat::Int16,
                    17..=24 => SampleFormat::Int24,
                    _ => SampleFormat::Int32,
                };
                (Inner::Flac(Box::new(track)), CodecId::Flac, rate, layout, sample_format)
            }
            #[cfg(feature = "ac3-decode")]
            CodecId::Ac3 | CodecId::Eac3 => match ac3::parse_header(first) {
                Ok(h) if eac3_access_units(first).first().is_some_and(|unit| eac3_programme_7_1(unit)) => (
                    Inner::Eac3Programme {
                        programme: Box::new(ac3::ProgrammeDecoder::new(ChannelLayout::SURROUND_7_1)),
                        core: Box::default(),
                        shape: Ac3Packets::of(lookahead),
                        core_last: false,
                    },
                    CodecId::Eac3,
                    h.sample_rate,
                    ChannelLayout::SURROUND_7_1,
                    SampleFormat::Compressed,
                ),
                Ok(h) => {
                    let codec = if h.is_eac3() { CodecId::Eac3 } else { CodecId::Ac3 };
                    (Inner::Ac3(Box::default(), Ac3Packets::of(lookahead)), codec, h.sample_rate, ac3_layout(&h), SampleFormat::Compressed)
                }
                Err(_) => (
                    Inner::Ac3(Box::default(), Ac3Packets::default()),
                    params.codec,
                    rate,
                    ChannelLayout::unordered(crate::layout::count(channels)),
                    SampleFormat::Compressed,
                ),
            },
            #[cfg(feature = "opus-decode")]
            CodecId::Opus => {
                // Opus over RTP or in MPEG-TS has no OpusHead: mono and stereo need none (RFC 7845
                // mapping family 0), so one is made from the channel count.
                let head = match (params.extradata.is_empty(), channels) {
                    (false, _) => opus::OpusHead::parse(&params.extradata)?,
                    (true, 1 | 2) => opus::OpusHead::parse(&default_opus_head(channels as u8, rate))?,
                    (true, _) => {
                        return Err(AudioError::Malformed("Opus track without an OpusHead (extradata) needs 1 or 2 channels".into()));
                    }
                };
                let layout = opus_layout(&head);
                let order = if head.mapping_family == 1 { opus::wav_order(head.channels) } else { None };
                let dec = opus::Decoder::from_head(head, 48_000)?;
                (Inner::Opus { dec: Box::new(dec), order }, CodecId::Opus, 48_000, layout, SampleFormat::Compressed)
            }
            #[cfg(feature = "mpa-decode")]
            CodecId::Mp1 | CodecId::Mp2 | CodecId::Mp3 => match mpa::parse_header(first) {
                #[cfg(feature = "mp3-decode")]
                Ok(h) if h.layer == 3 => {
                    let mut dec = Box::<mp3::Decoder>::default();
                    dec.prime(h);
                    (Inner::Mp3 { dec, samples: h.samples(), several }, CodecId::Mp3, h.sample_rate, mpa_layout(&h), SampleFormat::Compressed)
                }
                #[cfg(not(feature = "mp3-decode"))]
                Ok(h) if h.layer == 3 => return Err(unsupported(CodecId::Mp3)),
                Ok(h) => {
                    let codec = if h.layer == 1 { CodecId::Mp1 } else { CodecId::Mp2 };
                    (Inner::Mpa { dec: Box::default(), several }, codec, h.sample_rate, mpa_layout(&h), SampleFormat::Compressed)
                }
                // Without a first frame, the container's rate and channels stand in until the
                // first frame is decoded.
                #[cfg(feature = "mp3-decode")]
                Err(_) if params.codec == CodecId::Mp3 => (
                    Inner::Mp3 { dec: Box::default(), samples: if rate >= 32_000 { 1152 } else { 576 }, several },
                    CodecId::Mp3,
                    rate,
                    ChannelLayout::default_for(crate::layout::count(channels)),
                    SampleFormat::Compressed,
                ),
                #[cfg(not(feature = "mp3-decode"))]
                Err(_) if params.codec == CodecId::Mp3 => return Err(unsupported(CodecId::Mp3)),
                Err(_) => (
                    Inner::Mpa { dec: Box::default(), several },
                    params.codec,
                    rate,
                    ChannelLayout::default_for(crate::layout::count(channels)),
                    SampleFormat::Compressed,
                ),
            },
            #[cfg(feature = "vorbis-decode")]
            CodecId::Vorbis => {
                let headers = xiph_unlace(&params.extradata)
                    .filter(|h| h.len() == 3)
                    .ok_or_else(|| AudioError::Malformed("Vorbis track without its three header packets (extradata)".into()))?;
                let [id, comment, setup] = [&headers[0], &headers[1], &headers[2]];
                let dec = vorbis::Decoder::new(id, comment, setup)?;
                let channels = usize::from(dec.identification().channels);
                let (layout, order) = vorbis_layout(channels);
                let rate = dec.identification().sample_rate;
                (Inner::Vorbis { dec: Box::new(dec), order }, CodecId::Vorbis, rate, layout, SampleFormat::Compressed)
            }
            CodecId::Pcm => {
                let pcm = params.pcm.ok_or_else(|| AudioError::Malformed("PCM track without a sample format".into()))?;
                let (kind, sample_format) = pcm_kind(pcm.bits, pcm.float, pcm.big_endian, !pcm.signed)
                    .ok_or_else(|| AudioError::Unsupported(format!("{}-bit PCM", pcm.bits)))?;
                if channels == 0 || rate == 0 {
                    return Err(AudioError::Malformed("PCM track without channels or a sample rate".into()));
                }
                (Inner::Pcm { kind, channels }, CodecId::Pcm, rate, ChannelLayout::default_for(crate::layout::count(channels)), sample_format)
            }
            other => return Err(unsupported(other)),
        };
        Ok(TrackDecoder { inner, codec, sample_rate, layout, sample_format, last_frames: 0 })
    }

    /// The codec, refined from the stream: [`CodecId::HeAac`] for AAC with spectral band
    /// replication, `Eac3` for Dolby Digital Plus, `Mp1`/`Mp2` by layer.
    pub fn codec(&self) -> CodecId {
        self.codec
    }

    /// The rate of the decoded audio (for HE-AAC, twice the AAC-LC core rate).
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The speakers of the decoded channels; ordered layouts come in WAV order.
    pub fn layout(&self) -> ChannelLayout {
        self.layout
    }

    /// The number of decoded channels.
    pub fn channels(&self) -> u16 {
        self.layout.channels()
    }

    /// The stored sample format: the PCM depth, or [`SampleFormat::Compressed`].
    pub fn sample_format(&self) -> SampleFormat {
        self.sample_format
    }

    /// The exact codec configuration for a FLAC track.
    #[cfg(feature = "flac-decode")]
    pub fn flac_stream_info(&self) -> Option<crate::flac::StreamInfo> {
        match &self.inner {
            Inner::Flac(track) => Some(track.info),
            _ => None,
        }
    }

    /// The FLAC packet's actual sample count, including a short final frame. This requires an
    /// intact header and matching stream format but can read through a damaged frame body.
    #[cfg(feature = "flac-decode")]
    pub fn flac_packet_frames(&self, packet: &[u8]) -> Option<usize> {
        match &self.inner {
            Inner::Flac(track) => track.packet_frames(packet),
            _ => None,
        }
    }

    /// Decode one packet. An MP4 or Matroska packet may hold several AC-3 or MPEG audio frames;
    /// an E-AC-3 dependent substream decodes to no frames. A packet that fails is an error for
    /// every codec: call [`TrackDecoder::conceal`] for audio of its length, so what follows keeps
    /// its timing.
    pub fn decode(&mut self, packet: &[u8]) -> Result<AudioBuffer> {
        // A packet decoded only in part says nothing of how long packets are.
        #[cfg_attr(not(any(feature = "ac3-decode", feature = "mpa-decode")), allow(unused_mut))]
        let mut partial = false;
        let channels = match &mut self.inner {
            #[cfg(feature = "aac-decode")]
            Inner::Aac { dec, order, adts_format, .. } => {
                let mut out: Vec<Vec<f32>> = Vec::new();
                let units = match adts_frames(packet) {
                    Some(frames) => adts_units(frames, *adts_format)?,
                    None => vec![packet],
                };
                // A failed frame leaves the decoder as it was, so the frames before it in the
                // packet must too: their audio is replaced by the packet's concealment.
                let before = (units.len() > 1).then(|| dec.clone());
                let (mut now, mut layout) = (*order, self.layout);
                let mut packet_speakers = None;
                let mut mixed = false;
                let decoded = units.into_iter().try_for_each(|unit| {
                    let frame = dec.decode(unit)?;
                    // A program config element in the frame can reorder the elements and keep their number.
                    let cfg = aac::speaker_config(dec.config());
                    let speakers = aac_layout(cfg, dec.channels());
                    // Frames with another channel count fail the packet, as a frame that does not decode.
                    let first = *packet_speakers.get_or_insert(speakers);
                    if first.channels() != speakers.channels() {
                        return Err(AudioError::Malformed("the frames of a packet change the channel count".into()));
                    }
                    // One buffer has one layout: frames with other speakers cannot join it. The rest
                    // still decode, so that the decoder ends where the stream does.
                    mixed |= first != speakers;
                    let wav = speakers.is_ordered().then(|| aac::wav_order(cfg)).flatten();
                    if wav != now {
                        (now, layout) = (wav, speakers);
                    }
                    if mixed { Ok(()) } else { append(&mut out, reorder(frame, now)) }
                });
                if let Err(e) = decoded {
                    if let Some(before) = before {
                        *dec = before;
                    }
                    return Err(e);
                }
                *order = now;
                self.layout = layout;
                // Every frame decoded, so the decoder keeps the configuration of the last one: the
                // packets after it may use its elements without repeating its program config. Only
                // this packet's audio is refused, to be concealed in that layout.
                if mixed {
                    return Err(AudioError::Malformed("the frames of a packet change the speaker layout".into()));
                }
                out
            }
            #[cfg(feature = "alac-decode")]
            Inner::Alac { dec, order, scale } => {
                let decoded = dec.decode(packet)?;
                let floats = decoded.into_iter().map(|c| c.into_iter().map(|v| (f64::from(v) * *scale) as f32).collect()).collect();
                reorder(floats, *order)
            }
            #[cfg(feature = "flac-decode")]
            Inner::Flac(track) => track.decode(packet)?,
            #[cfg(feature = "mpa-decode")]
            Inner::Mpa { dec, several } => {
                let (out, first, count, cut) = mpa_frames(packet, |f| dec.decode(f))?;
                *several |= count > 1;
                partial = cut;
                if let Some(h) = first.filter(|_| self.last_frames == 0) {
                    self.sample_rate = h.sample_rate;
                    self.layout = mpa_layout(&h);
                }
                out
            }
            #[cfg(feature = "mp3-decode")]
            Inner::Mp3 { dec, samples, several } => {
                let (out, first, count, cut) = mpa_frames(packet, |f| dec.decode(f))?;
                *several |= count > 1;
                partial = cut;
                if let Some(h) = first {
                    *samples = h.samples();
                    if self.last_frames == 0 {
                        self.sample_rate = h.sample_rate;
                        self.layout = mpa_layout(&h);
                    }
                }
                out
            }
            #[cfg(feature = "ac3-decode")]
            Inner::Ac3(d, shape) => {
                let mut out: Vec<Vec<f32>> = Vec::new();
                let mut p = 0;
                while let Some(rest) = packet.get(p..).filter(|r| !r.is_empty()) {
                    let f = match d.decode(rest) {
                        Ok(f) => f,
                        Err(e) if out.is_empty() => return Err(e.into()),
                        Err(_) => {
                            partial = true;
                            break;
                        }
                    };
                    p += f.header.frame_bytes.max(1);
                    shape.short |= f.header.is_primary() && f.header.samples() < AC3_FRAME_SAMPLES;
                    if !f.channels.is_empty() {
                        if self.last_frames == 0 {
                            self.sample_rate = f.header.sample_rate;
                            self.layout = ac3_layout(&f.header);
                        }
                        append(&mut out, f.channels)?;
                    }
                }
                let frames = out.first().map_or(0, Vec::len);
                shape.varies |= !partial && frames > 0 && shape.first > 0 && frames != shape.first;
                out
            }
            #[cfg(feature = "ac3-decode")]
            Inner::Eac3Programme { programme, core, shape, core_last } => {
                let mut out: Vec<Vec<f32>> = Vec::new();
                for unit in eac3_access_units(packet) {
                    // Each unit decodes on its own: a complete 7.1 unit through the programme
                    // decoder, any other (for example one without its dependent substream) through
                    // the core decoder, placed in the same eight channels. A decoder's overlap is
                    // only valid for the unit right before; on a switch it starts clean.
                    if ac3_syncframes(unit).any(|h| h.strmtyp == 1) {
                        if *core_last {
                            programme.reset();
                        }
                        if let Ok(f) = programme.decode(unit) {
                            self.sample_rate = f.sample_rate;
                            append(&mut out, f.channels)?;
                            *core_last = false;
                            continue;
                        }
                    }
                    if !*core_last {
                        core.reset();
                    }
                    *core_last = true;
                    let mut p = 0;
                    while let Some(rest) = unit.get(p..).filter(|r| !r.is_empty()) {
                        let f = match core.decode(rest) {
                            Ok(f) => f,
                            Err(e) if out.is_empty() => return Err(e.into()),
                            Err(_) => {
                                partial = true;
                                break;
                            }
                        };
                        p += f.header.frame_bytes.max(1);
                        shape.short |= f.header.is_primary() && f.header.samples() < AC3_FRAME_SAMPLES;
                        if !f.channels.is_empty() {
                            self.sample_rate = f.header.sample_rate;
                            append(&mut out, into_7_1(f.channels, ac3_layout(&f.header)))?;
                        }
                    }
                    if partial {
                        break;
                    }
                }
                let frames = out.first().map_or(0, Vec::len);
                shape.varies |= !partial && frames > 0 && shape.first > 0 && frames != shape.first;
                out
            }
            #[cfg(feature = "opus-decode")]
            Inner::Opus { dec, order } => {
                let out = dec.decode(Some(packet))?;
                reorder(out, *order)
            }
            #[cfg(feature = "vorbis-decode")]
            Inner::Vorbis { dec, order } => {
                let out = dec.decode_packet(packet)?;
                reorder(out, *order)
            }
            Inner::Pcm { kind, channels } => {
                let frames = (packet.len() / (kind.bytes() * *channels).max(1)) as u64;
                deinterleave(packet, *kind, *channels, frames)?
            }
        };
        if let Some(n) = channels.iter().map(Vec::len).min().filter(|&n| n > 0 && !partial) {
            self.last_frames = n;
            if channels.len() != usize::from(self.layout.channels()) {
                self.layout = ChannelLayout::unordered(crate::layout::count(channels.len()));
            }
        }
        Ok(AudioBuffer { sample_rate: self.sample_rate, channels })
    }

    /// What stands in for a lost or undecodable packet (`packet` when its bytes are at hand):
    /// Opus's loss concealment, the tail of the last Vorbis block, or silence, as long as the packet
    /// would have been (from its TOC, frame header or Vorbis mode, the codec's frame length, or the
    /// last packet). Empty when the length is unknown.
    /// Fails with [`AudioError::TooLarge`](crate::AudioError::TooLarge) when that silence would pass
    /// the decode limit (2^30 samples, as [`decode`](Self::decode) has) or cannot be allocated,
    /// rather than return less than the packet's length.
    pub fn conceal(&mut self, packet: Option<&[u8]>) -> Result<AudioBuffer> {
        let data = packet.unwrap_or_default();
        let frames = match &mut self.inner {
            #[cfg(feature = "opus-decode")]
            Inner::Opus { dec, order } => {
                let order = *order;
                if let Ok(out) = dec.conceal(packet) {
                    return Ok(AudioBuffer { sample_rate: self.sample_rate, channels: reorder(out, order) });
                }
                None
            }
            // the previous block's tail, as long as the packet would have been
            #[cfg(feature = "vorbis-decode")]
            Inner::Vorbis { dec, order } => {
                let order = *order;
                return Ok(AudioBuffer { sample_rate: self.sample_rate, channels: reorder(dec.conceal(packet), order) });
            }
            #[cfg(feature = "aac-decode")]
            Inner::Aac { sbr, .. } => {
                let per_unit = aac::FRAME_LEN * if *sbr { 2 } else { 1 };
                match adts_frames(data) {
                    Some(f) => Some(f.iter().map(|(h, _)| usize::from(h.raw_data_blocks)).sum::<usize>().min(MAX_ADTS_FRAMES_PER_PACKET) * per_unit),
                    // A packet lost whole: as long as the last one, in a stream of multi-frame
                    // packets as in any other.
                    None if data.is_empty() && self.last_frames > 0 => Some(self.last_frames),
                    None => Some(per_unit),
                }
            }
            // A damaged packet whose header survives says its length; otherwise a packet is as
            // long as the last one (a full one at the start).
            #[cfg(feature = "alac-decode")]
            Inner::Alac { dec, .. } => {
                Some(dec.packet_frames(data).unwrap_or(if self.last_frames > 0 { self.last_frames } else { dec.config().frame_length as usize }))
            }
            #[cfg(feature = "flac-decode")]
            Inner::Flac(track) => track.packet_frames(data),
            #[cfg(feature = "ac3-decode")]
            Inner::Ac3(..) | Inner::Eac3Programme { .. } => Some(ac3_packet_frames(data)),
            #[cfg(feature = "mpa-decode")]
            // a packet lost before any has decoded is a frame
            Inner::Mpa { .. } => Some(match mpa_packet_frames(data) {
                (0, _) if self.last_frames == 0 && self.codec == CodecId::Mp1 => 384,
                (0, _) if self.last_frames == 0 => 1152,
                (_, n) => n,
            }),
            // a packet lost whole is as long as the last one, a frame at the start
            #[cfg(feature = "mp3-decode")]
            Inner::Mp3 { samples, .. } => Some(match mpa_packet_frames(data) {
                (0, _) if self.last_frames > 0 => self.last_frames,
                (0, _) => *samples,
                (_, n) => n,
            }),
            Inner::Pcm { kind, channels } => Some(data.len() / (kind.bytes() * *channels).max(1)),
        };
        let frames = frames.filter(|&n| n > 0).unwrap_or(self.last_frames);
        Ok(AudioBuffer { sample_rate: self.sample_rate, channels: crate::pcm::silence(usize::from(self.layout.channels()), frames)? })
    }

    /// The frames every packet decodes to, for codecs whose packets all have one length: AAC
    /// (1024, 2048 for HE-AAC; a packet of several ADTS frames decodes to that many times this) and
    /// AC-3 / E-AC-3 (the frames of the last decoded packet, else of the first packet's primary
    /// syncframes, else 1536) and MP1/MP2/MP3 (one frame per packet; 576 for MP3 at the lower
    /// sampling frequencies); `None` for Opus, PCM and ALAC (whose last packet is shorter; the
    /// container's timing says), for AC-3 / E-AC-3 whose packets read so far differ in length,
    /// and for MPEG audio once a packet (in the lookahead or decoded) has held several frames.
    pub fn frames_per_packet(&self) -> Option<usize> {
        match &self.inner {
            #[cfg(feature = "aac-decode")]
            Inner::Aac { sbr, .. } => Some(aac::FRAME_LEN * if *sbr { 2 } else { 1 }),
            #[cfg(feature = "alac-decode")]
            Inner::Alac { .. } => None,
            #[cfg(feature = "flac-decode")]
            Inner::Flac(..) => None,
            #[cfg(feature = "ac3-decode")]
            Inner::Ac3(_, shape) | Inner::Eac3Programme { shape, .. } if shape.varies => None,
            #[cfg(feature = "ac3-decode")]
            Inner::Ac3(_, shape) | Inner::Eac3Programme { shape, .. } => Some(match (self.last_frames, shape.first) {
                (0, 0) => AC3_FRAME_SAMPLES,
                (0, n) | (n, _) => n,
            }),
            #[cfg(feature = "opus-decode")]
            Inner::Opus { .. } => None,
            #[cfg(feature = "mpa-decode")]
            Inner::Mpa { several: true, .. } => None,
            #[cfg(feature = "mpa-decode")]
            Inner::Mpa { .. } => Some(if self.codec == CodecId::Mp1 { 384 } else { 1152 }),
            #[cfg(feature = "mp3-decode")]
            Inner::Mp3 { several: true, .. } => None,
            #[cfg(feature = "mp3-decode")]
            Inner::Mp3 { samples, .. } => Some(*samples),
            #[cfg(feature = "vorbis-decode")]
            Inner::Vorbis { .. } => None,
            Inner::Pcm { .. } => None,
        }
    }

    /// The frames of a full packet, for codecs whose packets all have that length except ones
    /// at the end of the stream: ALAC's frame length (only the last packet is shorter). Where
    /// [`Self::frames_per_packet`] is `Some`, the same value.
    #[cfg(feature = "decode-native")]
    pub(crate) fn full_packet_frames(&self) -> Option<usize> {
        match &self.inner {
            #[cfg(feature = "alac-decode")]
            Inner::Alac { dec, .. } => Some(dec.config().frame_length as usize),
            _ => self.frames_per_packet(),
        }
    }

    /// The block size a Vorbis packet counts as, read from its first byte: its mode's, else the
    /// previous block's (`prev`), else the short one, as its concealment counts it; `None` for
    /// other codecs.
    #[cfg(feature = "decode-native")]
    pub(crate) fn vorbis_block_size(&self, packet: &[u8], prev: Option<usize>) -> Option<usize> {
        match &self.inner {
            Inner::Vorbis { dec, .. } => Some(dec.block_size_or(Some(packet), prev)),
            _ => None,
        }
    }

    /// Whether a Vorbis packet's first byte names a mode of the stream, so that its block size
    /// does not depend on the packet before it; `false` for other codecs.
    #[cfg(feature = "decode-native")]
    pub(crate) fn vorbis_mode_readable(&self, packet: &[u8]) -> bool {
        match &self.inner {
            Inner::Vorbis { dec, .. } => dec.block_size(packet).is_some(),
            _ => false,
        }
    }

    /// How many frames a packet holds, read from the packet alone, for codecs whose packets
    /// say: ALAC's headers (given the frame length).
    #[cfg(feature = "decode-native")]
    pub(crate) fn packet_frames_reader(&self) -> Option<PacketFrames> {
        match &self.inner {
            #[cfg(feature = "alac-decode")]
            Inner::Alac { .. } => Some(crate::alac::header_frames),
            _ => None,
        }
    }

    /// Frames to decode before a seek target and drop, so the decoder has settled when the target
    /// is reached: two AAC frames, 320 ms of Opus (more than the 80 ms RFC 7845 §4.6 asks for at
    /// least, so that CELT's energy prediction has settled), one AC-3 or MP1/MP2 frame
    /// (their filter banks overlap one frame), for MP3 the frames its bit reservoir can reach back
    /// over and two more, none for ALAC (its packets decode independently)
    /// and PCM. Vorbis is none too, but after a reset its first packet only primes the overlap and
    /// decodes to no frames, so a caller starts decoding one packet before the target. E-AC-3
    /// syncframes of fewer than six blocks may reuse exponents from any syncframe before them, so
    /// once one has been read the stream decodes from its start (`usize::MAX`).
    pub fn preroll(&self) -> usize {
        match &self.inner {
            #[cfg(feature = "aac-decode")]
            Inner::Aac { sbr, .. } => 2 * aac::FRAME_LEN * if *sbr { 2 } else { 1 },
            #[cfg(feature = "alac-decode")]
            Inner::Alac { .. } => 0,
            #[cfg(feature = "flac-decode")]
            Inner::Flac(..) => 0,
            #[cfg(feature = "ac3-decode")]
            Inner::Ac3(_, shape) | Inner::Eac3Programme { shape, .. } if shape.short => usize::MAX,
            #[cfg(feature = "ac3-decode")]
            Inner::Ac3(..) | Inner::Eac3Programme { .. } => AC3_FRAME_SAMPLES,
            #[cfg(feature = "opus-decode")]
            Inner::Opus { .. } => OPUS_PREROLL_FRAMES,
            #[cfg(feature = "mpa-decode")]
            Inner::Mpa { .. } => self.last_frames.max(1152),
            // the bit reservoir reaches up to 511 bytes back: as many frames as that takes
            #[cfg(feature = "mp3-decode")]
            Inner::Mp3 { dec, samples, .. } => dec.preroll().unwrap_or(MP3_PREROLL_FRAMES * *samples),
            #[cfg(feature = "vorbis-decode")]
            Inner::Vorbis { .. } => 0,
            Inner::Pcm { .. } => 0,
        }
    }

    /// Forget the decoder state, for a seek: the next packet decodes as if it were the first
    /// (codecs with overlap, such as AAC and Opus, need [`TrackDecoder::preroll`] frames to
    /// settle).
    pub fn reset(&mut self) {
        // the packet before a seek says nothing about the length of a packet lost after it
        self.last_frames = 0;
        match &mut self.inner {
            #[cfg(feature = "aac-decode")]
            Inner::Aac { dec, .. } => dec.reset(),
            #[cfg(feature = "alac-decode")]
            Inner::Alac { .. } => {}
            #[cfg(feature = "flac-decode")]
            Inner::Flac(..) => {}
            #[cfg(feature = "ac3-decode")]
            Inner::Ac3(d, _) => d.reset(),
            #[cfg(feature = "ac3-decode")]
            Inner::Eac3Programme { programme, core, core_last, .. } => {
                programme.reset();
                core.reset();
                *core_last = false;
            }
            #[cfg(feature = "opus-decode")]
            Inner::Opus { dec, .. } => dec.reset(),
            #[cfg(feature = "mpa-decode")]
            Inner::Mpa { dec, .. } => dec.reset(),
            #[cfg(feature = "mp3-decode")]
            Inner::Mp3 { dec, .. } => dec.reset(),
            #[cfg(feature = "vorbis-decode")]
            Inner::Vorbis { dec, .. } => dec.reset(),
            Inner::Pcm { .. } => {}
        }
    }
}

fn unsupported(codec: CodecId) -> AudioError {
    let feature = match codec {
        CodecId::Aac | CodecId::HeAac => Some("aac-decode"),
        CodecId::Alac => Some("alac-decode"),
        CodecId::Flac => Some("flac-decode"),
        CodecId::Ac3 | CodecId::Eac3 => Some("ac3-decode"),
        CodecId::Opus => Some("opus-decode"),
        CodecId::Mp1 | CodecId::Mp2 => Some("mpa-decode"),
        CodecId::Mp3 => Some("mp3-decode"),
        CodecId::Vorbis => Some("vorbis-decode"),
        _ => None,
    };
    match feature {
        // A codec this crate decodes, in a build without its feature.
        Some(f) => AudioError::Unsupported(format!("decoding {} needs the `{f}` feature", codec.name())),
        None if cfg!(feature = "symphonia") && matches!(codec, CodecId::Flac | CodecId::Vorbis) => {
            AudioError::Unsupported(format!("no native {} packet decoder yet (craft_audio::decode reads it through symphonia)", codec.name()))
        }
        None => AudioError::Unsupported(format!("no native {} packet decoder yet", codec.name())),
    }
}

/// `channels` reordered by `order` (output channel → decoded channel); unchanged when the counts
/// differ.
#[cfg(any(feature = "aac-decode", feature = "alac-decode", feature = "opus-decode", feature = "vorbis-decode"))]
fn reorder(mut channels: Vec<Vec<f32>>, order: Option<&[usize]>) -> Vec<Vec<f32>> {
    match order {
        Some(order) if order.len() == channels.len() => order.iter().map(|&c| channels.get_mut(c).map(std::mem::take).unwrap_or_default()).collect(),
        _ => channels,
    }
}

/// Frames of Opus (at 48 kHz) decoded before a seek target: 320 ms. CELT codes each band's energy
/// in the base-2 log domain, predicted from the frame before (RFC 6716 §4.3.2.1), so the energies a
/// seek resets linger: each frame scales their difference in log energy from a decode from the
/// start by the time-prediction coefficient, 1/2 for 20 ms frames. That halves the log energy
/// error, not the output error; once the log energy error is small, the output error falls with
/// it, by about 6 dB a frame. The figures that follow were measured, not derived, on white noise
/// and on 440 Hz and 1 kHz tones coded in 20 ms CELT frames, and other streams may differ: after
/// the 80 ms that RFC 7845 §4.6 asks for at least, the first 20 ms after a seek were about 20 dB
/// from a decode from the start (libopus's too); after 200 ms about 60 dB; after sixteen 20 ms
/// frames (320 ms), about 90 dB.
#[cfg(feature = "opus-decode")]
const OPUS_PREROLL_FRAMES: usize = 16 * 960;

/// Frames of an MP3 stream decoded before a seek target when neither a lookahead nor a decoded
/// frame has said what the stream is: the most any stream needs. The smallest frames (8 kbit/s at
/// 24 kHz, stereo, with CRC) hold 1 byte of main data, so 255 bytes of reservoir span 255 of them,
/// and two more settle the filter banks.
#[cfg(feature = "mp3-decode")]
const MP3_PREROLL_FRAMES: usize = 257;

/// The MPEG audio frames of a packet (an MP4 or Matroska packet may hold several), decoded by
/// `decode`, the first frame's header, how many frames decoded, and whether a frame after the
/// first failed, which ends the packet (then it decoded only in part).
#[cfg(feature = "mpa-decode")]
#[allow(clippy::type_complexity)]
fn mpa_frames(packet: &[u8], mut decode: impl FnMut(&[u8]) -> mpa::Result<mpa::Frame>) -> Result<(Vec<Vec<f32>>, Option<mpa::Header>, usize, bool)> {
    let mut out: Vec<Vec<f32>> = Vec::new();
    let mut first = None;
    let mut count = 0;
    let mut p = 0;
    while let Some(rest) = packet.get(p..).filter(|r| !r.is_empty()) {
        let f = match decode(rest) {
            Ok(f) => f,
            Err(e) if out.is_empty() => return Err(e.into()),
            Err(_) => return Ok((out, first, count, true)),
        };
        p += f.header.frame_bytes.max(1);
        first.get_or_insert(f.header);
        count += 1;
        append(&mut out, f.channels)?;
    }
    Ok((out, first, count, false))
}

/// The MPEG audio frames a packet holds by their headers, and the samples per channel they
/// decode to: frames are counted while their headers parse, the last one even when the packet
/// ends inside it.
#[cfg(feature = "mpa-decode")]
fn mpa_packet_frames(packet: &[u8]) -> (usize, usize) {
    let (mut frames, mut samples, mut p) = (0, 0, 0);
    while let Some(h) = packet.get(p..).and_then(|rest| mpa::parse_header(rest).ok()) {
        frames += 1;
        samples += h.samples();
        if h.frame_bytes == 0 {
            break;
        }
        p += h.frame_bytes;
    }
    (frames, samples)
}

/// Append `more` to `out` channel by channel. A packet whose frames differ in channel count is
/// malformed: one buffer cannot hold them.
#[cfg(any(feature = "aac-decode", feature = "ac3-decode", feature = "mpa-decode"))]
fn append(out: &mut Vec<Vec<f32>>, more: Vec<Vec<f32>>) -> Result<()> {
    if out.is_empty() {
        *out = more;
    } else if out.len() == more.len() {
        for (o, c) in out.iter_mut().zip(more) {
            o.extend(c);
        }
    } else {
        return Err(AudioError::Malformed("the frames of a packet change the channel count".into()));
    }
    Ok(())
}

/// The most ADTS frames a packet may hold: its audio is decoded and held in memory before any
/// decode limit applies. 1024 frames is the 2^20 frames the demuxers allow a packet.
#[cfg(feature = "aac-decode")]
const MAX_ADTS_FRAMES_PER_PACKET: usize = 1024;

/// The header of the format most of `headers` share, the earliest on a tie, so one damaged header
/// does not decide a stream's format.
#[cfg(feature = "aac-decode")]
pub(crate) fn adts_stream_header(headers: &[aac::AdtsHeader]) -> Option<aac::AdtsHeader> {
    headers.iter().rev().max_by_key(|h| headers.iter().filter(|o| adts_format_of(o) == adts_format_of(h)).count()).copied()
}

/// The frames of a six-block (AC-3 or E-AC-3) syncframe.
#[cfg(feature = "ac3-decode")]
const AC3_FRAME_SAMPLES: usize = 1536;

/// What the AC-3 / E-AC-3 packets read so far say of the track's packets.
#[cfg(feature = "ac3-decode")]
#[derive(Clone, Copy, Debug, Default)]
struct Ac3Packets {
    /// The frames the first packet's primary syncframes hold (0 when unknown).
    first: usize,
    /// Packets have decoded to different lengths: a packet's index does not give its position.
    varies: bool,
    /// A primary syncframe of fewer than six blocks (E-AC-3), whose exponents may come from any
    /// syncframe before it.
    short: bool,
}

#[cfg(feature = "ac3-decode")]
impl Ac3Packets {
    fn of(lookahead: &[&[u8]]) -> Ac3Packets {
        let lengths: Vec<usize> = lookahead.iter().map(|p| ac3_packet_frames(p)).filter(|&n| n > 0).collect();
        let short = lookahead.iter().any(|p| ac3_syncframes(p).any(|h| h.is_primary() && h.samples() < AC3_FRAME_SAMPLES));
        Ac3Packets { first: lookahead.first().map_or(0, |p| ac3_packet_frames(p)), varies: lengths.windows(2).any(|w| w[0] != w[1]), short }
    }
}

/// The headers of the syncframes `packet` holds, up to the first that does not parse.
#[cfg(feature = "ac3-decode")]
fn ac3_syncframes(packet: &[u8]) -> impl Iterator<Item = ac3::Header> + '_ {
    let mut p = 0;
    std::iter::from_fn(move || {
        let h = ac3::parse_header(packet.get(p..)?).ok()?;
        p += h.frame_bytes.max(1);
        Some(h)
    })
}

/// The frames an AC-3 / E-AC-3 packet decodes to: those of every primary syncframe in it (an MP4
/// or Matroska packet may hold several, as E-AC-3 frames of fewer than six blocks are grouped),
/// up to the first that does not parse. 0 when none does.
#[cfg(feature = "ac3-decode")]
fn ac3_packet_frames(packet: &[u8]) -> usize {
    ac3_syncframes(packet).filter(ac3::Header::is_primary).map(|h| h.samples()).sum()
}

/// The ADTS frames `packet` holds, 0 when it is not ADTS-framed.
#[cfg(feature = "decode-native")]
pub(crate) fn adts_frame_count(packet: &[u8]) -> usize {
    adts_frames(packet).map_or(0, |f| f.len())
}

/// The configuration of an AAC stream from its ADTS `header`. Channel configuration 0 leaves
/// the layout to a program config element in the stream, looked for in `first_units`.
#[cfg(feature = "aac-decode")]
fn adts_config(header: &aac::AdtsHeader, first_units: &[&[u8]]) -> Result<Vec<u8>> {
    if header.channel_config != 0 {
        return Ok(header.to_asc().to_bytes()?);
    }
    let mut dec = aac::Decoder::from_adts(header)?;
    for unit in first_units {
        let _ = dec.decode(unit);
        if dec.config().pce.is_some() {
            return Ok(dec.config().to_bytes()?);
        }
    }
    Err(AudioError::Malformed("ADTS stream with channel configuration 0, and no program config element in its first packets".into()))
}

/// The whole frames at the start of an ADTS-framed packet, without a damaged or truncated end, or
/// `None` when the packet does not start with one. A raw access unit never looks like one: its first
/// three bits would be 7, ID_END, leaving nothing to decode.
#[cfg(feature = "aac-decode")]
fn adts_frames(packet: &[u8]) -> Option<Vec<(aac::AdtsHeader, &[u8])>> {
    if packet.len() < 7 || packet[0] != 0xFF || packet[1] & 0xF6 != 0xF0 {
        return None;
    }
    // Past the limit, what matters is only that there are too many: `adts_units` refuses them.
    aac::split_adts_upto(packet, MAX_ADTS_FRAMES_PER_PACKET + 1).ok()
}

/// What an ADTS frame says the stream's format is: profile, sampling frequency index and channel
/// configuration.
#[cfg(feature = "aac-decode")]
pub(crate) type AdtsFormat = (u8, u8, u8);

#[cfg(feature = "aac-decode")]
pub(crate) fn adts_format_of(h: &aac::AdtsHeader) -> AdtsFormat {
    (h.object_type, h.sf_index, h.channel_config)
}

/// The raw access units of an ADTS-framed packet. In a stream whose headers gave its `format`,
/// a frame that changes it would play wrongly, so it is malformed; with extradata, that decides the
/// format and headers are not compared with it. Frames with several raw data blocks are
/// unsupported.
#[cfg(feature = "aac-decode")]
fn adts_units(frames: Vec<(aac::AdtsHeader, &[u8])>, format: Option<AdtsFormat>) -> Result<Vec<&[u8]>> {
    if frames.len() > MAX_ADTS_FRAMES_PER_PACKET {
        return Err(AudioError::Malformed(format!("a packet of more than {MAX_ADTS_FRAMES_PER_PACKET} ADTS frames")));
    }
    if frames.iter().any(|(h, _)| h.raw_data_blocks > 1) {
        return Err(AudioError::Unsupported("ADTS frames with several raw data blocks".into()));
    }
    if format.is_some_and(|f| frames.iter().any(|(h, _)| adts_format_of(h) != f)) {
        return Err(AudioError::Malformed("an ADTS frame changes the stream's format".into()));
    }
    Ok(frames.into_iter().map(|(_, unit)| unit).collect())
}

/// A mapping-family-0 `OpusHead` (RFC 7845 §5.1) for `channels` (1 or 2) and no pre-skip.
#[cfg(feature = "opus-decode")]
fn default_opus_head(channels: u8, input_rate: u32) -> Vec<u8> {
    let mut h = b"OpusHead".to_vec();
    h.extend_from_slice(&[1, channels, 0, 0]);
    h.extend_from_slice(&(if input_rate > 0 { input_rate } else { 48_000 }).to_le_bytes());
    h.extend_from_slice(&[0, 0, 0]);
    h
}

/// The sample layout and stored format of PCM samples, `None` for a depth we do not read.
pub(crate) fn pcm_kind(bits: u16, float: bool, big_endian: bool, unsigned: bool) -> Option<(PcmKind, SampleFormat)> {
    let bytes = usize::from(bits.div_ceil(8));
    match (float, bits) {
        (true, 32) => Some((PcmKind::Float { bytes: 4, big_endian }, SampleFormat::Float32)),
        (true, 64) => Some((PcmKind::Float { bytes: 8, big_endian }, SampleFormat::Float64)),
        (false, 1..=32) => {
            let sf = match bits {
                1..=8 => SampleFormat::Int8,
                9..=16 => SampleFormat::Int16,
                17..=24 => SampleFormat::Int24,
                _ => SampleFormat::Int32,
            };
            Some((PcmKind::Int { bytes, big_endian, unsigned }, sf))
        }
        _ => None,
    }
}

#[cfg(feature = "aac-decode")]
/// The speakers of an AAC channel configuration, in the WAV order [`aac::wav_order`] gives;
/// program-config layouts that are not a configuration keep the decoded order and are unordered.
pub(crate) fn aac_layout(channel_config: u8, channels: usize) -> ChannelLayout {
    match channel_config {
        1 => ChannelLayout::MONO,
        2 => ChannelLayout::STEREO,
        3 => ChannelLayout::SURROUND_3_0,
        4 => ChannelLayout::from_mask(0x107),
        5 => ChannelLayout::from_mask(0x607),
        6 => ChannelLayout::SURROUND_5_1_SIDE,
        // 7.1 wide: C, Lc Rc, L R, Ls Rs, LFE
        7 => ChannelLayout::from_mask(0xFF),
        11 => ChannelLayout::SURROUND_6_1,
        12 => ChannelLayout::SURROUND_7_1,
        _ => ChannelLayout::unordered(crate::layout::count(channels)),
    }
}

#[cfg(feature = "mpa-decode")]
/// MPEG audio: mono, or stereo (also for dual channel and joint stereo).
pub(crate) fn mpa_layout(h: &mpa::Header) -> ChannelLayout {
    if h.channels() == 1 { ChannelLayout::MONO } else { ChannelLayout::STEREO }
}

/// The access units of an AC-3 / E-AC-3 packet: each primary syncframe with the syncframes that
/// follow it before the next primary one. A packet whose first syncframe does not parse is one unit.
#[cfg(feature = "ac3-decode")]
fn eac3_access_units(packet: &[u8]) -> Vec<&[u8]> {
    let mut units = Vec::new();
    let (mut start, mut p) = (0, 0);
    while let Some(h) = packet.get(p..).and_then(|rest| ac3::parse_header(rest).ok()) {
        if h.is_primary() && p > start {
            units.push(&packet[start..p]);
            start = p;
        }
        p += h.frame_bytes.max(1);
    }
    if start < packet.len() {
        units.push(&packet[start..]);
    }
    units
}

/// A decoded programme in `layout` placed in 7.1 WAVE order (L, R, C, LFE, Lrs, Rrs, Ls, Rs):
/// speakers 7.1 lacks are dropped and missing ones are silent. Unassigned two-channel audio goes to
/// the fronts.
#[cfg(feature = "ac3-decode")]
fn into_7_1(channels: Vec<Vec<f32>>, layout: ChannelLayout) -> Vec<Vec<f32>> {
    let target = ChannelLayout::SURROUND_7_1.mask().unwrap_or(0x63F);
    let len = channels.first().map_or(0, Vec::len);
    let mut out = vec![vec![0.0; len]; 8];
    let speakers: Vec<u32> = match layout.mask() {
        Some(mask) => (0..32).map(|bit| 1u32 << bit).filter(|b| mask & b != 0).collect(),
        None => vec![0x1, 0x2],
    };
    for (samples, speaker) in channels.into_iter().zip(speakers) {
        if target & speaker != 0 {
            let slot = (target & (speaker - 1)).count_ones() as usize;
            out[slot] = samples;
        }
    }
    out
}

/// Whether `packet` is one complete E-AC-3 7.1 access unit: independent substream zero carrying
/// 3/2+LFE, followed by the dependent rear pair that [`ac3::ProgrammeDecoder`] assembles.
#[cfg(feature = "ac3-decode")]
fn eac3_programme_7_1(packet: &[u8]) -> bool {
    ac3::ProgrammeDecoder::new(ChannelLayout::SURROUND_7_1).decode(packet).is_ok()
}

#[cfg(feature = "ac3-decode")]
/// The speakers of an AC-3 / E-AC-3 program (A/52 Table 5.8) in the decoder's WAV order: fronts,
/// LFE, surrounds. Dual mono (1+1) has no speaker assignment.
pub(crate) fn ac3_layout(h: &ac3::Header) -> ChannelLayout {
    let fronts = match h.acmod & 7 {
        0 => return ChannelLayout::unordered(crate::layout::count(h.channels())),
        1 => 0x4,
        2 => 0x3,
        3 => 0x7,
        4 => 0x103,
        5 => 0x107,
        6 => 0x603,
        _ => 0x607,
    };
    ChannelLayout::from_mask(fronts | if h.lfeon { 0x8 } else { 0 })
}

#[cfg(feature = "opus-decode")]
/// The speakers of an Opus stream (RFC 7845 §5.1.1): Vorbis order for mapping family 1, reordered
/// to WAV order by [`opus::wav_order`]; other families have no speaker assignment.
pub(crate) fn opus_layout(head: &opus::OpusHead) -> ChannelLayout {
    match (head.mapping_family, head.channels) {
        (0 | 1, 1) => ChannelLayout::MONO,
        (0 | 1, 2) => ChannelLayout::STEREO,
        (1, 3) => ChannelLayout::SURROUND_3_0,
        (1, 4) => ChannelLayout::QUAD,
        (1, 5) => ChannelLayout::SURROUND_5_0,
        (1, 6) => ChannelLayout::SURROUND_5_1,
        (1, 7) => ChannelLayout::SURROUND_6_1,
        (1, 8) => ChannelLayout::SURROUND_7_1,
        (_, n) => ChannelLayout::unordered(crate::layout::count(n)),
    }
}

/// The speakers of a Vorbis stream and the order that puts its channels in WAV order
/// ([`crate::vorbis::layout`] and [`crate::vorbis::wav_order`]).
#[cfg(feature = "vorbis-decode")]
fn vorbis_layout(channels: usize) -> (ChannelLayout, Option<&'static [usize]>) {
    (crate::vorbis::layout(crate::layout::count(channels)), crate::vorbis::wav_order(channels))
}

/// The packets of Xiph lacing (Ogg and Matroska codec headers): a count less one, the sizes of
/// all but the last packet as runs of 255 ended by a smaller byte, then the packets. `None` when
/// the sizes run past the data.
#[cfg(feature = "vorbis-decode")]
fn xiph_unlace(data: &[u8]) -> Option<Vec<&[u8]>> {
    let (&count, mut rest) = data.split_first()?;
    let mut sizes = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let mut size = 0usize;
        loop {
            let (&b, tail) = rest.split_first()?;
            rest = tail;
            size = size.checked_add(usize::from(b))?;
            if b < 255 {
                break;
            }
        }
        sizes.push(size);
    }
    let mut packets = Vec::with_capacity(sizes.len() + 1);
    for size in sizes {
        let (packet, tail) = rest.split_at_checked(size)?;
        packets.push(packet);
        rest = tail;
    }
    packets.push(rest);
    Some(packets)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// An MP3 frame of silence: MPEG-1 Layer III, 128 kbit/s, 44.1 kHz, stereo, 417 bytes.
    #[cfg(feature = "mp3-decode")]
    fn mp3_frame() -> Vec<u8> {
        let mut f = vec![0u8; 417];
        f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        f
    }

    /// An MP2 frame of silence: MPEG-1 Layer II, 192 kbit/s, 48 kHz, stereo, 576 bytes.
    #[cfg(feature = "mpa-decode")]
    fn mp2_frame() -> Vec<u8> {
        let mut f = vec![0u8; 576];
        f[..4].copy_from_slice(&[0xFF, 0xFD, 0xA4, 0x00]);
        f
    }

    /// An MP4 or Matroska packet may hold several MPEG audio frames: then packets are not one
    /// frame long (an MP4 track's length is not capped at a frame per packet), and a lost packet
    /// is as long as the frames it held.
    #[cfg(feature = "mp3-decode")]
    #[test]
    fn mp3_packets_of_several_frames_have_their_length() {
        let one = mp3_frame();
        let two = [one.clone(), one.clone()].concat();
        let params = CodecParams::new(CodecId::Mp3);
        let mut dec = TrackDecoder::new(&params, &[&one]).unwrap();
        assert_eq!(dec.frames_per_packet(), Some(1152));
        assert_eq!(dec.conceal(None).unwrap().frames(), 1152, "a packet lost before any is a frame");
        assert_eq!(dec.decode(&two).unwrap().frames(), 2304);
        assert_eq!(dec.frames_per_packet(), None);
        assert_eq!(dec.conceal(None).unwrap().frames(), 2304, "a packet lost whole is as long as the last");
        assert_eq!(dec.conceal(Some(&[two.clone(), one.clone()].concat())).unwrap().frames(), 3456);
        // several frames in the lookahead say so before anything is decoded
        assert_eq!(TrackDecoder::new(&params, &[&one, &two]).unwrap().frames_per_packet(), None);
        // a packet decoded only in part (its second frame is cut short) keeps the length of the
        // last whole packet for the next lost one
        let cut = [one.clone(), one[..100].to_vec()].concat();
        assert_eq!(dec.decode(&cut).unwrap().frames(), 1152);
        assert_eq!(dec.conceal(None).unwrap().frames(), 2304);
    }

    #[cfg(feature = "mpa-decode")]
    #[test]
    fn mp2_packets_of_several_frames_have_their_length() {
        let one = mp2_frame();
        let two = [one.clone(), one.clone()].concat();
        let params = CodecParams::new(CodecId::Mp2);
        let mut dec = TrackDecoder::new(&params, &[&one]).unwrap();
        assert_eq!(dec.frames_per_packet(), Some(1152));
        assert_eq!(dec.decode(&two).unwrap().frames(), 2304);
        assert_eq!(dec.frames_per_packet(), None);
        assert_eq!(dec.conceal(Some(&two)).unwrap().frames(), 2304);
        assert_eq!(TrackDecoder::new(&params, &[&two]).unwrap().frames_per_packet(), None);
        // a packet lost before any has decoded is a frame: 1152 samples, 384 for Layer I
        let stereo = |codec| CodecParams::new(codec).with_sample_rate(48_000).with_channels(2);
        assert_eq!(TrackDecoder::new(&stereo(CodecId::Mp2), &[]).unwrap().conceal(None).unwrap().frames(), 1152);
        assert_eq!(TrackDecoder::new(&stereo(CodecId::Mp1), &[]).unwrap().conceal(None).unwrap().frames(), 384);
        let mut dec = TrackDecoder::new(&params, &[&one]).unwrap();
        dec.decode(&one).unwrap();
        dec.reset();
        assert_eq!(dec.conceal(None).unwrap().frames(), 1152, "after a seek");
    }

    #[cfg(feature = "opus-decode")]
    #[test]
    fn opus_conceals_a_damaged_packet_at_its_own_length() {
        let params = CodecParams::new(CodecId::Opus).with_sample_rate(48_000).with_channels(2);
        let mut dec = TrackDecoder::new(&params, &[]).unwrap();
        // CELT fullband, 20 ms (config 31); SILK narrowband, 60 ms (config 3); CELT, 10 ms (config 30).
        let celt_20ms = [31 << 3, 0xFF, 0xFE, 0x01];
        let silk_60ms = [3 << 3, 0x12, 0x34];
        let celt_10ms = [30 << 3, 0x12, 0x34];
        assert_eq!(dec.decode(&celt_20ms).unwrap().frames(), 960);
        assert_eq!(dec.conceal(Some(&silk_60ms)).unwrap().frames(), 2880);
        // A packet lost whole is as long as the last one.
        assert_eq!(dec.conceal(None).unwrap().frames(), 2880);
        // The first packet after a reset has no last packet to go by.
        dec.reset();
        assert_eq!(dec.conceal(Some(&celt_10ms)).unwrap().frames(), 480);
        // Bytes whose framing does not parse fall back to the last length.
        assert_eq!(dec.conceal(Some(&[(31 << 3) | 3])).unwrap().frames(), 480);
    }

    /// One ADTS frame (stereo, 48 kHz, or channel configuration 0 with a PCE) of silence.
    #[cfg(feature = "aac-decode")]
    fn adts_frame(channel_config: u8) -> Vec<u8> {
        use craft_media::bitstream::BitWriter;
        let mut bw = BitWriter::new();
        if channel_config == 0 {
            bw.write_bits(5, 3); // ID_PCE
            aac::ProgramConfig { front: vec![(false, 0), (true, 0)], ..Default::default() }.write(&mut bw).unwrap();
            bw.write_bits(0, 3); // ID_SCE
            bw.write_bits(0, 4);
            bw.write_bits(0, 22); // global_gain, ics_info, no pulse, TNS or gain control data
        }
        bw.write_bits(1, 3); // ID_CPE
        bw.write_bits(0, 5); // tag, common_window
        bw.write_bits(0, 44); // two such channel streams
        bw.write_bits(7, 3); // ID_END
        let au = bw.finish();
        [&aac::AdtsHeader::write(2, 3, channel_config, au.len(), 0x7FF).unwrap()[..], &au].concat()
    }

    #[cfg(feature = "aac-decode")]
    fn aac_params() -> CodecParams {
        CodecParams::new(CodecId::Aac)
    }

    #[cfg(feature = "aac-decode")]
    #[test]
    fn adts_packets_conceal_to_the_length_of_all_their_frames() {
        let frame = adts_frame(2);
        let mut dec = TrackDecoder::new(&aac_params(), &[&frame]).unwrap();
        let packet = frame.repeat(3);
        assert_eq!(dec.decode(&packet).unwrap().frames(), 3072);
        // the middle frame's payload is damaged: its element id is ID_CCE, which is unsupported
        let mut damaged = packet.clone();
        damaged[frame.len() + 7] = 0b0100_0000;
        assert!(dec.decode(&damaged).is_err());
        assert_eq!(dec.conceal(Some(&damaged)).unwrap().frames(), 3072);
        assert_eq!(dec.conceal(Some(&frame)).unwrap().frames(), 1024);
        // a packet lost whole lasts as long as the last one decoded: here, three frames
        assert_eq!(dec.conceal(None).unwrap().frames(), 3072);
    }

    /// Implicitly signalled HE-AAC: an AAC-LC configuration at 24 kHz or less, with SBR data in a
    /// fill element.
    #[cfg(feature = "aac-decode")]
    #[test]
    fn he_aac_is_found_in_the_lookahead_and_upsampled() {
        use craft_media::bitstream::BitWriter;
        let unit = |sbr: bool| {
            let mut bw = BitWriter::new();
            bw.write_bits(0, 7); // ID_SCE, tag 0
            bw.write_bits(0, 22); // an empty channel stream
            if sbr {
                bw.write_bits(6, 3); // ID_FIL
                bw.write_bits(1, 4); // count
                bw.write_bits(13, 4); // EXT_SBR_DATA
                bw.write_bits(0, 4);
            }
            bw.write_bits(7, 3); // ID_END
            bw.finish()
        };
        // 22.05 kHz, mono
        let params = aac_params().with_extradata(vec![0x13, 0x88]);
        let (plain, he) = (unit(false), unit(true));
        let dec = TrackDecoder::new(&params, &[&plain]).unwrap();
        assert_eq!((dec.codec(), dec.sample_rate(), dec.frames_per_packet()), (CodecId::Aac, 22_050, Some(1024)));
        let mut dec = TrackDecoder::new(&params, &[&plain, &he]).unwrap();
        assert_eq!((dec.codec(), dec.sample_rate(), dec.frames_per_packet(), dec.preroll()), (CodecId::HeAac, 44_100, Some(2048), 4096));
        assert_eq!(dec.decode(&he).unwrap().frames(), 2048);
        assert_eq!(dec.conceal(None).unwrap().frames(), 2048);
    }

    /// `au` as a stereo ADTS frame at 48 kHz (channel configuration `channel_config`).
    #[cfg(feature = "aac-decode")]
    fn adts_of(au: &[u8], channel_config: u8) -> Vec<u8> {
        [&aac::AdtsHeader::write(2, 3, channel_config, au.len(), 0x7FF).unwrap()[..], au].concat()
    }

    /// An access unit of `pce` and `elements` (element id, tag), all empty, with channel streams of
    /// 22 bits (a CPE's are preceded by its `common_window` bit).
    #[cfg(feature = "aac-decode")]
    fn au_of(pce: Option<&aac::ProgramConfig>, elements: &[(u32, u32)]) -> Vec<u8> {
        use craft_media::bitstream::BitWriter;
        let mut bw = BitWriter::new();
        if let Some(pce) = pce {
            bw.write_bits(5, 3); // ID_PCE
            pce.write(&mut bw).unwrap();
        }
        for &(id, tag) in elements {
            bw.write_bits(id, 3);
            bw.write_bits(tag, 4);
            if id == 1 {
                bw.write_bits(0, 1);
                bw.write_bits(0, 22);
            }
            bw.write_bits(0, 22);
        }
        bw.write_bits(7, 3); // ID_END
        bw.finish()
    }

    #[cfg(feature = "aac-decode")]
    fn stereo_pce() -> aac::ProgramConfig {
        aac::ProgramConfig { front: vec![(true, 0)], ..Default::default() }
    }

    /// A packet whose later frame fails leaves the decoder as a failed single frame does.
    #[cfg(feature = "aac-decode")]
    #[test]
    fn a_failed_frame_undoes_the_earlier_frames_of_its_packet() {
        let first = adts_frame(0);
        let mut dec = TrackDecoder::new(&aac_params(), &[&first]).unwrap();
        assert_eq!(dec.decode(&first).unwrap().channels.len(), 3);
        // A valid frame that changes the layout, then one that fails.
        let change = adts_of(&au_of(Some(&stereo_pce()), &[(1, 0)]), 0);
        let bad = adts_of(&au_of(None, &[(2, 0)]), 0); // ID_CCE, unsupported
        assert!(dec.decode(&[change, bad].concat()).is_err());
        // Still three channels: SCE and CPE with no program config of their own.
        let plain = adts_of(&au_of(None, &[(0, 0), (1, 0)]), 0);
        assert_eq!(dec.decode(&plain).unwrap().channels.len(), 3);
    }

    /// A program config element that reorders the front elements and keeps their number changes the
    /// speakers with them, and one that puts them back restores the layout. A packet that fails
    /// after such a change leaves the layout as it was.
    #[cfg(feature = "aac-decode")]
    #[test]
    fn a_program_config_that_reorders_the_elements_changes_the_layout() {
        let centre_first = aac::ProgramConfig { front: vec![(false, 0), (true, 0)], ..Default::default() };
        let pair_first = aac::ProgramConfig { front: vec![(true, 0), (false, 0)], ..Default::default() };
        let first = adts_of(&au_of(Some(&centre_first), &[(0, 0), (1, 0)]), 0);
        let swapped = adts_of(&au_of(Some(&pair_first), &[(1, 0), (0, 0)]), 0);
        let bad = adts_of(&au_of(None, &[(2, 0)]), 0); // ID_CCE, unsupported
        let mut dec = TrackDecoder::new(&aac_params(), &[&first]).unwrap();
        let ordered = dec.layout();
        assert!(ordered.is_ordered());
        assert!(dec.decode(&[swapped.clone(), bad].concat()).is_err());
        assert_eq!(dec.layout(), ordered, "a failed packet changes nothing");
        assert_eq!(dec.decode(&swapped).unwrap().channels.len(), 3);
        assert!(!dec.layout().is_ordered(), "the pair comes first: no longer the order of configuration 3");
        assert_eq!(dec.decode(&first).unwrap().channels.len(), 3);
        assert_eq!(dec.layout(), ordered);
    }

    /// The frames of a packet share its buffer and layout, so a packet whose frames have the same
    /// number of channels but other speakers is refused; the decoder still follows its frames, and
    /// ends in the layout of the last. Frames that keep the speakers join, also when each one names
    /// its elements anew.
    #[cfg(feature = "aac-decode")]
    #[test]
    fn a_packet_whose_frames_change_the_speakers_is_refused() {
        // both C, L R, Ls Rs: the first in no known order, the second as configuration 5
        let pairs_first = aac::ProgramConfig { front: vec![(true, 0), (true, 1), (false, 0)], ..Default::default() };
        let config_5 = |tag| aac::ProgramConfig { front: vec![(false, tag), (true, 0)], side: vec![(true, 1)], ..Default::default() };
        let unordered = adts_of(&au_of(Some(&pairs_first), &[(1, 0), (1, 1), (0, 0)]), 0);
        let ordered = adts_of(&au_of(Some(&config_5(0)), &[(0, 0), (1, 0), (1, 1)]), 0);
        let retagged = adts_of(&au_of(Some(&config_5(1)), &[(0, 1), (1, 0), (1, 1)]), 0);
        for (first, second) in [(&unordered, &ordered), (&ordered, &unordered)] {
            let mut dec = TrackDecoder::new(&aac_params(), &[first]).unwrap();
            let layout = dec.layout();
            assert_eq!(dec.decode(&first.repeat(2)).unwrap().frames(), 2048);
            for frames in [vec![first.as_slice(), second], vec![first, first, second], vec![first, second, first]] {
                let mixed = frames.concat();
                // each packet starts in the first frame's layout, as the stream would after it
                assert_eq!(dec.decode(first).unwrap().frames(), 1024);
                assert!(matches!(dec.decode(&mixed), Err(AudioError::Malformed(_))));
                assert_eq!(dec.layout() == layout, frames.last() == Some(&first.as_slice()), "the layout of the last frame");
                let silence = dec.conceal(Some(&mixed)).unwrap();
                assert_eq!((silence.channels.len(), silence.frames()), (5, frames.len() * 1024));
            }
            assert_eq!(dec.decode(first).unwrap().frames(), 1024);
            // in a packet of its own, the other layout is followed
            assert_eq!(dec.decode(second).unwrap().frames(), 1024);
            assert_ne!(dec.layout(), layout);
        }
        let mut dec = TrackDecoder::new(&aac_params(), &[&ordered]).unwrap();
        assert_eq!(dec.decode(&[ordered, retagged].concat()).unwrap().frames(), 2048);
        assert!(dec.layout().is_ordered());
    }

    /// A packet refused because its frames change the speakers still leaves the decoder where its
    /// last frame put it: packets after it that keep that frame's element tags, without repeating
    /// its program config, decode. The refused packet's own audio is concealed in its layout.
    #[cfg(feature = "aac-decode")]
    #[test]
    fn a_refused_mixed_packet_keeps_the_program_config_it_ends_with() {
        // A: C, L R, Ls Rs in no known order (centre tag 0); B: the same as configuration 5, its
        // centre now tag 1
        let pairs_first = aac::ProgramConfig { front: vec![(true, 0), (true, 1), (false, 0)], ..Default::default() };
        let config_5 = aac::ProgramConfig { front: vec![(false, 1), (true, 0)], side: vec![(true, 1)], ..Default::default() };
        let a = adts_of(&au_of(Some(&pairs_first), &[(1, 0), (1, 1), (0, 0)]), 0);
        let b = adts_of(&au_of(Some(&config_5), &[(0, 1), (1, 0), (1, 1)]), 0);
        let a_plain = adts_of(&au_of(None, &[(1, 0), (1, 1), (0, 0)]), 0);
        let b_plain = adts_of(&au_of(None, &[(0, 1), (1, 0), (1, 1)]), 0);
        let mut probe = TrackDecoder::new(&aac_params(), &[&a]).unwrap();
        let a_layout = probe.layout();
        probe.decode(&b).unwrap();
        let b_layout = probe.layout();
        assert_ne!(a_layout, b_layout);
        for (frames, ends_with_b) in [(vec![&a, &b], true), (vec![&a, &a, &b], true), (vec![&a, &b, &a], false), (vec![&b, &a], false)] {
            let mut dec = TrackDecoder::new(&aac_params(), &[&a]).unwrap();
            let mixed: Vec<u8> = frames.iter().flat_map(|f| f.iter().copied()).collect();
            assert!(matches!(dec.decode(&mixed), Err(AudioError::Malformed(_))));
            let (layout, plain) = if ends_with_b { (b_layout, &b_plain) } else { (a_layout, &a_plain) };
            assert_eq!(dec.layout(), layout, "the layout of the packet's last frame");
            let silence = dec.conceal(Some(&mixed)).unwrap();
            assert_eq!((silence.channels.len(), silence.frames()), (5, frames.len() * 1024));
            assert_eq!(dec.decode(plain).unwrap().frames(), 1024, "the next packet decodes with that frame's elements");
            assert_eq!(dec.layout(), layout);
        }
    }

    /// Whole frames before a damaged or truncated end of a packet still decode.
    #[cfg(feature = "aac-decode")]
    #[test]
    fn the_whole_frames_before_a_damaged_tail_decode() {
        let frame = adts_frame(2);
        let mut dec = TrackDecoder::new(&aac_params(), &[&frame]).unwrap();
        let cut = [frame.repeat(2), frame[..frame.len() - 3].to_vec()].concat();
        assert_eq!(dec.decode(&cut).unwrap().frames(), 2048);
        let garbage = [frame.repeat(2), vec![0x12; 9]].concat();
        assert_eq!(dec.decode(&garbage).unwrap().frames(), 2048);
    }

    #[cfg(feature = "aac-decode")]
    #[test]
    fn a_packet_of_too_many_adts_frames_is_refused() {
        let frame = adts_frame(2);
        let mut dec = TrackDecoder::new(&aac_params(), &[&frame]).unwrap();
        assert_eq!(dec.decode(&frame.repeat(MAX_ADTS_FRAMES_PER_PACKET)).unwrap().frames(), MAX_ADTS_FRAMES_PER_PACKET * 1024);
        let packet = frame.repeat(MAX_ADTS_FRAMES_PER_PACKET + 1);
        assert!(matches!(dec.decode(&packet), Err(AudioError::Malformed(_))));
        assert_eq!(dec.conceal(Some(&packet)).unwrap().frames(), MAX_ADTS_FRAMES_PER_PACKET * 1024);
    }

    #[cfg(feature = "aac-decode")]
    #[test]
    fn adts_channel_configuration_0_takes_its_layout_from_the_stream() {
        let frame = adts_frame(0);
        let mut dec = TrackDecoder::new(&aac_params(), &[&frame]).unwrap();
        assert_eq!(dec.channels(), 3);
        assert_eq!(dec.decode(&frame).unwrap().channels.len(), 3);
        // its element lists a centre and a front pair, as configuration 3 does: L R C, in WAV order
        assert_eq!(dec.layout(), ChannelLayout::SURROUND_3_0);
        // no program config element where one is needed
        let bare = aac::AdtsHeader::write(2, 3, 0, 1, 0x7FF).unwrap();
        let bare = [&bare[..], &[0xE0]].concat();
        assert!(matches!(TrackDecoder::new(&aac_params(), &[&bare]), Err(AudioError::Malformed(_))));
    }

    #[cfg(feature = "ac3-decode")]
    #[test]
    fn a_packet_decoded_in_part_keeps_the_length_lost_packets_are_concealed_at() {
        use crate::ac3::tests::single_block_eac3;
        let params = CodecParams::new(CodecId::Eac3);
        let one = single_block_eac3(true);
        let six = [one.clone(), (0..5).flat_map(|_| single_block_eac3(false)).collect()].concat();
        let mut dec = TrackDecoder::new(&params, &[&six, &six]).unwrap();
        assert_eq!(dec.decode(&six).unwrap().channels[0].len(), 1536);
        // The second syncframe is damaged: its first one decodes, the rest of the packet is lost.
        let damaged = [one.clone(), vec![0x0B, 0x77, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]].concat();
        assert_eq!(dec.decode(&damaged).unwrap().channels[0].len(), 256);
        assert_eq!(dec.conceal(None).unwrap().channels[0].len(), 1536, "a lost packet is as long as the last whole one");
        assert_eq!(dec.frames_per_packet(), Some(1536), "a damaged packet does not make the packets' lengths differ");
    }

    #[test]
    fn vorbis_needs_its_feature_and_its_header_packets() {
        #[cfg(not(feature = "vorbis-decode"))]
        assert!(matches!(TrackDecoder::new(&CodecParams::new(CodecId::Vorbis), &[]), Err(AudioError::Unsupported(m)) if m.contains("vorbis-decode")));
        #[cfg(feature = "vorbis-decode")]
        assert!(matches!(TrackDecoder::new(&CodecParams::new(CodecId::Vorbis), &[]), Err(AudioError::Malformed(_))));
    }

    /// ALAC 5.1 comes out in WAV order at full scale, and a lost packet is as long as the last.
    #[cfg(all(feature = "alac-decode", feature = "alac-encode"))]
    #[test]
    fn alac_decodes_in_wav_order() {
        // ALAC order C L R Ls Rs LFE: channel i holds the constant i * 1000.
        let input: Vec<Vec<i32>> = (0..6).map(|i| vec![i * 1000; 300]).collect();
        let mut enc = alac::Encoder::new(alac::EncoderConfig::new(48_000, 6, 16).with_frame_length(1024)).unwrap();
        let packet = enc.encode(&input.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let params = CodecParams::new(CodecId::Alac).with_extradata(enc.cookie()).with_sample_rate(44_100);
        let mut dec = TrackDecoder::new(&params, &[]).unwrap();
        // a damaged packet whose header survives is concealed with its own length
        assert_eq!(dec.conceal(Some(&packet[..8])).unwrap().frames(), 300);
        assert_eq!((dec.sample_rate(), dec.layout(), dec.sample_format()), (48_000, ChannelLayout::SURROUND_5_1, SampleFormat::Int16));
        assert_eq!(dec.conceal(None).unwrap().frames(), 1024);
        let out = dec.decode(&packet).unwrap();
        // WAV order L R C LFE Ls Rs
        let firsts: Vec<f32> = out.channels.iter().map(|c| c[0] * 32768.0).collect();
        assert_eq!(firsts, vec![1000.0, 2000.0, 0.0, 5000.0, 3000.0, 4000.0]);
        assert_eq!(dec.conceal(None).unwrap().frames(), 300);
        assert_eq!((dec.frames_per_packet(), dec.preroll()), (None, 0));
    }
}
