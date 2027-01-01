//! The design checks over this repository's mapped crates: structure and egui-ban rules, zero findings.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::{Path, PathBuf};

use craft_design_lint::{Config, LayerMaps, Metadata, check_workspace, load_families};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn mapped_crates_have_no_findings() {
    let root = root();
    let config = Config::load(&root.join("design-lint.toml")).unwrap();
    let findings = check_workspace(&root, &config, &Metadata::run(&root).unwrap()).unwrap();
    let listing = findings.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n");
    assert!(findings.is_empty(), "{listing}");
}

/// CI runs `craft-design-lint time-bounds` without options, so that command has to fail on a `test-lint` finding too.
#[test]
fn time_bounds_without_options_also_runs_test_lint() {
    let root = std::env::temp_dir().join(format!("craft-design-lint-command-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("crates/a/tests")).unwrap();
    std::fs::write(
        root.join("crates/a/tests/t.rs"),
        "#[test]\nfn t() {\n    let _ = made();\n}\n#[test]\nfn u() {\n    std::thread::sleep(WAIT);\n    made().unwrap();\n}\n",
    )
    .unwrap();
    // CI runs the tests from an unpacked archive, where the path that Cargo compiled in does not exist.
    let lint = craft_testkit::bin_path!("craft-design-lint");
    let run = |args: &[&str]| {
        let out = std::process::Command::new(&lint).args(args).current_dir(&root).output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap())
    };
    let (ci, bounds_only, tests_only) = (run(&["time-bounds"]), run(&["time-bounds", "--root", "."]), run(&["test-lint"]));
    let _ = std::fs::remove_dir_all(&root);
    for (code, text) in [&ci, &tests_only] {
        assert_eq!(*code, Some(1), "{text}");
        assert!(text.contains("t.rs:2:4: error[test/no-assertion]"), "{text}");
        assert!(text.contains("test-lint: failed: 2 findings now, 0 in the baseline, 1 files rising"), "{text}");
    }
    assert!(ci.1.contains("time-bounds: ok"), "{}", ci.1);
    assert_eq!(bounds_only.0, Some(0), "{}", bounds_only.1);
    assert!(!bounds_only.1.contains("test-lint"), "{}", bounds_only.1);
}

/// CI runs this crate's tests for a change only when the change reaches a path in this crate's
/// `[package.metadata.craft] reads`, so every path `mapped_crates_have_no_findings` checks has to be there: the
/// `[lint]` and `[[exempt]]` paths, the clone families' paths, and the source directory of every crate with a
/// layer map.
#[test]
fn ci_reads_cover_the_checked_paths() {
    let root = dunce::canonicalize(root()).unwrap();
    let manifest: toml::Table = toml::from_str(&std::fs::read_to_string(root.join("crates/design-lint/Cargo.toml")).unwrap()).unwrap();
    let reads: Vec<PathBuf> =
        manifest["package"]["metadata"]["craft"]["reads"].as_array().unwrap().iter().map(|r| PathBuf::from(r.as_str().unwrap())).collect();

    let config = Config::load(&root.join("design-lint.toml")).unwrap();
    let mut checked: Vec<PathBuf> = config.paths.clone();
    checked.extend(config.exempt.iter().map(|e| e.path.clone()));
    checked.extend(load_families(&root, &root.join("design/clones")).unwrap().into_iter().flat_map(|f| f.paths));
    let (maps, _) = LayerMaps::load(&root, &root.join("design/layers")).unwrap();
    let meta = Metadata::run(&root).unwrap();
    let libs: Vec<_> = meta.packages.iter().filter(|p| maps.get(&p.name).is_some()).filter_map(|p| p.lib_root.as_ref()).collect();
    assert!(!libs.is_empty(), "no crate has a layer map under design/layers");
    for lib in libs {
        checked.push(dunce::canonicalize(lib.parent().unwrap()).unwrap().strip_prefix(&root).unwrap().to_owned());
    }

    checked.sort();
    checked.dedup();
    let missing: Vec<String> = checked.iter().filter(|c| !reads.iter().any(|r| c.starts_with(r))).map(|c| c.display().to_string()).collect();
    assert!(missing.is_empty(), "add these paths to crates/design-lint/Cargo.toml's [package.metadata.craft] reads:\n{}", missing.join("\n"));
}

/// The structure CLI counts allowances in the repository's standard config even when the
/// caller does not request the broader workspace rules with `--config`.
#[test]
fn structure_without_explicit_config_counts_root_allowances() {
    use std::fs;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("craft-structure-root-config-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]\nname = \"sample\"\nversion = \"0.0.0\"\nedition = \"2024\"\n").unwrap();
    fs::write(root.join("src/lib.rs"), "").unwrap();
    let lint = craft_testkit::bin_path!("craft-design-lint");
    let run = |config: Option<&Path>| {
        let mut command = Command::new(&lint);
        command.current_dir(std::env::temp_dir()).arg("structure").arg("--root").arg(&root);
        if let Some(config) = config {
            command.arg("--config").arg(config);
        }
        let out = command.output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    };
    let no_config = run(None);
    let exceptions = root.join("design/exceptions/sample");
    fs::create_dir_all(&exceptions).unwrap();
    fs::write(
        exceptions.join("trial.toml"),
        "config_version = 1\n[[exception]]\nname = \"trial-room\"\nkind = \"exempt\"\nrule = \"literal-size\"\npath = \"src/lib.rs\"\nreason = \"The fixture's recorded room allowance.\"\ncount = 1\n",
    )
    .unwrap();
    let stale = run(None);
    let config = root.join("design-lint.toml");
    fs::write(
        &config,
        "[lint]\npaths = [\"src\"]\n[[exempt]]\npath = \"src/lib.rs\"\nrules = [\"literal-size\"]\nreason = \"The fixture's recorded room allowance.\"\n",
    )
    .unwrap();
    let implicit = run(None);
    let explicit = run(Some(&config));
    fs::write(&config, "[lint\n").unwrap();
    let malformed = run(None);
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(no_config.0, Some(0), "{}", no_config.1);
    assert_eq!(stale.0, Some(1), "{}", stale.1);
    assert!(stale.1.contains("error[exception/stale]") && stale.1.contains("trial-room"), "{}", stale.1);
    assert_eq!(explicit.0, Some(0), "{}", explicit.1);
    assert_eq!(implicit.0, Some(0), "{}", implicit.1);
    assert_eq!(malformed.0, Some(2), "{}", malformed.2);
    assert!(malformed.2.contains("design-lint.toml"), "{}", malformed.2);
}
