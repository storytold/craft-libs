use super::{EARLIER_LOG_END, LOG_END, LOG_START, Log, Masks};

fn shown(log: &Log, limit: usize) -> String {
    log.finish(&Masks::new()).within(limit).as_str().to_owned()
}

fn line(n: usize) -> String {
    format!("line {n:06} with some words\n")
}

#[test]
fn a_long_log_keeps_its_start_and_its_end_in_whole_lines() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("app.log");
    let lines = 2 * (LOG_START + EARLIER_LOG_END) / line(0).len();
    let text: String = (0..lines).map(line).collect();
    std::fs::write(&path, &text).unwrap();
    let log = Log::read_earlier(&path).unwrap();
    assert!(log.start.len() <= LOG_START && log.end.len() <= EARLIER_LOG_END);
    assert!(log.start.starts_with(&line(0)) && log.end.ends_with(&line(lines - 1)));
    assert!(log.start.lines().chain(log.end.lines()).all(|l| l.len() + 1 == line(0).len()), "no line is cut");
    assert_eq!(log.left_out as usize, text.len() - log.start.len() - log.end.len());
    assert!(shown(&log, usize::MAX).contains("KB of the log are left out here"));
}

#[test]
fn a_cut_between_two_lines_keeps_the_line_after_it() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("app.log");
    let first = "x".repeat(LOG_START) + "\n";
    let second = "y".repeat(EARLIER_LOG_END - 1) + "\n";
    std::fs::write(&path, format!("{first}{second}")).unwrap();
    let log = Log::read_earlier(&path).unwrap();
    assert_eq!(log.end, second);
    assert_eq!(log.start, "", "the first line does not fit whole");
}

#[test]
fn a_record_that_ends_at_the_head_cut_stays() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("app.log");
    let first = "2026-12-30T10:00:00.000Z first\n";
    let head = format!("{first}{}\n", "x".repeat(LOG_START - first.len() - 1));
    let body = "y".repeat(EARLIER_LOG_END);
    std::fs::write(&path, format!("{head}2026-12-30T10:01:00.000Z {body}\n2026-12-30T10:02:00.000Z last\n")).unwrap();
    let log = Log::read_earlier(&path).unwrap();
    assert_eq!(log.start, head);
    assert_eq!(log.end, "2026-12-30T10:02:00.000Z last\n");
}

#[test]
fn log_bytes_left_out_are_counted_before_utf8_replacement() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("app.log");
    let mut text = b"head \xff\n".to_vec();
    text.extend(std::iter::repeat_n(b'x', LOG_START + EARLIER_LOG_END));
    text.extend_from_slice(b"\ntail \xff\n");
    std::fs::write(&path, &text).unwrap();
    let log = Log::read_earlier(&path).unwrap();
    assert_eq!(log.start, "head \u{fffd}\n");
    assert_eq!(log.end, "tail \u{fffd}\n");
    assert_eq!(log.left_out as usize, LOG_START + EARLIER_LOG_END + 1);
}

#[test]
fn a_record_that_the_cut_divides_is_left_out() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("app.log");
    let date = "2026-12-30T10:00:00.000Z";
    // One record whose quoted value has many lines, among them the two cuts.
    let name = "2026-Q4 Client Plan\n".repeat((LOG_START + EARLIER_LOG_END) / 10);
    for preamble in ["", "starting logger\n"] {
        std::fs::write(&path, format!("{preamble}{date} start\n{date} name \"{name}\"\n{date} end\n")).unwrap();
        let log = Log::read_earlier(&path).unwrap();
        assert_eq!(log.start, format!("{preamble}{date} start\n"));
        assert_eq!(log.end, format!("{date} end\n"));
        let shown = shown(&log, usize::MAX);
        assert!(!shown.contains("Client Plan"));
        assert!(shown.contains(" start\n") && shown.contains(" end\n"), "{shown}");
    }
}

#[test]
fn the_name_of_a_log_has_a_limit() {
    let log = Log::from_text(&"n".repeat(5_000), "a line");
    assert!(shown(&log, 4_096).len() < 400);
}

#[test]
fn a_short_log_is_whole_and_a_missing_one_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("app.log");
    std::fs::write(&path, "one\ntwo\n").unwrap();
    assert_eq!(shown(&Log::read(&path).unwrap(), usize::MAX), "\n== app.log ==\none\ntwo\n");
    assert!(Log::read(&folder.path().join("missing.log")).is_err());
}

#[test]
fn a_text_log_keeps_input_beyond_the_file_read_limits() {
    let text = "x".repeat(LOG_START + LOG_END + 1);
    let log = Log::from_text("app.log", &text);
    assert!(log.start == text);
    assert!(log.end.is_empty());
    assert_eq!(log.left_out, 0);
}

#[test]
fn equal_lines_become_one_with_their_number() {
    let text = "2026-12-30T10:00:01.000Z WARN slow\n2026-12-30T10:00:02.000Z WARN slow\n2026-12-30T10:00:03.000Z WARN slow\n\
                2026-12-30T10:00:04.000Z INFO done\n2026-12-30T10:00:05.000Z WARN slow\n";
    let shown = shown(&Log::from_text("app.log", text), usize::MAX);
    assert_eq!(shown.matches("WARN slow").count(), 2, "{shown}");
    assert!(shown.contains("(the same line 2 more times, last at 2026-12-30T10:00:03.000Z)"), "{shown}");
}

#[test]
fn a_log_without_room_loses_its_middle() {
    let text: String = (0..200).map(line).collect();
    let limit = text.len() / 2;
    let shown = shown(&Log::from_text("app.log", &text), limit);
    assert!(shown.len() <= limit);
    assert!(shown.contains(&line(0)) && shown.contains(&line(199)) && !shown.contains(&line(100)), "{shown}");
}

#[test]
fn a_log_cut_keeps_whole_records_at_both_ends() {
    let records: Vec<_> = (0..6).map(|n| format!("2026-12-30T10:00:0{n}.000Z row {n}\nfirst detail for {n}\nsecond detail for {n}\n")).collect();
    let text = records.concat();
    let limit = "\n== app.log ==\n".len() + 80 + text.len() / 2;
    let shown = shown(&Log::from_text("app.log", &text), limit);
    assert!(shown.len() <= limit);
    for (n, record) in records.iter().enumerate() {
        let kept = n == 0 || n >= 4;
        assert_eq!(shown.contains(record), kept, "{shown}");
        for line in record.lines() {
            assert_eq!(shown.contains(line), kept, "{shown}");
        }
    }
}

#[test]
fn a_record_too_large_to_fit_is_cut_at_whole_lines() {
    let text = format!("2026-12-30T10:00:00.000Z start\n{}", (0..200).map(line).collect::<String>());
    let limit = text.len() / 2;
    let shown = shown(&Log::from_text("app.log", &text), limit);
    assert!(shown.len() <= limit);
    assert!(shown.contains("2026-12-30T10:00:00.000Z start\n") && shown.contains(&line(199)) && !shown.contains(&line(100)), "{shown}");
}
