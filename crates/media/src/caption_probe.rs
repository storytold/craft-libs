//! Opt-in evidence for prerecorded caption presence. No decoding or playback.
//!
//! Coverage is limited to finalized MP4/MOV (dedicated tracks and AVC CEA-608 SEI) and
//! Matroska/WebM (dedicated tracks; absence only for supported audio-only inventories).
//! The in-band profile covers CEA-608 field 1 in ATSC A/53 Part 4 data registered in H.264 Annex D SEI,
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

const MAX_TRACKS: usize = 64;
const MAX_SAMPLES: usize = 131_072;

/// Probe an entire, local media file supplied in memory. The caller can lower the 32 MiB
/// input and AVC scan ceiling with `max_bytes`. Inventory limits are 64 tracks and
/// 131,072 samples across tracks, with a 4 MiB MP4 movie-header limit and a
/// separate Matroska limit of 32,768 Clusters.
/// This probe does not fetch external sources.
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

    use super::{MAX_SAMPLES, MAX_TRACKS};
    use crate::bitstream::{length_prefixed_nals, unescape_rbsp};
    use crate::isobmff::boxes::{BoxIter, BoxRef};
    use crate::isobmff::{CodecConfig, Track, TrackKind};

    pub(super) fn probe(bytes: &[u8], mut remaining: usize) -> Option<bool> {
        let movie = box_of(bytes, b"moov")?;
        let media = box_of(bytes, b"mdat")?.payload_range();
        if movie.payload.len() > 4 * 1024 * 1024 {
            return None;
        }
        if BoxIter::new(bytes).any(|entry| entry.is_ok_and(|entry| entry.kind == *b"moof")) {
            return None;
        }
        let inventory = inventory(movie.payload, MAX_TRACKS, MAX_SAMPLES)?;
        let file = crate::isobmff::open(bytes).ok()?;
        if file.fragmented || file.fragment_count != 0 || file.timescale == 0 || inventory.len() != file.tracks.len() {
            return None;
        }
        let mut ids = std::collections::HashSet::with_capacity(file.tracks.len());
        if !file.tracks.iter().all(|track| track.id != 0 && ids.insert(track.id)) {
            return None;
        }
        if file
            .tracks
            .iter()
            .any(|t| t.references.iter().any(|(kind, targets)| *kind == *b"chap" && targets.iter().any(|id| !ids.contains(id) || *id == t.id)))
        {
            return None;
        }
        let mut complete = true;
        let mut av = false;
        for ((trak, declared), track) in inventory.into_iter().zip(&file.tracks) {
            av |= matches!(track.kind, TrackKind::Video | TrackKind::Audio);
            let chapter = file.tracks.iter().any(|t| t.references.iter().any(|(kind, ids)| *kind == *b"chap" && ids.contains(&track.id)));
            match inspect_track(bytes, trak, declared, track, &media, chapter, &mut remaining) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => complete = false,
            }
        }
        (complete && av).then_some(false)
    }

    fn unique_box<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<Option<BoxRef<'a>>> {
        let mut found = None;
        for entry in BoxIter::new(bytes) {
            let entry = entry.ok()?;
            if entry.kind == *name && found.replace(entry).is_some() {
                return None;
            }
        }
        Some(found)
    }

    fn box_of<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<BoxRef<'a>> {
        unique_box(bytes, name)?
    }

    fn word(bytes: &[u8], offset: usize) -> Option<usize> {
        Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?) as usize)
    }

    fn inventory(movie: &[u8], max_tracks: usize, mut samples_left: usize) -> Option<Vec<(&[u8], usize)>> {
        // Bound the tables before the tolerant demuxer allocates or expands their samples.
        // Fragmented and compact-size variants are outside this probe's coverage.
        let mut tracks = Vec::new();
        for entry in BoxIter::new(movie) {
            let entry = entry.ok()?;
            match &entry.kind.0 {
                b"mvex" => return None,
                b"trak" if tracks.len() < max_tracks => {}
                b"trak" => return None,
                _ => continue,
            }
            box_of(entry.payload, b"tkhd")?;
            if let Some(tref) = unique_box(entry.payload, b"tref")?
                && let Some(chap) = unique_box(tref.payload, b"chap")?
                && (chap.payload.is_empty() || !chap.payload.len().is_multiple_of(4))
            {
                return None;
            }
            let mdia = box_of(entry.payload, b"mdia")?.payload;
            box_of(mdia, b"mdhd")?;
            box_of(mdia, b"hdlr")?;
            let minf = box_of(mdia, b"minf")?.payload;
            let stbl = box_of(minf, b"stbl")?.payload;
            if unique_box(stbl, b"stz2")?.is_some() {
                return None;
            }
            let sizes = box_of(stbl, b"stsz")?.payload;
            let samples = word(sizes, 8)?;
            samples_left = samples_left.checked_sub(samples)?;
            let size_bytes = if word(sizes, 4)? == 0 { samples.checked_mul(4)? } else { 0 };
            if samples == 0 || sizes.len() != 12 + size_bytes {
                return None;
            }
            let (offsets, width) = match (unique_box(stbl, b"stco")?, unique_box(stbl, b"co64")?) {
                (Some(box_), None) => (box_.payload, 4),
                (None, Some(box_)) => (box_.payload, 8),
                _ => return None,
            };
            let chunk_count = table_rows(offsets, width, samples)?;
            let mapping = box_of(stbl, b"stsc")?.payload;
            table_rows(mapping, 12, chunk_count)?;
            if mapped_samples(mapping.get(8..)?, chunk_count)? != samples {
                return None;
            }
            timing_rows(box_of(stbl, b"stts")?.payload, samples)?;
            let descriptions = box_of(stbl, b"stsd")?.payload;
            let declared_descriptions = word(descriptions, 4)?;
            if declared_descriptions == 0 || declared_descriptions > super::MAX_TRACKS {
                return None;
            }
            let actual_descriptions = BoxIter::new(descriptions.get(8..)?).try_fold(0usize, |n, entry| entry.ok().map(|_| n + 1))?;
            if actual_descriptions != declared_descriptions {
                return None;
            }
            if let Some(table) = unique_box(stbl, b"ctts")? {
                timing_rows(table.payload, samples)?;
            }
            if let Some(table) = unique_box(stbl, b"stss")? {
                // A present, empty stss is valid and identifies no sync samples.
                counted_rows(table.payload, 4, samples)?;
            }
            tracks.push((entry.payload, samples));
        }
        (!tracks.is_empty()).then_some(tracks)
    }

    fn table_rows(bytes: &[u8], width: usize, limit: usize) -> Option<usize> {
        let count = counted_rows(bytes, width, limit)?;
        (count != 0).then_some(count)
    }

    fn counted_rows(bytes: &[u8], width: usize, limit: usize) -> Option<usize> {
        let count = word(bytes, 4)?;
        (count <= limit && bytes.len() == 8 + count.checked_mul(width)?).then_some(count)
    }

    fn timing_rows(bytes: &[u8], samples: usize) -> Option<()> {
        table_rows(bytes, 8, samples)?;
        let timed = bytes.get(8..)?.as_chunks::<8>().0.iter().try_fold(0usize, |n, row| n.checked_add(word(row, 0)?))?;
        (timed == samples).then_some(())
    }

    fn mapped_samples(rows: &[u8], chunks: usize) -> Option<usize> {
        let (rows, tail) = rows.as_chunks::<12>();
        if !tail.is_empty() || word(rows.first()?, 0)? != 1 {
            return None;
        }
        let mut mapped = 0usize;
        for (i, row) in rows.iter().enumerate() {
            let start = word(row, 0)?;
            let end = match rows.get(i + 1) {
                Some(next) => word(next, 0)?,
                None => chunks + 1,
            };
            let per_chunk = word(row, 4)?;
            if start >= end || end > chunks + 1 || per_chunk == 0 || word(row, 8)? == 0 {
                return None;
            }
            mapped = mapped.checked_add((end - start).checked_mul(per_chunk)?)?;
        }
        Some(mapped)
    }

    fn inspect_track(
        bytes: &[u8],
        trak: &[u8],
        declared: usize,
        track: &Track,
        media: &Range<usize>,
        chapter: bool,
        remaining: &mut usize,
    ) -> Option<bool> {
        // The reader also supports QuickTime PCM indexing as chunks. It cannot
        // certify this probe's exact sample coverage.
        if declared != track.samples.len() || track.timescale == 0 {
            return None;
        }
        let mdia = box_of(trak, b"mdia")?.payload;
        let minf = box_of(mdia, b"minf")?.payload;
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
        let role = if track.kind == TrackKind::Subtitle { subtitle_role(trak)? } else { None };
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
                TrackKind::Subtitle => found |= subtitle_evidence(&track.handler.0, &entry.format.0, role, chapter)?,
                _ => return None,
            }
        }
        if found { Some(true) } else { video_complete.then_some(false) }
    }

    fn subtitle_role(trak: &[u8]) -> Option<Option<bool>> {
        // DASH-IF Ingest, sections 6.3 and 6.5, signals roles in trak/udta/kind.
        // A direct kind box is outside this profile.
        if unique_box(trak, b"kind")?.is_some() {
            return None;
        }
        let mut role = None;
        if let Some(udta) = unique_box(trak, b"udta")? {
            for atom in BoxIter::new(udta.payload) {
                let atom = atom.ok()?;
                if atom.kind == *b"kind" {
                    let kind = track_role(atom.payload)?;
                    if role.replace(kind).is_some_and(|old| old != kind) {
                        return None;
                    }
                }
            }
        }
        Some(role)
    }

    fn subtitle_evidence(handler: &[u8; 4], format: &[u8; 4], role: Option<bool>, chapter: bool) -> Option<bool> {
        let dedicated = matches!((handler, format), (b"clcp", b"c608" | b"c708"));
        let conventional = matches!((handler, format), (b"sbtl" | b"subt", b"tx3g"));
        let explicit_format = matches!((handler, format), (b"text" | b"sbtl" | b"subt", b"text" | b"tx3g" | b"wvtt" | b"stpp"));
        match role {
            Some(false) => (!dedicated).then_some(false),
            Some(true) => (!chapter && (dedicated || explicit_format)).then_some(true),
            None if chapter => (!dedicated && !conventional).then_some(false),
            None => (dedicated || conventional).then_some(true),
        }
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
        if rest.is_empty() {
            return None;
        }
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
            return None;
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
        for &[marker, a, b] in data.as_chunks::<3>().0 {
            if marker & 0xf8 != 0xf8 {
                return None;
            }
            if marker & 4 == 0 {
                continue;
            }
            if marker & 3 != 0 {
                // Field 2 can carry XDS metadata. Field 2 and DTVCC need more context
                // than this probe reads, so neither may establish presence or absence.
                complete = false;
                continue;
            }
            if a.count_ones() % 2 != 1 || b.count_ones() % 2 != 1 {
                return None;
            }
            found |= a & 0x7f != 0 || b & 0x7f != 0;
        }
        if found { Some(true) } else { complete.then_some(false) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn mp4_inventory_budget_is_checked_before_open() {
            let bytes = include_bytes!("../tests/fixtures/caption-probe/clip-h264.mp4");
            let movie = box_of(bytes, b"moov").unwrap().payload;
            assert_eq!(inventory(movie, 2, 28).unwrap().len(), 2);
            assert!(inventory(movie, 1, 28).is_none());
            assert!(inventory(movie, 2, 27).is_none());
        }

        #[test]
        fn optional_timing_tables_distinguish_missing_runs_and_no_sync_samples() {
            let timing = [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3];
            assert_eq!(timing_rows(&timing, 2), Some(()));
            assert_eq!(timing_rows(&timing, 3), None);
            assert_eq!(timing_rows(&timing, 1), None);
            assert_eq!(counted_rows(&[0; 8], 4, 2), Some(0));
            assert_eq!(counted_rows(&[0; 9], 4, 2), None);
        }

        #[test]
        fn contradictory_chapter_and_caption_roles_are_unknown() {
            assert_eq!(subtitle_evidence(b"text", b"wvtt", Some(true), false), Some(true));
            assert_eq!(subtitle_evidence(b"text", b"wvtt", Some(true), true), None);
            assert_eq!(subtitle_evidence(b"text", b"text", None, true), Some(false));
            assert_eq!(subtitle_evidence(b"clcp", b"c608", Some(false), false), None);
        }

        #[test]
        fn sei_requires_a_message_and_field_two_alone_is_unknown() {
            assert_eq!(sei(&[0x80]), None);
            assert_eq!(sei(&[5, 1, 0xaf, 0x80]), Some(false));
            assert_eq!(registered(b"\xb5\x00\x31\x47\x41\x39\x34\x04"), None);
            assert_eq!(registered(b"\xb5\x00\x31\x47\x41\x39\x34\x06"), None);
            assert_eq!(registered(b"\xb5\x00\x31\x47\x41\x39\x34\x03\x41\xff\xfd\xc8\x49\xff"), None);
            assert_eq!(registered(b"\xb5\x00\x31\x47\x41\x39\x34\x03\x42\xff\xfd\xc8\x49\xfc\xc8\x49\xff"), Some(true));
        }
    }
}

#[cfg(feature = "matroska")]
mod mkv {
    use std::collections::BTreeMap;

    use super::{MAX_SAMPLES, MAX_TRACKS};
    use crate::matroska::ebml::{self, Children, Elem, Lacing};
    use crate::matroska::element_ids::{
        BLOCK, BLOCK_GROUP, CHAPTER_ATOM, CHAPTERS, CLUSTER, CODEC_ID, CRC32, DOC_TYPE, EBML, EDITION_ENTRY, ENCRYPTED_BLOCK, SEEK, SEEK_HEAD,
        SEEK_ID, SEEK_POSITION, SEGMENT, SIMPLE_BLOCK, TRACK_ENTRY, TRACK_NUMBER, TRACK_TYPE, TRACKS,
    };
    use crate::matroska::{OpenOptions, TrackKind};

    const MAX_CLUSTERS: usize = 32_768;
    // Match the shared reader's supported nesting for local chapters.
    const MAX_CHAPTER_DEPTH: usize = 64;
    const CHAPTER_SEGMENT_UUID: u32 = 0x6E67;
    const CHAPTER_SEGMENT_EDITION_UID: u32 = 0x6EBC;

    pub(super) fn probe(bytes: &[u8]) -> Option<bool> {
        check_doc_type(bytes)?;
        let segment = element(bytes, SEGMENT)?;
        let table = segment_tracks(segment)?;
        let mut counts = BTreeMap::new();
        visit(table, |entry| {
            if entry.id == TRACK_ENTRY {
                let number = track_number(entry.data)?;
                if counts.len() >= MAX_TRACKS || counts.insert(number, 0).is_some() {
                    return None;
                }
            }
            Some(())
        })?;
        count_samples(segment, &mut counts, MAX_SAMPLES, MAX_CLUSTERS)?;
        let file = crate::matroska::open_with(bytes, &OpenOptions { verify_crc: true, ..OpenOptions::default() }).ok()?;
        if file.live || !file.indexed || !file.warnings.is_empty() || !file.crc_errors.is_empty() || file.tracks.len() != counts.len() {
            return None;
        }
        // An indexed file can still have dropped malformed or unknown-track blocks.
        // Require each parsed track to account for the independently counted frames.
        for track in &file.tracks {
            if counts.remove(&track.number)? != track.samples.len() {
                return None;
            }
        }
        let mut tracks = file.tracks.iter();
        let mut complete = true;
        let mut audio = false;
        let mut present = false;
        for entry in Children::new(table).filter(|e| e.id == TRACK_ENTRY) {
            let track = tracks.next()?;
            let kind = element(entry.data, TRACK_TYPE)?;
            let codec = element(entry.data, CODEC_ID)?;
            if track_number(entry.data)? != track.number
                || kind.len() != 1
                || TrackKind::from_type(ebml::uint(kind)) != track.kind
                || codec != track.codec_id.as_bytes()
            {
                return None;
            }
            let samples = !track.samples.is_empty()
                && track.frames_readable()
                && track
                    .samples
                    .iter()
                    .all(|sample| sample.size != 0 && sample.offset.checked_add(u64::from(sample.size)).is_some_and(|end| end <= bytes.len() as u64));
            match (track.kind, track.codec_id.as_str()) {
                (TrackKind::Subtitle, "D_WEBVTT/CAPTIONS" | "D_WEBVTT/SUBTITLES" | "S_TEXT/UTF8" | "S_TEXT/WEBVTT" | "S_TEXT/ASS" | "S_TEXT/SSA")
                    if samples =>
                {
                    present = true;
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
        if tracks.next().is_some() {
            return None;
        }
        if present { Some(true) } else { (complete && audio).then_some(false) }
    }

    fn check_doc_type(bytes: &[u8]) -> Option<()> {
        let header = element(bytes, EBML)?;
        let doc_type = element(header, DOC_TYPE)?.split(|&b| b == 0).next()?;
        matches!(doc_type, b"matroska" | b"webm").then_some(())
    }

    fn segment_tracks(segment: &[u8]) -> Option<&[u8]> {
        let mut tracks = None;
        let mut chapters = None;
        let mut seek_heads = Vec::new();
        visit(segment, |child| {
            match child.id {
                TRACKS => {
                    if tracks.replace(child).is_some() {
                        return None;
                    }
                }
                CHAPTERS => {
                    if chapters.replace(child).is_some() {
                        return None;
                    }
                }
                SEEK_HEAD if seek_heads.len() < 2 => seek_heads.push(child),
                EBML | SEGMENT | SEEK_HEAD => return None,
                CRC32 if child.offset != 0 || ebml::verify_crc(segment) != Some(true) => return None,
                _ => {}
            }
            Some(())
        })?;
        let tracks = tracks?;
        // The shared reader can follow an indirect SeekHead. Check both physical
        // SeekHeads before indexing, with Tracks and Chapters bound to this Segment.
        for seek_head in &seek_heads {
            validate_seek_head(*seek_head, tracks.offset, chapters.map(|c| c.offset), &seek_heads)?;
        }
        if let Some(chapters) = chapters {
            visit(chapters.data, |edition| {
                if edition.id != EDITION_ENTRY {
                    return Some(());
                }
                visit(edition.data, |chapter| if chapter.id == CHAPTER_ATOM { local_chapter(chapter.data, 0) } else { Some(()) })
            })?;
        }
        Some(tracks.data)
    }

    fn validate_seek_head(seek_head: Elem<'_>, tracks: usize, chapters: Option<usize>, seek_heads: &[Elem<'_>]) -> Option<()> {
        visit(seek_head.data, |child| {
            if child.id != SEEK {
                return Some(());
            }
            let raw_id = element(child.data, SEEK_ID)?;
            let (id, len) = ebml::read_id(raw_id)?;
            let raw_position = element(child.data, SEEK_POSITION)?;
            if len != raw_id.len() || !(1..=8).contains(&raw_position.len()) {
                return None;
            }
            let position = usize::try_from(ebml::uint(raw_position)).ok()?;
            match id {
                TRACKS => (position == tracks).then_some(()),
                CHAPTERS => (Some(position) == chapters).then_some(()),
                SEEK_HEAD => (position != seek_head.offset && seek_heads.iter().any(|head| head.offset == position)).then_some(()),
                _ => Some(()),
            }
        })
    }

    fn local_chapter(chapter: &[u8], depth: usize) -> Option<()> {
        if depth > MAX_CHAPTER_DEPTH {
            return None;
        }
        visit(chapter, |child| match child.id {
            CHAPTER_SEGMENT_UUID | CHAPTER_SEGMENT_EDITION_UID => None,
            CHAPTER_ATOM => local_chapter(child.data, depth + 1),
            _ => Some(()),
        })
    }

    fn count_samples(segment: &[u8], counts: &mut BTreeMap<u64, usize>, mut samples_left: usize, mut clusters_left: usize) -> Option<()> {
        visit(segment, |child| {
            if child.id != CLUSTER {
                return Some(());
            }
            // The index retains a record even when this Cluster contains no frames.
            clusters_left = clusters_left.checked_sub(1)?;
            visit(child.data, |item| {
                let block = match item.id {
                    SIMPLE_BLOCK => item.data,
                    BLOCK_GROUP => element(item.data, BLOCK)?,
                    ENCRYPTED_BLOCK | BLOCK => return None,
                    _ => return Some(()),
                };
                let (number, frames) = block_frames(block)?;
                samples_left = samples_left.checked_sub(frames)?;
                *counts.get_mut(&number)? += frames;
                Some(())
            })
        })
    }

    fn block_frames(block: &[u8]) -> Option<(u64, usize)> {
        // Count frames from the header before indexing. The shared demuxer
        // validates the lace itself and its resulting sample counts must match.
        let (number, len, _) = ebml::read_vint(block)?;
        // All-ones VINT data is reserved for element sizes, not block track numbers.
        if number == 0 {
            return None;
        }
        let (&flags, body) = block.get(len + 2..)?.split_first()?;
        if body.is_empty() {
            return None;
        }
        let count = if Lacing::from_flags(flags) == Lacing::None { 1 } else { usize::from(body[0]) + 1 };
        Some((number, count))
    }

    fn track_number(bytes: &[u8]) -> Option<u64> {
        let number = element(bytes, TRACK_NUMBER)?;
        if number.is_empty() || number.len() > 8 {
            return None;
        }
        let number = ebml::uint(number);
        (number != 0).then_some(number)
    }

    fn visit<'a>(bytes: &'a [u8], mut f: impl FnMut(Elem<'a>) -> Option<()>) -> Option<()> {
        let mut children = Children::new(bytes);
        for child in children.by_ref() {
            if child.unknown_size || child.truncated {
                return None;
            }
            f(child)?;
        }
        (!children.damaged()).then_some(())
    }

    fn element(bytes: &[u8], id: u32) -> Option<&[u8]> {
        let mut found = None;
        visit(bytes, |child| {
            if child.id == id && found.replace(child.data).is_some() {
                return None;
            }
            Some(())
        })?;
        found
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn el(id: u32, data: &[u8]) -> Vec<u8> {
            let mut bytes = Vec::new();
            ebml::write_id(&mut bytes, id);
            ebml::write_size(&mut bytes, data.len() as u64, 1);
            bytes.extend_from_slice(data);
            bytes
        }

        fn seek(id: u32, offset: u8) -> Vec<u8> {
            let mut target = Vec::new();
            ebml::write_id(&mut target, id);
            el(SEEK, &[el(SEEK_ID, &target), el(SEEK_POSITION, &[offset])].concat())
        }

        #[test]
        fn ebml_header_requires_one_supported_doc_type() {
            assert_eq!(check_doc_type(&el(EBML, &el(DOC_TYPE, b"matroska"))), Some(()));
            assert_eq!(check_doc_type(&el(EBML, &el(DOC_TYPE, b"webm\0"))), Some(()));
            assert_eq!(check_doc_type(&el(EBML, &[])), None);
            assert_eq!(check_doc_type(&el(EBML, &el(DOC_TYPE, b"unknown"))), None);
            let duplicate = [el(DOC_TYPE, b"matroska"), el(DOC_TYPE, b"webm")].concat();
            assert_eq!(check_doc_type(&el(EBML, &duplicate)), None);
        }

        #[test]
        fn segment_crc_and_local_chapter_scope_are_checked() {
            use crate::matroska::element_ids::{CHAPTER_TIME_START, CHAPTER_UID, EDITION_FLAG_ORDERED};

            let track_table = el(TRACKS, &el(TRACK_ENTRY, &el(TRACK_NUMBER, &[1])));
            let chapter = [el(CHAPTER_UID, &[1]), el(CHAPTER_TIME_START, &[0])].concat();
            let local = el(CHAPTERS, &el(EDITION_ENTRY, &el(CHAPTER_ATOM, &chapter)));
            let body = [track_table.clone(), local].concat();
            let crc = el(CRC32, &ebml::crc32(&body).to_le_bytes());
            assert!(segment_tracks(&body).is_some());
            assert!(segment_tracks(&[crc.clone(), body.clone()].concat()).is_some());
            let mut bad_crc = crc.clone();
            *bad_crc.last_mut().unwrap() ^= 1;
            assert!(segment_tracks(&[bad_crc, body.clone()].concat()).is_none());
            assert!(segment_tracks(&[body.clone(), crc.clone()].concat()).is_none());
            assert!(segment_tracks(&[crc.clone(), crc, body].concat()).is_none());

            let reference = el(CHAPTER_SEGMENT_UUID, &[1; 16]);
            let nested = el(CHAPTER_ATOM, &[chapter.clone(), reference].concat());
            let outer = el(CHAPTER_ATOM, &[chapter, nested].concat());
            let linked = el(CHAPTERS, &el(EDITION_ENTRY, &[el(EDITION_FLAG_ORDERED, &[1]), outer].concat()));
            assert!(segment_tracks(&[track_table, linked].concat()).is_none());
        }

        #[test]
        fn seek_targets_match_validated_top_level_offsets() {
            let first = el(SEEK_HEAD, &[seek(TRACKS, 60), seek(CHAPTERS, 75), seek(SEEK_HEAD, 90)].concat());
            let second = el(SEEK_HEAD, &seek(CLUSTER, 100));
            let first = Children::new(&first).next().unwrap();
            let mut second = Children::new(&second).next().unwrap();
            second.offset = 90;
            assert_eq!(validate_seek_head(first, 60, Some(75), &[first, second]), Some(()));
            assert_eq!(validate_seek_head(first, 61, Some(75), &[first, second]), None);
            assert_eq!(validate_seek_head(first, 60, None, &[first, second]), None);
            assert_eq!(validate_seek_head(first, 60, Some(75), &[first]), None);
        }

        #[test]
        fn cluster_budget_counts_clusters_without_blocks() {
            use crate::matroska::element_ids::TIMESTAMP;
            let first = el(CLUSTER, &el(TIMESTAMP, &[0]));
            let second = el(CLUSTER, &el(TIMESTAMP, &[1]));
            let segment = [first, second].concat();
            let mut counts = BTreeMap::new();
            assert_eq!(count_samples(&segment, &mut counts, 0, 2), Some(()));
            assert_eq!(count_samples(&segment, &mut counts, 0, 1), None);
        }

        #[test]
        fn block_inventory_reads_complete_headers_and_lace_counts() {
            assert_eq!(block_frames(&[0x81, 0, 0, 0, 0x10]), Some((1, 1)));
            assert_eq!(block_frames(&[0x81, 0, 0, 4, 1, 0x10, 0x20]), Some((1, 2)));
            assert_eq!(block_frames(&[0xff, 0, 0, 0, 0x10]), Some((127, 1)));
            assert_eq!(block_frames(&[0x80, 0, 0, 0, 0x10]), None);
            assert_eq!(block_frames(&[0x81, 0]), None);

            let block = el(SIMPLE_BLOCK, &[0xff, 0, 0, 0x80, 0x10]);
            let cluster = el(CLUSTER, &block);
            let mut declared = BTreeMap::from([(127, 0)]);
            assert_eq!(count_samples(&cluster, &mut declared, 1, 1), Some(()));
            assert_eq!(declared.get(&127), Some(&1));
            let mut undeclared = BTreeMap::from([(1, 0)]);
            assert_eq!(count_samples(&cluster, &mut undeclared, 1, 1), None);
        }
    }
}
