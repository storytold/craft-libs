//! Integration tests of craft-design-lint: the contract-shape rules (`behavior/*`, `props/*`, `style/*`, `contract/entry`,
//! `contract/shadow`, `contract/widget`, `contract/overlay-flag`).
//!
//! Every rule has a reject fixture that must fail with the rule's id. The accept fixtures hold the nearest legal forms
//! and must produce no finding.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::Path;

use craft_design_lint::{Config, StaticScope, analyze_contract, check_with_scope};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/contract-rules");

fn fixture(dir: &str, name: &str) -> String {
    std::fs::read_to_string(Path::new(FIXTURES).join(dir).join(name)).unwrap()
}

/// Path of a component-family module (layer 5) and of a pattern module (layer 6).
const FAMILY: &str = "crates/x/src/chips/mod.rs";

fn scope() -> StaticScope {
    StaticScope::new().layer("crates/x/src/chips", 5).layer("crates/x/src/patterns", 6).layer("crates/x/src/shell", 7)
}

fn rules_at(src: &str, path: &str, scope: &StaticScope) -> Vec<&'static str> {
    let mut rules: Vec<_> = analyze_contract(src, Path::new(path), scope, false).iter().map(|f| f.rule).collect();
    rules.sort_unstable();
    rules.dedup();
    rules
}

/// Reject fixtures: file and the rules it must trigger (all of them, nothing else).
const REJECT: [(&str, &[&str]); 26] = [
    ("behavior-pipeline-only.rs", &["behavior/pipeline-only"]),
    ("props-reserved-setter.rs", &["props/reserved-setter"]),
    ("props-hand-setter.rs", &["props/hand-setter"]),
    ("props-own-field.rs", &["props/own-field"]),
    ("props-shadow.rs", &["props/shadow"]),
    ("props-point-size.rs", &["props/point-size"]),
    ("style-state-pick.rs", &["contract/pointer", "style/state-pick"]),
    ("style-match-state.rs", &["style/match-state"]),
    ("style-states-field.rs", &["style/states-field"]),
    ("style-size-arm.rs", &["style/size-arm"]),
    ("style-token-read.rs", &["style/token-read"]),
    ("style-instance-setter.rs", &["style/instance-setter"]),
    ("style-to-egui.rs", &["style/to-egui"]),
    ("style-open.rs", &["style/open"]),
    ("style-text-role.rs", &["style/text-role"]),
    ("contract-entry.rs", &["contract/entry"]),
    ("contract-shadow.rs", &["contract/shadow"]),
    ("contract-widget.rs", &["contract/widget"]),
    ("contract-overlay-flag.rs", &["contract/overlay-flag"]),
    ("contract-unsafe-allow.rs", &["contract/unsafe-allow"]),
    ("contract-registration.rs", &["contract/registration"]),
    ("contract-global-state.rs", &["contract/no-global-state"]),
    ("contract-json-integers.rs", &["contract/json-integers"]),
    ("layout-radio-row.rs", &["layout/radio-row"]),
    ("contract-dialog-id.rs", &["contract/dialog-id"]),
    ("contract-monitor-zoom.rs", &["contract/monitor-zoom"]),
];

#[test]
fn every_reject_fixture_fails_with_exactly_its_rules() {
    for (file, expected) in REJECT {
        let rules = rules_at(&fixture("reject", file), FAMILY, &scope());
        assert_eq!(rules, expected, "{file}");
    }
}

#[test]
fn unsafe_allow_is_accepted_only_in_the_ffi_crates() {
    let src = fixture("reject", "contract-unsafe-allow.rs");
    for path in ["crates/win32/src/lib.rs", "crates/ui-bench/src/alloc.rs"] {
        assert!(rules_at(&src, path, &scope()).is_empty(), "{path}");
    }
    assert_eq!(rules_at(&src, "crates/font-subset/src/lib.rs", &scope()), ["contract/unsafe-allow"]);
}

#[test]
fn a_private_style_and_a_private_field_are_flagged_outside_stories() {
    let src = fixture("reject", "style-open.rs");
    let found = analyze_contract(&src, Path::new(FAMILY), &scope(), false);
    let named: Vec<_> = found.iter().filter_map(|f| f.message.split('`').nth(1)).collect();
    assert_eq!(named, ["ChipStyle::gap", "FaceStyle", "CrateStyle", "PartStyle"], "{found:?}");
    for path in ["crates/x/src/chips/stories.rs", "crates/x/src/chips/view_stories.rs", "crates/x/src/chips/testing/kit.rs"] {
        assert!(rules_at(&src, path, &scope()).is_empty(), "{path}");
    }
}

#[test]
fn every_way_a_look_loses_all_but_its_role_is_flagged() {
    let found = analyze_contract(&fixture("reject", "style-text-role.rs"), Path::new(FAMILY), &scope(), false);
    let src = fixture("reject", "style-text-role.rs");
    let expected: Vec<usize> = src.lines().enumerate().filter(|(_, line)| line.contains("// flagged")).map(|(at, _)| at + 1).collect();
    assert_eq!(found.iter().map(|f| f.line).collect::<Vec<_>>(), expected, "{found:?}");
    // Outside the layers a workspace maps (an app's own code) the rule says nothing.
    assert!(rules_at(&src, "apps/x/src/panel.rs", &scope()).is_empty());
}

#[test]
fn accept_fixtures_pass() {
    for file in [
        "behavior-pipeline-only.rs",
        "props.rs",
        "style.rs",
        "entry.rs",
        "global-state.rs",
        "json-integers.rs",
        "json-integers-no-dialog.rs",
        "radio-row.rs",
        "dialog-id.rs",
        "monitor-zoom.rs",
    ] {
        let findings = analyze_contract(&fixture("accept", file), Path::new(FAMILY), &scope(), false);
        assert!(findings.is_empty(), "{file}: {findings:?}");
    }
}

#[test]
fn json_integers_flags_the_method_and_the_path_form_outside_tests() {
    let src = fixture("reject", "contract-json-integers.rs");
    let found = analyze_contract(&src, Path::new(FAMILY), &scope(), false);
    assert_eq!(found.iter().map(|f| f.line).collect::<Vec<_>>(), [9, 10, 11], "{found:?}");
    assert!(rules_at(&src, "crates/x/tests/it/chips.rs", &scope()).is_empty(), "a test reads the numbers a dialog reports");
}

/// The lines of the reject fixture that say `// reported` are the ones reported.
#[test]
fn a_dialog_whose_place_depends_on_another_is_flagged() {
    let src = fixture("reject", "contract-dialog-id.rs");
    let marked: Vec<_> = (1_usize..).zip(src.lines()).filter(|(_, line)| line.ends_with("// reported")).map(|(at, _)| at).collect();
    let found = analyze_contract(&src, Path::new(FAMILY), &scope(), false);
    assert!(!marked.is_empty());
    assert_eq!(found.iter().map(|f| f.line).collect::<Vec<_>>(), marked, "{found:?}");
    assert!(rules_at(&src, "crates/unmapped/src/lib.rs", &scope()).is_empty(), "a module without a layer is not checked");

    let shown = "fn f(ui: &mut Ui, a: bool) { if a { Dialog::new(1).show(ui, body); } Dialog::new(2).show(ui, body); }";
    for test in [
        format!("#[cfg(test)] mod tests {{ {shown} }}"),
        format!("#![cfg(test)] {shown}"),
        format!("impl A {{ #[test] {shown} }}"),
        format!("trait A {{ #[cfg(test)] {shown} }}"),
        format!("impl A {{ #[cfg(test)] const F: fn(&mut Ui, bool) = {{ {shown} f }}; }}"),
        format!("trait A {{ #[cfg(test)] const F: fn(&mut Ui, bool) = {{ {shown} f }}; }}"),
    ] {
        let hits = |include_tests| {
            let found = analyze_contract(&test, Path::new(FAMILY), &scope(), include_tests);
            found.iter().filter(|f| f.rule == "contract/dialog-id").count()
        };
        assert_eq!((hits(false), hits(true)), (0, 1), "test code is checked where the config includes it: {test}");
    }
}

/// The dialog on the last line is reported behind a few conditions, and not where there are too many ways or too long
/// ones to follow.
#[test]
fn the_ways_to_a_dialog_are_followed_up_to_a_limit() {
    let reported = |between: &str| {
        let src =
            format!("fn f(ui: &mut Ui, first: bool) {{ if first {{ Dialog::new(1).show(ui, body); }}\n{between}\nDialog::new(2).show(ui, body); }}");
        let found = analyze_contract(&src, Path::new(FAMILY), &scope(), false);
        found.iter().any(|f| f.rule == "contract/dialog-id" && f.line == 3)
    };
    let returns = |count: usize| (0..count).map(|at| format!("if gone({at}) {{ return; }} ")).collect::<String>();
    let either = |count: usize| {
        let one = |at| format!("if picks({at}) {{ Dialog::new(3).show(ui, body); }} else {{ Dialog::new(4).show(ui, body); }} ");
        (0..count).map(one).collect::<String>()
    };
    assert_eq!([returns(100), returns(5_000)].map(|between| reported(&between)), [true, false]);
    assert_eq!([either(3), either(14)].map(|between| reported(&between)), [true, false]);
    let rounds = |count: usize| {
        let numbers: Vec<_> = (0..count).map(|at| at.to_string()).collect();
        format!("for number in [{}] {{ if number == LAST {{ Dialog::new(3).show(ui, body); }} }}", numbers.join(", "))
    };
    assert_eq!([rounds(3), rounds(20)].map(|between| reported(&between)), [true, false]);
    let parts = |count: usize| (0..count).map(|at| format!("(one({at}) || other({at}))")).collect::<Vec<_>>().join(" && ");
    let split = |count: usize| {
        let all = parts(count);
        format!("if {all} {{ Dialog::new(3).show(ui, body); }} if !({all}) {{ Dialog::new(4).show(ui, body); }}")
    };
    let accepted = |count: usize| {
        let src = format!("fn f(ui: &mut Ui) {{ {}\nDialog::new(2).show(ui, body); }}", split(count));
        !analyze_contract(&src, Path::new(FAMILY), &scope(), false).iter().any(|f| f.rule == "contract/dialog-id")
    };
    assert_eq!([2, 9].map(accepted), [true, true], "a condition with too many cases is compared as a whole");
}

/// The lines of the reject fixture that say `// reported` are the ones reported, in the layers a workspace maps.
#[test]
fn every_monitor_lookup_without_the_interface_zoom_is_flagged() {
    let src = fixture("reject", "contract-monitor-zoom.rs");
    let marked: Vec<_> = (1_usize..).zip(src.lines()).filter(|(_, line)| line.ends_with("// reported")).map(|(at, _)| at).collect();
    let found = analyze_contract(&src, Path::new(FAMILY), &scope(), false);
    assert_eq!(marked.len(), 15);
    assert_eq!(found.iter().map(|f| f.line).collect::<Vec<_>>(), marked, "{found:?}");
    assert!(rules_at(&src, "crates/unmapped/src/lib.rs", &scope()).is_empty(), "a module without a layer is not checked");

    let tests = analyze_contract(&fixture("accept", "monitor-zoom.rs"), Path::new(FAMILY), &scope(), true);
    let lookups = tests.iter().filter(|f| f.rule == "contract/monitor-zoom").count();
    assert_eq!(lookups, 1, "test code is checked where the config includes it: {tests:?}");
}

#[test]
fn every_unwrapped_row_of_radio_buttons_is_flagged() {
    let found = analyze_contract(&fixture("reject", "layout-radio-row.rs"), Path::new(FAMILY), &scope(), false);
    assert_eq!(found.iter().map(|f| f.line).collect::<Vec<_>>(), [4, 11, 20, 30, 37, 45, 53, 63, 75], "{found:?}");

    let row = "Row::new().show(ui, |ui, _| { Radio::new(1).show(ui); Radio::new(2).show(ui); });";
    // Each guard is read once. To read each one twice would take a trillion steps here.
    let first = "Radio::new(1).show(ui).clicked()".to_owned();
    let guards = (0..40).fold(first, |inner, _| format!("match n {{ _ if {inner} => true, _ => false }}"));
    let guarded = row.replace("Radio::new(1).show(ui)", &guards);
    let guarded = analyze_contract(&format!("fn f(ui: &mut Ui) {{ {guarded} }}"), Path::new(FAMILY), &scope(), false);
    assert_eq!(guarded.iter().filter(|f| f.rule == "layout/radio-row").count(), 1, "{guarded:?}");
    for test in [
        format!("#[cfg(test)] mod tests {{ fn f(ui: &mut Ui) {{ {row} }} }}"),
        format!("#[test] fn f() {{ {row} }}"),
        format!("#[cfg(test)] impl A {{ fn f(ui: &mut Ui) {{ {row} }} }}"),
        format!("impl A {{ #[cfg(test)] fn f(ui: &mut Ui) {{ {row} }} }}"),
        format!("#![cfg(test)] fn f(ui: &mut Ui) {{ {row} }}"),
        format!("#[cfg(test)] trait A {{ fn f(ui: &mut Ui) {{ {row} }} }}"),
        format!("trait A {{ #[cfg(test)] fn f(ui: &mut Ui) {{ {row} }} }}"),
        format!("#[cfg(test)] const F: fn(&mut Ui) = |ui| {{ {row} }};"),
        format!("#[cfg(test)] static F: fn(&mut Ui) = |ui| {{ {row} }};"),
    ] {
        let hits = |include_tests| {
            let found = analyze_contract(&test, Path::new(FAMILY), &scope(), include_tests);
            found.iter().filter(|f| f.rule == "layout/radio-row").count()
        };
        assert_eq!((hits(false), hits(true)), (0, 1), "test code is checked where the config includes it: {test}");
    }
}

/// A file that is test code itself (`#![cfg(test)]`) has the findings of the same code in a `#[cfg(test)]` module: only
/// those of the rule that reads test code too.
#[test]
fn a_test_file_is_read_as_a_test_module_is() {
    for (file, expected) in REJECT {
        let src = fixture("reject", file);
        let module = rules_at(&format!("#[cfg(test)] mod tests {{\n{src}\n}}"), FAMILY, &scope());
        let read_everywhere = expected == ["contract/unsafe-allow"];
        assert_eq!(module, if read_everywhere { expected } else { &[] }, "{file} in a test module");
        assert_eq!(rules_at(&format!("#![cfg(test)]\n{src}"), FAMILY, &scope()), module, "{file} as a test file");
    }
}

/// A call in a test-only trait, trait function, constant or static is test code, as one in a test-only function is.
#[test]
fn a_call_in_any_test_only_item_is_test_code() {
    let call = "crate::runtime::focus::push_scope(ctx, id, policy, None);";
    for test in [
        format!("#[cfg(test)] fn f() {{ {call} }}"),
        format!("#[cfg(test)] trait A {{ fn f() {{ {call} }} }}"),
        format!("trait A {{ #[cfg(test)] fn f() {{ {call} }} }}"),
        format!("#[cfg(test)] const F: fn() = || {{ {call} }};"),
        format!("#[cfg(test)] static F: fn() = || {{ {call} }};"),
    ] {
        let hits = |include_tests| {
            let found = analyze_contract(&test, Path::new(FAMILY), &scope(), include_tests);
            found.iter().filter(|f| f.rule == "behavior/pipeline-only").count()
        };
        assert_eq!((hits(false), hits(true)), (0, 1), "test code is checked where the config includes it: {test}");
    }
}

/// A role read on its own is reported in shipped code only, whatever item holds it.
#[test]
fn a_role_read_in_any_test_only_item_is_accepted() {
    let read = "|look: &TextLook| look.role";
    for item in [
        format!("fn f() {{ let _ = {read}; }}"),
        format!("mod a {{ fn f() {{ let _ = {read}; }} }}"),
        format!("impl A {{ fn f() {{ let _ = {read}; }} }}"),
        format!("trait A {{ fn f() {{ let _ = {read}; }} }}"),
        format!("const F: fn(&TextLook) -> TypeRole = {read};"),
        format!("static F: fn(&TextLook) -> TypeRole = {read};"),
    ] {
        let hits = |src: &str| rules_at(src, FAMILY, &scope()).iter().filter(|rule| **rule == "style/text-role").count();
        assert_eq!([hits(&item), hits(&format!("#[cfg(test)] {item}")), hits(&format!("#![cfg(test)] {item}"))], [1, 0, 0], "{item}");
    }
    let member = |owner: &str| format!("{owner} A {{ #[cfg(test)] fn f() {{ let _ = {read}; }} }}");
    assert_eq!(["impl", "trait"].map(|owner| rules_at(&member(owner), FAMILY, &scope()).contains(&"style/text-role")), [false; 2]);
}

#[test]
fn type_facts_cross_files_of_a_crate() {
    let root = Path::new(FIXTURES).join("tree");
    let scope = scope().layer("src/chips", 5).crate_tree(&root, "fx", "src/lib.rs").unwrap();
    let report = check_with_scope(&Config::new(["src/chips"]), &root, &scope).unwrap();
    let hits: Vec<_> = report.findings.iter().map(|f| (f.path.display().to_string().replace('\\', "/"), f.rule)).collect();
    assert_eq!(
        hits,
        [
            ("src/chips/builder.rs".to_owned(), "contract/shadow"),
            ("src/chips/builder.rs".to_owned(), "props/hand-setter"),
            ("src/chips/builder.rs".to_owned(), "contract/entry"),
            ("src/chips/component.rs".to_owned(), "contract/overlay-flag"),
        ]
    );
}

#[test]
fn global_state_counts_every_form_and_honours_the_allowlist() {
    let src = fixture("reject", "contract-global-state.rs");
    let found = analyze_contract(&src, Path::new(FAMILY), &scope(), false);
    // static, static mut, static OnceLock, thread_local!, impl MemoProps, a static in a fn, `use std::fs`, `std::fs::read`,
    // and the two derive-only forms: impl PlainData and a direct `__split_for_bind`.
    assert_eq!(found.iter().filter(|f| f.rule == "contract/no-global-state").count(), 10, "{found:?}");
    // An entry names one item; the rest of the file is still flagged. The three derive-only forms have no entry.
    let mut allowed = StaticScope::new();
    for what in ["COUNTER", "RAW", "CACHE", "LOCAL", "INNER", "std::fs"] {
        allowed = allowed.allow(&format!("contract/no-global-state:{what}"), "crates/x/src/chips");
    }
    let left = analyze_contract(&src, Path::new(FAMILY), &allowed, false);
    assert_eq!(left.len(), 3, "{left:?}");
    let some = StaticScope::new().allow("contract/no-global-state:COUNTER", "crates/x/src/chips");
    let left = analyze_contract(&src, Path::new(FAMILY), &some, false);
    assert_eq!(left.len(), 9, "a second static in an allowlisted file is flagged: {left:?}");
    for skipped in ["crates/x/build.rs", "crates/x/src/bin/tool.rs"] {
        assert!(rules_at(&src, skipped, &scope()).is_empty(), "{skipped}");
    }
}
