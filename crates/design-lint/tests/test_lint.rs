//! Integration tests of craft-design-lint: the rules for tests that pass on one system or by luck of timing, or check
//! nothing (`test/temp-path-text` and the other rules of `test-lint`).
//!
//! Every rule has a reject fixture, which must fail with that rule alone, and an accept fixture with the nearest sound
//! tests, which must give no finding.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::{Path, PathBuf};

use craft_design_lint::{
    BUILT_PATH, COMMITTED_TEXT, CONTROL_CLICK, COPIED_SAMPLES, EITHER_OUTCOME, Error, FEATURE_OFF, FONT_TYPE, FREEBSD_LINT, HARNESS, HELD_FOLDER,
    LOGGED_CREDENTIAL, LOST_ERROR, NAME_COUNT, NO_ASSERTION, PRIVATE_MODE, PROCESS_TEXT, RANDOM_SEED, RANDOM_SOURCE, REPLAY_COUNT, ROOT_UNCHECKED,
    SAVE_KEY, SHORT_LIMIT, SILENT_SKIP, SLEEP, SOCKET_WAIT, SYSTEM_HELPER, SYSTEM_UNWRAP, TEMP_PATH_TEXT, TEST_LINT_BASELINE, TEST_MARKER,
    THREAD_JOBS, THREAD_SPAWN, UNFLUSHED, VISIBLE_CENTER, WAITING_PLACES, WHEEL_FOCUS, WINDOW_OS, analyze_tests, check_tests,
};

/// Each rule, its fixture's name, and the lines it reports in the reject fixture.
const RULES: [(&str, &str, &[usize]); 20] = [
    (BUILT_PATH, "built-path.rs", &[3, 7, 9, 10, 18, 24, 31, 36, 44, 45, 52, 58]),
    (SILENT_SKIP, "silent-skip.rs", &[12, 20, 29, 34, 38, 45, 51, 59, 66, 75, 83, 91, 109, 114, 127, 136, 147, 156, 165, 189, 198]),
    (LOST_ERROR, "lost-error.rs", &[5, 6, 7, 9, 10, 11, 13, 14, 15, 17, 22, 26, 27, 33, 35]),
    (EITHER_OUTCOME, "either-outcome.rs", &[5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 19, 25]),
    (TEMP_PATH_TEXT, "temp-path-text.rs", &[15, 16, 26, 35]),
    (COMMITTED_TEXT, "committed-text.rs", &[15, 20, 26, 32, 38, 39, 44]),
    (THREAD_JOBS, "thread-jobs.rs", &[4, 42, 50, 64, 72]),
    (CONTROL_CLICK, "control-click.rs", &[14, 25, 33, 41, 51, 58, 69]),
    (NO_ASSERTION, "no-assertion.rs", &[8, 13, 22, 25, 30, 38, 43, 48, 57, 63]),
    (SLEEP, "sleep.rs", &[7, 13, 17, 22, 32, 33, 43, 52]),
    (SHORT_LIMIT, "short-limit.rs", &[12, 23, 32, 49, 58, 59, 60, 69, 71, 82, 89, 97, 116, 117]),
    (SAVE_KEY, "save-key.rs", &[8, 17, 18, 19, 26, 28, 33, 39, 46, 51, 58]),
    (NAME_COUNT, "name-count.rs", &[8, 19, 20, 26, 28, 37, 39, 40, 42, 52, 54, 58, 66, 68, 73, 75]),
    (VISIBLE_CENTER, "visible-center.rs", &[11, 20, 25, 27, 28, 29, 30, 31, 33, 35, 42, 44, 46, 48, 50, 52]),
    (WINDOW_OS, "window-os.rs", &[6, 15, 22, 29, 54, 70, 79, 88, 105, 113, 123]),
    (
        WHEEL_FOCUS,
        "wheel-focus.rs",
        &[
            10, 22, 32, 40, 50, 82, 106, 119, 122, 137, 142, 153, 191, 201, 216, 227, 237, 251, 261, 270, 273, 294, 297, 301, 324, 328, 332, 346,
            351, 356, 372, 383, 393, 396, 417, 436, 441, 457, 461, 466, 478, 481, 484, 488, 514, 523, 527, 543, 547, 560, 563, 566, 603, 606, 624,
            627, 630, 652, 667, 670, 683, 696,
        ],
    ),
    (SYSTEM_HELPER, "system-helper.rs", &[3, 16, 19, 32, 43]),
    (REPLAY_COUNT, "replay-count.rs", &[27, 49, 66]),
    (SOCKET_WAIT, "socket-wait.rs", &[12, 27, 28, 41, 50]),
    (RANDOM_SEED, "random-seed.rs", &[7, 8, 9, 10, 11, 11, 18, 19, 20, 21, 27, 33, 35, 42, 43, 51, 62, 62, 63, 69, 79, 87, 96, 106, 118, 131, 140]),
];

fn fixture(dir: &str, name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test-lint").join(dir).join(name)).unwrap()
}

/// The rule and line of every finding in a test file of `crates/x`, where a checkout may convert every file but those
/// in `fixed`.
fn hits(src: &str, fixed: &[&str]) -> Vec<(&'static str, usize)> {
    let converts = |path: &Path| !fixed.contains(&path.to_string_lossy().replace('\\', "/").as_str());
    analyze_tests(src, Path::new("crates/x/tests/it/t.rs"), true, &converts).into_iter().map(|f| (f.rule, f.line)).collect()
}

#[test]
fn every_reject_fixture_fails_with_its_rule() {
    let mut wrong = Vec::new();
    for (rule, name, lines) in RULES {
        // `include_str!` resolves from the file's folder, `crates/x/tests/it`.
        let src = fixture("reject", name).replace("\"../../../docs", "\"../../../../docs");
        let expected: Vec<_> = lines.iter().map(|&line| (rule, line)).collect();
        let found = hits(&src, &[]);
        if found != expected {
            wrong.push(format!("{name}: expected {expected:?}, found {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn accept_fixtures_give_no_finding() {
    for (_, name, _) in RULES {
        assert_eq!(hits(&fixture("accept", name), &[]), [], "{name}");
    }
}

#[test]
fn a_root_that_sends_the_wheel_by_the_pointer_passes() {
    let src = fixture("accept", "wheel-focus-by-pointer.rs");
    assert_eq!(hits(&src, &[]), []);
    assert_eq!(hits(&src.replace(".pointer_scoped_field_wheel(true)", ""), &[]), [(WHEEL_FOCUS, 8)]);
    assert_eq!(hits(&src.replace("(true)", "(false)"), &[]), [(WHEEL_FOCUS, 8)]);
    assert_eq!(hits(&src.replace("(true)", "(pointer_scoped)"), &[]), []);
}

#[test]
fn a_root_that_sends_the_wheel_by_the_pointer_covers_its_own_tests() {
    let src = fixture("reject", "wheel-focus-by-pointer.rs");
    assert_eq!(hits(&src, &[]), [(WHEEL_FOCUS, 19)]);
    assert_eq!(hits(&src.replace("= scoped()", "= mount(Rig::scoped)"), &[]), [(WHEEL_FOCUS, 19)]);
}

#[test]
fn a_file_that_scrolls_with_a_trackpad_alone_is_checked() {
    let src = fixture("accept", "wheel-focus-by-pointer.rs").replace(".pointer_scoped_field_wheel(true)", "");
    let src = src.replace("wheel_lines", "trackpad").replace("wheel", "scroll");
    assert_eq!(hits(&src, &[]), [(WHEEL_FOCUS, 8)]);
}

#[test]
fn a_committed_file_with_fixed_line_endings_can_be_compared() {
    let src = fixture("reject", "committed-text.rs").replace("\"../../../docs", "\"../../../../docs");
    assert_eq!(hits(&src, &["docs/color-tokens.md"]), []);
}

/// Two committed files match on every checkout only when a checkout converts both or neither.
#[test]
fn two_committed_files_need_the_same_line_endings() {
    let test = |right: &str| format!("#[test]\nfn t() {{\n    let other = {right};\n    assert_eq!(include_str!(\"a.txt\"), other);\n}}\n");
    let (a, b) = ("crates/x/tests/it/a.txt", "crates/x/tests/it/b.txt");
    for right in ["include_str!(\"b.txt\")", "upper(include_str!(\"b.txt\"))"] {
        let src = test(right);
        assert_eq!(hits(&src, &[]), [], "{right}");
        assert_eq!(hits(&src, &[a, b]), [], "{right}");
        assert_eq!(hits(&src, &[b]), [(COMMITTED_TEXT, 4)], "{right}");
    }
    assert_eq!(hits(&test("include_str!(\"b.txt\")"), &[a]), [(COMMITTED_TEXT, 4)]);
}

#[test]
fn code_outside_tests_is_not_checked() {
    let src = "pub fn pause() {\n    std::thread::sleep(WAIT);\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        std::thread::sleep(WAIT);\n        assert!(done());\n    }\n}\n";
    let found: Vec<_> = analyze_tests(src, Path::new("crates/x/src/lib.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect();
    assert_eq!(found, [(SLEEP, 9)]);
}

#[test]
fn a_built_path_outside_tests_is_not_checked() {
    let program = "fn cli() -> &'static str {\n    env!(\"CARGO_BIN_EXE_my-cli\")\n}\n";
    assert_eq!(hits_at("crates/x/src/lib.rs", program), []);
    assert_eq!(hits_at("crates/x/src/lib.rs", &format!("#[cfg(test)]\nmod tests {{\n{program}}}\n")), [(BUILT_PATH, 4)]);
}

/// The binary has a name in the message only when the code has it in one piece.
#[test]
fn a_built_path_finding_names_the_replacement() {
    let messages = |path: &str| {
        let src = format!("fn cli() -> &'static str {{\n    env!({path})\n}}\n");
        let found = analyze_tests(&src, Path::new("crates/x/tests/it/t.rs"), true, &|_| true);
        found.into_iter().map(|f| (f.rule, f.message.split('`').nth(1).unwrap().to_owned())).collect::<Vec<_>>()
    };
    let replacement = |name: &str| [(BUILT_PATH, format!("craft_testkit::bin_path!(\"{name}\")"))];
    assert_eq!(messages("\"CARGO_BIN_EXE_my-cli\""), replacement("my-cli"));
    assert_eq!(messages("concat!(\"CARGO_BIN_EXE_\", \"my-cli\")"), replacement("name"));
}

/// A malformed key panics wherever it runs, and a component's own key runs in every test that shows it.
#[test]
fn a_save_key_outside_tests_is_checked() {
    let src = "pub fn place() -> SaveKey {\n    SaveKey::new(\"place\")\n}\n\npub fn kept() -> SaveKey {\n    // test/save-key: allow(the caller expects the panic)\n    SaveKey::new(\"kept\")\n}\n";
    let found: Vec<_> = analyze_tests(src, Path::new("crates/x/src/lib.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect();
    assert_eq!(found, [(SAVE_KEY, 2)]);
}

/// The rule and line of every finding in the file at `path`, which is not test code.
fn hits_at(path: &str, src: &str) -> Vec<(&'static str, usize)> {
    analyze_tests(src, Path::new(path), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
}

/// The functions in a `proptest!` are tests, also where nothing around it says so.
#[test]
fn a_property_outside_test_code_is_checked() {
    let src = "pub fn key() -> u8 {\n    rand::random()\n}\n\nproptest! {\n    #[test]\n    fn t(v in 0..9) {\n        prop_assert!(accepts(v, rand::random()));\n    }\n}\n";
    for (check, rule) in [
        ("prop_assert!(accepts(v, rand::random()));", RANDOM_SEED),
        ("prop_assert!(read(v).is_ok());", LOST_ERROR),
        ("prop_assert!(read(v).is_ok() || read(v).is_err());", EITHER_OUTCOME),
        ("if std::env::var_os(\"TOOL\").is_none() { return Ok(()); }", SILENT_SKIP),
    ] {
        let src = src.replace("prop_assert!(accepts(v, rand::random()));", check);
        assert_eq!(hits_at("crates/x/src/lib.rs", &src), [(rule, 8)], "{check}");
        assert_eq!(hits_at("crates/x/src/lib.rs", &src.replace("proptest!", "keys!")), [], "{check}");
    }
}

/// A `proptest!` in a test takes its property as a closure, alone or after a configuration.
#[test]
fn a_property_that_is_a_closure_is_checked() {
    for (config, end) in [("", ";"), ("ProptestConfig::with_cases(9), ", "")] {
        for (check, rule) in [
            ("prop_assert!(read(v).is_ok());", LOST_ERROR),
            ("prop_assert!(read(v).is_ok() || read(v).is_err());", EITHER_OUTCOME),
            ("if std::env::var_os(\"TOOL\").is_none() { return Ok(()); }", SILENT_SKIP),
            ("if Command::new(\"tool\").status().is_ok() { prop_assert!(reads(v)); }", SILENT_SKIP),
        ] {
            let property = format!("proptest!({config}|(v in 0..9)| {{\n        {check}\n        prop_assert!(works(v));\n    }}){end}");
            let src = format!("#[test]\nfn t() {{\n    {property}\n}}\n");
            assert_eq!(hits(&src, &[]), [(rule, 4)], "{config}{check}");
        }
    }
}

/// The `test/silent-skip` findings in a test file.
fn silent_skips(src: &str) -> Vec<(&'static str, usize)> {
    hits(src, &[]).into_iter().filter(|&(rule, _)| rule == SILENT_SKIP).collect()
}

/// A printed text tells about a skip when `scripts/early-tests.py` lists a test that prints it. A value that is printed before
/// the word is a number, and one with its quotes is a text.
#[test]
fn a_skip_line_has_a_word_that_the_list_of_early_tests_takes() {
    let found = |line: &str| {
        let print = format!("        eprintln!({line:?});\n        return;\n    }}\n    assert_eq!(version(), 3);\n}}\n");
        hits(&format!("#[test]\nfn t() {{\n    if std::env::var_os(\"TOOL\").is_none() {{\n{print}"), &[])
    };
    for line in [
        "SKIPPED: no tool",
        "no tool, skipping this test",
        "no tool: Skipped.",
        "SKIP no tool",
        "skipped: 3 files need a tool",
        "a\nSKIPPED",
        "found 3\nSKIPPED: no tool",
        "skipped {name}",
        "{name}: skipped",
        "{text:?} skipped",
        "fonts={count} skipped",
    ] {
        assert_eq!(found(line), [], "{line}");
    }
    for line in [
        "no tool",
        "skip",
        "unskipped",
        "3 skipped",
        "skipped 3 files",
        "1,200 skipped",
        "{count} skipped",
        "{passed} passed, {count}, skipped",
        "TOOL=1 forbids skipping",
        "skipping forbids",
    ] {
        assert_eq!(found(line), [(SILENT_SKIP, 5)], "{line}");
    }
}

/// A condition goes by the value that a local has there.
#[test]
fn a_silent_skip_goes_by_the_last_value_of_a_local() {
    let asked = "std::env::var_os(\"TOOL\")";
    for (code, silent) in [
        (format!("let tool = {asked};"), true),
        (format!("let tool = made(); let tool = {asked};"), true),
        (format!("let tool = {asked}; let tool = made();"), false),
        (format!("let tool; tool = {asked};"), true),
        (format!("let mut tool = {asked}; tool = made();"), false),
        (format!("let (name, tool) = (\"tool\", {asked});"), true),
        (format!("#[cfg(unix)] let tool = {asked}; #[cfg(not(unix))] let tool = None;"), true),
        (format!("let tool = {asked}.unwrap();"), false),
        (format!("let tool = {asked}.unwrap_or_else(|| panic!(\"no tool\"));"), false),
        (format!("let tool = {asked}.unwrap_or_else(|| made());"), true),
        (format!("let find = || {asked}; let tool = find();"), true),
        (format!("let find = || {asked}; let tool = made();"), false),
        ("let tool = made().and_then(std::env::var_os);".to_owned(), true),
        ("let tool = made().and_then(std::env::var_os).unwrap();".to_owned(), false),
        (format!("let tool = {asked}.expect(\"no tool\");"), false),
        ("let tool = std::env::var(\"TOOL\").unwrap_err();".to_owned(), false),
        ("let tool = Path::new(\"tool\").exists().then(made).unwrap();".to_owned(), false),
        ("let tool = find(std::env::var_os);".to_owned(), true),
        (format!("let tool = pick!({asked});"), true),
        (format!("let tool = made().or({asked});"), true),
        (format!("let tool = Some({asked}).flatten();"), true),
        (format!("let [tool, other] = [{asked}, None];"), true),
        (format!("let tool = unsafe {{ {asked} }};"), true),
        (format!("let tool = if slow() {{ {asked} }} else {{ None }};"), true),
        (format!("let tool = if slow() {{ None }} else {{ {asked} }};"), true),
        (format!("let tool = match mode() {{ 0 => {asked}, _ => None }};"), true),
        (format!("let tool = match {asked} {{ Some(tool) => Some(tool), None => made() }};"), true),
        (format!("let find = || {{ return {asked}; }}; let tool = find();"), true),
        // The local of a block ends with it. A local outside keeps the value that it gets there.
        (format!("let tool = {asked}; {{ let tool = made(); note(tool); }}"), true),
        (format!("let tool = made(); {{ let tool = {asked}; note(tool); }}"), false),
        (format!("let mut tool = made(); {{ let mut tool = made(); tool = {asked}; }}"), false),
        (format!("let mut tool = made(); {{ tool = {asked}; }}"), true),
        (format!("let mut tool = {asked}; if slow() {{ tool = made(); }}"), true),
        (format!("let mut tool = {asked}; {{ tool = made(); }}"), false),
        (format!("let tool = {asked}; {{ let tool; tool = made(); note(tool); }}"), true),
        (format!("let tool = {{ let tool = {asked}; tool }};"), true),
        ("let tool = { let tool = made(); tool };".to_owned(), false),
        // Each of these can leave the second value out.
        (format!("let mut tool = {asked}; #[cfg(windows)] tool = made();"), true),
        (format!("let mut tool = {asked}; #[cfg(windows)] {{ tool = made(); }}"), true),
        (format!("let mut tool = {asked}; 'set: {{ if slow() {{ break 'set; }} tool = made(); }}"), true),
        (format!("let mut tool = {asked}; for _ in turns() {{ tool = made(); }}"), true),
        (format!("let mut tool = {asked}; let mut set = || tool = made(); set();"), true),
        (format!("let mut tool = {asked}; let Some(_) = name() else {{ tool = made(); panic!(\"no name\") }};"), true),
        (format!("let mut tool = {asked}; let _ = slow() && {{ tool = made(); true }};"), true),
        (format!("let mut tool = {asked}; let _ = slow() || {{ tool = made(); true }};"), true),
        // The left side always runs, and so do both sides of any other operator.
        (format!("let mut tool = {asked}; let _ = {{ tool = made(); true }} && slow();"), false),
        (format!("let mut tool = {asked}; let _ = slow() == {{ tool = made(); true }};"), false),
    ] {
        let src = format!("#[test]\nfn t() {{\n    {code}\n    let Some(tool) = tool else {{ return }};\n    assert_eq!(version(tool), 3);\n}}\n");
        assert_eq!(hits(&src, &[]), if silent { vec![(SILENT_SKIP, 4)] } else { Vec::new() }, "{code}");
    }
}

/// The code for a condition tells about a skip when it prints the line each time, or where the machine lacks something.
#[test]
fn a_silent_skip_can_have_a_line_that_its_condition_does_not_always_print() {
    for (value, silent) in [
        ("LINE ASKED", false),
        ("if verbose() { LINE } ASKED", true),
        ("if verbose() { LINE } else { LINE } ASKED", false),
        ("match ASKED { Some(tool) => Some(tool), None => { LINE None } }", false),
        ("let Some(found) = ASKED else { LINE return; }; Some(found)", false),
        ("let found = ASKED; if found.is_none() { LINE } found", false),
        ("let found = ASKED; if found.is_none() && verbose() { LINE } found", true),
        ("let found = ASKED; if verbose() { if found.is_none() { LINE } } found", true),
        ("ASKED.or_else(|| { LINE None })", false),
        ("ASKED.or_else(|| { if verbose() { LINE } None })", true),
        ("if installed() { ASKED } else { LINE None }", false),
        ("if verbose() { tell(); } ASKED", true),
    ] {
        let value = value.replace("LINE", "eprintln!(\"SKIPPED: no tool\");").replace("ASKED", "std::env::var_os(\"TOOL\")");
        let test = format!(
            "#[test]\nfn t() {{\n    let tool = {{ {value} }};\n    let Some(tool) = tool else {{ return }};\n    assert!(works(tool));\n}}\n"
        );
        let helpers = "fn installed() -> bool {\n    Path::new(\"tool\").exists()\n}\n\nfn tell() {\n    eprintln!(\"SKIPPED: no tool\");\n}\n";
        assert_eq!(hits(&(test + helpers), &[]), if silent { vec![(SILENT_SKIP, 4)] } else { Vec::new() }, "{value}");
    }
}

/// A variable is no call of the helper with its name, also when that helper gives the variable its value.
#[test]
fn a_silent_skip_tells_a_variable_from_the_helper_of_its_name() {
    let test = "#[test]\nfn t() {\n    if !is_there() {\n        return;\n    }\n    assert_eq!(version(), 3);\n}\n\n";
    let tool = "fn tool() -> Option<u8> {\n    eprintln!(\"SKIPPED: no tool\");\n    None\n}\n\n";
    for (code, silent) in [
        ("let tool = made(); note(tool);", true),
        ("let tool = made(); note!(tool);", true),
        ("note!(name.tool); let tool = made(); note(tool);", true),
        ("for tool in made() { note(tool); }", true),
        ("if let Some(tool) = made() { note(tool); }", true),
        ("match made() { Some(tool) => note(tool), None => {} }", true),
        ("made().into_iter().for_each(|tool| note(tool));", true),
        ("let tool = tool(); note(tool);", false),
        ("for tool in tool() { note(tool); }", false),
        ("if let Some(tool) = tool() { note(tool); }", false),
        ("note!(tool());", false),
        ("note!(tool()); let tool = made(); note(tool);", false),
    ] {
        let src = format!("{test}{tool}fn is_there() -> bool {{\n    {code}\n    std::env::var_os(\"TOOL\").is_some()\n}}\n");
        assert_eq!(hits(&src, &[]), if silent { vec![(SILENT_SKIP, 4)] } else { Vec::new() }, "{code}");
    }
}

/// A property's parameters are variables, even when a helper of the file has the same name.
#[test]
fn a_silent_skip_tells_a_property_parameter_from_the_helper_of_its_name() {
    let function = "fn input() -> bool { std::env::var_os(\"TOOL\").is_none() }\n\nproptest! {\n    #[test]\n    fn t(PARAMETERS) {\n        if CONDITION { return Ok(()); }\n        prop_assert!(works());\n    }\n}\n";
    let closure = "fn input() -> bool { std::env::var_os(\"TOOL\").is_none() }\n\n#[test]\nfn t() {\n    proptest!(|(PARAMETERS)| {\n        if CONDITION { return Ok(()); }\n        prop_assert!(works());\n    });\n}\n";
    for (parameters, condition, silent) in [
        ("input in any::<bool>()", "is_empty(input)", false),
        ("mut input in any::<bool>()", "is_empty(input)", false),
        ("(input, v) in pairs()", "is_empty(input)", false),
        ("v in 0..9, input: bool,", "is_empty(input)", false),
        ("v in 0..9", "is_empty(input())", true),
    ] {
        for form in [function, closure] {
            let src = form.replace("PARAMETERS", parameters).replace("CONDITION", condition);
            assert_eq!(hits(&src, &[]), if silent { vec![(SILENT_SKIP, 6)] } else { Vec::new() }, "{src}");
        }
    }
}

/// A test that checks something or prints the line before it returns passes, unless a condition can leave that out too.
#[test]
fn a_silent_skip_can_have_a_check_or_a_line_that_does_not_always_run() {
    let src = "fn same(a: u8) {\n    assert_eq!(a, 3);\n}\n\n#[test]\nfn t() {\n    if std::env::var_os(\"TOOL\").is_none() {\n        CODE\n        return;\n    }\n    assert_eq!(version(), 3);\n}\n";
    for (code, silent) in [
        ("assert!(works());", false),
        ("same(3);", false),
        ("fail(\"no tool\");", false),
        ("todo!();", false),
        ("unimplemented!();", false),
        ("unreachable!();", false),
        ("assert_same(3);", false),
        ("tool.assert_gone();", false),
        ("each!(a in made() => assert!(a));", false),
        // A word that only contains `assert`, and a method of the code under test.
        ("reassert(3);", true),
        ("panel.fail(\"no tool\");", true),
        // None of these calls the function.
        ("let same = made(); note(same);", true),
        ("let _ = same;", true),
        ("fn inner() { assert!(works()); }", true),
        ("for a in made() { same(a); }", false),
        ("if slow() { assert!(works()); }", true),
        ("if slow() { same(3); } else if fast() { same(4); }", true),
        ("if slow() { same(3); } else { same(4); }", false),
        ("if std::env::var_os(\"REQUIRED\").is_some() { panic!(\"no tool\"); }", true),
        ("if slow() { eprintln!(\"SKIPPED: no tool\"); }", true),
        ("if slow() { note(); } else { eprintln!(\"SKIPPED: no tool\"); }", true),
        ("if slow() { eprintln!(\"SKIPPED: slow\"); } else { eprintln!(\"SKIPPED: no tool\"); }", false),
        ("if slow() { same(3); } else { eprintln!(\"SKIPPED: no tool\"); }", false),
        ("if slow() { if fast() { same(3); } } else { same(4); }", true),
        ("if slow() { return Err(slow()); } else { same(3); }", false),
        ("if slow() { panic!(\"slow\"); } else { same(3); }", false),
        ("match made() { Some(a) => same(a), None => {} }", true),
        ("match made() { Some(a) => same(a), None => eprintln!(\"SKIPPED: no tool\") }", false),
        ("loop { match made() { Some(_) => break, None => continue } }", true),
        ("for a in made() { if a > 3 { same(a); } }", true),
        ("for a in made() { if a > 3 { same(a); } else { same(4); } }", false),
        ("for a in made() { if a > 3 { return Err(a); } else { same(a); } }", false),
        ("for a in made() { if a > 3 { continue; } else { same(a); } }", true),
        // A `return` in a loop or behind a `break` need not run, and nothing comes after a `loop` that no `break` leaves.
        ("if slow() { for a in made() { return Err(a); } } else { same(3); }", true),
        ("if slow() { while made() { return Err(3); } } else { same(3); }", true),
        ("if slow() { loop { if made() { break; } return Err(3); } } else { same(3); }", true),
        ("if slow() { 'a: { if made() { break 'a; } return Err(3); } } else { same(3); }", true),
        ("'a: { if slow() { break 'a; } else { same(3); } }", true),
        ("if slow() { loop { if made() { return Err(3); } } } else { same(3); }", false),
        ("if slow() { loop { if made() { break; } } } else { same(3); }", true),
        ("made().iter().for_each(|a| same(a));", false),
        ("made().iter().for_each(|a| if a > 3 { same(a); });", true),
        ("made().iter().for_each(|a| { if a > 3 { return; } else { same(a); } });", true),
        ("let Some(a) = made() else { eprintln!(\"SKIPPED: none\"); return; };", true),
        ("let a = if slow() { eprintln!(\"SKIPPED: slow\"); 1 } else { 2 };", true),
        ("if slow() { note(); } eprintln!(\"SKIPPED: no tool\");", false),
    ] {
        assert_eq!(hits(&src.replace("CODE", code), &[]), if silent { vec![(SILENT_SKIP, 9)] } else { Vec::new() }, "{code}");
    }
}

/// Some checks need root and others a user with fewer rights, so both answers leave checks out. A tool that is missing is
/// the case that the part behind `!works()` checks.
#[test]
fn a_silent_skip_goes_by_both_answers_about_the_users_rights() {
    let works = "Command::new(\"tool\").status().is_ok()";
    for (condition, silent) in [
        ("geteuid().is_root()", true),
        ("!geteuid().is_root()", true),
        ("!rustix::process::geteuid().is_root()", true),
        ("getuid() == 0", true),
        ("!(getuid() == 0)", true),
        ("geteuid().as_raw() == 0", true),
        ("!(geteuid().as_raw() == 0)", true),
        ("current_user().is_root()", true),
        ("!current_user().is_root()", true),
        ("slow() && !geteuid().is_root()", true),
        ("let Some(user) = made() && !geteuid().is_root()", true),
        (works, true),
        (&format!("!{works}"), false),
    ] {
        let part = format!("#[test]\nfn t() {{\n    if {condition} {{\n        assert_eq!(version(), 3);\n    }}\n}}\n");
        assert_eq!(hits(&part, &[]), if silent { vec![(SILENT_SKIP, 3)] } else { Vec::new() }, "{condition}");
    }
    for condition in ["geteuid().is_root()", "!geteuid().is_root()"] {
        for branch in ["{", "{ note(); } else {"] {
            let helper = format!(
                "fn same() {{\n    if {condition} {branch}\n        return;\n    }}\n    assert_eq!(version(), 3);\n}}\n\n#[test]\nfn t() {{\n    same();\n}}\n"
            );
            assert_eq!(hits(&helper, &[]), [(SILENT_SKIP, 3)], "{condition} {branch}");
        }
    }
}

/// An alias can stand for the `Result` of a test, and a helper whose `Result` holds no value can tell what is missing.
#[test]
fn a_silent_skip_is_found_whatever_the_return_type_is_called() {
    let alias = "type TestResult = Result<(), String>;\n\n#[test]\nfn t() -> TestResult {\n    if std::env::var_os(\"TOOL\").is_none() {\n        return Ok(());\n    }\n    assert_eq!(version(), 3);\n    Ok(())\n}\n";
    assert_eq!(hits(alias, &[]), [(SILENT_SKIP, 6)]);
    let helper = "fn probe() -> Result<(), String> {\n    Command::new(\"tool\").status().map(|_| ()).map_err(|e| e.to_string())\n}\n\n#[test]\nfn t() {\n    if probe().is_err() {\n        return;\n    }\n    assert_eq!(version(), 3);\n}\n";
    assert_eq!(hits(helper, &[]), [(SILENT_SKIP, 8)]);
}

/// A part does not run when its link cannot be made, so a line in it is not printed then. What runs for the error is no part.
#[test]
fn a_silent_skip_of_a_part_needs_a_line_outside_it() {
    let src = "fn say() {\n    eprintln!(\"SKIPPED: no link\");\n}\n\n#[test]\nfn t() {\n    CODE\n}\n";
    let link = "std::os::unix::fs::symlink(\"a\", \"b\")";
    for (code, silent) in [
        (format!("if {link}.is_ok() {{ assert_eq!(links(), 1); }}"), true),
        (format!("if let Ok(()) = {link} {{ assert_eq!(links(), 1); }}"), true),
        (format!("if {link}.is_ok() {{ assert_eq!(links(), 1); eprintln!(\"SKIPPED: no link\"); }}"), true),
        (format!("if {link}.is_ok() {{ say(); assert_eq!(links(), 1); }}"), true),
        (format!("if {link}.is_ok() {{ assert_eq!(links(), 1); }} else {{ say(); }}"), false),
        (format!("if let Err(e) = {link} {{ assert_eq!(e.kind(), PermissionDenied); }}"), false),
    ] {
        assert_eq!(hits(&src.replace("CODE", &code), &[]), if silent { vec![(SILENT_SKIP, 7)] } else { Vec::new() }, "{code}");
    }
}

/// The test kit's `craft_fonts_cover` prints nothing. A file's own `skip` counts when it prints the line.
#[test]
fn a_silent_skip_tells_the_functions_of_the_test_kit_apart() {
    for (call, silent) in
        [("craft_fonts_cover(\"abc\", &[])", true), ("craft_fonts(false, false)", false), ("skip(\"no fonts\", REQUIRED_VAR)", false)]
    {
        let src = format!(
            "#[test]\nfn t() {{\n    if std::env::var_os(\"FONTS\").is_none() && !craft_testkit::skip::{call} {{\n        return;\n    }}\n    assert_eq!(glyphs(), 3);\n}}\n"
        );
        assert_eq!(hits(&src, &[]), if silent { vec![(SILENT_SKIP, 4)] } else { Vec::new() }, "{call}");
    }

    let src = "use craft_testkit::skip::skip;\n\n#[test]\nfn t() {\n    GUARD {\n        return;\n    }\n    assert_eq!(version(), 3);\n}\n";
    let local = src.replace("GUARD", "let skip = std::env::var_os(\"TOOL\").is_none(); if skip");
    let call = src.replace("GUARD {", "if std::env::var_os(\"TOOL\").is_none() {\n        skip(\"no tool\", REQUIRED_VAR);");
    assert_eq!(hits(&local, &[]), [(SILENT_SKIP, 6)]);
    assert_eq!(hits(&call, &[]), []);

    let src = "fn skip() -> bool { LINE std::env::var_os(\"TOOL\").is_none() }\n\n#[test]\nfn t() {\n    if skip() { return; }\n    assert_eq!(version(), 3);\n}\n";
    for (line, silent) in [("", true), ("eprintln!(\"SKIPPED: no tool\");", false)] {
        assert_eq!(hits(&src.replace("LINE", line), &[]), if silent { vec![(SILENT_SKIP, 5)] } else { Vec::new() }, "{line}");
    }
}

/// A test that has done its checks may return without a line. It may not when a check is left, or when it has none.
#[test]
fn a_silent_skip_can_follow_the_last_check() {
    let src = "fn same() {\n    assert_eq!(version(), 3);\n}\n\n#[test]\nfn t() {\n    BEFORE\n    let Some(file) = std::env::var_os(\"DUMP\") else { return };\n    std::fs::write(file, dump()).unwrap();\n    AFTER\n}\n";
    let check = "assert_eq!(version(), 3);";
    let in_loop = "for part in parts() { assert_eq!(part, 3); if std::env::var_os(\"ALL\").is_none() { return; } }";
    // The last check of a branch, before the `return` and after it.
    let done = "assert_eq!(version(), 3); if std::env::var_os(\"ALL\").is_none() { return; } note();";
    let left = "if std::env::var_os(\"ALL\").is_none() { return; } assert_eq!(version(), 3);";
    let cases: [(&str, &str, &[usize]); 18] = [
        (check, "", &[]),
        ("same();", "", &[]),
        (check, check, &[8]),
        (check, "same();", &[8]),
        ("if slow() { same(); }", "", &[8]),
        ("if slow() { same(); } else { note(); }", "", &[8]),
        ("if slow() { same(); } else { same(); }", "", &[]),
        ("{ assert_eq!(version(), 3); if std::env::var_os(\"ALL\").is_none() { return; } note(); }", "", &[]),
        ("", "", &[8]),
        (in_loop, "", &[7]),
        ("if slow() { DONE } else { same(); }", "", &[]),
        ("if slow() { same(); } else { DONE }", "", &[]),
        ("if let Some(part) = first() { DONE } else { same(); }", "", &[]),
        ("match mode() { 0 => { DONE } _ => same(), }", "", &[]),
        ("if slow() { LEFT } else { same(); }", "", &[7]),
        ("if slow() { DONE } else { same(); }", "same();", &[7, 8]),
        ("same(); { if std::env::var_os(\"ALL\").is_none() { return; } note(); }", "", &[]),
        ("same(); { if std::env::var_os(\"ALL\").is_none() { return; } note(); }", "same();", &[7, 8]),
    ];
    for (before, after, lines) in cases {
        let before = before.replace("DONE", done).replace("LEFT", left);
        let expected: Vec<_> = lines.iter().map(|&line| (SILENT_SKIP, line)).collect();
        assert_eq!(hits(&src.replace("BEFORE", &before).replace("AFTER", after), &[]), expected, "{before} / {after}");
    }
}

/// A `continue` leaves out checks in the rest of the turn of its loop, which a label can name. Checks before the condition
/// or after that loop still run, and a condition around the loop is no reason for the `continue`.
#[test]
fn a_silent_skip_of_a_turn_goes_by_its_remaining_checks() {
    let failed = "std::os::unix::fs::symlink(\"a\", \"b\").is_err()";
    let found = |code: &str| {
        let code = code.replace("CHECK", "assert_eq!(version(), 3);").replace("FAILED", failed);
        let src = format!("#[test]\nfn t() {{\n    {code}\n}}\n");
        hits(&src, &[]).into_iter().filter(|&(rule, _)| rule == SILENT_SKIP).collect::<Vec<_>>()
    };
    for (checked, silent) in [
        ("for part in parts() { CHECK if FAILED { continue; } work(part); }", "for part in parts() { if FAILED { continue; } CHECK work(part); }"),
        (
            "for part in parts() { while ready() { CHECK if FAILED { continue; } work(part); } CHECK }",
            "'outer: for part in parts() { while ready() { CHECK if FAILED { continue 'outer; } work(part); } CHECK }",
        ),
        ("loop { CHECK if FAILED { continue; } work(); break; }", "loop { if FAILED { continue; } work(); break; }"),
        (
            "CHECK 'outer: for part in parts() { for item in part { if FAILED { continue 'outer; } work(item); } } CHECK",
            "'outer: for part in parts() { for item in part { if FAILED { continue 'outer; } work(item); } CHECK }",
        ),
        ("for part in parts() { if FAILED { continue; } work(part); } CHECK", "for part in parts() { if FAILED { continue; } work(part); }"),
        (
            "if FAILED { eprintln!(\"SKIPPED: no link\"); } else { for part in parts() { if part > 3 { continue; } CHECK } }",
            "'outer: for part in parts() { if FAILED { for item in part { if item > 3 { continue 'outer; } } } CHECK }",
        ),
    ] {
        assert_eq!(found(checked), [], "{checked}");
        assert_eq!(found(silent), [(SILENT_SKIP, 3)], "{silent}");
    }
}

/// A test that reads a variable which its file gives a child process runs a part of another test. A constant can name the
/// variable. A local can hold any name, and a helper can do anything with the pairs that it gets.
#[test]
fn a_variable_for_a_child_process_is_nothing_missing() {
    for (read, given, silent) in [
        ("\"PART\"", "child.env(\"PART\", \"1\")", false),
        ("\"PART\"", "child.envs([(\"OTHER\", \"1\"), (\"PART\", \"1\")])", false),
        ("\"PART\"", "child.envs(vec![(\"PART\", \"1\")])", false),
        ("\"PART\"", "Program { path, env: vec![(\"PART\".into(), one)] }", false),
        ("\"PART\"", "Program { path, envs: [(\"PART\", \"1\")].into() }", false),
        ("\"PART\"", "Program { path, args: vec![(\"PART\", \"1\")] }", true),
        ("\"PART\"", "run(child.env(\"PART\", \"1\"))", false),
        ("\"PART\"", "child.env(\"OTHER\", \"1\")", true),
        ("\"PART\"", "child.env(name, \"PART\")", true),
        ("\"PART\"", "child.env_remove(\"PART\")", true),
        ("\"PART\"", "rerun(\"part\", &[(\"PART\", \"1\")])", true),
        ("PART", "child.env(PART, \"1\")", false),
        ("PART", "child.env(OTHER, \"1\")", true),
        ("part", "child.env(part, \"1\")", true),
    ] {
        let src = format!(
            "#[test]\nfn part() {{\n    if std::env::var_os({read}).is_none() {{\n        return;\n    }}\n    assert_eq!(lock(), 1);\n}}\n\n\
             #[test]\nfn whole() {{\n    let child = Command::new(\"test\");\n    assert_eq!(run({given}), 0);\n}}\n"
        );
        assert_eq!(hits(&src, &[]), if silent { vec![(SILENT_SKIP, 4)] } else { Vec::new() }, "{read} / {given}");
    }
}

/// `Self` in a helper's `impl` block is the type that the test names.
#[test]
fn a_silent_skip_is_found_through_an_associated_function() {
    let src = "struct Tool;\n\nimpl Tool {\n    fn is_there() -> bool {\n        Path::new(\"/usr/bin/tool\").exists()\n    }\n\n    fn find() -> Option<Self> {\n        if !Self::is_there() {\n            return None;\n        }\n        Some(Self)\n    }\n}\n\n#[test]\nfn t() {\n    let Some(tool) = Tool::find() else { return };\n    assert_eq!(tool.version(), 3);\n}\n";
    assert_eq!(hits(src, &[]), [(SILENT_SKIP, 18)]);
    assert_eq!(hits(&src.replace("return None;", "eprintln!(\"SKIPPED: no tool\"); return None;"), &[]), []);
    assert_eq!(hits(&src.replace("Path::new(\"/usr/bin/tool\").exists()", "true"), &[]), []);

    let src = "impl Suite {\n    fn say() {\n        LINE\n    }\n\n    fn row() {\n        if std::env::var_os(\"TOOL\").is_none() {\n            Self::say();\n            return;\n        }\n        assert_eq!(version(), 3);\n    }\n}\n";
    for (line, silent) in [("note();", true), ("eprintln!(\"SKIPPED: no tool\");", false)] {
        assert_eq!(silent_skips(&src.replace("LINE", line)), if silent { vec![(SILENT_SKIP, 9)] } else { Vec::new() }, "{line}");
    }
}

/// What a helper asks and prints counts in every file that can call it, by the module that a call names.
#[test]
fn a_silent_skip_is_found_through_the_helpers_of_other_files() {
    let test = |tool: &str| format!("#[test]\nfn t() {{\n    let Some(tool) = {tool} else {{ return }};\n    assert_eq!(version(tool), 3);\n}}\n");
    let kit = "pub fn quiet() -> Option<OsString> {\n    std::env::var_os(\"TOOL\")\n}\n\npub fn loud() -> Option<OsString> {\n    let tool = quiet();\n    if tool.is_none() {\n        say(\"TOOL is not set\");\n    }\n    tool\n}\n\nfn say(what: &str) {\n    eprintln!(\"SKIPPED: {what}\");\n}\n\npub fn made() -> Option<OsString> {\n    Some(OsString::new())\n}\n";
    let common = "pub fn tool() -> Option<Vec<u8>> {\n    let output = Command::new(\"tool\").output().ok()?;\n    Some(output.stdout)\n}\n";
    let root = "pub mod tools;\n\npub fn root() -> Option<OsString> {\n    std::env::var_os(\"TOOL\")\n}\n";
    let asked = "pub fn tool() -> Option<OsString> { std::env::var_os(\"TOOL\") }\n";
    let made = "pub fn tool() -> Option<OsString> { Some(OsString::new()) }\n";
    let files = [
        "common",
        "folder",
        "quiet",
        "loud",
        "made",
        "root",
        "named",
        "renamed",
        "nested",
        "named_loud",
        "own",
        "deep",
        "mine",
        "local",
        "elsewhere",
    ];
    let tree = Tree::new(
        "silent-skip",
        &[
            ("crates/testkit/src/lib.rs", root),
            ("crates/testkit/src/tools.rs", kit),
            ("crates/a/tests/it/main.rs", &files.map(|file| format!("mod {file};\n")).concat()),
            ("crates/a/tests/it/common.rs", common),
            ("crates/a/tests/it/folder/mod.rs", common),
            ("crates/a/tests/it/quiet.rs", &test("craft_testkit::tools::quiet()")),
            ("crates/a/tests/it/loud.rs", &test("craft_testkit::tools::loud()")),
            ("crates/a/tests/it/made.rs", &test("craft_testkit::tools::made()")),
            ("crates/a/tests/it/root.rs", &test("craft_testkit::root()")),
            // A call names an imported function without its module.
            ("crates/a/tests/it/named.rs", &format!("use craft_testkit::tools::quiet;\n\n{}", test("quiet()"))),
            ("crates/a/tests/it/renamed.rs", &format!("use craft_testkit::tools::{{made, quiet as find}};\n\n{}", test("find()"))),
            ("crates/a/tests/it/nested.rs", &format!("mod inner {{\nuse craft_testkit::tools::quiet;\n\n{}}}\n", test("quiet()"))),
            ("crates/a/tests/it/named_loud.rs", &format!("use craft_testkit::tools::loud;\n\n{}", test("loud()"))),
            ("crates/a/tests/it/own.rs", &test("common::tool()")),
            ("crates/a/tests/it/deep.rs", &test("folder::tool()")),
            // A function of the file comes before one of the same name in another file.
            ("crates/a/tests/it/mine.rs", &format!("{asked}{}", test("tool()"))),
            ("crates/a/tests/it/local.rs", &format!("{made}{}", test("tool()"))),
            ("crates/a/tests/it/elsewhere.rs", &test("other::tool()")),
        ],
    );
    let expected = [("deep", 3), ("mine", 4), ("named", 5), ("nested", 6), ("own", 3), ("quiet", 3), ("renamed", 5), ("root", 3)];
    assert_eq!(findings_of(SILENT_SKIP, &tree), expected.map(|(file, line)| (format!("crates/a/tests/it/{file}.rs"), line)));

    // A glob leaves the module open, and so does a module that only passes the names of others on. Both functions have to ask
    // then. An import by name tells which one the test calls.
    for (import, first, second, silent) in [
        ("first::*", asked, made, false),
        ("first::*", made, asked, false),
        ("first::*", asked, asked, true),
        ("first::all::tool", asked, made, false),
        ("first::all::tool", asked, asked, true),
        ("first::tool", asked, made, true),
        ("first::tool", made, asked, false),
    ] {
        let main = format!("mod first;\nmod second;\nuse {import};\n\n{}", test("tool()"));
        let tree = Tree::new(
            "silent-skip-agreement",
            &[("crates/a/tests/it/main.rs", &main), ("crates/a/tests/it/first.rs", first), ("crates/a/tests/it/second.rs", second)],
        );
        let expected = if silent { vec![("crates/a/tests/it/main.rs".to_owned(), 7)] } else { Vec::new() };
        assert_eq!(findings_of(SILENT_SKIP, &tree), expected, "{import}: {first}{second}");
    }
}

/// The name of a function or a method tells whether it asks the machine for something. The code under test can have some of
/// these names too, so the receiver and the arguments decide for them. A part of a test counts only for a program, a link and
/// the user's rights, and only when the test asks for them itself.
#[test]
fn a_silent_skip_goes_by_what_a_condition_asks() {
    let helper = "fn has_tool() -> bool {\n    Command::new(\"tool\").status().is_ok()\n}\n";
    // Each condition, and whether a `return` behind it and a part of a test are found.
    for (condition, returns, part) in [
        ("Command::new(\"tool\").spawn().is_ok()", true, true),
        ("Command::new(\"tool\").output().is_ok()", true, true),
        ("Command::new(\"tool\").status().is_ok()", true, true),
        ("start(Command::new(\"tool\")).wait_with_output().is_ok()", true, true),
        ("Command::new(\"tool\").status().unwrap().success()", true, true),
        ("Command::new(\"tool\").status().unwrap().code() == Some(0)", true, true),
        ("symlink_file(\"a\", \"b\").is_ok()", true, true),
        ("symlink_dir(\"a\", \"b\").is_ok()", true, true),
        ("std::fs::hard_link(\"a\", \"b\").is_ok()", true, true),
        ("std::env::var(\"TOOL\").is_ok()", true, false),
        ("option_env!(\"TOOL\").is_some()", true, false),
        ("File::open(\"tool\").is_ok()", true, false),
        ("File::create(\"tool\").is_ok()", true, false),
        ("File::create_new(\"tool\").is_ok()", true, false),
        ("std::fs::read(\"tool\").is_ok()", true, false),
        ("Path::exists(&tool)", true, false),
        ("tool.exists()", true, false),
        ("tool.try_exists().unwrap_or(false)", true, false),
        ("tool.is_file()", true, false),
        ("tool.is_dir()", true, false),
        ("tool.is_symlink()", true, false),
        ("OpenOptions::new().write(true).open(\"tool\").is_ok()", true, false),
        ("File::options().append(true).open(\"tool\").is_ok()", true, false),
        ("TcpListener::bind((\"::1\", 0)).is_ok()", true, false),
        ("TcpStream::connect(place).is_ok()", true, false),
        ("UdpSocket::bind(place).is_ok()", true, false),
        ("UnixListener::bind(\"tool\").is_ok()", true, false),
        ("UnixStream::connect(\"tool\").is_ok()", true, false),
        ("UnixDatagram::bind(\"tool\").is_ok()", true, false),
        ("block_on(instance.request_adapter(&options)).is_ok()", true, false),
        ("block_on(adapter.request_device(&options)).is_ok()", true, false),
        ("block_on(Instance::request_adapter(&instance, &options)).is_ok()", true, false),
        ("block_on(Adapter::request_device(&adapter, &options)).is_ok()", true, false),
        ("Instance::enabled_backend_features().is_empty()", true, false),
        ("has_tool()", true, false),
        // The target decides a `cfg!`, also when a local has the name of its option.
        ("cfg!(windows)", false, false),
        ("{ let windows = tool.is_dir(); cfg!(windows) }", false, false),
        ("tool.exists(3)", false, false),
        ("Store::exists(\"a\")", false, false),
        ("store.open(\"a\").is_ok()", false, false),
        ("gate.output().is_ok()", false, false),
        ("gate(Command::new(\"tool\")).output(3).is_ok()", false, false),
        ("reply.success()", false, false),
        ("reply(Command::new(\"tool\")).success(3)", false, false),
    ] {
        let early = format!("#[test]\nfn t() {{\n    if {condition} {{\n        return;\n    }}\n    assert_eq!(version(), 3);\n}}\n\n{helper}");
        assert_eq!(silent_skips(&early), if returns { vec![(SILENT_SKIP, 4)] } else { Vec::new() }, "{condition}");
        let partly = format!("#[test]\nfn t() {{\n    if {condition} {{\n        assert_eq!(version(), 3);\n    }}\n}}\n\n{helper}");
        assert_eq!(silent_skips(&partly), if part { vec![(SILENT_SKIP, 3)] } else { Vec::new() }, "{condition}");
    }
}

/// A helper often returns early when all is well, so its `return` counts only when something is missing. In a test, either
/// answer leaves checks out. A `continue` and a part of the code count only in a test.
#[test]
fn a_silent_skip_in_a_helper_needs_something_missing() {
    let asked = "std::env::var_os(\"TOOL\")";
    // Each code, and whether it is found in a helper and in a test.
    for (code, helper, test) in [
        ("if ASKED.is_none() { return; }", true, true),
        ("if std::env::var(\"TOOL\").is_err() { return; }", true, true),
        ("if !has(ASKED) { return; }", true, true),
        ("if let None = ASKED { return; }", true, true),
        ("if let Option::None = ASKED { return; }", true, true),
        ("let Ok(tool) = std::env::var(\"TOOL\") else { return };", true, true),
        ("match ASKED { Some(tool) => note(tool), None => return }", true, true),
        ("match ASKED { Some(tool) => note(tool), _ => return }", true, true),
        ("match ASKED { None | Some(_) => return }", true, true),
        ("match ASKED.is_some() { true => note(), false => return }", true, true),
        ("match std::env::var(\"TOOL\") { Ok(tool) => note(tool), Err(Absent) | Err(Garbled) => return }", true, true),
        ("match mode() { 0 if ASKED.is_none() => return, _ => note() }", true, true),
        ("if let Some(name) = made() && ASKED.is_none() { return; }", true, true),
        ("if slow() && ASKED.is_none() { return; }", true, true),
        ("if ASKED.is_none() || slow() { return; }", true, true),
        ("if ASKED.is_some() { note(); } else { return; }", true, true),
        ("if ASKED.is_none() { if slow() { return; } }", true, true),
        ("if ASKED.is_none() { { return; } }", true, true),
        ("if ASKED.is_some() { return; }", false, true),
        ("if let Some(tool) = ASKED { return; }", false, true),
        ("if ASKED.is_none() { note(); } else { return; }", false, true),
        ("match ASKED { Some(tool) => return, None => note() }", false, true),
        ("match ASKED.is_some() { true => return, false => note() }", false, true),
        ("match mode() { 0 if ASKED.is_some() => return, _ => note() }", false, true),
        ("if ASKED.is_some() && slow() { return; }", false, true),
        ("for tool in tools() { if Command::new(tool).status().is_err() { continue; } assert_eq!(version(), 3); }", false, true),
        ("if Command::new(\"tool\").status().is_ok() { assert_eq!(version(), 3); }", false, true),
    ] {
        let code = code.replace("ASKED", asked);
        let in_helper = format!("fn same() {{\n    {code}\n    assert_eq!(version(), 3);\n}}\n\n#[test]\nfn t() {{\n    same();\n}}\n");
        assert_eq!(silent_skips(&in_helper), if helper { vec![(SILENT_SKIP, 2)] } else { Vec::new() }, "{code}");
        let in_test = format!("#[test]\nfn t() {{\n    {code}\n    assert_eq!(version(), 3);\n}}\n");
        assert_eq!(silent_skips(&in_test), if test { vec![(SILENT_SKIP, 3)] } else { Vec::new() }, "{code}");
    }

    // A test fails at the `?` when the variable is missing. A helper gives the error to its caller.
    let body = "-> Result<(), VarError> {\n    let tool = std::env::var(\"TOOL\")?;\n    if !is_known(&tool) {\n        return Ok(());\n    }\n    assert_eq!(version(), 3);\n    Ok(())\n}\n";
    assert_eq!(silent_skips(&format!("fn same() {body}\n#[test]\nfn t() {{\n    let _ = same();\n}}\n")), [(SILENT_SKIP, 4)]);
    assert_eq!(silent_skips(&format!("#[test]\nfn t() {body}")), []);
}

/// The last expression of a helper decides what it returns, and so do each `return`, each `?` and the conditions around them.
#[test]
fn a_silent_skip_is_found_through_what_a_helper_returns() {
    for (code, silent) in [
        ("ASKED", true),
        ("if slow() { return ASKED; } None", true),
        ("if ASKED.is_none() { return None; } Some(made())", true),
        ("ASKED?; Some(made())", true),
        ("let tool = ASKED; Some(made())", false),
        ("note(ASKED); Some(made())", false),
        // A run prints the text of an assertion only when it fails.
        ("assert!(works(), \"SKIPPED: no tool\"); ASKED", true),
        ("eprintln!(\"SKIPPED: no tool\"); ASKED", false),
    ] {
        let code = code.replace("ASKED", "std::env::var_os(\"TOOL\")");
        let src = format!(
            "fn tool() -> Option<OsString> {{\n    {code}\n}}\n\n\
             #[test]\nfn t() {{\n    let Some(tool) = tool() else {{ return }};\n    assert_eq!(version(tool), 3);\n}}\n"
        );
        assert_eq!(silent_skips(&src), if silent { vec![(SILENT_SKIP, 7)] } else { Vec::new() }, "{code}");
    }
}

/// A test that ends in a failure, or in a `loop` with no `break`, passes only when it comes to a `return`. Such a `return`
/// leaves checks out only when something is missing.
#[test]
fn a_return_that_a_test_needs_to_pass_is_no_silent_skip() {
    let wait = "for _ in 0..9 { if Path::new(\"ready\").exists() { return Ok(()); } pause(); }";
    for (code, silent) in [
        ("WAIT panic!(\"not ready\")", false),
        ("WAIT panic!(\"not ready\");", false),
        ("WAIT unreachable!(\"not ready\");", false),
        ("WAIT std::panic!(\"not ready\");", false),
        ("WAIT Err(\"not ready\".to_owned())", false),
        ("WAIT Ok(())", true),
        ("loop { if Path::new(\"ready\").exists() { return Ok(()); } pause(); }", false),
        ("loop { if Path::new(\"ready\").exists() { return Ok(()); } if slow() { break Ok(()); } }", true),
        ("loop { for _ in 0..3 { if slow() { break; } } if Path::new(\"ready\").exists() { return Ok(()); } }", false),
        ("'all: loop { for _ in 0..3 { if slow() { break 'all Ok(()); } } if Path::new(\"ready\").exists() { return Ok(()); } }", true),
        ("loop { select!(_ = made() => break Ok(())); if Path::new(\"ready\").exists() { return Ok(()); } }", true),
        // Without the tool, the test passes before it waits.
        ("let Some(tool) = std::env::var_os(\"TOOL\") else { return Ok(()) }; WAIT panic!(\"not ready\")", true),
        // Without the tool, the test goes on after the check.
        ("if WORKS { assert_eq!(version(), 3); } WAIT panic!(\"not ready\")", true),
        ("for tool in tools() { if !WORKS { continue; } assert_eq!(version(), 3); } WAIT panic!(\"not ready\")", true),
        // Without the tool, the test fails.
        ("if WORKS { assert_eq!(version(), 3); return Ok(()); } panic!(\"no tool\")", false),
        ("for tool in tools() { if !WORKS { continue; } assert_eq!(version(), 3); return Ok(()); } panic!(\"no tool\")", false),
        ("for tool in tools() { { { if !WORKS { continue; } assert_eq!(version(), 3); } note(); } return Ok(()); } panic!(\"no tool\")", false),
    ] {
        let code = code.replace("WAIT", wait).replace("WORKS", "Command::new(\"tool\").status().is_ok()");
        let src = format!("#[test]\nfn t() -> Result<(), String> {{\n    {code}\n}}\n");
        assert_eq!(silent_skips(&src), if silent { vec![(SILENT_SKIP, 3)] } else { Vec::new() }, "{code}");
    }

    // A test that has to panic fails when it returns early.
    let check = "if std::env::var_os(\"TOOL\").is_none() {\n            return Ok(());\n        }\n        refuse(3);";
    for (test, line) in [
        ("#[test]\nATTRIBUTE\nfn t() -> Result<(), String> {\n        CHECK\n}\n", 5),
        ("proptest! {\n    #[test]\n    ATTRIBUTE\n    fn t(v in 0..9) {\n        CHECK\n    }\n}\n", 6),
        ("#[test]\nATTRIBUTE\nfn t() {\n    proptest!(|(v in 0..9)| {\n        CHECK\n    });\n}\n", 6),
    ] {
        let src = test.replace("CHECK", check);
        assert_eq!(silent_skips(&src.replace("ATTRIBUTE", "#[should_panic(expected = \"refused\")]")), [], "{src}");
        assert_eq!(silent_skips(&src.replace("ATTRIBUTE", "#[cfg(unix)]")), [(SILENT_SKIP, line)], "{src}");
    }
    let two = "proptest! {\n    #[test]\n    #[should_panic]\n    fn a(v in 0..9) {\n        refuse(v);\n    }\n\n    #[test]\n    fn b(v in 0..9) {\n        CHECK\n    }\n}\n";
    assert_eq!(silent_skips(&two.replace("CHECK", check)), [(SILENT_SKIP, 11)], "the attribute of one property says nothing about the next");
}

/// A function in a property is one of test code, as a function in a test is.
#[test]
fn a_silent_skip_is_found_through_a_function_in_a_property() {
    let property = "proptest! {\n    #[test]\n    fn t(v in 0..9) {\n        AVAILABLE\n        if !available() { return Ok(()); }\n        prop_assert!(works(v));\n    }\n}\n";
    let closure = "#[test]\nfn t() {\n    proptest!(|(v in 0..9)| {\n        AVAILABLE\n        if !available() { return Ok(()); }\n        prop_assert!(works(v));\n    });\n}\n";
    for (available, silent) in [
        ("fn available() -> bool { std::env::var_os(\"TOOL\").is_some() }", true),
        ("fn available() -> bool { let found = std::env::var_os(\"TOOL\").is_some(); eprintln!(\"SKIPPED: no tool\"); found }", false),
        ("fn available() -> bool { made() }", false),
    ] {
        for src in [property, closure] {
            let src = src.replace("AVAILABLE", available);
            assert_eq!(silent_skips(&src), if silent { vec![(SILENT_SKIP, 5)] } else { Vec::new() }, "{src}");
        }
        let src = property.replace("AVAILABLE", available);
        assert_eq!(hits_at("crates/x/src/lib.rs", &src), if silent { vec![(SILENT_SKIP, 5)] } else { Vec::new() }, "{src}");
    }
}

/// A helper's own type can have a method `fail` that makes the test fail. One of another type belongs to the code under test.
#[test]
fn a_silent_skip_in_a_helper_goes_by_the_checks_of_its_own_type() {
    for (owner, silent) in [("self", true), ("self.report", true), ("(&mut self.report)", true), ("panel", false), ("panel.report", false)] {
        let src = format!(
            "impl Suite {{\n    fn row(&mut self) {{\n        if std::env::var_os(\"TOOL\").is_none() {{\n            return;\n        }}\n\
             \x20       if !works() {{\n            {owner}.fail(\"no tool\");\n        }}\n    }}\n}}\n"
        );
        assert_eq!(silent_skips(&src), if silent { vec![(SILENT_SKIP, 4)] } else { Vec::new() }, "{owner}");
    }
}

/// Clippy sees a `#[cfg(test)]` and not the `test` in `#[cfg(all(test, unix))]`, which only a run on Unix shows.
#[test]
fn an_unwrap_that_clippy_refuses_on_one_system_is_found() {
    let expected = [5, 6, 12, 15, 28, 34, 43, 49, 56, 63, 68, 68, 74, 79, 84, 87, 90, 98].map(|line| (SYSTEM_UNWRAP, line));
    let rejected = fixture("reject", "system-unwrap.rs");
    assert_eq!(hits_at("crates/x/src/lib.rs", &rejected), expected);
    assert_eq!(hits_at("crates/x/src/lib.rs", &fixture("accept", "system-unwrap.rs")), []);
    // A `#[cfg(test)]` in another file declares this one.
    assert_eq!(hits(&rejected, &[]), []);
}

const OWN: &str = "crates/font-store/src/store/own.rs";

#[test]
fn a_file_of_a_held_folder_is_used_through_the_folder() {
    let expected = [30, 33, 37, 38, 46, 47, 56, 58, 65, 76].map(|line| (HELD_FOLDER, line));
    assert_eq!(hits_at(OWN, &fixture("reject", "held-folder.rs")), expected);
    assert_eq!(hits_at("crates/font-store/src/store.rs", &fixture("reject", "held-folder.rs")), expected);
    assert_eq!(hits_at(OWN, &fixture("accept", "held-folder.rs")), []);
}

/// The module that implements the held folder needs the paths, tests change the disk behind the store, and other crates
/// have other types of these names.
#[test]
fn held_folders_are_checked_in_the_font_store_alone() {
    let src = fixture("reject", "held-folder.rs");
    let others = ["crates/font-store/src/store/folder.rs", "crates/font-store/src/store/folder/dir.rs", "crates/cloud-local/src/lib.rs"];
    for path in others {
        assert_eq!(hits_at(path, &src), [], "{path}");
    }
    let in_test = analyze_tests(&src, Path::new("crates/font-store/src/store/own/tests.rs"), true, &|_| true);
    assert!(in_test.iter().all(|f| f.rule != HELD_FOLDER), "{in_test:?}");
}

#[test]
fn a_held_folder_ends_with_its_scope_or_a_drop() {
    let function = |body: &str| format!("fn f(folder: &Path) -> io::Result<()> {{\n{body}\n}}\n");
    let read = "std::fs::read(folder.join(\"a\"))?;";
    assert_eq!(hits_at(OWN, &function(&format!("let held = Folder::hold(folder)?;\n{read}"))), [(HELD_FOLDER, 3)]);
    assert_eq!(hits_at(OWN, &function(&format!("let held = Folder::hold(folder)?;\ndrop(held);\n{read}"))), []);
    assert_eq!(hits_at(OWN, &function(&format!("{{\nlet held = Folder::hold(folder)?;\n}}\n{read}"))), []);
    assert_eq!(hits_at(OWN, &function(&format!("let held = Folder::hold(folder)?;\n{{\nlet inner = held;\n}}\n{read}"))), []);
    assert_eq!(hits_at(OWN, &function(&format!("let held = Folder::hold(folder)?;\n{{\nlet inner = &held;\n}}\n{read}"))), [(HELD_FOLDER, 6)]);
    assert_eq!(hits_at(OWN, &function(&format!("let held = Folder::hold(folder)?;\n#[cfg(test)]\n{{\n{read}\n}}"))), []);
    // Another name for a reference moves nothing.
    let alias = "fn f(held: &Folder) {\n{\nlet alias = held;\n}\nstd::fs::read(held.path().join(\"a\"));\n}\n";
    assert_eq!(hits_at(OWN, alias), [(HELD_FOLDER, 5)]);
    // The folder that `keep` gives back is the one that was held.
    let kept = "let mut held = Folder::hold(folder)?;\nheld = Commit::apply(held)?.keep();";
    assert_eq!(hits_at(OWN, &function(&format!("{kept}\n{read}"))), [(HELD_FOLDER, 4)]);
    // Another path in the same local.
    let moved = "let mut folder = folder.to_path_buf();\nlet held = Folder::hold(&folder)?;\nfolder = other();";
    assert_eq!(hits_at(OWN, &function(&format!("{moved}\n{read}"))), []);
    // Another folder in the same holder.
    let reopened = "let mut held = Folder::hold(folder)?;\nheld = Folder::hold(&other)?;";
    let reads = format!("{read}\nstd::fs::read(other.join(\"a\"))?;");
    assert_eq!(hits_at(OWN, &function(&format!("{reopened}\n{reads}"))), [(HELD_FOLDER, 5)]);
    let by_path = "let mut held = Folder::hold(folder)?;\nheld = Folder::ByPath(folder.to_owned());";
    assert_eq!(hits_at(OWN, &function(&format!("{by_path}\n{read}"))), []);
}

#[test]
fn a_held_folder_is_followed_on_each_branch() {
    let hits = |body: &str| hits_at(OWN, &format!("fn f(held: Folder) -> io::Result<()> {{\n{body}\n}}\n"));
    let read = "std::fs::read(held.path().join(\"a\"))?;";
    assert_eq!(hits(&format!("if done() {{ drop(held); return Ok(()); }}\n{read}")), [(HELD_FOLDER, 3)]);
    assert_eq!(hits(&format!("if done() {{ drop(held); }} else {{\n{read}\n}}")), [(HELD_FOLDER, 3)]);
    // `Folder::ByPath` holds nothing open.
    assert_eq!(hits(&format!("if let Folder::ByPath(_) = &held {{ {read} }}\n{read}")), [(HELD_FOLDER, 3)]);
    assert_eq!(hits(&format!("if matches!(held, Folder::ByPath(_)) {{ {read} }}")), []);
    assert_eq!(hits(&format!("match held {{\nFolder::ByPath(_) => {{ {read} }}\n_ => {{ {read} }}\n}}")), [(HELD_FOLDER, 4)]);
    // A condition of `&&` holds for what comes after it.
    let looks = "held.path().join(\"a\").exists()";
    assert_eq!(hits(&format!("let link = matches!(held, Folder::ByPath(_)) && {looks};")), []);
    assert_eq!(hits(&format!("if matches!(held, Folder::ByPath(_)) && {looks} {{ {read} }}")), []);
    assert_eq!(hits(&format!("if {looks}\n&& matches!(held, Folder::ByPath(_)) {{\n{read}\n}}")), [(HELD_FOLDER, 2)]);
    let shadowed = "let path = held.path().join(\"a\");\nif let Folder::ByPath(held) = &held && path.exists() { path.is_file(); }";
    assert_eq!(hits(shadowed), []);
    let other = "if matches!(held, Folder::ByPath(_)) && let Ok(held) = Folder::hold(&other) {";
    assert_eq!(hits(&format!("{other}\n{read}\n}}")), [(HELD_FOLDER, 3)]);
    assert_eq!(hits(&format!("let link = matches!(held, Folder::ByPath(_)) && ready();\n{read}")), [(HELD_FOLDER, 3)]);
    // Either folder can be the one held.
    let either =
        "let one = if first() { Folder::hold(&a)? } else { Folder::hold(&b)? };\nstd::fs::read(a.join(\"a\"))?;\nstd::fs::read(b.join(\"a\"))?;";
    assert_eq!(hits(either), [(HELD_FOLDER, 3), (HELD_FOLDER, 4)]);
    let later = "let one;\nif first() { one = Folder::hold(&a)?; } else { one = Folder::hold(&b)?; }\n";
    assert_eq!(hits(&format!("{later}std::fs::read(a.join(\"a\"))?;")), [(HELD_FOLDER, 4)]);
    assert_eq!(hits(&format!("{later}std::mem::drop(one);\nstd::fs::read(a.join(\"a\"))?;")), []);
    // A branch starts with the values from before the other one, and a closure that is not called drops nothing.
    let moved = "let mut path = held.path().to_owned();\nif first() { path = other(); } else {\nstd::fs::read(path.join(\"a\"))?;\n}";
    assert_eq!(hits(moved), [(HELD_FOLDER, 4)]);
    assert_eq!(hits(&format!("let close = || drop(held);\n{read}")), [(HELD_FOLDER, 3)]);
}

#[test]
fn a_joined_name_can_have_several_parts() {
    let hits = |name: &str| {
        let body = format!("let held = Folder::hold(root.join(\"family\"))?;\nstd::fs::read(root.join(\"{name}\"))?;");
        hits_at(OWN, &format!("fn f(root: &Path) -> io::Result<()> {{\n{body}\n}}\n"))
    };
    assert_eq!(hits("family/font.ttf"), [(HELD_FOLDER, 3)]);
    assert_eq!(hits("family2/font.ttf"), []);
}

#[test]
fn a_joined_local_stands_for_its_value() {
    let hits = |then: &str| {
        let body = format!("let mut name = first();\nlet held = Folder::hold(root.join(name))?;\n{then}");
        hits_at(OWN, &format!("fn f(root: &Path) -> io::Result<()> {{\n{body}\n}}\n"))
    };
    assert_eq!(hits("std::fs::read(root.join(name).join(\"a\"))?;"), [(HELD_FOLDER, 4)]);
    assert_eq!(hits("name = second();\nstd::fs::read(root.join(name).join(\"a\"))?;"), []);
    assert_eq!(hits("for name in names() {\nstd::fs::read(root.join(name).join(\"a\"))?;\n}"), []);
    assert_eq!(hits("let same = name;\nstd::fs::read(root.join(same).join(\"a\"))?;"), [(HELD_FOLDER, 5)]);
    let extension = "let ext = third();\nlet stage = Folder::hold(root.with_extension(&ext))?;\n";
    assert_eq!(hits(&format!("{extension}std::fs::read(root.with_extension(ext).join(\"a\"))?;")), [(HELD_FOLDER, 6)]);
    assert_eq!(hits(&format!("{extension}std::fs::read(root.with_extension(\"old\").join(\"a\"))?;")), []);
    // A path that doubles each time is not followed for long, and what comes after it is read.
    let doubled = "let mut path = root.join(name);\n".to_owned() + &"path = path.join(&path);\n".repeat(64);
    assert_eq!(hits(&format!("{doubled}std::fs::read(root.join(name).join(\"a\"))?;")), [(HELD_FOLDER, 69)]);
}

#[test]
fn a_local_with_a_literal_stands_for_the_literal() {
    let hits = |name: &str, held: &str, read: &str| {
        let body = format!("let name = \"{name}\";\nlet held = Folder::hold({held})?;\nstd::fs::read({read})?;");
        hits_at(OWN, &format!("fn f(root: &Path) -> io::Result<()> {{\n{body}\n}}\n"))
    };
    let reported = [(HELD_FOLDER, 4)];
    assert_eq!(hits("family", "root.join(name)", "root.join(\"family\").join(\"a\")"), reported);
    assert_eq!(hits("family", "root.join(name)", "root.join(\"family2\").join(\"a\")"), []);
    // A literal with several parts is the same path as the parts joined one by one.
    assert_eq!(hits("family/regular", "root.join(name)", "root.join(\"family\").join(\"regular\").join(\"a\")"), reported);
    assert_eq!(hits("family/a", "root.join(\"family\")", "root.join(name)"), reported);
    assert_eq!(hits("fonts/family", "Path::new(name)", "Path::new(\"fonts\").join(\"family/a\")"), reported);
    // A literal can lead out of the folder it is joined to. A local with one still names one path.
    for out in ["/other", "../other", "D:/other"] {
        assert_eq!(hits(out, "root.join(name)", &format!("root.join(\"{out}\").join(\"a\")")), [], "{out}");
        assert_eq!(hits(out, "root.join(name)", "root.join(name).join(\"a\")"), reported, "{out}");
    }
    assert_eq!(hits("family:regular", "root.join(name)", "root.join(\"family:regular/a\")"), reported);
}

#[test]
fn a_joined_literal_can_lead_out_of_the_held_folder_or_stay_at_it() {
    let hits = |read: &str| hits_at(OWN, &format!("fn f(held: &Folder) {{\n{read}\n}}\n"));
    let forms = |name: &str| [format!("Some(\"{name}\").unwrap()"), format!("\"{name}\".to_string()"), format!("String::from(\"{name}\")")];
    // `link/..` leaves the folder when `link` is a link.
    for out in ["/other", "../other", "D:/other", "link/../other"] {
        for form in forms(out) {
            assert_eq!(hits(&format!("std::fs::read(held.path().join({form}).join(\"a\"));")), [], "{form}");
            assert_eq!(hits(&format!("std::fs::read(held.path().join(Path::new(&{form})).join(\"a\"));")), [], "{form}");
        }
        assert_eq!(hits(&format!("std::fs::read(held.path().join(\"{out}\").join(\"a\"));")), [], "{out}");
        assert_eq!(hits(&format!("std::fs::read(held.path().join(Path::new(\"{out}\")).join(\"a\"));")), [], "{out}");
        assert_eq!(hits(&format!("let name = \"{out}\";\nstd::fs::read(held.path().join(name).join(\"a\"));")), [], "{out}");
        assert_eq!(hits(&format!("let name = PathBuf::from(\"{out}\");\nlet same = &name;\nstd::fs::read(held.path().join(same));")), [], "{out}");
    }
    // The same forms of a name in the folder are found.
    for form in forms("other") {
        assert_eq!(hits(&format!("std::fs::read(held.path().join({form}).join(\"a\"));")), [(HELD_FOLDER, 2)], "{form}");
        assert_eq!(hits(&format!("std::fs::read(held.path().join(Path::new(&{form})).join(\"a\"));")), [(HELD_FOLDER, 2)], "{form}");
    }
    // The folder of a field is not held at such a path either.
    let field =
        "struct Commit {\nfolder: Folder,\n}\nimpl Commit {\nfn f(&self) {\nlet name = NAME;\nstd::fs::read(self.folder.path().join(name));\n}\n}\n";
    assert_eq!(hits_at(OWN, &field.replace("NAME", "\"/other\"")), []);
    assert_eq!(hits_at(OWN, &field.replace("NAME", "\"other\"")), [(HELD_FOLDER, 7)]);
    // An empty name adds nothing to the path.
    assert_eq!(hits("std::fs::read(held.path().join(\"\").join(\"a\"));"), [(HELD_FOLDER, 2)]);
    assert_eq!(hits("let name = \"\";\nstd::fs::read(held.path().join(name).join(\"a\"));"), [(HELD_FOLDER, 3)]);
    assert_eq!(hits("held.path().join(\"\").is_dir();\nlet name = \"\";\nheld.path().join(name).is_dir();"), []);
}

/// A function of the file is found by each form of its path, and `self` as an argument is not one of the paths.
#[test]
fn a_function_of_the_file_is_followed_from_each_form_of_call() {
    let src = |call: &str| {
        let functions = "fn size(path: &Path) { std::fs::metadata(path); }\nimpl FontStore {\nfn read(&self, path: &Path) { std::fs::read(path); }\n";
        format!("{functions}fn f(&self, held: &Folder) {{\nlet path = held.path().join(\"a\");\n{call}\n}}\n}}\n")
    };
    for call in ["size(&path);", "self::size(&path);", "self.read(&path);", "Self::read(self, &path);"] {
        assert_eq!(hits_at(OWN, &src(call)), [(HELD_FOLDER, 6)], "{call}");
    }
}

#[test]
fn a_file_opened_with_options_from_a_local_is_read() {
    let hits = |body: &str| hits_at(OWN, &format!("fn f(held: &Dir) {{\n{body}\n}}\n"));
    let open = "options.open(held.path().join(\"a\"));";
    assert_eq!(hits(&format!("let mut options = OpenOptions::new();\noptions.read(true);\n{open}")), [(HELD_FOLDER, 4)]);
    assert_eq!(hits("let options = File::options();\noptions.read(true).open(held.path().join(\"a\"));"), [(HELD_FOLDER, 3)]);
    assert_eq!(hits(&format!("let options = File::options();\nlet options = other();\n{open}")), []);
}

#[test]
fn what_a_file_gets_is_not_read_as_a_path() {
    let hits = |call: &str| hits_at(OWN, &format!("fn f(held: &Dir, out: &Path) {{\nlet path = held.path().join(\"a\");\n{call}\n}}\n"));
    assert_eq!(hits("std::fs::write(out, &path);"), []);
    assert_eq!(hits("std::fs::write(&path, out);"), [(HELD_FOLDER, 3)]);
    assert_eq!(hits("std::fs::rename(out, &path);"), [(HELD_FOLDER, 3)]);
}

#[test]
fn a_joined_name_can_start_at_the_folder_itself() {
    let hits = |read: &str| hits_at(OWN, &format!("fn f(root: &Path) {{\nlet held = Folder::hold(root.join(\"family\"));\n{read}\n}}\n"));
    assert_eq!(hits("std::fs::read(root.join(\"./family/./font.ttf\"));"), [(HELD_FOLDER, 3)]);
    assert_eq!(hits("root.join(\"family\").join(\".\").is_dir();"), []);
}

#[test]
fn a_file_opened_by_another_name_of_its_type_is_read() {
    let src = "use std::fs::File as StdFile;\nfn f(held: &Dir) {\n    StdFile::open(held.path().join(\"a\"));\n}\n";
    assert_eq!(hits_at(OWN, src), [(HELD_FOLDER, 3)]);
}

/// A name that a file gives two meanings is not read as either of them.
#[test]
fn held_folder_names_with_two_meanings_pass() {
    let undo = "impl Commit {\n    fn undo(&self) {\n        std::fs::remove_file(self.folder.path().join(\"a\"));\n    }\n}\n";
    let commit = "struct Commit {\n    folder: Folder,\n}\n";
    assert_eq!(hits_at(OWN, &format!("{commit}{undo}")), [(HELD_FOLDER, 6)]);
    let copied = undo.replace("self.folder.path()", "copies.join(self.folder.path())");
    assert_eq!(hits_at(OWN, &format!("{commit}{copied}")), []);
    assert_eq!(hits_at(OWN, &format!("{commit}struct Entry {{\n    folder: DirEntry,\n}}\n{undo}")), []);
    // Test code gives no name a second meaning.
    let test_fields = "#[cfg(test)]\nstruct Entry {\n    folder: DirEntry,\n}\nstruct Hooks {\n    #[cfg(test)]\n    folder: DirEntry,\n}\n";
    assert_eq!(hits_at(OWN, &format!("{commit}{undo}{test_fields}")), [(HELD_FOLDER, 6)]);
    let read = "use std::fs;\nfn f(held: &Dir) {\n    fs::read(held.path().join(\"a\"));\n}\n";
    assert_eq!(hits_at(OWN, &format!("{read}#[cfg(test)]\nuse testkit::fs;\n")), [(HELD_FOLDER, 3)]);
    let modules = "mod a {\n    use std::fs;\n}\nmod b {\n    use cap_primitives::fs;\n    fn f(held: &Dir) {\n        fs::open(&held.file, held.path().join(\"a\"));\n    }\n}\n";
    assert_eq!(hits_at(OWN, modules), []);
}

#[test]
fn a_held_folder_marker_needs_a_reason() {
    let src = |marker: &str| format!("fn f(held: &Dir) {{\n    {marker}\n    std::fs::read(held.path().join(\"a\"));\n}}\n");
    assert_eq!(hits_at(OWN, &src("// test/held-folder: allow(the system reads fonts by path)")), []);
    assert_eq!(hits_at(OWN, &src("// test/held-folder: allow()")), [(TEST_MARKER, 2), (HELD_FOLDER, 3)]);
}

#[test]
fn a_thread_spawn_does_not_extend_a_held_folder_marker() {
    let src = r#"// test/held-folder: allow(the system reads fonts by path)
fn f(held: &Dir) {
    std::thread::spawn(read);
    std::fs::read(held.path().join("a"));
}
"#;
    assert_eq!(hits_at(OWN, src), [(TEST_MARKER, 1), (THREAD_SPAWN, 3), (HELD_FOLDER, 4)]);
}

/// The rule reads code outside tests, except that of `craft_atomic` itself.
#[test]
fn an_atomic_write_whose_flush_is_not_considered_is_checked() {
    let found = |dir: &str, path: &str| -> Vec<_> {
        analyze_tests(&fixture(dir, "unflushed.rs"), Path::new(path), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    assert_eq!(found("reject", "crates/x/src/lib.rs"), [9, 13, 23, 29, 34, 35, 40, 45, 46, 47].map(|line| (UNFLUSHED, line)));
    assert_eq!(found("accept", "crates/x/src/lib.rs"), []);
    assert_eq!(found("reject", "crates/atomic/src/lib.rs"), []);
    assert_eq!(hits(&fixture("reject", "unflushed.rs"), &[]), []);
}

/// The rule reads code outside tests, except build scripts, examples and test kits.
#[test]
fn a_file_that_is_private_on_unix_alone_is_checked() {
    let found =
        |src: &str, path: &str| -> Vec<_> { analyze_tests(src, Path::new(path), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect() };
    let reject = fixture("reject", "private-mode.rs");
    let lines = [
        10, 17, 25, 26, 33, 43, 51, 67, 82, 96, 109, 116, 136, 141, 148, 153, 163, 172, 186, 193, 201, 213, 222, 231, 240, 258, 265, 278, 286, 295,
        309, 316, 323, 329, 350, 369, 385, 400, 411, 428, 452, 459, 466, 473, 482, 506, 525, 531, 548, 555, 584, 603, 611, 640, 647, 666, 674,
    ];
    // Keep `cfg(unix)` mode settings out of the macOS walk.
    let without_macos = |src: &str| src.replace("cfg(unix)", "cfg(all(unix, not(target_os = \"macos\")))");
    let findings = analyze_tests(&without_macos(&reject), Path::new("crates/x/src/lib.rs"), false, &|_| true);
    assert_eq!(findings.iter().map(|f| (f.rule, f.line)).collect::<Vec<_>>(), lines.map(|line| (PRIVATE_MODE, line)));
    assert_eq!(found(&without_macos(&fixture("accept", "private-mode.rs")), "crates/x/src/lib.rs"), []);
    assert!(findings.iter().all(|f| f.message.contains("on Windows")), "{findings:?}");
    for path in ["crates/x/build.rs", "crates/x/examples/load.rs", "crates/x-testkit/src/lib.rs"] {
        assert_eq!(found(&reject, path), [], "{path}");
    }
    assert_eq!(hits(&reject, &[]), []);
    // A file alone does not tell that its module is declared under a `cfg(unix)`.
    let unix = "fn f(p: &Path) {\n    OpenOptions::new().mode(0o600).open(p);\n}\n";
    assert_eq!(found(unix, "crates/x/src/unix.rs"), []);
    let marked = "fn f(p: &Path) {\n    #[cfg(unix)]\n    // file/private-mode: allow(the file is empty)\n    options.mode(0o600);\n}\n";
    assert_eq!(found(marked, "crates/x/src/lib.rs"), []);
    assert_eq!(found(&marked.replace("the file is empty", ""), "crates/x/src/lib.rs"), [(TEST_MARKER, 3), (PRIVATE_MODE, 4)]);
    // A marker above the function covers it, whatever else the function does.
    for write in ["", "    craft_atomic::atomic_write(p, b\"\")?;\n"] {
        let body = format!("fn f(p: &Path) -> io::Result<()> {{\n    #[cfg(unix)]\n    options.mode(0o600);\n{write}    Ok(())\n}}\n");
        assert_eq!(found(&body, "crates/x/src/lib.rs").iter().filter(|(rule, _)| *rule == PRIVATE_MODE).count(), 1, "{body}");
        let marked = format!("// file/private-mode: allow(the file is empty)\n{body}");
        let left: Vec<_> = found(&marked, "crates/x/src/lib.rs").into_iter().filter(|(rule, _)| [PRIVATE_MODE, TEST_MARKER].contains(rule)).collect();
        assert_eq!(left, [], "{marked}");
    }
}

/// On macOS a file can also get an access control list from its folder, which counts besides its mode.
#[test]
fn a_private_file_that_keeps_an_access_control_list_on_macos_is_checked() {
    let found = |src: &str| analyze_tests(src, Path::new("crates/x/src/lib.rs"), false, &|_| true);
    let lines = |src: &str| -> Vec<_> { found(src).into_iter().map(|f| (f.rule, f.line)).collect() };
    let expected = [9, 16, 24, 32, 38, 44, 54, 62, 70, 88, 93, 98, 114, 122, 138, 144, 163, 179, 196, 201, 206, 217, 230, 241, 246]
        .map(|line| (PRIVATE_MODE, line));
    let reject = fixture("reject", "private-mode-macos.rs");
    assert_eq!(lines(&reject), expected);
    assert!(found(&reject).iter().all(|f| f.message.contains("macOS") && !f.message.contains("Windows")));
    assert_eq!(lines(&fixture("accept", "private-mode-macos.rs")), []);
    // One finding names both systems.
    let both = found("fn f(p: &Path) {\n    #[cfg(unix)]\n    OpenOptions::new().mode(0o600).open(p);\n}\n");
    assert_eq!(both.len(), 1, "{both:?}");
    assert!(both[0].message.contains("on Windows") && both[0].message.contains("on macOS"), "{both:?}");
    let marked =
        "#[cfg(unix)]\nfn f(m: &Metadata) -> bool {\n    // file/private-mode: allow(the caller has the path)\n    m.mode() & 0o077 == 0\n}\n";
    assert_eq!(lines(marked), []);
}

/// The `cfg` attributes of the declarations that lead to a file count as if they were around its code.
#[test]
fn a_private_file_in_a_module_for_one_system_is_checked() {
    let private = "pub fn f(p: &Path) {\n    OpenOptions::new().mode(0o600).open(p);\n}\n";
    let guarded =
        "pub fn g(p: &Path) {\n    let file = OpenOptions::new().mode(0o600).open(p);\n    craft_owner_only::replace_if_listed(CWD, p, file);\n}\n";
    let tree = Tree::new(
        "module-cfg",
        &[
            (
                "crates/a/src/lib.rs",
                "#[cfg(unix)]\nmod unix;\n#[cfg(target_os = \"macos\")]\nmod storage;\n#[cfg(target_os = \"linux\")]\nmod linux;\n\
                 #[cfg(windows)]\nmod windows;\nmod plain;\nmod inner;\n#[cfg(unix)]\nmod inline {\n    mod deep;\n    #[cfg_attr(target_os = \"macos\", path = \"on_macos.rs\")]\n    mod child;\n}\n\
                 #[cfg(windows)]\n#[path = \"both.rs\"]\nmod one;\n#[cfg(unix)]\n#[path = \"both.rs\"]\nmod other;\n\
                 #[cfg(unix)]\n#[path = \"bin/tool.rs\"]\nmod tool;\n\
                 #[cfg(unix)]\n#[cfg_attr(target_os = \"macos\", path = \"on_macos.rs\")]\nmod by_path;\n\
                 #[cfg(unix)]\n#[cfg_attr(target_os = \"macos\", path = \"first.rs\")]\n#[path = \"second.rs\"]\nmod by_order;\n\
                 #[cfg(unix)]\n#[cfg_attr(windows, path = \"windows_default.rs\")]\nmod default_path;\n\
                 #[cfg(unix)]\n#[cfg_attr(windows, path = \"windows_override.rs\")]\n#[path = \"plain_path.rs\"]\nmod by_plain_path;\n\
                 #[cfg(unix)]\n#[cfg_attr(unix, path = \"on_linux.rs\", cfg(target_os = \"linux\"))]\nmod with_a_cfg;\n\
                 #[cfg(unix)]\n#[cfg_attr(unix, path = \"allowed.rs\", allow(dead_code))]\nmod with_an_allow;\n",
            ),
            // The attribute that gives the path also leaves the file out on macOS.
            ("crates/a/src/on_linux.rs", private),
            ("crates/a/src/allowed.rs", private),
            ("crates/a/src/first.rs", private),
            ("crates/a/src/second.rs", private),
            ("crates/a/src/on_macos.rs", private),
            ("crates/a/src/by_path.rs", private),
            ("crates/a/src/default_path.rs", private),
            ("crates/a/src/plain_path.rs", private),
            ("crates/a/src/unix.rs", &format!("mod child;\n{private}")),
            ("crates/a/src/unix/child.rs", private),
            ("crates/a/src/storage.rs", &format!("{private}{guarded}")),
            ("crates/a/src/linux.rs", private),
            ("crates/a/src/windows.rs", private),
            ("crates/a/src/plain.rs", private),
            ("crates/a/src/inner.rs", "#![cfg(unix)]\nmod child;\n"),
            ("crates/a/src/inner/child.rs", private),
            ("crates/a/src/inline/deep.rs", private),
            ("crates/a/src/inline/on_macos.rs", private),
            // Two declarations load this file, and together they are for every system.
            ("crates/a/src/both.rs", &format!("mod nested;\n{private}")),
            ("crates/a/src/nested.rs", private),
            // A program of its own besides the module.
            ("crates/a/src/bin/tool.rs", private),
            // This crate has the functions that the rule asks for.
            ("crates/owner-only/src/lib.rs", "#[cfg(target_os = \"macos\")]\nmod macos;\n"),
            ("crates/owner-only/src/macos.rs", private),
        ],
    );
    let findings = check_tests(&tree.0).unwrap().findings;
    let mut found: Vec<_> = findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule, f.line)).collect();
    found.sort();
    let expected = [
        ("allowed", 2),
        ("default_path", 2),
        ("first", 2),
        ("inline/deep", 2),
        ("inline/on_macos", 2),
        ("inner/child", 2),
        ("on_macos", 2),
        ("plain_path", 2),
        ("storage", 2),
        ("unix", 3),
        ("unix/child", 2),
    ]
    .map(|(name, line)| (format!("crates/a/src/{name}.rs"), PRIVATE_MODE, line));
    assert_eq!(found, expected);
    assert!(findings.iter().all(|f| f.message.contains("on macOS") && !f.message.contains("on Windows")), "{findings:?}");
}

/// A function that `Option`, `Result` or `Iterator` calls before it returns has the helper of its caller, in every form of
/// the call. One that other code gets as a value can be called without it.
#[test]
fn a_check_that_is_called_at_once_has_the_helper_of_its_caller() {
    let found = |declared: &str, called: &str| -> Vec<_> {
        let src = format!(
            "{declared}\n#[cfg(target_os = \"macos\")]\nfn check(meta: Metadata) -> bool {{\n    meta.mode() & 0o077 == 0\n}}\n\
             #[cfg(target_os = \"macos\")]\nfn f(path: &Path) -> io::Result<bool> {{\n    craft_owner_only::remove_access_list(path)?;\n    Ok({called})\n}}\n"
        );
        analyze_tests(&src, Path::new("crates/x/src/lib.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    let at_once: &[(&str, &str)] = &[
        ("", "fs::metadata(path).is_ok_and(check)"),
        ("", "fs::metadata(path).is_ok_and(&check)"),
        ("", "fs::metadata(path).is_ok_and((check))"),
        ("", "opened(path).map_or_else((check), &kept)"),
        ("", "(check)(fs::metadata(path)?)"),
        ("", "(&check)(fs::metadata(path)?)"),
        ("", "Result::is_ok_and(fs::metadata(path), check)"),
        ("", "Result::<Metadata, io::Error>::is_ok_and(fs::metadata(path), &check)"),
        ("", "(Result::is_ok_and)(fs::metadata(path), (check))"),
        ("", "Result::map_or_else(opened(path), check, kept)"),
        ("", "io::Result::is_ok_and(fs::metadata(path), check)"),
        ("", "std::option::Option::is_none_or(found(path), check)"),
        ("", "core::option::Option::map_or(found(path), false, check)"),
        ("", "Iterator::any(&mut all_in(path), check)"),
        ("", "<Found as Iterator>::all(&mut all_in(path), check)"),
        ("use std::io::Result;", "Result::is_ok_and(fs::metadata(path), check)"),
        ("type Result<T> = std::result::Result<T, Error>;", "Result::is_ok_and(fs::metadata(path), check)"),
        // `::std` is the crate, whatever `std` is in the file.
        ("use crate::store as std;", "::std::option::Option::is_some_and(found(path), check)"),
        ("use crate::store as std; use ::std::option::Option;", "Option::is_some_and(found(path), check)"),
        ("mod std {} use ::std::option::Option;", "Option::is_some_and(found(path), check)"),
        ("mod std {} type Result<T> = ::std::result::Result<T, Error>;", "Result::is_ok_and(fs::metadata(path), check)"),
        ("impl Store { fn is_some_and(&self) {} }", "found(path).is_some_and(check)"),
        ("impl Store { fn keep(&self, check: Check) {} }", "found(path).is_some_and(&check)"),
    ];
    for (declared, called) in at_once {
        assert_eq!(found(declared, called), [], "{declared} {called}");
    }
    let as_a_value: &[(&str, &str)] = &[
        ("", "keeps(&check)"),
        ("", "keeps((check))"),
        ("", "is_ok_and(fs::metadata(path), check)"),
        ("", "Option::insert(slot, check)"),
        ("", "Option::is_some_and(check, kept)"),
        ("", "Option::map_or(found(path), check, kept)"),
        ("", "Store::is_some_and(store, check)"),
        ("", "store::Option::is_some_and(store, check)"),
        ("use crate::store::Option;", "Option::is_some_and(store, check)"),
        ("use crate::store::Store as Option;", "Option::is_some_and(store, check)"),
        ("use crate::io;", "io::Result::is_ok_and(store, check)"),
        ("use io::Result; use crate::store as io;", "Result::is_ok_and(store, check)"),
        ("mod io;", "io::Result::is_ok_and(store, check)"),
        ("struct Option(Store);", "Option::is_some_and(store, check)"),
        ("enum Option { Store }", "Option::is_some_and(store, check)"),
        ("union Option { store: u32 }", "Option::is_some_and(store, check)"),
        ("trait Iterator {}", "Iterator::any(store, check)"),
        ("type Option = Store;", "Option::is_some_and(store, check)"),
        ("type Option = crate::store::Option;", "Option::is_some_and(store, check)"),
        ("fn g<Option: Keep>(store: Option) {}", "Option::is_some_and(store, check)"),
        ("use crate::store as std;", "std::Option::is_some_and(store, check)"),
        ("use crate::store as core;", "core::Option::is_some_and(store, check)"),
        ("use crate::store as std; use std::Option;", "Option::is_some_and(store, check)"),
        // The method of the file can keep the function.
        ("impl Store { fn is_some_and(&self, check: Check) {} }", "store.is_some_and(check)"),
        ("trait Keep { fn is_some_and(&self, check: Check) {} }", "store.is_some_and(&check)"),
    ];
    for (declared, called) in as_a_value {
        assert_eq!(found(declared, called), [(PRIVATE_MODE, 4)], "{declared} {called}");
    }
}

/// `<=` and `>=` go by the highest bits of a mode, so they ask for the access of others only without higher ones.
#[test]
fn the_order_of_a_mode_with_higher_bits_is_not_the_access_of_others() {
    let found = |compared: &str| -> Vec<_> {
        let src = format!(
            "const ZERO: u32 = 0; const SPECIAL: u32 = 0o4000;\n#[cfg(target_os = \"macos\")]\nfn check(meta: Metadata) -> bool {{\n    \
             meta.mode() & {compared}\n}}\n"
        );
        analyze_tests(&src, Path::new("crates/x/src/lib.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    for compared in ["0o077 == 0", "0o077 > 0", "0o4077 == 0", "0o777 <= 0", "0o777 <= ZERO", "0o777 <= (0 as u32)", "0o4777 <= ZERO"] {
        assert_eq!(found(compared), [(PRIVATE_MODE, 4)], "{compared}");
    }
    for compared in ["0o4077 >= 0o4000", "0o4077 >= SPECIAL", "0o7777 >= 0o4000", "0o777 <= SPECIAL", "0o700 <= ZERO"] {
        assert_eq!(found(compared), [], "{compared}");
    }
    // A mode with the higher bit alone and one with a bit for others are on two sides of these.
    for compared in ["0o4077 > 0o4000", "0o4077 > SPECIAL", "0o4077 <= 0o4000", "0o4077 >= 0o4001"] {
        assert_eq!(found(compared), [(PRIVATE_MODE, 4)], "{compared}");
    }
    for compared in ["0o4077 < 0o4000", "0o4077 > 0o3777", "0o4077 <= 0o3777"] {
        assert_eq!(found(compared), [], "{compared}");
    }
    // No mode has the bit of the limit here, so the bits for others change no answer.
    for compared in ["0o10077 > 0o4000", "0o10077 <= 0o4000", "0o10077 > SPECIAL", "0o4077 > 0o3000", "0o4077 > 0o077"] {
        assert_eq!(found(compared), [], "{compared}");
    }
    assert_eq!(found("0o14077 > 0o4000"), [(PRIVATE_MODE, 4)]);
    let turned = |order: &str| found(&format!("MASK; 0o4000 {order} meta.mode() & 0o4077"));
    assert_eq!(["<", ">=", "<=", ">"].map(|order| turned(order).len()), [1, 1, 0, 0]);
}

/// The module that gives an access list counts by its whole path, in a call and in an import.
#[test]
fn the_guards_of_a_private_file_are_those_of_craft_platform() {
    let found = |import: &str, call: &str| -> Vec<_> {
        let src = format!(
            "{import}\nfn f(p: &Path) {{\n    #[cfg(windows)]\n    {call}(p);\n    #[cfg(target_os = \"linux\")]\n    OpenOptions::new().mode(0o600).open(p);\n}}\n"
        );
        analyze_tests(&src, Path::new("crates/x/src/lib.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    let ours = [
        ("use craft_platform::owner_only;", "owner_only::open_new_private_file"),
        ("use craft_platform::{owner_only};", "owner_only::open_new_private_file"),
        ("use craft_platform::owner_only::{self};", "owner_only::open_new_private_file"),
        ("use craft_owner_only as owner_only;", "owner_only::open_new_private_file"),
        ("use craft_owner_only::{self as files};", "files::open_new_private_file"),
        ("use crate::owner_only as files;", "files::open_new_private_file"),
        ("use craft_platform as platform;", "platform::owner_only::open_new_private_file"),
        ("use platform::owner_only as files; use craft_platform as platform;", "files::open_new_private_file"),
        ("mod owner_only; mod m { use other::owner_only; }", "owner_only::open_new_private_file"),
        ("use craft_platform::owner_only::open_new_private_file as open;", "open"),
        ("use super::owner_only::*;", "open_new_private_file"),
        ("", "craft_owner_only::open_new_private_file"),
    ];
    for (import, call) in ours {
        assert_eq!(found(import, call), [], "{import} {call}");
    }
    let of_others = [
        ("use other::owner_only;", "owner_only::open_new_private_file"),
        ("use other::files as owner_only;", "owner_only::open_new_private_file"),
        ("use other::owner_only::{self};", "owner_only::open_new_private_file"),
        ("use other::owner_only::{self as files};", "files::open_new_private_file"),
        ("use other as platform;", "platform::owner_only::open_new_private_file"),
        ("use other::owner_only::open_new_private_file as open;", "open"),
        ("use other::owner_only::*;", "open_new_private_file"),
        (
            "use crate::owner_only as files; mod m { use other::files; pub use self::files as others; } use m::others;",
            "others::open_new_private_file",
        ),
        ("", "crate::other::owner_only::open_new_private_file"),
    ];
    for (import, call) in of_others {
        assert_eq!(found(import, call), [(PRIVATE_MODE, 6)], "{import} {call}");
    }
}

const UPDATER: &str = "crates/update/src/install/linux.rs";

#[test]
fn a_root_command_needs_a_marker() {
    let expected = [5, 8, 12, 13, 14, 18, 22, 26, 27, 28, 33, 38, 39, 48, 55, 59, 67, 68, 76, 87, 88, 93].map(|line| (ROOT_UNCHECKED, line));
    let rejected = fixture("reject", "root-command.rs");
    assert_eq!(hits_at(UPDATER, &rejected), expected);
    // Another crate can have a field `run` that starts something else.
    let elsewhere: Vec<_> = expected.into_iter().filter(|(_, line)| !(26..=28).contains(line)).collect();
    assert_eq!(hits_at("crates/x/src/lib.rs", &rejected), elsewhere);
    assert_eq!(hits_at(UPDATER, &fixture("accept", "root-command.rs")), []);
    assert_eq!(hits(&rejected, &[]), []);
    let unused = "// root/unchecked: allow(it takes no file)\nfn f() {}\n";
    assert_eq!(hits_at(UPDATER, unused), [(TEST_MARKER, 1)]);
    let both = r#"// root/unchecked: allow(it takes no file)
fn f(path: &Path, bytes: &[u8]) -> Result<(), String> {
    run_as_root(&[]);
    craft_atomic::atomic_write(path, bytes).map_err(|e| e.to_string())
}
"#;
    assert_eq!(hits_at(UPDATER, both), [(TEST_MARKER, 1), (ROOT_UNCHECKED, 3), (UNFLUSHED, 4)]);
}

/// The two functions that find and start `pkexec` are the ones the rule sends other code to.
#[test]
fn only_the_updaters_installer_may_start_pkexec() {
    let src =
        "fn pkexec() -> Option<PathBuf> {\n    find(\"pkexec\")\n}\nfn run_as_root(args: &[&OsStr]) {\n    start(pkexec().unwrap(), args);\n}\n";
    assert_eq!(hits_at("crates/update/src/install.rs", src), []);
    for path in [UPDATER, "crates/x/src/install.rs"] {
        assert_eq!(hits_at(path, src), [(ROOT_UNCHECKED, 2), (ROOT_UNCHECKED, 5)], "{path}");
    }
    assert_eq!(hits_at("crates/update/src/install.rs", &format!("{src}fn f() {{\n    run_as_root(&[]);\n}}\n")), [(ROOT_UNCHECKED, 8)]);
}

/// The rule reads code outside tests, except build scripts and examples.
#[test]
fn a_thread_whose_start_can_panic_is_checked() {
    let found = |dir: &str, path: &str| -> Vec<_> {
        analyze_tests(&fixture(dir, "thread-spawn.rs"), Path::new(path), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    let lines = [7, 8, 9, 13, 19, 21, 22, 26, 28, 32, 38, 39, 40, 43, 49, 55, 69, 74, 82, 95, 105, 106, 117, 122, 126, 131, 137, 144];
    assert_eq!(found("reject", "crates/x/src/lib.rs"), lines.map(|line| (THREAD_SPAWN, line)));
    assert_eq!(found("reject", "crates/x/src/affix/build.rs"), lines.map(|line| (THREAD_SPAWN, line)));
    assert_eq!(found("accept", "crates/x/src/lib.rs"), []);
    for path in ["crates/x/build.rs", "crates/x/examples/load.rs", "crates/x-testkit/src/lib.rs"] {
        assert_eq!(found("reject", path), [], "{path}");
    }
    assert_eq!(hits(&fixture("reject", "thread-spawn.rs"), &[]), []);
}

/// The rule reads code outside tests, except build scripts, examples and test kits.
#[test]
fn a_random_value_that_can_repeat_is_checked() {
    let found = |dir: &str, path: &str| -> Vec<_> {
        analyze_tests(&fixture(dir, "random-source.rs"), Path::new(path), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    let lines = [
        8, 11, 15, 21, 27, 33, 35, 40, 41, 42, 43, 49, 50, 51, 56, 57, 58, 59, 60, 61, 62, 71, 73, 80, 88, 89, 105, 106, 107, 112, 118, 122, 127,
        138, 146, 147, 151, 153, 158, 159, 160, 169, 178, 184, 189, 198, 203, 208, 214, 215,
    ];
    assert_eq!(found("reject", "crates/x/src/lib.rs"), lines.map(|line| (RANDOM_SOURCE, line)));
    assert_eq!(found("accept", "crates/x/src/lib.rs"), []);
    for path in ["crates/x/build.rs", "crates/x/examples/load.rs", "crates/x-testkit/src/lib.rs"] {
        assert_eq!(found("reject", path), [], "{path}");
    }
    assert_eq!(hits(&fixture("reject", "random-source.rs"), &[]), []);
}

/// The rule reads the same code as `thread/spawn`.
#[test]
fn a_server_without_places_for_waiting_connections_is_found() {
    let found = |dir: &str, path: &str| -> Vec<_> {
        analyze_tests(&fixture(dir, "waiting-places.rs"), Path::new(path), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    let lines = [
        6, 13, 23, 31, 40, 46, 58, 62, 66, 70, 74, 78, 82, 86, 90, 94, 98, 102, 108, 118, 122, 128, 132, 139, 147, 151, 158, 162, 169, 176, 183, 190,
        197, 207, 214, 220, 227, 234, 245, 251, 260, 267, 277, 283, 288, 294, 301, 311, 320, 332, 344, 353, 362, 371, 387, 396, 408, 417, 426, 436,
        445, 452, 463,
    ];
    assert_eq!(found("reject", "crates/x/src/lib.rs"), lines.map(|line| (WAITING_PLACES, line)));
    assert_eq!(found("accept", "crates/x/src/lib.rs"), []);
    assert_eq!(hits_at("crates/x/src/lib.rs", "fn f(service: &Service) { for r in service.incoming() { answer(r); } }"), []);
    for path in ["crates/x/build.rs", "crates/x/examples/load.rs", "crates/x-testkit/src/lib.rs"] {
        assert_eq!(found("reject", path), [], "{path}");
    }
    assert_eq!(hits(&fixture("reject", "waiting-places.rs"), &[]), []);
}

#[test]
fn a_public_function_with_a_type_of_a_font_crate_is_found() {
    let reject = fixture("reject", "font-type.rs");
    let marked: Vec<_> = (1_usize..).zip(reject.lines()).filter(|(_, line)| line.ends_with("// reported")).map(|(at, _)| (FONT_TYPE, at)).collect();
    assert_eq!(hits_at("crates/x/src/lib.rs", &reject), marked);
    assert_eq!(hits_at("crates/x/src/lib.rs", &fixture("accept", "font-type.rs")), []);
    assert_eq!(analyze_tests(&reject, Path::new("crates/x/tests/it/x.rs"), true, &|_| true), []);

    let src = "// api/font-type: allow(the caller has the font open)\npub fn read(font: &skrifa::FontRef) {}\n";
    assert_eq!(hits_at("crates/x/src/lib.rs", src), []);
    let on_two_lines = src.replace("pub fn", "#[inline]\npub\nfn");
    assert_eq!(hits_at("crates/x/src/lib.rs", &on_two_lines), []);

    // `crate::` leads to this file's imports in the root of the crate alone.
    let src = "use skrifa::FontRef;\npub mod api {\n    pub fn read(font: &crate::FontRef) {}\n}\n";
    assert_eq!(hits_at("crates/x/src/lib.rs", src), [(FONT_TYPE, 3)]);
    assert_eq!(hits_at("crates/x/src/fonts.rs", src), []);

    // A module of the crate hides the font crate of its name, except from a path that starts with `::`.
    let src = "pub mod skrifa {\n    pub struct Font;\n}\npub fn own(a: skrifa::Font, b: crate::skrifa::Font) {}\npub fn other(font: ::skrifa::FontRef) {}\nuse ::skrifa::GlyphId;\npub fn imported(glyph: GlyphId) {}\n";
    assert_eq!(hits_at("crates/x/src/lib.rs", src), [(FONT_TYPE, 5), (FONT_TYPE, 7)]);
}

/// Each level of modules brings in both modules of the next one, so the number of ways to the last level doubles with each.
#[test]
fn a_font_type_is_found_behind_many_levels_of_globs() {
    let level = |at: usize| {
        let side = |side: char| {
            format!("mod {side}{at} {{ fn of_{side}{at}() {{}} pub use super::a{next}::*; pub use super::b{next}::*; }}\n", next = at + 1)
        };
        format!("{}{}", side('a'), side('b'))
    };
    let levels: String = (0..40).map(level).collect();
    let src = format!("{levels}mod a40 {{}}\nmod b40 {{ pub fn read(font: &skrifa::FontRef) {{}} }}\npub use a0::*;\n");
    assert_eq!(hits_at("crates/x/src/lib.rs", &src), [(FONT_TYPE, 82)]);
    assert_eq!(hits_at("crates/x/src/lib.rs", &src.replace("pub use a0", "use a0")), []);
}

/// A listed function passes in its own file alone, and one that is gone has to leave the list.
#[test]
fn the_list_of_functions_with_a_font_type_matches_the_code() {
    let src = "use skrifa::{FontRef, GlyphId};\npub struct CharacterMap;\nimpl CharacterMap {\n    pub fn new(font: &FontRef) -> Self { Self }\n    pub fn map(&self) -> GlyphId { GlyphId::NOTDEF }\n}\n";
    let listed = Path::new("crates/font-cmap/src/character_map.rs");
    let found = |src: &str, path: &Path| {
        let found = analyze_tests(src, path, false, &|_| true);
        found.into_iter().map(|f| (f.rule, f.line, f.message.split('`').nth(1).unwrap().to_owned())).collect::<Vec<_>>()
    };
    assert_eq!(found(src, listed), []);
    let (new, map) = ("CharacterMap::new".to_owned(), "CharacterMap::map".to_owned());
    assert_eq!(found(src, Path::new("crates/x/src/character_map.rs")), [(FONT_TYPE, 4, new), (FONT_TYPE, 5, map.clone())]);
    assert_eq!(found(&src.replace("-> GlyphId", "-> u32"), listed), [(FONT_TYPE, 1, map.clone())]);

    // A type of that name in a module is another one.
    let nested = "pub mod extra {\n    pub struct CharacterMap;\n    impl CharacterMap {\n        pub fn map(&self) -> skrifa::GlyphId { todo!() }\n    }\n}\n";
    let (both, extra) = (format!("{src}{nested}"), "extra::CharacterMap::map".to_owned());
    assert_eq!(found(&both, listed), [(FONT_TYPE, 10, extra.clone())]);
    assert_eq!(found(&both.replace("-> GlyphId", "-> u32"), listed), [(FONT_TYPE, 1, map), (FONT_TYPE, 10, extra)]);

    // The listed type keeps its name in an `impl` of another module.
    let moved = src.replace("impl CharacterMap {", "mod build {\nuse super::*;\nimpl super::CharacterMap {") + "}\n";
    assert_eq!(found(&moved, listed), []);
}

/// The rule reads the code of the image readers outside tests.
#[test]
fn an_image_made_with_a_copy_of_its_samples_is_found() {
    let found = |dir: &str, path: &str| hits_at(path, &fixture(dir, "copied-samples.rs"));
    let lines = [6, 10, 14, 18, 24, 29, 33, 37, 39, 42, 46, 47].map(|line| (COPIED_SAMPLES, line));
    assert_eq!(found("reject", "crates/image-codecs/src/codecs/x.rs"), lines);
    assert_eq!(found("reject", "crates/raster-codecs/src/x.rs"), lines);
    assert_eq!(found("accept", "crates/image-codecs/src/codecs/x.rs"), []);
    for path in ["crates/x/src/lib.rs", "crates/image-codecs/build.rs", "crates/image-codecs/examples/x.rs"] {
        assert_eq!(found("reject", path), [], "{path}");
    }
    let test_file = Path::new("crates/image-codecs/tests/it/x.rs");
    assert_eq!(analyze_tests(&fixture("reject", "copied-samples.rs"), test_file, true, &|_| true), []);
    let test_src = format!("#![cfg(test)]\n{}", fixture("reject", "copied-samples.rs"));
    assert_eq!(hits_at("crates/image-codecs/src/x.rs", &test_src), []);

    let marked = |reason: &str| {
        let src =
            format!("fn f(line: &[u16]) -> Image {{\n    // image/copied-samples: allow({reason})\n    Image::from_u16(4, 1, GRAY, line)\n}}\n");
        hits_at("crates/image-codecs/src/x.rs", &src)
    };
    assert_eq!(marked("one line"), []);
    assert_eq!(marked(""), [(TEST_MARKER, 2), (COPIED_SAMPLES, 3)]);
}

/// The rule reads the strings of one call, in the code that `thread/spawn` reads.
#[test]
fn a_process_file_read_as_utf8_is_found() {
    const OWN: &str = "crates/x/src/lib.rs";
    let of = |body: &str| format!("fn f(pid: u32) -> io::Result<()> {{\n    {body};\n    Ok(())\n}}\n");
    for body in [
        "std::fs::read_to_string(\"/proc/self/status\")?",
        "let stat = fs::read_to_string(format!(\"/proc/{pid}/stat\")).ok()",
        "read_to_string(Path::new(\"/proc/self/task/7/comm\"))?",
        "io::read_to_string(File::open(\"/proc/self/cmdline\")?)?",
        "File::open(format!(\"/proc/{pid}/environ\"))?.take(4096).read_to_string(&mut text)?",
        "log::info!(\"{}\", std::fs::read_to_string(\"/proc/self/stat\")?)",
    ] {
        assert_eq!(hits_at(OWN, &of(body)), [(PROCESS_TEXT, 2)], "{body}");
    }
    let message_for = |file: &str| {
        let src = of(&format!("std::fs::read_to_string(\"/proc/self/{file}\")?"));
        analyze_tests(&src, Path::new(OWN), false, &|_| true).into_iter().find(|f| f.rule == PROCESS_TEXT).unwrap().message
    };
    let environ = message_for("environ");
    assert!(environ.contains("OsStr"), "{environ}");
    assert!(!environ.contains("from_utf8_lossy"), "{environ}");
    let stat = message_for("stat");
    assert!(stat.contains("from_utf8_lossy"), "{stat}");

    for body in [
        "std::fs::read(\"/proc/self/status\")?",
        "std::fs::read_to_string(\"/proc/stat\")?",
        "std::fs::read_to_string(Path::new(\"/proc\").join(\"stat\"))?",
        "std::fs::read_to_string(\"/proc/sys/fs/binfmt_misc/status\")?",
        "std::fs::read_to_string(\"/proc/sys/kernel/random/boot_id\")?",
        "std::fs::read_to_string(dir.join(\"status\"))?",
        "std::fs::read_to_string(path).map_err(|_| \"/proc/self/status\")?",
        "#[cfg(test)]\n    std::fs::read_to_string(\"/proc/self/status\")?",
    ] {
        assert_eq!(hits_at(OWN, &of(body)), [], "{body}");
    }

    let src = of("std::fs::read_to_string(\"/proc/self/status\")?");
    for path in ["crates/x/build.rs", "crates/x/examples/load.rs", "crates/x-testkit/src/lib.rs"] {
        assert_eq!(hits_at(path, &src), [], "{path}");
    }
    assert_eq!(hits(&src, &[]), []);
    for test_src in [
        format!("#![cfg(test)]\n{src}"),
        format!("#[cfg(test)]\nmod tests {{\n{src}}}\n"),
        format!("impl X {{\n#[cfg(test)]\n{src}}}\n"),
        format!("trait X {{\n#[cfg(test)]\n{src}}}\n"),
    ] {
        assert_eq!(hits_at(OWN, &test_src), [], "{test_src}");
    }

    let read = r#"std::fs::read_to_string("/proc/self/status")"#;
    for (cfg, expected) in [("", &[(PROCESS_TEXT, 2)][..]), ("#[cfg(test)] ", &[])] {
        for src in [
            of(&format!("let _ = match pid {{ {cfg}0 => {read}?, _ => String::new() }}")),
            of(&format!("let _ = X {{ {cfg}text: {read}? }}")),
            format!("impl X {{\n    {cfg}const READ: fn() = || {{ let _ = {read}; }};\n}}"),
        ] {
            assert_eq!(hits_at(OWN, &src), expected, "{src}");
        }
    }

    let marked =
        |reason: &str| hits_at(OWN, &of(&format!("// file/process-text: allow({reason})\n    std::fs::read_to_string(\"/proc/self/comm\")?")));
    assert_eq!(marked("the program sets its own name"), []);
    assert_eq!(marked(""), [(TEST_MARKER, 2), (PROCESS_TEXT, 3)]);
    assert_eq!(hits_at(OWN, &format!("// file/process-text: allow(the program sets its own name)\n{src}")), [(TEST_MARKER, 1), (PROCESS_TEXT, 3)]);
}

/// The rule reads the same code as `thread/spawn`, in files that name the HTTP client.
#[test]
fn a_credential_sent_without_a_question_about_the_log_is_found() {
    let found = |dir: &str, path: &str| analyze_tests(&fixture(dir, "logged-credential.rs"), Path::new(path), false, &|_| true);
    let lines = [
        8, 12, 13, 13, 19, 25, 30, 34, 43, 59, 70, 83, 89, 97, 103, 112, 118, 124, 138, 143, 146, 158, 164, 165, 170, 171, 172, 178, 179, 180, 190,
        195, 213, 222, 232, 241, 248, 256, 261, 261, 265, 278, 294, 301, 308, 313, 322, 328, 335, 340, 358, 374, 383,
    ];
    let rejected = found("reject", "crates/x/src/lib.rs");
    assert_eq!(rejected.iter().map(|f| (f.rule, f.line)).collect::<Vec<_>>(), lines.map(|line| (LOGGED_CREDENTIAL, line)));
    for (line, field, checks) in [
        (34, "access_token", "`craft_http_log::records_bytes()` and `records_addresses()`"),
        (97, "token", "`craft_http_log::records_addresses()`"),
        (248, "access_token", "`craft_http_log::records_bytes()`"),
    ] {
        let query = rejected.iter().find(|f| f.line == line).unwrap();
        assert_eq!(
            query.message,
            format!(
                "the credential in the field `{field}` is sent without asking {checks} first; \
                 at trace level the HTTP client writes the bytes of requests to the log"
            )
        );
    }
    assert!(found("accept", "crates/x/src/lib.rs").is_empty());
    for path in ["crates/x/build.rs", "crates/x/examples/load.rs", "crates/x-testkit/src/lib.rs"] {
        assert!(found("reject", path).is_empty(), "{path}");
    }
    assert_eq!(hits(&fixture("reject", "logged-credential.rs"), &[]), []);
    let another_client = "// Not sent by ureq.\nfn f(request: Request) -> Request { request.header(\"Authorization\", TOKEN) }\n";
    assert_eq!(hits_at("crates/x/src/lib.rs", another_client), []);
}

#[test]
fn a_logged_credential_marker_needs_a_reason_and_a_finding() {
    let function = |check: &str, marker: &str| {
        format!(
            "fn f(agent: &ureq::Agent) {{\n{check}\n// http/logged-credential: allow({marker})\nagent.get(URL).header(\"Cookie\", ID).call();\n}}\n"
        )
    };
    let found = |check: &str, marker: &str| hits_at("crates/x/src/lib.rs", &function(check, marker));
    assert_eq!(found("", "the server is on this computer"), []);
    assert_eq!(found("", ""), [(TEST_MARKER, 3), (LOGGED_CREDENTIAL, 4)]);
    assert_eq!(found("if craft_http_log::records_bytes() { return; }", "the server is on this computer"), [(TEST_MARKER, 3)]);
}

#[test]
fn a_logged_credential_marker_above_a_function_covers_no_body() {
    let src = r#"// http/logged-credential: allow(the server is on this computer)
fn f(agent: &ureq::Agent, path: &std::path::Path) -> std::io::Result<()> {
    agent.get(URL).header("Cookie", ID).call();
    craft_atomic::atomic_write(path, b"")
}
"#;
    assert_eq!(hits_at("crates/x/src/lib.rs", src), [(TEST_MARKER, 1), (LOGGED_CREDENTIAL, 3), (UNFLUSHED, 4)]);
}

/// Files that test support declares are left out of the `thread/spawn` and `http/logged-credential` rules. The rules for
/// tests still check test functions declared by test support.
#[test]
fn a_file_of_test_support_may_start_threads_and_send_credentials() {
    let src = "pub fn start(agent: &ureq::Agent) {
    std::thread::spawn(read);
    std::thread::sleep(WAIT);
    agent.get(URL).header(\"Authorization\", TOKEN).call();
}
";
    let tree = Tree::new(
        "test-support",
        &[
            (
                "crates/a/src/lib.rs",
                "#[cfg(any(test, feature = \"testing\"))]\npub mod kit;\n#[cfg(any(test, windows))]\nmod windows;\nmod worker;\n",
            ),
            ("crates/a/src/kit.rs", &format!("mod deep;\n#[cfg(test)]\nmod checks;\n{src}")),
            ("crates/a/src/kit/deep.rs", src),
            ("crates/a/src/kit/checks.rs", "#[test]\nfn t() {\n    std::thread::sleep(WAIT);\n    assert!(done());\n}\n"),
            ("crates/a/src/windows.rs", src),
            ("crates/a/src/worker.rs", src),
        ],
    );
    let report = check_tests(&tree.0).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule, f.line)).collect();
    assert_eq!(
        found,
        [
            ("crates/a/src/kit/checks.rs".to_owned(), SLEEP, 3),
            ("crates/a/src/windows.rs".to_owned(), THREAD_SPAWN, 2),
            ("crates/a/src/windows.rs".to_owned(), LOGGED_CREDENTIAL, 4),
            ("crates/a/src/worker.rs".to_owned(), THREAD_SPAWN, 2),
            ("crates/a/src/worker.rs".to_owned(), LOGGED_CREDENTIAL, 4),
        ]
    );
}

#[test]
fn a_file_of_test_support_may_drop_a_random_error() {
    let src = "pub fn draw() -> u64 {\n    getrandom::u64().unwrap_or_default()\n}\n";
    let tree = Tree::new(
        "random-test-support",
        &[
            ("crates/a/src/lib.rs", "#[cfg(test)]\nmod kit;\nmod worker;\n"),
            ("crates/a/src/kit.rs", "mod helper;\n"),
            ("crates/a/src/kit/helper.rs", src),
            ("crates/a/src/worker.rs", src),
        ],
    );
    let report = check_tests(&tree.0).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule, f.line)).collect();
    assert_eq!(found, [("crates/a/src/worker.rs".to_owned(), RANDOM_SOURCE, 2)]);
}

/// The paths and lines of the findings of `rule` in a tree. Each file holds nothing else to find.
fn findings_of(rule: &str, tree: &Tree) -> Vec<(String, usize)> {
    let report = check_tests(&tree.0).unwrap();
    let found = report.findings.iter().map(|f| {
        assert_eq!(f.rule, rule, "{f}");
        (f.path.to_string_lossy().replace('\\', "/"), f.line)
    });
    found.collect()
}

/// The fixtures that a test compiles in, and the files for Linux that a program does, keep their bytes on Windows.
#[test]
fn a_file_that_is_compiled_in_keeps_its_line_endings() {
    let src = concat!(
        "const POLICY: &str = include_str!(\"repo/craft.repo\");\n",
        "const SCRIPT: &[u8] = include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/repo/install.sh\"));\n",
        "const THEME: &str = include_str!(\"theme.json\");\n",
        "const SHOWN: &str = stringify!(include_str!(\"repo/craft.repo\"));\n",
        "// include_str!(\"repo/craft.repo\")\n",
        "const NAME: &str = \"include_str!(\\\"repo/craft.repo\\\")\";\n",
        "const SAMPLE: &str = include_str!(\"testdata/rows.tsv\");\n",
        "#[cfg(test)]\nmod tests {\n",
        "    const ROWS: &str = include_str!(\"testdata/rows.tsv\");\n",
        "    #[test]\n    fn t() {\n",
        "        assert_eq!(super::parse(include_bytes!(\"testdata/rows.tsv\")).len(), 2);\n",
        "        assert_eq!(include_str!(\"testdata/rows.tsv\"), made());\n",
        "        assert_eq!(super::parse(include_bytes!(\"testdata/fixed.tsv\")).len(), 2);\n",
        "        assert_eq!(super::parse(include_bytes!(\"testdata/picture.png\")).len(), 2);\n",
        "        assert_eq!(super::parse(include_bytes!(\"testdata/sample.rs\")).len(), 2);\n",
        "        assert_eq!(super::parse(include_bytes!(\"theme.json\")).len(), 2);\n",
        "        assert_eq!(\n            include_str!(\"testdata/rows.tsv\"),\n            made(),\n            \"{}\",\n",
        "            include_str!(\"testdata/more.tsv\")\n        );\n",
        "        assert_eq!(stringify!(include_str!(\"testdata/rows.tsv\")), shown());\n",
        "    }\n}\n",
    );
    let files = [
        (".gitattributes", "fixed.tsv -text\n"),
        ("crates/a/src/lib.rs", src),
        ("crates/a/src/repo/craft.repo", "a\nb\n"),
        ("crates/a/src/repo/install.sh", "a\nb\n"),
        ("crates/a/src/theme.json", "{\n}\n"),
        ("crates/a/src/testdata/rows.tsv", "a\nb\n"),
        ("crates/a/src/testdata/more.tsv", "a\nb\n"),
        ("crates/a/src/testdata/fixed.tsv", "a\nb\n"),
        ("crates/a/src/testdata/picture.png", "a\n\0b\n"),
        ("crates/a/src/testdata/sample.rs", "fn a() {}\n"),
    ];
    let lines = |lines: &[usize]| -> Vec<_> { lines.iter().map(|&line| ("crates/a/src/lib.rs".to_owned(), line)).collect() };
    let tree = Tree::new("compiled-in", &files);
    // Line 19 starts the comparison of one file, and line 23 shows another in its message.
    assert_eq!(findings_of(COMMITTED_TEXT, &tree), lines(&[1, 2, 10, 13, 14, 19, 23]));

    let messages: Vec<_> = check_tests(&tree.0).unwrap().findings.into_iter().map(|f| f.message).collect();
    assert!(messages[0].contains("add `crates/a/src/repo/craft.repo text eol=lf`"), "{messages:?}");
    assert!(messages[2].contains("add `crates/a/src/testdata/rows.tsv -text`"), "{messages:?}");

    let fixed = "crates/**/testdata/** -text\ncrates/a/src/repo/* text eol=lf\n";
    std::fs::write(tree.0.join(".gitattributes"), fixed).unwrap();
    assert_eq!(findings_of(COMMITTED_TEXT, &tree), []);
}

/// The definition of a macro includes nothing by itself.
#[test]
fn a_macro_that_nothing_expands_includes_no_file() {
    let unused = "macro_rules! policy {\n    () => {\n        include_str!(\"repo/craft.repo\")\n    };\n}\n";
    let lib = "crates/x/src/lib.rs";
    assert_eq!(hits_at(lib, unused), []);
    assert_eq!(hits_at(lib, &format!("{unused}const POLICY: &str = policy!();\n")), [(COMMITTED_TEXT, 3)]);
    // Another file can expand it.
    assert_eq!(hits_at("crates/x/src/policy.rs", unused), [(COMMITTED_TEXT, 3)]);
    assert_eq!(hits_at(lib, &format!("{unused}mod child;\n")), [(COMMITTED_TEXT, 3)]);
    assert_eq!(hits_at(lib, &format!("{unused}include!(\"made.rs\");\n")), [(COMMITTED_TEXT, 3)]);
    assert_eq!(hits_at(lib, &format!("{unused}mod parent {{\n    mod child;\n}}\n")), [(COMMITTED_TEXT, 3)]);
    assert_eq!(hits_at(lib, &format!("#[macro_export]\n{unused}")), [(COMMITTED_TEXT, 4)]);
    assert_eq!(hits_at(lib, &format!("#[cfg_attr(feature = \"suite\", macro_export)]\n{unused}")), [(COMMITTED_TEXT, 4)]);
    assert_eq!(hits_at(lib, &format!("#[cfg_attr(feature = \"suite\", allow(unused_macros))]\n{unused}")), []);
    // The declaration of a module can come from a macro.
    let made = "macro_rules! modules {\n    () => {\n        mod child;\n    };\n}\nmodules!();\n";
    assert_eq!(hits_at(lib, &format!("{unused}{made}")), [(COMMITTED_TEXT, 3)]);
    assert_eq!(hits_at(lib, &format!("{unused}{}", made.replace("modules!();\n", ""))), []);
    assert_eq!(hits_at(lib, &format!("{unused}cfg_if! {{\n    if #[cfg(unix)] {{\n        mod child;\n    }}\n}}\n")), [(COMMITTED_TEXT, 3)]);
    assert_eq!(hits_at(lib, &format!("{unused}{}", made.replace("mod child", "struct Child"))), []);
    // The code of a module in braces is in the file itself, up to a module in it.
    assert_eq!(hits_at(lib, &format!("{unused}cfg_if! {{\n    if #[cfg(unix)] {{\n        mod child {{ fn f(); }}\n    }}\n}}\n")), []);
    assert_eq!(
        hits_at(lib, &format!("{unused}cfg_if! {{\n    if #[cfg(unix)] {{\n        mod child {{ mod inner; }}\n    }}\n}}\n")),
        [(COMMITTED_TEXT, 3)]
    );
}

/// A module with the name of a root is not one, so the file around it can expand its macros.
#[test]
fn a_macro_in_a_module_with_the_name_of_a_root_can_be_expanded() {
    let unused = "macro_rules! policy {\n    () => {\n        include_str!(\"repo/craft.repo\")\n    };\n}\n";
    let found = |lib: &str| {
        let files = [("crates/x/src/lib.rs", lib), ("crates/x/src/support/lib.rs", unused), ("crates/x/src/support/repo/craft.repo", "a\nb\n")];
        let tree = Tree::new("macro-module", &files);
        findings_of(COMMITTED_TEXT, &tree)
    };
    let declared = "#[macro_use]\n#[path = \"support/lib.rs\"]\nmod support;\nconst POLICY: &str = policy!();\n";
    assert_eq!(found(declared), [("crates/x/src/support/lib.rs".to_owned(), 3)]);
    assert_eq!(found(""), []);
}

/// A crate that names itself in its `[dev-dependencies]` has the listed features in every test build.
#[test]
fn a_test_that_needs_a_feature_off_is_built_when_the_crate_does_not_turn_it_on() {
    let manifest = |dev: &str| {
        format!(
            "[package]\nname = \"craft-zip\"\n[features]\ndefault = [\"deflate\"]\ndeflate = []\nlenient = [\"dep:x\"]\nzstd = [\"lenient\", \"y/z\"]\n\
             bzip2 = [\"lenient\"]\n[dev-dependencies]\n{dev}\n"
        )
    };
    let gated = |cfg: &str| format!("#[cfg({cfg})]\n{ONE_TEST}");
    let found = |dev: &str, src: &str| {
        let tree = Tree::new(
            "feature-off",
            &[("crates/zip/Cargo.toml", &manifest(dev)), ("crates/zip/src/lib.rs", "mod tests;\n"), ("crates/zip/src/tests.rs", src)],
        );
        findings_of(FEATURE_OFF, &tree).into_iter().map(|(_, line)| line).collect::<Vec<_>>()
    };
    let zstd = "craft-zip = { path = \".\", features = [\"zstd\"] }";
    for cfg in [
        "not(feature = \"zstd\")",
        "all(test, not(feature = \"zstd\"))",
        "not(any(feature = \"zstd\", feature = \"bzip2\"))",
        // `zstd` turns `lenient` on, and nothing turns the default features off.
        "not(feature = \"lenient\")",
        "not(feature = \"deflate\")",
        // Every build that can run a `#[test]` has `test`.
        "any(not(feature = \"zstd\"), not(test))",
    ] {
        assert_eq!(found(zstd, &gated(cfg)), [3], "{cfg}");
    }
    assert_eq!(found(zstd, &format!("#[cfg(not(feature = \"zstd\"))]\nmod off {{\n{ONE_TEST}}}\n")), [4]);
    assert_eq!(found(zstd, &format!("#![cfg(not(feature = \"zstd\"))]\n{ONE_TEST}")), [3]);
    assert_eq!(found("own = { package = \"craft-zip\", path = \".\", features = [\"zstd\"] }", &gated("not(feature = \"zstd\")")), [3]);

    for cfg in [
        "feature = \"zstd\"",
        "not(feature = \"bzip2\")",
        "not(all(feature = \"zstd\", feature = \"bzip2\"))",
        "any(not(feature = \"zstd\"), windows)",
        "any(not(feature = \"zstd\"), test)",
        "all(not(feature = \"zstd\"), not(test))",
        "any()",
        "all(windows, unix)",
    ] {
        assert_eq!(found(zstd, &gated(cfg)), NO_LINES, "{cfg}");
    }
    let off = gated("not(feature = \"zstd\")");
    assert_eq!(found("craft-zip = { path = \".\", features = [\"bzip2\"] }", &off), NO_LINES);
    assert_eq!(found("other-zip = { path = \"../other\", features = [\"zstd\"] }", &off), NO_LINES);
    // An earlier version of the crate, and another crate of its name.
    assert_eq!(found("old = { package = \"craft-zip\", version = \"0.1\", features = [\"zstd\"] }", &off), NO_LINES);
    assert_eq!(found("craft-zip = { path = \"../old-zip\", features = [\"zstd\"] }", &off), NO_LINES);
    assert_eq!(found("craft-zip = { path = \"../zip\", features = [\"zstd\"] }", &off), [3]);
    let no_default = "craft-zip = { path = \".\", default-features = false, features = [\"zstd\"] }";
    assert_eq!(found(no_default, &gated("not(feature = \"deflate\")")), NO_LINES);
    assert_eq!(found(zstd, "#[cfg(not(feature = \"zstd\"))]\nfn helper() {}\n"), NO_LINES);
    // The tests of a crate that uses the library can run its trials, without the library's dev-dependencies.
    let trial = off.replace("#[test]", "#[trial]");
    assert_eq!(found(zstd, &trial), NO_LINES);
    assert_eq!(found(zstd, &format!("#[cfg(test)]\nmod own {{\n{trial}}}\n")), [5]);
    // Every build of a module under `cfg(test)` has `test`.
    let untested = gated("any(not(feature = \"zstd\"), not(test))").replace("#[test]", "#[trial]");
    assert_eq!(found(zstd, &format!("#[cfg(test)]\nmod own {{\n{untested}}}\n")), [5]);

    // The library can be in another folder. A target that runs trials can be built without `test`.
    let placed = |src: &str, path: &str| {
        let manifest = format!("{}[lib]\npath = \"code/lib.rs\"\n", manifest(zstd));
        let files = [("crates/zip/Cargo.toml", manifest.as_str()), ("crates/zip/code/lib.rs", "mod trials;\n"), (path, src)];
        findings_of(FEATURE_OFF, &Tree::new("feature-off-library", &files)).into_iter().map(|(_, line)| line).collect::<Vec<_>>()
    };
    let (library, target) = ("crates/zip/code/trials.rs", "crates/zip/tests/it.rs");
    assert_eq!(placed(&trial, library), NO_LINES);
    assert_eq!(placed(&off, library), [3]);
    assert_eq!(placed(&format!("#[cfg(test)]\nmod own {{\n{trial}}}\n"), library), [5]);
    assert_eq!(placed(&trial, target), [3]);
    assert_eq!(placed(&untested, target), NO_LINES);
    let marked = format!("// test/feature-off: allow(a build outside this repository runs it)\n{off}");
    assert_eq!(found(zstd, &marked), NO_LINES);
}

/// A dependency with `workspace = true` has the path, the package and the features of the workspace's entry as well.
#[test]
fn a_feature_that_the_workspace_entry_gives_is_on() {
    let found = |shared: &str, member: &str, feature: &str| {
        let root = format!("[workspace]\nmembers = [\"crates/*\"]\n[workspace.dependencies]\n{shared}\n");
        let manifest =
            format!("[package]\nname = \"craft-zip\"\n[features]\ndefault = [\"deflate\"]\ndeflate = []\nzstd = []\n[dev-dependencies]\n{member}\n");
        let files = [
            ("Cargo.toml", root.as_str()),
            ("crates/zip/Cargo.toml", &manifest),
            ("crates/zip/tests/it.rs", &format!("#[cfg(not(feature = \"{feature}\"))]\n{ONE_TEST}")),
        ];
        findings_of(FEATURE_OFF, &Tree::new("feature-off-workspace", &files)).into_iter().map(|(_, line)| line).collect::<Vec<_>>()
    };
    let shared = "craft-zip = { path = \"crates/zip\" }";
    let zstd = "craft-zip = { workspace = true, features = [\"zstd\"] }";
    assert_eq!(found(shared, zstd, "zstd"), [3]);
    assert_eq!(found(shared, zstd, "deflate"), [3]);
    assert_eq!(found("craft-zip = { path = \"crates/zip\", features = [\"zstd\"] }", "craft-zip.workspace = true", "zstd"), [3]);
    let renamed = "own = { package = \"craft-zip\", path = \"crates/zip\" }";
    assert_eq!(found(renamed, "own = { workspace = true, features = [\"zstd\"] }", "zstd"), [3]);
    let no_default = "craft-zip = { path = \"crates/zip\", default-features = false }";
    assert_eq!(found(no_default, "craft-zip = { workspace = true, default-features = true }", "deflate"), [3]);

    assert_eq!(found(no_default, zstd, "deflate"), NO_LINES);
    assert_eq!(found(shared, "craft-zip.workspace = true", "zstd"), NO_LINES);
    // Another crate of the name, a published version, and no entry.
    assert_eq!(found("craft-zip = { path = \"old/zip\" }", zstd, "zstd"), NO_LINES);
    assert_eq!(found("craft-zip = \"0.1\"", zstd, "zstd"), NO_LINES);
    assert_eq!(found("", zstd, "zstd"), NO_LINES);
}

/// The `cfg` of the declaration that loads a file counts as if it were around the file's code.
#[test]
fn a_helper_in_a_file_for_one_system_is_used_there() {
    let src = "fn helper() -> u8 {\n    1\n}\n#[cfg(unix)]\n#[test]\nfn t() {\n    assert_eq!(helper(), 1);\n}\n";
    let found = |name: &str, main: &str| {
        findings_of(SYSTEM_HELPER, &Tree::new(name, &[("crates/a/tests/it/main.rs", main), ("crates/a/tests/it/sockets.rs", src)]))
    };
    let sockets = "crates/a/tests/it/sockets.rs".to_owned();
    assert_eq!(found("helper-everywhere", "mod sockets;\n"), [(sockets, 1)]);
    assert_eq!(found("helper-unix", "#[cfg(unix)]\nmod sockets;\n"), []);
    assert_eq!(found("helper-unix-tests", "#[cfg(all(test, unix))]\nmod sockets;\n"), []);
    // Cargo builds a target of its own for every system, also when another one loads its file for one system.
    let files = [
        ("crates/a/Cargo.toml", "[package]\nname = \"craft-a\"\n"),
        ("crates/a/tests/all.rs", "#[cfg(unix)]\nmod sockets;\n"),
        ("crates/a/tests/sockets.rs", src),
    ];
    assert_eq!(findings_of(SYSTEM_HELPER, &Tree::new("helper-target", &files)), [("crates/a/tests/sockets.rs".to_owned(), 1)]);
    // `mod sockets;` in `outer.rs` is `outer/sockets.rs`, not the file beside it.
    let files = [
        ("crates/a/tests/it/main.rs", "mod outer;\n#[cfg(unix)]\nmod sockets;\n"),
        ("crates/a/tests/it/outer.rs", "mod sockets;\n"),
        ("crates/a/tests/it/outer/sockets.rs", ""),
        ("crates/a/tests/it/sockets.rs", src),
    ];
    assert_eq!(findings_of(SYSTEM_HELPER, &Tree::new("helper-layout", &files)), []);
    // A module in another file can use what this one has.
    let child = "mod child;\nfn helper() -> u8 {\n    1\n}\n#[cfg(unix)]\n#[test]\nfn t() {\n    assert_eq!(helper(), 1);\n}\n";
    let files = [("crates/a/tests/it/main.rs", child), ("crates/a/tests/it/child.rs", "")];
    assert_eq!(findings_of(SYSTEM_HELPER, &Tree::new("helper-child", &files)), []);
}

/// The field that counts is told apart from the others, and a test that turns the audit on from one that turns it off.
#[test]
fn a_count_beside_another_value_is_told_apart() {
    // Nothing runs between the two reads.
    let still = "fn panel(_: &mut (), _: &mut Ui) {\n    RUNS.set(RUNS.get() + 1);\n}\n#[trial]\nfn t() {\n    let mut fixture = Fixture::new(|ui| show(MemoView::new(\"panel\", (), panel), ui));\n    \
                 let before = RUNS.get();\n    let width = WIDTH.get();\n    assert_eq!(RUNS.get(), before);\n    assert_eq!(fixture.settle().size(), width);\n    \
                 assert_eq!(RUNS.get(), before);\n}\n";
    assert_eq!(hits(still, &[]), [(REPLAY_COUNT, 11)]);
    let test = |first: &str, read: &str| {
        format!(
            "fn panel(_: &mut (), _: &mut Ui) {{\n    let (width, runs) = PANEL.get();\n    PANEL.set((width, runs + 1));\n}}\n#[trial]\nfn t() {{\n    \
             {first}\n    let mut fixture = Fixture::new(|ui| show(MemoView::new(\"panel\", (), panel), ui));\n    let before = {read};\n    \
             fixture.settle();\n    assert_eq!({read}, before);\n}}\n"
        )
    };
    for read in ["PANEL.get().1", "PANEL.get()", "PANEL.with(|panel| panel.get().1)"] {
        assert_eq!(hits(&test("", read), &[]), [(REPLAY_COUNT, 11)], "{read}");
    }
    assert_eq!(hits(&test("", "PANEL.get().0"), &[]), []);
    assert_eq!(hits(&test("audit_replays(&ctx, true);", "PANEL.get().1"), &[]), [(REPLAY_COUNT, 11)]);
    assert_eq!(hits(&test("audit_replays(&ctx, false);", "PANEL.get().1"), &[]), []);
    assert_eq!(hits(&test("audit_replays(&ctx, audited);", "PANEL.get().1"), &[]), []);
}

/// Only a call that surely runs a frame counts: of the test kit's types, of `Context::run_ui`, or of a function or a closure
/// of the file that makes such a call.
#[test]
fn only_a_frame_makes_a_count_grow() {
    // The functions come after the test, so that its lines stay in place.
    let test = |setup: &str, between: &str, functions: &str| {
        let src = format!(
            "fn panel(_: &mut (), _: &mut Ui) {{\n    RUNS.set(RUNS.get() + 1);\n}}\n#[trial]\nfn t() {{\n    \
             {setup}\n    let runs = RUNS.get();\n    {between}\n    assert_eq!(RUNS.get(), runs);\n}}\n\
             fn mount() -> Fixture {{\n    Fixture::new(|ui| show(MemoView::new(\"panel\", (), panel), ui))\n}}\n{functions}"
        );
        hits(&src, &[])
    };
    let mounted = "let mut fixture = mount();";
    let runner = "fn again(fixture: &mut Fixture) {\n    twice(fixture);\n}\nfn twice(shown: &mut Fixture) {\n    shown.idle(2);\n}\n";
    let inline = "mod helpers {\n    pub fn again(fixture: &mut Fixture) {\n        fixture.settle();\n    }\n}\n";
    for (setup, between, functions) in [
        (mounted, "fixture.settle();", ""),
        (mounted, "fixture.room(size).idle(count);", ""),
        (mounted, "fixture.click(&button);", ""),
        (mounted, "let shown = &mut fixture; shown.settle();", ""),
        (mounted, "assert_eq!(fixture.frame(Vec::new()).passes(), 1);", ""),
        (mounted, "again(&mut fixture);", runner),
        (mounted, "helpers::again(&mut fixture);", inline),
        (mounted, "fixture.record_paint().settle();", ""),
        (mounted, "let wide = fixture.room(size); wide.settle();", ""),
        ("let mut fixture = mount(); let mut again = || _ = fixture.settle();", "again();", ""),
        ("let mut frames = craft_ui::testing::Frames::new(); mount();", "frames.idle(2, &mut show);", ""),
        ("let mut frames: Frames = made(); mount();", "frames.idle(2, &mut show);", ""),
        ("let ctx = Context::default(); mount();", "ctx.run_ui(input, |ui| show(ui));", ""),
    ] {
        assert_eq!(test(setup, between, functions), [(REPLAY_COUNT, 9)], "{setup} {between}");
    }

    let still = "fn again(fixture: &mut Fixture) -> usize {\n    fixture.texts().len()\n}\n";
    let two = "mod a {\n    fn again(fixture: &mut Fixture) {\n        fixture.settle();\n    }\n}\nfn again(_: &mut Fixture) {}\n";
    let own = "struct Fixture;\n";
    for (setup, between, functions) in [
        (mounted, "fixture.ctx();", ""),
        (mounted, "fixture.room(size);", ""),
        (mounted, "fixture.idle(0);", ""),
        (mounted, "fixture.data().release(id);", ""),
        (mounted, "video.frame(3);", ""),
        (mounted, "fixture.record_paint();", ""),
        (mounted, "work(&mut fixture);", ""),
        // The function of another file, though this one has a function of the name.
        (mounted, "support::again(&mut fixture);", runner),
        (mounted, "super::again(&mut fixture);", runner),
        (mounted, "let data = fixture.data(); data.release(id);", ""),
        (mounted, "again(&mut fixture);", still),
        (mounted, "again(&mut fixture);", two),
        (mounted, "fixture.settle();", own),
        (mounted, "let fixture = other(); fixture.settle();", ""),
        (mounted, "let again = || _ = fixture.settle();", ""),
        (mounted, "let again = other(); again(&mut fixture);", runner),
        (mounted, "{ let video = &mut fixture; } video.frame(3);", ""),
    ] {
        assert_eq!(test(setup, between, functions), [], "{setup} {between} {functions}");
    }

    // A count that is taken anew, or changed, is not the earlier one.
    for again in ["runs = RUNS.get();", "runs += 1;", "*runs = 3;", "(runs, width) = both();", "refresh(&mut runs);"] {
        assert_eq!(test(mounted, &format!("fixture.settle(); {again}"), ""), [], "{again}");
        assert_eq!(test(mounted, &format!("{again} fixture.settle(); runs = RUNS.get(); fixture.settle();"), ""), [(REPLAY_COUNT, 9)], "{again}");
    }
    assert_eq!(test(mounted, "fixture.settle(); assert!(runs == 2 || runs >= 1);", ""), [(REPLAY_COUNT, 9)]);

    // A block gives a local around it a value for good, and takes its own locals along.
    assert_eq!(test("let mut fixture; { fixture = mount(); }", "fixture.settle();", ""), [(REPLAY_COUNT, 9)]);
    assert_eq!(test(mounted, "fixture.settle(); { let runs = other(); }", ""), [(REPLAY_COUNT, 9)]);
    // A closure changes a count where the test calls it.
    let refresh = "let mut refresh = || runs = RUNS.get();";
    for drop in ["drop", "mem::drop", "std::mem::drop", "core::mem::drop"] {
        assert_eq!(test(mounted, &format!("fixture.settle(); {refresh} {drop}(refresh);"), "use std::mem;\n"), [(REPLAY_COUNT, 9)], "{drop}");
    }
    // Another `mem` can call what it gets.
    let other_mem = "mod mem {\n    pub fn drop(mut last: impl FnMut()) {\n        last();\n    }\n}\n";
    let dropped = format!("fixture.settle(); {refresh} mem::drop(refresh);");
    for functions in ["", other_mem, "use crate::mem;\n", "mod inner {\n    use std::mem;\n}\n"] {
        assert_eq!(test(mounted, &dropped, functions), [], "{functions}");
    }
    // The import of another module does not count.
    assert_eq!(test(mounted, &dropped, "use std::mem;\nmod inner {\n    use crate::mem;\n}\n"), [(REPLAY_COUNT, 9)]);
    let in_tests = |import: &str| {
        let src = format!(
            "use std::mem;\nmod tests {{\n    {import}\n    fn panel(_: &mut (), _: &mut Ui) {{\n        RUNS.set(RUNS.get() + 1);\n    }}\n    #[trial]\n    \
             fn t() {{\n        let mut fixture = Fixture::new(|ui| show(MemoView::new(\"panel\", (), panel), ui));\n        let runs = RUNS.get();\n        \
             {dropped}\n        assert_eq!(RUNS.get(), runs);\n    }}\n}}\n"
        );
        hits(&src, &[])
    };
    assert_eq!([in_tests("use super::*;"), in_tests("use super::Panel;")], [vec![(REPLAY_COUNT, 12)], vec![]]);
    assert_eq!([in_tests("use super::mem;"), in_tests("use super::other::mem;")], [vec![(REPLAY_COUNT, 12)], vec![]]);
    // A name that a pattern binds for a branch, a loop or an arm hides the count there alone.
    for hides in [
        "if let Some(runs) = other() { work(runs); }",
        "if let Some(runs) = other() { work(runs); } else { work(runs); }",
        "while let Some(runs) = other() { work(runs); }",
        "for runs in all() { work(runs); }",
        "match other() { Some(runs) => work(runs), None => {} }",
    ] {
        assert_eq!(test(mounted, &format!("fixture.settle(); {hides}"), ""), [(REPLAY_COUNT, 9)], "{hides}");
    }
    // It runs with the fixture that it was made with, also where another local has the name.
    let again = "let mut again = || _ = fixture.settle();";
    assert_eq!(test(mounted, &format!("{again} let fixture = other(); again();"), ""), [(REPLAY_COUNT, 9)]);
    // Another closure takes its place in one branch only.
    let replaced = "let mut again: fn() = || _ = fixture.settle(); if slow { again = || {}; } again();";
    assert_eq!(test(mounted, replaced, ""), [(REPLAY_COUNT, 9)]);
    // The parameter of another closure does not take it away.
    assert_eq!(test(mounted, &format!("{again} let check = |again: u32| other(again); again();"), ""), [(REPLAY_COUNT, 9)]);
    // The block takes the count anew before a local of its own hides the first one.
    assert_eq!(test(mounted, "fixture.settle(); { runs = RUNS.get(); let runs = other(); }", ""), []);
    for between in [
        format!("{refresh} fixture.settle(); refresh();"),
        format!("{refresh} fixture.settle(); keep(&mut refresh);"),
        "let mut again = || { fixture.settle(); runs = RUNS.get(); }; again();".to_owned(),
        "let check = |runs: usize| assert_eq!(RUNS.get(), runs); fixture.settle(); check(2); runs = RUNS.get();".to_owned(),
    ] {
        assert_eq!(test(mounted, &between, ""), [], "{between}");
    }
    let copy = refresh.replace("||", "move ||");
    assert_eq!(test(mounted, &format!("{copy} fixture.settle(); refresh();"), ""), [(REPLAY_COUNT, 9)]);
    assert_eq!(test(mounted, &format!("let c0 = || _ = fixture.settle(); {} c30();", closures_in_closures()), ""), [(REPLAY_COUNT, 9)]);
    // A `move` closure compares with its copy of the first count, and the test with the new one.
    let old = "let old = move || assert_eq!(RUNS.get(), runs); fixture.settle(); runs = RUNS.get(); old();";
    assert_eq!(test(mounted, old, ""), [(REPLAY_COUNT, 8)]);
    let check = "let check = || assert_eq!(RUNS.get(), runs); fixture.settle(); check(); runs = RUNS.get();";
    assert_eq!(test(mounted, check, ""), [(REPLAY_COUNT, 8)]);

    // `super` in a module of the file is the file.
    let inside = "fn again(fixture: &mut Fixture) {\n    fixture.settle();\n}\nmod tests {\n    fn panel(_: &mut (), _: &mut Ui) {\n        RUNS.set(RUNS.get() + 1);\n    }\n    \
                  #[trial]\n    fn t() {\n        let mut fixture = Fixture::new(|ui| show(MemoView::new(\"panel\", (), panel), ui));\n        let runs = RUNS.get();\n        \
                  super::again(&mut fixture);\n        assert_eq!(RUNS.get(), runs);\n    }\n}\n";
    assert_eq!(hits(inside, &[]), [(REPLAY_COUNT, 13)]);
    assert_eq!(hits(&inside.replace("super::again", "super::super::again"), &[]), []);
}

/// The closures `c1` to `c30`, each of which calls the one before it twice. To follow each call would take a billion steps.
fn closures_in_closures() -> String {
    (1..=30).map(|n| format!("let c{n} = || {{ c{0}(); c{0}(); }}; ", n - 1)).collect()
}

/// A cell counts the runs of a view when each run adds one to what the cell held.
#[test]
fn a_value_that_is_one_more_than_another_counts_no_run() {
    let test = |body: &str| {
        let src = format!(
            "fn panel(props: &mut Panel, ui: &mut Ui) {{\n    {body}\n}}\n#[trial]\nfn t() {{\n    \
             let mut fixture = Fixture::new(|ui| show(MemoView::new(\"panel\", Panel {{}}, panel), ui));\n    let shown = SHOWN.get();\n    \
             fixture.settle();\n    assert_eq!(SHOWN.get(), shown);\n}}\n"
        );
        hits(&src, &[])
    };
    for body in [
        "SHOWN.set(SHOWN.get() + 1);",
        "SHOWN.set((SHOWN.get() as usize) + 1usize);",
        "let shown = SHOWN.get(); SHOWN.set(shown + 1);",
        "let (rows, shown) = (props.rows, SHOWN.get()); SHOWN.set(shown + 1);",
        "let before = SHOWN.get(); let shown = before; SHOWN.set(shown + 1);",
        "SHOWN.with(|shown| shown.set(shown.get() + 1));",
        "let runs = SHOWN.get(); SHOWN.with(|shown| shown.set(runs + 1));",
        "SHOWN.with_borrow_mut(|shown| *shown += 1);",
    ] {
        assert_eq!(test(body), [(REPLAY_COUNT, 9)], "{body}");
    }
    for body in [
        "SHOWN.set(props.rows + 1);",
        "SHOWN.set(ROWS.get() + 1);",
        "SHOWN.set(SHOWN.get().max(props.rows + 1));",
        "let rows = props.rows; SHOWN.set(rows + 1);",
        "let (rows, shown) = (props.rows, SHOWN.get()); SHOWN.set(rows + 1);",
        "SHOWN.with(|shown| shown.set(props.rows + 1));",
        "SHOWN.set(SHOWN.get() + 2);",
    ] {
        assert_eq!(test(body), [], "{body}");
    }
}

/// Only the drop of what can be the other end of the connection ends a read.
#[test]
fn a_drop_of_something_else_does_not_end_a_read() {
    let test = |dropped: &str| {
        format!(
            "#[test]\nfn t() {{\n    let (client, server) = pair();\n    let state = STATE.lock().unwrap();\n    let socket = Arc::new(client);\n    \
             let reader = Arc::clone(&socket);\n    let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));\n    \
             socket.shutdown(Shutdown::Both).unwrap();\n    drop({dropped});\n    read.join().unwrap();\n}}\n"
        )
    };
    for dropped in ["state", "socket"] {
        assert_eq!(hits(&test(dropped), &[]), [(SOCKET_WAIT, 8)], "{dropped}");
    }
    assert_eq!(hits(&test("server"), &[]), []);
}

/// A cancel, a shutdown and a thread count for the socket that they are about.
#[test]
fn a_wait_for_one_of_two_sockets_is_told_apart() {
    let test = |ends: &str| {
        format!(
            "#[test]\nfn t() {{\n    let (a, b, peer) = sockets();\n    let (first, second) = (Arc::clone(&a), Arc::clone(&b));\n    \
             let read_a = std::thread::spawn(move || (&*a).read(&mut [0; 1]));\n    {ends}\n}}\n"
        )
    };
    let both = "let read_b = std::thread::spawn(move || (&*b).read(&mut [0; 1]));";
    let lines = |ends: &str| hits(&test(ends), &[]);
    assert_eq!(lines("a.shutdown(Shutdown::Both); read_a.join().unwrap();"), [(SOCKET_WAIT, 6)]);
    assert_eq!(lines("a.shutdown(Shutdown::Both); peer.shutdown(Shutdown::Read); read_a.join().unwrap();"), [(SOCKET_WAIT, 6)]);
    assert_eq!(lines("a.shutdown(Shutdown::Both); peer.shutdown(Shutdown::Write); read_a.join().unwrap();"), []);
    assert_eq!(lines("a.shutdown(Shutdown::Both); cancel_io(&a); read_a.join().unwrap();"), []);
    // On an open socket, a canceled read can start to wait again.
    assert_eq!(lines("cancel_io(&a); a.shutdown(Shutdown::Both); read_a.join().unwrap();"), [(SOCKET_WAIT, 6)]);
    assert_eq!(lines("std::thread::spawn(move || cancel_io(&first)); a.shutdown(Shutdown::Both); read_a.join().unwrap();"), []);
    // This thread has nothing of the connection.
    assert_eq!(lines("std::thread::spawn(|| work()); a.shutdown(Shutdown::Both); read_a.join().unwrap();"), [(SOCKET_WAIT, 6)]);
    // The other thread can hold the other end, and close it when its own read ends.
    assert_eq!(lines(&format!("{both} a.shutdown(Shutdown::Both); read_a.join().unwrap();")), []);
    assert_eq!(lines("std::thread::spawn(move || serve(peer)); a.shutdown(Shutdown::Both); read_a.join().unwrap();"), []);
    // The second read ends on its own, with one result.
    assert_eq!(lines(&format!("{both} cancel_io(&a); read_b.join().unwrap().unwrap();")), []);
    assert_eq!(lines(&format!("{both} cancel_io(&a); read_a.join().unwrap().unwrap();")), [(SOCKET_WAIT, 6)]);
    // A cancel of another socket leaves this one waiting.
    let other = "let read_b = std::thread::spawn(move || { (&*b).read(&mut [0; 1]); (&*a).read(&mut [0; 1]) });";
    assert_eq!(lines(&format!("{other} cancel_io(&b); a.shutdown(Shutdown::Both); read_b.join().unwrap();")), [(SOCKET_WAIT, 6)]);
}

/// A cancel of a socket that no thread reads, and the end of a thread without a socket, end no read.
#[test]
fn an_idle_socket_and_an_idle_thread_end_no_read() {
    let test = |second: &str, ends: &str| {
        let src = format!(
            "#[test]\nfn t() {{\n    let a = Arc::new(connect());\n    {second}\n    let reader = Arc::clone(&a);\n    \
             let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));\n    {ends}\n}}\n"
        );
        hits(&src, &[])
    };
    let canceled = "a.shutdown(Shutdown::Both); cancel_io(&b); read.join().unwrap();";
    assert_eq!(test("let b = connect();", canceled), [(SOCKET_WAIT, 7)]);
    assert_eq!(test("let first = Arc::new(connect()); let b = Arc::clone(&first);", canceled), [(SOCKET_WAIT, 7)]);
    // What the rule cannot tell from the socket that the thread reads.
    for second in ["let b = raw(&a);", "let b = SOCKETS.last();", "let (b, c) = pair();", "let b = connect(); let b = raw(&a);"] {
        assert_eq!(test(second, canceled), [], "{second}");
    }
    let on_thread = "std::thread::spawn(move || cancel_io(&a)); reader.shutdown(Shutdown::Both); read.join().unwrap();";
    assert_eq!(test("let b = connect();", on_thread), []);

    let worker = "let worker = std::thread::spawn(|| work());";
    let named = "let worker = std::thread::Builder::new().spawn(|| work()).unwrap();";
    for worker in [worker, named] {
        assert_eq!(test(worker, "worker.join().unwrap(); a.shutdown(Shutdown::Both); read.join().unwrap();"), [(SOCKET_WAIT, 7)], "{worker}");
    }
    // The wait for the worker is none for the read, which the drop of the other end ends.
    assert_eq!(test(worker, "a.shutdown(Shutdown::Both); worker.join().unwrap(); drop(server); read.join().unwrap();"), []);
    assert_eq!(test(worker, "read.join().unwrap(); a.shutdown(Shutdown::Both); worker.join().unwrap();"), []);
    // Two threads read the socket, and the test has waited for one.
    let second = "let own = Arc::clone(&a); let first = std::thread::spawn(move || (&*own).read(&mut [0; 1]));";
    assert_eq!(test(second, "first.join().unwrap(); a.shutdown(Shutdown::Both); read.join().unwrap();"), [(SOCKET_WAIT, 7)]);
    let hidden = "{ let read = std::thread::spawn(|| work()); read.join().unwrap(); } a.shutdown(Shutdown::Both); read.join().unwrap();";
    assert_eq!(test("", hidden), [(SOCKET_WAIT, 7)]);

    // A thread that names no local can read a static.
    let shared = "#[test]\nfn t() {\n    let read = std::thread::spawn(|| (&*STREAM).read(&mut [0; 1]));\n    \
                  STREAM.shutdown(Shutdown::Both).unwrap();\n    read.join().unwrap();\n}\n";
    assert_eq!(hits(shared, &[]), [(SOCKET_WAIT, 4)]);
}

/// A scope waits for its own threads where it ends, and code that Windows does not compile waits for nothing there.
#[test]
fn a_scope_waits_where_it_ends() {
    let test = |first: &str, body: &str, last: &str| {
        let src = format!(
            "#[test]\nfn t() {{\n    let (a, peer) = pair();\n    {first}\n    std::thread::scope(|s| {{\n        {body}\n    }});\n    {last}\n}}\n"
        );
        hits(&src, &[])
    };
    let read = "s.spawn(|| (&a).read(&mut [0; 1]));";
    let shut = "a.shutdown(Shutdown::Both).unwrap();";
    assert_eq!(test("", &format!("{read} {shut}"), ""), [(SOCKET_WAIT, 6)]);
    // The scope has waited before the other end closes.
    assert_eq!(test("", &format!("{read} {shut}"), "drop(peer);"), [(SOCKET_WAIT, 6)]);
    assert_eq!(test("", &format!("{read} {shut} drop(peer);"), ""), []);
    // The thread is not one of the scope, which does not wait for it.
    let outside = "let read = std::thread::spawn(move || (&a).read(&mut [0; 1]));";
    assert_eq!(test(outside, shut, "drop(peer); read.join().unwrap();"), []);
    assert_eq!(test(outside, shut, "read.join().unwrap();"), [(SOCKET_WAIT, 6)]);

    let gated = |attr: &str| format!("#[cfg({attr})]\n{{ {read} {shut} }}");
    assert_eq!(test("", &gated("target_os = \"linux\""), ""), []);
    assert_eq!(test("", &gated("not(target_os = \"linux\")"), ""), [(SOCKET_WAIT, 7)]);
    let arm = |attr: &str| format!("match how {{\n#[cfg({attr})]\nHow::Shut => {{ {read} {shut} }}\n_ => {{}}\n}}");
    assert_eq!(test("", &arm("target_os = \"linux\""), ""), []);
    assert_eq!(test("", &arm("debug_assertions"), ""), [(SOCKET_WAIT, 8)]);

    // A thread that a scope starts through a builder is one of the scope, and another thread in it is not.
    let built = "std::thread::Builder::new().spawn_scoped(s, || (&a).read(&mut [0; 1])).unwrap();";
    assert_eq!(test("", &format!("{built} {shut}"), "drop(peer);"), [(SOCKET_WAIT, 6)]);
    assert_eq!(test("", &format!("{outside} {shut}"), "drop(peer);"), []);
    assert_eq!(test("", &format!("{outside} {shut}"), "ready.recv().unwrap();"), [(SOCKET_WAIT, 6)]);
    let called = "std::thread::Scope::spawn(s, || (&a).read(&mut [0; 1]));";
    assert_eq!(test("", &format!("{called} {shut}"), "drop(peer);"), [(SOCKET_WAIT, 6)]);
    let renamed = "let workers = s; workers.spawn(|| (&a).read(&mut [0; 1]));";
    assert_eq!(test("", &format!("{renamed} {shut}"), "drop(peer);"), [(SOCKET_WAIT, 6)]);
    // A copy of the reference is the scope too, and the name of a field in a pattern hides nothing.
    for same in ["let workers = s.clone(); workers", "let workers = Clone::clone(&s); workers", "s.clone()", "let Sizes { s: size } = sizes; s"] {
        let copied = format!("{same}{}", read.trim_start_matches('s'));
        assert_eq!(test("", &format!("{copied} {shut}"), "drop(peer);"), [(SOCKET_WAIT, 6)], "{same}");
        assert_eq!(test("", &format!("{copied} {shut} drop(peer);"), ""), [], "{same}");
    }
    // The thread around the inner scope still reads, though one in there had its name.
    let hidden = format!("let own = {read} std::thread::scope(|t| {{ let own = t.spawn(|| (&a).read(&mut [0; 1])); }}); {shut}");
    assert_eq!(test("", &hidden, ""), [(SOCKET_WAIT, 6)]);
    // The scope inside waits for no thread of the one around it.
    let inner = format!("std::thread::scope(|_| {{ {read} {shut} }});");
    assert_eq!(test("", &format!("{inner} drop(peer);"), ""), []);
    assert_eq!(test("", &inner, ""), [(SOCKET_WAIT, 6)]);
    // Another name of the outer scope stays that where the inner scope has the first one.
    let aliased = format!("{read} let workers = s; std::thread::scope(|s| {{ workers.{} {shut} }});", read.trim_start_matches("s."));
    assert_eq!(test("", &format!("{aliased} drop(peer);"), ""), []);
    assert_eq!(test("", &aliased, "drop(peer);"), [(SOCKET_WAIT, 6)]);
    // The scope is not the socket that had its name.
    assert_eq!(test("let s = a.try_clone().unwrap();", &format!("{read} {shut}"), "drop(peer);"), [(SOCKET_WAIT, 6)]);
    // Both readers have ended before the shutdown.
    let first = format!("std::thread::scope(|s| {{ let first = {read} }});");
    let last = format!("{outside} read.join().unwrap(); {shut} ready.recv().unwrap();");
    assert_eq!(test(&first, "work();", &last), []);
}

/// A read that a cancel alone ends has the same two endings.
#[test]
fn a_canceled_read_without_a_shutdown_is_checked() {
    let src = "#[test]\nfn t() {\n    let socket = Arc::new(connect());\n    let reader = Arc::clone(&socket);\n    let read = std::thread::spawn(move || (&*reader).read(&mut [0; 1]));\n    cancel_io(&socket);\n    assert_eq!(read.join().unwrap().unwrap(), 0);\n}\n";
    assert_eq!(hits(src, &[]), [(SOCKET_WAIT, 7)]);
    // The shell of a system that has no such ending is not built there.
    assert_eq!(hits(&src.replace("#[test]", "#[cfg(not(windows))]\n#[test]"), &[]), []);
}

/// Code outside tests has a lint job of its own for each system.
#[test]
fn a_helper_outside_tests_is_not_read() {
    let src = "fn helper() -> u8 {\n    1\n}\n#[cfg(unix)]\npub fn f() -> u8 {\n    helper()\n}\n#[cfg(test)]\nmod tests {\n    fn own() -> u8 {\n        2\n    }\n    #[cfg(unix)]\n    #[test]\n    fn t() {\n        assert_eq!(super::f(), own());\n    }\n}\n";
    assert_eq!(hits_at("crates/x/src/lib.rs", src), [(SYSTEM_HELPER, 10)]);
    // A format string is a use, also with a width.
    let label = "#[cfg(test)]\nmod tests {\n    const LABEL: &str = \"a\";\n    #[cfg(unix)]\n    #[test]\n    fn t() {\n        assert_eq!(format!(\"{LABEL:>3}\"), \"  a\");\n    }\n}\n";
    assert_eq!(hits_at("crates/x/src/lib.rs", label), [(SYSTEM_HELPER, 3)]);
    // Also as the width itself, after the flag for zeros.
    let width = "const WIDTH: usize = 4;\n#[cfg(unix)]\n#[test]\nfn t() {\n    assert_eq!(format!(\"{:0WIDTH$}\", 1), \"0001\");\n}\n";
    assert_eq!(hits(width, &[]), [(SYSTEM_HELPER, 1)]);
    let everywhere = "#[test]\nfn all() {\n    assert_eq!(format!(\"{:0WIDTH$}\", 2), \"0002\");\n}\n";
    assert_eq!(hits(&format!("{width}{everywhere}"), &[]), []);
    let direct = width.replace("format!(\"{:0WIDTH$}\", 1), \"0001\"", "WIDTH, 4");
    assert_eq!(hits(&format!("{direct}{everywhere}"), &[]), []);
    // A field for one system has its helpers there alone.
    let field = "pub struct Packet {\n    #[cfg(unix)]\n    pub value: [u8; {\n        const fn width() -> usize {\n            1\n        }\n        width()\n    }],\n}\n";
    assert_eq!(hits(field, &[]), []);
}

/// A test can have the name of a helper in another module, and helpers that only call each other are used nowhere.
#[test]
fn a_helper_is_told_apart_from_a_test_and_from_its_callers() {
    let twin = "fn helper() -> u8 {\n    1\n}\n#[cfg(windows)]\nmod windows {\n    #[test]\n    fn helper() {\n        assert_eq!(super::helper(), 1);\n    }\n}\n#[cfg(unix)]\n#[test]\nfn t() {\n    assert_eq!(helper(), 1);\n}\n";
    assert_eq!(hits(twin, &[]), []);
    assert_eq!(hits(&twin.replace("super::helper()", "own()"), &[]), []);

    let pair = "fn even(n: u8) -> bool {\n    n == 0 || odd(n - 1)\n}\nfn odd(n: u8) -> bool {\n    n != 0 && even(n - 1)\n}\n";
    let caller = "#[test]\nfn t() {\n    assert_eq!(even(2), true);\n}\n";
    assert_eq!(hits(&format!("{pair}#[cfg(unix)]\n{caller}"), &[]), [(SYSTEM_HELPER, 1), (SYSTEM_HELPER, 4)]);
    assert_eq!(hits(&format!("{pair}{caller}"), &[]), []);
}

/// The paths and lines of the `thread/spawn` findings in a tree. Each file holds nothing else to find.
fn thread_spawns(tree: &Tree) -> Vec<(String, usize)> {
    findings_of(THREAD_SPAWN, tree)
}

/// One test, whose name is on line 2.
const ONE_TEST: &str = "#[test]\nfn t() {\n    assert_eq!(read(), 1);\n}\n";

#[test]
fn a_test_of_a_library_without_a_harness_never_runs() {
    let trial = ONE_TEST.replace("#[test]", "#[trial]");
    let tree = Tree::new(
        "harness-lib",
        &[
            // The library's test target pulls in `tests/it`, and Cargo runs one test file as a target of its own.
            (
                "crates/a/Cargo.toml",
                "[package]\nname = 'a'\nautotests = false\n[lib]\nharness = false\n[[test]]\nname = 'release'\npath = 'tests/release.rs'\n",
            ),
            ("crates/a/src/lib.rs", "mod inner;\nmod both;\n#[cfg(test)]\n#[path = \"../tests/it/main.rs\"]\nmod integration;\n"),
            ("crates/a/src/inner.rs", &format!("#[cfg(test)]\nmod tests {{\n{ONE_TEST}}}\n")),
            ("crates/a/src/both.rs", ONE_TEST),
            ("crates/a/tests/it/main.rs", "mod area;\nmod trials;\n#[path = \"support/src/lib.rs\"]\nmod support;\n"),
            // The folder of this file is no package.
            ("crates/a/tests/it/support/src/lib.rs", ONE_TEST),
            ("crates/a/tests/it/area/mod.rs", "mod deep;\n"),
            ("crates/a/tests/it/area/deep.rs", ONE_TEST),
            ("crates/a/tests/it/trials.rs", &trial),
            ("crates/a/tests/release.rs", &format!("#[path = \"../src/both.rs\"]\nmod both;\n{ONE_TEST}")),
            // The library's file has a name of its own.
            ("crates/b/Cargo.toml", "[package]\nname = 'b'\n[lib]\npath = 'code/b.rs'\nharness = false\n"),
            ("crates/b/code/b.rs", ONE_TEST),
            ("crates/c/Cargo.toml", "[package]\nname = 'c'\n[lib]\nharness = false\n"),
            ("crates/c/src/lib.rs", ONE_TEST),
            // The manifest gives the name of `tests/it` to another file, so Cargo finds no target there.
            ("crates/d/Cargo.toml", "[package]\nname = 'd'\n[lib]\nharness = false\n[[test]]\nname = 'it'\npath = 'checks/it.rs'\n"),
            ("crates/d/src/lib.rs", "#[path = \"../tests/it/main.rs\"]\nmod integration;\n"),
            ("crates/d/checks/it.rs", ONE_TEST),
            ("crates/d/tests/it/main.rs", ONE_TEST),
        ],
    );
    let found = [
        ("crates/a/src/inner.rs", 4),
        ("crates/a/tests/it/area/deep.rs", 2),
        ("crates/a/tests/it/support/src/lib.rs", 2),
        ("crates/b/code/b.rs", 2),
        ("crates/c/src/lib.rs", 2),
        ("crates/d/tests/it/main.rs", 2),
    ];
    assert_eq!(findings_of(HARNESS, &tree), found.map(|(path, line)| (path.to_owned(), line)));
    let message = check_tests(&tree.0).unwrap().findings.remove(0).message;
    assert!(message.contains("mark it `#[trial]` (`craft_ui::testing::trial`)"), "{message}");
    // Without the harness, `main` cannot call a function that still has its `#[test]`.
    assert!(message.contains("remove `#[test]` and call the plain function from the target's own `main`"), "{message}");
}

#[test]
fn a_target_of_another_package_does_not_replace_the_ones_that_cargo_finds() {
    let named = "[package]\nname = 'a'\n[lib]\npath = '../b/src/lib.rs'\nharness = false\n\
                 [[bin]]\nname = 'tool'\npath = '../b/src/main.rs'\nharness = false\n\
                 [[bin]]\nname = 'more'\npath = '../b/src/bin/more.rs'\nharness = false\n\
                 [[test]]\nname = 'it'\npath = '../b/tests/it.rs'\nharness = false\n\
                 [[test]]\nname = 'own'\npath = '../b/checks/own.rs'\nharness = false\n";
    let tree = Tree::new(
        "harness-other-package",
        &[
            ("crates/a/Cargo.toml", named),
            ("crates/b/Cargo.toml", "[package]\nname = 'b'\n"),
            ("crates/b/src/lib.rs", ONE_TEST),
            ("crates/b/src/main.rs", ONE_TEST),
            ("crates/b/src/bin/more.rs", ONE_TEST),
            ("crates/b/tests/it.rs", ONE_TEST),
            // Only the target of the first package compiles this file.
            ("crates/b/checks/own.rs", ONE_TEST),
        ],
    );
    assert_eq!(findings_of(HARNESS, &tree), [("crates/b/checks/own.rs".to_owned(), 2)]);
}

#[test]
fn a_test_of_a_test_target_without_a_harness_never_runs() {
    let tree = Tree::new(
        "harness-test-target",
        &[
            // The library has the standard harness, and shares one of its files with the target that has none.
            ("crates/a/Cargo.toml", "[package]\nname = 'a'\n[[test]]\nname = 'it'\nharness = false\n[[test]]\nname = 'flat'\nharness = false\n"),
            ("crates/a/src/lib.rs", &format!("mod shared;\n{ONE_TEST}")),
            ("crates/a/src/shared.rs", ONE_TEST),
            ("crates/a/src/main.rs", ONE_TEST),
            ("crates/a/tests/it/main.rs", "mod only;\n#[path = \"../../src/shared.rs\"]\nmod shared;\n"),
            ("crates/a/tests/it/only.rs", ONE_TEST),
            ("crates/a/tests/flat.rs", ONE_TEST),
            ("crates/a/tests/other.rs", ONE_TEST),
            ("crates/a/tests/more/main.rs", ONE_TEST),
            // `cargo test` does not build this library for tests, so its file runs in no target.
            (
                "crates/b/Cargo.toml",
                "[package]\nname = 'b'\n[lib]\ntest = false\n[[test]]\nname = 'it'\npath = 'tests/it/main.rs'\nharness = false\n",
            ),
            ("crates/b/src/lib.rs", "mod shared;\n"),
            ("crates/b/src/shared.rs", ONE_TEST),
            ("crates/b/tests/it/main.rs", "#[path = \"../../src/shared.rs\"]\nmod shared;\n"),
        ],
    );
    let found = ["crates/a/tests/flat.rs", "crates/a/tests/it/only.rs", "crates/b/src/shared.rs"];
    assert_eq!(findings_of(HARNESS, &tree), found.map(|path| (path.to_owned(), 2)));
}

#[test]
fn the_tests_of_targets_with_the_standard_harness_pass() {
    let tree = Tree::new(
        "harness-standard",
        &[
            ("crates/a/Cargo.toml", "[package]\nname = 'a'\n[lib]\ndoctest = false\n[[test]]\nname = 'it'\npath = 'tests/it/main.rs'\n"),
            ("crates/a/src/lib.rs", "mod inner;\n#[cfg(test)]\n#[path = \"../tests/kit/checks.rs\"]\nmod checks;\n"),
            ("crates/a/src/inner.rs", ONE_TEST),
            ("crates/a/tests/kit/checks.rs", ONE_TEST),
            ("crates/a/tests/it/main.rs", "mod area;\n"),
            ("crates/a/tests/it/area.rs", ONE_TEST),
            // Cargo still finds the library and its harness when a test without one names the same file.
            ("crates/b/Cargo.toml", "[package]\nname = 'b'\n[[test]]\nname = 'own'\npath = 'src/lib.rs'\nharness = false\n"),
            ("crates/b/src/lib.rs", ONE_TEST),
            // The same for a program that names the file of the library, and a library that names the file of the program.
            ("crates/c/Cargo.toml", "[package]\nname = 'c'\n[[bin]]\nname = 'other'\npath = 'src/lib.rs'\nharness = false\n"),
            ("crates/c/src/lib.rs", ONE_TEST),
            ("crates/d/Cargo.toml", "[package]\nname = 'd'\n[lib]\npath = 'src/main.rs'\ntest = false\n"),
            ("crates/d/src/main.rs", ONE_TEST),
        ],
    );
    assert_eq!(findings_of(HARNESS, &tree), []);
}

/// The path, line and message of each `test/harness` finding in a tree. Each file holds nothing else to find.
fn harness_messages(tree: &Tree) -> Vec<(String, usize, String)> {
    let messages = check_tests(&tree.0).unwrap().findings.into_iter().map(|f| f.message);
    findings_of(HARNESS, tree).into_iter().zip(messages).map(|((path, line), message)| (path, line, message)).collect()
}

/// Checks the paths and lines of `found`, and that each message holds the text beside them.
fn assert_harness(tree: &Tree, expected: &[(&str, usize, &str)]) {
    let found = harness_messages(tree);
    let places: Vec<_> = found.iter().map(|(path, line, _)| (path.as_str(), *line)).collect();
    assert_eq!(places, expected.iter().map(|&(path, line, _)| (path, line)).collect::<Vec<_>>());
    for ((path, _, message), (_, _, part)) in found.iter().zip(expected) {
        assert!(message.contains(part), "{path}: {message}");
    }
}

#[test]
fn a_test_of_a_library_that_cargo_test_skips_never_runs() {
    let trial = ONE_TEST.replace("#[test]", "#[trial]");
    let tree = Tree::new(
        "harness-skipped-lib",
        &[
            (
                "crates/a/Cargo.toml",
                "[package]\nname = 'a'\n[lib]\ntest = false\n[[test]]\nname = 'it'\npath = 'tests/it/main.rs'\nharness = false\n",
            ),
            (
                "crates/a/src/lib.rs",
                "mod inner;\nmod both;\nmod cases;\n#[cfg(feature = \"suite\")]\nmod suite;\n#[cfg(test)]\nmod checks;\n#[path = \"../tests/it/shared.rs\"]\nmod shared;\n",
            ),
            // The trials of the library run in `tests/it`, but `cfg(test)` is off for the library there.
            ("crates/a/src/inner.rs", &format!("{trial}#[cfg(test)]\nmod tests {{\n{trial}}}\n#[cfg(test)]\nmod more {{\n{ONE_TEST}}}\n")),
            ("crates/a/src/both.rs", ONE_TEST),
            ("crates/a/src/suite.rs", &trial),
            ("crates/a/src/checks.rs", "mod deep;\n"),
            ("crates/a/src/checks/deep.rs", &trial),
            // In the tokens of a macro, a `cfg` counts for its own item only.
            (
                "crates/a/src/cases.rs",
                &format!("cases! {{\n#[cfg(test)]\n{trial}{trial}#[cfg(test)]\nmod m {{\n{trial}}}\n#[cfg(test)]\nuse x::y;\n{trial}}}\n"),
            ),
            // The program is a target with the standard harness, and compiles one file of the library.
            ("crates/a/src/main.rs", &format!("mod both;\n{ONE_TEST}")),
            ("crates/a/tests/it/main.rs", "mod shared;\n"),
            ("crates/a/tests/it/shared.rs", &format!("#[cfg(test)]\n{trial}")),
            // `harness = false` changes nothing in a library that `cargo test` skips.
            ("crates/b/Cargo.toml", "[package]\nname = 'b'\n[lib]\nharness = false\ntest = false\n"),
            ("crates/b/src/lib.rs", ONE_TEST),
            // A library that `cargo test` runs.
            ("crates/c/Cargo.toml", "[package]\nname = 'c'\n[lib]\ntest = true\n"),
            ("crates/c/src/lib.rs", ONE_TEST),
        ],
    );
    let (as_trial, for_suite) = ("mark it `#[trial]` (`craft_ui::testing::trial`) under `#[cfg(feature = \"suite\")]`", "`cfg(test)` is never on");
    let expected = [
        ("crates/a/src/cases.rs", 4, for_suite),
        ("crates/a/src/cases.rs", 14, for_suite),
        ("crates/a/src/checks/deep.rs", 2, for_suite),
        ("crates/a/src/inner.rs", 8, for_suite),
        ("crates/a/src/inner.rs", 15, as_trial),
        ("crates/b/src/lib.rs", 2, as_trial),
    ];
    assert_harness(&tree, &expected);
}

#[test]
fn a_test_of_an_example_or_a_benchmark_never_runs() {
    let trial = ONE_TEST.replace("#[test]", "#[trial]");
    let tree = Tree::new(
        "harness-example",
        &[
            (
                "crates/a/Cargo.toml",
                "[package]\nname = 'a'\n[[example]]\nname = 'tested'\ntest = true\n[[bin]]\nname = 'child'\npath = 'child.rs'\ntest = false\n",
            ),
            // Another file of the example is compiled by the library's tests too.
            ("crates/a/src/lib.rs", "#[cfg(test)]\n#[path = \"../examples/show/loaded.rs\"]\nmod loaded;\n"),
            ("crates/a/child.rs", ONE_TEST),
            ("crates/a/benches/speed.rs", ONE_TEST),
            ("crates/a/examples/folder/main.rs", "mod part;\n"),
            ("crates/a/examples/folder/part.rs", &trial),
            ("crates/a/examples/show.rs", "#[path = \"show/loaded.rs\"]\nmod loaded;\n#[path = \"show/probe.rs\"]\nmod probe;\n"),
            ("crates/a/examples/show/loaded.rs", ONE_TEST),
            ("crates/a/examples/show/probe.rs", ONE_TEST),
            ("crates/a/examples/tested.rs", ONE_TEST),
            // No target starts at a file of this folder.
            ("crates/b/Cargo.toml", "[package]\nname = 'b'\nautoexamples = false\n"),
            ("crates/b/src/lib.rs", ""),
            ("crates/b/examples/unused.rs", ONE_TEST),
            // The manifest gives the names of these two to other files, so Cargo finds no target there.
            (
                "crates/c/Cargo.toml",
                "[package]\nname = 'c'\n[[example]]\nname = 'show'\npath = 'code/show.rs'\n[[bench]]\nname = 'speed'\npath = 'code/speed.rs'\n",
            ),
            ("crates/c/src/lib.rs", ""),
            ("crates/c/code/show.rs", ONE_TEST),
            ("crates/c/code/speed.rs", ""),
            ("crates/c/benches/speed.rs", ONE_TEST),
            ("crates/c/examples/show/main.rs", ONE_TEST),
            // These two have the name of their folder, and Cargo does not look at a file that starts with a dot.
            ("crates/d/Cargo.toml", "[package]\nname = 'd'\n"),
            ("crates/d/src/lib.rs", ""),
            ("crates/d/benches/benches/main.rs", ONE_TEST),
            ("crates/d/examples/examples/main.rs", ONE_TEST),
            ("crates/d/examples/.draft.rs", ONE_TEST),
            ("crates/d/tests/tests/main.rs", ONE_TEST),
        ],
    );
    let expected = [
        ("crates/a/benches/speed.rs", 2, "`#[test]` fn `t` never runs"),
        ("crates/a/child.rs", 2, "`#[test]` fn `t` never runs"),
        ("crates/a/examples/folder/part.rs", 2, "move it to a file of a target whose `main` runs trials"),
        ("crates/a/examples/show/probe.rs", 2, "move it to a file of a test target"),
        ("crates/c/code/show.rs", 2, "`#[test]` fn `t` never runs"),
        ("crates/d/benches/benches/main.rs", 2, "`#[test]` fn `t` never runs"),
        ("crates/d/examples/examples/main.rs", 2, "`#[test]` fn `t` never runs"),
    ];
    assert_harness(&tree, &expected);
}

#[test]
fn every_form_of_a_test_needs_the_harness() {
    let body = "() {\n    assert_eq!(read(), 1);\n}\n";
    let forms = [
        ("#[tokio::test(flavor = \"current_thread\")]\nasync fn t", true),
        ("#[rstest]\nfn t", true),
        ("#[test_case(1)]\nfn t", true),
        ("#[cfg_attr(not(target_arch = \"wasm32\"), test)]\nfn t", true),
        ("#[cfg_attr(test, inline)]\nfn t", false),
        ("#[wasm_bindgen_test]\nfn t", false),
        ("#[craft_ui::testing::trial]\nfn t", false),
        ("fn t", false),
    ];
    let checked = |name: &str, src: &str| {
        let manifest = "[package]\nname = 'a'\n[lib]\nharness = false\n";
        findings_of(HARNESS, &Tree::new(name, &[("crates/a/Cargo.toml", manifest), ("crates/a/src/lib.rs", src)]))
    };
    let at = |line: usize| vec![("crates/a/src/lib.rs".to_owned(), line)];
    for (form, found) in forms {
        let expected = if found { at(2) } else { Vec::new() };
        assert_eq!(checked("harness-forms", &format!("{form}{body}")), expected, "{form}");
        // The same function in the tokens of a macro.
        let expected = if found { at(3) } else { Vec::new() };
        assert_eq!(checked("harness-forms", &format!("cases! {{\n{form}{body}}}\n")), expected, "{form} in a macro");
    }
    let defined = "macro_rules! case {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            assert_eq!(read(), 1);\n        }\n    };\n}\n";
    assert_eq!(checked("harness-forms", defined), at(4));
    let taken = "macro_rules! case {\n    (#[test] fn $name:ident() $body:block) => {\n        #[trial]\n        fn $name() $body\n    };\n}\n";
    assert_eq!(checked("harness-forms", taken), []);
    let quoted = "const SRC: &str = stringify!(#[test] fn t() {});\nfn made() -> TokenStream {\n    quote::quote! { #[test] fn t() {} }\n}\n";
    assert_eq!(checked("harness-forms", quoted), []);
    let quoted_by_a_macro = "macro_rules! source {\n    () => {\n        stringify!(#[test] fn t() {})\n    };\n}\n";
    assert_eq!(checked("harness-forms", quoted_by_a_macro), []);
    let conditional = ONE_TEST.replace("#[test]", "#[cfg_attr(not(target_arch = \"wasm32\"), test)]");
    for test in [ONE_TEST, conditional.as_str()] {
        let marked = format!("// test/harness: allow(the target's `main` calls it)\n{test}");
        assert_eq!(checked("harness-forms", &marked), [], "{marked}");
    }
}

#[test]
fn the_message_says_that_no_trial_of_a_macro_is_registered() {
    let source = format!("{ONE_TEST}cases! {{\n{ONE_TEST}}}\n");
    let tree = Tree::new(
        "harness-macro-advice",
        &[("crates/a/Cargo.toml", "[package]\nname = 'a'\n[lib]\nharness = false\n"), ("crates/a/src/lib.rs", &source)],
    );
    let found: Vec<_> = harness_messages(&tree).into_iter().map(|(_, line, message)| (line, message.contains("outside the macro"))).collect();
    assert_eq!(found, [(2, false), (7, true)]);
}

#[test]
fn a_file_that_ships_is_checked_when_a_test_declares_it_too() {
    let plain = "pub fn start(agent: &ureq::Agent) {
    std::thread::spawn(read);
    agent.get(URL).header(\"Authorization\", TOKEN).call();
}
";
    let worker = [
        plain,
        "// thread/spawn: allow(the caller catches the panic)
pub fn run() {
    std::thread::spawn(read);
    std::thread::spawn(read);
}
trait Runs {
    // thread/spawn: allow(the caller catches the panic)
    fn run(&self) {
        std::thread::spawn(read);
        std::thread::spawn(read);
    }
}
",
    ]
    .concat();
    let tree = Tree::new(
        "shared-file",
        &[
            (
                "crates/a/Cargo.toml",
                "[package]\nname = 'a'\n[[bin]]\nname = 'run'\npath = 'tools/run.rs'\n[[test]]\nname = 'run'\npath = 'tools/run.rs'\n",
            ),
            ("crates/a/tools/run.rs", plain),
            (
                "crates/a/src/lib.rs",
                "mod worker;\n#[cfg(test)]\n#[path = \"worker.rs\"]\nmod test_worker;\nmod shared;\n#[cfg(test)]\nmod helper;\n#[path = \"../tests/server.rs\"]\nmod server;\n",
            ),
            ("crates/a/tests/server.rs", plain),
            ("crates/a/src/worker.rs", &worker),
            ("crates/a/src/shared.rs", "mod inner;\n"),
            ("crates/a/src/shared/inner.rs", &worker),
            ("crates/a/src/inner.rs", plain),
            ("crates/a/src/helper.rs", plain),
            ("crates/a/tests/it.rs", "#[path = \"../src/shared.rs\"]\nmod shared;\n#[path = \"../src/helper.rs\"]\nmod helper;\n"),
        ],
    );
    let found = ["crates/a/src/shared/inner.rs", "crates/a/src/worker.rs", "crates/a/tests/server.rs", "crates/a/tools/run.rs"];
    let report = check_tests(&tree.0).unwrap();
    let actual: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule, f.line)).collect();
    let expected: Vec<_> = found.into_iter().flat_map(|path| [(path.to_owned(), THREAD_SPAWN, 2), (path.to_owned(), LOGGED_CREDENTIAL, 3)]).collect();
    assert_eq!(actual, expected);
}

#[test]
fn a_target_that_cargo_finds_itself_ships_when_a_test_names_its_file() {
    let src = "pub fn start() {\n    std::thread::spawn(read);\n}\n";
    let helper = "#[path = \"../src/lib.rs\"]\nmod helper;\n#[path = \"../src/main.rs\"]\nmod program;\n#[path = \"../src/bin/run.rs\"]\nmod run;\n";
    let tests = "[[test]]\nname = 'lib'\npath = 'src/lib.rs'\n[[test]]\nname = 'main'\npath = 'src/main.rs'\n[[test]]\nname = 'run'\npath = 'src/bin/run.rs'\n";
    let tree = Tree::new(
        "found-targets",
        &[
            ("crates/a/Cargo.toml", &format!("[package]\nname = 'a'\n{tests}")),
            ("crates/a/src/lib.rs", src),
            ("crates/a/src/main.rs", src),
            ("crates/a/src/bin/run.rs", src),
            // Only a test uses the files at the usual places.
            ("crates/b/Cargo.toml", "[package]\nname = 'b'\nautobins = false\n[lib]\npath = 'code/lib.rs'\n"),
            ("crates/b/code/lib.rs", src),
            ("crates/b/src/lib.rs", src),
            ("crates/b/src/main.rs", src),
            ("crates/b/src/bin/run.rs", src),
            ("crates/b/tests/it.rs", helper),
            // The manifest names them without a path.
            (
                "crates/c/Cargo.toml",
                "[package]\nname = 'c'\nautolib = false\nautobins = false\n[lib]\nname = 'c'\n[[bin]]\nname = 'c'\n[[bin]]\nname = 'run'\n",
            ),
            ("crates/c/src/lib.rs", src),
            ("crates/c/src/main.rs", src),
            ("crates/c/src/bin/run.rs", src),
            ("crates/c/tests/it.rs", helper),
            ("crates/d/Cargo.toml", "[package]\nname = 'd'\nautolib = false\n"),
            ("crates/d/src/lib.rs", src),
            ("crates/d/src/main.rs", src),
            ("crates/d/tests/it.rs", helper),
        ],
    );
    let found = [
        "crates/a/src/bin/run.rs",
        "crates/a/src/lib.rs",
        "crates/a/src/main.rs",
        "crates/b/code/lib.rs",
        "crates/c/src/bin/run.rs",
        "crates/c/src/lib.rs",
        "crates/c/src/main.rs",
        "crates/d/src/main.rs",
    ];
    assert_eq!(thread_spawns(&tree), found.map(|path| (path.to_owned(), 2)));
}

#[test]
fn build_scripts_and_examples_may_start_threads_with_the_files_they_declare() {
    let src = "pub fn start() {\n    std::thread::spawn(read);\n}\n";
    let with = |modules: &str| format!("{src}{modules}");
    let tree = Tree::new(
        "developer-files",
        &[
            (
                "crates/a/Cargo.toml",
                "[package]\nname = 'a'\nbuild = 'tools/codegen.rs'\n[[bin]]\nname = 'tool'\npath = 'examples/tool.rs'\n[[example]]\nname = 'demo'\npath = 'src/demo.rs'\n",
            ),
            ("crates/a/tools/codegen.rs", &with("mod tables;\n#[path = \"../src/both.rs\"]\nmod both;\n")),
            ("crates/a/tools/tables.rs", src),
            ("crates/a/examples/tool.rs", src),
            ("crates/a/examples/load/src/main.rs", src),
            ("crates/a/src/lib.rs", "mod both;\nmod examples;\n"),
            ("crates/a/src/both.rs", src),
            ("crates/a/src/demo.rs", src),
            ("crates/a/src/examples/mod.rs", src),
            ("crates/a/examples/package/Cargo.toml", "[package]\nname = 'b'\n[[bin]]\nname = 'run'\npath = 'run.rs'\n"),
            ("crates/a/examples/package/run.rs", src),
            // The example is the library's file.
            ("crates/c/Cargo.toml", "[package]\nname = 'c'\n[[example]]\nname = 'whole'\npath = 'src/lib.rs'\n"),
            ("crates/c/src/lib.rs", src),
            ("crates/c/build.rs", &with("mod tables;\n")),
            ("crates/c/tables.rs", src),
        ],
    );
    let found = ["crates/a/examples/tool.rs", "crates/a/src/both.rs", "crates/a/src/examples/mod.rs", "crates/c/src/lib.rs"];
    assert_eq!(thread_spawns(&tree), found.map(|path| (path.to_owned(), 2)));
}

const NO_LINES: [usize; 0] = [];

/// Which lines of a crate's `lib.rs` hold a `thread/spawn` finding.
fn spawn_lines(src: &str) -> Vec<usize> {
    let found = hits_at("crates/x/src/lib.rs", src);
    assert!(found.iter().all(|(rule, _)| *rule == THREAD_SPAWN), "{found:?}\n{src}");
    found.into_iter().map(|(_, line)| line).collect()
}

#[test]
fn a_negated_condition_of_a_thread_spawn_is_read() {
    let lines = |condition: &str| spawn_lines(&format!("#[cfg({condition})]\nfn f() {{\n    std::thread::spawn(read);\n}}\n"));
    for tests_only in ["not(not(test))", "not(any(not(test), windows))", "all(unix, not(not(feature = \"testing\")))"] {
        assert_eq!(lines(tests_only), NO_LINES, "{tests_only}");
    }
    for ships in ["not(test)", "any(test, windows)", "not(all(not(test), windows))", "not(any(test, windows))", "not(not(windows))"] {
        assert_eq!(lines(ships), [3], "{ships}");
    }
}

#[test]
fn a_thread_spawn_is_followed_through_the_modules_of_the_file() {
    let cases: &[(&str, &[usize])] = &[
        // More renames than a person would write.
        ("use std::thread as a;\nuse a as b;\nuse b as c;\nuse c as d;\nuse d as e;\nuse e as g;\nfn f() {\n    g::spawn(read);\n}\n", &[8]),
        // Imports that name each other lead nowhere.
        ("use self::b as a;\nuse self::a as b;\nfn f() {\n    a::spawn(read);\n}\n", &[]),
        ("use std::thread;\nmod child {\n    use super::thread;\n    fn f() {\n        thread::spawn(read);\n    }\n}\n", &[5]),
        (
            "use std::thread;\nmod child {\n    fn f() {\n        super::thread::spawn(read);\n        crate::thread::spawn(read);\n        thread::spawn(read);\n    }\n}\n",
            &[4, 5],
        ),
        (
            "use std::thread;\nmod child {\n    use super::*;\n    mod inner {\n        use super::super::*;\n        fn f() {\n            thread::spawn(read);\n        }\n    }\n    fn f() {\n        thread::spawn(read);\n    }\n}\n",
            &[7, 11],
        ),
        (
            "mod pool {\n    pub use std::thread::spawn;\n}\nuse pool::*;\nfn f() {\n    pool::spawn(read);\n    spawn(read);\n    self::spawn(read);\n}\n",
            &[6, 7, 8],
        ),
        ("use std::*;\nfn f() {\n    thread::spawn(read);\n}\n", &[3]),
        ("extern crate std as base;\nuse base::thread;\nfn f() {\n    thread::spawn(read);\n}\n", &[4]),
        ("#[cfg(windows)]\nuse pool::start;\n#[cfg(unix)]\nuse thread::spawn as start;\nuse std::thread;\nfn f() {\n    start(read);\n}\n", &[7]),
        // The second glob starts from a name that the first one brings.
        ("mod exports {\n    pub use std::thread;\n}\nuse exports::*;\nuse thread::*;\nfn f() {\n    spawn(read);\n}\n", &[7]),
        // On other systems the name is the one of the glob.
        ("use std::thread::*;\n#[cfg(windows)]\nconst spawn: fn(fn()) = |work| work();\nfn f() {\n    spawn(read);\n}\n", &[5]),
        (
            "struct std;\nuse ::std::thread;\nfn f() {\n    ::std::thread::spawn(read);\n    thread::spawn(read);\n    std::thread::spawn(read);\n}\n",
            &[4, 5],
        ),
        (
            "use std::thread::spawn;\nmod pool {\n    pub fn spawn(work: fn()) {}\n}\nfn f() {\n    #[cfg(windows)]\n    use pool::*;\n    spawn(read);\n}\n",
            &[8],
        ),
        // The glob leaves the private function out.
        ("use std::thread::spawn;\nmod pool {\n    fn spawn(work: fn()) {}\n}\nfn f() {\n    use pool::*;\n    spawn(read);\n}\n", &[7]),
        ("mod pool {\n    pub use crate::pool as alias;\n    pub use std::thread::spawn;\n}\nfn f() {\n    pool::alias::spawn(read);\n}\n", &[6]),
        // A module does not see the imports of the one around it.
        (
            "use std::thread::spawn;\nmod pool {\n    pub fn spawn(work: fn()) {}\n}\nmod child {\n    use crate::pool::*;\n    fn f() {\n        spawn(read);\n    }\n}\n",
            &[],
        ),
    ];
    for (src, lines) in cases {
        assert_eq!(spawn_lines(src), *lines, "{src}");
    }
    // Each name has two meanings, so the ways to the last one double with each.
    let steps = (0..40).map(|i| format!("#[cfg(windows)]\nuse t{i} as t{};\n#[cfg(not(windows))]\nuse t{i} as t{0};\n", i + 1));
    let chain: String = steps.collect();
    assert_eq!(spawn_lines(&format!("fn f() {{ t40::spawn(read); }}\nuse std::thread as t0;\n{chain}")), [1]);
    // A chain too long to follow is reported.
    let chain: String = (0..5000).map(|i| format!("use t{i} as t{};\n", i + 1)).collect();
    assert_eq!(spawn_lines(&format!("fn f() {{ t5000::spawn(read); }}\nuse std::thread as t0;\n{chain}")), [1]);
    // `crate` names another file there.
    let module = "use std::thread;\nfn f() {\n    crate::thread::spawn(read);\n    self::thread::spawn(read);\n    super::thread::spawn(read);\n}\n";
    assert_eq!(hits_at("crates/x/src/worker.rs", module), [(THREAD_SPAWN, 4)]);
}

#[test]
fn a_name_of_the_file_hides_one_of_std_thread() {
    for item in [
        "const spawn: fn(fn()) = |work| work();",
        "static spawn: fn(fn()) = |work| work();",
        "struct spawn(fn());",
        "extern \"C\" { fn spawn(work: fn()); }",
    ] {
        assert_eq!(spawn_lines(&format!("use std::thread::spawn;\nfn f() {{\n    {item}\n    spawn(read);\n}}\n")), NO_LINES, "{item}");
    }
    // A type and a function can share a name, and a test's constant is not there in a program.
    for item in [
        "struct spawn {}",
        "#[cfg(test)] const spawn: fn(fn()) = |work| work();",
        "#[cfg(test)] use pool::spawn;",
        "extern \"C\" { #[cfg(test)] fn spawn(work: fn()); }",
    ] {
        assert_eq!(spawn_lines(&format!("use std::thread::spawn;\nfn f() {{\n    {item}\n    spawn(read);\n}}\n")), [4], "{item}");
    }
    let hidden = [
        "fn f<Scope: Pool>(s: &Scope) { s.spawn(read); }",
        "impl<Scope: Pool> Jobs<Scope> { fn f(s: &Scope) { s.spawn(read); } }",
        "trait Jobs<Scope: Pool> { fn f(s: &Scope) { Scope::spawn(s, read); } }",
        "mod own { struct Scope; fn f(s: &Scope) { s.spawn(read); } }",
        "fn f() { enum Scope {} let g = |s: &Scope| s.spawn(read); }",
    ];
    for code in hidden {
        assert_eq!(spawn_lines(&format!("use std::thread::Scope;\n{code}\n")), NO_LINES, "{code}");
    }
    assert_eq!(spawn_lines("use std::thread::Scope;\nfn f<T: Pool>(s: &Scope, t: &T) { t.spawn(read); s.spawn(read); }\n"), [2]);
}

#[test]
fn a_local_under_a_cfg_does_not_hide_a_thread_spawn() {
    let lines = |params: &str, body: &str| spawn_lines(&format!("use std::thread::spawn;\nfn f({params}) {{\n    {body}\n}}\n"));
    for (params, body) in [
        ("", "#[cfg(windows)] let spawn = |work: fn()| work(); spawn(read);"),
        ("#[cfg(windows)] spawn: fn(fn())", "spawn(read);"),
        ("#[cfg(test)] spawn: fn(fn())", "spawn(read);"),
        ("jobs: Jobs", "let Jobs { #[cfg(windows)] spawn, .. } = jobs; spawn(read);"),
        ("jobs: Jobs", "let Jobs { #[cfg(test)] spawn, .. } = jobs; spawn(read);"),
        ("", "let run = |#[cfg(windows)] spawn: fn(fn())| spawn(read);"),
        ("s: &std::thread::Scope", "#[cfg(windows)] let s = pool(); s.spawn(read);"),
    ] {
        assert_eq!(lines(params, body), [3], "{params} {body}");
    }
    for (params, body) in [
        ("", "let spawn = |work: fn()| work(); spawn(read);"),
        ("spawn: fn(fn())", "#[cfg(windows)] let spawn = |work: fn()| work(); spawn(read);"),
        ("", "#[cfg(windows)] let spawn = |work: fn()| work(); let spawn = |work: fn()| work(); spawn(read);"),
        ("jobs: Jobs", "let Jobs { spawn, #[cfg(windows)] other, .. } = jobs; spawn(read);"),
        ("s: &std::thread::Scope", "let s = pool(); #[cfg(windows)] let s = pool(); s.spawn(read);"),
    ] {
        assert_eq!(lines(params, body), NO_LINES, "{params} {body}");
    }
    assert_eq!(spawn_lines("use std::thread::Scope;\nfn f<#[cfg(windows)] Scope: Pool>(s: &Scope) { s.spawn(read); }\n"), [2]);
}

#[test]
fn an_import_hides_only_a_name_of_the_kind_it_brings() {
    let lines = |pool: &str, import: &str| {
        spawn_lines(&format!("use std::thread::spawn;\nmod pool {{\n    {pool}\n}}\nfn f() {{\n    {import}\n    spawn(read);\n}}\n"))
    };
    for pool in ["pub struct spawn {}", "pub mod spawn {}", "pub mod inner { pub enum spawn {} } pub use inner::spawn;"] {
        assert_eq!(lines(pool, "use pool::spawn;"), [7], "{pool}");
        assert_eq!(lines(pool, "use pool::*;"), [7], "{pool}");
    }
    for pool in [
        "pub fn spawn(work: fn()) {}",
        "pub struct spawn(pub fn());",
        "pub struct spawn {} pub fn spawn(work: fn()) {}",
        "#[cfg(windows)] pub fn spawn(work: fn()) {} #[cfg(unix)] pub fn spawn(work: fn()) {}",
        "pub use other::spawn;",
        // What the macro declares is unknown.
        "declare!(spawn);",
    ] {
        assert_eq!(lines(pool, "use pool::spawn;"), NO_LINES, "{pool}");
    }
}

#[test]
fn a_module_imported_under_the_name_of_a_function_does_not_hide_it() {
    let lines = |outer: &str| spawn_lines(&format!("use std::thread::spawn;\n{outer}\nfn f() {{\n    use pool as spawn;\n    spawn(read);\n}}\n"));
    for outer in [
        "mod pool {}",
        "mod pool;",
        "enum pool {}",
        "mod other { pub mod pool {} } use other::pool;",
        "use std::thread as pool;",
        "#[cfg(windows)] mod pool {}",
    ] {
        assert_eq!(lines(outer), [5], "{outer}");
    }
    // The last two names can be functions.
    for outer in ["fn pool(work: fn()) {}", "mod pool {} fn pool(work: fn()) {}", "use other::pool;", ""] {
        assert_eq!(lines(outer), NO_LINES, "{outer}");
    }
}

#[test]
fn the_innermost_of_a_local_and_an_item_is_the_one_a_thread_spawn_names() {
    let lines = |params: &str, body: &str| spawn_lines(&format!("use std::thread::Scope;\nfn f({params}) {{\n    {body}\n}}\n"));
    let own = "spawn: fn(fn())";
    for (params, body) in [
        (own, "{ use std::thread::spawn; spawn(read); }"),
        (own, "{ use std::thread::*; spawn(read); }"),
        (own, "{ #[cfg(windows)] use std::thread::spawn; spawn(read); }"),
        ("", "let spawn = pool(); { use std::thread::spawn; spawn(read); }"),
        ("", "let run = |spawn: fn(fn())| { use std::thread::spawn; spawn(read); };"),
        // Items do not see the locals of the function around them.
        (own, "use std::thread::spawn; const START: fn() = || { spawn(read); };"),
        ("s: &Scope", "{ struct s {} s.spawn(read); }"),
        ("s: &Scope", "{ #[cfg(windows)] static s: Pool = Pool; s.spawn(read); }"),
    ] {
        assert_eq!(lines(params, body), [3], "{params} {body}");
    }
    for (params, body) in [
        (own, "{ use std::thread::spawn; } spawn(read);"),
        (own, "{ use std::thread::spawn; let spawn = pool(); spawn(read); }"),
        (own, "use std::thread::spawn; { let spawn = pool(); { spawn(read); } }"),
        (own, "use std::thread::spawn; { let spawn = pool(); { #[cfg(windows)] fn spawn(work: fn()) {} spawn(read); } }"),
        ("s: &Scope", "{ static s: Pool = Pool; s.spawn(read); }"),
        ("s: &Scope", "{ use pool::s; s.spawn(read); }"),
        ("s: &Scope", "static START: fn() = || { s.spawn(read); };"),
    ] {
        assert_eq!(lines(params, body), NO_LINES, "{params} {body}");
    }
}

#[test]
fn a_raw_identifier_names_the_same_thread_spawn() {
    for code in [
        "fn f() { std::thread::r#spawn(read); }",
        "fn f() { r#std::r#thread::spawn(read); }",
        "use std::r#thread; fn f() { thread::spawn(read); }",
        "use std::thread::spawn as r#start; fn f() { start(read); }",
        "extern crate r#std as base; fn f() { base::thread::spawn(read); }",
        "mod r#pool { pub use std::thread::spawn; } fn f() { pool::spawn(read); }",
        "fn f(r#s: &std::thread::Scope) { s.spawn(read); }",
        "fn f(s: &std::thread::Scope) { r#s.r#spawn(read); }",
        "fn f(s: &std::thread::Scope) { std::thread::r#Scope::r#spawn(s, read); }",
        "fn f(s: &std::thread::Scope) { <std::thread::Scope<'_, '_>>::r#spawn(s, read); }",
    ] {
        assert_eq!(spawn_lines(code), [1], "{code}");
    }
    for code in [
        "fn f() { fn r#spawn(work: fn()) {} spawn(read); }",
        "fn f() { let r#spawn = pool(); spawn(read); }",
        "fn f(jobs: Jobs) { let Jobs { r#spawn, .. } = jobs; spawn(read); }",
        "fn f() { use pool::r#spawn; spawn(read); }",
        "fn f() { r#stringify!(std::thread::spawn(read)); }",
    ] {
        assert_eq!(spawn_lines(&format!("use std::thread::spawn; {code}")), NO_LINES, "{code}");
    }
}

#[test]
fn a_macro_named_like_one_that_quotes_can_start_a_thread() {
    let lines = |outer: &str, call: &str| spawn_lines(&format!("{outer}\nfn f() {{\n    {call}(std::thread::spawn(read));\n}}\n"));
    let own = "macro_rules! stringify { ($($t:tt)*) => { $($t)* } }";
    for (outer, call) in [
        (own, "stringify!"),
        ("macro_rules! r#quote { ($($t:tt)*) => { $($t)* } }", "quote!"),
        ("use pool::run as quote_spanned;", "quote_spanned!"),
        ("use pool::quote;", "quote!"),
        ("", "pool::stringify!"),
        ("", "crate::quote!"),
        ("use pool as quote;", "quote::quote!"),
        ("mod quote { pub use pool::quote; }", "quote::quote!"),
    ] {
        assert_eq!(lines(outer, call), [3], "{outer} {call}");
    }
    for (outer, call) in [
        ("", "stringify!"),
        (own, "std::stringify!"),
        ("", "::core::stringify!"),
        ("use quote::{quote, quote_spanned as stringify};", "quote!"),
        ("use quote::{quote, quote_spanned as stringify};", "stringify!"),
        ("use quote;", "quote::quote_spanned!"),
        ("use quote::quote;", "quote::quote!"),
        ("use std as base;", "base::stringify!"),
        ("use quote::{self};", "quote!"),
        ("use proc_macro::quote;", "quote!"),
        ("#[cfg(test)] use pool::quote;", "quote!"),
        ("#[cfg(test)] macro_rules! stringify { ($($t:tt)*) => { $($t)* } }", "stringify!"),
    ] {
        assert_eq!(lines(outer, call), NO_LINES, "{outer} {call}");
    }
}

#[test]
fn a_macro_in_test_code_leaves_the_quoting_ones_as_they_are() {
    let own = "macro_rules! stringify { ($($t:tt)*) => { $($t)* } }";
    let lines = |outer: &str| spawn_lines(&format!("{outer}\nfn f() {{\n    stringify!(std::thread::spawn(read));\n}}\n"));
    for (before, after) in [
        ("fn g() {", "{ OWN } }"),
        ("fn g() {", "let v = { OWN 1 }; }"),
        ("struct S; impl S {", "fn g() { OWN } }"),
        ("struct S; impl S {", "const C: u8 = { OWN 1 }; }"),
        ("trait T {", "fn g() { OWN } }"),
        ("trait T {", "const C: u8 = { OWN 1 }; }"),
        ("fn g(v: u8) { match v {", "1 => { OWN } _ => {} } }"),
        ("fn g() -> S { S {", "v: { OWN 1 } } }"),
    ] {
        let after = after.replace("OWN", own);
        let (test, product) = (format!("{before} #[cfg(test)] {after}"), format!("{before} {after}"));
        assert_eq!(lines(&test), NO_LINES, "{test}");
        assert_eq!(lines(&product), [3], "{product}");
    }
}

#[test]
fn a_renamed_macro_of_the_file_can_start_a_thread() {
    let run = "#[macro_export] macro_rules! run { ($($t:tt)*) => { $($t)* } }";
    let lines = |outer: &str, call: &str| spawn_lines(&format!("{outer}\nfn f() {{\n    {call}(std::thread::spawn(read));\n}}\n"));
    for (outer, call) in [
        (format!("{run} use run as stringify;"), "stringify!"),
        (format!("use run as stringify; {run}"), "stringify!"),
        (format!("{run} use walk as quote; use r#run as walk;"), "quote!"),
        ("use pool::run; use run as stringify;".to_owned(), "stringify!"),
    ] {
        assert_eq!(lines(&outer, call), [3], "{outer} {call}");
    }
    for (outer, call) in [
        (format!("{run} use run as walk;"), "stringify!"),
        (format!("#[cfg(test)] {run} use run as stringify;"), "stringify!"),
        (format!("{run} #[cfg(test)] use run as stringify;"), "stringify!"),
        ("use quote::quote as run; use run as stringify;".to_owned(), "stringify!"),
        ("use quote as stringify;".to_owned(), "stringify!"),
        ("use ::quote; use proc_macro::quote;".to_owned(), "quote!"),
    ] {
        assert_eq!(lines(&outer, call), NO_LINES, "{outer} {call}");
    }
}

#[test]
fn a_glob_import_brings_and_hides_only_the_names_it_reaches() {
    let own = "fn spawn(work: fn()) {}";
    let std = "use std::thread::spawn;";
    let lines =
        |outer: &str, pool: &str| spawn_lines(&format!("{outer}\nmod pool {{ {pool} }}\nfn f() {{\n    use pool::*;\n    spawn(read);\n}}\n"));
    // The function outside is called.
    for pool in [
        "use std::thread::spawn;",
        "pub(self) use std::thread::spawn;",
        "use std::thread::*;",
        "pub use std::thread::*; fn spawn(work: fn()) {}",
        "pub mod inner { pub(super) use std::thread::spawn; } pub use inner::*;",
        "pub mod inner { pub(in crate::pool) use std::thread::spawn; } pub use inner::*;",
    ] {
        assert_eq!(lines(own, pool), NO_LINES, "{pool}");
    }
    for pool in [
        "pub(crate) use std::thread::spawn;",
        "pub(super) use std::thread::spawn;",
        "pub(in crate) use std::thread::spawn;",
        "pub use std::thread::*;",
        "mod inner { pub use std::thread::spawn; } pub use inner::*;",
    ] {
        assert_eq!(lines(own, pool), [5], "{pool}");
    }
    // The function of the module is called.
    for pool in ["pub fn spawn(work: fn()) {}", "pub struct spawn(pub fn());", "mod inner { pub fn spawn(work: fn()) {} } pub use inner::*;"] {
        assert_eq!(lines(std, pool), NO_LINES, "{pool}");
    }
    for pool in [
        "pub struct spawn(fn());",
        "#[cfg(windows)] pub fn spawn(work: fn()) {}",
        "mod inner { pub fn spawn(work: fn()) {} } use inner::*;",
        "mod inner { pub fn spawn(work: fn()) {} } #[cfg(windows)] pub use inner::*;",
    ] {
        assert_eq!(lines(std, pool), [5], "{pool}");
    }
    // On other systems the glob starts from an enum, whose names are not read.
    let either = "use std::thread::spawn;\nmod pool { pub fn spawn(work: fn()) {} }\nenum Pool {}\nfn f() {\n    #[cfg(windows)]\n    use pool as Pool;\n    use Pool::*;\n    spawn(read);\n}\n";
    assert_eq!(spawn_lines(either), [8]);
    // A module sees the private names of those around it, also by a path from the start of the file.
    let child = "mod pool {\n    use std::thread::spawn;\n    mod child {\n        use crate::pool::*;\n        fn f() {\n            spawn(read);\n        }\n    }\n}\n";
    assert_eq!(spawn_lines(child), [6]);
}

#[test]
fn the_guard_of_a_matches_macro_can_start_a_thread() {
    let lines = |code: &str| spawn_lines(&format!("use std::thread::spawn;\nfn f(v: Option<fn(fn())>) {{\n    {code};\n}}\n"));
    for code in [
        "matches!(v, Some(_) if { spawn(read); true })",
        "matches!(spawn(read).join(), Ok(_) | Err(_))",
        "assert_matches!(v, Some(_) if ready(), \"{:?}\", spawn(read))",
    ] {
        assert_eq!(lines(code), [3], "{code}");
    }
    for code in ["matches!(v, Some(spawn) if { spawn(read); true })", "matches!(v, Some(_) if quoted(stringify!(spawn(read))))"] {
        assert_eq!(lines(code), NO_LINES, "{code}");
    }
}

#[test]
fn a_thread_spawn_marker_needs_a_reason_and_a_finding() {
    let found = |src: &str| -> Vec<_> {
        analyze_tests(src, Path::new("crates/x/src/lib.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    assert_eq!(found("fn f() {\n    // thread/spawn: allow()\n    std::thread::spawn(read);\n}\n"), [(TEST_MARKER, 2), (THREAD_SPAWN, 3)]);
    assert_eq!(found("fn f() {\n    // thread/spawn: allow(nothing starts here)\n    read();\n}\n"), [(TEST_MARKER, 2)]);
}

#[test]
fn a_waiting_places_marker_needs_a_reason_and_a_finding() {
    let found = |src: &str| hits_at("crates/x/src/lib.rs", src);
    let empty = concat!(
        "fn f(listener: &TcpListener) {\n",
        "    // server/waiting-places: allow()\n",
        "    for stream in listener.incoming() { serve(stream); }\n",
        "}\n",
    );
    assert_eq!(found(empty), [(TEST_MARKER, 2), (WAITING_PLACES, 3)]);
    let unused = concat!(
        "fn f(listener: &TcpListener, connections: &Connections) {\n",
        "    // server/waiting-places: allow(one connection is served at a time)\n",
        "    for stream in listener.incoming().flatten() {\n",
        "        let Ok(seat) = connections.admit_tcp(&stream) else { continue };\n",
        "        serve((stream, seat));\n",
        "    }\n",
        "}\n",
    );
    assert_eq!(found(unused), [(TEST_MARKER, 2)]);
}

#[test]
fn a_glob_import_names_the_items_of_std_thread() {
    let src = "use std::thread::*;\nfn f() {\n    spawn(read);\n    scope(|s| {\n        s.spawn(read);\n    });\n}\nfn g(s: &Scope) {\n    s.spawn(read);\n}\n";
    let found = |src: &str| -> Vec<_> {
        analyze_tests(src, Path::new("crates/x/src/lib.rs"), false, &|_| true).into_iter().map(|f| (f.rule, f.line)).collect()
    };
    assert_eq!(found(src), [3, 5, 9].map(|line| (THREAD_SPAWN, line)));
    assert_eq!(found(&src.replace("std::thread", "pool")), []);
}

#[test]
fn a_marker_names_its_rule_and_needs_a_reason() {
    let test = |marker: &str| format!("#[test]\nfn t() {{\n    {marker}\n    std::thread::sleep(WAIT);\n    assert!(done());\n}}\n");
    assert_eq!(hits(&test("// test/sleep: allow(the pause is what the test measures)"), &[]), []);
    assert_eq!(hits(&test("// test/sleep: allow()"), &[]), [(TEST_MARKER, 3), (SLEEP, 4)]);
    assert_eq!(hits(&test("// test/sleep: allow"), &[]), [(TEST_MARKER, 3), (SLEEP, 4)]);
    assert_eq!(hits(&test("// test/no-assertion: allow(another rule)"), &[]), [(TEST_MARKER, 3), (SLEEP, 4)]);
    let above = "// test/sleep: allow(every pause here is measured)\n#[test]\nfn t() {\n    std::thread::sleep(WAIT);\n    std::thread::sleep(WAIT);\n    assert!(done());\n}\n";
    assert_eq!(hits(above, &[]), []);
}

/// A test does real work through a helper of another file, and not through a function of its own file that only has the
/// name of one, or through a local or a method with that name.
#[test]
fn a_short_limit_counts_in_a_test_whose_helpers_do_real_work() {
    let test = |scanner: &str| {
        format!(
            "#[test]\nfn t() {{\n    let timeout = Duration::from_millis(650);\n    let scanner = {scanner};\n    receive(&scanner, timeout).unwrap();\n}}\n"
        )
    };
    let marked = format!("// test/short-limit: allow(the pipe holds the bytes already)\n{}", test("kit::within()"));
    let own = format!("fn within() -> Scanner {{\n    Scanner::new()\n}}\n\n#[cfg(test)]\nmod tests {{\n{}}}\n", test("within()"));
    let helper = "pub fn within() -> Scanner {\n    connected()\n}\n\nfn connected() -> Scanner {\n    let listener = TcpListener::bind(ANY).unwrap();\n    Scanner::at(listener)\n}\n";
    let tree = Tree::new(
        "short-limit",
        &[
            ("crates/a/tests/it/main.rs", "mod kit;\nmod called;\nmod local;\nmod method;\nmod marked;\n"),
            ("crates/a/tests/it/kit.rs", helper),
            ("crates/a/tests/it/called.rs", &test("kit::within()")),
            ("crates/a/tests/it/local.rs", &test("made(within)")),
            ("crates/a/tests/it/method.rs", &test("range.within()")),
            ("crates/a/tests/it/marked.rs", &marked),
            ("crates/a/src/lib.rs", &own),
        ],
    );
    let report = check_tests(&tree.0).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule, f.line)).collect();
    assert_eq!(found, [("crates/a/tests/it/called.rs".to_owned(), SHORT_LIMIT, 5)]);
}

/// `mem::drop` runs nothing of a closure where `mem` is the standard module: by the imports of the blocks and of the module
/// around the call, those from the modules around that one included.
#[test]
fn a_dropped_closure_goes_by_the_mem_that_its_call_can_name() {
    // A test that drops the closure which would take its short limit back. `imports` stands at the start of its body.
    let test = |imports: &str| {
        format!(
            "#[test]\nfn t() {{ {imports}\n    let mut stream = TcpStream::connect(PEER).unwrap();\n    \
             stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();\n    let clear = || stream.set_read_timeout(None).unwrap();\n    \
             mem::drop(clear);\n    stream.read_exact(&mut reply).unwrap();\n}}\n"
        )
    };
    let in_module = |imports: &str| format!("mod tests {{ {imports}\n{}}}\n", test(""));
    let of_block = "fn other_function() { use other::mem; mem::drop(3); }\n";
    // Each source has the test after its first line.
    for (src, is_standard) in [
        (format!("use std::mem;\n{}", test("")), true),
        (format!("use std::mem; {of_block}{}", test("")), true),
        (format!("{of_block}{}", test("use std::mem;")), true),
        (format!("use other::mem;\n{}", test("use std::mem;")), true),
        (format!("use other::mem;\n{}", test("{ use std::mem; }")), false),
        (format!("use std::mem;\n{}", test("use other::mem;")), false),
        (format!("use std::mem;\n{}", test("mod mem { pub fn drop(run: impl FnOnce()) { run() } }")), false),
        (format!("fn other_function() {{ use std::mem; }}\n{}", test("")), false),
        (format!("use std::mem; {}", in_module("use super::mem;")), true),
        (format!("use std::mem; {}", in_module("use super::{self as outer, mem};")), true),
        (format!("use std::mem; {}", in_module("use self::super::mem;")), true),
        (format!("use std::mem; {}", in_module("use super::*;")), true),
        (format!("use std::mem; mod outer {{ use super::mem; {}}}\n", in_module("use super::super::mem;")), true),
        (format!("use other::mem; {}", in_module("use super::mem;")), false),
        (format!("use std::mem; {}", in_module("use super::inner::mem;")), false),
        // From the module of another file.
        (format!("\n{}", test("use super::mem;")), true),
        (format!("use self::super::super::mem;\n{}", test("")), true),
        (format!("use std::mem; {}", in_module("use super::super::mem;")), true),
        (format!("use super::other::mem;\n{}", test("")), false),
        // In the arguments of a macro.
        (format!("\n{}", test("").replace("mem::drop(clear);", "assert!({ use std::mem; mem::drop(clear); true });")), true),
        (format!("\n{}", test("").replace("mem::drop(clear);", "assert!({ use other::mem; mem::drop(clear); true });")), false),
        (format!("use std::mem; {}", in_module("")), false),
        (format!("use std::mem as memory; {}", in_module("use super::memory as mem;")), false),
        (format!("use std::*;\n{}", test("")), true),
        (format!("use core::*;\n{}", test("")), true),
        (format!("{of_block}{}", test("use std::{fs::File, *};")), true),
        (format!("use std::*; {}", in_module("use super::*;")), true),
        (format!("use std::*; {}", in_module("use super::mem;")), true),
        // The import of the block goes before what is around it, and a module or an import of the name before a glob.
        (format!("use other::mem;\n{}", test("use std::*;")), true),
        (format!("use std::*;\n{}", test("mod mem { pub fn drop(run: impl FnOnce()) { run() } }")), false),
        (format!("use std::*; mod mem {{ pub fn drop(run: impl FnOnce()) {{ run() }} }}\n{}", test("")), false),
        (format!("use std::*; use other::mem;\n{}", test("")), false),
        (format!("fn other_function() {{ use std::*; }}\n{}", test("")), false),
        (format!("use std::*; {}", in_module("")), false),
        (format!("use std::fs::*;\n{}", test("")), false),
        // Code that does not compile, whose name leads back to itself.
        (format!("use self::mem;\n{}", test("")), false),
    ] {
        let expected = if is_standard { vec![(SHORT_LIMIT, 5)] } else { vec![] };
        assert_eq!(hits(&src, &[]), expected, "{src}");
    }
}

#[test]
fn a_limit_is_short_below_five_seconds_and_goes_by_a_name() {
    let test = |call: &str| format!("#[test]\nfn t() {{\n    let peer = TcpListener::bind(ANY).unwrap();\n    {call};\n}}\n");
    for call in [
        "peer.reply_within(Duration::from_millis(4_999)).unwrap()",
        "peer.reply(Options { read_timeout: Some(Duration::from_secs_f64(0.5)) }).unwrap()",
        "peer.reply(PeerLimits { first: Duration::from_millis(250) * 4 }).expect(\"a reply\")",
        "TcpStream::connect_timeout(&peer, Duration::from_millis(200)).unwrap()",
        "assert!(matches!(peer.reply_within(Duration::from_secs(1)), Reply::Frame(_)))",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)), Err(Refused))",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)).unwrap_err().kind(), ErrorKind::Refused)",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)).unwrap_err(), RecvTimeoutError::Disconnected)",
        "assert_eq!(Error::Peer(3), peer.reply_within(Duration::from_secs(1)).expect_err(\"a reply\"))",
        "assert!(!peer.reply_within(Duration::from_secs(1)).is_err())",
        "assert!(!peer.reply_within(Duration::from_secs(1)).is_none())",
        "assert!(peer.reply_within(Duration::from_secs(1)).err().is_none())",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)).err().unwrap().kind(), ErrorKind::Refused)",
    ] {
        assert_eq!(hits(&test(call), &[]), [(SHORT_LIMIT, 4)], "{call}");
    }
    let sequences = [
        "stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); if slow { stream.set_read_timeout(None).unwrap(); } \
         let n = stream.read(&mut buffer).unwrap()",
        "watcher.set_timeout(Duration::from_secs(1)); assert!(watcher.settles())",
        "match replies.recv_timeout(Duration::from_secs(1)) { Ok(_) | Err(RecvTimeoutError::Disconnected) => {} \
         Err(RecvTimeoutError::Timeout) => panic!(\"no reply\") }",
        "let limits = PeerLimits { first: Duration::from_secs(1) }; assert!(peer.answers(&limits))",
        "let mut timeout = LONG; timeout = Duration::from_secs(1); peer.reply(timeout).unwrap()",
        "match peer.reply_within(Duration::from_secs(1)) { Ok(reply) => check(reply), _ => panic!(\"no reply\") }",
        "let Ok(reply) = peer.reply_within(Duration::from_secs(1)) else { panic!(\"no reply\") }",
        "stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); let n = stream.read(&mut buffer).unwrap()",
        "stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); std::io::Read::read_exact(&mut stream, &mut reply).unwrap()",
        "let result = peer.reply_within(Duration::from_secs(1)); assert!(!result.is_err())",
        "let error = peer.reply_within(Duration::from_secs(1)).unwrap_err(); assert_eq!(error, RecvTimeoutError::Disconnected)",
        "let event = peer.next_within(Duration::from_secs(1)).unwrap(); assert!(event.is_some())",
        "let waits = Waits { short: Duration::from_secs(1), long: LONG }; peer.reply_within(waits.short).unwrap()",
        "let all = All { waits: Waits { first: Duration::from_secs(1) }, name }; peer.reply(&all.waits).unwrap()",
        "all.waits.timeout = Duration::from_secs(1); peer.reply(&all.waits).unwrap()",
        "peer.stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); peer.stream.read_exact(&mut reply).unwrap()",
        "if let Some(event) = peer.next_within(Duration::from_secs(1)).unwrap() { check(event) } else { panic!(\"no event\") }",
        "if let Some(event) = peer.next_within(Duration::from_secs(1)).unwrap() { check(event) } else { return Err(\"no event\".into()) }",
        "match peer.next_within(Duration::from_secs(1)).unwrap() { Some(event) => check(event), None => return Err(\"no event\".into()) }",
        "const WAIT: Duration = SHORT; const SHORT: Duration = Duration::from_secs(1); peer.reply(WAIT).unwrap()",
        "let mut timeout = Duration::from_secs(1); if slow { timeout = LONG; } peer.reply(timeout).unwrap()",
        "let mut timeout = Duration::from_secs(1); if slow { timeout = Duration::from_secs(10); } peer.reply(timeout).unwrap()",
        "let timeout; if slow { timeout = Duration::from_secs(4) } else { timeout = Duration::from_secs(1) } peer.reply_within(timeout * 2).unwrap()",
        "let mut timeout = Duration::from_secs(1); let mut later = move || timeout = LONG; later(); peer.reply(timeout).unwrap()",
        "let got; if slow { got = peer.next_within(Duration::from_secs(1)) } else { got = peer.next_within(LONG) } got.unwrap()",
        "stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); let clear = || stream.set_read_timeout(None).unwrap(); \
         drop(clear); stream.read_exact(&mut reply).unwrap()",
        "let clear = || stream.set_read_timeout(None).unwrap(); stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); \
         std::mem::drop(clear); stream.read_exact(&mut reply).unwrap()",
        // Both branches set it, one of them to the value from before.
        "let mut timeout = Duration::from_secs(1); if timeout.is_zero() { timeout = Duration::from_secs(10); } \
         else { timeout = Duration::from_secs(1); } peer.reply(timeout).unwrap()",
        "let mut got = first; if got.is_none() { got = peer.next_within(Duration::from_secs(1)); } else { got = peer.next_within(LONG); } \
         got.unwrap()",
        // One branch sets the error of its work, and the other a result that the limit can fail.
        "let mut got = first; if got.is_some() { got = peer.reply_within(LONG).err(); } \
         else { got = peer.reply_within(Duration::from_secs(1)).ok(); } got.unwrap()",
        "let mut got = first; if got.is_some() { got = peer.reply_within(Duration::from_secs(1)).ok(); } \
         else { got = peer.reply_within(LONG).err(); } got.unwrap()",
        "let limit = || stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); limit(); stream.read_exact(&mut reply).unwrap()",
        "let limit = |stream: &TcpStream| stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); limit(&stream); \
         stream.read_exact(&mut reply).unwrap()",
        "pair.first.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); pair.second.set_read_timeout(None).unwrap(); \
         pair.first.read_exact(&mut reply).unwrap()",
    ];
    for call in sequences {
        assert_eq!(hits(&test(call), &[]), [(SHORT_LIMIT, 4)], "{call}");
    }
    for call in [
        "let limits = PeerLimits { first: Duration::from_secs(1) }; assert!(limits.is_valid())",
        "let mut timeout = Duration::from_secs(1); timeout = LONG; peer.reply(timeout).unwrap()",
        // This `mem` is one of the file, which can call the closure.
        "mod mem { pub fn drop(last: impl FnOnce()) { last() } } stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); \
         let clear = || stream.set_read_timeout(None).unwrap(); mem::drop(clear); stream.read_exact(&mut reply).unwrap()",
        // Both branches set the error of the work.
        "let mut got = first; if got.is_some() { got = peer.reply_within(LONG).err(); } \
         else { got = peer.reply_within(Duration::from_secs(1)).err(); } got.unwrap()",
        "settings.timeout = Duration::from_secs(1); settings.timeout = LONG; peer.reply(&settings).unwrap()",
        "let mut limits = PeerLimits { first: Duration::from_secs(1) }; limits.first = LONG; peer.reply(&limits).unwrap()",
        "match peer.reply_within(Duration::from_secs(1)) { Ok(_) => panic!(\"a reply\"), Err(_) => {} }",
        "let Ok(reply) = peer.reply_within(Duration::from_secs(1)) else { return }",
        "stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); assert!(stream.nodelay().unwrap())",
        "peer.reply_within(Duration::from_secs(5)).unwrap()",
        "peer.reply_within(Duration::ZERO).unwrap()",
        "peer.reply_after(Duration::from_millis(5)).unwrap()",
        "peer.reply(PeerLimits { poll: Duration::from_millis(5) }).unwrap()",
        "Peer::with_timeout_of(peer).start(Duration::from_millis(5)).unwrap()",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)).unwrap_err().kind(), ErrorKind::TimedOut)",
        "assert!(matches!(peer.reply_within(Duration::from_secs(1)), Err(Error::Peer(text)) if text.contains(\"in time\")))",
        "assert!(matches!(peer.reply_within(Duration::from_secs(1)), Outcome::Hung(_)))",
        "assert!(matches!(peer.reply_within(Duration::from_secs(1)), Err(_)))",
        "assert!(matches!(peer.reply_within(Duration::from_secs(1)), Err(LinkError::Io(_))))",
        "stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); assert!(Read::read(&mut stream, &mut buffer).is_err())",
        "let limits = PeerLimits { first: Duration::from_secs(1) }; Peer::new(limits).unwrap()",
        "let mut timeout = Duration::from_secs(1); if timeout < least { timeout = LONG; } peer.reply(timeout).unwrap()",
        "let mut timeout = Duration::from_secs(1); if slow { timeout = LONG; } else { return; } peer.reply(timeout).unwrap()",
        "let mut timeout = LONG; let ask = move || peer.reply(timeout).unwrap(); timeout = Duration::from_secs(1); ask(); show(timeout)",
        "let mut timeout = LONG; if fast { timeout = Duration::from_secs(1); show(timeout); return; } peer.reply(timeout).unwrap()",
        "let mut got = peer.next_within(Duration::from_secs(1)); if got.is_none() { got = peer.next_within(LONG); } got.unwrap()",
        "let mut got = peer.next_within(Duration::from_secs(1)); let none = got.is_none(); if none { got = peer.next_within(LONG); } got.unwrap()",
        "stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); let clear = || stream.set_read_timeout(None).unwrap(); clear(); \
         stream.read_exact(&mut reply).unwrap()",
        "let limit = || stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); drop(limit); stream.read_exact(&mut reply).unwrap()",
        "let read = |stream: &mut TcpStream| stream.read_exact(&mut reply).unwrap(); \
         stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); read(&mut other)",
        "pair.first.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); pair.second.read_exact(&mut reply).unwrap()",
        "pair.first.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); pair.first.set_read_timeout(None).unwrap(); \
         pair.first.read_exact(&mut reply).unwrap()",
        // The closure reads the first socket, which has no limit.
        "let socket = UdpSocket::bind(ANY).unwrap(); let read = move || socket.recv(&mut [0; 1]).unwrap(); \
         let socket = UdpSocket::bind(ANY).unwrap(); socket.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); read()",
        "let mut timeout = Duration::from_secs(1); if timeout.is_zero() { timeout = Duration::from_secs(10); } else { timeout = LONG; } \
         peer.reply(timeout).unwrap()",
        // The error is that of the closure, and the test can expect it.
        "let read = || { if let Some(event) = peer.next_within(Duration::from_secs(1)).unwrap() { check(event) } else { return Err(\"no event\") } \
         Ok(()) }; assert!(read().is_err())",
    ] {
        assert_eq!(hits(&test(call), &[]), [], "{call}");
    }

    let nested = format!(
        "let c0 = || stream.set_read_timeout(None).unwrap(); {} stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap(); \
         stream.read_exact(&mut reply).unwrap()",
        closures_in_closures()
    );
    assert_eq!(hits(&test(&nested), &[]), [(SHORT_LIMIT, 4)]);

    let above = "const WAIT: Duration = SHORT;\nconst SHORT: Duration = Duration::from_secs(1);\n";
    assert_eq!(hits(&format!("{above}{}", test("peer.reply(WAIT).unwrap()")), &[]), [(SHORT_LIMIT, 6)]);
}

/// The panic after a limit that ran out makes a test pass when `#[should_panic]` can take it.
#[test]
fn a_test_that_expects_the_panic_of_a_timeout_is_right() {
    let ending = |attribute: &str, end: &str| {
        let src = format!(
            "#[test]\n#[should_panic{attribute}]\nfn t() {{\n    let peer = TcpListener::bind(ANY).unwrap();\n    \
             peer.reply_within(Duration::from_secs(1)).expect(\"a reply\");\n    {end}\n}}\n"
        );
        hits(&src, &[])
    };
    let test = |attribute: &str| ending(attribute, "panic!(\"a broken frame\");");
    let broken = "(expected = \"a broken frame\")";
    for end in ["{ panic!(\"a broken frame\"); }", "{ { panic!(\"a broken frame\") } }", "panic!(\"a broken frame\")"] {
        assert_eq!(ending(broken, end), [(SHORT_LIMIT, 5)], "{end}");
    }
    // The test can come here after the limit.
    assert_eq!(ending(broken, "if peer.is_late() { panic!(\"a broken frame\"); }"), []);
    for attribute in ["", "(expected = \"Timeout\")", "(expected = \"timed out\")", "(expected = \"called `Result::unwrap()`\")", " = \"a reply\""] {
        assert_eq!(test(attribute), [], "{attribute}");
    }
    assert_eq!(test("(expected = \"a broken frame\")"), [(SHORT_LIMIT, 5)]);
    assert_eq!(test("(expected = \"an invalid timestamp\")"), [(SHORT_LIMIT, 5)]);
}

/// A test that expects the limit to end the work can look at the outcome in several steps, and a limit counts only for
/// the call that gets it.
#[test]
fn a_limit_that_ends_the_work_is_right_in_every_form() {
    let test = |call: &str| format!("#[test]\nfn t() {{\n    let peer = TcpListener::bind(ANY).unwrap();\n    {call};\n}}\n");
    for call in [
        "let event = peer.next_within(Duration::from_secs(1)).unwrap(); assert!(event.is_none())",
        "let event = peer.next_within(Duration::from_secs(1)).unwrap(); assert_eq!(event, None)",
        "let mut event = first; event = peer.next_within(Duration::from_secs(1)).unwrap(); assert!(event.is_none())",
        "let Ok(event) = peer.next_within(Duration::from_secs(1)) else { panic!(\"no answer\") }; assert!(event.is_none())",
        "let done = peer.done_within(Duration::from_secs(1)).unwrap(); assert!(!done)",
        "match peer.next_within(Duration::from_secs(1)).unwrap() { None => {} Some(event) => panic!(\"{event}\") }",
        "if let Some(event) = peer.next_within(Duration::from_secs(1)).unwrap() { panic!(\"{event}\") }",
        "while let Some(event) = peer.next_within(Duration::from_secs(1)).unwrap() { seen.push(event) }",
        "let Some(event) = peer.next_within(Duration::from_secs(1)).unwrap() else { return }",
        "let error = peer.reply_within(Duration::from_secs(1)).unwrap_err(); assert_eq!(error, RecvTimeoutError::Timeout)",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)).unwrap_err(), RecvTimeoutError::Timeout)",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)).unwrap_err(), Kind::TIMED_OUT)",
        "assert_eq!(peer.reply_within(Duration::from_secs(1)).unwrap_err(), expected)",
        "assert!(peer.reply_within(Duration::from_secs(1)).err().is_some())",
        "let error = peer.reply_within(Duration::from_secs(1)).err(); assert!(error.is_some())",
        "let error = peer.reply_within(Duration::from_secs(1)).err().unwrap(); check(error)",
        "let error = peer.reply_within(Duration::from_secs(1)).err().unwrap(); assert_eq!(error.kind(), ErrorKind::TimedOut)",
        "assert!(!peer.reply_within(Duration::from_secs(1)).is_ok())",
        "let waits = Waits { short: Duration::from_secs(1), long: LONG }; peer.reply_within(waits.long).unwrap()",
        "let all = All { waits: Waits { first: Duration::from_secs(1) }, rest: LONG }; peer.reply_within(all.rest).unwrap()",
    ] {
        assert_eq!(hits(&test(call), &[]), [], "{call}");
    }
}

/// A folder of its own for this test process, removed when the value drops.
struct Tree(PathBuf);

impl Tree {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("craft-design-lint-test-lint-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (rel, src) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, src).unwrap();
        }
        Self(root)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_nearest_gitattributes_decides_whether_a_checkout_converts_a_file() {
    let src = concat!(
        "#[test]\nfn t() {\n",
        "    assert_eq!(include_str!(\"data/plain.txt\"), made());\n",
        "    assert_eq!(include_str!(\"data/fixed.txt\"), made());\n",
        "    assert_eq!(include_str!(\"data/deep/fixed.csv\"), made());\n",
        "    assert_eq!(include_str!(\"data/again.csv\"), made());\n",
        "    assert_eq!(include_str!(\"data/one-line.txt\"), made());\n",
        "    assert_eq!(include_bytes!(\"data/binary\"), made());\n",
        "    assert_eq!(include_str!(\"data/auto.txt\"), made());\n",
        "    assert_eq!(include_str!(\"../../../design/notes/fixed.md\"), made());\n",
        "    assert_eq!(include_str!(\"data/with space.txt\"), made());\n",
        "    assert_eq!(include_str!(\"data/one.txt\"), made());\n",
        "    assert_eq!(include_str!(\"data/one.tzt\"), made());\n",
        "    assert_eq!(include_str!(\"data/v7.md\"), made());\n",
        "    assert_eq!(include_str!(\"data/va.md\"), made());\n",
        "}\n"
    );
    let tree = Tree::new(
        "attributes",
        &[
            (".gitattributes", "# notes\ncrates/a/tests/data/fixed.txt text eol=lf\nauto.txt text eol=lf\ncrates/*/tests/**/*.csv -text\n"),
            (
                "crates/a/tests/data/.gitattributes",
                "again.csv text=auto\nauto.txt text=auto\n\"with space.txt\" text eol=lf\none.t[xy]t text eol=lf\nv[!a-f].md text eol=lf\n",
            ),
            ("crates/a/tests/data/one.txt", "a\nb\n"),
            ("crates/a/tests/data/one.tzt", "a\nb\n"),
            ("crates/a/tests/data/v7.md", "a\nb\n"),
            ("crates/a/tests/data/va.md", "a\nb\n"),
            ("crates/a/tests/data/with space.txt", "a\nb\n"),
            ("crates/a/tests/data/auto.txt", "a\nb\n"),
            ("design/notes/.gitattributes", "*.md text eol=lf\n"),
            ("design/notes/fixed.md", "a\nb\n"),
            ("crates/a/tests/t.rs", src),
            ("crates/a/tests/data/plain.txt", "a\nb\n"),
            ("crates/a/tests/data/fixed.txt", "a\nb\n"),
            ("crates/a/tests/data/deep/fixed.csv", "a\nb\n"),
            ("crates/a/tests/data/again.csv", "a\nb\n"),
            ("crates/a/tests/data/one-line.txt", "a"),
            ("crates/a/tests/data/binary", "a\n\0b\n"),
        ],
    );
    let found: Vec<_> = check_tests(&tree.0).unwrap().findings.iter().map(|f| (f.rule, f.line)).collect();
    assert_eq!(found, [3, 6, 13, 15].map(|line| (COMMITTED_TEXT, line)));
}

#[test]
fn helpers_of_the_crates_tests_and_of_test_kits_count_as_assertions() {
    let calls = |name: &str| format!("#[test]\nfn t() {{\n    {name}(1);\n}}\n");
    let tree = Tree::new(
        "helpers",
        &[
            ("crates/a/tests/it/kit.rs", "pub fn same(n: u8) {\n    deeper(n);\n}\nfn deeper(n: u8) {\n    assert_eq!(n, 1);\n}\n"),
            ("crates/a/tests/it/near.rs", &calls("same")),
            ("crates/a/tests/it/own.rs", &format!("{}fn same(n: u8) {{\n    print(n);\n}}\n", calls("same"))),
            ("crates/a/tests/it/wraps.rs", &format!("{}fn same(n: u8) {{\n    kit::same(n);\n}}\n", calls("same"))),
            ("crates/b/tests/it/far.rs", &calls("same")),
            ("crates/b/tests/it/kit_user.rs", &calls("sweep")),
            ("crates/b/tests/it/product.rs", &calls("parse")),
            ("crates/c/src/tests.rs", &format!("#[path = \"support.rs\"]\nmod support;\n{}", calls("loaded"))),
            ("crates/c/src/support.rs", "pub fn loaded(n: u8) {\n    assert_eq!(n, 1);\n}\n"),
            ("crates/b/src/lib.rs", "pub fn parse(n: u8) {\n    read(n).unwrap();\n}\n"),
            (
                "crates/media-testkit/src/lib.rs",
                "pub fn sweep(n: u8) {\n    assert_ne!(n, 0);\n}\nimpl Dir {\n    pub fn new(n: u8) -> Self {\n        Self::made(n)\n    }\n    fn made(n: u8) -> Self {\n        assert_ne!(n, 0);\n        Dir\n    }\n    pub fn holds(&self, n: u8) {\n        assert_eq!(n, 1);\n    }\n}\n",
            ),
            ("crates/ui-test-kit/src/lib.rs", "pub fn shows(n: u8) {\n    assert_ne!(n, 0);\n}\n"),
            ("crates/b/tests/it/ui_kit_user.rs", &calls("shows")),
            ("crates/b/tests/it/hostile_params.rs", &calls("parse")),
            ("crates/b/tests/it/same_type.rs", &calls("Dir::new")),
            ("crates/b/tests/it/other_type.rs", &calls("Parser::new")),
            ("crates/b/tests/it/method.rs", &calls("dir().holds")),
            ("crates/b/tests/it/free.rs", &calls("holds")),
        ],
    );
    let report = check_tests(&tree.0).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.to_string_lossy().replace('\\', "/"), f.rule)).collect();
    let silent = ["a/tests/it/own", "b/tests/it/far", "b/tests/it/free", "b/tests/it/other_type", "b/tests/it/product"]
        .map(|name| (format!("crates/{name}.rs"), NO_ASSERTION));
    assert_eq!(found, silent);
}

/// A workflow that lints `crates/{folder}` in `paths` and `{package}` in the clippy command, beside a command for one
/// package.
fn freebsd_workflow(folder: &str, package: &str) -> String {
    format!(
        "on:
  push:
    paths: &paths
      # - 'crates/commented/**'
      - 'crates/{folder}/**'
      - 'Cargo.toml'
jobs:
  lint:
    with:
      command: |
        cargo clippy -p craft-single --locked --target x86_64-unknown-freebsd -- -D warnings
        cargo clippy --all-targets --all-features --locked --target x86_64-unknown-freebsd \\
          -p {package} -- -D warnings
"
    )
}

/// The path, line and message of each `ci/freebsd-lint` finding in a tree with `workflow` and `files`. The files hold
/// nothing else to find. `crates/b` is the package `other-b`, and each other crate has the usual name.
fn freebsd_findings(name: &str, workflow: &str, files: &[(&str, &str)]) -> Vec<(String, usize, String)> {
    let manifests = [("a", "craft-a"), ("b", "other-b"), ("craft", "craft"), ("pkcs7", "craft-pkcs7"), ("testkit", "craft-testkit")]
        .map(|(folder, package)| (format!("crates/{folder}/Cargo.toml"), format!("[package]\nname = \"{package}\"\n")));
    let mut files = files.to_vec();
    files.extend(manifests.iter().map(|(path, text)| (path.as_str(), text.as_str())));
    files.push((".github/workflows/freebsd.yml", workflow));
    let tree = Tree::new(name, &files);
    let report = check_tests(&tree.0).unwrap();
    let found = report.findings.into_iter().map(|f| {
        assert_eq!(f.rule, FREEBSD_LINT, "{f}");
        (f.path.to_string_lossy().replace('\\', "/"), f.line, f.message)
    });
    found.collect()
}

#[test]
fn code_that_differs_on_freebsd_needs_the_freebsd_lint() {
    let differ = [
        "#[cfg(target_os = \"linux\")]\nfn f() {}\n",
        "#[cfg(not(any(windows, target_os = \"macos\", target_os = \"linux\")))]\nmod other;\n",
        "#[cfg(any(test, all(target_os = \"freebsd\", feature = \"a\")))]\nfn f() {}\n",
        "#![cfg_attr(target_os = \"linux\", allow(dead_code))]\n",
        "fn f() -> bool { cfg!(target_env = \"gnu\") }\n",
        "cfg_if! { if #[cfg(target_os = \"linux\")] { fn f() {} } }\n",
        "struct S { #[cfg(target_os = \"linux\")] fd: i32 }\n",
        "extern \"C\" { #[cfg(target_os = \"linux\")] fn f(); }\n",
        "impl S { #[cfg(target_os = \"linux\")] type T = (); }\n",
        // A processor can have both.
        "#[cfg(all(target_feature = \"a\", target_feature = \"b\", target_os = \"linux\"))]\nfn f() {}\n",
        // What comes after the code that the attribute leaves out.
        "macro_rules! m { () => { #[cfg(test)] fn f() -> bool { true } fn g() -> bool { cfg!(target_os = \"linux\") } }; }\n",
        "m! { #[cfg(test)] const F: fn() = f; const G: bool = cfg!(target_os = \"linux\"); }\n",
        "m! { S { #[cfg(test)] a: 1, b: cfg!(target_os = \"linux\") } }\n",
        "m! { match x { #[cfg(test)] S { a } => a, _ => cfg!(target_os = \"linux\") } }\n",
        "fn f() { println!(\"{} {}\", stringify!(a), cfg!(target_os = \"linux\")); }\n",
    ];
    let agree = [
        "macro_rules! m { () => { #[cfg(test)] fn f() { let _ = cfg!(target_os = \"linux\"); } }; }\n",
        "macro_rules! m { () => { #[cfg(test)] #[inline] pub(crate) const fn f() -> bool { cfg!(target_os = \"linux\") } }; }\n",
        "m! { #[cfg(test)] const F: [bool; 1] = { [cfg!(target_os = \"linux\")] }; }\n",
        "m! { #[cfg(test)] let on = S { on: cfg!(target_os = \"linux\") }; }\n",
        "m! { S { #[cfg(test)] a: cfg!(target_os = \"linux\"), b: 1 } }\n",
        "m! { match x { #[cfg(test)] S { a } => cfg!(target_os = \"linux\"), _ => a } }\n",
        "fn f() { println!(\"{}\", stringify!(cfg!(target_os = \"linux\"))); }\n",
        "impl S {\n    #[cfg(test)]\n    #[cfg(target_os = \"linux\")]\n    type T = ();\n    #[cfg(test)]\n    #[cfg(target_os = \"linux\")]\n    m!();\n}\n",
        "trait T {\n    #[cfg(windows)]\n    #[cfg(target_os = \"linux\")]\n    type T;\n    #[cfg(windows)]\n    #[cfg(target_os = \"linux\")]\n    m!();\n}\n",
        "extern \"C\" {\n    #[cfg(windows)]\n    #[cfg(target_os = \"linux\")]\n    fn f();\n    #[cfg(windows)]\n    #[cfg(target_os = \"linux\")]\n    static S: u8;\n}\n",
        "#[cfg(all(target_arch = \"x86_64\", target_arch = \"aarch64\", target_os = \"linux\"))]\nfn f() {}\n",
        "#[cfg(any(target_os = \"linux\", target_os = \"freebsd\"))]\nfn f() {}\n",
        "#[cfg(any(all(target_os = \"linux\", feature = \"a\"), all(target_os = \"freebsd\", feature = \"a\")))]\nfn f() {}\n",
        "#[cfg(any(all(target_os = \"linux\", feature = \"a\"), all(target_os = \"freebsd\", feature = r\"a\")))]\nfn f() {}\n",
        "#[cfg(all(unix, not(target_os = \"macos\"), target_arch = \"x86_64\"))]\nfn f() {}\n",
        "#[cfg(all(test, target_os = \"linux\"))]\nfn f() {}\n",
        "#[cfg(test)]\nmod tests {\n    #[cfg(target_os = \"linux\")]\n    fn f() {}\n}\n",
        "impl S {\n    #[cfg(test)]\n    fn f() -> bool { cfg!(target_os = \"linux\") }\n}\n",
        "cfg_if! { if #[cfg(test)] { fn f() -> bool { cfg!(target_os = \"linux\") } } }\n",
        "const TEXT: &str = stringify!(cfg!(target_os = \"linux\"));\n",
        "#![cfg(test)]\n#[cfg(target_os = \"linux\")]\nfn f() {}\n",
        r#"
trait T {
    #[cfg(windows)]
    fn f() -> bool { cfg!(target_os = "linux") }
    #[cfg(windows)]
    const FLAG: bool = cfg!(target_os = "linux");
}
impl S {
    #[cfg(test)]
    const FLAG: bool = cfg!(target_os = "linux");
}
enum E {
    #[cfg(windows)]
    V = cfg!(target_os = "linux") as isize,
}
fn f() {
    match true {
        #[cfg(windows)]
        true => cfg!(target_os = "linux"),
        _ => false,
    };
    S {
        #[cfg(windows)]
        flag: cfg!(target_os = "linux"),
    };
}
"#,
        "// target_os\n#[cfg(all(feature = \"a\", feature = \"b\", feature = \"c\", feature = \"d\", feature = \"e\", feature = \"f\", \
         feature = \"g\", feature = \"h\", feature = \"i\", feature = \"j\", feature = \"k\", feature = \"l\", feature = \"m\"))]\nfn f() {}\n",
        "#[cfg(windows)]\nmod windows {\n    #[cfg(target_os = \"linux\")]\n    fn f() {}\n}\n",
        "/// `#[cfg(target_os = \"linux\")]`\nfn f() -> &'static str { \"cfg(target_os = \\\"linux\\\")\" }\n",
    ];
    let workflow = freebsd_workflow("a", "craft-a");
    let found = |src: &str| freebsd_findings("freebsd-code", &workflow, &[("crates/a/src/lib.rs", ""), ("crates/b/src/lib.rs", src)]);
    for src in differ {
        let found = found(src);
        assert!(matches!(found.as_slice(), [(path, 1, _)] if path == "crates/b/src/lib.rs"), "{src}: {found:?}");
    }
    for src in agree {
        assert_eq!(found(src), [], "{src}");
    }
}

#[test]
fn a_crate_without_the_freebsd_lint_gets_one_finding_in_its_first_file() {
    let src = "#[cfg(target_os = \"linux\")]\nfn f() {}\n";
    let names: Vec<String> = (0..40).map(|n| format!("crates/b/src/m{n:02}.rs")).collect();
    let mut files: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), src)).collect();
    files.push(("crates/a/src/lib.rs", ""));
    let found = freebsd_findings("freebsd-first", &freebsd_workflow("a", "craft-a"), &files);
    assert!(matches!(found.as_slice(), [(path, 1, _)] if path == "crates/b/src/m00.rs"), "{found:?}");
}

#[test]
fn the_freebsd_lint_leaves_out_tests_and_the_crates_it_cannot_compile() {
    let src = "#[cfg(target_os = \"linux\")]\nfn f() {}\n";
    let files = [
        ("crates/a/src/lib.rs", src),
        ("crates/b/src/lib.rs", "#[cfg(test)]\nmod tests;\n"),
        ("crates/b/src/tests.rs", src),
        ("crates/b/tests/it/main.rs", src),
        ("crates/b/build.rs", src),
        ("crates/b/examples/show.rs", src),
        ("crates/testkit/src/lib.rs", src),
        ("crates/pkcs7/src/lib.rs", src),
        ("crates/no-package/src/lib.rs", src),
        ("crates/craft/src/lib.rs", src),
    ];
    assert_eq!(freebsd_findings("freebsd-left-out", &freebsd_workflow("a", "craft-a"), &files), []);
}

#[test]
fn a_root_without_the_freebsd_workflow_has_no_finding() {
    let tree = Tree::new(
        "freebsd-no-workflow",
        &[("crates/a/Cargo.toml", "[package]\nname = \"craft-a\"\n"), ("crates/a/src/lib.rs", "#[cfg(target_os = \"linux\")]\nfn f() {}\n")],
    );
    assert!(check_tests(&tree.0).unwrap().findings.is_empty());
}

#[test]
fn the_freebsd_workflow_must_fit_the_source_limit() {
    let workflow = ".github/workflows/freebsd.yml";
    let tree = Tree::new("freebsd-oversized", &[("crates/a/src/lib.rs", ""), (workflow, "")]);
    std::fs::File::create(tree.0.join(workflow)).unwrap().set_len(16 * 1024 * 1024 + 1).unwrap();
    let report = check_tests(&tree.0).unwrap();
    let found: Vec<_> = report.findings.iter().map(|f| (f.path.as_path(), f.rule)).collect();
    assert_eq!(found, [(Path::new(workflow), "parse")]);
    assert!(report.findings[0].message.contains("16 MiB limit"));
}

#[test]
fn the_two_lists_of_the_freebsd_lint_name_the_same_crates() {
    let files = [("crates/a/src/lib.rs", ""), ("crates/b/src/lib.rs", ""), ("crates/c/Cargo.toml", "[package]\nname = \"craft-c\"\n")];
    let found = |workflow: &str| freebsd_findings("freebsd-lists", workflow, &files);
    assert_eq!(found(&freebsd_workflow("b", "other-b")), [], "the package has the name of its manifest");
    assert_eq!(found(&freebsd_workflow("c", "craft-c")), []);
    let commented = freebsd_workflow("a", "craft-a").replace("'crates/a/**'", "'crates/a/**' # filesystem checks");
    assert_eq!(found(&commented), []);

    let both = found(&freebsd_workflow("a", "other-b"));
    let [(_, path, no_package), (_, command, no_path)] = both.as_slice() else { panic!("{both:?}") };
    assert!(path < command && no_package.contains("`-p craft-a`") && no_path.contains("'crates/b/**'"), "{both:?}");

    let equals = freebsd_workflow("a", "craft-a").replace("--target ", "--target=").replace("-p craft-a", "--package=craft-a");
    assert_eq!(found(&equals), []);
    // A command or a package in quotes is a part of an argument, also where the quotes go on in the next line.
    let echoed =
        "        echo 'cargo clippy --all-targets --all-features --target x86_64-unknown-freebsd -p other-b'\n        cargo clippy -p craft-single";
    assert_eq!(found(&freebsd_workflow("a", "craft-a").replace("        cargo clippy -p craft-single", echoed)), []);
    for text in ["'env.TEXT=\"-p other-b\"'", "'env.TEXT=\"a \\\n          -p other-b\"'"] {
        let configured = freebsd_workflow("a", "craft-a").replace("-p craft-a", &format!("--config {text} -p craft-a"));
        assert_eq!(found(&configured), [], "{text}");
    }
    // The quotes around a whole script are those of YAML.
    let script = "cargo clippy --all-targets --all-features --target x86_64-unknown-freebsd -p craft-a -- -D warnings";
    let (before, _) = freebsd_workflow("a", "craft-a").split_once("command: |").map(|(a, b)| (a.to_owned(), b.to_owned())).unwrap();
    for quote in ['\'', '"'] {
        assert_eq!(found(&format!("{before}command: {quote}{script}{quote}\n")), [], "{quote}");
    }
    let quoted = ["-p 'craft-a'", "-p \"craft-a\"", "--package='craft-a'", "--config 'env.TEXT=\"a;b\"' -p craft-a"];
    let whole = freebsd_workflow("a", "craft-a").replace("--target x86_64-unknown-freebsd \\", "'--target=x86_64-unknown-freebsd' \\");
    assert_eq!(found(&whole.replace("-p craft-a", "'--package=craft-a'")), []);
    let redirected = ["2>&1 -p craft-a", "&>log -p craft-a"];
    let escaped = ["--config \"env.TEXT=\\\"a;b\\\"\" -p craft-a", "--config a\\;b -p craft-a", "--config '\\' -p craft-a"];
    for quoted in quoted.into_iter().chain(redirected).chain(escaped) {
        assert_eq!(found(&freebsd_workflow("a", "craft-a").replace("-p craft-a", quoted)), [], "{quoted}");
    }
    // The command after it lints for another system.
    for next in ["; cargo clippy -p other-b", " && cargo clippy -p other-b", " | tee -p other-b"] {
        let line = format!("-- -D warnings{next}\n");
        assert_eq!(found(&freebsd_workflow("a", "craft-a").replace("-- -D warnings\n", &line)), [], "{next}");
    }

    let listed = |list: &str| {
        let block = "paths: &paths\n      # - 'crates/commented/**'\n      - 'crates/a/**'\n      - 'Cargo.toml'\n";
        let workflow = freebsd_workflow("a", "craft-a");
        assert_eq!(workflow.matches(block).count(), 1);
        found(&workflow.replace(block, list))
    };
    for list in [
        "paths: &paths ['Cargo.toml', 'crates/a/**'] # both\n",
        "paths: [crates/a/**]\n",
        "paths: [\n      'crates/a/**', # files\n      'Cargo.toml',\n    ]\n",
        // A comma or a bracket in quotes is a part of the entry.
        "paths: ['docs/a,crates/b/**', 'crates/a/**']\n",
        "paths: ['docs/[a-c]/**', 'crates/a/**']\n",
        "paths: [docs/what's-new/**, crates/a/**]\n",
        "paths: [\n      'docs/[a-c]/**',\n      \"crates/a/**\",\n    ]\n",
        "paths:\n      - 'docs/a,crates/b/**'\n      - 'crates/a/**'\n",
    ] {
        assert_eq!(listed(list), [], "{list}");
    }
    let other = listed("paths: ['crates/b/**']\n    branches: ['crates/a/**']\n");
    let [(_, _, no_package), (_, _, no_path)] = other.as_slice() else { panic!("{other:?}") };
    assert!(no_package.contains("`-p other-b`") && no_path.contains("'crates/a/**'"), "{other:?}");

    let gone = found(&freebsd_workflow("gone", "craft-gone"));
    let [(_, _, no_folder), (_, _, no_name)] = gone.as_slice() else { panic!("{gone:?}") };
    assert!(no_folder.contains("'crates/gone/**'") && no_name.contains("`-p craft-gone`"), "{gone:?}");

    let own_list =
        |key: &str| freebsd_workflow("a", "craft-a").replace("jobs:", &format!("  pull_request:\n    {key}\n      - 'crates/b/**'\njobs:"));
    let missing = found(&own_list("paths:"));
    let [(_, _, no_package), (_, _, no_path)] = missing.as_slice() else { panic!("{missing:?}") };
    assert!(no_package.contains("`-p other-b`") && no_path.contains("'crates/a/**'"), "{missing:?}");
    assert_eq!(found(&own_list("branches:")), []);

    for (part, other) in [("--all-features ", ""), ("--locked --target", "# --target")] {
        let no_command = found(&freebsd_workflow("a", "craft-a").replace(part, other));
        assert!(matches!(no_command.as_slice(), [(path, 1, _)] if path == ".github/workflows/freebsd.yml"), "{no_command:?}");
    }
}

#[test]
fn the_freebsd_workflow_must_be_utf8() {
    let workflow = ".github/workflows/freebsd.yml";
    let tree = Tree::new("freebsd-encoding", &[("crates/a/src/lib.rs", ""), (workflow, "")]);
    let path = tree.0.join(workflow);
    std::fs::write(&path, [0xff]).unwrap();
    let error = check_tests(&tree.0).unwrap_err();
    assert!(
        matches!(error, Error::Io { path: ref found, ref source } if *found == path && source.kind() == std::io::ErrorKind::InvalidData),
        "{error:?}"
    );
}

/// The repository's own test code stays within `design/test-lint.toml`. CI runs the same check on every pull request
/// with `cargo run -p craft-design-lint -- time-bounds`.
#[test]
fn repository_tests_stay_within_the_baseline() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let report = check_tests(&root).unwrap();
    let result = craft_design_lint::Baseline::load(&root.join(TEST_LINT_BASELINE)).unwrap().check(&report);
    assert_eq!(result.exit_code(), 0, "{}", result.render());
}
