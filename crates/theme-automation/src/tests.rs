use craft_mcp::roots::Roots;
use craft_theme::code::{self, SourceInput};
use craft_theme::edit::{Modes, PinSlot, RoleWrite, Scope, Seed, role_edit, seed_overrides};
use craft_theme::graph::DependencyGraph;
use craft_theme::{ColorToken, Contrast, Mode, SUITE_DEFAULT, ThemeId, format};
use craft_theme_store::{Store, StoreOptions, SuiteDir};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{Code, CommandError, Files, Headless, Host, Step, borrowed, explained_modes, plan, run, run_batch};

fn store(dir: &TempDir) -> Store {
    Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("theme-automation tests"))
}

fn library() -> (TempDir, Headless) {
    let dir = tempfile::tempdir().expect("temp dir");
    let host = Headless::new(Some(store(&dir)), Files::Trusted);
    (dir, host)
}

fn code_of(result: Result<Value, CommandError>) -> Code {
    match result {
        Ok(value) => panic!("expected a refusal, got {value}"),
        Err(error) => error.code,
    }
}

/// A new library theme copied from the suite default; its id.
fn new_theme(host: &mut Headless, name: &str) -> ThemeId {
    let made = run(host, "theme.new", &json!({ "base": SUITE_DEFAULT, "name": name })).expect("theme.new");
    ThemeId::parse(made["theme"].as_str().expect("id")).expect("valid id")
}

#[test]
fn a_batch_makes_edits_checks_and_fixes_a_new_theme() {
    let (dir, mut host) = library();
    let edit = json!({ "theme": "agent-test", "ops": [
        { "seed": "accent", "color": "#3366cc" },
        { "role": "text.normal", "source": "surface.panel", "mode": "light" },
    ] });
    let steps = [
        ("theme.new", json!({ "base": SUITE_DEFAULT, "name": "Agent Test" })),
        ("theme.edit", edit),
        ("theme.contrast", json!({ "theme": "agent-test" })),
        ("theme.fixContrast", json!({ "theme": "agent-test", "apply": true })),
    ];
    let out = run_batch(&mut host, steps.iter().map(|(id, params)| (*id, params)), true);
    assert_eq!(out["failed"], 0, "{out}");
    let results = &out["results"];
    assert_eq!(results[0]["result"]["version"], 1);
    assert_eq!(results[1]["result"]["version"], 2);
    let issues = results[2]["result"]["issues"].as_array().expect("issues");
    assert!(issues.iter().any(|issue| issue["fg"] == "text.normal" && issue["bg"] == "surface.panel"), "{issues:?}");
    assert_eq!(results[3]["result"]["applied"], true);
    assert_eq!(results[3]["result"]["version"], 3);

    let saved = store(&dir).load_theme(&ThemeId::parse("agent-test").expect("id")).expect("saved theme").theme;
    assert_eq!(saved.version, 3);
    assert_eq!(saved.based_on.map(|on| on.id.as_str().to_owned()).as_deref(), Some(SUITE_DEFAULT));
}

#[test]
fn plan_writes_what_the_editor_functions_write() {
    let (_dir, mut host) = library();
    let id = new_theme(&mut host, "Same Path");
    let loaded = host.load(&id).expect("load");
    let theme = loaded.theme();
    let scope = Scope::new(None, Contrast::Standard);
    let explained = explained_modes(theme, &scope);
    let modes = borrowed(&explained);
    let role = ColorToken::TextNormal;
    let planned = |op: Value| plan("theme.edit", &json!({ "theme": id.as_str(), "ops": [op] }), &loaded).expect("plan").step;
    let source = |input| Step::Set(code::source_edits(theme, &scope, Modes::Linked, role, input, &modes));

    assert_eq!(planned(json!({ "role": "text.normal", "source": "accent-9" })), source(SourceInput::Step(Seed::Accent, 9)));
    assert_eq!(planned(json!({ "role": "text.normal", "source": "surface.panel" })), source(SourceInput::Role(ColorToken::SurfacePanel)));
    let hex = code::parse("#336699").expect("hex");
    assert_eq!(planned(json!({ "role": "text.normal", "source": "#336699" })), source(hex));
    assert_eq!(
        planned(json!({ "role": "text.normal", "source": "follow" })),
        Step::Set(role_edit(theme, &scope, Modes::Linked, role, RoleWrite::Follow))
    );

    // A role the accent scale drives, set by hand, is an override the seed clear removes.
    run(&mut host, "theme.edit", &json!({ "theme": id.as_str(), "ops": [{ "role": "accent.indicator", "source": "#123456" }] })).expect("pin");
    let loaded = host.load(&id).expect("reload");
    let theme = loaded.theme();
    let explained = explained_modes(theme, &scope);
    let light = &explained.iter().find(|(mode, _)| *mode == Mode::Light).expect("light mode").1;
    let roles = DependencyGraph::from_explained(light).hand_set_under(Seed::Accent);
    let expected = seed_overrides(theme, &PinSlot::theme(), Modes::Linked, &roles);
    assert!(!expected.is_empty());
    let cleared = plan("theme.edit", &json!({ "theme": id.as_str(), "ops": [{ "seed": "accent", "clear": "overrides" }] }), &loaded).expect("plan");
    assert_eq!(cleared.step, Step::Revert(expected));
}

#[test]
fn a_seed_edit_reports_the_overrides_it_leaves() {
    let (_dir, mut host) = library();
    let id = new_theme(&mut host, "Overrides");
    let theme = id.as_str();
    run(&mut host, "theme.edit", &json!({ "theme": theme, "ops": [{ "role": "accent.indicator", "source": "#123456" }] })).expect("pin");

    let edited = run(&mut host, "theme.edit", &json!({ "theme": theme, "ops": [{ "seed": "accent", "color": "#3366cc" }] })).expect("edit");
    assert!(edited["seeds"]["accent"]["overrides"].as_u64().is_some_and(|n| n > 0), "{edited}");
    assert_eq!(edited["next"]["send_alone"][0]["ops"][0], json!({ "seed": "accent", "clear": "overrides" }), "{edited}");

    let cleared = run(&mut host, "theme.edit", &json!({ "theme": theme, "ops": [{ "seed": "accent", "clear": "overrides" }] })).expect("clear");
    assert_eq!(cleared["seeds"]["accent"]["overrides"], 0, "{cleared}");
    assert!(cleared.get("next").is_none(), "{cleared}");
}

#[test]
fn every_command_with_a_contrast_param_documents_it() {
    for spec in crate::COMMANDS.iter().filter(|spec| spec.keys.contains(&"contrast")) {
        assert!(spec.params.contains("contrast?: standard|high"), "{}", spec.id);
    }
}

#[test]
fn refusals_carry_their_codes() {
    let (dir, mut host) = library();
    let seed = json!({ "seed": "accent", "color": "#336699" });

    let builtin = run(&mut host, "theme.edit", &json!({ "theme": SUITE_DEFAULT, "ops": [seed.clone()] })).expect_err("built-in");
    assert_eq!((builtin.code, builtin.next), (Code::BuiltinReadOnly, Some("theme.new")));

    let id = new_theme(&mut host, "Refused");
    let unknown = run(&mut host, "theme.edit", &json!({ "theme": id.as_str(), "ops": [{ "seed": "accent", "colour": "#fff" }] }));
    assert_eq!(code_of(unknown), Code::Invalid);
    let mixed = run(&mut host, "theme.edit", &json!({ "theme": id.as_str(), "ops": [seed.clone(), { "revert": "base" }] })).expect_err("mixed");
    assert_eq!((mixed.code, mixed.detail.as_deref()), (Code::Invalid, Some("ops[1]: revert-alone")));
    assert_eq!(mixed.next, Some("theme.edit"));

    // Another app saves the theme between this session's load and its commit.
    let loaded = host.load(&id).expect("load");
    let planned = plan("theme.edit", &json!({ "ops": [seed.clone()] }), &loaded).expect("plan");
    let mut other = store(&dir);
    let stamp = other.theme_stamp(&id).expect("stamp").expect("stored");
    let file = format::parse(&other.load_theme(&id).expect("load").bytes).expect("parse");
    let text = format::write(&file.next_save(file.theme.clone())).expect("write");
    other.save_theme(&id, text.as_bytes(), stamp).expect("other save");
    assert_eq!(host.commit(&loaded, &planned).expect_err("stale").code, Code::Conflict);

    let roots = tempfile::tempdir().expect("roots");
    let outside = tempfile::tempdir().expect("outside");
    let confined = Roots::new(&[roots.path().to_path_buf()], &[roots.path().to_path_buf()]).expect("roots");
    let mut confined = Headless::new(Some(store(&dir)), Files::Confined(confined));
    let export = |path: Value, replace: bool| json!({ "theme": SUITE_DEFAULT, "path": path, "replace": replace });
    let elsewhere = json!(outside.path().join("theme.json").display().to_string());
    assert_eq!(code_of(run(&mut confined, "theme.exportTheme", &export(elsewhere, false))), Code::OutsideRoots);
    run(&mut confined, "theme.exportTheme", &export(json!("theme.json"), false)).expect("first export");
    assert_eq!(code_of(run(&mut confined, "theme.exportTheme", &export(json!("theme.json"), false))), Code::Exists);
    run(&mut confined, "theme.exportTheme", &export(json!("theme.json"), true)).expect("replace");

    let mut ungranted = Headless::new(None, Files::Trusted);
    run(&mut ungranted, "theme.show", &json!({ "theme": SUITE_DEFAULT })).expect("built-ins read without the grant");
    assert_eq!(code_of(run(&mut ungranted, "theme.new", &json!({ "base": SUITE_DEFAULT, "name": "No Grant" }))), Code::NoLibrary);
}

#[test]
fn an_export_without_an_extension_is_a_crafttheme_file_that_imports_back() {
    let (_dir, mut host) = library();
    let id = new_theme(&mut host, "Round Trip");
    let out = tempfile::tempdir().expect("out");
    let written = run(&mut host, "theme.exportTheme", &json!({ "theme": id.as_str(), "path": out.path().join("shared").display().to_string() }))
        .expect("export");
    let path = std::path::PathBuf::from(written["path"].as_str().expect("path"));
    assert_eq!(path.extension().and_then(|e| e.to_str()), Some("crafttheme"));
    let imported = run(&mut host, "library.import", &json!({ "path": path.display().to_string() })).expect("import");
    assert_ne!(imported["theme"].as_str(), Some(id.as_str()), "the import is a copy under a free id");
    // An earlier export's `.json` imports too.
    let json_path = out.path().join("earlier.json");
    std::fs::copy(&path, &json_path).expect("copy");
    run(&mut host, "library.import", &json!({ "path": json_path.display().to_string() })).expect("import .json");
}

fn issue_key(issue: &Value) -> (Value, Value, Value, Value) {
    (issue["app"].clone(), issue["contrast"].clone(), issue["fg"].clone(), issue["bg"].clone())
}

#[test]
fn fix_contrast_apply_never_adds_failing_pairs_and_reports_what_it_skipped() {
    for seed in ["#e8c800", "#2a1a60"] {
        let (_dir, mut host) = library();
        let id = new_theme(&mut host, "Fix Breaks");
        let theme = id.as_str();
        run(&mut host, "theme.edit", &json!({ "theme": theme, "ops": [{ "seed": "accent", "color": seed }] })).expect("seed");
        let dry = run(&mut host, "theme.fixContrast", &json!({ "theme": theme })).expect("dry run");
        for fix in dry["fixes"].as_array().expect("fixes") {
            assert!(fix["left"].is_u64() && fix["breaks"].is_u64(), "{fix}");
            assert_eq!(fix["use"], fix["breaks"] == 0, "{fix}");
        }
        let applied = run(&mut host, "theme.fixContrast", &json!({ "theme": theme, "apply": true })).expect("apply");
        assert_eq!(applied["fixes"], dry["fixes"]);
        assert_eq!(applied["failing"], dry["failing"]);
        assert!(applied["failing"]["after"].as_u64() <= applied["failing"]["before"].as_u64(), "{applied}");
        let after = run(&mut host, "theme.contrast", &json!({ "theme": theme, "app": null })).expect("contrast");
        assert_eq!(after["issues"], applied["nowFailing"]);
    }
}

#[test]
fn a_step_source_reports_that_it_is_stored_as_a_colour() {
    let (_dir, mut host) = library();
    let id = new_theme(&mut host, "Converted");
    let ops = json!([{ "role": "accent.indicator", "source": "accent-10", "mode": "light" }, { "role": "text.normal", "source": "surface.panel", "mode": "light" }]);
    let edited = run(&mut host, "theme.edit", &json!({ "theme": id.as_str(), "ops": ops })).expect("edit");
    let converted = edited["converted"].as_array().expect("converted");
    assert_eq!(converted.len(), 1, "{edited}");
    assert_eq!(
        (&converted[0]["role"], &converted[0]["mode"], &converted[0]["from"]),
        (&json!("accent.indicator"), &json!("light"), &json!("accent-10"))
    );
    assert!(converted[0]["to"].as_str().is_some_and(|hex| hex.starts_with('#')), "{edited}");
}

#[test]
fn check_and_contrast_list_each_pair_once_in_one_shape() {
    let (_dir, mut host) = library();
    let id = new_theme(&mut host, "One Shape");
    let theme = id.as_str();
    let edit = json!({ "theme": theme, "ops": [{ "role": "text.normal", "source": "surface.panel" }] });
    run(&mut host, "theme.edit", &edit).expect("edit");
    let check = run(&mut host, "theme.check", &json!({ "theme": theme })).expect("check");
    let warnings = check["warnings"].as_array().expect("warnings");
    assert!(!warnings.is_empty());
    let mut keys: Vec<_> = warnings.iter().map(issue_key).collect();
    keys.sort_by_key(|key| format!("{key:?}"));
    keys.dedup();
    assert_eq!(keys.len(), warnings.len(), "a pair is listed once per app and contrast");
    let contrast = run(&mut host, "theme.contrast", &json!({ "theme": theme })).expect("contrast");
    let standard: Vec<&Value> = warnings.iter().filter(|w| w["contrast"] == "standard").collect();
    assert_eq!(standard, contrast["issues"].as_array().expect("issues").iter().collect::<Vec<_>>());
}

#[test]
fn describe_lists_each_background_once_and_tells_mixes_apart() {
    let described = run(&mut Headless::new(None, Files::Trusted), "format.describe", &Value::Null).expect("describe");
    let roles = described["roles"].as_array().expect("roles");
    for role in roles {
        let bgs: Vec<&Value> = role["pairs"].as_array().expect("pairs").iter().map(|pair| &pair["bg"]).collect();
        let mut once = bgs.clone();
        once.sort_by_key(|bg| bg.to_string());
        once.dedup();
        assert_eq!(once.len(), bgs.len(), "{}", role["role"]);
    }
    let rule = |name: &str| roles.iter().find(|role| role["role"] == name).expect("role")["rule"]["light"].clone();
    assert_ne!(rule("accent.indicator_hover"), rule("accent.indicator_pressed"));
}

#[test]
fn a_controls_op_round_trips_and_a_bad_value_lists_the_valid_ones() {
    let (_dir, mut host) = library();
    let id = new_theme(&mut host, "Controls");
    let theme = id.as_str();
    let set = |host: &mut Headless, controls: &str| {
        run(host, "theme.edit", &json!({ "theme": theme, "ops": [{ "app": "photocraft", "controls": controls }] }))
    };
    set(&mut host, "distinct").expect("distinct");
    let changes = run(&mut host, "theme.changes", &json!({ "theme": theme })).expect("changes");
    assert!(
        changes["changes"].as_array().expect("changes").iter().any(|c| c["key"] == "controls photocraft" && c["theme"] == "distinct"),
        "{changes}"
    );
    set(&mut host, "same").expect("same");
    let changes = run(&mut host, "theme.changes", &json!({ "theme": theme })).expect("changes");
    assert!(changes["changes"].as_array().expect("changes").iter().all(|c| c["key"] != "controls photocraft"), "{changes}");

    let bad = set(&mut host, "other").expect_err("bad controls");
    assert_eq!(bad.valid, ["same", "distinct"]);
    let mode = run(&mut host, "theme.edit", &json!({ "theme": theme, "ops": [{ "seed": "accent", "color": "#336699", "mode": "noon" }] }))
        .expect_err("mode");
    assert!(mode.valid.contains(&"light".to_owned()));
}

#[test]
fn a_step_code_on_a_mix_rule_is_a_colour_pin_and_is_reported() {
    let (_dir, mut host) = library();
    let id = new_theme(&mut host, "Mix Rule");
    let edit = |source: &str| json!({ "theme": id.as_str(), "ops": [{ "role": "accent.indicator_pressed", "source": source, "mode": "light" }] });
    // accent.indicator_pressed is a mix of two accent steps, so even its own first step is a different colour.
    let edited = run(&mut host, "theme.edit", &edit("accent-10")).expect("edit");
    assert_eq!(edited["converted"][0]["role"], "accent.indicator_pressed", "{edited}");
    // accent.indicator_hover is exactly accent-10: following it needs no pin and nothing is converted.
    let hover = json!({ "theme": id.as_str(), "ops": [{ "role": "accent.indicator_hover", "source": "accent-10", "mode": "light" }] });
    assert!(run(&mut host, "theme.edit", &hover).expect("hover").get("converted").is_none());
}

/// `themeWorkspace.use` writes the slots `mode` names to all apps or to one app's own choice, and shows the theme in
/// the apps; a theme in use can't be hidden; `library.list` reports both.
#[test]
fn use_writes_one_app_or_all_apps_in_the_modes_asked() {
    let (dir, mut host) = library();
    let mine = new_theme(&mut host, "Agent use");
    let used = run(&mut host, "themeWorkspace.use", &json!({ "theme": mine.as_str(), "app": "photocraft", "mode": "dark" })).expect("use in one app");
    assert_eq!(used["modes"], json!(["dark"]));
    let photocraft = craft_theme_store::Scope::App(craft_theme::AppId::parse("photocraft").expect("an app id"));
    let mut check = store(&dir);
    check.load_selection().expect("readable");
    let accepted = check.accepted().clone();
    assert_eq!(
        (accepted.entry(&photocraft).theme_dark, accepted.entry(&photocraft).theme_light),
        (Some(mine.clone()), None),
        "PhotoCraft's dark slot only"
    );
    assert!(accepted.suite.is_empty(), "all apps unchanged");
    assert!(accepted.shown.contains(&mine), "a theme used in an app is shown in the apps");

    run(&mut host, "themeWorkspace.use", &json!({ "theme": SUITE_DEFAULT, "mode": "light" })).expect("use in all apps");
    check.load_selection().expect("readable");
    let accepted = check.accepted().clone();
    assert_eq!(
        (accepted.suite.theme_light.as_ref().map(ThemeId::as_str), accepted.suite.theme_dark.as_ref()),
        (Some(SUITE_DEFAULT), None),
        "the light slot only"
    );
    assert_eq!(accepted.entry(&photocraft).theme_dark, Some(mine.clone()), "a light use leaves PhotoCraft's dark slot");

    assert_eq!(
        code_of(run(&mut host, "themeWorkspace.showInApps", &json!({ "theme": mine.as_str(), "shown": false }))),
        Code::Invalid,
        "a theme in use can't be hidden"
    );
    assert_eq!(code_of(run(&mut host, "themeWorkspace.use", &json!({ "theme": mine.as_str(), "mode": "sideways" }))), Code::Invalid);
    let listed = run(&mut host, "library.list", &json!({})).expect("library.list");
    let row = listed["themes"].as_array().expect("rows").iter().find(|row| row["id"] == mine.as_str()).expect("the theme listed").clone();
    assert_eq!((row["shown"].clone(), row["usedBy"].clone()), (json!(true), json!(["photocraft"])));
}
