//! Integration tests of craft-design-lint: baseline.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::Path;

use craft_design_lint::{Baseline, Config, Hold, check};

fn tree(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let root = std::env::temp_dir().join("craft-design-lint-baseline").join(name);
    let _ = std::fs::remove_dir_all(&root);
    for (rel, src) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, src).unwrap();
    }
    root
}

const TWO: &str = "fn f(ui: &mut Ui) { ui.add_space(4.0); ui.add_space(5.0); }\n";
const THREE: &str = "fn f(ui: &mut Ui) { ui.add_space(4.0); ui.add_space(5.0); ui.add_space(6.0); }\n";

const ONE: &str = "fn f(ui: &mut Ui) { ui.add_space(4.0); }\n";
const RULE: &str = "literal-size/add-space";

#[test]
fn lowered_records_a_fall_and_refuses_a_rise_a_file_that_does_not_parse_and_a_first_baseline_with_findings() {
    let root = tree("lowered", &[("src/a.rs", TWO)]);
    let config = Config::new(["src"]);
    let now = || check(&config, &root).unwrap();
    let recorded = Baseline::from_report(&now());

    // Nothing recorded yet: the two findings are a rise, and only a tree without findings starts a baseline.
    let missing = Baseline::load_or_empty(&root.join("none.toml")).unwrap();
    assert_eq!(missing.total(), 0);
    let first = missing.lowered(&now(), Hold::FileAndRule).unwrap_err();
    assert_eq!(first.rises.len(), 1);
    assert!(first.to_string().contains("src/a.rs: [literal-size/add-space] 2 findings, baseline 0"), "{first}");

    // A rise names the file, the rule and both counts.
    std::fs::write(root.join("src/a.rs"), THREE).unwrap();
    let rise = recorded.lowered(&now(), Hold::FileAndRule).unwrap_err();
    let by_file: Vec<_> = rise.rises.iter().map(|r| (r.path.as_deref(), r.rule.as_str(), r.baseline, r.now)).collect();
    assert_eq!(by_file, [(Some(Path::new("src/a.rs")), RULE, 2, 3)]);

    // A file that does not parse would lose its counts: the report has fewer counted findings and is still refused.
    std::fs::write(root.join("src/a.rs"), "<<<<<<< HEAD\n").unwrap();
    let report = now();
    assert!(Baseline::from_report(&report).total() < recorded.total());
    for hold in [Hold::FileAndRule, Hold::RuleTotal] {
        let unparsed = recorded.lowered(&report, hold).unwrap_err();
        assert_eq!((unparsed.unparsed.len(), unparsed.rises.len()), (1, 0), "{unparsed}");
    }

    // A fall is recorded, and the check names the caller's command for it.
    std::fs::write(root.join("src/a.rs"), ONE).unwrap();
    let lowered = recorded.lowered(&now(), Hold::FileAndRule).unwrap();
    assert_eq!((recorded.count("src/a.rs", RULE), lowered.count("src/a.rs", RULE)), (2, 1));
    let hint = recorded.check(&now()).render_with_command("cargo xtask widgets --write");
    assert!(hint.contains("run `cargo xtask widgets --write` to lower it") && !hint.contains("--write-baseline"), "{hint}");
}

#[test]
fn a_finding_that_moves_to_another_file_is_recorded_by_rule_totals_only() {
    let root = tree("lowered-move", &[("src/a.rs", TWO)]);
    let config = Config::new(["src"]);
    let recorded = Baseline::from_report(&check(&config, &root).unwrap());

    std::fs::write(root.join("src/a.rs"), ONE).unwrap();
    std::fs::write(root.join("src/b.rs"), ONE).unwrap();
    let moved = check(&config, &root).unwrap();
    assert_eq!(recorded.lowered(&moved, Hold::FileAndRule).unwrap_err().rises.len(), 1);
    let lowered = recorded.lowered(&moved, Hold::RuleTotal).unwrap();
    assert_eq!((lowered.count("src/a.rs", RULE), lowered.count("src/b.rs", RULE)), (1, 1));

    // One more finding of the rule anywhere is a rise of its total.
    std::fs::write(root.join("src/b.rs"), TWO).unwrap();
    let rise = recorded.lowered(&check(&config, &root).unwrap(), Hold::RuleTotal).unwrap_err();
    let totals: Vec<_> = rise.rises.iter().map(|r| (r.path.as_deref(), r.rule.as_str(), r.baseline, r.now)).collect();
    assert_eq!(totals, [(None, RULE, 2, 3)]);
}

#[test]
fn baseline_round_trips_and_fails_only_when_a_count_rises() {
    let root = tree("baseline", &[("src/a.rs", TWO), ("src/b.rs", "fn f() { let _ = Color32::RED; }\n")]);
    let config = Config::new(["src"]);
    let report = check(&config, &root).unwrap();
    let baseline = Baseline::from_report(&report);
    assert_eq!(baseline.total(), 3);

    let text = baseline.to_toml();
    assert!(text.contains("[\"src/a.rs\"]") && text.contains("\"literal-size/add-space\" = 2"), "{text}");
    assert_eq!(Baseline::parse(Path::new("baseline.toml"), &text).unwrap(), baseline);

    let same = baseline.check(&report);
    assert_eq!((same.exit_code(), same.increases.len()), (0, 0));

    // A count that falls passes and suggests lowering the baseline.
    std::fs::write(root.join("src/a.rs"), "fn f(ui: &mut Ui) { ui.add_space(4.0); }\n").unwrap();
    let fewer = baseline.check(&check(&config, &root).unwrap());
    assert_eq!(fewer.exit_code(), 0);
    assert!(fewer.render().contains("--write-baseline"), "{}", fewer.render());

    // A count that rises fails and names the file, the rule and both counts.
    std::fs::write(root.join("src/a.rs"), THREE).unwrap();
    let more = baseline.check(&check(&config, &root).unwrap());
    assert_eq!(more.exit_code(), 1);
    assert_eq!(
        (more.increases[0].path.as_path(), more.increases[0].rule.as_str(), more.increases[0].baseline, more.increases[0].now),
        (Path::new("src/a.rs"), "literal-size/add-space", 2, 3)
    );
    assert_eq!(more.new_findings.len(), 3);
    assert!(more.render().contains("src/a.rs: [literal-size/add-space] 3 findings, baseline 2"), "{}", more.render());
}
