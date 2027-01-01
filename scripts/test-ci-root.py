#!/usr/bin/env python3
"""Check that crates/ci-root/Cargo.toml is up to date, and exercise scripts/gen-ci-root.py, which writes it, and
scripts/library-stage.py, which builds with it."""
import contextlib
import importlib.util
import io
import json
import os
import re
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), ROOT / f"scripts/{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


gen, stage = load("gen-ci-root"), load("library-stage")
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
# The start of a program in place of cargo: in a test run it writes a report without tests where its settings want one.
WRITE_REPORT = """import sys, tomllib
if "--tool-config-file" in sys.argv:
    with open(sys.argv[sys.argv.index("--tool-config-file") + 1].partition(":")[2], "rb") as settings:
        report = tomllib.load(settings)["profile"]["default"]["junit"]["path"]
    with open(report, "w") as file:
        file.write("<testsuites/>")
"""


def dependency(name, req="^1.2.3", kind="dev", source=REGISTRY, path=None, target=None, features=(), default=True):
    return {"name": name, "req": req, "kind": kind, "source": source, "path": path, "target": target,
            "features": list(features), "uses_default_features": default}


def package(name, *dependencies, kind="lib", features=()):
    return {"id": name, "name": name, "manifest_path": f"/w/crates/{name}/Cargo.toml", "targets": [{"kind": [kind]}],
            "features": dict.fromkeys(features, []), "dependencies": list(dependencies)}


def rows(*packages):
    """The lines of the generated manifest after its fixed part, without those that HAND gives, section names included."""
    metadata = {"workspace_root": "/w", "workspace_members": [p["id"] for p in packages], "packages": list(packages)}
    text = gen.manifest(metadata)
    assert text.startswith(gen.HEAD)
    hand = gen.Rows()
    for section, name, version, features in gen.HAND:
        hand.add(section, name, version, f'version = "{version}"', features)
    return [line for line in text.removeprefix(gen.HEAD).splitlines() if line and line not in hand.text().splitlines()]


class Manifest(unittest.TestCase):
    def test_the_manifest_of_this_repository_is_up_to_date(self):
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            status = gen.main(["--check"])
        self.assertEqual(status, 0, printed.getvalue())

    def test_the_build_script_uses_each_build_dependency(self):
        """The lint job fails on an unused one, but the checks of one pull request do not run Clippy for a new manifest."""
        manifest, source = (ROOT / "crates/ci-root" / name for name in ("Cargo.toml", "build.rs"))
        keys = tomllib.loads(manifest.read_text(encoding="utf-8"))["build-dependencies"]
        lines = [f'#[cfg(feature = "{key}")]\nuse {key.replace("-", "_")} as _;' for key in sorted(keys)]
        self.assertIn("\n".join(lines), source.read_text(encoding="utf-8"))

    def test_no_dependency_has_the_name_of_a_package(self):
        """`cargo test --workspace --features craft/psd` turns on the dependency `craft` of every package. Here that would
        be all of its features, those that need the test corpus included."""
        manifest = tomllib.loads((ROOT / gen.MANIFEST).read_text(encoding="utf-8"))
        targets = [target.get("dependencies", {}) for target in manifest["target"].values()]
        rows = [row for table in (manifest["dependencies"], manifest["build-dependencies"], *targets) for row in table.items()]
        packages = {row["package"] for _, row in rows}
        self.assertIn("craft", packages)
        self.assertEqual([key for key, _ in rows if key in packages], [])

    def test_the_check_names_a_missing_member_and_a_missing_dev_dependency(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/*"]\nresolver = "2"\n')
            for name, rest in (("craft-a", '[dev-dependencies]\ntempfile = "3.1"\n'), ("craft-b", "")):
                (root / f"crates/{name}/src").mkdir(parents=True)
                (root / f"crates/{name}/src/lib.rs").touch()
                (root / f"crates/{name}/Cargo.toml").write_text(f'[package]\nname = "{name}"\nedition = "2024"\n{rest}')
            path = root / gen.MANIFEST
            (path.parent / "src").mkdir(parents=True)
            (path.parent / "src/main.rs").touch()
            path.write_text('[package]\nname = "ci-root"\nedition = "2024"\n')
            want = gen.manifest(gen.read_metadata(root))
            missing = [line for line in want.splitlines() if line.startswith(("x-craft-b ", "x-tempfile-3 "))]
            self.assertEqual(len(missing), 2, want)
            # Cargo reads this one as a member too, so it has no `workspace = true` that the test workspace lacks.
            plain = '[package]\nname = "ci-root"\nedition = "2024"\n' + want[want.index("\n[dependencies]"):]
            for line in missing:
                path.write_text(plain.replace(line + "\n", ""))
                stale = path.read_text()
                with self.subTest(line), contextlib.redirect_stdout(io.StringIO()) as printed:
                    self.assertEqual(gen.main(["--check"], root), 1)
                    self.assertIn(f"\n+ {line}\n", printed.getvalue())
                    self.assertEqual(path.read_text(), stale, "the check writes nothing")
            self.assertEqual(gen.main([], root), 0)
            self.assertEqual(path.read_text(encoding="utf-8"), want)

    def test_members_have_all_their_features_and_need_a_library(self):
        self.assertEqual(rows(package("craft-b", features=["z", "default"]), package("tool", kind="bin"),
                              package("craft-a", kind="proc-macro"), package("ci-root")),
                         ['x-craft-a = { package = "craft-a", path = "../craft-a", optional = true }',
                          'x-craft-b = { package = "craft-b", path = "../craft-b", features = ["default", "z"], optional = true }'])

    def test_dev_dependencies_from_outside_are_merged_by_compatible_version(self):
        found = rows(
            package("tool", dependency("png", "^0.18.1", features=["b"], default=False), dependency("png", "=0.18.2", features=["a"]),
                    dependency("png", "^0.17"), dependency("serde_x", "^1.18", default=False), dependency("log", kind=None),
                    dependency("cc", kind="build"), dependency("craft-a", "*", source=None, path="/w/crates/craft-a"),
                    dependency("rustix", target="cfg(unix)"), kind="bin"),
            package("craft-a", dependency("usvg", "*", source=None, path="/w/vendor/usvg"), dependency("png", "0.18.*")))
        self.assertEqual(found, [
            'x-craft-a = { package = "craft-a", path = "../craft-a", optional = true }',
            'x-png-0-17 = { package = "png", version = "0.17", optional = true }',
            'x-png-0-18 = { package = "png", version = "0.18", features = ["a", "b"], optional = true }',
            'x-serde-x-1 = { package = "serde_x", version = "1", default-features = false, optional = true }',
            'x-usvg = { package = "usvg", path = "../../vendor/usvg", optional = true }',
            '[target."cfg(unix)".dependencies]', 'x-rustix-1 = { package = "rustix", version = "1", optional = true }'])

    def test_a_requirement_keeps_what_decides_its_build(self):
        for requirement, version in (("^1.18", "1"), ("=0.7.2", "0.7"), ("^0.0.29", "0.0.29"), ("^0", "0"), ("~1.2", "~1.2"),
                                     (">=0.5, <0.7", ">=0.5, <0.7"), ("=1.0.0-rc.1", "=1.0.0-rc.1")):
            with self.subTest(requirement):
                self.assertEqual(gen.source_of(dependency("a", requirement), Path("/w")), f'version = "{version}"')

    def test_a_git_dependency_keeps_its_revision(self):
        source = "git+https://github.com/a/b.git?rev=0123"
        self.assertEqual(gen.source_of(dependency("a", "*", source=source), Path("/w")),
                         'git = "https://github.com/a/b.git", rev = "0123"')

    def test_sources_that_cannot_be_written_are_refused(self):
        with self.assertRaisesRegex(SystemExit, "which scripts/gen-ci-root.py does not know"):
            rows(package("craft-a", dependency("a", source="registry+https://example.com/index")))
        with self.assertRaisesRegex(SystemExit, "x-a-1 stands for two dependencies"):
            rows(package("craft-a", dependency("a"), dependency("a", source="git+https://github.com/a/b?rev=1")))

    def test_a_workspace_command_without_tests_leaves_ci_root_out(self):
        """With ci-root, a library would get the features that only the tests turn on."""
        found = 0
        for path in (*ROOT.glob(".github/workflows/*.yml"), *ROOT.glob("scripts/*.sh")):
            for line in path.read_text(encoding="utf-8").splitlines():
                if line.lstrip().startswith("#") or not re.search(r"\bcargo (build|check|clippy|doc)\b.* --workspace\b", line):
                    continue
                if "--all-features" in line and not re.search(r" --(all-targets|tests)\b", line):
                    found += 1
                    self.assertIn(" --exclude ci-root ", line, path.name)
        self.assertGreater(found, 0)


GROUP = {"build": ["-p", "craft-a", "-p", "path+{root}/crates/pdf#craft-pdf@0.1.0", "--all-features", "--lib", "--bins", "--tests"],
         "calls": [{"filter": "package(=craft-a)", "partition": "", "audit": False},
                   {"filter": "package(=craft-pdf)", "partition": "hash:1/2", "audit": True}]}


def artifact(name, kind="lib", test=False, fresh=True):
    return json.dumps({"reason": "compiler-artifact", "package_id": f"path+file:///w/crates/{name}#0.1.0",
                       "target": {"kind": [kind], "name": name}, "profile": {"test": test}, "fresh": fresh}) + "\n"


class Stage(unittest.TestCase):
    def test_the_example_is_selected_in_every_build(self):
        root = ROOT
        built = stage.nextest(GROUP, root)
        self.assertIn(f"path+{root.as_uri()}/crates/pdf#craft-pdf@0.1.0", built)
        for command in (stage.LIBRARIES, built):
            text = " ".join(command)
            self.assertIn(" --all-features ", text)
            self.assertIn(" -p ci-root --example ci-root --locked --config .config/cargo-dev.toml --config .config/cargo-ci.toml", text)
        self.assertEqual(list(stage.calls(GROUP, root)), [
            ([*built, "--no-tests=warn", "-E", "package(=craft-a)"], False),
            ([*built, "--no-tests=warn", "-E", "package(=craft-pdf)", "--partition", "hash:1/2"], True)])

    def test_a_library_that_is_compiled_again_is_named(self):
        own = [artifact("craft-a", test=True, fresh=False), artifact("tool", "bin", fresh=False)]
        lines = ["a line of cargo\n", '{"reason":"build-finished","success":true}\n', artifact("syn"), *own]
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            text, good = stage.report(list(stage.units(lines)))
            again, bad = stage.report(list(stage.units([*lines, artifact("serde", fresh=False)])))
        self.assertEqual(printed.getvalue(), "a line of cargo\n" * 2)
        self.assertTrue(good)
        self.assertEqual(text.splitlines(), [
            "1 units were fresh.", "2 test binaries and programs of the group were compiled:", "craft-a#0.1.0 test craft-a",
            "tool#0.1.0 bin tool", "0 other units were compiled."])
        self.assertFalse(bad)
        self.assertEqual(again.splitlines()[-2:], [
            "1 other units were compiled, which the libraries should have had:", "serde#0.1.0 lib serde"])
        self.assertFalse(stage.report(list(stage.units([artifact("tool", "bin")])))[1], "a build that used no library")

    def run_stage(self, *arguments, cargo="", **env):
        """(exit status, output with the job summary) of the script with the Python program `cargo` in place of cargo."""
        with tempfile.TemporaryDirectory() as folder:
            plan, summary = Path(folder) / "plan.json", Path(folder) / "summary"
            summary.touch()
            plan.write_text(json.dumps({"groups": [GROUP]}))
            program = [sys.executable, "-c", WRITE_REPORT + cargo]
            stub = mock.patch.object(stage, "nextest", lambda group, root: [*program, "nextest", "run"])
            env = mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": str(summary), "RUNNER_TEMP": folder} | env)
            with stub, env, mock.patch.object(stage, "LIBRARIES", program), contextlib.redirect_stdout(io.StringIO()) as printed:
                status = stage.main([word.replace("PLAN", str(plan)) for word in arguments])
            return status, printed.getvalue() + summary.read_text(encoding="utf-8")

    def test_a_failure_of_cargo_reaches_the_exit_status(self):
        build = ("build", "--plan", "PLAN", "--group", "1")
        self.assertEqual(self.run_stage("libraries", cargo="raise SystemExit(101)")[0], 101)
        self.assertEqual(self.run_stage(*build, cargo="raise SystemExit(101)")[0], 101)
        fresh, again = artifact("syn"), artifact("serde", fresh=False)
        self.assertEqual(self.run_stage(*build, cargo=f"print({fresh!r})")[0], 0)
        status, printed = self.run_stage(*build, cargo=f"print({fresh + again!r})")
        self.assertEqual(status, 1)
        self.assertIn("::error::the group did not reuse every library", printed)
        self.assertEqual(printed.count("serde#0.1.0 lib serde"), 2, "in the log and in the job summary")
        self.assertEqual(self.run_stage(*build, cargo="")[0], 1, "a build without messages")
        # The first of the two test runs fails. The second one passes, or fails with another status, so it did run.
        for second, status in ((0, 100), (7, 7)):
            fails = f"import sys; raise SystemExit(100 if 'package(=craft-a)' in sys.argv else {second})"
            self.assertEqual(self.run_stage("test", "--plan", "PLAN", "--group", "1", cargo=fails)[0], status)

    def test_only_the_audited_run_has_the_audit(self):
        audited = "import os, sys; raise SystemExit(('CRAFT_UI_AUDIT_REPLAY' in os.environ) != ('package(=craft-pdf)' in sys.argv))"
        for given in ({}, {"CRAFT_UI_AUDIT_REPLAY": "1"}):
            with self.subTest(given), mock.patch.dict(os.environ, given):
                self.assertEqual(self.run_stage("test", "--plan", "PLAN", "--group", "1", cargo=audited)[0], 0)

    def test_every_test_run_lists_the_tests_that_skip_something(self):
        """scripts/early-tests.py runs the command, with its own settings for the report."""
        listed = "import sys; raise SystemExit('--tool-config-file' not in sys.argv)"
        self.assertEqual(self.run_stage("test", "--plan", "PLAN", "--group", "1", cargo=listed)[0], 0)

    def test_a_group_outside_the_plan_is_refused(self):
        for number in ("0", "2"):
            with self.subTest(number), contextlib.redirect_stderr(io.StringIO()) as printed, self.assertRaises(SystemExit):
                self.run_stage("build", "--plan", "PLAN", "--group", number)
            self.assertIn("--group takes 1 to 1", printed.getvalue())

    def test_a_plan_outside_the_folders_of_the_job_is_refused(self):
        """Without $RUNNER_TEMP the plan is in the checkout."""
        for plan, env in ((ROOT / ".config/test-weights.json", {}), ("PLAN/../../plan.json", {}), (ROOT.parent / "plan.json", {"RUNNER_TEMP": ""})):
            with self.subTest(plan, **env), self.assertRaisesRegex(SystemExit, "--plan takes a file in"):
                self.run_stage("build", "--plan", str(plan), "--group", "1", **env)


if __name__ == "__main__":
    unittest.main()
