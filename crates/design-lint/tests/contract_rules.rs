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
const REJECT: [(&str, &[&str]); 28] = [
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
    ("contract-recursive-match.rs", &["contract/recursive-match"]),
    ("contract-double-press.rs", &["contract/double-press"]),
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
        "recursive-match.rs",
        "double-press.rs",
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

/// The lines of a fixture that say `// reported`.
fn marked_lines(src: &str) -> Vec<usize> {
    (1_usize..).zip(src.lines()).filter(|(_, line)| line.ends_with("// reported")).map(|(at, _)| at).collect()
}

/// The lines and messages of the findings of `rule` in `src`, in a file of a component family.
fn found_by(rule: &str, src: &str, scope: &StaticScope, include_tests: bool) -> Vec<(usize, String)> {
    let found = analyze_contract(src, Path::new(FAMILY), scope, include_tests);
    found.into_iter().filter(|f| f.rule == rule).map(|f| (f.line, f.message)).collect()
}

#[test]
fn a_variant_that_a_recursive_match_passes_over_is_flagged() {
    const RULE: &str = "contract/recursive-match";
    let src = fixture("reject", "contract-recursive-match.rs");
    let found = found_by(RULE, &src, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(&src), "{found:?}");
    let first = &found[0].1;
    assert!(first.starts_with("`offered` calls itself on what `Row::Submenu` holds"), "{first}");
    assert!(first.contains("takes `Row::Keyed`, `Row::Hidden`, which can hold a `Row` too"), "{first}");

    let tests = found_by(RULE, &fixture("accept", "recursive-match.rs"), &scope(), true);
    assert_eq!(tests.len(), 2, "test code is checked where the config includes it: {tests:?}");
}

/// The enum and the function are in different files, as `PanelRow` and the task bar are.
#[test]
fn a_recursive_match_knows_an_enum_of_another_file() {
    let dir = craft_testkit::TempDir::new("recursive-match").unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let renamed = "use crate::row::{Row as MenuRow, Value};\nfn offered(row: &MenuRow) -> bool {\n    match row {\n        MenuRow::Submenu(rows) => rows.iter().all(offered),\n        _ => true,\n    }\n}\nfn plain(value: &Value) -> bool {\n    match value {\n        Value::Group(values) => values.iter().all(plain),\n        _ => true,\n    }\n}\n";
    let bar = "use crate::row::Row;\nfn offered(row: &Row) -> bool {\n    match row {\n        Row::Submenu(rows) => rows.iter().all(offered),\n        _ => true,\n    }\n}\n";
    // An inline module imports the enum, and the pattern names it through that module.
    let nested = "mod api {\n    pub(crate) use crate::row::Row;\n}\nfn offered(row: &api::Row) -> bool { match row { api::Row::Submenu(rows) => rows.iter().all(offered),\n    _ => true,\n} }\n";
    // Another enum of that name has a variant of the same name.
    let beside = "use crate::{model, row};\nfn offered(row: &row::Row, cell: &model::Row) -> bool {\n    let keyed = matches!(cell, model::Row::Keyed(_));\n    match row { row::Row::Submenu(rows) => rows.iter().all(|row| offered(row, cell)),\n        _ => keyed,\n    }\n}\n";
    // The path starts at a crate, and a `use` item in the function names the module.
    let absolute = "use crate::row::Row;\nfn offered(row: &Row) -> bool {\n    match row {\n        ::fx::row::Row::Submenu(rows) => rows.iter().all(offered),\n        _ => true,\n    }\n}\n";
    let inside = "fn offered(row: &crate::row::Row) -> bool {\n    use crate::row as local;\n    match row {\n        local::Row::Submenu(rows) => rows.iter().all(offered),\n        _ => true,\n    }\n}\n";
    // The first import of the function leads through the second one.
    let chained = "fn offered(row: &crate::row::Row) -> bool {\n    use base as local; use crate::row as base;\n    match row {\n        local::Row::Submenu(rows) => rows.iter().all(offered),\n        _ => true,\n    }\n}\n";
    for (file, src) in [
        ("absolute.rs", absolute),
        ("inside.rs", inside),
        ("chained.rs", chained),
        ("lib.rs", "mod absolute;\nmod chained;\nmod inside;\nmod bar;\nmod beside;\nmod model;\nmod nested;\nmod renamed;\nmod row;\n"),
        // One variant names the enum by its path, and `Value::Model` holds another enum of the same name.
        (
            "row.rs",
            "pub(crate) enum Row {\n    Item,\n    Keyed(Box<crate::row::Row>),\n    Submenu(Vec<Row>),\n}\npub(crate) enum Value {\n    Model(crate::model::Value),\n    Group(Vec<Value>),\n}\n",
        ),
        ("model.rs", "pub(crate) enum Value {\n    Number(f64),\n}\npub(crate) enum Row {\n    Keyed(u32),\n}\n"),
        ("bar.rs", bar),
        ("beside.rs", beside),
        ("renamed.rs", renamed),
        ("nested.rs", nested),
    ] {
        std::fs::write(root.join("src").join(file), src).unwrap();
    }
    let found = |scope: &StaticScope| {
        let report = check_with_scope(&Config::new(["src"]), root, scope).unwrap();
        report.findings.iter().map(|f| (f.path.display().to_string().replace('\\', "/"), f.line, f.rule)).collect::<Vec<_>>()
    };
    let (alone, in_crate) = (found(&StaticScope::new()), found(&StaticScope::new().crate_tree(root, "fx", "src/lib.rs").unwrap()));
    assert_eq!(alone, [], "the file alone does not tell what the enum holds");
    let files = ["src/absolute.rs", "src/bar.rs", "src/beside.rs", "src/chained.rs", "src/inside.rs", "src/nested.rs", "src/renamed.rs"];
    assert_eq!(in_crate, files.map(|file| (file.to_owned(), 5, "contract/recursive-match")));
}

#[test]
fn a_recursive_match_uses_indexed_facts_in_an_inline_module() {
    let dir = craft_testkit::TempDir::new("recursive-match-inline").unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let src = r#"
mod model {
    enum Row {
        Empty,
        Group(Vec<Row>),
        Keyed(Box<crate::model::Row>),
    }

    fn leaves(row: &Row) -> usize {
        match row {
            Row::Group(rows) => rows.iter().map(leaves).sum(),
            _ => 1, // reported
        }
    }
}
"#;
    std::fs::write(root.join("src/lib.rs"), src).unwrap();
    let scope = StaticScope::new().crate_tree(root, "fx", "src/lib.rs").unwrap();
    let report = check_with_scope(&Config::new(["src"]), root, &scope).unwrap();
    let found: Vec<_> = report.findings.iter().filter(|f| f.rule == "contract/recursive-match").collect();
    assert_eq!(found.iter().map(|f| f.line).collect::<Vec<_>>(), marked_lines(src), "{found:?}");
    assert!(found[0].message.contains("Row::Keyed"), "{found:?}");
}

#[test]
fn a_local_enum_does_not_hold_itself_through_a_module_type() {
    let src = r#"
struct Row;

fn read() {
    enum Row {
        Group(Vec<Row>),
        Other(Box<self::Row>),
    }

    fn leaves(row: &Row) -> usize {
        match row {
            Row::Group(rows) => rows.iter().map(leaves).sum(),
            _ => 1,
        }
    }
}
"#;
    let found = found_by("contract/recursive-match", src, &scope(), false);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn an_enumeration_index_shadows_a_recursive_child_inside_the_closure() {
    let src = r#"
enum Row {
    Empty,
    Group(Vec<Row>, Box<Row>),
    Keyed(Box<Row>),
}

impl Row {
    fn is_power_of_two(&self) -> bool {
        match self {
            Self::Group(rows, at) => rows.iter().enumerate().any(|(at, _)| at.is_power_of_two()),
            _ => false,
        }
    }

    fn count_ones(&self) -> u32 {
        match self {
            Self::Group(rows, at) => {
                let indexed: u32 = rows.iter().enumerate().map(|(at, _)| at.count_ones()).sum();
                indexed + at.count_ones()
            }
            _ => 0, // reported
        }
    }

    fn leading_zeros(&self) -> u32 {
        match self {
            Self::Group(rows, at) => {
                let mut zeros = 0;
                for (at, _) in rows.iter().enumerate() {
                    zeros += at.leading_zeros();
                }
                zeros + at.leading_zeros()
            }
            _ => 0, // reported
        }
    }
}
"#;
    let found = found_by("contract/recursive-match", src, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(src), "{found:?}");
}

#[test]
fn a_double_press_alias_uses_the_type_of_its_initializer() {
    let src = r#"
fn raw(cx: &PressState) -> bool {
    let cx = cx;
    cx.double_pressed() // reported
}

fn renamed(context: &Cx<'_, Handle>) -> bool {
    let cx = context;
    let alias = cx;
    alias.double_pressed()
}

fn inferred() -> bool {
    let context = make_context();
    let cx = context;
    cx.double_pressed()
}

fn by_a_field(view: &View) -> bool {
    view.cx.double_pressed() || view.press.double_pressed() // reported
}
"#;
    let found = found_by("contract/double-press", src, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(src), "{found:?}");
}

/// Each name that hides the parameter `context` is reported, and the parameter itself passes again after it.
#[test]
fn a_new_binding_hides_a_parameter_of_the_type_cx() {
    let src = r#"
fn by_closure(context: &Cx<'_, Handle>, presses: &[PressState]) -> bool {
    let any = presses.iter().any(|context| context.double_pressed()); // reported
    any && context.double_pressed()
}

fn by_pattern(context: &Cx<'_, Handle>, press: Option<PressState>) -> bool {
    if let Some(context) = press {
        return context.double_pressed(); // reported
    } else if context.double_pressed() {
        return true;
    }
    while let Some(context) = next() {
        context.double_pressed(); // reported
    }
    for context in presses() {
        context.double_pressed(); // reported
    }
    let guarded = matches!(press, Some(context) if context.double_pressed()); // reported
    let matched = match press {
        Some(context) => context.double_pressed(), // reported
        None => context.double_pressed(),
    };
    let passes = context.double_pressed();
    let (context, _) = pair();
    guarded && matched && passes && context.double_pressed() // reported
}
"#;
    let found = found_by("contract/double-press", src, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(src), "{found:?}");
}

/// A constant of an `impl` or a trait is test code by its own attribute, like a function.
#[test]
fn a_member_constant_of_test_code_is_checked_with_the_tests_alone() {
    let press = "const F: fn(&PressState) -> bool = PressState::double_pressed;";
    let rows = "const F: usize = {
        enum Row { Leaf, Group(Vec<Row>), Keyed(Box<Row>) }
        fn leaves(row: &Row) -> usize { match row { Row::Group(rows) => rows.iter().map(leaves).sum(), _ => 1 } }
        0
    };";
    for (rule, member) in [("contract/double-press", press), ("contract/recursive-match", rows)] {
        for owner in ["impl A", "trait A"] {
            let found = |attr: &str, include_tests: bool| found_by(rule, &format!("{owner} {{ {attr} {member} }}"), &scope(), include_tests).len();
            let counts = [found("", false), found("#[cfg(test)]", false), found("#[cfg(test)]", true)];
            assert_eq!(counts, [1, 0, 1], "{rule} in {owner}");
        }
    }
}

/// Two modules of a file have an enum of one name, and each function is checked with the enum of its own module.
#[test]
fn a_recursive_match_goes_by_the_enum_of_its_own_module() {
    let src = r#"
mod rows {
    enum Row {
        Leaf,
        Group(Vec<Row>),
        Keyed(Box<crate::rows::Row>),
    }

    fn count(row: &Row) -> usize {
        match row {
            Row::Group(rows) => rows.iter().map(count).sum(),
            _ => 1, // reported
        }
    }

    impl Row {
        fn beside_an_import(&self) -> usize {
            use super::cells::Row;
            match self {
                Self::Group(rows) => rows.iter().map(Self::beside_an_import).sum(),
                _ => std::mem::size_of::<Row>(), // reported
            }
        }
    }

    mod inner {
        use super::*;

        fn count(row: &Row) -> usize {
            match row {
                Row::Group(rows) => rows.iter().map(count).sum(),
                _ => 1, // reported
            }
        }
    }
}

mod cells {
    enum Row {
        Leaf,
        Group(Vec<Row>),
        Keyed(u32),
    }

    fn count(row: &Row) -> usize {
        match row {
            Row::Group(rows) => rows.iter().map(count).sum(),
            _ => 1,
        }
    }

    fn beside(row: &super::rows::Row) -> usize {
        match row {
            super::rows::Row::Group(rows) => rows.iter().map(beside).sum(),
            _ => 1, // reported
        }
    }
}

enum Row {
    Leaf,
    Group(Vec<Row>),
}

fn by_path(row: &rows::Row) -> usize {
    match row {
        rows::Row::Group(rows) => rows.iter().map(by_path).sum(),
        _ => 1, // reported
    }
}

impl rows::Row {
    fn size(&self) -> usize {
        match self {
            Self::Group(rows) => rows.iter().map(Self::size).sum(),
            _ => 1, // reported
        }
    }
}

fn beside_a_cell(row: &rows::Row, cell: &cells::Row) -> usize {
    let keyed = matches!(cell, cells::Row::Keyed(_));
    match row {
        rows::Row::Group(rows) => rows.iter().map(|row| beside_a_cell(row, cell)).sum(),
        _ => usize::from(keyed), // reported
    }
}

fn by_an_import(row: &rows::Row) -> usize {
    use self::rows as local;
    match row {
        local::Row::Group(rows) => rows.iter().map(by_an_import).sum(),
        _ => 1, // reported
    }
}

fn by_an_import_in_a_block(row: &rows::Row) -> usize {
    {
        use self::rows as local;
        match row {
            local::Row::Group(rows) => rows.iter().map(by_an_import_in_a_block).sum(),
            _ => 1, // reported
        }
    }
}

fn by_an_import_of_an_import(row: &rows::Row) -> usize {
    use self::rows as first;
    use first as second;
    use second::Row as Last;
    match row {
        Last::Group(rows) => rows.iter().map(by_an_import_of_an_import).sum(),
        _ => 1, // reported
    }
}

fn by_an_import_of_the_block_around(row: &rows::Row) -> usize {
    use self::rows as around;
    {
        use around as within;
        match row {
            within::Row::Group(rows) => rows.iter().map(by_an_import_of_the_block_around).sum(),
            _ => 1, // reported
        }
    }
}

fn by_imports_that_lead_to_each_other(row: &rows::Row) -> usize {
    use left::right;
    use right::left;
    match row {
        left::Row::Group(rows) => rows.iter().map(by_imports_that_lead_to_each_other).sum(),
        _ => 1,
    }
}

fn beside_a_block(row: &rows::Row, cell: &cells::Row) -> usize {
    use self::rows::Row;
    let keyed = {
        use self::cells::Row;
        matches!(cell, Row::Keyed(_))
    };
    match row {
        Row::Group(rows) => rows.iter().map(|row| beside_a_block(row, cell)).sum(),
        _ => usize::from(keyed), // reported
    }
}

mod api {
    pub(crate) use super::rows::Row;
}

fn by_a_reexport(row: &api::Row) -> usize {
    match row {
        api::Row::Group(rows) => rows.iter().map(by_a_reexport).sum(),
        _ => 1, // reported
    }
}

fn of_an_imported_cell(row: &cells::Row) -> usize {
    use self::cells::Row;
    match row {
        Row::Group(rows) => rows.iter().map(of_an_imported_cell).sum(),
        _ => 1,
    }
}

fn of_an_imported_row(row: &rows::Row) -> usize {
    use self::rows::Row;
    match row {
        Row::Group(rows) => rows.iter().map(of_an_imported_row).sum(),
        _ => 1, // reported
    }
}

fn named_by_another_path(row: &rows::Row) -> usize {
    if let self::rows::Row::Keyed(_) = row {
        return 0;
    }
    match row {
        rows::Row::Group(rows) => rows.iter().map(named_by_another_path).sum(),
        _ => 1,
    }
}

impl rows::Row {
    fn first_cell(&self, cells: &[cells::Row]) -> usize {
        match self {
            Self::Group(_) => cells.first().map_or(0, cells::Row::first_cell),
            _ => 1,
        }
    }

    fn first_row(&self) -> usize {
        match self {
            Self::Group(rows) => rows.first().map_or(0, self::rows::Row::first_row),
            _ => 1, // reported
        }
    }
}

fn of_the_root(row: &Row) -> usize {
    match row {
        self::Row::Group(rows) => rows.iter().map(of_the_root).sum(),
        _ => 1,
    }
}
"#;
    let dir = craft_testkit::TempDir::new("recursive-match-modules").unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), src).unwrap();
    let scope_of_crate = StaticScope::new().crate_tree(root, "fx", "src/lib.rs").unwrap();
    let report = check_with_scope(&Config::new(["src"]), root, &scope_of_crate).unwrap();
    let found: Vec<_> = report.findings.iter().filter(|f| f.rule == "contract/recursive-match").map(|f| f.line).collect();
    assert_eq!(found, marked_lines(src), "{:?}", report.findings);

    // Without the crate's modules, the file tells what a field holds when it names the enum alone.
    let alone = src.replace("crate::rows::Row", "Row");
    let found = found_by("contract/recursive-match", &alone, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(&alone), "{found:?}");
}

#[test]
fn a_recursive_match_is_found_by_every_form_of_a_wildcard_arm() {
    for (arm, reported) in [("_", 1), ("&_", 1), ("rest @ _", 1), ("&(ref rest @ _)", 1), ("rest @ Row::Leaf", 0), ("&Row::Leaf", 0)] {
        let src = format!(
            "enum Row {{ Leaf, Group(Vec<Row>), Keyed(Box<Row>) }}\n\
             fn count(row: &Row) -> usize {{ match row {{ Row::Keyed(child) => count(child), {arm} => 0 }} }}\n"
        );
        assert_eq!(found_by("contract/recursive-match", &src, &scope(), false).len(), reported, "{arm}");
    }
}

/// A call that gets nothing but new values goes into no row that the variant holds.
#[test]
fn a_call_on_new_values_alone_is_no_recursion_into_a_row() {
    for (call, reported) in [
        ("count(&Row::Leaf, 1)", 0),
        ("count(&Row::Keyed(Box::new(Row::Leaf)), -1)", 0),
        ("count(&Row::Group(vec![Row::Leaf]), LIMIT)", 0),
        ("count(&Row::Named { row: Box::new(Row::Leaf) }, 1)", 0),
        ("count(&Row::Keyed(Box::new(children[0].clone())), 1)", 1),
        ("count(&Row::Named { row: children[0].clone() }, 1)", 1),
        ("count(&Row::Group(vec![children[0].clone()]), 1)", 1),
        ("count(&children[0], 1)", 1),
        ("count(&Row::Leaf, depth)", 1),
        ("count(&first(), 1)", 1),
        ("count()", 1),
        ("each(count, Row::Leaf)", 1),
        ("count(&Row::Leaf, each(count))", 1),
    ] {
        let src = format!(
            "enum Row {{ Leaf, Group(Vec<Row>), Keyed(Box<Row>), Named {{ row: Box<Row> }} }}\n\
             fn count(row: &Row, depth: i32) -> usize {{ match row {{ Row::Group(children) => {call}, _ => 0 }} }}\n"
        );
        assert_eq!(found_by("contract/recursive-match", &src, &scope(), false).len(), reported, "{call}");
    }

    // `self` can hold the matched row, so a method has to get a new row in its place.
    for (owner, call, reported) in [
        ("Walker", "self.count(&Row::Leaf, 1)", 0),
        ("Walker", "self.count(&Row::Keyed(Box::new(Row::Leaf)), 1)", 0),
        ("Walker", "self.count(&children[0], 1)", 1),
        ("Walker", "self.count(NEXT, 1)", 1),
        ("Walker", "self.count(&Mode::Deep, 1)", 1),
        ("Row", "self.count(&Row::Leaf, 1)", 0),
        ("Row", "children[0].count(&Row::Leaf, 1)", 1),
    ] {
        let src = format!(
            "enum Mode {{ Deep }}\nstruct Walker;\nenum Row {{ Leaf, Group(Vec<Row>), Keyed(Box<Row>) }}\n\
             impl {owner} {{ fn count(&self, row: &Row, depth: i32) -> usize {{ match row {{ Row::Group(children) => {call}, _ => 0 }} }} }}\n"
        );
        assert_eq!(found_by("contract/recursive-match", &src, &scope(), false).len(), reported, "{owner}: {call}");
    }
}

/// A path through the modules around a function can lead back to it, and `crate` is known in the root of the crate alone.
#[test]
fn a_path_to_the_function_itself_is_a_recursive_call() {
    for (file, path, reported) in [
        ("crates/x/src/lib.rs", "crate::rows::count", 1),
        ("crates/x/src/lib.rs", "super::rows::count", 1),
        ("crates/x/src/lib.rs", "self::count", 1),
        ("crates/x/src/lib.rs", "crate::count", 0),
        ("crates/x/src/lib.rs", "super::count", 0),
        ("crates/x/src/lib.rs", "super::super::count", 0),
        ("crates/x/src/menu.rs", "crate::rows::count", 0),
        ("crates/x/src/menu.rs", "super::rows::count", 1),
    ] {
        let src = format!(
            "mod rows {{\nenum Row {{ Leaf, Group(Vec<Row>), Keyed(Box<Row>) }}\n\
             fn count(row: &Row) -> usize {{ match row {{ Row::Group(rows) => rows.iter().map({path}).sum(), _ => 0 }} }}\n}}\n"
        );
        let found = analyze_contract(&src, Path::new(file), &scope(), false);
        assert_eq!(found.iter().filter(|f| f.rule == "contract/recursive-match").count(), reported, "{file}: {path}");
    }
}

/// A local with the name of the function is not the function.
#[test]
fn a_local_of_the_functions_name_is_no_recursive_call() {
    let src = r#"
enum Row {
    Leaf,
    Group(Vec<Row>),
    Keyed(Box<Row>),
}

fn items(row: &Row) -> usize {
    match row {
        Row::Group(items) => items.len(),
        _ => 0,
    }
}

fn parameter(row: &Row, parameter: &[u32]) -> usize {
    match row {
        Row::Group(_) => parameter.len(),
        _ => 0,
    }
}

fn outer(row: &Row) -> usize {
    let outer = 3;
    match row {
        Row::Group(_) => outer,
        _ => 0,
    }
}

fn imported(row: &Row) -> usize {
    use crate::other::imported;
    match row {
        Row::Group(rows) => rows.iter().map(imported).sum(),
        _ => 0,
    }
}

fn imported_itself(row: &Row) -> usize {
    use self::imported_itself;
    match row {
        Row::Group(rows) => rows.iter().map(imported_itself).sum(),
        _ => 0, // reported
    }
}

fn declared(row: &Row) -> usize {
    fn declared(row: &Row) -> usize {
        1
    }
    match row {
        Row::Group(rows) => rows.iter().map(declared).sum(),
        _ => 0,
    }
}

fn passed(row: &Row) -> usize {
    {
        let passed = 3;
        show(passed);
    }
    match row {
        Row::Group(rows) => rows.iter().map(passed).sum(),
        _ => 0, // reported
    }
}
"#;
    let found = found_by("contract/recursive-match", src, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(src), "{found:?}");
}

/// The other side of a `Result`, a map or a tuple, and a list of rows, have a method of the same name.
#[test]
fn a_recursive_match_follows_each_part_of_a_field_on_its_own() {
    for (arm, reported) in [
        ("Self::Read(rows) => rows.as_ref().map_or_else(|code| code.count_ones(), |_| 0)", 0),
        ("Self::Read(rows) => rows.as_ref().map_or_else(|_| 0, |rows| rows[0].count_ones())", 1),
        ("Self::Read(rows) => rows.as_ref().map_or(0, |rows| rows.count_ones())", 0),
        ("Self::Read(rows) => rows.as_ref().unwrap_err().count_ones()", 0),
        ("Self::Failed(row) => row.as_ref().map_or_else(|row| row.count_ones(), |code| *code)", 1),
        ("Self::Failed(row) => row.as_ref().map_or_else(|_| 0, |code| code.count_ones())", 0),
        ("Self::Failed(row) => row.as_ref().map_err(|row| row.count_ones()).unwrap_or_default()", 1),
        ("Self::Failed(row) => row.as_ref().err().map_or(0, |row| row.count_ones())", 1),
        ("Self::Failed(row) => row.as_ref().ok().map_or(0, |code| code.count_ones())", 0),
        ("Self::Failed(Err(row)) => row.count_ones()", 1),
        ("Self::Failed(Ok(code)) => code.count_ones()", 0),
        ("Self::Pair((code, _)) => code.count_ones()", 0),
        ("Self::Pair((.., row)) => row.count_ones()", 1),
        ("Self::Pair(pair) => pair.1.count_ones()", 1),
        ("Self::Pair(pair) => pair.0.count_ones()", 0),
        ("Self::Pair(pair) => pair.2.count_ones()", 0),
        ("Self::Named(rows) => rows.iter().map(|entry| entry.1.count_ones()).sum()", 1),
        ("Self::Named(rows) => rows.iter().map(|entry| entry.0.count_ones()).sum()", 0),
        ("Self::Named(rows) => rows.values().map(|row| row.count_ones()).sum()", 1),
        ("Self::Named(rows) => rows.keys().map(|code| code.count_ones()).sum()", 0),
        ("Self::Named(rows) => rows.iter().map(|(code, _)| code.count_ones()).sum()", 0),
        ("Self::Named(rows) => rows.iter().map(|(_, row)| row.count_ones()).sum()", 1),
        ("Self::Named(rows) => rows[&1].count_ones()", 1),
        ("Self::Named(rows) => rows.get(&1).map_or(0, |row| row.count_ones())", 1),
        ("Self::Named(rows) => { rows.clone().retain(|_, row| row.count_ones() > 0); 0 }", 1),
        ("Self::Named(rows) => { rows.clone().retain(|code, _| code.count_ones() > 0); 0 }", 0),
        ("Self::Many(Some(rows)) => rows.count_ones()", 0),
        ("Self::Many(Some(rows)) => rows[0].count_ones()", 1),
        ("Self::Group(rows) => match rows.as_slice() { [_, rest @ ..] => rest.count_ones(), _ => 0 }", 0),
        ("Self::Group(rows) => match rows.as_slice() { [first, ..] => first.count_ones(), _ => 0 }", 1),
        ("Self::Group(rows) => rows.get(1..).map_or(0, |rows| rows.count_ones())", 0),
    ] {
        let src = format!(
            "enum Row {{\n    Leaf,\n    Group(Vec<Row>),\n    Read(Result<Vec<Row>, u32>),\n    Failed(Result<u32, Box<Row>>),\n    \
             Pair((u32, Box<Row>)),\n    Named(HashMap<u32, Row>),\n    Many(Option<Vec<Row>>),\n}}\n\
             impl Row {{\n    fn count_ones(&self) -> u32 {{\n        match self {{\n            {arm},\n            _ => 0,\n        }}\n    }}\n}}\n"
        );
        assert_eq!(found_by("contract/recursive-match", &src, &scope(), false).len(), reported, "{arm}");
    }
}

/// The method of a number has the name of the method around it.
#[test]
fn a_recursive_match_tells_a_row_from_another_value_in_a_closure_or_a_local() {
    let src = r#"
enum Row {
    Leaf,
    Group(Vec<Row>),
    Keyed(Box<Row>),
    Read(Result<u32, Box<Row>>),
}

impl Row {
    fn count_ones(&self) -> u32 {
        match self {
            Self::Group(rows) => rows.iter().fold(0_u32, |count, _| count.count_ones()),
            _ => 0,
        }
    }

    fn count_zeros(&self) -> u32 {
        match self {
            Self::Group(rows) => rows.iter().fold(0_u32, |count, row| count + row.count_zeros()),
            _ => 0, // reported
        }
    }

    fn leading_zeros(&self) -> u32 {
        match self {
            Self::Read(row) => row.as_ref().unwrap_or_else(|row| row.leading_zeros()),
            _ => 0, // reported
        }
    }

    fn is_power_of_two(&self) -> bool {
        match self {
            Self::Keyed(child) => {
                let child = 8_u32;
                child.is_power_of_two()
            }
            _ => false,
        }
    }

    fn trailing_ones(&self) -> u32 {
        match self {
            Self::Keyed(child) => {
                let inner = {
                    let child = 8_u32;
                    child + 1
                };
                inner + child.trailing_ones()
            }
            _ => 0, // reported
        }
    }

    fn trailing_zeros(&self) -> u32 {
        match self {
            Self::Keyed(child) => {
                let child = child.as_ref();
                child.trailing_zeros()
            }
            _ => 0, // reported
        }
    }
}
"#;
    let found = found_by("contract/recursive-match", src, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(src), "{found:?}");
}

#[test]
fn a_double_click_by_the_click_count_alone_is_flagged() {
    const RULE: &str = "contract/double-press";
    let src = fixture("reject", "contract-double-press.rs");
    let found = found_by(RULE, &src, &scope(), false);
    assert_eq!(found.iter().map(|(line, _)| *line).collect::<Vec<_>>(), marked_lines(&src), "{found:?}");

    let named = |scope: &StaticScope| {
        let found = found_by(RULE, &src, scope, false);
        let mut names: Vec<String> = found.iter().filter_map(|(_, message)| message.split('`').nth(1).map(str::to_owned)).collect();
        names.dedup();
        names
    };
    assert_eq!(named(&scope()), ["Handle::update", "Handle::first", "named_as_the_context", "named_again", "opened"]);
    let listed = scope().allow("contract/double-press:Handle::update", FAMILY);
    assert_eq!(named(&listed), ["Handle::first", "named_as_the_context", "named_again", "opened"], "only the listed function may read the count");

    let tests = found_by(RULE, &fixture("accept", "double-press.rs"), &scope(), true);
    assert_eq!(tests.len(), 1, "test code is checked where the config includes it: {tests:?}");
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
