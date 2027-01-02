//! How AC-3 and E-AC-3 tracks open when their first packets are damaged or cannot be read.
#![allow(clippy::unwrap_used)]
use super::*;
use crate::ac3::encoder::{Codec, CodingMode, Config, Encoder};
use crate::track::LOOKAHEAD_PACKETS;
use crate::{DecodeOptions, Decoder};
use craft_media::ByteSource;

const CODECS: [Codec; 2] = [Codec::Ac3, Codec::Eac3];
/// The channels the containers declare, which the stereo packets correct.
const DECLARED_CHANNELS: u8 = 1;
const CONTAINERS: [Container; 3] = [Container::Ac3, Container::Mp4, Container::Matroska];

/// Twelve packets of a stereo tone at 48 kHz, and their `dac3` / `dec3` configuration.
fn packets(codec: Codec) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut enc = Encoder::new(Config { codec, sample_rate: 48_000, bitrate_kbps: 192, mode: CodingMode::Stereo, lfe: false }).unwrap();
    let signal: Vec<f32> = (0..1536 * 12).map(|i| 0.2 * (i as f32 * 0.071).sin()).collect();
    let data = enc.push(&[&signal, &signal]).unwrap().into_iter().map(|p| p.data).collect();
    (data, enc.codec_configuration())
}

fn file(codec: Codec, container: Container, packets: &[Vec<u8>], config: Vec<u8>) -> Vec<u8> {
    let sink = std::io::Cursor::new(Vec::new());
    match container {
        Container::Mp4 => {
            use isobmff::{Brand, CodecConfig, FourCc, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
            let (tag, config) = match codec {
                Codec::Ac3 => (*b"ac-3", CodecConfig::Ac3 { dac3: config }),
                Codec::Eac3 => (*b"ec-3", CodecConfig::Eac3 { dec3: config }),
            };
            let mut w = Mp4Writer::new(sink, WriterOptions::new(Brand::Mp4)).unwrap();
            let track =
                w.add_track(TrackConfig::new(SampleEntry::audio(FourCc(tag), config, DECLARED_CHANNELS.into(), 48_000.0, 16), 48_000)).unwrap();
            for data in packets {
                w.write_sample(track, WriteSample { data, duration: 1536, composition_offset: 0, is_sync: true }).unwrap();
            }
            w.finish().unwrap().into_inner()
        }
        Container::Matroska => {
            use matroska::{MkvWriter, MuxOptions, TrackKind, TrackSpec};
            let mut track = TrackSpec::new(TrackKind::Audio, if codec == Codec::Ac3 { "A_AC3" } else { "A_EAC3" });
            track.audio = Some((48_000.0, DECLARED_CHANNELS.into(), None));
            let mut w = MkvWriter::new(sink, vec![track], MuxOptions::default()).unwrap();
            for (i, data) in packets.iter().enumerate() {
                w.write_frame(0, i as i64 * 32_000_000, true, data, Some(32_000_000)).unwrap();
            }
            w.finish().unwrap().into_inner()
        }
        _ => packets.concat(),
    }
}

/// A source that fails to read a packet of `packet` bytes at the offsets in `unread`; its other
/// reads work, so the container opens.
struct Failing {
    bytes: Vec<u8>,
    unread: Vec<u64>,
    packet: usize,
}

impl ByteSource for Failing {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        if buf.len() == self.packet && self.unread.contains(&offset) {
            return Err(std::io::Error::other("the source failed"));
        }
        self.bytes.as_slice().read_at(offset, buf)
    }
}

/// The file of `packets`, whose packets in `unread` cannot be read.
fn failing(codec: Codec, container: Container, packets: &[Vec<u8>], config: Vec<u8>, unread: std::ops::Range<usize>) -> Failing {
    let bytes = file(codec, container, packets, config);
    let at = |p: &Vec<u8>| bytes.windows(p.len()).position(|w| w == p.as_slice()).unwrap() as u64;
    let unread = packets[unread].iter().map(at).collect();
    Failing { unread, packet: packets[0].len(), bytes }
}

fn open(source: impl crate::SharedSource, container: Container) -> Result<Decoder<'static>> {
    let ext = if container == Container::Ac3 { "ac3" } else { "mp4" };
    Decoder::open(source, Some(ext), &DecodeOptions::default())
}

fn damage(packets: &mut [Vec<u8>]) {
    for p in packets {
        *p.last_mut().unwrap() ^= 1;
    }
}

/// Every packet read ahead fails: the source's error, not a damaged or unsupported file.
#[test]
fn a_track_whose_first_packets_cannot_be_read_reports_the_source() {
    for codec in CODECS {
        for container in CONTAINERS {
            let (packets, config) = packets(codec);
            let opened = open(failing(codec, container, &packets, config, 0..LOOKAHEAD_PACKETS), container);
            assert!(matches!(&opened, Err(AudioError::Io(e)) if e.to_string() == "the source failed"), "{codec:?} {container:?}: {opened:?}");
        }
    }
}

/// The packet that could not be read may be the intact one, so its error is the reason.
#[test]
fn a_failed_read_among_damaged_packets_reports_the_source() {
    for codec in CODECS {
        for container in CONTAINERS {
            let (mut packets, config) = packets(codec);
            damage(&mut packets[..LOOKAHEAD_PACKETS]);
            let opened = open(failing(codec, container, &packets, config, 1..2), container);
            assert!(matches!(opened, Err(AudioError::Io(_))), "{codec:?} {container:?}: {opened:?}");
        }
    }
}

/// Damage that reads fine is not a source error. A raw stream then has no format to open with; a
/// container takes the one its packets share, so its later packets still play.
#[test]
fn readable_packets_that_are_all_damaged_are_not_a_source_error() {
    for codec in CODECS {
        let (mut packets, config) = packets(codec);
        damage(&mut packets[..LOOKAHEAD_PACKETS]);
        let raw = crate::decode(&packets.concat(), Some("ac3"));
        assert!(matches!(raw, Err(AudioError::Malformed(_))), "{codec:?}: {:?}", raw.err());
        for container in [Container::Mp4, Container::Matroska] {
            let (info, all) = crate::decode(&file(codec, container, &packets, config.clone()), None).unwrap();
            assert_eq!((info.damaged, info.sample_rate, info.channels), (LOOKAHEAD_PACKETS as u64, 48_000, 2), "{codec:?} {container:?}");
            assert_eq!(all.frames(), packets.len() * 1536);
            assert!(all.channels[0].last().is_some_and(|&s| s != 0.0), "{codec:?} {container:?}");
        }
    }
}

#[test]
fn a_later_packet_opens_a_container_whose_first_cannot_be_read() {
    for codec in CODECS {
        for container in [Container::Mp4, Container::Matroska] {
            let (packets, config) = packets(codec);
            let dec = open(failing(codec, container, &packets, config, 0..1), container).unwrap();
            assert_eq!((dec.info().sample_rate, dec.info().layout), (48_000, crate::ChannelLayout::STEREO), "{codec:?} {container:?}");
        }
    }
}

/// A flipped bit in the first header names 32 kHz: the intact packets keep the format, and the
/// damaged one is silence of its length, so a seek still lands where a whole decode has the audio.
#[test]
fn a_damaged_first_packet_does_not_name_the_format() {
    for codec in CODECS {
        for container in CONTAINERS {
            let (mut packets, config) = packets(codec);
            // The sample rate code. AC-3's frame length depends on it, so there only the LFE bit.
            let (at, bit) = if codec == Codec::Eac3 { (4, 0x80) } else { (6, 0x04) };
            packets[0][at] ^= bit;
            let bytes = file(codec, container, &packets, config);
            let (info, all) = crate::decode(&bytes, Some("ac3")).unwrap();
            assert_eq!((info.sample_rate, info.channels, info.damaged), (48_000, 2, 1), "{codec:?} {container:?}");
            assert_eq!(all.frames(), packets.len() * 1536, "{codec:?} {container:?}");
            assert!(all.channels[0][..1536].iter().all(|&s| s == 0.0));
            let mut dec = open(bytes, container).unwrap();
            assert_eq!(dec.seek(7000).unwrap(), 7000);
            let block = dec.next_block().unwrap().unwrap();
            assert_eq!(block.channels[0], all.channels[0][7000..7000 + block.frames()], "{codec:?} {container:?}");
        }
    }
}
