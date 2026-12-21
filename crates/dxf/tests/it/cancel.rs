//! `parse_with_cancel`: a parse that can be stopped, and says how far it has got.

use std::cell::Cell;

use craft_dxf::{CancellableParseError, DxfError, Tag, parse, parse_with_cancel, parse_with_limit_and_cancel, write_binary};

/// An ASCII DXF with `lines` LINE entities: 5 groups each, plus the section frame.
fn many_lines(lines: usize) -> String {
    let mut s = String::from("0\nSECTION\n2\nENTITIES\n");
    for i in 0..lines {
        s.push_str(&format!("0\nLINE\n8\nL{}\n10\n{i}.5\n20\n1.0\n", i % 7));
    }
    s.push_str("0\nENDSEC\n0\nEOF\n");
    s
}

fn binary_of(text: &str) -> Vec<u8> {
    write_binary(&parse(text.as_bytes()).unwrap(), true).unwrap()
}

/// The three inputs every case runs on: ASCII, ASCII with CRLF line ends, and binary.
fn inputs() -> Vec<(&'static str, Vec<u8>)> {
    let text = many_lines(3000);
    vec![("ascii", text.clone().into_bytes()), ("crlf", text.replace('\n', "\r\n").into_bytes()), ("binary", binary_of(&text))]
}

#[test]
fn a_cancel_before_the_call_returns_cancelled_without_reading() {
    for (name, bytes) in inputs() {
        let mut reported = 0;
        let r = parse_with_cancel(&bytes, &|| true, &mut |_, _| reported += 1);
        assert!(matches!(r, Err(CancellableParseError::Cancelled)), "{name}");
        assert_eq!(reported, 0, "{name}: nothing is reported for a read that never started");
    }
}

#[test]
fn a_cancel_during_the_read_stops_it_and_it_is_not_asked_again() {
    for (name, bytes) in inputs() {
        // Polled on every check; says stop from the third on. The file has far more groups than
        // three checks cover, so the read is still running when it says so.
        let polls = Cell::new(0_usize);
        let cancel = || {
            polls.set(polls.get() + 1);
            polls.get() >= 3
        };
        let r = parse_with_cancel(&bytes, &cancel, &mut |_, _| {});
        assert!(matches!(r, Err(CancellableParseError::Cancelled)), "{name}");
        assert_eq!(polls.get(), 3, "{name}: the read ends at the check that said stop");
    }
}

#[test]
fn a_cancel_is_checked_often_enough_to_matter() {
    // A cancel asked for after the first thousand groups is seen before the file ends: the
    // checks are spread through the read, not only at its edges.
    let (bytes, tags_total) = {
        let text = many_lines(40_000);
        (text.clone().into_bytes(), parse(text.as_bytes()).unwrap().len())
    };
    let seen = Cell::new(0_u64);
    let mut progress = |done: u64, _total: u64| seen.set(done);
    let r = parse_with_cancel(&bytes, &|| seen.get() >= 1000, &mut progress);
    assert!(matches!(r, Err(CancellableParseError::Cancelled)));
    assert!(seen.get() < tags_total as u64, "stopped at {} of {tags_total}", seen.get());
}

#[test]
fn progress_never_goes_back_and_ends_at_the_end() {
    for (name, bytes) in inputs() {
        let mut reports: Vec<(u64, u64)> = Vec::new();
        parse_with_cancel(&bytes, &|| false, &mut |done, total| reports.push((done, total))).unwrap();
        assert!(reports.len() >= 2, "{name}: more than the end alone is reported");
        assert!(reports.windows(2).all(|w| w[0].0 <= w[1].0), "{name}: {reports:?}");
        assert!(reports.iter().all(|&(d, t)| d <= t && t > 0), "{name}");
        let total = reports[0].1;
        assert!(reports.iter().all(|&(_, t)| t == total), "{name}: the total stays put");
        assert_eq!(reports.last().copied(), Some((total, total)), "{name}");
    }
}

#[test]
fn the_tags_are_the_ones_parse_returns() {
    for (name, bytes) in inputs() {
        let plain: Vec<Tag> = parse(&bytes).unwrap();
        let got = parse_with_cancel(&bytes, &|| false, &mut |_, _| {}).unwrap();
        assert_eq!(got, plain, "{name}");
    }
}

#[test]
fn the_limit_and_the_errors_are_the_ones_parse_gives() {
    let text = many_lines(100);
    let e = parse_with_limit_and_cancel(text.as_bytes(), 50, &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, CancellableParseError::Parse(DxfError::TooLarge { limit: 50, .. })), "{e:?}");
    let e = parse_with_cancel(b"", &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, CancellableParseError::Parse(_)), "{e:?}");
    let e = parse_with_cancel(b"0\nSECTION\nnot a code\nx\n", &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, CancellableParseError::Parse(DxfError::BadCode { .. })), "{e:?}");
}

#[test]
fn a_cancel_during_the_counting_pass_of_a_large_ascii_file_is_seen_before_any_group_is_reported() {
    let bytes = many_lines(60_000).into_bytes();
    let reported = Cell::new(false);
    let polls = Cell::new(0_usize);
    let r = parse_with_cancel(
        &bytes,
        &|| {
            polls.set(polls.get() + 1);
            polls.get() == 2
        },
        &mut |_, _| reported.set(true),
    );
    assert!(matches!(r, Err(CancellableParseError::Cancelled)));
    assert!(!reported.get(), "the second poll came during the first pass over the file");
}

/// The parser keeps a space before `EOF` in a value, so `" EOF"` is not the end of the file: the total
/// the progress is told must be the groups the parser reads, not stop at that first pair.
#[test]
fn the_progress_total_counts_the_groups_the_parser_reads_past_a_spaced_eof() {
    let mut text = String::from("0\n EOF\n");
    text.push_str(&"1\nx\n".repeat(8192));
    text.push_str("0\nEOF\n");
    let tags = parse(text.as_bytes()).unwrap().len();
    assert_eq!(tags, 8194, "the parser reads every pair");
    let mut reports: Vec<(u64, u64)> = Vec::new();
    let got = parse_with_cancel(text.as_bytes(), &|| false, &mut |done, total| reports.push((done, total))).unwrap();
    assert_eq!(got.len(), tags);
    assert!(reports.iter().all(|&(_, t)| t == tags as u64), "{reports:?}");
    assert!(reports.len() >= 2, "a report before the end: {reports:?}");
    assert_eq!(reports.last().copied(), Some((tags as u64, tags as u64)));
}

/// The counting pass stops where the parser stops: a group code the parser reads as 0 whatever its
/// spelling, and a value that is `EOF` once its escapes are read, end the data for both. The total
/// the progress is told is the groups the parser read, not those after the end.
#[test]
fn the_progress_total_stops_at_every_eof_the_parser_stops_at() {
    for eof in ["00\nEOF", "+0\nEOF", " 0 \nEOF", "0\n\\U+0045OF", "0\nEOF  ", "0\nE\\U+004FF", "0\nEOF\u{a0}"] {
        let mut text = format!("0\nSECTION\n{eof}\n");
        text.push_str(&"1\nx\n".repeat(8192));
        let tags = parse(text.as_bytes()).unwrap().len();
        assert_eq!(tags, 2, "{eof:?}: the parser stops at the end mark");
        let mut reports: Vec<(u64, u64)> = Vec::new();
        parse_with_cancel(text.as_bytes(), &|| false, &mut |done, total| reports.push((done, total))).unwrap();
        assert!(reports.iter().all(|&(_, t)| t == tags as u64), "{eof:?}: {reports:?}");
        assert_eq!(reports.last().copied(), Some((tags as u64, tags as u64)), "{eof:?}");
    }
}

/// A binary file with an East Asian code page whose strings look like UTF-8 by accident is read
/// twice. Its last group falls on a progress tick, so the first reading reaches the end of the
/// body at a tick: completion must still come only after the second reading, which polls `cancel`
/// again.
#[test]
fn a_binary_file_read_twice_reports_completion_only_after_its_second_reading() {
    let mut bytes = binary_sentinel();
    let mut groups: Vec<(i16, &[u8])> = vec![(9, b"$DWGCODEPAGE"), (3, b"ANSI_932"), (1, b"\xC3\xB1"), (1, b"\x90\x7D\x96\xCA")];
    // 4096 groups in all, no EOF group: the first reading ends exactly on a tick.
    groups.extend(std::iter::repeat_n((1_i16, b"x".as_slice()), 4096 - groups.len()));
    for (code, value) in groups {
        bytes.extend_from_slice(&code.to_le_bytes());
        bytes.extend_from_slice(value);
        bytes.push(0);
    }
    let polls = Cell::new(0_usize);
    let polls_at_completion = Cell::new(None);
    let cancel = || {
        polls.set(polls.get() + 1);
        false
    };
    let mut reports = Vec::new();
    parse_with_cancel(&bytes, &cancel, &mut |done, total| {
        reports.push((done, total));
        if done == total {
            polls_at_completion.set(Some(polls.get()));
        }
    })
    .unwrap();
    assert_eq!(polls_at_completion.get(), Some(polls.get()), "no check follows the completion report: {reports:?}");
    assert!(polls.get() >= 3, "before the call and at the tick of each reading: {}", polls.get());
}

fn binary_sentinel() -> Vec<u8> {
    b"AutoCAD Binary DXF\r\n\x1a\0".to_vec()
}

/// In a file that is not valid UTF-8 the parser still decodes each line that is valid UTF-8 as UTF-8, so `EOF` followed
/// by the two bytes C2 A0 is `EOF` and a no-break space there, and ends the data: the count must end at the same
/// group, not read on (and not stop earlier).
#[test]
fn the_progress_total_ends_where_the_parser_ends_at_an_eof_with_a_no_break_space_in_a_file_that_is_not_utf8() {
    let mut bytes = b"0\nSECTION\n1\ncaf\xE9\n0\nEOF\xC2\xA0\n".to_vec();
    for _ in 0..8192 {
        bytes.extend_from_slice(b"1\nx\n");
    }
    let tags = parse(&bytes).unwrap().len();
    assert_eq!(tags, 3, "the parser ends at that value");
    let mut reports: Vec<(u64, u64)> = Vec::new();
    parse_with_cancel(&bytes, &|| false, &mut |done, total| reports.push((done, total))).unwrap();
    assert_eq!(reports.last().copied(), Some((tags as u64, tags as u64)), "{reports:?}");
    assert!(reports.iter().all(|&(_, t)| t == tags as u64), "{reports:?}");
}
