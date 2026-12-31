//! Integration tests of craft-design-lint: wall-clock bounds in test code (`time-bound`).

#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use craft_design_lint::{
    Baseline, TIME_BOUND, TIME_BOUND_MARKER, analyze_time_bounds, check_time_bounds, is_test_source, render_check, run_time_bounds,
};

/// The line and rule of every finding, in a file that is test code when `test_file`.
fn hits(src: &str, test_file: bool) -> Vec<(usize, &'static str)> {
    analyze_time_bounds(src, test_file).into_iter().map(|f| (f.line, f.rule)).collect()
}

/// `body` as the body of a `#[test]` function, starting on line 3.
fn in_test(body: &str) -> String {
    format!("#[test]\nfn t() {{\n{body}}}\n")
}

#[test]
fn explicit_integration_test_roots_and_modules_are_test_code() {
    let root = tree(
        "explicit-test-context",
        &[
            (
                "crates/a/Cargo.toml",
                "[package]\nname = 'a'\nversion = '0.1.0'\n[lib]\npath = 'code/entry.rs'\n[[bin]]\nname = 'tool'\npath = 'tools/run.rs'\n[[test]]\nname = 'smoke'\npath = 'checks/smoke.rs'\n",
            ),
            ("crates/a/checks/smoke.rs", &format!("mod child;\n{HELPER}")),
            ("crates/a/checks/child.rs", &format!("mod nested;\n{HELPER}")),
            ("crates/a/checks/child/nested.rs", HELPER),
            ("crates/a/code/entry.rs", &format!("mod child;\n{HELPER}")),
            ("crates/a/code/child.rs", HELPER),
            ("crates/a/tools/run.rs", &format!("mod child;\n{HELPER}")),
            ("crates/a/tools/child.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule)).collect();
    assert_eq!(
        found,
        ["crates/a/checks/child/nested.rs", "crates/a/checks/child.rs", "crates/a/checks/smoke.rs"].map(|path| (path.to_owned(), TIME_BOUND))
    );
}

#[test]
fn explicit_test_targets_are_found_without_parsed_package_sources() {
    let root = tree(
        "independent-manifests",
        &[
            ("crates/a/Cargo.toml", "[package]\nname = 'a'\nversion = '0.1.0'\n[[test]]\nname = 'smoke'\npath = '../shared/checks/./smoke.rs'\n"),
            ("crates/a/src/lib.rs", "pub fn helper() {}"),
            ("crates/shared/checks/smoke.rs", &format!("mod child;\n{HELPER}")),
            ("crates/shared/checks/child.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule)).collect();
    assert_eq!(found, ["crates/shared/checks/child.rs", "crates/shared/checks/smoke.rs"].map(|path| (path.to_owned(), TIME_BOUND)));
    assert_eq!(report.files, 2);
}

#[test]
fn manifest_discovery_preserves_root_nested_and_excluded_locations() {
    let root = tree(
        "manifest-locations",
        &[
            ("Cargo.toml", "[[test]]\nname = 'root'\npath = 'crates/shared/root.rs'\n"),
            ("crates/a/nested/Cargo.toml", "[[test]]\nname = 'nested'\npath = '../../shared/nested.rs'\n"),
            ("crates/a/fixtures/Cargo.toml", "[[test]]\nname = 'fixture'\npath = '../../shared/fixture.rs'\n"),
            ("crates/a/.hidden/Cargo.toml", "[[test]]\nname = 'hidden'\npath = '../../shared/hidden.rs'\n"),
            ("crates/a/target/Cargo.toml", "[[test]]\nname = 'target'\npath = '../../shared/target.rs'\n"),
            ("crates/shared/root.rs", HELPER),
            ("crates/shared/nested.rs", HELPER),
            ("crates/shared/fixture.rs", HELPER),
            ("crates/shared/hidden.rs", HELPER),
            ("crates/shared/target.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule)).collect();
    assert_eq!(found, ["crates/shared/nested.rs", "crates/shared/root.rs"].map(|path| (path.to_owned(), TIME_BOUND)));
}

#[test]
fn oversized_manifests_are_reported_without_parsed_package_sources() {
    for relative in ["Cargo.toml", "crates/a/Cargo.toml"] {
        let root = tree("oversized-manifest", &[(relative, ""), ("crates/a/src/lib.rs", "pub fn helper() {}")]);
        std::fs::OpenOptions::new().write(true).open(root.join(relative)).unwrap().set_len(16 * 1024 * 1024 + 1).unwrap();
        let report = check_time_bounds(&root).unwrap();
        assert_eq!(report.files, 0);
        let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule)).collect();
        assert_eq!(found, [(relative.to_owned(), "parse")]);
        assert!(report.findings[0].message.contains("16777217 bytes"));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn repair_explicit_target_layouts() {
    let root = tree(
        "explicit-targets",
        &[
            (
                "crates/a/Cargo.toml",
                "[package]\nname = 'a'\nversion = '0.1.0'\n[lib]\npath = 'code/entry.rs'\n[[bin]]\nname = 'tool'\npath = 'tools/run.rs'\n",
            ),
            ("crates/a/code/entry.rs", "#[cfg(test)] mod checks;"),
            ("crates/a/code/checks.rs", HELPER),
            ("crates/a/code/entry/checks.rs", HELPER),
            ("crates/a/code/mod.rs", "mod entry;"),
            ("crates/a/src/lib.rs", "#[path = \"../code/mod.rs\"] mod code;"),
            ("crates/a/tools/run.rs", "#[cfg(test)] mod checks;"),
            ("crates/a/tools/checks.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| f.path.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(found, ["crates/a/code/checks.rs", "crates/a/code/entry/checks.rs", "crates/a/tools/checks.rs"]);
}

#[test]
fn repair_items_after_exit() {
    for block in [
        "loop { helper(); break; fn helper() { assert!(start.elapsed() < LIMIT); } assert!(other.elapsed() < LIMIT); }",
        "let value = { loop {} fn helper() { assert!(start.elapsed() < LIMIT); } assert!(other.elapsed() < LIMIT); };",
    ] {
        assert_eq!(hits(&in_test(block), false).len(), 1, "{block}");
    }
}

#[test]
fn repair_labeled_block_reachability() {
    for block in [
        "'done: { break 'done; }",
        "'done: { loop { 'inner: { break 'done; } } }",
        "loop { 'inner: { break; } assert!(unreachable.elapsed() < LIMIT); }",
    ] {
        let body = format!("{block}\nassert!(start.elapsed() < LIMIT);");
        assert_eq!(hits(&in_test(&body), false), [(4, TIME_BOUND)], "{body}");
    }
}

#[test]
fn repair_break_values() {
    for value in [
        "loop { break start.elapsed(); }",
        "'done: { break 'done start.elapsed(); }",
        "'outer: loop { loop { break 'outer start.elapsed(); } }",
        "loop { if ready() { break start.elapsed(); } break Duration::ZERO; }",
    ] {
        let body = format!("let took = {value}; assert!(took < LIMIT);");
        assert_eq!(hits(&in_test(&body), false).len(), 1, "{body}");
    }
    assert!(hits(&in_test("let mut took = Duration::ZERO; loop { assert!(took < LIMIT); took = start.elapsed(); break; }"), false).is_empty());
    assert!(hits(&in_test("let took = loop { break { break Duration::ZERO; start.elapsed() }; }; assert!(took < LIMIT);"), false).is_empty());
}

#[test]
fn repair_saturated_zero_comparisons() {
    for (condition, count) in [
        ("Duration::ZERO <= WAIT.saturating_sub(start.elapsed())", 0),
        ("WAIT.saturating_sub(start.elapsed()) >= Duration::ZERO", 0),
        ("!(WAIT.saturating_sub(start.elapsed()) < Duration::ZERO)", 0),
        ("Duration::ZERO < WAIT.saturating_sub(start.elapsed())", 1),
        ("!(WAIT.saturating_sub(start.elapsed()) <= Duration::ZERO)", 1),
        ("MINIMUM <= WAIT.saturating_sub(start.elapsed())", 1),
    ] {
        assert_eq!(hits(&in_test(&format!("assert!({condition});")), false).len(), count, "{condition}");
    }
}

#[test]
fn repair_assertion_analysis_scales_linearly() {
    let work = |count| {
        let body = format!("assert!({}start.elapsed() < LIMIT);", "ready() && ".repeat(count));
        crate::time_bounds::CONSTANT_VISITS.with(|work| work.set(0));
        assert_eq!(hits(&in_test(&body), false).len(), 1);
        crate::time_bounds::CONSTANT_VISITS.with(std::cell::Cell::get)
    };
    let (small, large) = (work(32), work(64));
    assert!(large <= small * 3, "{small} -> {large}");
}

#[test]
fn repair_assertion_control_exits() {
    for name in ["assert", "debug_assert", "prop_assert", "assert_eq", "debug_assert_eq", "prop_assert_eq"] {
        let operand = if name.ends_with("eq") { "{ if ready() { break; } true }, true" } else { "{ if ready() { break; } true }" };
        let body = format!("loop {{ {name}!({operand}); }} assert!(start.elapsed() < LIMIT);");
        assert_eq!(hits(&in_test(&body), false).len(), 1, "{body}");
    }
    let body = "'done: { assert!({ break 'done; true }); } assert!(start.elapsed() < LIMIT);";
    assert_eq!(hits(&in_test(body), false).len(), 1);
    let body = "let mut took = Duration::ZERO; loop { debug_assert!({ took = start.elapsed(); break; true }); break; } assert!(took < LIMIT);";
    assert_eq!(hits(&in_test(body), false).len(), 1);
    let body = "loop { debug_assert!({ break; true }); assert!(start.elapsed() < LIMIT); break; }";
    assert_eq!(hits(&in_test(body), false).len(), 1);
    let body = "let mut took = Duration::ZERO;\nwhile ready() {\nassert!(took < LIMIT);\nassert!({ took = start.elapsed(); continue; true });\n}\nassert!(took < LIMIT);";
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (8, TIME_BOUND)]);
}

#[test]
fn repair_ambiguous_match_identifiers() {
    for pattern in ["idle", "IDLE", "(idle,)"] {
        let body = format!("let mut took = Duration::ZERO; match mode {{ {pattern} => (), _ => took = start.elapsed() }} assert!(took < LIMIT);");
        assert_eq!(hits(&in_test(&body), false).len(), 1, "{body}");
    }
    for pattern in ["_", "()", "(_,)", "binding @ _", "mut binding", "ref binding"] {
        let body = format!("let mut took = Duration::ZERO; match mode {{ {pattern} => (), _ => took = start.elapsed() }} assert!(took < LIMIT);");
        assert!(hits(&in_test(&body), false).is_empty(), "{body}");
    }
}

#[test]
fn an_upper_bound_on_a_clock_reading_is_flagged() {
    for body in [
        "    let t = Instant::now();\n    assert!(t.elapsed() < Duration::from_secs(5), \"{:?}\", t.elapsed());\n",
        "    let t = Instant::now();\n    assert!(t.elapsed().as_secs_f64() < 2.0);\n",
        "    let t = Instant::now();\n    let took = t.elapsed();\n    assert!(took.as_millis() <= 50);\n",
        "    let deadline = Instant::now() + D;\n    assert!(Instant::now() < deadline, \"never happened\");\n",
        "    let t = std::time::Instant::now();\n    assert!(LIMIT > t.elapsed());\n",
        "    let t = Instant::now();\n    debug_assert!(ready() && !(t.elapsed() >= LIMIT));\n",
        "    let t = Instant::now();\n    let end = Instant::now();\n    assert!(end.duration_since(t) < LIMIT);\n",
        "    let t = SystemTime::now();\n    assert_eq!(t.elapsed().unwrap().as_secs(), 0);\n",
        "    assert!(self.started.elapsed() < LIMIT);\n",
    ] {
        let line = 3 + body.lines().count() - 1;
        assert_eq!(hits(&in_test(body), false), [(line, TIME_BOUND)], "{body}");
    }
}

#[test]
fn a_sample_smaller_than_a_deadline_bounds_the_clock() {
    let body = concat!(
        "    let deadline = Instant::now() + D;\n",
        "    let now = Instant::now();\n",
        "    assert!(now < deadline);\n",
        "    if now >= deadline { panic!() }\n",
        "    assert!(now >= deadline);\n",
        "    assert!(Instant::now() >= deadline);\n",
        "    let start = Instant::now();\n",
        "    assert!(start < Instant::now());\n",
        "    assert!(start < now);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (6, TIME_BOUND)]);
    let checked = "    let now = SystemTime::now();\n    let deadline = SystemTime::now().checked_add(D).unwrap();\n    assert!(deadline > now);\n";
    assert_eq!(hits(&in_test(checked), false), [(5, TIME_BOUND)]);
}

#[test]
fn subtracting_a_duration_preserves_the_instant() {
    let body = concat!(
        "    let deadline = Instant::now() + WAIT;\n",
        "    let cutoff = deadline - slack;\n",
        "    assert!(Instant::now() >= cutoff);\n",
        "    let sample = Instant::now();\n",
        "    let earlier_sample = sample - slack;\n",
        "    assert!(earlier_sample < cutoff);\n",
        "    let earlier_now = Instant::now() - slack;\n",
        "    assert!(Instant::now() >= earlier_now);\n",
        "    let earlier_offset = (Instant::now() + WAIT) - slack;\n",
        "    assert!(Instant::now() >= earlier_offset);\n",
        "    assert!(earlier_offset - earlier_sample > Duration::ZERO);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(8, TIME_BOUND), (13, TIME_BOUND)]);
}

#[test]
fn readings_require_a_clock_receiver_when_the_receiver_is_a_local() {
    let body = concat!(
        "    let fake = FakeClock::new();\n",
        "    fake.advance(D);\n",
        "    assert_eq!(fake.elapsed(), D);\n",
        "    assert_eq!((&fake).duration_since(t0), D);\n",
        "    let start = Instant::now();\n",
        "    assert!(start.elapsed() < D);\n",
        "    assert_eq!(untracked.elapsed(), D);\n",
        "    let started = motion::now();\n",
        "    assert!(started.elapsed() < D);\n",
        "    let fake_now = FakeClock::now();\n",
        "    assert!(fake_now.elapsed() < D);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(8, TIME_BOUND), (9, TIME_BOUND), (11, TIME_BOUND)]);
}

#[test]
fn locals_follow_assignments_and_block_scope() {
    let assigned = "    let mut best = f64::INFINITY;\n    for _ in 0..3 {\n        let t = Instant::now();\n        best = best.min(t.elapsed().as_secs_f64() * 1000.0);\n    }\n    assert!(best <= 50.0);\n";
    assert_eq!(hits(&in_test(assigned), false), [(8, TIME_BOUND)]);
    let added = "    let mut total = Duration::ZERO;\n    total += t0.elapsed();\n    assert!(total < LIMIT);\n";
    assert_eq!(hits(&in_test(added), false), [(5, TIME_BOUND)]);
    let shadowed = "    let took = t0.elapsed();\n    {\n        let took = 0;\n        assert!(took < 1);\n    }\n    assert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(shadowed), false), [(8, TIME_BOUND)]);
    let reset = "    let mut took = t0.elapsed();\n    took = Duration::ZERO;\n    assert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(reset), false), []);
    let branches = "    let took;\n    if slow {\n        took = t0.elapsed();\n    } else {\n        took = Duration::ZERO;\n    }\n    assert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(branches), false), [(9, TIME_BOUND)]);
    let arms = "    let took = match mode {\n        A => Duration::ZERO,\n        _ => Duration::ZERO,\n    };\n    let mut last = Duration::ZERO;\n    match mode {\n        A => last = t0.elapsed(),\n        _ => {}\n    }\n    assert!(took < LIMIT);\n    assert!(last < LIMIT);\n";
    assert_eq!(hits(&in_test(arms), false), [(13, TIME_BOUND)]);
}

#[test]
fn loops_track_clock_readings_across_iterations() {
    for head in ["for _ in 0..3", "while ready()", "loop"] {
        let body = format!(
            "    let mut first = Duration::ZERO;\n    let mut second = Duration::ZERO;\n    {head} {{\n        assert!(first < LIMIT);\n        assert!(second < LIMIT);\n        first = second;\n        second = start.elapsed();\n    }}\n"
        );
        assert_eq!(hits(&in_test(&body), false), [(6, TIME_BOUND), (7, TIME_BOUND)], "{head}");
    }
    for head in ["for _ in counts", "while ready()"] {
        let skipped = format!("    let mut took = start.elapsed();\n    {head} {{ took = Duration::ZERO; }}\n    assert!(took < LIMIT);\n");
        assert_eq!(hits(&in_test(&skipped), false), [(5, TIME_BOUND)], "{head}");
    }
}

#[test]
fn a_trailing_break_keeps_its_assignments_out_of_the_next_iteration() {
    for head in ["loop", "while ready()", "for _ in counts"] {
        for exit in ["break;", "break"] {
            let body = format!(
                "    let mut took = Duration::ZERO;\n    {head} {{\n        assert!(took < LIMIT);\n        took = start.elapsed();\n        {exit}\n    }}\n    assert!(took < LIMIT);\n"
            );
            assert_eq!(hits(&in_test(&body), false), [(9, TIME_BOUND)], "{head}: {exit}");
        }
    }

    let body = concat!(
        "    let mut repeated = Duration::ZERO;\n",
        "    let mut finished = Duration::ZERO;\n",
        "    loop {\n",
        "        assert!(repeated < LIMIT);\n",
        "        assert!(finished < LIMIT);\n",
        "        if ready() { repeated = start.elapsed(); continue; }\n",
        "        finished = start.elapsed();\n",
        "        break;\n",
        "    }\n",
        "    assert!(finished < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(6, TIME_BOUND), (12, TIME_BOUND)]);
}

#[test]
fn nested_loops_use_a_file_wide_pass_budget() {
    let mut body = String::new();
    // Each level changes its own local, so without the budget every level would need two passes per outer pass.
    for level in 0..16 {
        body.push_str(&format!("    let mut t{level} = Duration::ZERO;\n    loop {{\n"));
    }
    for level in (0..16).rev() {
        body.push_str(&format!("        t{level} = start.elapsed();\n        if done() {{ break; }}\n    }}\n"));
    }
    body.push_str(concat!(
        "    let mut took = Duration::ZERO;\n",
        "    while ready() {\n",
        "        assert!(took < LIMIT);\n",
        "        took = start.elapsed();\n",
        "    }\n",
    ));
    let after_loop = 3 + body.lines().count();
    body.push_str("    assert!(took < LIMIT);\n");
    assert_eq!(hits(&in_test(&body), false), [(after_loop, TIME_BOUND)]);
}

#[test]
fn short_circuiting_keeps_assignments_on_the_paths_that_run() {
    let body = concat!(
        "    let mut took = start.elapsed();\n",
        "    if reset && { took = Duration::ZERO; true } {\n",
        "        assert!(took < LIMIT);\n",
        "    } else {\n",
        "        assert!(took < LIMIT);\n",
        "    }\n",
        "    assert!(took < LIMIT);\n",
        "    let mut took = start.elapsed();\n",
        "    if keep || { took = Duration::ZERO; false } {}\n",
        "    assert!(took < LIMIT);\n",
        "    let mut took = start.elapsed();\n",
        "    let reset = ready && { took = Duration::ZERO; true };\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(7, TIME_BOUND), (9, TIME_BOUND), (12, TIME_BOUND), (15, TIME_BOUND)]);
}

#[test]
fn the_else_branch_of_an_or_condition_uses_the_right_operand_state() {
    let body = concat!(
        "    let mut took = start.elapsed();\n",
        "    if ready() || { took = Duration::ZERO; probe() } {\n",
        "        assert!(took < LIMIT);\n",
        "    } else {\n",
        "        assert!(took < LIMIT);\n",
        "    }\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (9, TIME_BOUND)]);
}

#[test]
fn arithmetic_classifies_operands_in_evaluation_order() {
    let body = concat!(
        "    let mut took = start.elapsed();\n",
        "    let total = took + { took = Duration::ZERO; Duration::ZERO };\n",
        "    assert!(total < LIMIT);\n",
        "    assert!(took < LIMIT);\n",
        "    let total = took + { took = start.elapsed(); Duration::ZERO };\n",
        "    assert!(total < LIMIT);\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (9, TIME_BOUND)]);
}

#[test]
fn compound_assignment_reads_the_target_after_the_right_operand() {
    let body = concat!(
        "    let start = Instant::now();\n",
        "    let mut nanos = 0_u128;\n",
        "    nanos += { nanos = start.elapsed().as_nanos(); 0 };\n",
        "    assert!(nanos < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(6, TIME_BOUND)]);
}

#[test]
fn regression_subtract_assignment_tracks_remaining_time() {
    let body = "let mut left = WAIT;\nleft -= start.elapsed();\nassert!(left > Duration::ZERO);\nassert!(left < WAIT);\nlet start = Instant::now();\nlet mut sample = Instant::now();\nsample -= SLACK;\nassert!(start < sample);\n";
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND)]);
}

#[test]
fn regression_while_exits_include_condition_effects_only() {
    for condition in ["{ took = Duration::ZERO; ready() }", "{ took = Duration::ZERO; false }"] {
        let body = format!("let mut took = start.elapsed();\nwhile {condition} {{ took = start.elapsed(); }}\nassert!(took < LIMIT);\n");
        assert_eq!(hits(&in_test(&body), false), [], "{condition}");
    }
}

#[test]
fn regression_breaks_and_continues_follow_their_targets() {
    for exit in ["{ break; }", "if ready() { break; } else { break; }"] {
        let body =
            format!("let mut took = Duration::ZERO;\nloop {{\nassert!(took < LIMIT);\ntook = start.elapsed();\n{exit}\n}}\nassert!(took < LIMIT);\n");
        assert_eq!(hits(&in_test(&body), false), [(9, TIME_BOUND)], "{exit}");
    }
    let body = "let mut took = Duration::ZERO;\n'outer: loop {\nassert!(took < LIMIT);\nloop { took = start.elapsed(); break 'outer; }\ntook = Duration::ZERO;\n}\nassert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(body), false), [(9, TIME_BOUND)]);
    for exit in ["continue", "continue 'outer"] {
        let body = format!(
            "let mut took = Duration::ZERO;\n'outer: while ready() {{\nassert!(took < LIMIT);\nloop {{ took = start.elapsed(); {exit}; }}\ntook = Duration::ZERO;\n}}\nassert!(took < LIMIT);\n"
        );
        let expected = if exit == "continue" { vec![] } else { vec![(5, TIME_BOUND), (9, TIME_BOUND)] };
        assert_eq!(hits(&in_test(&body), false), expected, "{exit}");
    }
}

#[test]
fn regression_negated_conditions_swap_short_circuit_states() {
    let body = "let mut took = start.elapsed();\nif !(ready() && { took = Duration::ZERO; probe() }) {\nassert!(took < LIMIT);\n} else {\nassert!(took < LIMIT);\n}\n";
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND)]);
}

#[test]
fn regression_failed_guards_carry_outer_effects_to_later_arms() {
    for pattern in ["_", "Some(_)", "Some(took)"] {
        let body = format!(
            "let mut took = Duration::ZERO;\nmatch next() {{\n{pattern} if {{ took = start.elapsed(); false }} => {{}},\n_ => assert!(took < LIMIT),\n}}\n"
        );
        let expected = if pattern == "Some(took)" { vec![] } else { vec![(6, TIME_BOUND)] };
        assert_eq!(hits(&in_test(&body), false), expected, "{pattern}");
    }
    let body = "let mut took = start.elapsed();\nmatch next() {\n_ if { took = Duration::ZERO; false } => {},\n_ => assert!(took < LIMIT),\n}\nassert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(body), false), []);
}

#[test]
fn regression_false_conditions_remove_irrelevant_bounds() {
    for condition in ["false && start.elapsed() >= LIMIT", "start.elapsed() >= LIMIT && false"] {
        assert_eq!(hits(&in_test(&format!("assert!(!({condition}));\nif {condition} {{ panic!(); }}\n")), false), []);
    }
    assert_eq!(hits(&in_test("assert!(!(start.elapsed() >= LIMIT));\n"), false), [(3, TIME_BOUND)]);
    let body = "let mut took = Duration::ZERO;\nif false && { took = start.elapsed(); true } {}\nassert!(took < LIMIT);\nif { took = start.elapsed(); true } && false {}\nassert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(body), false), [(7, TIME_BOUND)]);
}

#[test]
fn regression_saturated_remaining_zero_is_a_lower_threshold() {
    let body = "assert!(WAIT.saturating_sub(start.elapsed()) == Duration::ZERO);\nassert_eq!(WAIT.saturating_sub(start.elapsed()), Duration::ZERO);\nassert!(WAIT - start.elapsed() == Duration::ZERO);\nassert_eq!(start.elapsed(), WAIT);\nassert!(WAIT.saturating_sub(start.elapsed()) > Duration::ZERO);\nassert!(start.elapsed().saturating_sub(WAIT) == Duration::ZERO);\n";
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (6, TIME_BOUND), (7, TIME_BOUND), (8, TIME_BOUND)]);
}

#[test]
fn regression_assertions_propagate_success_but_debug_may_skip() {
    for assertion in ["assert", "debug_assert"] {
        let body = format!("let mut took = start.elapsed();\n{assertion}!(ready() && {{ took = Duration::ZERO; true }});\nassert!(took < LIMIT);\n");
        let expected = if assertion == "assert" { vec![] } else { vec![(5, TIME_BOUND)] };
        assert_eq!(hits(&in_test(&body), false), expected, "{assertion}");
        let body = format!("let mut took = Duration::ZERO;\n{assertion}!({{ took = start.elapsed(); true }});\nassert!(took < LIMIT);\n");
        assert_eq!(hits(&in_test(&body), false), [(5, TIME_BOUND)], "{assertion}");
    }
}

#[test]
fn regression_function_markers_do_not_cover_previous_statements_on_attribute_lines() {
    let src = "#[test]\nfn t() {\n// time-bound: allow(the helper measures its own time)\nassert!(start.elapsed() < LIMIT); #[inline]\nfn helper() { assert!(start.elapsed() < LIMIT); }\n}\n";
    assert_eq!(hits(src, false), [(4, TIME_BOUND)]);
    let after = "#[test]\nfn t() {\n// time-bound: allow(the helper measures its own time)\n#[inline] fn helper() { assert!(start.elapsed() < LIMIT); }assert!(start.elapsed() < LIMIT);\n}\n";
    assert_eq!(hits(after, false), [(4, TIME_BOUND)]);
}

#[test]
fn regression_adjacent_markers_keep_inline_and_eof_positions() {
    let mut src = String::from("#[test]\nfn t() {\n");
    for _ in 0..256 {
        src.push_str("// time-bound: allow(the helper measures its own time)\n/* nested /* comment */ */\n");
    }
    src.push_str("assert!(start.elapsed() < LIMIT); // time-bound: allow(the helper measures its own time)\n}\n// time-bound: allow(the helper measures its own time)");
    let found = hits(&src, false);
    assert_eq!(found.iter().filter(|(_, rule)| *rule == TIME_BOUND).count(), 0);
    assert_eq!(found.last(), Some(&(517, TIME_BOUND_MARKER)));
}

#[test]
fn regression_marker_coverage_work_scales_with_input() {
    let work = |count| {
        let mut src = String::new();
        for i in 0..count {
            src.push_str(&format!(
                "// time-bound: allow(the helper measures its own time)\n#[test]\nfn t{i}() {{ assert!(start.elapsed() < LIMIT); }}\n"
            ));
        }
        crate::time_bounds::MARKER_LOOKUPS.with(|work| work.set(0));
        assert_eq!(hits(&src, false), []);
        crate::time_bounds::MARKER_LOOKUPS.with(std::cell::Cell::get)
    };
    let (small, large) = (work(32), work(128));
    assert!(large > small && large <= small * 5, "{small} -> {large}");
}

#[test]
fn regression_adjacent_markers_scan_each_trivia_byte_once() {
    for count in [32, 128] {
        let mut src = "// time-bound: allow(the helper measures its own time)\n/* nested /* comment */ */\n".repeat(count);
        src.push_str("#[test]\nfn t() { assert!(start.elapsed() < LIMIT); }\n");
        crate::time_bounds::MARKER_TRIVIA_BYTES.with(|work| work.set(0));
        let found = hits(&src, false);
        assert!(found.iter().all(|(_, rule)| *rule == TIME_BOUND_MARKER));
        let bytes = crate::time_bounds::MARKER_TRIVIA_BYTES.with(std::cell::Cell::get);
        assert!(bytes <= src.len(), "{bytes} bytes scanned in {} bytes of source", src.len());
    }
}

#[test]
fn a_for_pattern_shadows_locals_only_in_the_body() {
    let body = concat!(
        "    let elapsed = start.elapsed();\n",
        "    for (elapsed, _) in {\n",
        "        assert!(elapsed < LIMIT);\n",
        "        work_counts\n",
        "    } {\n",
        "        assert!(elapsed < MAX_WORK);\n",
        "    }\n",
        "    assert!(elapsed < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (10, TIME_BOUND)]);
}

#[test]
fn a_while_let_pattern_shadows_locals_only_in_the_body() {
    let body = concat!(
        "    let elapsed = start.elapsed();\n",
        "    while let Some(elapsed) = {\n",
        "        assert!(elapsed < LIMIT);\n",
        "        next_count()\n",
        "    } {\n",
        "        assert!(elapsed < MAX_WORK);\n",
        "    }\n",
        "    assert!(elapsed < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (10, TIME_BOUND)]);
}

#[test]
fn a_let_pattern_with_fields_shadows_the_locals_it_names() {
    for pattern in ["Report { took, .. }", "Report { inner: Inner(took), .. }", "Some(took)", "(Some(took), _)"] {
        let shadowed = format!("    let took = start.elapsed();\n    let {pattern} = report() else {{ panic!() }};\n    assert!(took < LIMIT);\n");
        assert_eq!(hits(&in_test(&shadowed), false), [], "{pattern}");
    }
    let kept = "    let took = start.elapsed();\n    let Report { other, .. } = report();\n    assert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(kept), false), [(5, TIME_BOUND)]);
    let read = "    let Some(start) = Some(Instant::now()) else { panic!() };\n    assert!(start.elapsed() < LIMIT);\n";
    assert_eq!(hits(&in_test(read), false), [(4, TIME_BOUND)]);
}

/// A `let` that can fail gives its name what the value holds, and not what another local of the name held.
#[test]
fn a_let_pattern_of_an_option_keeps_the_reading_that_it_takes_out() {
    for (pattern, value, found) in [
        ("Some(took)", "Some(took)", true),
        ("Ok(took)", "Ok(took)", true),
        ("Ok(Some(took))", "Ok(Some(took))", true),
        ("Some((_, took))", "Some((3, took))", true),
        ("(Some(took), _)", "(Some(took), 3)", true),
        ("Some(took)", "Some(3)", false),
        ("Some((took, _))", "Some((3, took))", false),
        ("Err(took)", "Ok(took)", false),
        ("Report(took)", "Some(took)", false),
    ] {
        let body = format!("    let took = start.elapsed();\n    let {pattern} = {value} else {{ return }};\n    assert!(took < LIMIT);\n");
        let expected = if found { vec![(5, TIME_BOUND)] } else { vec![] };
        assert_eq!(hits(&in_test(&body), false), expected, "let {pattern} = {value}");
    }
}

#[test]
fn a_local_with_a_clock_type_is_read_as_a_parameter_of_that_type() {
    for (ty, found) in [("Instant", vec![4]), ("std::time::SystemTime", vec![4]), ("Stopwatch", vec![])] {
        let body = format!("    let start: {ty} = helper();\n    assert!(start.elapsed() < LIMIT);\n");
        assert_eq!(hits(&in_test(&body), false), found.into_iter().map(|line| (line, TIME_BOUND)).collect::<Vec<_>>(), "{ty}");
    }
}

#[test]
fn an_if_let_pattern_shadows_locals_in_the_rest_of_the_condition_and_the_then_branch() {
    let body = concat!(
        "    let elapsed = start.elapsed();\n",
        "    if let Some((elapsed, _)) = {\n",
        "        assert!(elapsed < LIMIT);\n",
        "        work_count()\n",
        "    } && elapsed < MAX_WORK {\n",
        "        assert!(elapsed < MAX_WORK);\n",
        "    } else {\n",
        "        assert!(elapsed < LIMIT);\n",
        "    }\n",
        "    assert!(elapsed < LIMIT);\n",
        "    if let Some(elapsed) = next_count() && elapsed >= MAX_WORK { panic!(); }\n",
        "    if elapsed >= LIMIT && let Some(elapsed) = next_count() { record(elapsed); panic!(); }\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (10, TIME_BOUND), (12, TIME_BOUND), (14, TIME_BOUND)]);
}

#[test]
fn local_values_include_branch_and_block_tails() {
    let body = concat!(
        "    let took = if cached { Duration::ZERO } else { start.elapsed() };\n",
        "    assert!(took < LIMIT);\n",
        "    let took = match mode {\n",
        "        A => Duration::ZERO,\n",
        "        _ => { let sample = start.elapsed(); sample },\n",
        "    };\n",
        "    assert!(took < LIMIT);\n",
        "    let took = { let sample = start.elapsed(); sample };\n",
        "    assert!(took < LIMIT);\n",
        "    assert!({ let sample = start.elapsed(); sample } < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(4, TIME_BOUND), (9, TIME_BOUND), (11, TIME_BOUND), (12, TIME_BOUND)]);
}

/// The lines of the findings of `src`, a file that is test code as a whole.
fn lines(src: &str) -> Vec<usize> {
    hits(src, true).into_iter().map(|(line, _)| line).collect()
}

#[test]
fn a_call_of_a_local_closure_holds_what_the_closure_returns() {
    for closure in [
        "|n| { let t = Instant::now(); work(n); t.elapsed() }",
        "|n| -> Duration { let t = Instant::now(); work(n); return t.elapsed(); }",
        "|n| { let mut best = Duration::MAX; for _ in 0..3 { let t = Instant::now(); work(n); best = best.min(t.elapsed()); } best }",
        "|n| { if n == 0 { return start.elapsed(); } Duration::ZERO }",
    ] {
        let body = format!(
            "    let fastest = {closure};\n    let (small, large) = (fastest(1_000), fastest(8_000));\n    assert!(large < small * 8 + SLACK);\n    assert!(fastest(1) < LIMIT);\n    assert!(large >= Duration::ZERO);\n"
        );
        assert_eq!(hits(&in_test(&body), false), [(5, TIME_BOUND), (6, TIME_BOUND)], "{closure}");
    }
}

#[test]
fn a_closure_that_returns_no_reading_leaves_its_calls_alone() {
    for closure in [
        "|n| { let t = Instant::now(); work(n); report(t.elapsed()); n }",
        "|n| -> bool { t.elapsed().is_zero() }",
        "|n| t.elapsed().is_zero()",
        "|n| { let none = t.elapsed().checked_sub(WAIT).is_none(); none }",
        "|n| { let inner = || { return t.elapsed(); }; inner(); n }",
        "|n| { let later = async { return t.elapsed(); }; n }",
        "|n| t.elapsed() >= WAIT",
    ] {
        let body = format!(
            "    let count = {closure};\n    let (small, large) = (count(1), count(2));\n    assert!(large < small * 3);\n    assert_eq!(count(1), one);\n"
        );
        assert_eq!(hits(&in_test(&body), false), [], "{closure}");
    }
}

#[test]
fn a_call_of_a_function_of_the_same_file_holds_what_it_returns() {
    let src = concat!(
        "fn t() {\n",
        "    assert!(cost_ratio(work) < 3.0);\n",
        "    let (took, count) = timed(work);\n",
        "    assert!(took < LIMIT);\n",
        "    assert!(count < 10);\n",
        "    assert!(timed(work).0 < LIMIT);\n",
        "    assert_eq!(timed(work).1, 10);\n",
        "    assert!(try_time().unwrap() < LIMIT);\n",
        "    assert!(quick());\n",
        "    assert_eq!(quick(), true);\n",
        "}\n",
        "fn cost_ratio(run: impl Fn(usize)) -> f64 {\n",
        "    time(&run, 20_000).as_secs_f64() / time(&run, 10_000).as_secs_f64()\n",
        "}\n",
        "fn time(run: &impl Fn(usize), n: usize) -> Duration {\n",
        "    let start = Instant::now();\n",
        "    run(n);\n",
        "    start.elapsed()\n",
        "}\n",
        "fn timed(run: impl Fn() -> usize) -> (Duration, usize) {\n",
        "    let start = Instant::now();\n",
        "    let count = run();\n",
        "    (start.elapsed(), count)\n",
        "}\n",
        "fn try_time() -> Result<Duration, Error> {\n",
        "    let start = Instant::now();\n",
        "    work()?;\n",
        "    Ok(start.elapsed())\n",
        "}\n",
        "fn quick() -> bool {\n",
        "    Instant::now().elapsed().is_zero()\n",
        "}\n",
    );
    assert_eq!(lines(src), [2, 4, 6, 8]);
}

#[test]
fn a_call_finds_the_function_that_its_name_means() {
    const TIMED: &str = "fn cost() -> Duration { start.elapsed() }\n";
    const COUNTED: &str = "fn cost() -> usize { steps }\n";
    for (src, count) in [
        (format!("{TIMED}mod inner {{\nuse super::*;\nfn t() {{ assert!(cost() < LIMIT); }}\n}}\n"), 1),
        (format!("{TIMED}mod inner {{\nuse super::cost;\nfn t() {{ assert!(cost() < LIMIT); }}\n}}\n"), 1),
        (format!("{TIMED}mod inner {{\nfn t() {{ assert!(super::cost() < LIMIT); }}\n{COUNTED}}}\n"), 1),
        (format!("{TIMED}mod inner {{\nfn t() {{ assert!(self::cost() < LIMIT); }}\n{COUNTED}}}\n"), 0),
        (format!("{TIMED}mod inner {{\nfn t() {{ assert!(cost() < LIMIT); }}\n{COUNTED}}}\n"), 0),
        (format!("{TIMED}mod inner {{\nuse crate::steps::cost;\nfn t() {{ assert!(cost() < LIMIT); }}\n}}\n"), 0),
        (format!("{TIMED}mod inner {{\nuse super::steps as cost;\nfn t() {{ assert!(cost() < LIMIT); }}\n}}\n"), 0),
        (format!("{TIMED}fn t() {{ assert!(steps::cost() < LIMIT); }}\n"), 0),
        (format!("{TIMED}fn t() {{ let cost = || steps; assert!(cost() < LIMIT); }}\n"), 0),
        (format!("{TIMED}fn t(cost: impl Fn() -> usize) {{ assert!(cost() < LIMIT); }}\n"), 0),
        (format!("{TIMED}trait T {{ fn t(&self, cost: impl Fn() -> usize) {{ assert!(cost() < LIMIT); }} }}\n"), 0),
        (format!("{TIMED}mod inner {{\nuse crate::steps::*;\nfn t() {{ assert!(cost() < LIMIT); }}\n}}\n"), 0),
        (format!("{TIMED}mod inner {{\nfn t() {{ use super::cost as time; assert!(time() < LIMIT); }}\n}}\n"), 1),
        (format!("{TIMED}mod inner {{\nuse super::*;\nmod deep {{\nuse super::*;\nfn t() {{ assert!(cost() < LIMIT); }}\n}}\n}}\n"), 1),
        (format!("{TIMED}mod inner {{\nuse self::*;\nfn t() {{ assert!(cost() < LIMIT); }}\n}}\n"), 0),
        (format!("{COUNTED}fn t() {{ {TIMED} assert!(cost() < LIMIT); }}\nfn u() {{ assert!(cost() < LIMIT); }}\n"), 1),
        (format!("#[cfg(unix)]\n{TIMED}#[cfg(not(unix))]\n{COUNTED}fn t() {{ assert!(cost() < LIMIT); }}\n"), 1),
    ] {
        assert_eq!(lines(&src).len(), count, "{src}");
    }
}

#[test]
fn a_reading_passes_through_a_chain_of_functions_and_a_recursive_one() {
    let chain: String = (0..6).map(|i| format!("fn f{i}() -> Duration {{ f{}() }}\n", i + 1)).collect();
    let src = format!("fn t() {{ assert!(f0() < LIMIT); }}\n{chain}fn f6() -> Duration {{ start.elapsed() }}\n");
    assert_eq!(lines(&src), [1]);
    let recursive = "fn t() { assert!(best(3) < LIMIT); }\nfn best(n: usize) -> Duration { if n == 0 { start.elapsed() } else { best(n - 1) } }\n";
    assert_eq!(lines(recursive), [1]);
    let endless = "fn t() { assert!(a() < LIMIT); }\nfn a() -> Duration { b() }\nfn b() -> Duration { a() }\n";
    assert!(lines(endless).is_empty());
}

#[test]
fn a_chain_as_long_as_the_function_passes_reaches_the_assertion() {
    let chain: String = (0..7).map(|i| format!("fn f{i}() -> Duration {{ f{}() }}\n", i + 1)).collect();
    let src = format!("fn t() {{ assert!(f0() < LIMIT); }}\n{chain}fn f7() -> Duration {{ Instant::now().elapsed() }}\n");
    assert_eq!(lines(&src), [1]);
}

#[test]
fn an_import_finds_another_name_of_its_own_module() {
    const TIMED: &str = "fn time() -> Duration { start.elapsed() }\n";
    for (src, count) in [
        (format!("use self::time as measured;\n{TIMED}fn t() {{ assert!(measured() < LIMIT); }}\n"), 1),
        (format!("use self::again as measured;\nuse self::time as again;\n{TIMED}fn t() {{ assert!(measured() < LIMIT); }}\n"), 1),
        (format!("{TIMED}fn t() {{ use self::time as measured; assert!(measured() < LIMIT); }}\n"), 1),
        (format!("use self::steps as measured;\n{TIMED}fn steps() -> usize {{ 3 }}\nfn t() {{ assert!(measured() < LIMIT); }}\n"), 0),
        (format!("use self::one as two;\nuse self::two as one;\nuse self::*;\n{TIMED}fn t() {{ assert!(one() < LIMIT); }}\n"), 0),
    ] {
        assert_eq!(lines(&src).len(), count, "{src}");
    }
}

#[test]
fn a_type_alias_of_a_time_is_a_time() {
    const COST: &str = "fn cost() -> Cost { start.elapsed() }\nfn t() { assert!(cost() < cost() * 3); }\n";
    for (src, count) in [
        (format!("type Cost = Duration;\n{COST}"), 1),
        (format!("type Cost = Pair<Span>;\ntype Span = (bool, Duration);\n{COST}"), 1),
        (format!("type Cost = Duration;\nmod inner {{\nuse super::Cost;\n{COST}}}\n"), 1),
        (format!("type Cost = bool;\nmod inner {{\ntype Cost = super::Span;\n{COST}}}\ntype Span = std::time::Duration;\n"), 1),
        (format!("type Cost = Duration;\nmod inner {{\ntype Cost = bool;\n{COST}}}\n"), 0),
        (format!("type Cost = Other;\ntype Other = Cost;\n{COST}"), 0),
        (format!("use crate::costs::Cost;\n{COST}"), 0),
    ] {
        assert_eq!(lines(&src).len(), count, "{src}");
    }
}

#[test]
fn a_return_ends_its_path() {
    let src = concat!(
        "fn t() {\n",
        "    assert_eq!(fixed(), Duration::ZERO);\n",
        "    assert!(early(true) < LIMIT);\n",
        "    let Some(limit) = limit else { return };\n",
        "    assert!(start.elapsed() < limit);\n",
        "    for limit in limits {\n",
        "        let Some(limit) = limit else { continue };\n",
        "        assert!(start.elapsed() < limit);\n",
        "    }\n",
        "    let mut took = start.elapsed();\n",
        "    if slow { took = Duration::ZERO; return; }\n",
        "    assert!(took < LIMIT);\n",
        "}\n",
        "fn fixed() -> Duration { return Duration::ZERO; Instant::now().elapsed() }\n",
        "fn early(quick: bool) -> Duration { if quick { return start.elapsed(); } Duration::ZERO }\n",
    );
    assert_eq!(lines(src), [3, 5, 8, 12]);
}

#[test]
fn a_statement_under_a_cfg_may_be_left_out() {
    let body = concat!(
        "    #[cfg(miri)]\n",
        "    return;\n",
        "    #[cfg(not(unix))]\n",
        "    { return; }\n",
        "    let mut took = start.elapsed();\n",
        "    #[cfg(windows)]\n",
        "    { took = Duration::ZERO; }\n",
        "    assert!(took < LIMIT);\n",
        "    match () { #[cfg(windows)] () => return, #[cfg(not(windows))] () => {} }\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(10, TIME_BOUND), (12, TIME_BOUND)]);
    let returns = concat!(
        "fn t() { assert!(took() < LIMIT); }\n",
        "fn took() -> Duration {\n",
        "    #[cfg(windows)]\n",
        "    return Duration::ZERO;\n",
        "    #[cfg(unix)]\n",
        "    return start.elapsed();\n",
        "}\n",
    );
    assert_eq!(lines(returns), [1]);
}

#[test]
fn an_instant_or_the_time_left_keeps_its_kind_through_a_call() {
    let src = concat!(
        "fn t() {\n",
        "    let deadline = after(WAIT);\n",
        "    assert!(Instant::now() < deadline);\n",
        "    assert!(Instant::now() >= deadline);\n",
        "    assert!(left(deadline) > Duration::ZERO);\n",
        "    assert!(left(deadline) <= WAIT);\n",
        "}\n",
        "fn after(wait: Duration) -> Instant { Instant::now() + wait }\n",
        "fn left(deadline: Instant) -> Duration { deadline - Instant::now() }\n",
    );
    assert_eq!(lines(src), [3, 5]);
}

#[test]
fn a_function_of_its_parameters_alone_returns_no_reading() {
    let src = concat!(
        "fn t() {\n",
        "    let exit = Instant::now();\n",
        "    assert_eq!(left(exit, exit + WAIT), Duration::ZERO);\n",
        "    assert_eq!(between(exit, exit + WAIT), WAIT);\n",
        "    assert!(age(exit) < LIMIT);\n",
        "    assert_eq!(unused(exit, exit + WAIT), SLACK);\n",
        "}\n",
        "fn left(exit: Instant, now: Instant) -> Duration { (exit + WAIT).saturating_duration_since(now) }\n",
        "fn between(from: Instant, to: Instant) -> Duration { to - from }\n",
        "fn age(from: Instant) -> Duration { Instant::now().duration_since(from) }\n",
        "fn unused(from: Instant, to: Instant) -> Duration { WAIT.saturating_sub(to.duration_since(from)) + SLACK }\n",
        "fn check(from: Instant, to: Instant) { assert!(to.duration_since(from) < LIMIT); }\n",
    );
    assert_eq!(lines(src), [5, 12]);
}

#[test]
fn mapping_with_a_timing_closure_gives_readings() {
    let body = concat!(
        "    let time = |n| { let t = Instant::now(); work(n); t.elapsed() };\n",
        "    let [small, large] = [1_000, 8_000].map(time);\n",
        "    assert!(large < small * 9);\n",
        "    let best = (0..5).map(|_| time(10)).min().unwrap();\n",
        "    assert!(best < LIMIT);\n",
        "    let times: Vec<_> = (0..5).map(time).collect();\n",
        "    assert!(times[1] < times[0] * 2);\n",
        "    assert_eq!(times.len(), 5);\n",
        "    let pair = [time(1), steps];\n",
        "    assert!(pair[0] < LIMIT);\n",
        "    assert!(pair[1] < LIMIT);\n",
        "    assert!(pair[i] < LIMIT);\n",
        "    let count = (0..5).map(|n| n * 2).max().unwrap();\n",
        "    assert!(count < 10);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (7, TIME_BOUND), (9, TIME_BOUND), (12, TIME_BOUND), (14, TIME_BOUND)]);
}

#[test]
fn a_mapper_that_leaves_its_input_out_gives_its_own_result() {
    let body = concat!(
        "    let counts = [start.elapsed()].map(|_| 0_usize);\n",
        "    assert_eq!(counts[0], 0);\n",
        "    let count = |_| 0_usize;\n",
        "    assert_eq!([start.elapsed()].map(count)[0], 0);\n",
        "    assert_eq!([start.elapsed()].map(fixed)[0], 0);\n",
        "    let steps = [(start.elapsed(), 3)].map(|(_, steps)| steps);\n",
        "    assert_eq!(steps[0], 3);\n",
        "    let times = [(start.elapsed(), 3)].map(|(took, _)| took);\n",
        "    assert!(times[0] < LIMIT);\n",
        "    assert!([start.elapsed()].map(|took| took.as_millis())[0] < LIMIT);\n",
        "    assert!([start.elapsed()].map(|took| millis(took))[0] < LIMIT);\n",
        "    assert!([start.elapsed()].map(|took| convert!(took))[0] < LIMIT);\n",
        "    assert!([start.elapsed()].map(millis)[0] < LIMIT);\n",
        "    assert!(times.iter().map(|&took| millis(took)).max().unwrap() < LIMIT);\n",
        "    let mapper = if exact { |_| 0 } else { millis };\n",
        "    assert!([start.elapsed()].map(mapper)[0] < LIMIT);\n",
        "    let [first, second] = [1, 2].map(|n| (n, start.elapsed()));\n",
        "    assert!(first.0 < 3);\n",
        "    assert!(second.1 < LIMIT);\n",
        "    fn fixed(_: Duration) -> usize { 0 }\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [11, 12, 13, 14, 15, 16, 18, 21]);
}

#[test]
fn a_mapper_is_read_with_each_kind_of_element() {
    let body = concat!(
        "    let [took, wait] = [start.elapsed(), WAIT].map(|d| d.as_millis());\n",
        "    assert_eq!(wait, 50);\n",
        "    assert_eq!(took, 50);\n",
        "    let steps = [(start.elapsed(), 3)].map(|(took, steps)| { record(took); println!(\"{took:?}\"); steps });\n",
        "    assert_eq!(steps[0], 3);\n",
        "    let texts = [start.elapsed()].map(|took| format!(\"{took:.0?}\"));\n",
        "    assert_eq!(texts[0], \"0ns\");\n",
        "    let filled = [start.elapsed()].map(|took| { let mut text = String::new(); fill(&mut text, took); text });\n",
        "    assert_eq!(filled[0], \"0ns\");\n",
        "    Some(Instant::now()).map(|before| { step(); assert!(Instant::now() >= before); });\n",
        "    Some(Instant::now()).map(|before| assert!(before.elapsed() < LIMIT));\n",
        "    let runs = [(start.elapsed(), 3), (start.elapsed(), 4)];\n",
        "    assert_eq!(runs.iter().enumerate().map(|(i, _)| i).max().unwrap(), 1);\n",
        "    assert!(runs.iter().enumerate().map(|(_, (took, _))| took).max().unwrap() < LIMIT);\n",
        "    assert_eq!(runs.iter().zip([1, 2]).map(|((_, steps), n)| steps * n).max().unwrap(), 8);\n",
        "    assert_eq!(runs.iter().filter_map(|(_, steps)| Some(steps)).max().unwrap(), 4);\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [5, 9, 11, 13, 16]);
}

#[test]
fn a_collection_of_arrays_is_not_one_of_them() {
    let body = concat!(
        "    let grid = [[Duration::ZERO, start.elapsed()], [Duration::ZERO, start.elapsed()]];\n",
        "    assert!(grid.iter().map(|row| row[0]).max().unwrap() < LIMIT);\n",
        "    assert!(grid.iter().map(|row| row[1]).max().unwrap() < LIMIT);\n",
        "    let rows: Vec<_> = grid.iter().collect();\n",
        "    assert!(rows[0][0] < LIMIT);\n",
        "    assert!(rows[0][1] < LIMIT);\n",
        "    assert!(grid[1..][0][0] < LIMIT);\n",
        "    assert!(grid[1..][0][1] < LIMIT);\n",
        "    assert!(grid.iter().flatten().max().unwrap() < LIMIT);\n",
        "    let pair = Some([Duration::ZERO, start.elapsed()]);\n",
        "    assert!(pair.map(|pair| pair[0]).unwrap() < LIMIT);\n",
        "    assert!(pair.unwrap()[1] < LIMIT);\n",
        "    let [first, ..] = grid.to_vec()[..] else { return };\n",
        "    let mut rows: Vec<_> = (0..2).map(|_| [Duration::ZERO, Duration::ZERO]).collect();\n",
        "    rows[0][1] = start.elapsed();\n",
        "    assert!(rows[1][0] < LIMIT);\n",
        "    assert!(rows[1][1] < LIMIT);\n",
        "    let mut rows = grid.to_vec();\n",
        "    if newest_first { rows = rows.into_iter().rev().collect(); }\n",
        "    assert!(rows[0][0] < LIMIT);\n",
        "    assert!(rows[0][1] < LIMIT);\n",
        "    let kept: Result<Vec<_>, Error> = Ok(grid.iter().rev().collect::<Vec<_>>());\n",
        "    let kept = kept?;\n",
        "    assert!(kept[1][0] < LIMIT);\n",
        "    assert!(kept[0][1] < LIMIT);\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [5, 8, 10, 11, 14, 19, 23, 27]);
}

#[test]
fn an_adapter_keeps_a_reading_that_its_closure_reads() {
    let body = concat!(
        "    let runs: Vec<_> = (0..3).map(|_| (start.elapsed(), 3)).collect();\n",
        "    let pick = |(took, _)| took;\n",
        "    assert!(runs.iter().map(pick).max().unwrap() < LIMIT);\n",
        "    assert!(times.iter().map(|_| start.elapsed()).map(Reverse).max().map(|Reverse(took)| took).unwrap() < LIMIT);\n",
        "    assert!(runs.iter().fold(Duration::ZERO, |sum, (took, _)| sum + *took) < LIMIT);\n",
        "    assert_eq!(runs.iter().fold(0, |sum, (_, steps)| sum + steps), 9);\n",
        "    let (took, steps) = runs.first().context(\"no runs\")?;\n",
        "    assert!(took < LIMIT);\n",
        "    assert_eq!(steps, 3);\n",
        "    let stats = runs.iter().fold((0, Duration::ZERO), |(n, sum), (took, _)| (n + 1, sum + *took));\n",
        "    assert_eq!(stats.0, 3);\n",
        "    let deadline = Instant::now() + WAIT;\n",
        "    let [took, left] = [start.elapsed(), deadline - Instant::now()].map(|d| d.as_millis());\n",
        "    assert!(took >= 50);\n",
        "    assert!(left >= 50);\n",
        "    let last = Cell::new(Duration::ZERO);\n",
        "    let times = [start.elapsed()].map(|took| { store(&last, took); last.get() });\n",
        "    assert!(times[0] < LIMIT);\n",
        "    let steps = [WARMUP, start.elapsed()];\n",
        "    assert_eq!(steps.get(0), Some(&WARMUP));\n",
        "    assert_eq!(steps.get(1), Some(&WARMUP));\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [5, 6, 7, 10, 17, 20, 23]);
}

#[test]
fn either_of_two_callables_may_hold_the_reading_of_an_element() {
    let body = concat!(
        "    let time: fn() -> [Duration; 2] = if pick {\n",
        "        || { let t = Instant::now(); [t.elapsed(), Duration::ZERO] }\n",
        "    } else {\n",
        "        || { let t = Instant::now(); let all: [Duration; 2] = t.elapsed().into(); all }\n",
        "    };\n",
        "    let times = time();\n",
        "    assert!(times[1] < LIMIT);\n",
        "    let steps = if pick { || [1, 2] } else { || [3, 4] };\n",
        "    assert!(steps()[1] < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(9, TIME_BOUND)]);
}

#[test]
fn nested_tuples_and_arrays_keep_each_element() {
    let body = concat!(
        "    let ((took, steps), _) = ((start.elapsed(), 0), 0);\n",
        "    assert!(took < LIMIT);\n",
        "    assert!(steps < LIMIT);\n",
        "    let (times, _) = ([start.elapsed(), Duration::ZERO], 0);\n",
        "    assert!(times[0] < LIMIT);\n",
        "    assert!(times[1] < LIMIT);\n",
        "    let time = || ((start.elapsed(), 0), 0);\n",
        "    assert!(time().0.0 < LIMIT);\n",
        "    assert!(time().0.1 < LIMIT);\n",
        "    let mut grid = [(Duration::ZERO, 0), (Duration::ZERO, 0)];\n",
        "    grid[1].0 = start.elapsed();\n",
        "    assert!(grid[0].0 < LIMIT);\n",
        "    assert!(grid[1].0 < LIMIT);\n",
        "    assert!(grid[1].1 < LIMIT);\n",
        "    let (time, _) = (|| start.elapsed(), 0);\n",
        "    assert!(time() < LIMIT);\n",
        "    let whole @ (took, _) = (start.elapsed(), 0);\n",
        "    assert!(took < LIMIT);\n",
        "    assert!(whole.0 < LIMIT);\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [4, 7, 10, 15, 18, 20, 21]);
}

#[test]
fn a_value_nested_in_itself_stays_small() {
    let doubled = "    let value = [value, value];\n".repeat(64);
    let body = format!("    let value = [start.elapsed(), start.elapsed()];\n{doubled}    assert!(value[0] < LIMIT);\n");
    assert_eq!(hits(&in_test(&body), false), [(68, TIME_BOUND)]);
    let nested = concat!(
        "    let mut table = [[0_u8; 8]; 8];\n",
        "    for i in 1..8 { table[i] = table.clone().into(); table[i] = *table.get(i - 1).unwrap(); }\n",
        "    let mut table = [start.elapsed(), Duration::ZERO];\n",
        "    for i in 1..8 { table[i] = table.clone(); }\n",
        "    assert!(table[0] < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(nested), false), [(7, TIME_BOUND)]);
    let doubled = "    let f = || [f, f];\n".repeat(64);
    let body = format!("    let f = || start.elapsed();\n{doubled}    let g = || start.elapsed();\n    assert!(g() < LIMIT);\n");
    assert_eq!(hits(&in_test(&body), false), [(69, TIME_BOUND)]);
}

#[test]
fn a_time_beside_a_long_table_keeps_its_field() {
    let table = "1, ".repeat(300);
    let body = format!(
        "    let run = (start.elapsed(), [{table}]);\n    assert!(run.0 < LIMIT);\n    let (took, table) = run;\n    assert_eq!(table, expected);\n"
    );
    assert_eq!(hits(&in_test(&body), false), [(4, TIME_BOUND)]);
}

#[test]
fn a_field_of_a_value_too_large_to_hold_part_by_part_keeps_the_reading() {
    let zeros = "0, ".repeat(256);
    let rows = "(start.elapsed(), 1), ".repeat(200);
    let body = format!(
        concat!(
            "    let value = (start.elapsed(), {zeros});\n",
            "    assert!(value.0 < LIMIT);\n",
            "    let rows = [{rows}];\n",
            "    assert!(rows[7].0 < LIMIT);\n",
            "    let nested = ((start.elapsed(), [{zeros}]), 1);\n",
            "    assert!(nested.0.0 < LIMIT);\n",
            "    assert!(nested.1 < LIMIT);\n",
            "    let (first, ..) = value;\n",
            "    assert!(first < LIMIT);\n",
            "    let order = (deadline.duration_since(SystemTime::now()), {zeros});\n",
            "    assert_eq!(order.0.is_ok(), true);\n",
            "    let mut late = (start.elapsed(), {zeros});\n",
            "    late = (Duration::ZERO, {zeros});\n",
            "    assert!(late.0 < LIMIT);\n",
            "    late.256 = start.elapsed();\n",
            "    assert!(late.256 < LIMIT);\n",
            "    let table = [{zeros}{zeros}];\n",
            "    assert!(table[0] < LIMIT);\n",
        ),
        zeros = zeros,
        rows = rows,
    );
    let found: Vec<_> = hits(&in_test(&body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [4, 6, 8, 11, 13, 18]);
}

#[test]
fn a_callable_chosen_beside_a_field_of_a_large_value_keeps_what_it_returns() {
    let zeros = "0, ".repeat(256);
    for choice in ["if pick { big.0 } else { f }", "if pick { f } else { big.0 }"] {
        let body =
            format!("    let f = || start.elapsed();\n    let big = (f, {zeros});\n    let selected = {choice};\n    assert!(selected() < LIMIT);\n");
        assert_eq!(hits(&in_test(&body), false), [(6, TIME_BOUND)], "{choice}");
    }
}

#[test]
fn nested_maps_share_a_limit_on_closure_reads() {
    let elements: Vec<_> = (0..16_u32)
        .map(|bits| (0..4).map(|bit| if bits >> bit & 1 == 0 { "Duration::ZERO" } else { "start.elapsed()" }).collect::<Vec<_>>().join(", "))
        .map(|fields| format!("({fields})"))
        .collect();
    let reads = |levels: usize| {
        let maps = format!("{}{}", "values.map(|v| ".repeat(levels), "v.0") + &")".repeat(levels);
        let body = format!("    let values = [{}];\n    let times = {maps};\n    assert!(start.elapsed() < LIMIT);\n", elements.join(", "));
        crate::time_bounds::CLOSURE_READS.with(|work| work.set(0));
        assert_eq!(hits(&in_test(&body), false), [(5, TIME_BOUND)]);
        crate::time_bounds::CLOSURE_READS.with(std::cell::Cell::get)
    };
    assert_eq!(reads(1), 16);
    assert_eq!(reads(2), 16 + 256);
    let deep = reads(6);
    assert!(deep <= 4097 * 6, "{deep}");
    // A closure that is read once with every element still reports a bound inside it.
    let maps = "values.map(|v| ".repeat(6) + "assert!(v.0 < LIMIT)" + &")".repeat(6);
    let body =
        format!("    let values = [{}];\n    {maps};\n    let times = values.map(|v| v.1);\n    assert!(times[2] < LIMIT);\n", elements.join(", "));
    assert_eq!(hits(&in_test(&body), false), [(4, TIME_BOUND), (6, TIME_BOUND)]);
}

#[test]
fn and_then_keeps_which_time_is_later() {
    let body = concat!(
        "    let deadline = SystemTime::now() + WAIT;\n",
        "    let later = Ok::<u8, ()>(1).and_then(|_| deadline.duration_since(SystemTime::now()));\n",
        "    assert_eq!(later.is_ok(), true);\n",
        "    let later = work().and_then(|_| deadline.duration_since(SystemTime::now()).map(|_| ()));\n",
        "    assert_eq!(later.is_ok(), true);\n",
        "    let later = deadline.duration_since(SystemTime::now()).and_then(|_| work());\n",
        "    assert_eq!(later.is_ok(), true);\n",
        "    let timed = work().map(|()| start.elapsed());\n",
        "    assert_eq!(timed.is_ok(), true);\n",
        "    let fixed = work().and_then(|_| other());\n",
        "    assert_eq!(fixed.is_ok(), true);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (7, TIME_BOUND), (9, TIME_BOUND)]);
}

#[test]
fn an_option_that_depends_on_the_later_time_bounds_the_clock() {
    let body = concat!(
        "    let deadline = Instant::now() + WAIT;\n",
        "    let on_time = deadline.checked_duration_since(Instant::now()).map(|_| ());\n",
        "    assert_eq!(on_time.is_some(), true);\n",
        "    assert_eq!(on_time.is_none(), false);\n",
        "    assert_eq!(on_time.ok_or(Late).is_ok(), true);\n",
        "    let on_time = finish.duration_since(SystemTime::now()).map(|_| 0);\n",
        "    assert_eq!(on_time.ok().is_some(), true);\n",
        "    assert_eq!(on_time.unwrap().is_zero(), true);\n",
        "    assert_eq!(work().map(|_| ()).is_some(), true);\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [5, 6, 7, 9]);
}

#[test]
fn a_fold_keeps_the_reading_that_it_starts_from() {
    let body = concat!(
        "    let total = [Duration::ZERO].iter().fold(start.elapsed(), |acc, d| acc.max(*d));\n",
        "    assert!(total < LIMIT);\n",
        "    let total = waits.iter().map(|_| start.elapsed()).fold((start.elapsed(), 0), |(sum, n), d| (sum + d, n + 1));\n",
        "    assert!(total.0 < LIMIT);\n",
        "    assert!(waits.iter().fold(start.elapsed(), Duration::max) < LIMIT);\n",
        "    let add = |_, _| start.elapsed();\n",
        "    assert!(waits.iter().fold(Duration::ZERO, add) < LIMIT);\n",
        "    assert_eq!(waits.iter().fold(0, |n, _| n + 1), 3);\n",
        "    assert_eq!(waits.iter().fold(Duration::ZERO, Duration::max), WAIT);\n",
        "    assert_eq!(total.0, WAIT);\n",
        "    let stats = waits.iter().map(|_| start.elapsed()).fold((start.elapsed(), 0), |(sum, n), d| (sum + d, n + 1));\n",
        "    assert_eq!(stats.1, 3);\n",
        "    assert_eq!(counts.iter().scan(start.elapsed(), |_, n| Some(n)).max(), Some(3));\n",
        "    let step = |_: &mut Duration, n: &usize| Some(*n);\n",
        "    assert_eq!(counts.iter().scan(start.elapsed(), step).max(), Some(3));\n",
        "    assert!(counts.iter().scan(start.elapsed(), |sum, _| Some(*sum)).max().unwrap() < LIMIT);\n",
        "    let times = [start.elapsed()];\n",
        "    let (first, worst) = times.iter().fold((start.elapsed(), Duration::ZERO), |(first, worst), t| (first, worst.max(*t)));\n",
        "    assert!(worst < LIMIT);\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [4, 6, 7, 9, 12, 18, 21]);
}

#[test]
fn whether_a_try_fold_succeeds_rests_on_its_closure_only() {
    let late = "deadline.checked_duration_since(Instant::now())";
    for (closure, succeeds, holds) in [
        ("|acc, d| Ok::<Duration, ()>(acc.max(d))", 0, 1),
        ("|acc, _| Ok::<Duration, ()>(acc)", 0, 1),
        ("|_, _| Ok::<Duration, ()>(WAIT)", 0, 1),
        (&format!("|acc, _| {late}.map(|_| acc)"), 1, 1),
        (&format!("|acc, d| {late}.map(|_| acc.max(d))"), 1, 1),
        (&format!("|acc, _| {{ {late}?; Some(acc) }}"), 1, 1),
    ] {
        for bind in [true, false] {
            let (stored, step) = if bind { (format!("    let step = {closure};\n"), "step") } else { (String::new(), closure) };
            let total = format!("{stored}    let total = [start.elapsed()].into_iter().try_fold(start.elapsed(), {step});\n");
            let deadline = "    let deadline = Instant::now() + WAIT;\n";
            let checked = format!("{deadline}{total}    assert_eq!(total.is_ok(), true);\n");
            assert_eq!(hits(&in_test(&checked), false).len(), succeeds, "{checked}");
            let bounded = format!("{deadline}{total}    assert!(total.unwrap() < LIMIT);\n");
            assert_eq!(hits(&in_test(&bounded), false).len(), holds, "{bounded}");
        }
    }
    let body = concat!(
        "    let later = [WAIT].into_iter().map(|w| start.checked_duration_since(w)).reduce(|a, b| a.max(b));\n",
        "    assert_eq!(later.is_some(), true);\n",
    );
    assert_eq!(hits(&in_test(body), false), []);
}

#[test]
fn a_question_mark_on_which_time_is_later_reaches_the_caller() {
    let body = concat!(
        "    let left = |n: u32| { deadline.duration_since(SystemTime::now())?; Ok(n) };\n",
        "    assert_eq!(left(3).is_ok(), true);\n",
        "    assert_eq!(left(3).unwrap(), 3);\n",
        "    assert_eq!(count(3).is_ok(), true);\n",
        "    let fixed = |n: u32| { let run = async { deadline.duration_since(SystemTime::now())?; Ok(n) }; Ok(n) };\n",
        "    assert_eq!(fixed(3).is_ok(), true);\n",
        "    fn count(n: u32) -> Result<u32, SystemTimeError> { END.duration_since(SystemTime::now())?; Ok(n) }\n",
    );
    assert_eq!(hits(&in_test(body), false), [(4, TIME_BOUND), (6, TIME_BOUND)]);
    // What the callable is given is still in its result.
    let late = "deadline.checked_duration_since(Instant::now())";
    for closure in [format!("|t: Duration| {{ {late}?; Some(t) }}"), format!("|t: Duration| {late}.map(|_| t)")] {
        for body in [
            format!("    let step = {closure};\n    let took = [start.elapsed()].into_iter().filter_map(step);\n"),
            format!("    let took = [start.elapsed()].into_iter().filter_map({closure});\n"),
        ] {
            let bounded = format!("{body}    assert!(took.max().unwrap() < LIMIT);\n");
            assert_eq!(hits(&in_test(&bounded), false).len(), 1, "{bounded}");
        }
    }
    let body = concat!(
        "    let step = |acc: Duration, d: Duration| { deadline.checked_duration_since(Instant::now())?; Some(acc.max(d)) };\n",
        "    assert!([start.elapsed()].into_iter().try_fold(Duration::ZERO, step).unwrap() < LIMIT);\n",
        "    assert_eq!([WAIT].into_iter().try_fold(Duration::ZERO, step).is_some(), true);\n",
        "    assert!(work().and_then(|()| Ok(start.elapsed())).and_then(on_time).unwrap() < LIMIT);\n",
        "    assert_eq!(work().and_then(on_time).is_ok(), true);\n",
        "    assert_eq!(on_time(WAIT).unwrap(), WAIT);\n",
        "    fn on_time(t: Duration) -> Result<Duration, SystemTimeError> { END.duration_since(SystemTime::now())?; Ok(t) }\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [4, 5, 6, 7]);
}

#[test]
fn a_mapper_that_returns_a_truth_value_gives_no_reading() {
    for (mapper, count) in [
        ("|t: Duration| -> bool { t.is_zero() }", 0),
        ("|t| t.is_zero()", 0),
        ("|t| !t.is_zero()", 0),
        ("|t| { t > WAIT }", 0),
        ("|t| t.as_secs_f64().is_finite()", 0),
        ("|t| { let flag = t.is_zero(); flag }", 0),
        ("|t| { let flag = t > WAIT; !flag }", 0),
        ("|t| if t.is_zero() { false } else { valid }", 0),
        ("|t| matches!(t, Duration::ZERO)", 0),
        ("|t| { let flag = zero(t); flag }", 0),
        ("|t| Some(t.is_zero())", 0),
        ("|t| t.cmp(&WAIT).is_lt()", 0),
        ("|t| t.as_millis().is_multiple_of(2)", 0),
        ("|t| step(t).is_break()", 0),
        ("|t| if valid { t.as_millis() as u64 } else { (t > WAIT) as u64 }", 1),
        ("|t| Some(t.is_zero()).ok_or(t)", 1),
        ("|t| check(t).map(|()| true)", 1),
        ("|t| t.is_budget()", 1),
        ("|t| t.is_zero().then_some(t)", 1),
        ("|t| t.is_zero().then(|| t)", 1),
        ("|t| if valid { Ok(true) } else { Err(t) }", 1),
        ("|t| [t.is_zero()].map(|flag| if flag { WAIT } else { t })[0]", 1),
        ("|t| check(t)", 1),
        ("|t: Duration| -> Duration { t }", 1),
        ("|t: Duration| -> Timing { Timing(t) }", 1),
        ("zero", 0),
        ("same", 1),
    ] {
        let functions = "    fn zero(t: Duration) -> bool { t.is_zero() }\n    fn same<T>(t: T) -> T { t }\n";
        for body in [
            format!("    let flags = [start.elapsed()].map({mapper});\n    assert_eq!(flags[0], expected);\n{functions}"),
            format!("    let mapper = {mapper};\n    assert_eq!([start.elapsed()].map(mapper)[0], expected);\n{functions}"),
        ] {
            assert_eq!(hits(&in_test(&body), false).len(), count, "{body}");
        }
    }
}

#[test]
fn a_stored_closure_gives_each_adapter_what_it_returns() {
    for adapter in ["and_then", "filter_map", "flat_map", "map", "map_while"] {
        for (closure, count) in [("|_| Some(start.elapsed())", 1), ("|_| Some(3)", 0)] {
            for body in [
                format!("    let next = {closure};\n    let found = steps().{adapter}(next);\n    assert!(found.max().unwrap() < LIMIT);\n"),
                format!("    let found = steps().{adapter}({closure});\n    assert!(found.max().unwrap() < LIMIT);\n"),
            ] {
                assert_eq!(hits(&in_test(&body), false).len(), count, "{body}");
            }
        }
    }
    let body = concat!(
        "    let later = |_| deadline.duration_since(SystemTime::now()).map(|_| ());\n",
        "    assert_eq!(work().and_then(later).is_ok(), true);\n",
        "    let row = |_| [Duration::ZERO, start.elapsed()];\n",
        "    assert!((0..2).flat_map(row).max().unwrap() < LIMIT);\n",
        "    let runs: Vec<_> = (0..3).map(|_| Ok((start.elapsed(), 3))).filter_map(Result::ok).collect();\n",
        "    assert_eq!(runs[0].1, 3);\n",
        "    assert!(runs[0].0 < LIMIT);\n",
        "    let kept: Vec<_> = [start.elapsed()].into_iter().filter_map(|t| t.is_zero().then_some(t)).collect();\n",
        "    assert!(kept[0] < LIMIT);\n",
        "    let runs: Vec<_> = (0..3).map(|_| Some((start.elapsed(), 3))).flat_map(Option::into_iter).collect();\n",
        "    assert_eq!(runs[0].1, 3);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(4, TIME_BOUND), (6, TIME_BOUND), (9, TIME_BOUND), (11, TIME_BOUND)]);
}

#[test]
fn a_helper_that_keeps_its_input_through_a_statement_returns_it() {
    for (statement, count) in [
        ("assert!({ out += d; true });", 1),
        ("assert!({ save(&mut out, d); true });", 1),
        ("assert!(save(&mut out, d));", 1),
        ("assert!(out.insert(d));", 1),
        ("assert_eq!(d.clone_into(&mut out), ());", 1),
        ("assert_eq!(d.clone_into(slot), ());", 1),
        ("assert!(d.add_to(&mut out));", 1),
        ("assert!(end.duration_since(d) >= Duration::ZERO);", 0),
        ("assert!(d.duration_since(begin) >= Duration::ZERO);", 0),
        ("assert!(d.as_secs_f64().powi(power) >= 0.0);", 0),
        ("assert!(d.lt(&limit));", 0),
        ("assert!(limit.ge(&d));", 0),
        ("assert!(d.saturating_sub(limit).is_zero());", 0),
        ("assert!(keep!(out, d));", 1),
        ("println!(\"{}\", out.replace(d));", 1),
        ("let mut save = |t| out = t; save(d);", 1),
        ("assert!(d >= Duration::ZERO, \"{d:?}\");", 0),
        ("assert!(!d.is_zero());", 0),
        ("assert!(valid(d));", 0),
        ("assert!(close(d, WAIT));", 0),
        ("assert!(!LIMITS.contains(&d));", 0),
        ("assert!(near(d.as_secs_f64() * 2.0, 0.5));", 0),
        ("assert!(limit.min(d) >= Duration::ZERO);", 0),
        ("assert!(limits.contains(&d));", 1),
        ("assert_eq!(rows.len(), count(&rows, 3));", 0),
        ("println!(\"{:?} {n}\", d.as_millis(), n = 3);", 0),
        ("report(&d);", 0),
    ] {
        let src = format!(
            "fn t() {{\n    let times = [Instant::now().elapsed()].map(echo);\n    assert!(times[0] < LIMIT);\n}}\nfn echo(d: Duration) -> Duration {{ let mut out = Duration::ZERO; {statement} out }}\n"
        );
        assert_eq!(lines(&src).into_iter().filter(|line| *line == 3).count(), count, "{statement}");
    }
    let body = concat!(
        "    let last = Cell::new(Duration::ZERO);\n",
        "    let save = |took| last.set(took);\n",
        "    let times = [start.elapsed()].map(|took| { save(took); last.get() });\n",
        "    assert!(times[0] < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(6, TIME_BOUND)]);
}

#[test]
fn an_ordered_comparison_stops_at_the_first_different_literals() {
    for (condition, count) in [
        ("(0, start.elapsed()) < (1, Duration::ZERO)", 0),
        ("(-1, start.elapsed()) < (0, Duration::ZERO)", 0),
        ("[(\"a\", start.elapsed())] <= [(\"b\", LIMIT)]", 0),
        ("((0, 1), start.elapsed()) < ((0, 2), LIMIT)", 0),
        ("!((true, start.elapsed()) > (false, LIMIT))", 0),
        ("(0, start.elapsed()) < (0, LIMIT)", 1),
        ("(0x1, start.elapsed()) < (1_u8, LIMIT)", 1),
        ("(n, start.elapsed()) < (1, LIMIT)", 1),
        ("(start.elapsed(), 0) < (LIMIT, 1)", 1),
        ("(0, start.elapsed()) == (1, LIMIT)", 1),
    ] {
        assert_eq!(hits(&in_test(&format!("    assert!({condition});\n")), false).len(), count, "{condition}");
    }
}

#[test]
fn a_named_rest_and_a_repeated_array_keep_their_elements() {
    let body = concat!(
        "    let [_, rest @ ..] = [Duration::ZERO, start.elapsed(), Duration::ZERO];\n",
        "    assert!(rest[0] < LIMIT);\n",
        "    assert!(rest[1] < LIMIT);\n",
        "    let [_, middle @ .., last] = [Duration::ZERO, start.elapsed(), Duration::ZERO];\n",
        "    assert!(middle[0] < LIMIT);\n",
        "    assert!(last < LIMIT);\n",
        "    let [rest @ .., _] = [Duration::ZERO, start.elapsed()];\n",
        "    assert!(rest[0] < LIMIT);\n",
        "    let times = [start.elapsed(); 2];\n",
        "    assert!(times[1] < LIMIT);\n",
        "    let times = [(start.elapsed(), 3); COUNT];\n",
        "    assert!(times[1].0 < LIMIT);\n",
        "    assert!(times[1].1 < LIMIT);\n",
        "    let [_, (took, steps)] = [(start.elapsed(), 3); 2];\n",
        "    assert!(took < LIMIT);\n",
        "    assert!(steps < LIMIT);\n",
        "    let none = [start.elapsed(); 0];\n",
        "    assert_eq!(none, []);\n",
        "    let mut times = [start.elapsed(); COUNT];\n",
        "    times[0] = Duration::ZERO;\n",
        "    assert!(times[1] < LIMIT);\n",
        "    let [_, rest @ ..] = [start.elapsed(); 100];\n",
        "    assert!(rest[0] < LIMIT);\n",
    );
    let found: Vec<_> = hits(&in_test(body), false).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [4, 7, 12, 14, 17, 23, 25]);
}

#[test]
fn a_comparison_of_tuples_or_arrays_reads_every_element() {
    for (condition, count) in [
        ("assert_eq!((start.elapsed(), 1), (Duration::ZERO, 1))", 1),
        ("assert_eq!([1, 2], [start.elapsed().as_secs(), 2])", 1),
        ("assert_eq!(expected, ((1, start.elapsed()), 2))", 1),
        ("assert!((start.elapsed(), 1) < (LIMIT, 1))", 1),
        ("assert!((start.elapsed(), 1) >= (LIMIT, 1))", 0),
        ("assert_eq!((WAIT.saturating_sub(start.elapsed()), 1), (Duration::ZERO, 1))", 0),
        ("assert_eq!((WAIT.saturating_sub(start.elapsed()), 1), (WAIT, 1))", 1),
        ("{ let pair = (start.elapsed(), 1); assert_eq!(pair.1, 1); }", 0),
        ("{ let pair = (start.elapsed(), 1); assert_eq!(pair, expected); }", 1),
        ("assert_eq!((start, 1), (began, 1))", 0),
    ] {
        assert_eq!(hits(&in_test(&format!("{condition};")), false).len(), count, "{condition}");
    }
}

#[test]
fn a_tuple_or_slice_let_gives_each_local_its_own_element() {
    let body = concat!(
        "    let (steps, _): (usize, Duration) = (2, start.elapsed());\n",
        "    let (first, .., last) = (1, start.elapsed(), 3, start.elapsed());\n",
        "    assert!(first < LIMIT);\n",
        "    assert!(last < LIMIT);\n",
        "    let (mut best, runs) = (Duration::MAX, 3);\n",
        "    for _ in 0..runs { best = best.min(start.elapsed()); }\n",
        "    assert!(best < LIMIT);\n",
        "    let last = start.elapsed();\n",
        "    let (last, other) = counts();\n",
        "    assert!(last < LIMIT);\n",
        "    let (began, other) = setup();\n",
        "    assert!(began.elapsed() < LIMIT);\n",
        "    let (took, steps) = if quick { (Duration::ZERO, 1) } else { (start.elapsed(), 2) };\n",
        "    assert!(took < LIMIT);\n",
        "    assert!(steps < LIMIT);\n",
        "    let (began, runs) = (server.started_at(), 3);\n",
        "    assert!(began.elapsed() < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(6, TIME_BOUND), (9, TIME_BOUND), (14, TIME_BOUND), (16, TIME_BOUND), (19, TIME_BOUND)]);
}

#[test]
fn an_assignment_to_an_element_replaces_what_it_held() {
    let body = concat!(
        "    let mut pair = (start.elapsed(), 0);\n",
        "    assert!(pair.0 < LIMIT);\n",
        "    pair.0 = Duration::ZERO;\n",
        "    assert!(pair.0 < LIMIT);\n",
        "    pair.1 += start.elapsed().as_millis();\n",
        "    assert!(pair.1 < LIMIT);\n",
        "    let mut times = [start.elapsed(), start.elapsed()];\n",
        "    times[0] = Duration::ZERO;\n",
        "    assert!(times[0] < LIMIT);\n",
        "    assert!(times[1] < LIMIT);\n",
        "    let mut rates = [0.0; 2];\n",
        "    for i in 0..2 { rates[i] = 1.0 / start.elapsed().as_secs_f64(); }\n",
        "    assert!(rates[0] < rates[1]);\n",
        "    let (mut took, mut steps) = (Duration::ZERO, 0);\n",
        "    (took, steps) = (start.elapsed(), 3);\n",
        "    assert!(took < LIMIT);\n",
        "    assert!(steps < LIMIT);\n",
        "    (took, steps) = (Duration::ZERO, 3);\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(4, TIME_BOUND), (8, TIME_BOUND), (12, TIME_BOUND), (15, TIME_BOUND), (18, TIME_BOUND)]);
}

#[test]
fn an_assignment_gives_an_untracked_tuple_a_reading() {
    let src = concat!(
        "fn check(mut pair: (usize, Duration)) {\n",
        "    pair.1 = Instant::now().elapsed();\n",
        "    assert!(pair.1 < LIMIT);\n",
        "    assert!(pair.0 < LIMIT);\n",
        "    let mut pair = timings();\n",
        "    pair.0 = Instant::now().elapsed();\n",
        "    assert!(pair.0 < LIMIT);\n",
        "    pair.0 = Duration::ZERO;\n",
        "    assert!(pair.0 < LIMIT);\n",
        "    let (mut took, mut steps) = (Duration::ZERO, Duration::ZERO);\n",
        "    [took, steps] = [Instant::now().elapsed(), Duration::ZERO];\n",
        "    assert!(took < LIMIT);\n",
        "    assert!(steps < LIMIT);\n",
        "}\n",
    );
    assert_eq!(lines(src), [3, 7, 12]);
}

#[test]
fn a_reading_in_an_array_or_a_mapped_tuple_reaches_the_bound() {
    let body = concat!(
        "    let samples = [time(1), start.elapsed()];\n",
        "    assert!(*samples.iter().min().unwrap() < LIMIT);\n",
        "    let mut xs = [Duration::ZERO, start.elapsed()];\n",
        "    if warm { xs = [1, 2].map(|n| start.elapsed()); }\n",
        "    assert!(xs[0] < LIMIT);\n",
        "    let mut stats = [0, 0];\n",
        "    stats[0] = start.elapsed().as_millis();\n",
        "    assert!(stats[1] < LIMIT);\n",
        "    let (mut times, n) = ([Duration::ZERO; 4], 4);\n",
        "    times[0] = start.elapsed();\n",
        "    assert!(times[0] < LIMIT);\n",
        "    let best = (0..5).map(|n| (start.elapsed(), n)).min().unwrap();\n",
        "    assert!(best.0 < LIMIT);\n",
        "    assert!(best.1 < LIMIT);\n",
        "    let time = |n| -> Result<_, Error> { work(n)?; Ok(start.elapsed()) };\n",
        "    assert!(time(1)? < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(4, TIME_BOUND), (7, TIME_BOUND), (13, TIME_BOUND), (15, TIME_BOUND), (18, TIME_BOUND)]);
}

#[test]
fn the_time_since_the_epoch_is_an_instant() {
    let src = concat!(
        "fn t() {\n",
        "    let before = unix_secs();\n",
        "    save();\n",
        "    let after = unix_secs();\n",
        "    assert!(before <= stamp && stamp <= after);\n",
        "    assert!(unix_secs() - before < LIMIT);\n",
        "    assert_eq!(deadline.duration_since(SystemTime::now()).is_ok(), true);\n",
        "}\n",
        "fn unix_secs() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() }\n",
    );
    assert_eq!(lines(src), [6, 7]);
}

#[test]
fn which_of_two_times_is_later_stays_known_through_a_local() {
    let src = concat!(
        "fn t() {\n",
        "    let deadline = SystemTime::now() + WAIT;\n",
        "    let remaining = deadline.duration_since(SystemTime::now());\n",
        "    assert_eq!(remaining.is_ok(), true);\n",
        "    let early = remaining.is_ok();\n",
        "    assert_eq!(early, true);\n",
        "    let millis = remaining.map(|left| left.as_millis());\n",
        "    assert_eq!(millis.is_err(), false);\n",
        "    let (remaining, _) = (left(deadline), 0);\n",
        "    assert_eq!(remaining.is_ok(), true);\n",
        "    let tried = Ok(deadline.duration_since(SystemTime::now())?);\n",
        "    assert_eq!(tried.is_ok(), true);\n",
        "    let stamp = SystemTime::now().duration_since(UNIX_EPOCH);\n",
        "    assert_eq!(stamp.is_ok(), true);\n",
        "    assert_eq!(start.elapsed().is_zero(), true);\n",
        "    let millis: Result<u32, _> = start.elapsed().as_millis().try_into();\n",
        "    assert_eq!(millis.is_ok(), true);\n",
        "    let timed = work().map(|()| start.elapsed());\n",
        "    assert_eq!(timed.is_ok(), expected);\n",
        "    assert!(timed.unwrap() < LIMIT);\n",
        "}\n",
        "fn left(deadline: SystemTime) -> Result<Duration, SystemTimeError> { deadline.duration_since(SystemTime::now()) }\n",
    );
    assert_eq!(lines(src), [4, 6, 8, 10, 15, 20]);
}

#[test]
fn a_helper_that_returns_no_time_returns_no_reading() {
    let src = concat!(
        "fn t() {\n",
        "    assert_eq!(next(&rx, deadline), None);\n",
        "    assert_eq!(try_time().is_ok(), true);\n",
        "    assert!(try_time().unwrap() < LIMIT);\n",
        "    assert!(took(from, to, false) < LIMIT);\n",
        "    assert!(longest(from, to) < LIMIT);\n",
        "}\n",
        "fn next(rx: &Receiver<Frame>, deadline: Instant) -> Option<Frame> {\n",
        "    deadline.checked_duration_since(Instant::now()).and_then(|left| rx.recv_timeout(left).ok())\n",
        "}\n",
        "fn try_time() -> Result<Duration, Error> { Ok(start.elapsed()) }\n",
        "fn took(from: Instant, to: Instant, done: bool) -> Duration { if done { to.duration_since(from) } else { from.elapsed() } }\n",
        "fn longest(from: Instant, to: Instant) -> Duration { from.elapsed().max(to.duration_since(from)) }\n",
    );
    assert_eq!(lines(src), [4, 5, 6]);
}

#[test]
fn match_merges_only_the_arms_that_can_run() {
    let body = concat!(
        "    let mut took = start.elapsed();\n",
        "    match mode {\n",
        "        A => took = Duration::ZERO,\n",
        "        _ => took = D,\n",
        "    }\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), []);
    let empty = "    let took = start.elapsed();\n    match mode {}\n    assert!(took < LIMIT);\n";
    assert_eq!(hits(&in_test(empty), false), [(5, TIME_BOUND)]);
}

#[test]
fn match_patterns_shadow_locals_in_the_guard_and_body() {
    let body = concat!(
        "    let took = start.elapsed();\n",
        "    match counts {\n",
        "        Some((took, _)) if { assert!(took < 1); true } => assert!(took < 1),\n",
        "        _ => assert!(took < LIMIT),\n",
        "    }\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(6, TIME_BOUND), (8, TIME_BOUND)]);
}

#[test]
fn closure_assignments_stay_inside_the_closure() {
    let body = concat!(
        "    let mut took = start.elapsed();\n",
        "    let reset = || { assert!(took < LIMIT); took = Duration::ZERO; assert!(took < LIMIT); };\n",
        "    assert!(took < LIMIT);\n",
        "    let reset = || took = Duration::ZERO;\n",
        "    assert!(took < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(4, TIME_BOUND), (5, TIME_BOUND), (7, TIME_BOUND)]);
}

#[test]
fn async_assignments_stay_inside_the_async_block() {
    let body = concat!(
        "    let mut took = start.elapsed();\n",
        "    let reset = async {\n",
        "        assert!(took < LIMIT);\n",
        "        took = Duration::ZERO;\n",
        "        assert!(took < LIMIT);\n",
        "    };\n",
        "    assert!(took < LIMIT);\n",
        "    if took >= LIMIT { let deferred = async { panic!() }; }\n",
    );
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND), (9, TIME_BOUND)]);
}

#[test]
fn time_left_before_a_deadline_is_bounded_from_below() {
    let left =
        "    let deadline = Instant::now() + WAIT;\n    work();\n    assert!(deadline.saturating_duration_since(Instant::now()) > Duration::ZERO);\n";
    assert_eq!(hits(&in_test(left), false), [(5, TIME_BOUND)]);
    let minus = "    let deadline = Instant::now() + WAIT;\n    let left = deadline - Instant::now();\n    assert!(left.as_millis() >= 1);\n";
    assert_eq!(hits(&in_test(minus), false), [(5, TIME_BOUND)]);
    let upper = "    let deadline = Instant::now() + WAIT;\n    assert!(deadline.saturating_duration_since(Instant::now()) <= WAIT);\n";
    assert_eq!(hits(&in_test(upper), false), [], "time left only shrinks, so an upper bound on it holds");
}

#[test]
fn duration_subtraction_methods_preserve_the_direction_of_the_bound() {
    let body = concat!(
        "    assert!(WAIT.saturating_sub(start.elapsed()) > Duration::ZERO);\n",
        "    assert!(WAIT.checked_sub(start.elapsed()).unwrap() >= MIN);\n",
        "    assert!(WAIT.sub(start.elapsed()) <= WAIT);\n",
        "    assert!(start.elapsed().saturating_sub(WAIT) >= Duration::ZERO);\n",
        "    assert!(start.elapsed().saturating_sub(WAIT) < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(3, TIME_BOUND), (4, TIME_BOUND), (7, TIME_BOUND)]);
}

#[test]
fn a_literal_true_disjunct_prevents_a_time_bound() {
    let body = concat!(
        "    assert!(start.elapsed() < LIMIT || true);\n",
        "    assert!(start.elapsed() < LIMIT || (ready() || true));\n",
        "    assert!(true || start.elapsed() < LIMIT);\n",
        "    assert!(start.elapsed() < LIMIT);\n",
        "    assert!(ready() && start.elapsed() < LIMIT);\n",
        "    assert!(start.elapsed() < LIMIT || ready());\n",
    );
    assert_eq!(hits(&in_test(body), false), [(6, TIME_BOUND), (7, TIME_BOUND), (8, TIME_BOUND)]);
}

#[test]
fn merged_branches_preserve_both_directions_of_a_time_bound() {
    let body = concat!(
        "    let deadline = Instant::now() + D;\n",
        "    let value;\n",
        "    if cached { value = deadline - Instant::now(); } else { value = start.elapsed(); }\n",
        "    assert!(value > Duration::ZERO);\n",
        "    assert!(value < LIMIT);\n",
    );
    assert_eq!(hits(&in_test(body), false), [(6, TIME_BOUND), (7, TIME_BOUND)]);
}

#[test]
fn a_timeout_that_panics_is_flagged() {
    let body =
        "    let t = Instant::now();\n    while !done() {\n        if t.elapsed() > LIMIT {\n            panic!(\"timed out\");\n        }\n    }\n";
    assert_eq!(hits(&in_test(body), false), [(5, TIME_BOUND)]);
    let deadline = "    let deadline = Instant::now() + D;\n    loop {\n        if Instant::now() >= deadline { unreachable!() }\n    }\n";
    assert_eq!(hits(&in_test(deadline), false), [(5, TIME_BOUND)]);
}

#[test]
fn a_timeout_can_panic_in_an_else_block() {
    let body = concat!(
        "    let deadline = Instant::now() + D;\n",
        "    if Instant::now() < deadline { retry(); } else { panic!(\"timed out\"); }\n",
        "    if Instant::now() < deadline {\n",
        "        retry();\n",
        "    } else if Instant::now() >= deadline {\n",
        "        panic!(\"timed out\");\n",
        "    }\n",
    );
    assert_eq!(hits(&in_test(body), false), [(4, TIME_BOUND), (7, TIME_BOUND)]);
}

#[test]
fn deterministic_checks_and_lower_bounds_are_not_flagged() {
    for body in [
        "    assert_eq!(calls, 3);\n    assert!(steps <= CAP, \"{steps}\");\n",
        "    let t = Instant::now();\n    wait(D);\n    assert!(t.elapsed() >= D);\n",
        "    let t = Instant::now();\n    assert!(!(t.elapsed() < D));\n",
        "    assert!(matches!(store.tick(Instant::now()).status, Idle));\n",
        "    let t = Instant::now();\n    let n = count();\n    assert!(n < 10, \"took {:?}\", t.elapsed());\n",
        "    let t = Instant::now();\n    if t.elapsed() > D {\n        break_out();\n    }\n",
        "    let t = Instant::now();\n    let t = 5;\n    assert!(t < 10);\n",
        "    let deadline = Instant::now() + WAIT;\n    wait();\n    assert!(Instant::now() >= deadline);\n",
        "    let start = Instant::now();\n    assert!(start < Instant::now());\n",
    ] {
        assert_eq!(hits(&in_test(body), false), [], "{body}");
    }
}

#[test]
fn code_outside_tests_is_not_flagged() {
    let plain = "fn wait(t: Instant) {\n    assert!(t.elapsed() < LIMIT);\n}\n";
    assert_eq!(hits(plain, false), []);
    assert_eq!(hits(plain, true), [(2, TIME_BOUND)], "every function of a test file is test code");
    let module = format!("#[cfg(test)]\nmod tests {{\n{plain}}}\n");
    assert_eq!(hits(&module, false), [(4, TIME_BOUND)], "a helper in a #[cfg(test)] module is test code");
    let tokio = "#[tokio::test]\nasync fn t() {\n    let t = Instant::now();\n    assert!(t.elapsed() < LIMIT);\n}\n";
    assert_eq!(hits(tokio, false), [(4, TIME_BOUND)]);
}

#[test]
fn a_marker_with_a_reason_covers_its_line_or_the_next() {
    let end_of_line =
        in_test("    let t = Instant::now();\n    assert!(t.elapsed() < LIMIT); // time-bound: allow(measures the cache's own budget)\n");
    assert_eq!(hits(&end_of_line, false), []);
    let alone = in_test(
        "    let t = Instant::now();\n    // time-bound: allow(measures the cache's own budget)\n\n    assert!(\n        t.elapsed() < LIMIT,\n    );\n",
    );
    assert_eq!(hits(&alone, false), []);
    let too_far = in_test(
        "    let t = Instant::now();\n    // time-bound: allow(measures the cache's own budget)\n    work();\n    assert!(t.elapsed() < LIMIT);\n",
    );
    assert_eq!(hits(&too_far, false), [(4, TIME_BOUND_MARKER), (6, TIME_BOUND)]);
}

#[test]
fn a_marker_above_a_test_covers_the_whole_test() {
    let src = "// time-bound: allow(the test measures the decoder's speed)\n/// Docs.\n#[test]\nfn t() {\n    let t = Instant::now();\n    assert!(t.elapsed() < A);\n    assert!(t.elapsed() < B);\n}\n#[test]\nfn u() {\n    let t = Instant::now();\n    assert!(t.elapsed() < A);\n}\n";
    assert_eq!(hits(src, false), [(12, TIME_BOUND)]);
}

#[test]
fn a_marker_between_test_attributes_and_the_signature_covers_the_whole_test() {
    let src = "#[test]\n// time-bound: allow(measures the parser's own budget)\nfn t() {\n    assert!(start.elapsed() < A);\n    assert!(start.elapsed() < B);\n}\n";
    assert_eq!(hits(src, false), []);
}

#[test]
fn a_standalone_marker_skips_block_comments() {
    for comment in ["/** Test docs. */", "/* outer\n   /* nested */\n*/"] {
        let src = format!(
            "// time-bound: allow(measures the parser's own budget)\n{comment}\n#[test]\nfn t() {{\n    assert!(start.elapsed() < A);\n    assert!(start.elapsed() < B);\n}}\n"
        );
        assert_eq!(hits(&src, false), [], "{comment}");
    }
}

#[test]
fn a_marker_works_only_with_a_reason() {
    for marker in ["// time-bound: allow()", "// time-bound: allow( x )", "// time-bound: allow"] {
        let src = in_test(&format!("    let t = Instant::now();\n    assert!(t.elapsed() < LIMIT); {marker}\n"));
        assert_eq!(hits(&src, false), [(4, TIME_BOUND), (4, TIME_BOUND_MARKER)], "{marker}");
    }
}

#[test]
fn a_marker_that_covers_nothing_is_reported() {
    let src = in_test("    // time-bound: allow(nothing below reads the clock)\n    assert_eq!(f(), 1);\n");
    assert_eq!(hits(&src, false), [(3, TIME_BOUND_MARKER)]);
}

#[test]
fn marker_text_in_strings_and_doc_comments_is_not_a_marker() {
    let src = "/// Use `// time-bound: allow(<reason>)`.\n#[test]\nfn t() {\n    let s = \"// time-bound: allow(in a string)\";\n    let r = r#\"// time-bound: allow(in a raw string)\"#;\n    let c = '\"'; /* \" // time-bound: allow(in a block comment) */\n    let t = Instant::now();\n    assert!(t.elapsed() < LIMIT); let q = \"// time-bound: allow(after code, in a string)\";\n}\n";
    assert_eq!(hits(src, false), [(8, TIME_BOUND)]);
    // A raw string may end in a backslash; the marker after it is a real one.
    let backslash =
        "#[test]\nfn t() {\n    let p = r\"C:\\\";\n    assert!(t0.elapsed() < LIMIT); // time-bound: allow(measures the parser's own budget)\n}\n";
    assert_eq!(hits(backslash, false), []);
}

#[test]
fn test_files_are_found_by_path() {
    for path in [
        "crates/a/tests/it/main.rs",
        "crates/a/src/tests.rs",
        "crates/a/src/x_tests.rs",
        "crates/a/src/tests_more/b.rs",
        "crates/a/src/tests_crystal.rs",
        "crates/testkit/src/process.rs",
        "crates/a/benches/b.rs",
    ] {
        assert!(is_test_source(Path::new(path)), "{path}");
    }
    for path in ["crates/a/src/lib.rs", "crates/a/src/contests.rs", "crates/a/src/testing_tools.rs"] {
        assert!(!is_test_source(Path::new(path)), "{path}");
    }
}

/// A folder of its own for this test process, so parallel runs do not share files.
fn tree(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("craft-design-lint-time-bounds-{}", std::process::id())).join(name);
    let _ = std::fs::remove_dir_all(&root);
    for (rel, src) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, src).unwrap();
    }
    root
}

const HELPER: &str = "pub fn wait(t: Instant) {\n    assert!(t.elapsed() < LIMIT);\n}\n";

#[test]
fn regression_binary_roots_and_ordinary_root_named_modules_resolve_children() {
    let root = tree(
        "binary-roots",
        &[
            ("crates/a/src/bin/tool.rs", "#[cfg(test)] mod checks;"),
            ("crates/a/src/bin/checks.rs", HELPER),
            ("crates/b/src/lib.rs", "mod main; mod build; mod lib;"),
            ("crates/b/src/main.rs", "#[cfg(test)] mod checks;"),
            ("crates/b/src/build.rs", "#[cfg(test)] mod checks;"),
            ("crates/b/src/lib/mod.rs", "#[cfg(test)] mod checks;"),
            ("crates/b/src/main/checks.rs", HELPER),
            ("crates/b/src/build/checks.rs", HELPER),
            ("crates/b/src/lib/checks.rs", HELPER),
            ("crates/c/src/bin/nested/main.rs", "#[cfg(test)] mod checks;"),
            ("crates/c/src/bin/nested/checks.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| f.path.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(
        found,
        [
            "crates/a/src/bin/checks.rs",
            "crates/b/src/build/checks.rs",
            "crates/b/src/lib/checks.rs",
            "crates/b/src/main/checks.rs",
            "crates/c/src/bin/nested/checks.rs",
        ]
    );
}

#[test]
fn regression_a_binary_can_also_be_loaded_as_an_ordinary_module() {
    let root = tree(
        "binary-module",
        &[
            ("crates/a/src/bin/launcher.rs", "mod tool;"),
            ("crates/a/src/bin/tool.rs", "#[cfg(test)] mod checks;"),
            ("crates/a/src/bin/checks.rs", HELPER),
            ("crates/a/src/bin/tool/checks.rs", HELPER),
            ("crates/b/src/lib.rs", "mod child;"),
            ("crates/b/src/child/mod.rs", "mod lib; mod main; mod build;"),
            ("crates/b/src/child/lib.rs", "#[cfg(test)] mod checks;"),
            ("crates/b/src/child/main.rs", "#[cfg(test)] mod checks;"),
            ("crates/b/src/child/build.rs", "#[cfg(test)] mod checks;"),
            ("crates/b/src/child/lib/checks.rs", HELPER),
            ("crates/b/src/child/main/checks.rs", HELPER),
            ("crates/b/src/child/build/checks.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| f.path.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(
        found,
        [
            "crates/a/src/bin/checks.rs",
            "crates/a/src/bin/tool/checks.rs",
            "crates/b/src/child/build/checks.rs",
            "crates/b/src/child/lib/checks.rs",
            "crates/b/src/child/main/checks.rs",
        ]
    );
}

#[test]
fn files_declared_by_test_modules_are_test_code() {
    let root = tree(
        "declared",
        &[
            ("crates/a/src/lib.rs", "mod plain;\n#[cfg(test)]\nmod checks;\n#[cfg(test)]\n#[path = \"other/named.rs\"]\nmod renamed;\n"),
            ("crates/a/src/plain.rs", HELPER),
            ("crates/a/src/checks.rs", "mod deeper;\n"),
            ("crates/a/src/checks/deeper.rs", HELPER),
            ("crates/a/src/other/named.rs", HELPER),
            ("crates/a/tests/fixtures/bad.rs", "this is not Rust"),
            ("crates/b/src/lib.rs", "#[cfg(test)] mod /* helpers */ hidden;\n"),
            ("crates/b/src/hidden.rs", HELPER),
            ("crates/c/src/lib.rs", "#[cfg(test)]\nmod // the rest\n    split\n    ;\n"),
            ("crates/c/src/split.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let mut found: Vec<String> = report.findings.iter().map(|f| f.path.to_string_lossy().replace('\\', "/")).collect();
    found.sort();
    assert_eq!(found, ["crates/a/src/checks/deeper.rs", "crates/a/src/other/named.rs", "crates/b/src/hidden.rs", "crates/c/src/split.rs"]);
    assert_eq!(report.files, 9, "the fixtures folder is skipped");
}

#[test]
fn inner_test_attributes_apply_to_the_file_and_its_modules() {
    let src = format!("#![cfg(test)]\nmod helper;\n{HELPER}");
    assert_eq!(hits(&src, false), [(4, TIME_BOUND)]);
    let root =
        tree("inner-test", &[("crates/a/src/lib.rs", "mod checks;\n"), ("crates/a/src/checks.rs", &src), ("crates/a/src/checks/helper.rs", HELPER)]);
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.as_path(), f.line, f.rule)).collect();
    let mut expected = [(Path::new("crates/a/src/checks.rs"), 4, TIME_BOUND), (Path::new("crates/a/src/checks/helper.rs"), 2, TIME_BOUND)];
    expected.sort();
    assert_eq!(found, expected);
}

#[test]
fn path_overrides_resolve_child_modules_beside_the_loaded_file() {
    let root = tree(
        "path-children",
        &[
            ("crates/a/src/lib.rs", "#[cfg(test)]\n#[path = \"relocated.rs\"]\nmod checks;\n#[cfg(test)]\nmod plain;\n"),
            ("crates/a/src/relocated.rs", "mod helper;\n"),
            ("crates/a/src/helper.rs", HELPER),
            ("crates/a/src/relocated/helper.rs", HELPER),
            ("crates/a/src/plain.rs", "mod helper;\n"),
            ("crates/a/src/plain/helper.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.as_path(), f.line, f.rule)).collect();
    assert_eq!(found, [(Path::new("crates/a/src/helper.rs"), 2, TIME_BOUND), (Path::new("crates/a/src/plain/helper.rs"), 2, TIME_BOUND)]);
}

#[test]
fn test_module_declarations_allow_nested_block_comments() {
    let root = tree(
        "nested-comments",
        &[
            ("crates/a/src/lib.rs", "#[cfg(test)] mod /* outer /* inner */ outer */ checks /* outer /* inner */ outer */;\n"),
            ("crates/a/src/checks.rs", HELPER),
        ],
    );
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.as_path(), f.line, f.rule)).collect();
    assert_eq!(found, [(Path::new("crates/a/src/checks.rs"), 2, TIME_BOUND)]);
}

#[test]
fn ambiguous_source_is_parsed_after_the_prefilter_budget_is_spent() {
    let modules = format!("const SAMPLE: &str = r\"{}\";", "mod /* ".repeat(64));
    let clocks = format!("const SAMPLE: &str = r\"now {}\";", ":: /* ".repeat(64));
    let plain = "const SAMPLE: &str = r\"mod /*\";";
    let root =
        tree("prefilter-budget", &[("crates/a/src/modules.rs", &modules), ("crates/a/src/clocks.rs", &clocks), ("crates/a/src/plain.rs", plain)]);
    let report = check_time_bounds(&root).unwrap();
    assert_eq!(report.files, 2);
    assert!(report.findings.is_empty());
}

#[test]
fn files_with_only_module_clock_calls_are_scanned() {
    let relative = "crates/a/tests/wrapper.rs";
    let src = in_test(concat!(
        "    let deadline = motion::now() + WAIT;\n",
        "    assert!(motion::now() < deadline);\n",
        "    assert!(motion:: /* clock source */ now() < deadline);\n",
    ));
    let split = "crates/a/tests/split_wrapper.rs";
    let split_src = in_test("    let deadline = motion:: /* clock source */ now() + WAIT;\n    assert!(motion::\n        now() < deadline);\n");
    let root = tree("module-clock", &[(relative, &src), (split, &split_src)]);
    let report = check_time_bounds(&root).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.as_path(), f.line, f.rule)).collect();
    assert_eq!(found, [(Path::new(split), 4, TIME_BOUND), (Path::new(relative), 4, TIME_BOUND), (Path::new(relative), 5, TIME_BOUND)]);
}

#[test]
fn syntax_errors_are_reported_only_for_files_the_scan_parses() {
    let parsed = "crates/a/tests/parsed.rs";
    let skipped = "crates/a/tests/skipped.rs";
    let root = tree("syntax-errors", &[(parsed, "fn () { motion::now(); }\n"), (skipped, "fn () {}\n")]);
    let report = check_time_bounds(&root).unwrap();
    assert_eq!(report.files, 1);
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.as_path(), f.line, f.rule)).collect();
    assert_eq!(found, [(Path::new(parsed), 1, "parse")]);
}

#[test]
fn the_report_counts_parsed_files_and_recognized_markers() {
    let src = in_test(concat!(
        "    let sample = start.elapsed();\n",
        "    assert!(sample < LIMIT); // time-bound: allow(measures the parser's own budget)\n",
        "    // time-bound: allow\n",
    ));
    let root = tree("report-counts", &[("crates/a/tests/t.rs", &src), ("crates/a/src/lib.rs", "fn helper() {}\n")]);
    let report = check_time_bounds(&root).unwrap();
    assert_eq!(report.files, 1);
    assert_eq!(report.markers, 2);
    let found: Vec<_> = report.findings.iter().map(|f| (f.line, f.rule)).collect();
    assert_eq!(found, [(5, TIME_BOUND_MARKER)]);
}

#[test]
fn oversized_rust_sources_are_reported_before_parsing() {
    let relative = "crates/a/src/lib.rs";
    let root = tree("oversized", &[(relative, "fn f() {}\n")]);
    std::fs::OpenOptions::new().write(true).open(root.join(relative)).unwrap().set_len(16 * 1024 * 1024 + 1).unwrap();
    let report = check_time_bounds(&root).unwrap();
    assert_eq!(report.files, 0);
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.as_path(), f.line, f.rule)).collect();
    assert_eq!(found, [(Path::new(relative), 1, "parse")]);
    assert!(report.findings[0].message.contains("16777217 bytes"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_baseline_fails_when_a_file_rises_and_names_a_file_that_fell() {
    let two = "#[test]\nfn t() {\n    let t = Instant::now();\n    assert!(t.elapsed() < A);\n    assert!(t.elapsed() < B);\n}\n";
    let root = tree("baseline", &[("crates/a/tests/t.rs", two)]);
    let baseline = Baseline::from_report(&check_time_bounds(&root).unwrap());
    assert_eq!(baseline.count("crates/a/tests/t.rs", TIME_BOUND), 2);
    let shown = Path::new("design/time-bounds.toml");

    let (text, code) = render_check(&baseline, &check_time_bounds(&root).unwrap(), shown);
    assert_eq!(code, 0, "{text}");

    std::fs::write(root.join("crates/a/tests/t.rs"), two.replace("    assert!(t.elapsed() < B);\n", "")).unwrap();
    let (text, code) = render_check(&baseline, &check_time_bounds(&root).unwrap(), shown);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("crates/a/tests/t.rs: 1 [time-bound] findings, 2 in design/time-bounds.toml; lower the entry to 1"), "{text}");

    std::fs::write(root.join("crates/a/tests/u.rs"), two).unwrap();
    let (text, code) = render_check(&baseline, &check_time_bounds(&root).unwrap(), shown);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("u.rs:4:5: error[time-bound]: `assert!(t.elapsed() < A)` bounds wall-clock time"), "{text}");
}

#[test]
fn a_flag_in_the_place_of_a_path_is_a_usage_error() {
    const CHILD: &str = "CRAFT_DESIGN_LINT_TIME_BOUNDS_CLI_CHILD";
    if std::env::var_os(CHILD).is_some() {
        for args in [["--write-baseline", "--all"], ["--baseline", "--root"], ["--root", "--all"]] {
            let args: Vec<String> = args.iter().map(ToString::to_string).collect();
            assert_eq!(run_time_bounds(&args).unwrap(), ExitCode::from(2), "{args:?}");
        }
        println!("{CHILD}");
        return;
    }
    let root = tree("cli-path-flags", &[("crates/a/src/lib.rs", "")]);
    let module = module_path!().split_once("::").unwrap().1;
    let test = format!("{module}::a_flag_in_the_place_of_a_path_is_a_usage_error");
    let output =
        Command::new(std::env::current_exe().unwrap()).args(["--exact", &test, "--nocapture"]).env(CHILD, "1").current_dir(&root).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && stdout.contains(CHILD), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    assert!(!root.join("--all").exists());
}

/// The repository's own test code stays within `design/time-bounds.toml`. CI runs the same check on every pull
/// request with `cargo run -p craft-design-lint -- time-bounds`.
#[test]
fn repository_time_bounds_stay_within_the_baseline() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let report = check_time_bounds(&root).unwrap();
    let path = root.join(craft_design_lint::TIME_BOUNDS_BASELINE);
    let (text, code) = render_check(&Baseline::load(&path).unwrap(), &report, &path);
    assert_eq!(code, 0, "{text}");
}
