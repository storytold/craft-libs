use super::{COPY_ENTRY_CHARS, COPY_LIMIT, FILE_LIMIT, HEADING_CHARS, Log, Masks, Report, SUMMARY_CHARS, SUMMARY_LINES, Section, Shape, chars};

fn report() -> Report {
    Report::new("VectorCraft", "2026-12-30 14:03")
        .kind("crash", "It crashed")
        .answer("Does it happen again?", "Yes")
        .description("It closed")
        .summary("Version", "0.28.0")
}

fn copied(report: &Report) -> String {
    report.finish(&Masks::new()).copy_text().as_str().to_owned()
}

#[test]
fn a_long_multiline_heading_fits_with_the_summary() {
    let when = "date\r\ntime\n".to_owned() + &"\u{00e9}".repeat(SUMMARY_CHARS);
    let report = Report::new("Vector\nCraft", when);
    let report = (0..SUMMARY_LINES).fold(report, |report, n| report.summary(format!("Fact {n}"), "word".repeat(100)));
    let report = report.finish(&Masks::new());
    for text in [report.copy_text(), report.file_text()] {
        let heading = text.as_str().lines().next().unwrap();
        assert!(heading.starts_with("Vector Craft problem report, date time "));
        assert!(chars(heading) <= HEADING_CHARS);
        assert!(text.as_str().lines().count() <= SUMMARY_LINES);
        assert!(chars(text.as_str()) <= SUMMARY_CHARS);
        assert!(text.as_str().contains("Fact 0:"));
    }
}

#[test]
fn empty_histories_and_entry_lists_write_nothing() {
    let report = report()
        .section(Section::new("empty", "Empty section").history("Empty history", []).entries("Empty entries", []))
        .section(Section::new("facts", "Facts").fact("Files", "3").history("No history", []).entries("No entries", []));
    let report = report.finish(&Masks::new());
    for text in [report.copy_text(), report.file_text()] {
        let text = text.as_str();
        assert!(text.contains("== Facts ==\nFiles: 3\n"), "{text}");
        for absent in ["Empty section", "Empty history", "Empty entries", "No history", "No entries"] {
            assert!(!text.contains(absent), "{text}");
        }
    }
}

fn histories(lines: usize) -> Report {
    let row = |at: usize, name: &str| (at as u64, format!("{name} {at:05} {}", "x".repeat(60)));
    report()
        .section(Section::new("actions", "Last actions").fact("Files", "3").history("Commands", (0..lines).step_by(2).map(|n| row(n, "command"))))
        .section(Section::new("speed", "Performance").history("Frames", (1..lines).step_by(2).rev().map(|n| row(n, "frame"))))
}

#[test]
fn the_summary_comes_first_and_stays_short() {
    let text = copied(&report().section(Section::new("a", "Graphics").fact("Adapter", "")));
    let places = ["Kind: It crashed", "Does it happen again?: Yes", "Version: 0.28.0", "It closed", "== Graphics ==\nAdapter: not known"]
        .map(|s| text.find(s));
    assert!(places.iter().all(Option::is_some) && places.is_sorted(), "{text}");

    let many = (0..100).fold(report(), |report, n| report.summary(format!("Fact {n}"), "word\n".repeat(200)));
    let text = many.finish(&Masks::new()).copy_text();
    let (summary, _) = text.as_str().split_once("\n== What happened ==").unwrap();
    assert!(summary.lines().count() <= SUMMARY_LINES && chars(summary) <= SUMMARY_CHARS, "{summary}");
    assert!(summary.contains("more lines of the summary are left out"));
}

#[test]
fn ticks_and_kinds_decide_what_is_in_the_text() {
    let mut report = report()
        .section(Section::new("fonts", "Font names").unticked().fact("Font", "one"))
        .section(Section::new("pen", "Pen").for_kinds(&["pen"]).fact("Pen", "two"))
        .section(Section::new("memory", "Memory").fact("Free", "three").fact_for_kinds(&["crash"], "Limit", "four").fact_for_kinds(
            &["pen"],
            "Tilt",
            "five",
        ));
    let text = copied(&report);
    assert!(["one", "two", "five"].iter().all(|s| !text.contains(s)), "{text}");
    assert!(["three", "four"].iter().all(|s| text.contains(s)), "{text}");
    for section in report.sections_mut() {
        section.set_ticked(section.id() == "fonts");
    }
    let text = copied(&report);
    assert!(text.contains("one") && !text.contains("three"), "{text}");
}

#[test]
fn a_long_text_loses_the_oldest_lines_of_all_histories() {
    let report = histories(2_000).finish(&Masks::new());
    let text = report.copy_text();
    let text = text.as_str();
    assert!(chars(text) <= COPY_LIMIT);
    let kept = |name: &str| text.lines().filter_map(|l| l.strip_prefix(name)?.get(1..6)?.parse::<usize>().ok()).min().unwrap();
    assert_eq!(kept("command").abs_diff(kept("frame")), 1, "both histories go back to the same time");
    assert!(text.contains("command 01998") && text.contains("frame 01999") && text.contains("Files: 3"));
    assert_eq!(text.matches("older lines are left out").count(), 2);
    let file = report.file_text();
    assert!(file.as_str().contains("command 00000") && file.as_str().contains("frame 00001"), "the file has room for all of them");
}

#[test]
fn copy_has_the_newest_entry_only_and_the_file_has_all() {
    let long = format!("newest {}", "y".repeat(2 * COPY_ENTRY_CHARS));
    let report =
        report().section(Section::new("errors", "Errors").entries("Crashes", [(2, long.clone()), (1, "older".to_owned())])).finish(&Masks::new());
    let copy = report.copy_text();
    assert!(copy.as_str().contains("newest") && !copy.as_str().contains("older\n") && !copy.as_str().contains(&long));
    assert!(copy.as_str().contains("The copy leaves out the rest of this entry."));
    assert!(copy.as_str().contains("The copy leaves out 1 older entry."));
    let file = report.file_text();
    assert!(file.as_str().contains(&long) && file.as_str().contains("older\n"));
}

#[test]
fn a_history_that_fits_keeps_every_line() {
    let report = histories(14).finish(&Masks::new());
    let copy = report.copy_text();
    let limit = chars(copy.as_str());
    let at_limit = report.compose(Shape { limit, size: chars, short: true });
    assert_eq!(at_limit, copy);

    let just_over = report.compose(Shape { limit: limit - 1, size: chars, short: true });
    assert!(chars(just_over.as_str()) < limit);
    assert!(just_over.as_str().contains("(1 older lines are left out)"));
    assert!(!just_over.as_str().contains("command 00000"));
    assert!(just_over.as_str().contains("frame 00001") && just_over.as_str().contains("command 00002"));
}

#[test]
fn a_huge_description_or_section_leaves_the_text_within_its_limit() {
    let huge = "\u{1f600}".repeat(2 * COPY_LIMIT);
    let text = copied(&report().description(huge.clone()).section(Section::new("a", "Graphics").fact("Adapter", "Example")));
    assert!(chars(&text) <= COPY_LIMIT && text.contains("description is left out") && text.contains("Adapter: Example"));
    let text = copied(&report().section(Section::new("a", "Graphics").fact("One", "1").fact("Two", huge)));
    assert!(chars(&text) <= COPY_LIMIT && text.contains("One: 1") && text.ends_with("the report is too long.)\n"));
}

#[test]
fn a_report_file_stays_within_its_limit() {
    let line = |n: usize| format!("{n} {}\n", "z".repeat(100));
    let log: String = (0..30_000).map(line).collect();
    let file = report().log(Log::from_text("now.log", &log)).log(Log::from_text("before.log", &log)).finish(&Masks::new()).file_text();
    let text = file.as_str();
    assert!(text.len() <= FILE_LIMIT);
    let (now, before) = text.split_once("== before.log ==").unwrap();
    assert!(!now.contains("left out") && before.contains("left out"), "this run's log has the room first");
    assert!(before.contains(&line(0)) && before.ends_with(&line(29_999)));
    assert!(!copied(&report().log(Log::from_text("now.log", "a line"))).contains("a line"), "the text for Copy has no log");
}

#[test]
fn history_of_one_moment_loses_only_what_does_not_fit() {
    let lines = (0..3_000).map(|n| (7, format!("line {n:04} of the messages")));
    let text = report().section(Section::new("m", "Messages").history("Last messages", lines)).finish(&Masks::new()).copy_text();
    assert!(text.as_str().contains("line 2999") && !text.as_str().contains("line 0000"));
    assert!(chars(text.as_str()) > COPY_LIMIT / 2, "the room is used");
}

#[test]
fn a_name_with_two_spaces_is_hidden_in_the_summary() {
    let finished = report().summary("Printer", "Harbor  Hotel\nready").finish(&Masks::new().name("Harbor  Hotel"));
    let text = finished.copy_text();
    assert!(!text.as_str().contains("Hotel") && text.as_str().contains("Printer: <name> ready"), "{text}");
}

#[test]
fn logs_without_room_are_named_in_the_file() {
    let entries = (0..50).map(|n| (n, "w\n".repeat(50_000)));
    let full = report().section(Section::new("errors", "Errors").entries("Crashes", entries));
    let file = full.log(Log::from_text("now.log", "a line")).log(Log::from_text("before.log", "a line")).finish(&Masks::new()).file_text();
    assert!(file.as_str().len() <= FILE_LIMIT);
    assert!(file.as_str().ends_with("(2 logs are left out: the report is too long)\n"));
}

#[test]
fn a_value_cannot_look_like_another_fact() {
    let text = copied(&report().section(Section::new("a", "Graphics").fact("Adapter", "one\nDriver: two")));
    assert!(!text.contains("\nDriver: two"), "{text}");
}

#[test]
fn picks_from_joined_and_indented_lines_hide_the_shown_text() {
    let report = report().answer("Which action?", "First  \nSecond").summary("Last error", "Third  \nFourth").section(
        Section::new("details", "Details")
            .fact("Adapter", "First detail\nSecond detail")
            .history("Events", [(1, "First event\nSecond event".to_owned())]),
    );
    let picks = ["First Second", "Third Fourth", "First detail\n    Second detail", "First event\n    Second event"];
    let original = report.finish(&Masks::new()).copy_text();
    for pick in picks {
        assert!(original.as_str().contains(pick));
    }
    let masks = picks.into_iter().fold(Masks::new(), Masks::hide);
    let finished = report.finish(&masks);
    for text in [finished.copy_text(), finished.file_text()] {
        assert!(text.as_str().contains("Which action?: <hidden>"));
        assert!(text.as_str().contains("Last error: <hidden>"));
        assert!(text.as_str().contains("Adapter: <hidden>\n    <hidden>"));
        assert!(text.as_str().contains("Events:\n<hidden>\n    <hidden>"));
        assert!(text.masked().iter().any(|range| text.as_str().get(range.clone()) == Some("<hidden>")));
    }
}

#[test]
fn a_pick_of_a_cut_line_hides_its_words_in_every_text() {
    let value = format!("{} Quorra", "word ".repeat(100));
    let secret = "Zyxel plan ".repeat(40);
    let report = report()
        .description("A crash")
        .summary("Last error", secret.clone())
        .section(Section::new("details", "Details").fact("Other", value).fact("Last error", secret.clone()))
        .log(Log::from_text(
            &format!("{}.log", "Harbor view ".repeat(12)),
            &format!("Last error: {secret}\nHarbor view {}", "Harbor view ".repeat(12)),
        ));
    let shown = report.finish(&Masks::new());
    let text = shown.file_text();
    let line = text.as_str().lines().find(|line| line.starts_with("Last error") && line.ends_with('\u{2026}')).unwrap();
    let name = text.as_str().lines().find(|line| line.starts_with("== Harbor view")).unwrap().trim_matches(['=', ' ']);
    assert!(name.ends_with('\u{2026}'), "{name}");
    let words = |picked: &str| picked.trim_end_matches('\u{2026}').trim_end().to_owned();
    let hidden = report.finish(&Masks::new().hide(line).hide(name)).file_text();
    for picked in [line, name] {
        assert!(text.as_str().matches(&words(picked)).count() >= 2, "{picked}");
        assert!(!hidden.as_str().contains(&words(picked)), "{picked}");
    }
    assert!(hidden.as_str().contains("\n== Summary ==\n") && hidden.as_str().contains("\n== <hidden> ==\n"), "{hidden}");
}

/// A marked name in every place where a name can stand must not reach any text.
#[test]
fn a_private_name_reaches_no_text() {
    const NAME: &str = "Zyxel Quorra";
    let masks = Masks::new().home(format!("/home/{NAME}")).name(NAME);
    let report = report()
        .answer("Which program made the file?", NAME)
        .description(format!("{NAME}\nI opened /srv/{NAME}/a.ai"))
        .summary("Last error", format!("cannot read /home/{NAME}/x"))
        .section(
            Section::new("a", "Graphics")
                .fact(NAME, format!("printer {NAME}"))
                .history("Messages", [(1, format!("layer {NAME} is locked"))])
                .entries("Crashes", [(1, format!("font {NAME}"))]),
        )
        .log(Log::from_text(&format!("{NAME}.log"), &format!("command {NAME}\nfile:///home/Zyxel%20Quorra/a.ai")));
    let finished = report.finish(&masks);
    let issue = finished.issue("https://github.com/storytold/vectorcraft/issues/new", false).unwrap();
    for text in [finished.copy_text().as_str(), finished.file_text().as_str(), issue.title.as_str(), issue.body.as_str(), &issue.url] {
        assert!(!text.contains("Zyxel") && !text.contains("Quorra"), "{text}");
    }
    // Hidden by the person: also in the words of the app.
    let hidden = report.finish(&Masks::new().hide("Graphics")).copy_text();
    assert!(!hidden.as_str().contains("Graphics"));
}

#[cfg(feature = "diagnostics")]
#[test]
fn the_computer_section_takes_the_snapshot() {
    let mut runtime = craft_platform::diagnostics::RuntimeDiagnostics::default();
    runtime.graphics_adapter = Some("Example GPU".into());
    if let Some(system) = craft_platform::diagnostics::collect(runtime) {
        let text = copied(&report().section(Section::computer(&system)));
        assert!(text.contains("Graphics adapter: Example GPU") && text.contains("System: "), "{text}");
    }
}
