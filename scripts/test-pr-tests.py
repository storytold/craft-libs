#!/usr/bin/env python3
"""Tests of scripts/pr-tests.py and of the shell steps of .github/workflows/pr-tests.yml.

They also check that the workflow keeps the values and the lint commands of workspace.yml. The steps run with programs
that only record how they were called in place of gh, git, cargo and python3.
"""
import contextlib
import importlib.util
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts/pr-tests.py"
WORKFLOW = (ROOT / ".github/workflows/pr-tests.yml").read_text(encoding="utf-8")
WORKSPACE = (ROOT / ".github/workflows/workspace.yml").read_text(encoding="utf-8")
BASH = shutil.which("bash")
HEAD = "a" * 40
MEMBERS = {
    "crates/geom": ("craft-geom", []),
    "crates/pdf": ("craft-pdf", ["crates/fonts/data", "docs/fonts.md"]),
    "crates/fonts": ("craft-fonts", []),
    "crates/ui": ("craft-ui", ["."]),
}
FAILED = """\
   Compiling craft-geom v0.1.0
        \x1b[31;1mFAIL\x1b[0m [   0.307s] (1/3) craft-geom::it turns::a_turn
error: a line of a test's own output
     Summary [   0.450s] 3 tests run: 1 passed (1 slow), 2 failed, 38 skipped
        SLOW [>  60.000s] (2/3) craft-geom::it turns::long
        FAIL [   0.307s] (1/3) craft-geom::it turns::a_turn
     SIGABRT [   0.435s] (3/3) craft-geom::it turns::stops
error: test run failed
"""


def load():
    spec = importlib.util.spec_from_file_location("pr_tests", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


pr = load()


def block(text, start, key):
    """The lines under the first `key: |` after `start`."""
    rest = text[text.index(start):]
    match = re.search(rf"^(?P<lead> *){key}: (?:&\w+ )?\|\n(?P<body>(?:(?P=lead)  .*\n|\n)+)", rest, re.M)
    return textwrap.dedent(match["body"])


def value(text, start, key):
    """The value of the first `key:` after `start`, without its anchor."""
    return re.search(rf"^ *{key}: (?:&[\w-]+ )?(.*)$", text[text.index(start):], re.M)[1].strip("\"'")


def quiet(call, *arguments, **named):
    with contextlib.redirect_stdout(io.StringIO()) as printed:
        return call(*arguments, **named), printed.getvalue()


class Selection(unittest.TestCase):
    def test_the_owners_and_the_readers_of_a_changed_file_are_tested(self):
        for changed, packages in (
            (["crates/geom/src/lib.rs", "Cargo.lock", "docs/a.md"], ["craft-geom"]),
            (["crates/geom/Cargo.toml"], ["craft-geom"]),
            (["crates/geom/fuzz/Cargo.toml"], ["craft-geom"]),
            (["crates/fonts/data/a.ttf"], ["craft-fonts", "craft-pdf"]),
            (["crates/fonts/database.rs"], ["craft-fonts"]),
            (["docs/fonts.md"], ["craft-pdf"]),
        ):
            with self.subTest(changed):
                self.assertEqual(pr.select(changed, MEMBERS), ("run", packages, 0, ""))

    def test_a_change_in_no_crate_runs_no_test(self):
        self.assertEqual(pr.select(["docs/a.md"], MEMBERS),
                         ("none", [], 0, "No tests to run: none of the 1 changed file is in a crate"))
        self.assertEqual(pr.select([".github/workflows/a.yml", "design/a.toml"], MEMBERS),
                         ("none", [], 0, "No tests to run: none of the 2 changed files is in a crate"))
        self.assertEqual(pr.select([], MEMBERS)[0], "none")

    def test_a_change_that_reaches_every_crate_is_left_to_the_full_ci(self):
        for path in ("Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml", ".config/nextest.toml"):
            with self.subTest(path):
                self.assertEqual(pr.select(["crates/geom/src/lib.rs", path], MEMBERS),
                                 ("full", [], 0, f"Not run here, the full CI tests it: {path} reaches every crate"))
        for path in ("Cargo.lock", "craft-i18n.rev", "vendor/krilla/src/lib.rs", "crates/removed/src/lib.rs"):
            with self.subTest(path):
                self.assertEqual(pr.select([path], MEMBERS),
                                 ("full", [], 0, f"Not run here, the full CI tests it: {path} reaches crates that did not change"))

    def test_the_limit_counts_the_owners_and_leaves_out_readers_that_do_not_fit(self):
        changed = ["crates/geom/a.rs", "crates/fonts/data/a.ttf"]
        self.assertEqual(pr.select(changed, MEMBERS, 3), ("run", ["craft-fonts", "craft-geom", "craft-pdf"], 0, ""))
        self.assertEqual(pr.select(changed, MEMBERS, 2), ("run", ["craft-fonts", "craft-geom"], 1, ""))
        self.assertEqual(pr.select(changed, MEMBERS, 1), (
            "full", [], 0, "Not run here, the full CI tests it: the change is in 2 crates, over the limit of 1"))

    def test_clippy_covers_the_owners_or_the_whole_workspace(self):
        for changed, limit, packages in (
            (["crates/fonts/data/a.ttf", "crates/geom/a.rs", "Cargo.lock"], 2, ["-p", "craft-fonts", "-p", "craft-geom"]),
            (["crates/fonts/data/a.ttf", "crates/geom/a.rs"], 1, ["--workspace"]),
            (["crates/geom/a.rs", "clippy.toml"], 8, ["--workspace"]),
            (["crates/geom/a.rs", "Cargo.toml"], 8, ["--workspace"]),
            (["Cargo.lock"], 8, ["--workspace"]),
            (["docs/fonts.md"], 8, []),
        ):
            with self.subTest(changed):
                self.assertEqual(pr.lint_packages(changed, MEMBERS, limit), packages)

    def test_the_manifests_of_this_repository_are_read(self):
        members = pr.workspace(ROOT)
        self.assertEqual(len(members), len(list(ROOT.glob("crates/*/Cargo.toml"))))
        self.assertEqual(members["crates/theme"], ("craft-theme", ["docs/color-tokens.md"]))
        self.assertEqual(pr.select(["docs/color-tokens.md"], members), ("run", ["craft-theme"], 0, ""))

    def test_an_unknown_workspace_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "crates/a").mkdir(parents=True)
            for members, name in (('["crates/*", "tools/*"]', "a"), ('["crates/*"]', "a $(b)")):
                (root / "Cargo.toml").write_text(f"[workspace]\nmembers = {members}\n")
                (root / "crates/a/Cargo.toml").write_text(f'[package]\nname = "{name}"\n')
                with self.subTest(members), self.assertRaises(SystemExit):
                    pr.workspace(root)


class Results(unittest.TestCase):
    def test_a_passed_run_is_counted(self):
        log = "     Summary [  12.450s] {} run: {} passed (2 slow, 1 leaky), 7 skipped\n        LEAK [   0.1s] (1/2) craft-a::it b::c\n"
        self.assertEqual(pr.result(log.format("1204 tests", 1204), 0, 3), (True, "1,204 passed in 3 crates"))
        self.assertEqual(pr.result(log.format("1 test", 1), 0, 1, left=2, note="head alone: it conflicts with the base"),
                         (True, "1 passed in 1 crate; the full CI tests 2 more (head alone: it conflicts with the base)"))

    def test_the_failed_tests_are_named(self):
        self.assertEqual(pr.result(FAILED, 100, 1), (False, "2 failed: turns::a_turn, turns::stops; 1 passed in 1 crate"))

    def test_a_run_without_a_result_does_not_pass(self):
        build = "warning: unused\nerror[E0425]: cannot find value `x`\nerror: could not compile `craft-a`\n"
        self.assertEqual(pr.result(build, 101, 1), (False, "The test run failed: error[E0425]: cannot find value `x`"))
        for status in (0, 143):
            self.assertEqual(pr.result("", status, 1), (False, f"The test run stopped with exit status {status} and no result"))

    def test_a_long_text_keeps_the_note_and_fits_a_status(self):
        summary = "     Summary [   1.0s] 40 tests run: 0 passed, 40 failed, 0 skipped\n"
        log = summary + "".join(f"        FAIL [   0.1s] ({n}/40) craft-a::it module::test_{n}\n" for n in range(40))
        passed, text = pr.result(log, 100, 1, note="head alone: it conflicts with the base")
        self.assertEqual((passed, len(text)), (False, 140))
        self.assertRegex(text, r"^40 failed: module::test_0, .*\.\.\. \(head alone: it conflicts with the base\)$")

    def test_a_name_cannot_add_an_output(self):
        with tempfile.TemporaryDirectory() as folder:
            file = Path(folder) / "output"
            os.environ["GITHUB_OUTPUT"] = str(file)
            self.addCleanup(os.environ.pop, "GITHUB_OUTPUT", None)
            quiet(pr.output, text="a\ntests=run\x1b[2J\u202e")
            self.assertEqual(file.read_text(encoding="utf-8"), "text=a?tests=run?[2J?\n")


class Checkout(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.origin, self.clone = Path(folder.name) / "origin", Path(folder.name) / "clone"
        self.origin.mkdir()
        self.git("init", "--quiet", "--initial-branch=main")
        for name, text in (("user.name", "a"), ("user.email", "a@example.com"), ("commit.gpgsign", "false"),
                           ("core.autocrlf", "false"), ("uploadpack.allowFilter", "true"), ("uploadpack.allowAnySHA1InWant", "true")):
            self.git("config", name, text)
        (self.origin / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/*"]\n')
        self.commit("crates/a/src/lib.rs", "one\n", '[package]\nname = "craft-a"\n')
        self.commit("crates/b/src/lib.rs", "one\n", '[package]\nname = "craft-b"\n')
        self.git("checkout", "--quiet", "-b", "change")
        self.head = self.commit("crates/a/src/lib.rs", "two\n")
        self.git("checkout", "--quiet", "main")
        subprocess.run(["git", "clone", "--quiet", "--depth=1", self.origin.as_uri(), str(self.clone)], check=True)

    def git(self, *arguments):
        return pr.git(self.origin, *arguments)

    def commit(self, path, text, manifest=None):
        file = self.origin / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)
        if manifest:
            (file.parent.parent / "Cargo.toml").write_text(manifest)
        self.git("add", "--all")
        self.git("commit", "--quiet", "-m", path)
        return self.git("rev-parse", "HEAD")

    def test_the_head_is_merged_with_the_newest_or_the_given_base(self):
        base = self.commit("crates/b/src/lib.rs", "two\n")
        self.assertEqual(quiet(pr.checkout, self.clone, self.head, "main")[0], (base, base, ""))
        self.assertEqual(pr.git(self.clone, "log", "-1", "--format=%P"), f"{base} {self.head}")
        self.assertEqual((self.clone / "crates/b/src/lib.rs").read_text(), "two\n")
        # Only the change of the pull request counts, not that of the base.
        changed = pr.changed_files(self.clone, base)
        self.assertEqual(changed, ["crates/a/src/lib.rs"])
        self.assertEqual(pr.select(changed, pr.workspace(self.clone)), ("run", ["craft-a"], 0, ""))
        self.commit("crates/b/src/lib.rs", "three\n")
        self.assertEqual(quiet(pr.checkout, self.clone, self.head, "main", base)[0], (base, base, ""))
        self.assertEqual((self.clone / "crates/b/src/lib.rs").read_text(), "two\n")

    def test_a_head_that_conflicts_is_checked_out_alone(self):
        fork = self.git("rev-parse", "main")
        base = self.commit("crates/a/src/lib.rs", "three\n")
        found, printed = quiet(pr.checkout, self.clone, self.head, "main")
        self.assertEqual(found, (base, fork, "head alone: it conflicts with the base"))
        self.assertEqual(printed, f"::warning::{self.head} conflicts with {base} in crates/a/src/lib.rs\n")
        self.assertEqual(pr.git(self.clone, "rev-parse", "HEAD"), self.head)
        self.assertEqual(pr.changed_files(self.clone, fork), ["crates/a/src/lib.rs"])

    def test_a_fetch_is_tried_three_times(self):
        waits = []
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(SystemExit, "could not be fetched"):
            pr.checkout(self.clone, self.head, "missing", wait=waits.append)
        self.assertEqual(waits, [10, 20])
        with self.assertRaisesRegex(SystemExit, "expected a commit SHA"):
            pr.checkout(self.clone, "--upload-pack=x", "main")

    def test_the_commands_write_the_outputs_the_workflow_reads(self):
        file = self.clone.parent / "output"

        def run(*arguments):
            file.write_text("")
            done = subprocess.run([sys.executable, "-I", str(SCRIPT), *arguments], cwd=self.clone, stdout=subprocess.PIPE,
                                  encoding="utf-8", env=os.environ | {"GITHUB_OUTPUT": str(file)})
            return done.returncode, file.read_text(encoding="utf-8"), done.stdout

        base = self.git("rev-parse", "main")
        self.assertEqual(run("checkout", f"--head={self.head}", "--branch=main", "--base=")[1],
                         f"base={base}\ncompare={base}\nnote=\n")
        self.assertEqual(run("select", f"--compare={base}")[1], "tests=run\npackages=craft-a\ncrates=1\nleft=0\ntext=\n")
        self.assertEqual(run("lint-packages", f"--compare={base}"), (0, "", "-p craft-a\n"))
        log = self.clone.parent / "log"
        log.write_text(FAILED, encoding="utf-8")
        self.assertEqual(run("result", f"--log={log}", "--status=100", "--crates=1", "--left=1", "--note=")[:2],
                         (1, "text=2 failed: turns::a_turn, turns::stops; 1 passed in 1 crate; the full CI tests 1 more\n"))


class Steps(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.programs = self.folder / "programs"
        self.programs.mkdir()

    def program(self, name, body):
        file = self.programs / name
        file.write_text(f'#!/usr/bin/env bash\necho "{name} $*" >> "$CALLS"\n{body}\n', encoding="utf-8", newline="\n")
        file.chmod(0o755)

    def run_step(self, source, **env):
        """(exit status, the calls of the programs, the outputs) of a step's commands."""
        calls, outputs = self.folder / "calls", self.folder / "outputs"
        calls.write_text("")
        outputs.write_text("")
        env = {"CALLS": calls.as_posix(), "GITHUB_OUTPUT": outputs.as_posix(), "RUNNER_TEMP": self.folder.as_posix(),
               "GITHUB_REPOSITORY": "o/r", "GITHUB_SERVER_URL": "https://github.com", "GITHUB_RUN_ID": "7", "HEAD_SHA": HEAD} | env
        done = subprocess.run([BASH, "-euo", "pipefail", "-c", source], cwd=self.folder, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8",
                              env=os.environ | {"PATH": f"{self.programs}{os.pathsep}{os.environ['PATH']}"} | env)
        return done.returncode, calls.read_text(encoding="utf-8").splitlines(), outputs.read_text(encoding="utf-8")

    @staticmethod
    def status(state, text):
        return (f"gh api --silent --method POST repos/o/r/statuses/{HEAD} -f context=tests -f state={state} "
                f"-f description={text} -f target_url=https://github.com/o/r/actions/runs/7")

    def test_the_status_follows_the_jobs(self):
        source = block(WORKFLOW, "- name: Set the status to the result", "run")
        self.program("gh", "")
        for jobs, texts, state, text in (
            (("success", "run", "success"), ("", "5 passed in 1 crate"), "success", "5 passed in 1 crate"),
            (("success", "run", "failure"), ("", "1 failed: a; $(b) `c`"), "failure", "1 failed: a; $(b) `c`"),
            (("success", "run", "failure"), ("", "x" * 150), "failure", "x" * 140),
            (("success", "run", "failure"), ("", ""), "failure", "Failed before the tests started"),
            (("success", "run", "cancelled"), ("", ""), "error", "Canceled before it finished; start the workflow again"),
            (("success", "none", "skipped"), ("No tests to run", ""), "success", "No tests to run"),
            (("success", "full", "skipped"), ("Not run here", ""), "success", "Not run here"),
            (("failure", "", "skipped"), ("", ""), "failure", "Failed before the tests started"),
            (("cancelled", "", "skipped"), ("", ""), "error", "Canceled before it finished; start the workflow again"),
        ):
            with self.subTest(jobs):
                code, calls, _ = self.run_step(source, SELECTED=jobs[0], TESTS=jobs[1], RESULT=jobs[2],
                                               SELECT_TEXT=texts[0], TEST_TEXT=texts[1])
                self.assertEqual((code, calls), (0, [self.status(state, text)]))

    def test_the_status_is_pending_at_the_start(self):
        self.program("gh", "")
        code, calls, _ = self.run_step(block(WORKFLOW, "- name: Set the status to pending", "run"))
        self.assertEqual((code, calls), (0, [self.status("pending", "Testing the changed crates, merged with the newest base")]))

    def test_only_an_open_pull_request_has_a_head(self):
        source = block(WORKFLOW, "- name: Pick the head", "run")
        self.program("gh", 'echo "$ANSWER"')
        self.assertEqual(self.run_step(source, PR="12", ANSWER=f"open {HEAD} main")[::2], (0, f"head={HEAD}\nbranch=main\n"))
        self.assertEqual(self.run_step(source, PR="12", ANSWER=f"closed {HEAD} main")[::2], (1, ""))
        self.assertEqual(self.run_step(source, PR="12/../3", ANSWER=f"open {HEAD} main"), (1, [], ""))

    def test_the_tests_run_for_the_selected_crates_and_give_the_text(self):
        source = block(WORKFLOW, "      - name: Test\n", "run")
        shutil.copy(SCRIPT, self.folder / "pr-tests.py")
        self.program("python3", f'"{Path(sys.executable).as_posix()}" "$@"')
        self.program("cargo", 'printf "%s\\n" "$LOG" >&2; exit "$STATUS"')
        selected = {"PACKAGES": "craft-a craft-b", "CRATES": "2", "LEFT": "0", "NOTE": ""}
        run = ("cargo nextest run -p craft-a -p craft-b --tests --all-features --locked --profile ci --no-fail-fast "
               "--no-tests=warn --config .config/cargo-dev.toml --config .config/cargo-ci.toml")
        code, calls, outputs = self.run_step(source, LOG=FAILED, STATUS="100", **selected)
        self.assertEqual((code, calls[0], outputs), (1, run, "text=2 failed: turns::a_turn, turns::stops; 1 passed in 2 crates\n"))
        passed = "     Summary [   0.450s] 3 tests run: 3 passed, 38 skipped"
        code, _, outputs = self.run_step(source, LOG=passed, STATUS="0", **selected)
        self.assertEqual((code, outputs), (0, "text=3 passed in 2 crates\n"))

    def test_the_lint_runs_every_command_and_fails_when_one_does(self):
        source = block(WORKFLOW, "  lint:\n", "lint-command")
        (self.folder / "scripts").mkdir()
        names = re.findall(r"^ *python3 scripts/test-([\w-]+)\.py$", WORKSPACE, re.M)
        self.assertGreater(len(names), 8)
        for name in names:
            (self.folder / f"scripts/test-{name}.py").touch()
        self.program("git", "")
        self.program("python3", 'case "$*" in *lint-packages*) echo "$SELECTED" ;; *"$BROKEN"*) exit 1 ;; esac')
        self.program("cargo", "")
        given = {"GITHUB_SHA": HEAD, "TEST_LINT_BASE": "b" * 40}
        checks = [f"python3 scripts/test-{name}.py" for name in names]
        checks += ["cargo run --locked -q -p craft-design-lint -- time-bounds", "cargo fmt --check"]
        clippy = [f"python3 scripts/ci-deny-warnings.py cargo clippy -p craft-a --all-targets {features}--locked -- -D warnings"
                  for features in ("", "--all-features ")]
        code, calls, _ = self.run_step(source, SELECTED="-p craft-a", BROKEN="no such command", **given)
        self.assertEqual((code, calls[3:]), (0, checks + clippy))
        code, calls, _ = self.run_step(source, SELECTED="-p craft-a", BROKEN="test-workspace-tests", **given)
        self.assertEqual((code, calls[3:]), (1, checks + clippy))
        code, calls, _ = self.run_step(source, SELECTED="", BROKEN="no such command", **given)
        self.assertEqual((code, calls[3:]), (0, checks))

    def test_the_values_are_those_of_the_workspace_gate(self):
        gate, setup = "  native:\n", "      - name: Setup\n"
        passed = dict(line.split("=", 1) for line in block(WORKSPACE, gate, "env").splitlines() if "${{" not in line)
        self.assertGreater(len(passed), 5)
        env = WORKFLOW[WORKFLOW.index("\nenv:\n"):WORKFLOW.index("\njobs:\n")]
        self.assertEqual({name: value(env, "env:", name) for name in passed}, passed)
        for key in ("craft-fonts-ref", "linux-env", "dev-strip", "tools", "cache-workspace-crates", "setup-command", "cache-key"):
            with self.subTest(key):
                self.assertEqual(value(WORKFLOW, setup, key), value(WORKSPACE, gate, key))
        for key in ("cache-paths", "cache-key-files"):
            with self.subTest(key):
                self.assertEqual(block(WORKFLOW, setup, key), re.sub(r"(?m)^#.*\n", "", block_of_anchor(WORKSPACE, key)))
        self.assertEqual(value(WORKFLOW, "  lint:\n", "craft-fonts-ref"), value(WORKSPACE, gate, "craft-fonts-ref"))
        # A build of single crates links libwayland-client, which the build of the whole workspace opens when it runs.
        for job in ("  lint:\n", setup):
            with self.subTest(job):
                self.assertEqual(value(WORKFLOW, job, "packages"), value(WORKSPACE, gate, "packages") + " libwayland-dev")
        self.assertEqual(block(WORKFLOW, "  lint:\n", "unreached-rs-allow"), block(WORKSPACE, gate, "unreached-rs-allow"))

    def test_the_code_of_a_pull_request_gets_no_write_token_and_no_expression_reaches_a_shell(self):
        self.assertIn("\npermissions: {}\n", WORKFLOW)
        self.assertIn("\ncache-mode: read\n", WORKFLOW)
        self.assertNotIn("secrets", re.sub(r"(?m)^ *#.*$", "", WORKFLOW))
        self.assertEqual(re.findall(r"^  (\w+):$", WORKFLOW[:WORKFLOW.index("\npermissions")], re.M), ["workflow_dispatch"])
        jobs = {match[1]: match[2] for match in re.finditer(r"^  (\w+):\n((?:    .*\n|\n| *#.*\n)+)", WORKFLOW[WORKFLOW.index("\njobs:"):], re.M)}
        self.assertEqual(list(jobs), ["lint", "resolve", "pending", "select", "test", "report"])
        for name, job in jobs.items():
            with self.subTest(name):
                writes = re.findall(r"^      [\w-]+: write$", job, re.M)
                self.assertEqual(writes, ["      statuses: write"] if name in {"lint", "pending", "report"} else [])
                self.assertEqual("actions/checkout" in job, name in {"select", "test"})
                for found in re.finditer(r"^ *(?:run|lint-command): \|\n((?:          .*\n)+)", job, re.M):
                    self.assertNotIn("${{", found[1])


def block_of_anchor(text, key):
    """The lines under `key: &name |`, whose anchor can have a dash."""
    return block(re.sub(rf"{key}: &[\w-]+ \|", f"{key}: |", text), "  native:\n", key)


if __name__ == "__main__":
    unittest.main()
