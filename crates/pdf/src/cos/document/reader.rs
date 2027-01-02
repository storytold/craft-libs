use super::state::ObjectNotes;
#[cfg(test)]
use super::state::SECTION_READS;
use super::xref::{Revision, XrefEntry, XrefIndex, XrefRange, XrefRevisionSection, XrefSection, XrefSectionData};
use super::{Arc, BTreeMap, CosError, Dict, Document, HashMap, HashSet, Lexer, ObjRef, Object, is_whitespace, parse_indirect, parse_indirect_shared};
use crate::cos::writer::collect_refs;

impl Document {
    #[allow(clippy::type_complexity)]
    pub(super) fn read_xref_chain(&self, log: &mut Vec<String>) -> Result<(XrefIndex, Dict, Vec<Revision>, Vec<(u64, u32)>), CosError> {
        let mut compact_log = Vec::new();
        if let Ok(Some((index, trailer, revisions))) = self.read_compact_xref_chain(&mut compact_log) {
            let size = trailer.int(b"Size").unwrap_or(0).max(0);
            if size > 0 && size <= i64::from(u32::MAX) && u64::from(index.max_num()) < size as u64 {
                log.extend(compact_log);
                // The compact reader declines any section with set-aside entries, so there are none here.
                return Ok((index, trailer, revisions, Vec::new()));
            }
        }
        let (entries, trailer, revisions, oddities, generation_repairs) = self.read_xref_chain_materialized(log)?;
        Ok((XrefIndex::Materialized(Arc::new(entries), Arc::new(generation_repairs)), trailer, revisions, oddities))
    }

    fn read_compact_xref_chain(&self, log: &mut Vec<String>) -> Result<Option<(XrefIndex, Dict, Vec<Revision>)>, CosError> {
        let data = &self.data;
        let tail_start = data.len().saturating_sub(4096);
        let sx = rfind(data, b"startxref", tail_start).ok_or(CosError::Syntax { offset: data.len(), detail: "no startxref".into() })?;
        let mut lx = Lexer::new(data, sx + 9);
        let first = match lx.object() {
            Ok(Object::Int(n)) if n >= 0 => n as u64,
            _ => return Err(CosError::Syntax { offset: sx, detail: "bad startxref value".into() }),
        };
        let mut sections = Vec::new();
        let mut retained_rows = 0usize;
        let mut retained_bytes = 0usize;
        let mut trailer: Option<Dict> = None;
        let mut revisions = Vec::new();
        let mut visited = HashSet::new();
        let mut next = Some(first);
        while let Some(off) = next.take() {
            if !self.reads_section(off, &mut visited, log)? {
                break;
            }
            let ((primary, sect_trailer, is_stream), header_relative) = match self.read_compact_section(off as usize) {
                Ok(Some(v)) => (v, false),
                Ok(None) => return Ok(None),
                Err(e) if self.header_offset > 0 => {
                    log.push(format!("xref at {off} unreadable ({e}); retrying relative to the header"));
                    match self.read_compact_section(off as usize + self.header_offset)? {
                        Some(v) => (v, true),
                        None => return Ok(None),
                    }
                }
                // An unreadable older section loses every object only it locates: the
                // materialized reader logs it and the file is rebuilt from object headers (#1656).
                Err(e) => return Err(e),
            };
            revisions.push(Revision { xref_offset: off, is_stream, header_relative });
            if primary.renumbered {
                log.push(format!("xref subsection at {off} is numbered from 1 but begins with object 0's entry; read from 0"));
            }
            let Some(rows) = retained_rows.checked_add(primary.row_count).filter(|rows| *rows <= self.limits.compact_rows()) else { return Ok(None) };
            let Some(bytes) = retained_bytes.checked_add(primary.retained_bytes()).filter(|bytes| *bytes <= self.limits.compact_bytes()) else {
                return Ok(None);
            };
            retained_rows = rows;
            retained_bytes = bytes;
            let hybrid = if let Some(x) = sect_trailer.int(b"XRefStm").filter(|x| *x >= 0) {
                match self.read_compact_section(x as usize) {
                    Ok(Some((section, _, _))) => {
                        let Some(rows) = retained_rows.checked_add(section.row_count).filter(|rows| *rows <= self.limits.compact_rows()) else {
                            return Ok(None);
                        };
                        let Some(bytes) = retained_bytes.checked_add(section.retained_bytes()).filter(|bytes| *bytes <= self.limits.compact_bytes())
                        else {
                            return Ok(None);
                        };
                        retained_rows = rows;
                        retained_bytes = bytes;
                        Some(section)
                    }
                    Ok(None) | Err(_) => return Ok(None),
                }
            } else {
                None
            };
            if let Some(hybrid) = &hybrid {
                // A hybrid entry that disagrees with the table is set aside by the materialized reader.
                let mut numbers = Vec::new();
                hybrid.extend_numbers(&mut numbers);
                for num in numbers {
                    let Some(entry) = hybrid.lookup(num, &self.data) else { continue };
                    if primary.lookup(num, &self.data).is_some_and(|old| !matches!(old, XrefEntry::Free { .. }) && old != entry) {
                        return Ok(None);
                    }
                }
            }
            sections.push(XrefRevisionSection { primary, hybrid });
            next = prev_offset(data, &sect_trailer, off, |num| sections.iter().find_map(|s| s.lookup(num, data)), log);
            if trailer.is_none() {
                trailer = Some(sect_trailer);
            }
        }
        revisions.reverse();
        let mut trailer = trailer.ok_or(CosError::Syntax { offset: 0, detail: "no trailer".into() })?;
        for k in [&b"Prev"[..], b"XRefStm", b"Type", b"W", b"Index", b"Filter", b"DecodeParms", b"Length"] {
            trailer.remove(k);
        }
        let mut max_num = 0;
        let mut has_entries = false;
        for revision in &sections {
            max_num = max_num.max(revision.primary.max_num);
            has_entries |= revision.primary.has_entries;
            if let Some(hybrid) = &revision.hybrid {
                max_num = max_num.max(hybrid.max_num);
                has_entries |= hybrid.has_entries;
            }
        }
        Ok(Some((XrefIndex::Compact { revisions: sections, max_num, has_entries }, trailer, revisions)))
    }

    fn read_compact_section(&self, off: usize) -> Result<Option<(XrefSection, Dict, bool)>, CosError> {
        let data = &self.data;
        let mut lx = Lexer::new(data, off);
        if lx.eat_keyword(b"xref") {
            let mut ranges = Vec::new();
            let mut layout_ok = true;
            let mut max_num = 0;
            let mut has_entries = false;
            let mut previous_end = None;
            let mut row_count = 0usize;
            let mut renumbered = false;
            loop {
                lx.skip_ws();
                if lx.eat_keyword(b"trailer") {
                    let t = lx.object()?;
                    let d = t.as_dict().cloned().ok_or(CosError::Syntax { offset: lx.pos, detail: "trailer is not a dictionary".into() })?;
                    if !layout_ok {
                        return Ok(None);
                    }
                    return Ok(Some((XrefSection { data: XrefSectionData::Table, ranges, row_count, max_num, has_entries, renumbered }, d, false)));
                }
                let (Ok(Object::Int(start)), Ok(Object::Int(count))) = (lx.object(), lx.object()) else {
                    return Err(CosError::Syntax { offset: lx.pos, detail: "bad xref subsection header".into() });
                };
                if !valid_xref_range(start, count) || usize::try_from(count).is_ok_and(|rows| rows > self.limits.subsection_rows()) {
                    return Err(CosError::Syntax { offset: lx.pos, detail: "invalid xref object range".into() });
                }
                let shifted = subsection_start(data, self.header_offset, lx.pos, start, count);
                renumbered |= shifted != start;
                let start = shifted;
                let Some(next_rows) = usize::try_from(count).ok().and_then(|count| row_count.checked_add(count)) else { return Ok(None) };
                if next_rows > self.limits.compact_rows() {
                    return Ok(None);
                }
                row_count = next_rows;
                let mut range_offset = None;
                let mut stride = None;
                let mut previous_record = None;
                for i in 0..count {
                    lx.skip_ws();
                    let record = lx.pos;
                    if range_offset.is_none() {
                        range_offset = Some(record);
                    }
                    if let Some(previous) = previous_record {
                        let Some(delta) = record.checked_sub(previous) else {
                            layout_ok = false;
                            continue;
                        };
                        if stride.is_some_and(|known| known != delta) {
                            layout_ok = false;
                        }
                        stride.get_or_insert(delta);
                    }
                    previous_record = Some(record);
                    let o = lx.token();
                    lx.skip_ws();
                    let _generation = lx.token();
                    lx.skip_ws();
                    let kind = lx.token();
                    let num = (start + i) as u32;
                    let offset = std::str::from_utf8(o).ok().and_then(|s| s.parse::<u64>().ok());
                    match (kind, offset) {
                        (b"n", Some(offset)) if offset != 0 => {
                            has_entries = true;
                            max_num = max_num.max(num);
                        }
                        (b"n", Some(_)) => {
                            // Set aside by the materialized reader, which records it.
                            if num != 0 {
                                return Ok(None);
                            }
                        }
                        (b"f", _) => {
                            has_entries = true;
                            max_num = max_num.max(num);
                        }
                        _ => return Err(CosError::Syntax { offset: lx.pos, detail: "bad xref entry".into() }),
                    }
                }
                if count > 0 {
                    let range_start = start as u32;
                    let range_count = count as u32;
                    let end = u64::from(range_start) + u64::from(range_count);
                    if previous_end.is_some_and(|previous| u64::from(range_start) < previous) {
                        layout_ok = false;
                    }
                    previous_end = Some(end);
                    ranges.push(XrefRange {
                        start: range_start,
                        count: range_count,
                        offset: range_offset.unwrap_or(lx.pos),
                        stride: stride.unwrap_or(1),
                    });
                }
            }
        }
        let (_, obj) = parse_indirect(data, off, &|_| None)?;
        let Object::Stream(stream) = obj else { return Err(CosError::Syntax { offset: off, detail: "expected xref table or stream".into() }) };
        if stream.dict.name(b"Type") != Some(b"XRef") {
            return Err(CosError::Syntax { offset: off, detail: "stream at startxref is not /Type /XRef".into() });
        }
        let w: Vec<usize> = stream
            .dict
            .get(b"W")
            .and_then(Object::as_array)
            .map(|a| a.iter().map(|x| x.as_int().unwrap_or(0).clamp(0, 8) as usize).collect())
            .unwrap_or_default();
        if w.len() < 3 {
            return Err(CosError::Syntax { offset: off, detail: "xref stream /W invalid".into() });
        }
        let widths = [w[0], w[1], w[2]];
        let row = widths.iter().sum::<usize>();
        if row == 0 {
            return Err(CosError::Syntax { offset: off, detail: "xref stream row width 0".into() });
        }
        let size = stream.dict.int(b"Size").unwrap_or(0).max(0);
        let index: Vec<i64> = match stream.dict.get(b"Index").and_then(Object::as_array) {
            Some(a) => a.iter().filter_map(Object::as_int).collect(),
            None => vec![0, size],
        };
        let mut requested_rows = 0usize;
        let mut previous_end = None;
        for pair in index.chunks(2) {
            let [start, count] = pair else { break };
            if !valid_xref_range(*start, *count) {
                return Err(CosError::Syntax { offset: off, detail: "invalid xref object range".into() });
            }
            let Ok(count) = usize::try_from(*count) else { return Ok(None) };
            let Some(next) = requested_rows.checked_add(count).filter(|rows| *rows <= self.limits.compact_rows()) else { return Ok(None) };
            if count > 0 {
                let end = (*start as u64).saturating_add(count as u64);
                if previous_end.is_some_and(|previous| (*start as u64) < previous) {
                    return Ok(None);
                }
                previous_end = Some(end);
            }
            requested_rows = next;
        }
        if requested_rows.checked_mul(row).is_none_or(|bytes| bytes > self.limits.compact_bytes()) {
            return Ok(None);
        }
        let raw = stream.decoded_within(self.limits.xref_stream_bytes(row, &stream).min(self.limits.compact_bytes()))?;
        if raw.capacity() > self.limits.compact_bytes() {
            return Ok(None);
        }
        let mut ranges = Vec::new();
        let mut row_start = 0usize;
        let available_rows = raw.len() / row;
        for pair in index.chunks(2) {
            let [start, count] = pair else { break };
            let range_start = *start as u32;
            let Ok(requested) = usize::try_from(*count) else { return Ok(None) };
            let range_count = requested.min(available_rows.saturating_sub(row_start));
            if range_count > 0 {
                let Ok(range_count_u32) = u32::try_from(range_count) else { return Ok(None) };
                let Some(byte_offset) = row_start.checked_mul(row) else { return Ok(None) };
                ranges.push(XrefRange { start: range_start, count: range_count_u32, offset: byte_offset, stride: row });
            }
            let Some(next) = row_start.checked_add(range_count) else { return Ok(None) };
            row_start = next;
        }
        // Rows the materialized reader sets aside (reserved types, offset 0) are left to it.
        for range in &ranges {
            for i in 0..range.count as usize {
                let at = range.offset + i * row;
                let Some(r) = raw.get(at..at + row) else { break };
                let field = |from: usize, width: usize, default: u64| -> u64 {
                    if width == 0 {
                        return default;
                    }
                    r[from..from + width].iter().fold(0u64, |acc, byte| acc << 8 | u64::from(*byte))
                };
                let kind = field(0, widths[0], 1);
                let offset = field(widths[0], widths[1], 0);
                if kind > 2 || (kind == 1 && offset == 0 && range.start + i as u32 != 0) {
                    return Ok(None);
                }
            }
        }
        let max_num = ranges.iter().filter_map(|range| range.start.checked_add(range.count.saturating_sub(1))).max().unwrap_or(0);
        let row_count = row_start;
        let section = XrefSection {
            data: XrefSectionData::Stream { bytes: Arc::new(raw), widths },
            ranges,
            row_count,
            max_num,
            has_entries: false,
            renumbered: false,
        };
        let has_entries = section.has_any_entry();
        let section = XrefSection { has_entries, ..section };
        Ok(Some((section, stream.dict.clone(), true)))
    }

    /// Read the cross-reference chain from `startxref` into one map of entries, newer sections
    /// winning, with the trailer, the revisions oldest first and the set-aside entries. A chain
    /// that lists more than [`OpenLimits::xref_rows`](super::OpenLimits::xref_rows) rows in all is refused with
    /// [`CosError::Syntax`], and the caller rebuilds the file from object headers (#5082).
    #[allow(clippy::type_complexity)]
    pub(super) fn read_xref_chain_materialized(
        &self,
        log: &mut Vec<String>,
    ) -> Result<(BTreeMap<u32, XrefEntry>, Dict, Vec<Revision>, Vec<(u64, u32)>, Vec<String>), CosError> {
        self.read_xref_chain_materialized_with_limit(log, self.limits.xref_rows)
    }

    /// Whether the chain's section at `off` is to be read: one read before ends the chain, and the
    /// log says so. One past the limit is an error, and the caller rebuilds the file from object
    /// headers: without its older sections, the objects only they locate would read as null.
    fn reads_section(&self, off: u64, visited: &mut HashSet<u64>, log: &mut Vec<String>) -> Result<bool, CosError> {
        if visited.contains(&off) {
            log.push(format!("cross-reference chain loops at offset {off}; stopped"));
            return Ok(false);
        }
        if visited.len() >= self.limits.xref_sections {
            return Err(CosError::Syntax {
                offset: usize::try_from(off).unwrap_or(usize::MAX),
                detail: format!("{SECTIONS_PAST_LIMIT} {} sections", self.limits.xref_sections),
            });
        }
        Ok(visited.insert(off))
    }

    /// [`Self::read_xref_chain_materialized`] refusing a chain past `row_limit` rows in all
    /// instead of [`OpenLimits::xref_rows`](super::OpenLimits::xref_rows), so tests can reach the
    /// limit with a few rows.
    #[allow(clippy::type_complexity)]
    pub(super) fn read_xref_chain_materialized_with_limit(
        &self,
        log: &mut Vec<String>,
        row_limit: usize,
    ) -> Result<(BTreeMap<u32, XrefEntry>, Dict, Vec<Revision>, Vec<(u64, u32)>, Vec<String>), CosError> {
        let data = &self.data;
        let tail_start = data.len().saturating_sub(4096);
        let sx = rfind(data, b"startxref", tail_start).ok_or(CosError::Syntax { offset: data.len(), detail: "no startxref".into() })?;
        let mut lx = Lexer::new(data, sx + 9);
        let first = match lx.object() {
            Ok(Object::Int(n)) if n >= 0 => n as u64,
            _ => return Err(CosError::Syntax { offset: sx, detail: "bad startxref value".into() }),
        };
        let mut entries = BTreeMap::new();
        let mut trailer: Option<Dict> = None;
        let mut revisions = Vec::new();
        let mut oddities = Vec::new();
        let mut visited = HashSet::new();
        // Hybrid streams already read, by offset: their entries, or `None` when unreadable. A newer
        // section has merged every entry of one into `entries`, so an older section that names it
        // again only has its own table compared with them, without decoding the stream again.
        // At most `row_limit` entries are kept in all; a stream past that is read again.
        let mut hybrids: HashMap<i64, Option<BTreeMap<u32, XrefEntry>>> = HashMap::new();
        let (mut hybrid_rows, mut noted) = (0usize, HashSet::new());
        let mut generation_repairs = Vec::new();
        let mut recorded = HashSet::new();
        let mut diagnose = true;
        // Every row the sections (and their hybrid streams) list, counted by `read_section` as it
        // reads them, before any are merged or deduplicated.
        let mut merged_rows = 0usize;
        let mut next = Some(first);
        while let Some(off) = next.take() {
            if !self.reads_section(off, &mut visited, log)? {
                break;
            }
            // This section's own entries; older sections only fill what newer ones left out.
            let mut sect = BTreeMap::new();
            // Object numbers whose entry in this section was set aside ([`Self::xref_oddities`]).
            let mut odd = Vec::new();
            let rows_before = merged_rows;
            let ((sect_trailer, is_stream), header_relative) =
                match self.read_section(off as usize, &mut sect, &mut odd, &mut merged_rows, row_limit, log) {
                    Ok(v) => (v, false),
                    Err(e) if self.header_offset > 0 && merged_rows <= row_limit => {
                        log.push(format!("xref at {off} unreadable ({e}); retrying relative to the header"));
                        sect.clear();
                        odd.clear();
                        merged_rows = rows_before;
                        let retried = self.read_section(off as usize + self.header_offset, &mut sect, &mut odd, &mut merged_rows, row_limit, log);
                        // Without a section there either, a limit met at the first place is the reason.
                        (retried.map_err(|second| if is_past_limit(&e) { e } else { second })?, true)
                    }
                    Err(e) => {
                        // An unreadable older section loses every object only it locates (the page
                        // tree, often): rebuild from object headers, as readers do (#1656).
                        if !revisions.is_empty() {
                            log.push(format!("older cross-reference section at {off} is unreadable: {e}"));
                        }
                        return Err(e);
                    }
                };
            revisions.push(Revision { xref_offset: off, is_stream, header_relative });
            for (&num, &entry) in &sect {
                if !diagnose {
                    break;
                }
                diagnose = self.inspect_xref_generation_repair(num, entry, &mut recorded, &mut generation_repairs);
            }
            // Hybrid files (§7.5.8.4): the /XRefStm entries supplement the table and replace the
            // free entries it gives objects only a cross-reference stream can locate.
            let hybrid = sect_trailer.int(b"XRefStm").filter(|x| *x >= 0);
            if let Some((x, read)) = hybrid.and_then(|x| hybrids.get(&x).map(|read| (x, read))) {
                if noted.insert(x) {
                    log.push(format!("hybrid /XRefStm at {x} named again by the section at {off}; read once"));
                }
                if let Some(stm) = read {
                    for (num, old) in &sect {
                        // The table places the object somewhere other than the stream does.
                        if !matches!(old, XrefEntry::Free { .. }) && stm.get(num).is_some_and(|e| e != old) {
                            odd.push(*num);
                        }
                    }
                }
            } else if let Some(x) = hybrid {
                let mut stm = BTreeMap::new();
                let read = match self.read_section(x as usize, &mut stm, &mut odd, &mut merged_rows, row_limit, log) {
                    Ok(_) => {
                        for (&num, &entry) in &stm {
                            if !diagnose {
                                break;
                            }
                            diagnose = self.inspect_xref_generation_repair(num, entry, &mut recorded, &mut generation_repairs);
                        }
                        for (&num, &e) in &stm {
                            match sect.get(&num) {
                                None | Some(XrefEntry::Free { .. }) => {
                                    sect.insert(num, e);
                                }
                                // The table already places the object somewhere else.
                                Some(old) if *old != e => odd.push(num),
                                Some(_) => {}
                            }
                        }
                        Some(stm)
                    }
                    Err(e) => {
                        log.push(format!("hybrid /XRefStm at {x} unreadable: {e}"));
                        None
                    }
                };
                let rows = read.as_ref().map_or(0, BTreeMap::len);
                if let Some(total) = hybrid_rows.checked_add(rows).filter(|total| *total <= row_limit) {
                    hybrid_rows = total;
                    hybrids.insert(x, read);
                }
            }
            // `read_section` refuses a section past the limit; a hybrid stream it refused is only
            // noted above, so the chain is refused here. At most `row_limit` rows
            // (`OpenLimits::xref_rows` outside tests) read in all, or the file is rebuilt from object
            // headers, as when one section's stream decodes past that. This counts every row
            // read, before deduplication, not the map's size: a chain that relists the same
            // objects, or a stream whose `/Index` repeats a range (`[0 4 0 4]`), costs as much to
            // merge (#5082). Rows set aside are among the rows read, and a row is set aside at
            // most twice (in its section and against a hybrid stream), so they stay bounded too. A
            // section's rows (its hybrid stream's included) never outnumber the rows the compact
            // reader counts for it, and that reader never takes more rows than this limit
            // (`OpenLimits::compact_rows`): no chain within its limit is refused.
            if merged_rows > row_limit {
                return Err(too_many_rows(usize::try_from(off).unwrap_or(usize::MAX), row_limit));
            }
            oddities.extend(odd.into_iter().map(|num| (off, num)));
            for (num, e) in sect {
                entries.entry(num).or_insert(e);
            }
            next = prev_offset(data, &sect_trailer, off, |num| entries.get(&num).copied(), log);
            if trailer.is_none() {
                trailer = Some(sect_trailer);
            }
        }
        revisions.reverse();
        let mut trailer = trailer.ok_or(CosError::Syntax { offset: 0, detail: "no trailer".into() })?;
        for k in [&b"Prev"[..], b"XRefStm", b"Type", b"W", b"Index", b"Filter", b"DecodeParms", b"Length"] {
            trailer.remove(k);
        }
        Ok((entries, trailer, revisions, oddities, generation_repairs))
    }

    /// Read one section at `off`, adding entries not already known (newer sections win). `odd`
    /// collects the object numbers whose entry here is set aside ([`Self::xref_oddities`]), and
    /// `counted` grows by every row listed, repeated and set-aside rows included (#5082), but not by
    /// the rows a decoded stream lists and does not contain. Rows that take it past `row_limit` are
    /// refused before any of them is read, and `counted` stays past it.
    fn read_section(
        &self,
        off: usize,
        entries: &mut BTreeMap<u32, XrefEntry>,
        odd: &mut Vec<u32>,
        counted: &mut usize,
        row_limit: usize,
        log: &mut Vec<String>,
    ) -> Result<(Dict, bool), CosError> {
        #[cfg(test)]
        SECTION_READS.with(|c| c.set(c.get() + 1));
        let mut count_rows = |rows: usize| {
            *counted = counted.saturating_add(rows);
            if *counted > row_limit { Err(too_many_rows(off, row_limit)) } else { Ok(()) }
        };
        let data = &self.data;
        let mut lx = Lexer::new(data, off);
        if lx.eat_keyword(b"xref") {
            loop {
                lx.skip_ws();
                if lx.eat_keyword(b"trailer") {
                    let t = lx.object()?;
                    let d = t.as_dict().cloned().ok_or(CosError::Syntax { offset: lx.pos, detail: "trailer is not a dictionary".into() })?;
                    return Ok((d, false));
                }
                let (Ok(Object::Int(start)), Ok(Object::Int(count))) = (lx.object(), lx.object()) else {
                    return Err(CosError::Syntax { offset: lx.pos, detail: "bad xref subsection header".into() });
                };
                if !valid_xref_range(start, count) {
                    return Err(CosError::Syntax { offset: lx.pos, detail: "invalid xref object range".into() });
                }
                let most = self.limits.subsection_rows();
                if usize::try_from(count).is_ok_and(|rows| rows > most) {
                    return Err(CosError::Syntax { offset: lx.pos, detail: format!("{SUBSECTION_PAST_LIMIT} {most} entries") });
                }
                let shifted = subsection_start(data, self.header_offset, lx.pos, start, count);
                if shifted != start {
                    log.push(format!("xref subsection at {off} is numbered from 1 but begins with object 0's entry; read from 0"));
                }
                let start = shifted;
                count_rows(usize::try_from(count).unwrap_or(usize::MAX))?;
                for i in 0..count {
                    lx.skip_ws();
                    let o = lx.token();
                    lx.skip_ws();
                    let g = lx.token();
                    lx.skip_ws();
                    let kind = lx.token();
                    let num = (start + i) as u32;
                    let offset = std::str::from_utf8(o).ok().and_then(|s| s.parse::<u64>().ok());
                    let generation = std::str::from_utf8(g).ok().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0).min(u16::MAX as u32) as u16;
                    let entry = match (kind, offset) {
                        (b"n", Some(offset)) => XrefEntry::InFile { offset, generation },
                        (b"f", _) => XrefEntry::Free { next_generation: generation },
                        _ => return Err(CosError::Syntax { offset: lx.pos, detail: "bad xref entry".into() }),
                    };
                    // Offset 0 "in use" entries are a known producer bug: ignore them. (Object 0
                    // is never a real object, so its entry cannot mislead anyone.)
                    if matches!(entry, XrefEntry::InFile { offset: 0, .. }) {
                        if num != 0 {
                            odd.push(num);
                        }
                        continue;
                    }
                    if *entries.entry(num).or_insert(entry) != entry {
                        odd.push(num);
                    }
                }
            }
        }
        // Cross-reference stream.
        let (_, obj) = parse_indirect(data, off, &|_| None)?;
        let Object::Stream(s) = obj else { return Err(CosError::Syntax { offset: off, detail: "expected xref table or stream".into() }) };
        if s.dict.name(b"Type") != Some(b"XRef") {
            return Err(CosError::Syntax { offset: off, detail: "stream at startxref is not /Type /XRef".into() });
        }
        let w: Vec<usize> = s
            .dict
            .get(b"W")
            .and_then(Object::as_array)
            .map(|a| a.iter().map(|x| x.as_int().unwrap_or(0).clamp(0, 8) as usize).collect())
            .unwrap_or_default();
        if w.len() < 3 {
            return Err(CosError::Syntax { offset: off, detail: "xref stream /W invalid".into() });
        }
        let size = s.dict.int(b"Size").unwrap_or(0).max(0);
        let index: Vec<i64> = match s.dict.get(b"Index").and_then(Object::as_array) {
            Some(a) => a.iter().filter_map(Object::as_int).collect(),
            None => vec![0, size],
        };
        let row = w[0] + w[1] + w[2];
        if row == 0 {
            return Err(CosError::Syntax { offset: off, detail: "xref stream row width 0".into() });
        }
        let listed = index.as_chunks::<2>().0.iter().fold(0usize, |rows, [_, count]| rows.saturating_add(usize::try_from(*count).unwrap_or(0)));
        // One row per object, and a document has at most 8,388,607 indirect objects (the classic
        // implementation limit): decoding more than that (about 200 MB at the widest rows) is a
        // decompression bomb, not cross-reference data, unless the caller allows more rows. The
        // section is then reconstructed.
        let raw = match s.decoded_within(self.limits.xref_stream_bytes(row, &s)) {
            Ok(raw) => raw,
            Err(e) => {
                // A stream that lists more rows than are left is refused for that, also when the
                // table it supplements would do without it.
                count_rows(listed)?;
                return Err(e);
            }
        };
        // Only the rows the stream contains: an `/Index` or `/Size` far too large for them is
        // damage that a file opens with.
        count_rows(listed.min(raw.len() / row))?;
        let field = |r: &[u8], from: usize, len: usize, default: u64| -> u64 {
            if len == 0 {
                return default;
            }
            r[from..from + len].iter().fold(0u64, |acc, b| acc << 8 | *b as u64)
        };
        let mut rows = raw.chunks_exact(row);
        for pair in index.chunks(2) {
            let [start, count] = pair else { break };
            if !valid_xref_range(*start, *count) {
                return Err(CosError::Syntax { offset: off, detail: "invalid xref object range".into() });
            }
            for i in 0..*count {
                let Some(r) = rows.next() else { break };
                let t = field(r, 0, w[0], 1);
                let a = field(r, w[0], w[1], 0);
                let b = field(r, w[0] + w[1], w[2], 0);
                let num = (*start + i) as u32;
                let entry = match t {
                    0 => XrefEntry::Free { next_generation: b.min(u16::MAX as u64) as u16 },
                    1 => XrefEntry::InFile { offset: a, generation: b.min(u16::MAX as u64) as u16 },
                    2 => XrefEntry::InStream { stream: a.min(u32::MAX as u64) as u32, index: b.min(u32::MAX as u64) as u32 },
                    // Reserved types are treated as null references (§7.5.8.3).
                    _ => {
                        odd.push(num);
                        continue;
                    }
                };
                if matches!(entry, XrefEntry::InFile { offset: 0, .. }) {
                    if num != 0 {
                        odd.push(num);
                    }
                    continue;
                }
                if *entries.entry(num).or_insert(entry) != entry {
                    odd.push(num);
                }
            }
        }
        Ok((s.dict.clone(), true))
    }

    /// Cross-reference data that leaves out objects the file contains: a subsection numbered one
    /// too low (object 0 in use, the last object without an entry), or an in-use entry at offset 0
    /// that nothing else replaces. (A number no section lists is not evidence: it is a null
    /// object, §7.3.10, and valid files have them below an oversized `/Size`.) Viewers rebuild
    /// the table and show these objects; reading them as null would drop them from every copy.
    /// When one of those shows, the file is scanned once for object headers, and wrong offsets
    /// are looked up there (`load`). Only the numbers the damage leaves out take the last
    /// header's location: one whose entry was set aside, or the last object of a subsection
    /// numbered one too low. Any other unlisted number stays null, and existing
    /// entries are never replaced: an object freed by an update stays freed.
    pub(super) fn fill_xref_gaps(&mut self, log: &mut Vec<String>) {
        let entries = &self.entries;
        let shifted = matches!(entries.lookup(0, &self.data), Some(XrefEntry::InFile { .. }));
        let set_aside = self.xref_oddities.iter().any(|(_, num)| entries.lookup(*num, &self.data).is_none());
        if !(shifted || set_aside) {
            return;
        }
        let mut located = BTreeMap::new();
        for (num, offset, generation, _, _) in object_headers(&self.data) {
            located.insert(num, (offset, generation));
        }
        let mut filled = entries.to_map(&self.data);
        // A subsection `0 N` whose rows are those of objects 1 to N leaves out object N, whatever
        // newer sections say about its neighbours.
        let past_shift: HashSet<u32> = if shifted {
            self.revisions
                .iter()
                .filter(|r| !r.is_stream)
                .filter_map(|r| usize::try_from(r.xref_offset).ok().map(|o| if r.header_relative { o.saturating_add(self.header_offset) } else { o }))
                .filter_map(|at| shifted_subsection_end(&self.data, at))
                .collect()
        } else {
            HashSet::new()
        };
        let odd: HashSet<u32> = self.xref_oddities.iter().map(|(_, n)| *n).collect();
        let mut found = 0usize;
        for (&num, &(offset, generation)) in &located {
            let left_out = past_shift.contains(&num) || odd.contains(&num);
            if num != 0 && !filled.contains_key(&num) && left_out {
                filled.insert(num, XrefEntry::InFile { offset, generation });
                found += 1;
            }
        }
        if found > 0 {
            log.push(format!("the cross-reference data leaves out {found} objects the file contains; located them by their object headers"));
            self.entries = Arc::new(XrefIndex::Materialized(Arc::new(filled), Arc::default()));
        }
        self.located = Arc::new(located);
    }

    /// Rebuild the cross-reference index by scanning for `N G obj` headers (§7.5.4 recovery).
    pub(super) fn reconstruct(&mut self, log: &mut Vec<String>) -> Result<(), CosError> {
        let data = self.data.clone();
        let mut entries: BTreeMap<u32, XrefEntry> = BTreeMap::new();
        let mut objstms = Vec::new();
        // Offsets of objects that may be cross-reference streams: their dictionaries are the
        // trailers of files that have no `trailer` keyword (§7.5.8).
        let mut xref_streams = Vec::new();
        let headers = object_headers(&data);
        // Where `/XRef` occurs in the file, found in one pass.
        let mut xref_marks = Vec::new();
        let mut mark_from = 0;
        while let Some(p) = find(&data, b"/XRef", mark_from, data.len()) {
            xref_marks.push(p);
            mark_from = p + 1;
        }
        // Which object a number keeps follows the renderer's rebuilt table (hayro-syntax
        // `fallback_xref_map_inner`), so the two read every page alike (pdfcraft#6759): the last real
        // `N 0 obj` keeps N, whatever headers of other generations come after it; with none, the
        // last header stands in. Every slot is generation 0, so `N 0 R` reaches the stand-in as
        // the renderer's does, and the header's own generation still resolves through
        // `indexed_header_reference`. One slot holds one body, though, and the renderer also
        // keeps every other generation under its exact key: where the file reaches only that
        // one, it takes the slot instead (`keep_the_generation_reached`, below).
        // The choice goes by the generation as the renderer reads it (`as_drawn`), not the `u16`
        // a cos reference can carry: `N 65536 obj` is no real `N 0 obj` to the renderer.
        // Per number: the generation of the header it keeps, and the offset of the last header
        // of each generation seen.
        let mut kept: BTreeMap<u32, (i32, BTreeMap<i32, u64>)> = BTreeMap::new();
        for &(num, offset, _, body, as_drawn) in &headers {
            let (held, seen) = kept.entry(num).or_insert_with(|| (as_drawn, BTreeMap::new()));
            seen.insert(as_drawn, offset);
            if as_drawn == 0 || *held != 0 {
                *held = as_drawn;
                entries.insert(num, XrefEntry::InFile { offset, generation: 0 });
            }
            objstms.push(num);
            // `/XRef` within the 1024 bytes after the header (the first one that is there).
            let first = xref_marks.partition_point(|&p| p < body);
            if xref_marks.get(first).is_some_and(|&p| p + 5 <= body.saturating_add(1024).min(data.len()))
                && let Ok(at) = usize::try_from(offset)
            {
                xref_streams.push(at);
            }
        }
        if entries.is_empty() {
            return Err(CosError::Syntax { offset: 0, detail: "no objects found".into() });
        }
        self.entries = Arc::new(XrefIndex::Materialized(Arc::new(entries.clone()), Arc::default()));
        self.cache.lock().map_err(|_| CosError::Poisoned)?.clear();
        *self.object_notes.lock().map_err(|_| CosError::Poisoned)? = ObjectNotes::default();
        // Objects inside object streams. The renderer enters a stream's members where the
        // stream stands in the file, so which entry a number ends with depends on the order of
        // its headers and the streams that hold it: a member replaces anything but a plain body,
        // so the last stream holding it wins (#8441); a real `N 0 obj` replaces a member; a
        // header of another generation stands in for `N 0` only while the slot is empty or holds
        // another stand-in, so it does not displace a member read before it (#8439).
        let read_at: BTreeMap<u32, u64> = entries
            .iter()
            .filter_map(|(&num, e)| match e {
                XrefEntry::InFile { offset, .. } => Some((num, *offset)),
                _ => None,
            })
            .collect();
        objstms.sort_unstable();
        objstms.dedup();
        // The object streams, by where they stand in the file.
        let mut streams: Vec<(u64, u32)> = objstms
            .into_iter()
            .filter_map(|num| {
                let &at = read_at.get(&num)?;
                let o = self.try_get(num).ok()?;
                let Object::Stream(s) = &*o else { return None };
                (s.dict.name(b"Type") == Some(b"ObjStm")).then_some((at, num))
            })
            .collect();
        streams.sort_unstable();
        // The headers and the streams' members, folded in file order into one slot a number
        // (a header before a stream at the same offset, as the renderer reads the stream's own
        // header first). Only the slot is kept, not every place a number occurs.
        let mut by_offset: Vec<(u64, u32, i32)> = headers.iter().map(|&(num, offset, _, _, as_drawn)| (offset, num, as_drawn)).collect();
        by_offset.sort_by_key(|&(at, ..)| at);
        let mut slots: HashMap<u32, Slot> = HashMap::new();
        let mut next_header = by_offset.iter().peekable();
        for &(at, stream) in &streams {
            while let Some(&&(_, num, generation)) = next_header.peek().filter(|&&&(h, ..)| h <= at) {
                let slot = slots.entry(num).or_insert(Slot::Empty);
                *slot = slot.after_header(generation);
                next_header.next();
            }
            let Ok(stm) = self.objstm(stream) else { continue };
            for (idx, member) in stm.index.iter().enumerate() {
                if let Some((inner, _)) = member {
                    let slot = slots.entry(*inner).or_insert(Slot::Empty);
                    *slot = slot.after_member(stream, idx as u32);
                }
            }
        }
        for &(_, num, generation) in next_header {
            if let Some(slot) = slots.get_mut(&num) {
                *slot = slot.after_header(generation);
            }
        }
        // Numbers whose scanned body a member replaced.
        let mut replaced = Vec::new();
        for (inner, slot) in slots {
            if let Slot::Member(stream, index) = slot
                && entries.insert(inner, XrefEntry::InStream { stream, index }).is_some()
            {
                replaced.push(inner);
            }
        }
        // Their slot now holds the member: the generation walk reads `N 0 R` there, not the
        // header of another generation it held before.
        for num in &replaced {
            if let Some((held, _)) = kept.get_mut(num) {
                *held = HELD_MEMBER;
            }
        }
        let object_count = entries.len();
        let entries = Arc::new(entries);
        self.entries = Arc::new(XrefIndex::Materialized(entries.clone(), Arc::default()));
        // Failures from the scan stand for the bodies still in the index: a `/Length` found only
        // now cannot make a stream unreadable. What the scan noted about a body a member replaced
        // no longer describes the number.
        {
            let mut notes = self.object_notes.lock().map_err(|_| CosError::Poisoned)?;
            for num in replaced {
                notes.unreadable.objects.remove(&num);
                notes.repaired.objects.remove(&num);
            }
        }
        self.cache.lock().map_err(|_| CosError::Poisoned)?.clear();
        // Trailer: the last `trailer` dictionary or cross-reference stream dictionary with a
        // usable /Root (last in the file, whichever kind), else the catalog itself. One whose
        // /Root is a catalog (as `root_is_catalog` judges it) beats one whose /Root is another
        // dictionary, such as /Info, wherever it is; an FDF's /Root (no /Type, no /Pages) still
        // counts when nothing better is there.
        // A file whose only trailers are cross-reference streams (and whose `startxref` is gone
        // or points nowhere) keeps its /Info, /ID and /Encrypt this way.
        // A /Root the slot does not answer is read by its own generation's header, as the
        // renderer's rebuilt table does: a trailer naming `1 1 R` reaches `1 1 obj` where the
        // slot keeps `1 0 obj`, and `keep_the_generation_reached` then gives it the slot.
        let found = |r: ObjRef| {
            if self.reference_matches(r) {
                return self.try_get_reference(r).ok();
            }
            let at = kept.get(&r.num).and_then(|(_, seen)| seen.get(&i32::from(r.generation))).and_then(|&o| usize::try_from(o).ok())?;
            Some(Arc::new(parse_indirect_shared(&data, at, &|_| None, &self.endstreams).ok()?.1))
        };
        let rank = |at: usize, d: &Dict| {
            let root = found(d.reference(b"Root")?)?;
            let Object::Dict(c) = &*root else { return None };
            Some((c.name(b"Type") == Some(b"Catalog") || c.contains(b"Pages"), at))
        };
        // The last trailer of an encrypted file whose /Root is not readable. The catalog may be in an
        // object stream (§7.5.7), which is encrypted as a whole (§7.6.2) and decodes only with the key.
        let mut unread: Option<(usize, Dict)> = None;
        let unread_root = |d: &Dict| d.reference(b"Root").is_some() && d.get(b"Encrypt").is_some_and(|enc| self.names_encryption_dictionary(enc));
        let mut trailer: Option<((bool, usize), Dict)> = None;
        let mut from = 0;
        while let Some(p) = find(&data, b"trailer", from, data.len()) {
            from = p + 7;
            let mut lx = Lexer::new(&data, from);
            let Ok(Object::Dict(d)) = lx.object() else { continue };
            match rank(p, &d) {
                Some(r) if trailer.as_ref().is_none_or(|(best, _)| r > *best) => trailer = Some((r, d)),
                Some(_) => {}
                None if unread_root(&d) => unread = Some((p, d)),
                None => {}
            }
        }
        for at in xref_streams {
            if trailer.as_ref().is_some_and(|((catalog, p), _)| *catalog && *p > at) {
                continue;
            }
            if let Ok((_, Object::Stream(s))) = parse_indirect_shared(&data, at, &|_| None, &self.endstreams)
                && s.dict.name(b"Type") == Some(b"XRef")
            {
                match rank(at, &s.dict) {
                    Some(r) if trailer.as_ref().is_none_or(|(best, _)| r > *best) => trailer = Some((r, s.dict)),
                    Some(_) => {}
                    None if unread.as_ref().is_none_or(|(p, _)| at > *p) && unread_root(&s.dict) => unread = Some((at, s.dict)),
                    None => {}
                }
            }
        }
        let unread = unread.map(|(_, t)| t);
        let trailer = match (trailer, unread) {
            (Some(((true, _), t)), _) => t,
            // Without the key, the trailer that leads to it: the file is rebuilt again with the key
            // (`reconstruct_with_key`), and the choice is then made among readable catalogs.
            (_, Some(t)) if self.security.is_none() => t,
            (Some((_, t)), _) => t,
            (None, unread) => {
                let catalog = self
                    .entries
                    .object_numbers(&self.data)
                    .into_iter()
                    .find(|n| matches!(self.try_get(*n).as_deref(), Ok(Object::Dict(d)) if d.name(b"Type") == Some(b"Catalog")));
                let Some(c) = catalog else { return Err(CosError::Syntax { offset: 0, detail: "no document catalog found".into() }) };
                // The trailer of an encrypted file keeps its /Encrypt and /ID, which the key is for.
                let mut t = unread.unwrap_or_default();
                t.set(b"Root".to_vec(), Object::Ref(ObjRef::new(c, self.generation(c))));
                t
            }
        };
        let mut trailer = trailer;
        // What a cross-reference stream's dictionary carries for itself goes, as the chain
        // readers drop it: a save writes its own.
        for k in [&b"Prev"[..], b"XRefStm", b"Type", b"W", b"Index", b"Filter", b"DecodeParms", b"Length"] {
            trailer.remove(k);
        }
        if self.security.is_some() {
            // By the generation that the reference names, as the /Root is: the slot may get it only below.
            let named = match trailer.get(b"Encrypt") {
                Some(Object::Ref(r)) => found(*r).is_some_and(|o| o.as_dict().is_some()),
                direct => matches!(direct, Some(Object::Dict(_))),
            };
            self.keep_the_encryption_of_the_key(&mut trailer, named);
        }
        self.trailer = trailer;
        self.revisions = Arc::new(Vec::new());
        log.push(format!("rebuilt cross-reference index from {object_count} object headers"));
        kept.retain(|_, (_, seen)| seen.len() > 1);
        self.unsettled_generations = self.keep_the_generation_reached(&entries, &mut kept)?;
        let left_out: Vec<(u32, i32)> =
            kept.iter().flat_map(|(&num, (held, seen))| seen.keys().filter(move |&&g| g != *held).map(move |&g| (num, g))).collect();
        if !left_out.is_empty() {
            let named: Vec<String> = left_out.iter().take(8).map(|(num, generation)| format!("{num} {generation}")).collect();
            let more = if left_out.len() > 8 { format!(" and {} more", left_out.len() - 8) } else { String::new() };
            log.push(format!(
                "rebuilding the cross-reference index left out {} objects that share a number with the object kept for it ({}{more}); references to them read as null",
                left_out.len(),
                named.join(", "),
            ));
        }
        Ok(())
    }

    /// For the numbers whose headers carry more than one generation (`shared`: per number, the
    /// generation [`Self::reconstruct`] kept and the offset of each generation's last header),
    /// give the slot to the one generation the document reaches, when it reaches one only.
    ///
    /// The renderer keeps each generation under its exact key, so a file whose newer revision
    /// reuses a number as `69 1 obj` and refers to it as `69 1 R`, with an unrelated `69 0 obj`
    /// left from an older one, draws `69 1 obj`. Kept at generation 0, the slot would read
    /// `69 1 R` as null, and a save would lose that page (`202097.pdf` of PDFBOX-3785). The walk
    /// resolves these numbers as the renderer does: by exact generation, and `N 0 R` with no
    /// real `N 0 obj` to the stand-in. A slot given to another generation takes that
    /// generation, so `N 0 R`, which no reached object names, reads as null. When more than one
    /// generation is reached, the generation-0 rule stands (the pdfcraft#6759 case), and the caller
    /// notes what it leaves out. Returns whether that happened, or the walk gave up: then some
    /// reference the document reaches can read differently here than in the renderer.
    ///
    /// A stream's `/Length` does not count as reaching an object: it only says where the data
    /// ends, both readers look for `endstream` when it is wrong, and an older revision's length
    /// object is the usual stale `N 0 obj`.
    fn keep_the_generation_reached(
        &mut self,
        entries: &Arc<BTreeMap<u32, XrefEntry>>,
        shared: &mut BTreeMap<u32, (i32, BTreeMap<i32, u64>)>,
    ) -> Result<bool, CosError> {
        if shared.is_empty() {
            return Ok(false);
        }
        let mut reader = self.object_reader();
        let mut queue = Vec::new();
        for (_, value) in self.trailer.iter() {
            refs_reached(value, &mut queue);
        }
        let mut visited = HashSet::new();
        let mut reached: BTreeMap<u32, std::collections::BTreeSet<i32>> = BTreeMap::new();
        while let Some(r) = queue.pop() {
            if !visited.insert(r) {
                continue;
            }
            // Past the limit the walk gives up and the generation-0 rule stands.
            if visited.len() > self.limits.followed_references {
                return Ok(true);
            }
            let Some((held, bodies)) = shared.get(&r.num) else {
                if let Ok(o) = reader.try_get(r) {
                    refs_reached(&o, &mut queue);
                }
                continue;
            };
            let asked = i32::from(r.generation);
            let generation = if bodies.contains_key(&asked) {
                asked
            } else if asked == 0 {
                *held
            } else {
                continue;
            };
            reached.entry(r.num).or_default().insert(generation);
            if generation == HELD_MEMBER {
                // The slot holds an object stream's member: `N 0 R` reads it, as the renderer's
                // generation-0 key does.
                if let Ok(o) = reader.try_get(r) {
                    refs_reached(&o, &mut queue);
                }
                continue;
            }
            if let Some(at) = bodies.get(&generation).and_then(|&o| usize::try_from(o).ok())
                && let Ok((_, o)) = parse_indirect_shared(&self.data, at, &|_| None, &self.endstreams)
            {
                refs_reached(&o, &mut queue);
            }
        }
        // Object streams whose members the index lists: those were read from the body the slot
        // holds, and the renderer reads them through its generation-0 key as well.
        let holding_members: HashSet<u32> = entries
            .values()
            .filter_map(|e| match e {
                XrefEntry::InStream { stream, .. } => Some(*stream),
                _ => None,
            })
            .collect();
        let mut moved = Vec::new();
        let mut unsettled = false;
        for (num, generations) in reached {
            let (Some(&only), 1) = (generations.first(), generations.len()) else {
                unsettled = true;
                continue;
            };
            let Some((held, bodies)) = shared.get_mut(&num) else { continue };
            if only == *held {
                continue;
            }
            // Moving the slot would read those members from another stream: it stays, and the
            // generation reached is left out.
            if holding_members.contains(&num) {
                unsettled = true;
                continue;
            }
            let (Ok(generation), Some(&offset)) = (u16::try_from(only), bodies.get(&only)) else {
                unsettled = true;
                continue;
            };
            *held = only;
            moved.push((num, XrefEntry::InFile { offset, generation }));
        }
        if moved.is_empty() {
            return Ok(unsettled);
        }
        let mut index = (**entries).clone();
        {
            // What the walk noted about the body the slot held no longer describes it.
            let mut notes = self.object_notes.lock().map_err(|_| CosError::Poisoned)?;
            for (num, entry) in moved {
                index.insert(num, entry);
                notes.unreadable.objects.remove(&num);
                notes.repaired.objects.remove(&num);
            }
        }
        self.entries = Arc::new(XrefIndex::Materialized(Arc::new(index), Arc::default()));
        self.cache.lock().map_err(|_| CosError::Poisoned)?.clear();
        Ok(unsettled)
    }
}

/// What a rebuilt index entry holds for one number while the file is walked in order, as
/// `fallback_xref_map_inner` does: a real `N 0 obj` takes the slot, a header of another
/// generation takes it only while it is empty or holds another such stand-in, and an object
/// stream's member takes it unless it holds a plain body.
#[derive(Clone, Copy)]
enum Slot {
    Empty,
    Body,
    StandIn,
    Member(u32, u32),
}

impl Slot {
    fn after_header(self, generation: i32) -> Slot {
        match (generation, self) {
            (0, _) => Slot::Body,
            (_, Slot::Empty | Slot::StandIn) => Slot::StandIn,
            (_, kept) => kept,
        }
    }

    fn after_member(self, stream: u32, index: u32) -> Slot {
        match self {
            kept @ (Slot::Body | Slot::StandIn) => kept,
            Slot::Empty | Slot::Member(..) => Slot::Member(stream, index),
        }
    }
}

/// The generation `reconstruct` records as held for a number whose slot an object stream's
/// member took: no header's generation, so the walk reads `N 0 R` from the member.
const HELD_MEMBER: i32 = i32::MIN;

/// The references in `o` that reach another object, for [`Document::keep_the_generation_reached`]:
/// all of them but a stream's `/Length`.
fn refs_reached(o: &Object, queue: &mut Vec<ObjRef>) {
    match o {
        Object::Stream(s) => {
            s.dict.iter().filter(|(k, _)| k.as_slice() != b"Length".as_slice()).for_each(|(_, v)| collect_refs(v, &mut |r| queue.push(r)))
        }
        other => collect_refs(other, &mut |r| queue.push(r)),
    }
}

/// For a classic table at `at` whose first subsection is `0 N` and opens with an in-use row
/// (the rows of objects 1 to N), the number N its rows really end at.
fn shifted_subsection_end(data: &[u8], at: usize) -> Option<u32> {
    let mut lx = Lexer::new(data, at);
    if !lx.eat_keyword(b"xref") {
        return None;
    }
    let (Ok(Object::Int(0)), Ok(Object::Int(count))) = (lx.object(), lx.object()) else { return None };
    lx.skip_ws();
    let offset = std::str::from_utf8(lx.token()).ok().and_then(|s| s.parse::<u64>().ok());
    lx.skip_ws();
    lx.token();
    lx.skip_ws();
    match (offset, lx.token()) {
        (Some(offset), b"n") if offset != 0 => u32::try_from(count).ok().filter(|n| *n > 0),
        _ => None,
    }
}

/// Every `N G obj` header in `data`, in file order, as (number, offset, generation, position
/// after `obj`, generation as the renderer reads it). The renderer's rebuilt table reads G as an
/// `i32` and takes 0 when it cannot (hayro-syntax `read_object_header`), so a G past `u16`, which
/// is 0 here, can be another generation there.
fn object_headers(data: &[u8]) -> Vec<(u32, u64, u16, usize, i32)> {
    let mut headers = Vec::new();
    let mut i = 0;
    while i < data.len() {
        // Object headers start at a line start (or after whitespace).
        let at_start = i == 0 || is_whitespace(data[i - 1]) || data[i - 1] == b'>';
        if at_start && data[i].is_ascii_digit() {
            let mut lx = Lexer::new(data, i);
            let n = lx.token();
            lx.skip_ws();
            let g = lx.token();
            if !n.is_empty() && !g.is_empty() && n.iter().all(u8::is_ascii_digit) && g.iter().all(u8::is_ascii_digit) && lx.eat_keyword(b"obj") {
                let num = std::str::from_utf8(n).ok().and_then(|s| s.parse::<u32>().ok());
                let generation = std::str::from_utf8(g).ok().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
                let as_drawn = std::str::from_utf8(g).ok().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                if let Some(num) = num {
                    headers.push((num, i as u64, generation, lx.pos, as_drawn));
                }
                i = lx.pos;
                continue;
            }
        }
        i += 1;
    }
    headers
}

/// The offset of the section before the one whose trailer this is (`/Prev`), if any. Some writers
/// give it as a reference, `N 0 R`. When the sections read so far (`lookup`) place that object
/// and it holds an offset (iText's `indirectPrev.pdf`), that is the offset; otherwise, as the
/// tiff2pdf files in JHOVE's PDF-HUL-157 cases need, the sections before are at N. Either way the
/// reference is noted. Any other value that is not an offset is noted and ends the chain.
fn prev_offset(data: &[u8], trailer: &Dict, off: u64, lookup: impl Fn(u32) -> Option<XrefEntry>, log: &mut Vec<String>) -> Option<u64> {
    match trailer.get(b"Prev") {
        Some(Object::Int(p)) if *p >= 0 => Some(*p as u64),
        Some(Object::Ref(r)) => {
            let held = match lookup(r.num) {
                Some(XrefEntry::InFile { offset, generation }) if generation == r.generation => {
                    usize::try_from(offset).ok().and_then(|at| parse_indirect(data, at, &|_| None).ok()).and_then(|(at, value)| match value {
                        Object::Int(p) if at == *r && p >= 0 => Some(p as u64),
                        _ => None,
                    })
                }
                _ => None,
            };
            match held {
                Some(p) => {
                    log.push(format!(
                        "the trailer at {off} gives /Prev as the reference {} {} R; reading the offset {p} it holds",
                        r.num, r.generation
                    ));
                    Some(p)
                }
                None => {
                    log.push(format!(
                        "the trailer at {off} gives /Prev as the reference {} {} R; reading it as offset {}",
                        r.num, r.generation, r.num
                    ));
                    Some(u64::from(r.num))
                }
            }
        }
        Some(_) => {
            log.push(format!("the trailer at {off} has a /Prev that is not an offset; the sections before it are unreachable"));
            None
        }
        None => None,
    }
}

pub(crate) fn find(hay: &[u8], needle: &[u8], from: usize, to: usize) -> Option<usize> {
    let to = to.min(hay.len());
    if from >= to || needle.is_empty() || to - from < needle.len() {
        return None;
    }
    let hay = &hay[from..to];
    // Look for the needle's rarest byte first, a plain byte scan, and compare the rest only there.
    const COMMON: &[u8] = b" etaoinsrhldcumfpgwybvkxjqz";
    let (k, rare) =
        needle.iter().copied().enumerate().max_by_key(|&(_, b)| COMMON.iter().position(|&c| c == b).unwrap_or(COMMON.len())).unwrap_or((0, 0));
    let mut i = k;
    while let Some(p) = hay.get(i..).and_then(|rest| position_of(rest, rare)) {
        let start = i + p - k;
        if hay.get(start..start + needle.len()) == Some(needle) {
            return Some(start + from);
        }
        i += p + 1;
    }
    None
}

/// The first position of `byte` in `hay`. Whole 32-byte blocks are tested without branching, which
/// the compiler turns into vector compares; only a block that holds the byte is searched.
fn position_of(hay: &[u8], byte: u8) -> Option<usize> {
    const BLOCK: usize = 32;
    let (blocks, rest) = hay.as_chunks::<BLOCK>();
    for (i, block) in blocks.iter().enumerate() {
        if block.iter().fold(false, |any, &b| any | (b == byte)) {
            return block.iter().position(|&b| b == byte).map(|p| i * BLOCK + p);
        }
    }
    rest.iter().position(|&b| b == byte).map(|p| blocks.len() * BLOCK + p)
}

pub(super) fn rfind(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).rev().find(|&i| &hay[i..i + needle.len()] == needle)
}

/// The object number a classic xref subsection really starts at. A common producer bug heads the
/// table `1 n` and then writes object 0's free entry (`0000000000 65535 f`) as its first row, so
/// every row would be read one number too high and object 1 as free. Such a subsection is read
/// from 0 when its second row, read that way, locates an object that is indeed numbered 1, at
/// that offset or, as `load` reads offsets, relative to a header shifted by `header_offset`.
/// `rows` is the position just after the subsection header.
fn subsection_start(data: &[u8], header_offset: usize, rows: usize, start: i64, count: i64) -> i64 {
    if start != 1 || count < 2 {
        return start;
    }
    let mut lx = Lexer::new(data, rows);
    let mut row = || {
        lx.skip_ws();
        let offset = std::str::from_utf8(lx.token()).ok().and_then(|s| s.parse::<u64>().ok());
        lx.skip_ws();
        let generation = std::str::from_utf8(lx.token()).ok().and_then(|s| s.parse::<u32>().ok());
        lx.skip_ws();
        (offset, generation, lx.token() == b"f")
    };
    let (Some(0), Some(65535), true) = row() else { return start };
    let (Some(second), _, false) = row() else { return start };
    let object_one = |at: usize| {
        if at >= data.len() {
            return false;
        }
        let mut obj = Lexer::new(data, at);
        matches!((obj.object(), obj.object()), (Ok(Object::Int(1)), Ok(Object::Int(_)))) && obj.eat_keyword(b"obj")
    };
    let Ok(second) = usize::try_from(second) else { return start };
    if object_one(second) || (header_offset != 0 && object_one(second.saturating_add(header_offset))) { 0 } else { start }
}

/// The refusal of the section at `offset`, which takes the chain past `row_limit` rows.
fn too_many_rows(offset: usize, row_limit: usize) -> CosError {
    CosError::Syntax { offset, detail: format!("{ROWS_PAST_LIMIT} {row_limit} entries") }
}

/// How the refusals start that [`OpenLimits::xref_sections`](super::OpenLimits::xref_sections) and
/// [`OpenLimits::xref_rows`](super::OpenLimits::xref_rows) give.
const SECTIONS_PAST_LIMIT: &str = "cross-reference chain has more than";
const ROWS_PAST_LIMIT: &str = "cross-reference chain lists more than";
const SUBSECTION_PAST_LIMIT: &str = "invalid xref object range: one subsection lists more than";

/// Whether the chain was refused with `error` because it goes past a limit, not for damage.
pub(super) fn is_past_limit(error: &CosError) -> bool {
    let CosError::Syntax { detail, .. } = error else { return false };
    [SECTIONS_PAST_LIMIT, ROWS_PAST_LIMIT, SUBSECTION_PAST_LIMIT].iter().any(|start| detail.starts_with(start))
}

/// Object numbers must fit the representation used by references and the xref map.
/// Validate the whole subsection before adding entries, so neither arithmetic overflow nor
/// truncation can turn a damaged range into entries for unrelated objects.
fn valid_xref_range(start: i64, count: i64) -> bool {
    u32::try_from(start).is_ok() && count >= 0 && start.checked_add(count).is_some_and(|end| end <= i64::from(u32::MAX) + 1)
}
