//! Opt-in evidence for prerecorded caption presence. No decoding or playback.
//!
//! Coverage is limited to finalized MP4/MOV (dedicated tracks and AVC CEA-608 SEI) and
//! Matroska/WebM (dedicated tracks; absence only for supported audio-only inventories).
//! The in-band profile is the ATSC A/53 Part 4 data registered in H.264 Annex D SEI,
//! as described in DASH-IF IOP v3.3, “SCTE-128/CEA-608/708 Closed Captioning.” Presence
//! does not mean a displayable cue.

/// Caption evidence from the supplied embedded media bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    /// Found a supported caption track with samples or valid supported in-band caption data.
    Present,
    /// Completed the supported inventory and any required in-band scan, with no captions found.
    Absent,
    /// Insufficient evidence, including unsupported, malformed, incomplete or over-budget media.
    Unknown,
}

/// Probe an entire, local media file supplied in memory. The caller can lower the 32 MiB
/// input and AVC scan ceiling with `max_bytes`. This probe does not fetch external sources.
pub fn probe(bytes: &[u8], max_bytes: usize) -> Coverage {
    let limit = max_bytes.min(32 * 1024 * 1024);
    if bytes.len() > limit {
        return Coverage::Unknown;
    }
    const EBML_SIGNATURE: &[u8] = &[0x1a, 0x45, 0xdf, 0xa3];
    let evidence = if bytes.starts_with(EBML_SIGNATURE) {
        #[cfg(feature = "matroska")]
        let evidence = mkv::probe(bytes);
        #[cfg(not(feature = "matroska"))]
        let evidence = None;
        evidence
    } else {
        #[cfg(feature = "isobmff")]
        let evidence = mp4::probe(bytes, limit);
        #[cfg(not(feature = "isobmff"))]
        let evidence = None;
        evidence
    };
    match evidence {
        Some(true) => Coverage::Present,
        Some(false) => Coverage::Absent,
        None => Coverage::Unknown,
    }
}

#[cfg(feature = "isobmff")]
mod mp4 {
    use std::ops::Range;

    use crate::bitstream::{length_prefixed_nals, unescape_rbsp};
    use crate::isobmff::boxes::{BoxIter, BoxRef};
    use crate::isobmff::{CodecConfig, Track, TrackKind};

    pub(super) fn probe(bytes: &[u8], mut remaining: usize) -> Option<bool> {
        let movie = box_of(bytes, b"moov")?;
        let media = box_of(bytes, b"mdat")?.payload_range();
        let file = crate::isobmff::open(bytes).ok()?;
        // The progressive inventory is bounded by its exact moov and mdat. Fragmented
        // demux can intentionally omit a cut final fragment, which cannot certify absence.
        if file.fragmented || file.fragment_count != 0 || file.timescale == 0 || file.tracks.len() > 64 {
            return None;
        }
        let mut tracks = file.tracks.iter();
        let mut complete = true;
        let mut av = false;
        for entry in BoxIter::new(movie.payload) {
            let entry = entry.ok()?;
            if entry.kind != *b"trak" {
                continue;
            }
            let track = tracks.next()?;
            if track.id == 0 || file.tracks.iter().filter(|t| t.id == track.id).count() != 1 {
                return None;
            }
            av |= matches!(track.kind, TrackKind::Video | TrackKind::Audio);
            let chapter = file.tracks.iter().any(|t| t.references.iter().any(|(kind, ids)| *kind == *b"chap" && ids.contains(&track.id)));
            match inspect_track(bytes, entry.payload, track, &media, chapter, &mut remaining) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => complete = false,
            }
        }
        (complete && av && tracks.next().is_none()).then_some(false)
    }

    fn box_of<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<BoxRef<'a>> {
        let mut found = None;
        for entry in BoxIter::new(bytes) {
            let entry = entry.ok()?;
            if entry.kind == *name && found.replace(entry).is_some() {
                return None;
            }
        }
        found
    }

    fn inspect_track(
        bytes: &[u8],
        trak: &[u8],
        track: &Track,
        media: &Range<usize>,
        chapter: bool,
        remaining: &mut usize,
    ) -> Option<bool> {
        let mdia = box_of(trak, b"mdia")?.payload;
        let minf = box_of(mdia, b"minf")?.payload;
        let stbl = box_of(minf, b"stbl")?.payload;
        let sample_sizes = box_of(stbl, b"stsz")?.payload;
        let declared = u32::from_be_bytes(sample_sizes.get(8..12)?.try_into().ok()?) as usize;
        // The reader can legitimately return only the prefix mapped by stsc, or split
        // QuickTime PCM chunks. Require exact, nonempty coverage for this probe.
        if declared == 0 || declared != track.samples.len() || declared > 131_072 || track.timescale == 0 {
            return None;
        }
        let dinf = box_of(minf, b"dinf")?.payload;
        let dref = box_of(dinf, b"dref")?.payload;
        // Support the ordinary single, self-contained URL entry. No external media.
        if dref.get(..8)? != [0, 0, 0, 0, 0, 0, 0, 1] {
            return None;
        }
        let local = box_of(dref.get(8..)?, b"url ")?;
        if local.payload != [0, 0, 0, 1] || local.range() != (0..dref.len() - 8) {
            return None;
        }
        let mut found = false;
        let mut video_complete = true;
        let mut role = None;
        for atom in BoxIter::new(trak) {
            let atom = atom.ok()?;
            if atom.kind == *b"kind" {
                let kind = track_role(atom.payload)?;
                if role.replace(kind).is_some_and(|old| old != kind) {
                    return None;
                }
            }
        }
        for sample in &track.samples {
            let entry = track.entries.get((sample.description_index as usize).checked_sub(1)?)?;
            let start = usize::try_from(sample.offset).ok()?;
            let end = start.checked_add(sample.size as usize)?;
            if entry.data_reference_index != 1 || start < media.start || end > media.end || end == start {
                return None;
            }
            match track.kind {
                TrackKind::Video => {
                    let CodecConfig::Avc(config) = &entry.codec else { return None };
                    if !matches!(&entry.format.0, b"avc1" | b"avc3") {
                        return None;
                    }
                    if sample.size > 1024 * 1024 {
                        return None;
                    }
                    *remaining = remaining.checked_sub(sample.size as usize)?;
                    match avc_sample(bytes.get(start..end)?, config.length_size) {
                        Some(true) => found = true,
                        Some(false) => {}
                        None => video_complete = false,
                    }
                }
                TrackKind::Audio if matches!(entry.codec, CodecConfig::Aac(_)) => {}
                TrackKind::Timecode if entry.format == *b"tmcd" => {}
                TrackKind::Other if track.handler == *b"meta" && matches!(&entry.format.0, b"mett" | b"metx" | b"urim" | b"rtmd") => {}
                TrackKind::Subtitle if chapter || role == Some(false) => {}
                TrackKind::Subtitle => {
                    // Generic QuickTime text can be chapters or annotations. Require an
                    // explicit role, or the conventional matching handler/entry pair.
                    found |= match (&track.handler.0, &entry.format.0, role) {
                        (b"clcp", b"c608" | b"c708", _) | (b"sbtl" | b"subt", b"tx3g", _) => true,
                        (b"text" | b"sbtl" | b"subt", b"text" | b"tx3g" | b"wvtt" | b"stpp", Some(true)) => true,
                        _ => return None,
                    };
                }
                _ => return None,
            }
        }
        if found { Some(true) } else { video_complete.then_some(false) }
    }

    fn track_role(kind: &[u8]) -> Option<bool> {
        let kind = kind.strip_prefix(&[0; 4])?.strip_suffix(&[0])?;
        let mut parts = kind.splitn(2, |&b| b == 0);
        let scheme = parts.next()?;
        let role = parts.next()?;
        if scheme != b"urn:mpeg:dash:role:2011" && scheme != b"urn:w3c:html5:kind" {
            return None;
        }
        match role {
            b"caption" | b"captions" | b"subtitle" | b"subtitles" => Some(true),
            b"description" | b"descriptions" | b"metadata" => Some(false),
            _ => None,
        }
    }

    fn avc_sample(sample: &[u8], length_size: u8) -> Option<bool> {
        if !matches!(length_size, 1 | 2 | 4) {
            return None;
        }
        let units = length_prefixed_nals(sample, usize::from(length_size)).ok()?;
        if units.is_empty() {
            return None;
        }
        let mut found = false;
        let mut complete = true;
        for unit in units {
            let (&header, rest) = unit.split_first()?;
            if header & 0x80 != 0 {
                return None;
            }
            match header & 0x1f {
                6 => match sei(rest) {
                    Some(has_cc) => found |= has_cc,
                    None => complete = false,
                },
                1..=5 | 7..=12 => {}
                _ => complete = false,
            }
        }
        if found { Some(true) } else { complete.then_some(false) }
    }

    fn sei(ebsp: &[u8]) -> Option<bool> {
        // Forbidden byte sequences and invalid prevention bytes can otherwise be
        // normalized away by the general-purpose RBSP unescaper.
        for (i, pair) in ebsp.windows(3).enumerate() {
            if pair.starts_with(&[0, 0]) && (pair[2] < 3 || pair[2] == 3 && *ebsp.get(i + 3)? > 3) {
                return None;
            }
        }
        let rbsp = unescape_rbsp(ebsp);
        let mut rest = rbsp.strip_suffix(&[0x80])?;
        let mut found = false;
        let mut complete = true;
        while !rest.is_empty() {
            let kind = sei_value(&mut rest)?;
            let size = sei_value(&mut rest)?;
            let (payload, next) = rest.split_at_checked(size)?;
            rest = next;
            if kind == 4 {
                match registered(payload) {
                    Some(has_cc) => found |= has_cc,
                    None => complete = false,
                }
            }
        }
        if found { Some(true) } else { complete.then_some(false) }
    }

    fn sei_value(rest: &mut &[u8]) -> Option<usize> {
        let mut value = 0usize;
        loop {
            let (&byte, next) = rest.split_first()?;
            *rest = next;
            value = value.checked_add(usize::from(byte))?;
            if byte != 0xff {
                return Some(value);
            }
        }
    }

    fn registered(payload: &[u8]) -> Option<bool> {
        let user_data = payload.strip_prefix(b"\xb5\x00\x31GA94")?;
        let (&kind, rest) = user_data.split_first()?;
        if kind != 3 {
            // ATSC bar data carries no captions.
            return (kind == 4).then_some(false);
        }
        let (&flags, rest) = rest.split_first()?;
        let (_, rest) = rest.split_first()?; // reserved
        let count = usize::from(flags & 0x1f);
        let data = rest.get(..count * 3)?;
        if flags & 0xa0 != 0 || rest.strip_suffix(&[0xff])?.len() != count * 3 {
            return None;
        }
        if flags & 0x40 == 0 {
            return Some(false);
        }
        let mut found = false;
        let mut complete = true;
        for group in data.chunks_exact(3) {
            let [marker, a, b] = <[u8; 3]>::try_from(group).ok()?;
            if marker & 0xf8 != 0xf8 {
                return None;
            }
            if marker & 4 == 0 {
                continue;
            }
            if marker & 2 != 0 {
                complete = false; // DTVCC is outside the supported in-band profile.
                continue;
            }
            if a.count_ones() % 2 != 1 || b.count_ones() % 2 != 1 {
                return None;
            }
            found |= a & 0x7f != 0 || b & 0x7f != 0;
        }
        if found { Some(true) } else { complete.then_some(false) }
    }
}

#[cfg(feature = "matroska")]
mod mkv {
    use crate::matroska::ebml::Children;
    use crate::matroska::element_ids::{CODEC_ID, SEGMENT, TRACK_ENTRY, TRACK_NUMBER, TRACK_TYPE, TRACKS};
    use crate::matroska::{OpenOptions, TrackKind};

    pub(super) fn probe(bytes: &[u8]) -> Option<bool> {
        let segment = element(bytes, SEGMENT)?;
        let table = element(segment, TRACKS)?;
        let file = crate::matroska::open_with(bytes, &OpenOptions { verify_crc: true, ..OpenOptions::default() }).ok()?;
        if file.live || !file.indexed || !file.warnings.is_empty() || !file.crc_errors.is_empty() || file.tracks.len() > 64 {
            return None;
        }
        let mut tracks = file.tracks.iter();
        let mut complete = true;
        let mut audio = false;
        for entry in Children::new(table).filter(|e| e.id == TRACK_ENTRY) {
            let track = tracks.next()?;
            let number = element(entry.data, TRACK_NUMBER)?;
            let kind = element(entry.data, TRACK_TYPE)?;
            let codec = element(entry.data, CODEC_ID)?;
            if number.is_empty()
                || number.len() > 8
                || crate::matroska::ebml::uint(number) != track.number
                || track.number == 0
                || kind.len() != 1
                || codec != track.codec_id.as_bytes()
                || file.tracks.iter().filter(|t| t.number == track.number).count() != 1
            {
                return None;
            }
            let samples = !track.samples.is_empty()
                && track.frames_readable()
                && track.samples.iter().all(|sample| {
                    sample.size != 0 && sample.offset.checked_add(u64::from(sample.size)).is_some_and(|end| end <= bytes.len() as u64)
                });
            match (track.kind, track.codec_id.as_str()) {
                (TrackKind::Subtitle, "D_WEBVTT/CAPTIONS" | "D_WEBVTT/SUBTITLES" | "S_TEXT/UTF8" | "S_TEXT/WEBVTT" | "S_TEXT/ASS" | "S_TEXT/SSA")
                    if samples =>
                {
                    return Some(true);
                }
                (TrackKind::Subtitle, "D_WEBVTT/DESCRIPTIONS" | "D_WEBVTT/METADATA") | (TrackKind::Metadata, _) => {}
                (TrackKind::Audio, "A_AAC" | "A_OPUS" | "A_VORBIS" | "A_FLAC" | "A_PCM/INT/LIT" | "A_PCM/INT/BIG" | "A_PCM/FLOAT/IEEE")
                    if samples =>
                {
                    audio = true;
                }
                _ => complete = false,
            }
        }
        (complete && audio && tracks.next().is_none()).then_some(false)
    }

    fn element(bytes: &[u8], id: u32) -> Option<&[u8]> {
        let mut children = Children::new(bytes);
        let mut found = None;
        for child in children.by_ref() {
            if child.unknown_size || child.truncated || child.id == id && found.replace(child.data).is_some() {
                return None;
            }
        }
        if children.damaged() { None } else { found }
    }
}
