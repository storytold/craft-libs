use super::{Issue, LINK_LIMIT, LINK_SUMMARY_CHARS, SIGN_IN, SIGN_IN_LIMIT, TITLE_CHARS, chars, encoded, fence};
use crate::{FILE_LIMIT, Masks, Report};

const PAGE: &str = "https://github.com/storytold/vectorcraft/issues/new";

fn report(description: &str) -> Report {
    let report = Report::new("VectorCraft", "2026-12-30").kind("crash", "It crashed").description(description);
    (0..40).fold(report, |report, n| report.summary(format!("Fact {n:02}"), "a value of some length"))
}

fn issue(description: &str) -> Issue {
    report(description).finish(&Masks::new()).issue(PAGE, true).unwrap()
}

/// The length of the address of GitHub's sign-in page, which escapes the issue's address once more.
fn signed_out(url: &str) -> usize {
    SIGN_IN.len() + encoded(url).len()
}

#[test]
fn a_short_issue_is_whole() {
    let issue = issue("Export hangs\nafter undo");
    assert_eq!(issue.title.as_str(), "Export hangs");
    let body = issue.body.as_str();
    assert!(
        body.contains("Export hangs\nafter undo") && body.contains("Kind: It crashed\nFact 00:") && body.contains("See the attached report file.")
    );
    assert!(issue.url.starts_with(&format!("{PAGE}?title=Export%20hangs&body=")));
    let facts: usize = body.lines().filter(|line| line.starts_with("Fact")).map(|line| chars(line) + 1).sum();
    assert!(facts <= LINK_SUMMARY_CHARS && facts > LINK_SUMMARY_CHARS / 2, "{facts}");
}

#[test]
fn the_issue_puts_the_answers_before_the_summary_facts() {
    let issue = report("Export hangs").answer("Does it happen again?", "Yes").finish(&Masks::new()).issue(PAGE, true).unwrap();
    let body = issue.body.as_str();
    let places = ["Export hangs", "Kind: It crashed", "Does it happen again?: Yes", "Fact 00:", "See the attached report file."];
    let offsets = places.map(|text| body.find(text).unwrap());
    assert!(offsets.is_sorted(), "{body}");
}

#[test]
fn a_long_issue_loses_the_summary_first_and_then_the_description() {
    // Plain letters, which the escaping leaves as they are.
    let words = "y".repeat(3_000);
    let long = issue(&words);
    assert!(long.body.as_str().contains(&words), "the description is whole");
    assert!(long.body.as_str().contains("Kind: It crashed") && !long.body.as_str().contains("Fact 20"));
    // One of these characters takes 9 characters in the address, and 15 when it is escaped twice.
    for text in ["\u{684c}".repeat(5_000), "y".repeat(20_000), " \n`".repeat(4_000)] {
        let long = issue(&text);
        let (once, twice) = (long.url.len(), signed_out(&long.url));
        assert!(once <= LINK_LIMIT && twice <= SIGN_IN_LIMIT, "{once} {twice}");
        assert!(twice > SIGN_IN_LIMIT - 200 || once > LINK_LIMIT - 200, "the room is used: {once} {twice}");
        assert!(long.body.as_str().contains("(cut to fit the address)"));
    }
}

#[test]
fn the_issue_can_point_to_a_report_file_with_a_cut_description() {
    let report = report(&"y".repeat(FILE_LIMIT / 4 + 1)).finish(&Masks::new());
    assert!(report.file_text().as_str().contains("the description is left out"));
    let issue = report.issue(PAGE, true).unwrap();
    assert!(issue.body.as_str().contains("(cut to fit the address)"));
    assert!(issue.body.as_str().contains("See the attached report file."));
}

#[test]
fn a_page_without_room_gives_no_issue() {
    let page = format!("{PAGE}?labels={}", "x".repeat(LINK_LIMIT));
    assert_eq!(report("Export hangs").finish(&Masks::new()).issue(&page, true), None);
}

#[test]
fn an_issue_page_needs_https_and_a_host_without_spaces_or_controls() {
    let report = report("Export hangs").finish(&Masks::new());
    for page in [
        "http://example.org/new",
        "/issues/new",
        "https://",
        "https:///issues/new",
        "https://?labels=bug",
        "https://:443/issues/new",
        "https://example.org/issues/new ",
        "https://example.org/issues/\nnew",
        "https://example.org/#\u{007f}",
    ] {
        assert!(report.issue(page, false).is_none(), "{page:?}");
    }
    assert!(report.issue("https://[::1]:443/new", false).is_some());
}

#[test]
fn the_page_is_measured_as_a_browser_sends_it() {
    let report = report(&"y".repeat(20_000)).finish(&Masks::new());
    let labels = "\u{5d29}\u{6e83}<a>";
    let issue = report.issue(&format!("{PAGE}?labels={labels}&a=%20"), true).unwrap();
    assert!(issue.url.starts_with(&format!("{PAGE}?labels=%E5%B4%A9%E6%BA%83%3Ca%3E&a=%20&title=")), "{}", issue.url);
    assert!(issue.url.is_ascii());
    assert!(issue.url.len() <= LINK_LIMIT && signed_out(&issue.url) <= SIGN_IN_LIMIT);
    // The `xn--` form of a host can be longer than its letters.
    assert_eq!(report.issue("https://b\u{fc}cher.example/new", true), None);
    assert!(report.issue("https://xn--bcher-kva.example/new", true).is_some());
}

#[test]
fn a_pick_matches_the_cut_description_shown_in_the_preview() {
    let report = report(&"Confidential plan ".repeat(1_000));
    let preview = report.finish(&Masks::new()).issue(PAGE, false).unwrap();
    let picked = preview.body.as_str().lines().find(|line| line.starts_with("Confidential")).unwrap();
    assert!(chars(picked) > 1_000);
    let hidden = report.finish(&Masks::new().hide(picked)).issue(PAGE, false).unwrap();
    assert!(!hidden.body.as_str().contains(picked));
    assert!(hidden.body.as_str().starts_with("### What happened\n\n<hidden>"), "{}", hidden.body);
    assert!(hidden.url.len() <= LINK_LIMIT && signed_out(&hidden.url) <= SIGN_IN_LIMIT);
}

#[test]
fn no_line_of_the_summary_ends_its_block() {
    assert_eq!(fence("a ```` b"), "`".repeat(5));
    assert_eq!(fence("a `b`"), "`".repeat(3));
    // An answer is what the person typed, so its backticks stay.
    let report = Report::new("VectorCraft", "2026-12-30").answer("Which program?", "```` x");
    let body = report.finish(&Masks::new()).issue(PAGE, false).unwrap().body;
    assert!(body.as_str().contains("\n`````text\n"), "{body}");
}

#[test]
fn an_empty_description_asks_for_one() {
    let issue = report("  ").finish(&Masks::new().hide("crashed")).issue(PAGE, false).unwrap();
    assert_eq!(issue.title.as_str(), "It <hidden>", "a picked word is hidden in the title too");
    assert!(issue.body.as_str().contains("Write here what you did"));
}

#[test]
fn a_pick_matches_the_cut_title_shown_in_the_preview() {
    let description = "a".repeat(TITLE_CHARS - 8) + " preview continues here";
    let report = report(&description);
    let page = "https://github.com/storytold/vectorcraft/issues/new";
    let preview = report.finish(&Masks::new()).issue(page, false).unwrap();
    assert!(preview.title.as_str().ends_with(" previe\u{2026}"));
    let hidden = report.finish(&Masks::new().hide(preview.title.as_str())).issue(page, false).unwrap();
    assert_eq!(hidden.title.as_str(), "<hidden>");
    assert!(hidden.url.contains("?title=%3Chidden%3E&body="));
    // The words that the title showed are hidden in the description too.
    let covered = "a".repeat(TITLE_CHARS - 8);
    assert!(hidden.body.as_str().starts_with("### What happened\n\n<hidden>w continues here\n"), "{}", hidden.body);
    assert!(!hidden.url.contains(&covered) && !hidden.url.contains("previe"), "{}", hidden.url);
    let copied = report.finish(&Masks::new().hide(preview.title.as_str())).copy_text();
    assert!(copied.as_str().contains("\n<hidden>w continues here\n") && !copied.as_str().contains(&covered), "{copied}");
}

#[test]
fn a_picked_end_of_a_cut_title_hides_its_words_and_no_others() {
    let words = "b".repeat(TITLE_CHARS - 9);
    let report = report(&format!("{words} an xylophone, an ax\nx an ellipsis\u{2026} ax\u{2026}"));
    let title = |masks: &Masks| report.finish(masks).issue_title.as_str().to_owned();
    let description = |masks: &Masks| report.finish(masks).description.as_str().to_owned();
    assert_eq!(title(&Masks::new()), format!("{words} an xylo\u{2026}"));
    let masks = Masks::new().hide("xylo\u{2026}");
    // The mark has no room in the title.
    assert_eq!(title(&masks), format!("{words} an \u{2026}"));
    assert_eq!(description(&masks), format!("{words} an <hidden>phone, an ax\nx an ellipsis\u{2026} ax\u{2026}"));
    // The title that this left ends in an ellipsis again, and a pick of it counts too.
    let shown = title(&masks);
    let masks = masks.hide(&shown);
    assert_eq!(title(&masks), "<hidden>");
    assert_eq!(description(&masks), "<hidden> <hidden>phone, an ax\nx an ellipsis\u{2026} ax\u{2026}");
    // Few characters: only where the text goes on in the same way.
    let words = "b".repeat(TITLE_CHARS - 6);
    let report = self::report(&format!("{words} an xylophone, an ax"));
    let hidden = report.finish(&Masks::new().hide("x\u{2026}"));
    assert_eq!(hidden.issue_title.as_str(), format!("{words} an \u{2026}"));
    assert_eq!(hidden.description.as_str(), format!("{words} an <hidden>ylophone, an ax"));
    // The ellipsis alone stands for nothing, and one that the person typed is a character.
    let typed = self::report("wait\u{2026} then wait");
    assert_eq!(typed.finish(&Masks::new().hide("\u{2026}")).description.as_str(), "wait\u{2026} then wait");
    assert_eq!(typed.finish(&Masks::new().hide("wait\u{2026}")).description.as_str(), "<hidden> then wait");
}

#[test]
fn picks_of_cut_texts_work_one_after_the_other() {
    let plan = "Confidential plan ".repeat(6);
    let report = report(&plan).summary("Last error", format!("{plan}{}", "secret ".repeat(60)));
    let first = report.finish(&Masks::new());
    let masks = Masks::new().hide(first.issue_title.as_str());
    let second = report.finish(&masks);
    assert_eq!(second.issue_title.as_str(), "<hidden>");
    let line = second.summary.last().unwrap().as_str().to_owned();
    assert!(line.ends_with('\u{2026}') && line.contains("secret"), "{line}");
    // The person picks what the line shows now, which is not what it showed first.
    let tail: String = line.chars().skip(chars(&line) - 30).collect();
    let third = report.finish(&masks.hide(&tail));
    assert!(third.summary.last().unwrap().as_str().ends_with("<hidden>"), "{}", third.summary.last().unwrap());
    assert_eq!(third.issue_title.as_str(), "<hidden>");
    // A later pick of a word in the title does not bring the rest of the title back.
    let title = report.finish(&Masks::new().hide(first.issue_title.as_str()).hide("plan"));
    assert_eq!(title.issue_title.as_str(), "<hidden>");
    assert_eq!(title.description.as_str(), "<hidden>ntial <hidden>");
}

#[test]
fn a_pick_matches_the_joined_title_shown_in_the_preview() {
    let report = Report::new("VectorCraft", "2026-12-30").kind("crash", "It crashed\nwhile drawing");
    let page = "https://github.com/storytold/vectorcraft/issues/new";
    let preview = report.finish(&Masks::new()).issue(page, false).unwrap();
    assert_eq!(preview.title.as_str(), "It crashed while drawing");
    let hidden = report.finish(&Masks::new().hide(preview.title.as_str())).issue(page, false).unwrap();
    assert_eq!(hidden.title.as_str(), "<hidden>");
}

#[test]
fn issue_fields_go_before_the_page_fragment() {
    let root = "https://github.com/storytold/vectorcraft/issues/new";
    let report = report("It failed").finish(&Masks::new());
    for (suffix, query) in [("#form?tab=1", "?"), ("?labels=bug#form", "?labels=bug&")] {
        let page = format!("{root}{suffix}");
        let issue = report.issue(&page, false).unwrap();
        let (before, fragment) = issue.url.split_once('#').unwrap();
        assert!(before.starts_with(&format!("{root}{query}title=It%20failed&body=")));
        assert_eq!(Some(fragment), suffix.split_once('#').map(|(_, fragment)| fragment));
    }
}
