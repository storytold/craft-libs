//! Integration tests of craft-design-lint: the egui-ban and API-shape rules.
//!
//! Each rule has a reject fixture that must fail with the rule's id; rules with an "allowed in" location
//! also pass when the same source sits in that location.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::Path;

use craft_design_lint::{StaticScope, analyze_contract};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/egui-rules");
const ALLOWED_DIR: &str = "src/runtime/egui";

fn fixture(dir: &str, name: &str) -> String {
    std::fs::read_to_string(Path::new(FIXTURES).join(dir).join(name)).unwrap()
}

/// The scope that allows every egui call and target check in `runtime/egui`, and lists the crate as egui-linked.
fn scope() -> StaticScope {
    ["contract", "test/kit"]
        .into_iter()
        .fold(StaticScope::new(), |s, k| s.allow(k, ALLOWED_DIR))
        .allow("contract/platform:target", ALLOWED_DIR)
        .allow("contract/motion:clock", ALLOWED_DIR)
        .egui_linked("crates/x")
        .closed("Politeness")
}

fn rules_at(src: &str, path: &str, scope: &StaticScope) -> Vec<&'static str> {
    let mut rules: Vec<_> = analyze_contract(src, Path::new(path), scope, true).iter().map(|f| f.rule).collect();
    rules.dedup();
    rules
}

/// Reject fixtures: file, the rule it must trigger, the path it is checked at.
const REJECT: [(&str, &str, &str); 22] = [
    ("contract-egui-import.rs", "contract/egui-import", "src/ui/a.rs"),
    ("contract-allocate.rs", "contract/allocate", "src/ui/a.rs"),
    ("contract-egui-widget.rs", "contract/egui-widget", "src/ui/a.rs"),
    ("contract-access.rs", "contract/access", "src/ui/a.rs"),
    ("contract-layers.rs", "contract/layers", "src/ui/a.rs"),
    ("contract-layers-swallow.rs", "contract/layers", "src/ui/a.rs"),
    ("contract-memory.rs", "contract/memory", "src/ui/a.rs"),
    ("contract-keys.rs", "contract/keys", "src/ui/a.rs"),
    ("contract-pointer.rs", "contract/pointer", "src/ui/a.rs"),
    ("contract-motion.rs", "contract/motion", "src/ui/a.rs"),
    ("contract-motion-clock.rs", "contract/motion", "src/ui/a.rs"),
    ("contract-motion-clock-fn.rs", "contract/motion", "src/ui/a.rs"),
    ("contract-motion-repaint.rs", "contract/motion", "src/ui/a.rs"),
    ("contract-containers.rs", "contract/containers", "src/ui/a.rs"),
    ("contract-containers-scroll.rs", "contract/containers", "src/ui/a.rs"),
    ("contract-platform.rs", "contract/platform", "src/ui/a.rs"),
    ("test-layout.rs", "test/layout", "crates/x/tests/other.rs"),
    ("test-kit.rs", "test/kit", "crates/x/src/lib.rs"),
    ("test-cfg-test.rs", "test/cfg-test", "crates/x/src/lib.rs"),
    ("test-literal-size.rs", "test/literal-size", "crates/x/tests/it/main.rs"),
    ("test-ignored.rs", "test/ignored", "src/ui/a.rs"),
    ("test-ignored-trial.rs", "test/ignored", "src/ui/a.rs"),
];

#[test]
fn every_reject_fixture_fails_with_its_rule() {
    for (file, rule, path) in REJECT {
        let rules = rules_at(&fixture("reject", file), path, &scope());
        assert!(rules.contains(&rule), "{file}: expected {rule}, got {rules:?}");
    }
    let rules = rules_at(&fixture("reject", "api-non-exhaustive.rs"), "src/lib.rs", &scope());
    assert_eq!(rules, ["api/non-exhaustive"]);
}

#[test]
fn allowed_location_passes_the_same_source() {
    let allowed_only = REJECT
        .iter()
        .filter(|(file, _, _)| !file.starts_with("test-") && !matches!(*file, "contract-layers-swallow.rs" | "contract-containers-scroll.rs"));
    for (file, rule, _) in allowed_only {
        let rules = rules_at(&fixture("reject", file), &format!("{ALLOWED_DIR}/a.rs"), &scope());
        assert!(!rules.contains(rule), "{file}: {rule} fired in the allowed location");
    }
    let rules = rules_at(&fixture("reject", "test-kit.rs"), &format!("{ALLOWED_DIR}/a.rs"), &scope());
    assert!(rules.is_empty(), "{rules:?}");
}

#[test]
fn family_modules_neither_import_runtime_egui_nor_build_egui_text() {
    let src = fixture("reject", "family-raw-egui.rs");
    let layered = StaticScope::new().layer("crates/x/src/text", 5).layer("crates/x/src/shell", 7);
    let findings = analyze_contract(&src, Path::new("crates/x/src/text/mod.rs"), &layered, false);
    let hits: Vec<_> = findings.iter().map(|f| (f.rule, f.line)).collect();
    assert_eq!(
        hits,
        [
            ("contract/runtime-egui", 1),
            ("contract/text-edit", 1),
            ("contract/egui-widget", 5),
            ("contract/egui-widget", 7),
            ("contract/egui-widget", 8),
            ("contract/runtime-egui", 9),
            ("contract/text-edit", 9),
        ]
    );
    let shell = analyze_contract(&src, Path::new("crates/x/src/shell/app.rs"), &layered, false);
    assert!(shell.iter().all(|f| f.rule != "contract/runtime-egui"), "layer 7 hosts the adapter");
}

#[test]
fn a_salt_inside_a_scope_closure_is_not_the_scope_builders() {
    let inner = "fn f(ui: &mut Ui) {\n    ui.scope_builder(UiBuilder::new().max_rect(r), |ui| Button::new(\"a\").id_salt(\"b\").show(ui));\n}\n";
    assert!(!rules_at(inner, "src/ui/a.rs", &scope()).contains(&"contract/memory"));
    let salted = "fn f(ui: &mut Ui) {\n    ui.scope_builder(UiBuilder::new().id_salt(\"b\"), |ui| ());\n}\n";
    assert!(rules_at(salted, "src/ui/a.rs", &scope()).contains(&"contract/memory"));
}

/// Each call of `Context::request_repaint` is flagged. A canvas tool's own `request_repaint` is not, and a waker's closure
/// passes only where the scope lists the waker.
#[test]
fn a_repaint_asked_of_the_context_is_flagged_outside_a_wakers_closure() {
    let lines = |dir: &str, scope: &StaticScope| -> Vec<usize> {
        let findings = analyze_contract(&fixture(dir, "contract-motion-repaint.rs"), Path::new("src/ui/a.rs"), scope, false);
        findings.iter().filter(|f| f.rule == "contract/motion").map(|f| f.line).collect()
    };
    let wakers = scope().allow("contract/motion:Wake::new", "src").allow("contract/motion:thread::spawn", "src");
    assert_eq!(lines("reject", &wakers), [2, 3, 4, 8, 13, 17, 21, 25, 29, 34, 40, 41, 46]);
    assert_eq!(lines("accept", &wakers), [] as [usize; 0]);
    assert_eq!(lines("accept", &scope()), [22, 25, 31, 35, 53], "no waker is listed");
    let renamed = "use egui::Context as ToolContext;\nfn f(cx: &ToolContext) {\n    cx.request_repaint();\n}\n";
    assert!(rules_at(renamed, "src/ui/a.rs", &wakers).contains(&"contract/motion"), "the name is egui's Context");
}

#[test]
fn the_thread_waker_requires_a_standard_library_spawn() {
    let source = r#"
use std::thread::{self, Builder as Worker, spawn as launch};

mod queue {
    pub mod thread {
        pub fn spawn(work: impl FnOnce()) { work(); }
        pub struct Builder;
        impl Builder {
            pub fn new() -> Self { Self }
            pub fn spawn(self, work: impl FnOnce()) { work(); }
        }
    }
}

fn background(ctx: egui::Context, worker: Worker) {
    fn context() -> egui::Context { egui::Context::default() }
    std::thread::spawn(|| context().request_repaint());
    thread::spawn(|| context().request_repaint());
    launch(|| context().request_repaint());
    std::thread::Builder::spawn(worker, || context().request_repaint());
    <Worker>::spawn(Worker::new(), || context().request_repaint());
    Worker::spawn({ ctx.request_repaint(); Worker::new() }, || {}); // report
    let worker = Worker::new().stack_size(4096);
    worker.spawn(|| context().request_repaint());
    Worker::new().name(String::new()).spawn(|| context().request_repaint());
}

fn inline(ctx: &egui::Context, launch: impl FnOnce(fn())) {
    use crate::queue::thread;
    use thread::Builder as Worker;
    crate::queue::thread::spawn(|| ctx.request_repaint()); // report
    thread::spawn(|| ctx.request_repaint()); // report
    launch(|| egui::Context::default().request_repaint()); // report
    Worker::spawn(Worker::new(), || ctx.request_repaint()); // report
    Worker::new().spawn(|| ctx.request_repaint()); // report
    let worker = thread::Builder::new();
    worker.spawn(|| ctx.request_repaint()); // report
}

mod shadow_std {
    use crate::queue as std;
    fn repaint(ctx: egui::Context) {
        std::thread::spawn(|| ctx.request_repaint()); // report
        std::thread::Builder::new().spawn(|| ctx.request_repaint()); // report
        ::std::thread::spawn(move || ctx.request_repaint());
    }
}
"#;
    let lines = |scope: &StaticScope| -> Vec<usize> {
        analyze_contract(source, Path::new("src/ui/a.rs"), scope, false).iter().filter(|f| f.rule == "contract/motion").map(|f| f.line).collect()
    };
    let expected =
        |marker: &str| -> Vec<usize> { source.lines().enumerate().filter(|(_, line)| line.contains(marker)).map(|(index, _)| index + 1).collect() };
    let wakers = scope().allow("contract/motion:thread::spawn", "src");
    assert_eq!(lines(&wakers), expected("// report"));
    assert_eq!(lines(&scope()), expected("request_repaint()"));
}

#[test]
fn a_tuple_field_in_an_assert_is_not_a_literal_size() {
    let field = "#[test]\nfn t() {\n    let fixture = Fixture::new(show);\n    assert_eq!(run(&fixture).1.0, Some(1));\n}\n";
    assert!(!rules_at(field, "crates/x/tests/it/main.rs", &scope()).contains(&"test/literal-size"));
    let size = "#[test]\nfn t() {\n    let fixture = Fixture::new(show);\n    assert_eq!(fixture.size().x, 1.5);\n}\n";
    assert!(rules_at(size, "crates/x/tests/it/main.rs", &scope()).contains(&"test/literal-size"));
}
