#!/usr/bin/env python3
"""Exercise scripts/ci-deny-warnings.py with a small workspace cargo builds, and with recorded warning lines."""
import importlib.util
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts/ci-deny-warnings.py"
WORKFLOWS = ROOT / ".github/workflows"

spec = importlib.util.spec_from_file_location("ci_deny_warnings", SCRIPT)
ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ci)

LINTS_CARGO = "warning: /w/crates/a/Cargo.toml: unused manifest key `lints.cargo` (may be supported in a future version)"
MANIFEST = """[package]
name = "{name}"
version = "0.1.0"
edition = "2021"
{extra}"""


def run(*args, cwd=None, **env):
    return subprocess.run([sys.executable, str(SCRIPT), *args], cwd=cwd, text=True, encoding="utf-8",
                          capture_output=True, check=False,
                          env={**os.environ, "CARGO_TERM_COLOR": "always", "GITHUB_ACTIONS": "false", **env})


def printing(*lines, status=0):
    """A command that prints `lines` as cargo would, then exits with `status`."""
    return [sys.executable, "-c", "import sys; print(sys.argv[1], file=sys.stderr); sys.exit(int(sys.argv[2]))",
            "\n".join(lines), str(status)]


class Workspace(unittest.TestCase):
    """Cargo's own output for a two-crate workspace, which needs no network and no dependency."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.write("Cargo.toml", '[workspace]\nmembers = ["app", "part"]\nresolver = "2"\n')
        self.write("part/Cargo.toml", MANIFEST.format(name="part", extra=""))
        self.write("part/src/lib.rs", "pub fn part() {}\n")
        self.write("app/Cargo.toml", MANIFEST.format(name="app", extra='[dependencies]\npart = { path = "../part" }\n'))
        self.write("app/src/main.rs", "fn main() {\n    part::part()\n}\n")

    def write(self, path, text):
        path = self.root / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def check(self, *args, **env):
        return run("cargo", "check", "--workspace", "--all-targets", "--offline", *args, cwd=self.root,
                   CARGO_TARGET_DIR=str(self.root / "target"), **env)

    def test_a_workspace_without_warnings_passes(self):
        result = self.check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_an_unused_dependency_fails_and_is_named_with_its_file(self):
        self.write("app/src/main.rs", "fn main() {}\n")
        # The second run replays the warning of an unchanged build.
        for attempt in ("built", "fresh"):
            with self.subTest(attempt):
                result = self.check()
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertRegex(result.stderr,
                                 r"(?m)^error: app[/\\]Cargo\.toml:6:1: warning: unused dependency `part`$")
                self.assertIn("remove it, or make it optional", result.stderr)

    def test_a_compiler_warning_fails_and_is_named_with_its_file(self):
        self.write("app/src/main.rs", "fn main() {\n    let left = part::part();\n}\n")
        result = self.check()
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertRegex(result.stderr, r"(?m)^error: app[/\\]src[/\\]main\.rs:2:9: warning: unused variable: `left`$")

    def test_a_manifest_warning_that_is_no_lint_fails(self):
        self.write("app/Cargo.toml", MANIFEST.format(
            name="app", extra='licence = "MIT"\n[dependencies]\npart = { path = "../part" }\n'))
        result = self.check()
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertRegex(result.stderr, r"(?m)^error: warning: .*Cargo\.toml: unused manifest key: package\.licence$")


class Output(unittest.TestCase):
    def test_an_allowed_warning_passes_only_where_it_is_named(self):
        self.assertEqual(run("--allow", "lints-cargo", *printing(LINTS_CARGO, LINTS_CARGO)).returncode, 0)
        spaced = LINTS_CARGO.replace("/w/crates/a/", "C:\\my work\\crates\\a\\")
        self.assertEqual(run("--allow", "lints-cargo", *printing(spaced)).returncode, 0)
        result = run(*printing(LINTS_CARGO))
        self.assertEqual(result.returncode, 1)
        self.assertIn(f"error: {LINTS_CARGO}\n", result.stderr)

    def test_an_allowed_warning_does_not_cover_another_one(self):
        other = LINTS_CARGO.replace("lints.cargo", "lints.cargoo")
        result = run("--allow", "lints-cargo", *printing(LINTS_CARGO, other))
        self.assertEqual(result.returncode, 1)
        self.assertIn(f"error: {other}\n", result.stderr)
        self.assertNotIn(f"error: {LINTS_CARGO}\n", result.stderr)

    def test_an_entry_that_matches_nothing_fails(self):
        result = run("--allow", "lints-cargo", *printing("    Finished `dev` profile"))
        self.assertEqual(result.returncode, 1)
        self.assertIn("error: --allow lints-cargo: no warning matches this entry any more.", result.stderr)

    def test_a_failed_command_keeps_its_own_status(self):
        result = run("--allow", "lints-cargo", *printing("error: could not compile `a`", status=101))
        self.assertEqual(result.returncode, 101)
        self.assertNotIn("--allow", result.stderr)

    def test_the_command_keeps_its_own_double_dash(self):
        result = run(sys.executable, "-c", "import sys; print(sys.argv[1:])", "--workspace", "--", "-D", "warnings")
        self.assertEqual(result.stdout.strip(), "['--workspace', '--', '-D', 'warnings']")

    def test_counts_and_download_retries_are_not_warnings(self):
        self.assertEqual(ci.find_warnings([
            "warning: `feature-root` (manifest) generated 2 warnings",
            'warning: `craft-ui` (test "it") generated 1 warning (1 duplicate)',
            'warning: `a` (bin "a") generated 1 warning (run `cargo fix --bin "a" -p a` to apply 1 suggestion)',
            "warning: spurious network error (3 tries remaining): [28] Timeout was reached",
            "warning: spurious network error (1 try remaining): [28] Timeout was reached",
        ]), [])

    def test_a_location_belongs_to_the_warning_above_it(self):
        self.assertEqual(ci.find_warnings([
            "\x1b[1m\x1b[33mwarning\x1b[0m\x1b[1m: patch `a v0.1.0` was not used in the crate graph\x1b[0m",
            "warning[E0133]: call to unsafe function",
            "  --> src/lib.rs:3:5",
            "   |",
            "note: defined here",
            "  --> src/other.rs:9:1",
            "warning: `a` (lib) generated 1 warning",
            "  --> src/unrelated.rs:1:1",
        ]), [("warning: patch `a v0.1.0` was not used in the crate graph", None),
             ("warning[E0133]: call to unsafe function", "src/lib.rs:3:5")])

    def test_a_repeated_warning_is_reported_once_as_an_annotation_in_actions(self):
        warning = ["warning: 100% of `a` is unused", " --> a/Cargo.toml:6:1"]
        result = run(*printing(*warning, *warning), GITHUB_ACTIONS="true")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(re.findall(r"(?m)^::error::.*$", result.stderr),
                         ["::error::a/Cargo.toml:6:1: warning: 100%25 of `a` is unused"])


class Jobs(unittest.TestCase):
    def commands(self, name):
        text = (WORKFLOWS / name).read_text(encoding="utf-8")
        return [line.strip() for line in text.splitlines() if not line.lstrip().startswith("#")]

    def test_every_allowed_warning_has_a_reason_and_a_job_that_names_it(self):
        named = set()
        for path in WORKFLOWS.glob("*.yml"):
            for line in self.commands(path.name):
                if "ci-deny-warnings.py" in line:
                    named.update(re.findall(r"--allow (\S+)", line))
        self.assertEqual(named, set(ci.ALLOWED))
        for name, (_, reason) in ci.ALLOWED.items():
            with self.subTest(name):
                self.assertTrue(reason.strip())

    def test_the_jobs_that_only_check_deny_their_warnings(self):
        # Every `cargo check` and `cargo clippy` of these three workflows: the lint legs, the Rust 1.95
        # jobs, the wasm jobs and the FreeBSD job.
        count = 0
        for name in ("workspace.yml", "wasm-checks.yml", "freebsd.yml"):
            for line in self.commands(name):
                if re.search(r"\bcargo (?:check|clippy)\b", line):
                    count += 1
                    with self.subTest(line):
                        self.assertRegex(line, r"python scripts/ci-deny-warnings\.py (?:--allow \S+ )*cargo ")
        self.assertEqual(count, 16)


if __name__ == "__main__":
    unittest.main()
