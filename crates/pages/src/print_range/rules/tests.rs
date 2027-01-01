use super::{AbsoluteMarker, PageGroup, PageNames, PageResolver, RangeError, RangeRules, Subset, format_range, select_pages_with};
use crate::print_range::{MAX_SELECTED, select_pages};
use craft_ui::testing::trial;

fn group(name: &str, first: usize, numbers: &[&str]) -> PageGroup {
    PageGroup { name: name.to_string(), first, numbers: numbers.iter().map(|n| n.to_string()).collect() }
}

/// Rules a page-layout app uses: `+n` positions, names without case, each page once, backwards
/// ranges refused, a shared label at a range's end after the start.
fn layout_rules() -> RangeRules {
    RangeRules {
        absolute: AbsoluteMarker::Plus,
        ignore_case: true,
        end_after_start: true,
        each_page_once: true,
        refuse_backwards: true,
        ..RangeRules::default()
    }
}

/// A 12-page book: roman front matter; a body whose prefix "Body:" isn't shown in its labels; an
/// appendix whose labels show its prefix with a dash; an index whose labels repeat the body's.
fn book() -> (Vec<String>, Vec<PageGroup>) {
    let labels = ["i", "ii", "iii", "1", "2", "3", "4", "A-1", "A-2", "A-3", "1", "2"].map(str::to_owned).to_vec();
    let groups = vec![
        group("Front", 0, &["i", "ii", "iii"]),
        group("Body:", 3, &["1", "2", "3", "4"]),
        group("A", 7, &["1", "2", "3"]),
        group("Index", 10, &["1", "2"]),
    ];
    (labels, groups)
}

#[trial]
fn groups_labels_and_positions_resolve_by_precedence() {
    let (labels, groups) = book();
    let names = PageNames { labels: &labels, groups: &groups };
    let book = PageResolver::new(12, names, layout_rules());
    let pick = |r: &str| book.select(Some(r), Subset::All, false).unwrap();
    // A decimal is a label first, a position where no page has that label; `+n` is always a position.
    assert_eq!(pick("4"), [6]);
    assert_eq!(pick("+4"), [3]);
    assert_eq!(select_pages_with(12, Some("4"), PageNames::default(), &layout_rules(), Subset::All, false).unwrap(), [3]);
    // A page in a group, whether or not its labels show the group's name, without case.
    assert_eq!(pick("Body:2"), [4]);
    assert_eq!(pick("body:2"), pick("BODY:2"));
    assert_eq!(pick("Index:2"), [11]);
    // A shared label names its first page; at a range's end, its first page at or after the start.
    assert_eq!(pick("2"), [4]);
    assert_eq!(pick("Index:1-2"), [10, 11]);
    assert_eq!(pick("III-1"), [2, 3]);
    // A whole group, with or without its separator.
    assert_eq!(pick("Front"), [0, 1, 2]);
    assert_eq!(pick("front:"), [0, 1, 2]);
    assert_eq!(pick("Front-Body"), (0..=6).collect::<Vec<_>>());
    assert_eq!(book.reference("Body").unwrap(), 3..=6);
    // An open end stops at the group's end after a page in a group, else at the document's end.
    assert_eq!(pick("Body:3-"), [5, 6]);
    assert_eq!(pick("3-"), (5..12).collect::<Vec<_>>());
    assert_eq!(pick("-ii"), [0, 1]);
    // Labels with dashes, whole and as range ends; group pages as range ends.
    assert_eq!(pick("A-2"), [8]);
    assert_eq!(pick("A-1-A-3"), [7, 8, 9]);
    assert_eq!(pick("A:2-a:3"), [8, 9]);
    // Each page once, in the order first named.
    let named = pick("Body:2, 1-, i");
    assert_eq!(named.first(), Some(&4));
    assert_eq!(named.len(), 10, "{named:?}");
    assert!(!named.contains(&1), "{named:?}");
    // Without case, a final sigma matches a sigma.
    let greek = ["ΟΔΟΣ".to_string()];
    let greek = PageNames { labels: &greek, groups: &[] };
    assert_eq!(select_pages_with(1, Some("οδοσ"), greek, &layout_rules(), Subset::All, false).unwrap(), [0]);
    // `,` and `;` separate parts, so as a group separator they name no group page, in either entry point.
    let comma = PageResolver::new(12, names, RangeRules { group_separator: ',', ..layout_rules() });
    assert!(comma.reference("Front,ii").is_err());
    assert_eq!(comma.select(Some("Front,ii"), Subset::All, false).unwrap(), [0, 1, 2]);
    let trailing = [group("Body,", 0, &["1", "2"])];
    let trailing = PageNames { labels: &[], groups: &trailing };
    assert_eq!(
        select_pages_with(2, Some("body"), trailing, &RangeRules { group_separator: ',', ..layout_rules() }, Subset::All, false).unwrap(),
        [0, 1]
    );
    // The default rules keep `(n)` as the marker, exact case and repeats.
    let exact = PageResolver::new(12, names, RangeRules::default());
    assert_eq!(exact.select(Some("(4), 4, 4"), Subset::All, false).unwrap(), [3, 6, 6]);
    assert!(exact.select(Some("+4"), Subset::All, false).is_err());
    assert!(exact.select(Some("body:2"), Subset::All, false).is_err());
}

#[trial]
fn backwards_unknown_and_out_of_range_parts_are_errors() {
    let (labels, groups) = book();
    let names = PageNames { labels: &labels, groups: &groups };
    let book = PageResolver::new(12, names, layout_rules());
    let pick = |r: &str| book.select(Some(r), Subset::All, false);
    assert_eq!(pick("+5-+3"), Err(RangeError::Backwards("+5-+3".into())));
    assert_eq!(pick("Index:1 - Body:1"), Err(RangeError::Backwards("Index:1 - Body:1".into())));
    assert_eq!(pick("Nope"), Err(RangeError::NotAPage("Nope".into())));
    // No split resolves: the leftmost split's error.
    assert_eq!(pick("Nope-3"), Err(RangeError::NotAPage("Nope".into())));
    assert_eq!(pick("+13"), Err(RangeError::OutOfRange(13, 12)));
    assert_eq!(pick("Body:9"), Err(RangeError::NotAPage("Body:9".into())));
    // Without the refusal a backwards range lists its pages in reverse, as `select_pages` does.
    let reversing = RangeRules { refuse_backwards: false, ..layout_rules() };
    assert_eq!(select_pages_with(12, Some("+5-+3"), names, &reversing, Subset::All, false).unwrap(), [4, 3, 2]);
    assert_eq!(select_pages(12, Some("5-3"), &[], Subset::All, false).unwrap(), [4, 3, 2]);
}

/// Formatting and reading back gives the sorted, deduplicated pages, over many group layouts,
/// with labels that repeat across groups, show their group's name or are missing.
#[trial]
fn format_reads_back_as_the_sorted_pages() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let names = ["", "A", "a", "B", "Part-1", "x:"];
    let numerals = ["1", "2", "3", "i", "ii", "iii", "iv", "1-2", "+1"];
    for _ in 0..300 {
        let count = 1 + next(30);
        let (mut labels, mut groups, mut first) = (Vec::new(), Vec::new(), 0);
        while first < count {
            let len = (1 + next(6)).min(count - first);
            let name = names[next(names.len())];
            let numbers: Vec<String> = (0..len).map(|_| numerals[next(numerals.len())].to_string()).collect();
            for n in &numbers {
                labels.push(match next(4) {
                    0 => n.clone(),
                    1 => format!("{}{n}", name.trim_end_matches(':')),
                    2 => format!("{name}-{n}"),
                    _ => String::new(),
                });
            }
            groups.push(PageGroup { name: name.to_string(), first, numbers });
            first += len;
        }
        if next(3) == 0 {
            labels.truncate(next(count));
        }
        let pages: Vec<usize> = (0..next(2 * count) + 1).map(|_| next(count)).collect();
        let mut expected = pages.clone();
        expected.sort_unstable();
        expected.dedup();
        let names = PageNames { labels: &labels, groups: &groups };
        for rules in [RangeRules::default(), layout_rules(), RangeRules { ignore_case: true, ..RangeRules::default() }] {
            let text = format_range(count, &pages, names, &rules);
            let back = select_pages_with(count, Some(&text), names, &rules, Subset::All, false);
            assert_eq!(back.as_deref(), Ok(&expected[..]), "{text:?} from {pages:?} with {labels:?} {groups:?} {rules:?}");
        }
    }
    // Without labels, positions; runs of labels break where a group starts.
    assert_eq!(format_range(9, &[4, 0, 1, 2, 2], PageNames::default(), &RangeRules::default()), "1-3, 5");
    let (labels, groups) = book();
    let book = PageNames { labels: &labels, groups: &groups };
    assert_eq!(format_range(12, &[1, 2, 3, 4], book, &layout_rules()), "ii-iii, 1-2");
}

/// Hostile ranges are refused or read without blowing up: numbers too large, zero, bare dashes,
/// many overlapping ranges over many pages, group names with dashes, long dash-heavy parts.
#[trial]
fn hostile_ranges_stay_bounded() {
    let (labels, groups) = book();
    let names = PageNames { labels: &labels, groups: &groups };
    let rules = layout_rules();
    let pick = |r: &str| select_pages_with(12, Some(r), names, &rules, Subset::All, false);
    for bad in ["99999999999999999999999", "+99999999999999999999999", "+0", "0", "(0)"] {
        assert!(matches!(pick(bad), Err(RangeError::BadNumber(_) | RangeError::NotAPage(_))), "{bad}");
    }
    assert_eq!(pick("-").unwrap().len(), 12);
    assert!(pick("--,,-").is_err());
    assert_eq!(select_pages_with(0, Some("-"), names, &rules, Subset::All, false), Err(RangeError::NoPages));
    // Each page once: 10,000 overlapping ranges over 100,000 pages list each page once. In print
    // order the repeats hit the limit.
    let many = vec!["-"; 10_000].join(",");
    assert_eq!(select_pages_with(100_000, Some(&many), names, &rules, Subset::All, false).unwrap().len(), 100_000);
    let repeats = RangeRules { each_page_once: false, ..layout_rules() };
    let e = select_pages_with(100_000, Some(&many), names, &repeats, Subset::All, false).unwrap_err();
    assert_eq!(e, RangeError::TooManySelected(MAX_SELECTED));
    let backwards = (0..10_000).map(|i| format!("+{}-+1", 100_000 - i)).collect::<Vec<_>>().join(",");
    let reversing = RangeRules { refuse_backwards: false, ..layout_rules() };
    let listed = select_pages_with(100_000, Some(&backwards), names, &reversing, Subset::All, false).unwrap();
    assert_eq!(listed.len(), 100_000);
    assert_eq!(listed.first(), Some(&99_999));
    // A group name with dashes, as a page and as a range's ends.
    let dashed = [group("Part-A", 0, &["1", "2", "3", "4"])];
    let dashed = PageNames { labels: &[], groups: &dashed };
    assert_eq!(select_pages_with(4, Some("Part-A:2-Part-A:4"), dashed, &rules, Subset::All, false).unwrap(), [1, 2, 3]);
    assert_eq!(select_pages_with(4, Some("part-a"), dashed, &rules, Subset::All, false).unwrap(), [0, 1, 2, 3]);
    // Long dash-heavy parts among many names: no split hashes or folds a side longer than any name.
    let many_labels: Vec<String> = (0..50_000).map(|i| format!("A-{i}")).collect();
    let many_groups: Vec<PageGroup> = (0..1_000).map(|i| group(&format!("G-{i}"), i * 50, &["1", "2"])).collect();
    let crowded = PageNames { labels: &many_labels, groups: &many_groups };
    let long = [
        format!("{}A-3", "-".repeat(200_000)),
        format!("{}G-3:1", "-:".repeat(100_000)),
        format!("{}{})", "-(1".repeat(50_000), " ".repeat(50_000)),
        format!("{}{}", "-+1".repeat(50_000), "1".repeat(50_000)),
        // A digit run before many dashes is read once, not at every split.
        format!("({}{}!", "1".repeat(50_000), "-x)".repeat(50_000)),
        format!("{}{}", "1".repeat(50_000), "-x".repeat(50_000)),
        format!("+{}{}", "1".repeat(50_000), "-x".repeat(50_000)),
    ];
    // A long group name: a part full of separators folds no more than a few of its prefixes.
    let long_name = [group(&"A".repeat(50_000), 0, &["1"])];
    let long_name = PageNames { labels: &[], groups: &long_name };
    assert!(select_pages_with(1, Some(&format!("{}!", ":".repeat(50_000))), long_name, &rules, Subset::All, false).is_err());
    assert!(select_pages_with(1, Some(&format!("{}!", "-:".repeat(25_000))), long_name, &rules, Subset::All, false).is_err());
    assert_eq!(select_pages_with(1, Some(&format!("{}:1", "a".repeat(50_000))), long_name, &rules, Subset::All, false).unwrap(), [0]);
    for t in &long {
        let _ = select_pages_with(many_labels.len(), Some(t), crowded, &rules, Subset::All, false);
        let _ = select_pages_with(many_labels.len(), Some(t), crowded, &RangeRules::default(), Subset::All, false);
    }
    assert_eq!(select_pages_with(many_labels.len(), Some("a-3-A-5"), crowded, &rules, Subset::All, false).unwrap(), [3, 4, 5]);
}
