use super::{EARLIER_LOG_END, LOG_START, Log, Masks};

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
