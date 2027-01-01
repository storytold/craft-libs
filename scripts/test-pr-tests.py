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
    "crates/geom": ("craft-geom", [], []),
    "crates/pdf": ("craft-pdf", ["crates/fonts/data", "docs/fonts.md"], []),
    "crates/fonts": ("craft-fonts", [], []),
    "crates/ui": ("craft-ui", ["."], []),
    "crates/text": ("craft-text", [], []),
    "crates/text-tests": ("craft-text-tests", [], ["crates/text"]),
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


def ended(how, at, test):
    """nextest's line for a test that ended, with its colors."""
    path, name = test.rsplit("::", 1)
    return (f"\x1b[31;1m{how:>12}\x1b[0m [   0.043s] ({at:>5}/19541) \x1b[35;1mvectorcraft-engine\x1b[0m "
            f"\x1b[36m{path}\x1b[0m\x1b[36m::\x1b[0m\x1b[34;1m{name}\x1b[0m\n")


# What cargo-nextest 0.9.150 prints in CI when GNU `timeout` stops it, with fewer tests and shorter names.
STARTING = ("\x1b[32;1m    Starting\x1b[0m \x1b[1m19541\x1b[0m tests across \x1b[1m58\x1b[0m binaries "
            "(\x1b[1m21\x1b[0m tests \x1b[33;1mskipped\x1b[0m)\n")
STOPPED = (
    STARTING
    + "\x1b[31;1m  Cancelling\x1b[0m due to \x1b[31;1msignal\x1b[0m: \x1b[1m2\x1b[0m tests still running\n"
    + ended("SIGTERM", 3905, "clipboard::a_copy")
    + ended("SIGKILL", 3906, "clipboard::a_paste")
    + "\x1b[31;1m     Summary\x1b[0m [  68.155s] \x1b[1m3906\x1b[0m/\x1b[1m19541\x1b[0m tests run: \x1b[1m3904\x1b[0m "
      "\x1b[32;1mpassed\x1b[0m (\x1b[1m9\x1b[0m \x1b[33;1mslow\x1b[0m), \x1b[1m2\x1b[0m \x1b[31;1mfailed\x1b[0m, "
      "\x1b[1m21\x1b[0m \x1b[33;1mskipped\x1b[0m\n"
    + ended("SIGTERM", 3905, "clipboard::a_copy")
    + ended("SIGKILL", 3906, "clipboard::a_paste")
    + "\x1b[31;1merror\x1b[0m: test run failed\n"
)
UNFINISHED = "Not finished in 50 minutes: 3,904 of 19,541 tests passed, none failed; the full CI tests it"
BUILDING = "\x1b[1m\x1b[92m   Compiling\x1b[0m craft-geom v0.1.0\n"
BUILD_UNFINISHED = "Not finished in 50 minutes: the build of the tests takes longer; the full CI tests it"
# A report of nextest with one test, and the commands with which a program in place of cargo writes $REPORT when
# early-tests.py started it.
SKIPPING = ('<testsuites><testsuite><testcase name="faces::all" classname="craft-a::it">'
            "<system-err>SKIPPED: craft-fonts faces unavailable</system-err></testcase></testsuite></testsuites>")
WRITE_REPORT = """for word; do case "$word" in craft-early-tests:*) settings=${word#*:} ;; esac; done
[[ -z "$settings" ]] || printf "%s" "$REPORT" > "${settings%nextest.toml}junit.xml"
"""
MISSED = "1 test misses the craft-fonts faces, which this job provides (CRAFT_FONTS_DIR): craft-a::it faces::all"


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
            (["crates/text/src/lib.rs"], ["craft-text", "craft-text-tests"]),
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
            (["crates/text/src/lib.rs"], 8, ["-p", "craft-text", "-p", "craft-text-tests"]),
            (["crates/text-tests/Cargo.toml"], 8, ["-p", "craft-text-tests"]),
        ):
            with self.subTest(changed):
                self.assertEqual(pr.lint_packages(changed, MEMBERS, limit), packages)

    def test_the_manifests_of_this_repository_are_read(self):
        members = pr.workspace(ROOT)
        self.assertEqual(len(members), len(list(ROOT.glob("crates/*/Cargo.toml"))))
        self.assertEqual(members["crates/theme"], ("craft-theme", ["docs/color-tokens.md"], []))
        self.assertEqual(pr.select(["docs/color-tokens.md"], members), ("run", ["craft-theme"], 0, ""))
        contract = ["craft-ui-contract", "craft-ui-contract-tests"]
        self.assertEqual(pr.owners(["crates/ui-contract/src/lib.rs"], members), (set(contract), []))
        self.assertEqual([folder for folder, (_, _, tested) in members.items() if tested], ["crates/ui-contract-tests"])

    def test_an_unknown_workspace_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "crates/a").mkdir(parents=True)
            for members, name in (('["crates/*", "tools/*"]', "a"), ('["crates/*"]', "a $(b)")):
                (root / "Cargo.toml").write_text(f"[workspace]\nmembers = {members}\n")
                (root / "crates/a/Cargo.toml").write_text(f'[package]\nname = "{name}"\n')
                with self.subTest(members), self.assertRaises(SystemExit):
                    pr.workspace(root)


def system_commands(texts):
    """{(target, crate, the command and its options)} of the cargo commands with a `--target` in the workflows `texts`,
    and those of them that name no crate. A crate from a matrix counts as each `crate:` of that file."""
    found, unnamed = set(), []
    for text in texts:
        text = re.sub(r"\\\n\s*", "", re.sub(r"(?m)^\s*#.*$", "", text))
        matrix = re.findall(r"\bcrate: (craft-[\w-]+)", text)
        for line in re.findall(r"\bcargo ((?:\+\S+ )?(?:check|clippy|test|build|nextest run) .*--target[ =].*)", text):
            line = re.sub(r"^\+\S+ ", "", line)
            words = re.split(r" (?:--|2?>\S*|&&|\|\|?)(?= |$)|;", line)[0].replace('"', "").replace("'", "")
            words = re.sub(r"(?<= )(?:-p|--package)[ =]", "-p ", words).replace(" --target=", " --target ").split()
            crates, options, targets = [], [], []
            while words:
                word = words.pop(0)
                if word in ("-p", "--target"):
                    (crates if word == "-p" else targets).append(words.pop(0))
                elif word != "--locked":
                    options.append(word)
            if not crates:
                unnamed.append(line)
            found |= {(target, name, " ".join(options)) for target in targets for crate in crates
                      for name in (matrix if crate == "$CRATE" else [crate])}
    return found, unnamed


class OtherSystems(unittest.TestCase):
    def test_a_changed_crate_is_checked_for_the_systems_it_is_listed_for(self):
        members = {f"crates/{name}": (f"craft-{name}", [], []) for name in ("platform", "font-manager", "xml", "geometry")}
        self.assertEqual(pr.lint_systems(["crates/platform/src/lib.rs", "Cargo.lock"], members), [
            "clippy --lib --all-features -p craft-platform --locked --target wasm32-unknown-unknown -- -D warnings",
            "clippy --features clipboard-system -p craft-platform --locked --target x86_64-unknown-freebsd -- -D warnings",
            "clippy --all-targets --all-features -p craft-platform --locked --target x86_64-unknown-freebsd -- -D warnings",
            "clippy --all-targets --all-features -p craft-platform --locked --target x86_64-pc-windows-gnu -- -D warnings",
        ])
        two = ["crates/xml/src/lib.rs", "crates/font-manager/src/lib.rs"]
        self.assertEqual(pr.lint_systems(two, members, 2), [
            "check --all-features -p craft-xml --locked --target wasm32-unknown-unknown",
            "check --features ui -p craft-font-manager --locked --target wasm32-unknown-unknown",
        ])
        self.assertEqual(pr.lint_systems(two, members, 1), [])
        self.assertEqual(pr.lint_systems(["crates/geometry/src/lib.rs", "docs/a.md", "Cargo.toml"], members), [])

    def test_the_lists_are_those_of_the_other_workflows(self):
        workflows = sorted((ROOT / ".github/workflows").glob("*.yml"))
        self.assertGreater(len(workflows), 20)
        found, unnamed = system_commands(path.read_text(encoding="utf-8") for path in workflows)
        self.assertEqual([line.split(" --locked")[0] for line in unnamed], ["test --manifest-path crates/pdf/read-only-contract/Cargo.toml"])
        # Two workflows also check a few crates for a Mac and for Arm FreeBSD. The lint job does not.
        self.assertEqual({target for target, _, _ in found}, {pr.WASM, pr.FREEBSD, "aarch64-apple-darwin", "aarch64-unknown-freebsd"})
        listed = {(target, name, command) for target, rows in pr.OTHER_SYSTEMS.items() for command, names in rows for name in names.split()}
        for target in (pr.WASM, pr.FREEBSD):
            with self.subTest(target):
                linted = {(name, command) for at, name, command in found if at == target and command.startswith(("check", "clippy"))}
                only_run = {name for at, name, _ in found if at == target} - {name for name, _ in linted}
                if target == pr.WASM:
                    # The comment of OTHER_SYSTEMS has the reason.
                    only_run.remove("craft-ui-contract")
                mine = {(name, command) for at, name, command in listed if at == target}
                # A crate that the workflows only test has a command of this list's own.
                self.assertEqual(sorted(linted), sorted((name, command) for name, command in mine if name not in only_run))
                self.assertEqual(sorted(only_run), sorted(name for name, _ in mine if name in only_run))

    def test_every_crate_of_the_lists_is_in_the_workspace_once_per_command(self):
        packages = {name for name, _, _ in pr.workspace(ROOT).values()}
        self.assertIn("craft-platform", packages)
        for target, rows in pr.OTHER_SYSTEMS.items():
            for command, names in rows:
                with self.subTest(f"{command} {target}"):
                    self.assertEqual(names.split(), sorted(set(names.split()) & packages))

    def test_the_lint_job_installs_the_target_of_every_list(self):
        self.assertEqual(value(WORKFLOW, "  lint:\n", "targets").split(", "), list(pr.OTHER_SYSTEMS))

    def test_the_commands_of_a_workflow_are_found_in_every_form(self):
        text = """\
        include:
          - { crate: craft-one, features: "" }
          - { crate: craft-two, features: "" }
      # cargo check -p craft-comment --target wasm
      - run: cargo check -p "$CRATE" --all-features --locked --target wasm
      - run: 'cargo test -p craft-a --locked --target wasm --test it headless::'
      - run: |
          python scripts/ci-deny-warnings.py cargo clippy --lib --target bsd \\
            -p craft-a \\
            -p craft-b -- -D warnings
          if ! cargo check -p craft-c --locked --target wasm 2>build.log; then
          cargo test --manifest-path crates/d/Cargo.toml --target wasm
          cargo +stable check --package=craft-e --target=bsd --all-features
          cargo clippy -p craft-host -- -D warnings
"""
        self.assertEqual(system_commands([text]), ({
            ("wasm", "craft-one", "check --all-features"), ("wasm", "craft-two", "check --all-features"),
            ("wasm", "craft-a", "test --test it headless::"), ("bsd", "craft-a", "clippy --lib"),
            ("bsd", "craft-b", "clippy --lib"), ("wasm", "craft-c", "check"), ("bsd", "craft-e", "check --all-features"),
        }, ["test --manifest-path crates/d/Cargo.toml --target wasm"]))


class Results(unittest.TestCase):
    def test_a_passed_run_is_counted(self):
        log = "     Summary [  12.450s] {} run: {} passed (2 slow, 1 leaky), 7 skipped\n        LEAK [   0.1s] (1/2) craft-a::it b::c\n"
        self.assertEqual(pr.result(log.format("1204 tests", 1204), 0, 50, 3), (True, "1,204 passed in 3 crates"))
        self.assertEqual(pr.result(log.format("1 test", 1), 0, 50, 1, left=2, note="head alone: it conflicts with the base"),
                         (True, "1 passed in 1 crate; the full CI tests 2 more (head alone: it conflicts with the base)"))

    def test_the_failed_tests_are_named(self):
        self.assertEqual(pr.result(FAILED, 100, 50, 1), (False, "2 failed: turns::a_turn, turns::stops; 1 passed in 1 crate"))

    def test_a_run_without_a_result_does_not_pass(self):
        build = "warning: unused\nerror[E0425]: cannot find value `x`\nerror: could not compile `craft-a`\n"
        self.assertEqual(pr.result(build, 101, 50, 1), (False, "The test run failed: error[E0425]: cannot find value `x`"))
        for status in (0, 143):
            self.assertEqual(pr.result("", status, 50, 1),
                             (False, f"The test run stopped with exit status {status} and no result"))

    def test_the_tests_that_ended_early_are_counted_and_an_error_about_them_fails(self):
        done = "     Summary [   1.000s] 5 tests run: 5 passed, 0 skipped\n"
        head = "Tests that passed but said that they skip something:"
        early = f"::group::{head} 2 of 5\n  craft-a::it a: SKIPPED: Summary\n  craft-a::it b: SKIPPED: x\n::endgroup::\n"
        self.assertEqual(pr.result(done + early, 0, 50, 1), (True, "5 passed in 1 crate; 2 tests skipped something"))
        self.assertEqual(pr.result(done + f"{head} none of 5\n", 0, 50, 1), (True, "5 passed in 1 crate"))
        self.assertEqual(pr.result(FAILED + early, 100, 50, 1),
                         (False, "2 failed: turns::a_turn, turns::stops; 1 passed in 1 crate; 2 tests skipped something"))
        self.assertEqual(pr.result(STOPPED + early, 124, 50, 3), (True, f"{UNFINISHED}; 2 tests skipped something"))
        error = f"::error::{MISSED}\n"
        self.assertEqual(pr.result(done + early + error, 1, 50, 1, left=2),
                         (False, f"The test run failed: {MISSED}; the full CI tests 2 more"[:137] + "..."))
        self.assertEqual(pr.result(done.replace("5 p", "4 p") + error, 1, 50, 1), (False, f"The test run failed: {MISSED}"))
        # The limit, too, passes no run with such a test.
        passed, text = pr.result(STOPPED + early + error, 124, 50, 3)
        self.assertEqual((passed, text), (False, f"The test run failed: {MISSED}; not finished in 50 minutes"[:137] + "..."))

    def test_what_a_failed_test_prints_is_not_taken_for_the_list_or_its_error(self):
        """nextest shows it when the test ends and again after the summary, and indents each line by four spaces. It does not
        indent what follows another character that can end a line."""
        head = "Tests that passed but said that they skip something:"
        printed = f"    {head} 7 of 9\n    ::error::{MISSED}\n    a\r{head} 7 of 9\n    a\u2028::error::{MISSED}\n"
        for early, words in (("", ""), (f"{head} none of 5\n", ""),
                             (f"::group::{head} 1 of 5\n  craft-a::it a: SKIPPED: x\n::endgroup::\n", "; 1 test skipped something")):
            with self.subTest(early):
                self.assertEqual(pr.result(printed + FAILED + printed + early, 100, 50, 1),
                                 (False, f"2 failed: turns::a_turn, turns::stops; 1 passed in 1 crate{words}"))
                self.assertEqual(pr.result(printed + STOPPED + printed + early, 124, 50, 3), (True, f"{UNFINISHED}{words}"))

    def test_a_run_that_only_the_limit_ended_has_not_failed(self):
        self.assertEqual(pr.result(STOPPED, 124, 50, 3), (True, UNFINISHED))
        note = "head alone: it conflicts with the base"
        self.assertEqual(pr.result(STOPPED, 124, 50, 3, left=2, note=note), (True, f"{UNFINISHED} ({note})"))
        # Without the exit status of the limit, a signal is a failure.
        self.assertEqual(pr.result(STOPPED, 100, 50, 3),
                         (False, "2 failed: clipboard::a_copy, clipboard::a_paste; 3,904 passed in 3 crates"))
        # The limit came after the last test: nextest gives one number.
        done = "     Summary [   1.000s] 5 tests run: 5 passed, 0 skipped\n"
        self.assertEqual(pr.result(done, 124, 1, 1),
                         (True, "Not finished in 1 minute: 5 of 5 tests passed, none failed; the full CI tests it"))

    def test_a_test_that_failed_before_the_limit_is_named(self):
        rest = "not finished in 50 minutes: 3,903 of 19,541 tests passed"
        less = STOPPED.replace("[1m3904", "[1m3903")
        for how in ("FAIL", "TIMEOUT", "SIGABRT"):
            with self.subTest(how):
                self.assertEqual(pr.result(less + ended(how, 7, "turns::a_turn"), 124, 50, 1, left=2),
                                 (False, f"1 failed: turns::a_turn; {rest}; the full CI tests 2 more"))
        # A signal that ended a test before nextest got the one of the limit is a failure.
        for how in ("SIGTERM", "SIGKILL"):
            line = ended(how, 7, "turns::a_turn")
            with self.subTest(how):
                self.assertEqual(pr.result(less.replace(STARTING, STARTING + line) + line, 124, 50, 1),
                                 (False, f"1 failed: turns::a_turn; {rest}"))
        # A failure that no line names.
        self.assertEqual(pr.result(less, 124, 50, 1), (False, f"The test run failed; its log says why; {rest}"))

    def test_a_build_that_reaches_the_limit_has_failed_only_with_an_error(self):
        self.assertEqual(pr.result(BUILDING, 124, 50, 1), (True, BUILD_UNFINISHED))
        error = "\x1b[1m\x1b[91merror[E0425]\x1b[0m\x1b[1m: cannot find value `x` in this scope\x1b[0m\n"
        self.assertEqual(pr.result(BUILDING + error, 124, 50, 1), (
            False, "The build failed: error[E0425]: cannot find value `x` in this scope; not finished in 50 minutes"))

    def test_tests_that_give_no_summary_at_the_limit_are_a_failure(self):
        self.assertEqual(pr.result(BUILDING + STARTING, 124, 50, 1),
                         (False, "Not finished in 50 minutes, and the tests gave no result"))

    def test_a_long_text_keeps_the_note_and_fits_a_status(self):
        summary = "     Summary [   1.0s] 40 tests run: 0 passed, 40 failed, 0 skipped\n"
        log = summary + "".join(f"        FAIL [   0.1s] ({n}/40) craft-a::it module::test_{n}\n" for n in range(40))
        passed, text = pr.result(log, 100, 50, 1, note="head alone: it conflicts with the base")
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

    def test_the_generated_manifest_does_not_select_its_package(self):
        base = self.commit("crates/ci-root/src/main.rs", "one\n", '[package]\nname = "ci-root"\n')
        self.git("checkout", "--quiet", "-b", "regenerated")
        (self.origin / pr.GENERATED).write_text('[package]\nname = "ci-root"\nautobins = false\n')
        head = self.commit("crates/a/src/lib.rs", "two\n")
        quiet(pr.checkout, self.clone, head, "main", base)
        self.assertEqual(pr.changed_files(self.clone, base), ["crates/a/src/lib.rs"])
        code = self.commit("crates/ci-root/src/main.rs", "two\n")
        quiet(pr.checkout, self.clone, code, "main", base)
        self.assertEqual(pr.changed_files(self.clone, base), ["crates/a/src/lib.rs", "crates/ci-root/src/main.rs"])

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

    def test_a_value_that_git_could_take_for_an_option_is_refused(self):
        file = self.clone.parent / "written"
        for call in (lambda: pr.changed_files(self.clone, f"--output={file}"), lambda: pr.changed_files(self.clone, "main"),
                     lambda: pr.checkout(self.clone, "--upload-pack=x", "main"),
                     lambda: pr.checkout(self.clone, self.head, "main", "--stdin")):
            with self.assertRaisesRegex(SystemExit, "expected a commit SHA"):
                call()
        self.assertFalse(file.exists())
        for branch in ("main:refs/heads/main", "*", "main^", "main next", ""):
            with self.subTest(branch), self.assertRaisesRegex(SystemExit, "unexpected branch name"):
                pr.checkout(self.clone, self.head, branch)
        # Every other name is one that a pull request can have as its base.
        self.git("branch", "release/1.2+hotfix#3")
        self.assertEqual(quiet(pr.checkout, self.clone, self.head, "release/1.2+hotfix#3")[0][0], self.git("rev-parse", "main"))

    def test_the_commands_write_the_outputs_the_workflow_reads(self):
        file, temporary = self.clone.parent / "output", self.clone.parent / "temporary"
        temporary.mkdir()

        def run(*arguments, folder=temporary):
            file.write_text("")
            done = subprocess.run([sys.executable, "-I", str(SCRIPT), *arguments], cwd=self.clone, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, encoding="utf-8",
                                  env=os.environ | {"GITHUB_OUTPUT": str(file), "RUNNER_TEMP": str(folder)})
            return done.returncode, file.read_text(encoding="utf-8"), done.stdout

        base = self.git("rev-parse", "main")
        self.assertEqual(run("checkout", f"--head={self.head}", "--branch=main", "--base=")[1],
                         f"base={base}\ncompare={base}\nnote=\n")
        self.assertEqual(run("select", f"--compare={base}")[1], "tests=run\npackages=craft-a\ncrates=1\nleft=0\ntext=\n")
        self.assertEqual(run("lint-packages", f"--compare={base}"), (0, "", "-p craft-a\n"))
        # craft-a is in no list of another system.
        self.assertEqual(run("lint-systems", f"--compare={base}"), (0, "", ""))
        # With Windows line ends, and a carriage return in what a test printed.
        printed = "    a\rTests that passed but said that they skip something: 7 of 9\n"
        for folder in (temporary, self.clone, self.clone.parent):
            (folder / "log").write_bytes((FAILED + printed).replace("\n", "\r\n").encode())
        ended = "--status=100", "--minutes=50", "--crates=1", "--left=1", "--note="
        text = "text=2 failed: turns::a_turn, turns::stops; 1 passed in 1 crate; the full CI tests 1 more\n"
        self.assertEqual(run("result", f"--log={temporary / 'log'}", *ended)[:2], (1, text))
        # Without $RUNNER_TEMP the log is in the current folder.
        self.assertEqual(run("result", "--log=log", *ended, folder="")[:2], (1, text))
        for log, folder in ((temporary / "../log", temporary), ("log", temporary), (temporary / "log", "")):
            with self.subTest(log=log, folder=folder):
                status, written, printed = run("result", f"--log={log}", *ended, folder=folder)
                self.assertEqual((status, written), (1, ""))
                self.assertIn("--log takes a file in $RUNNER_TEMP", printed)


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

    def run_step(self, source, cwd=None, **env):
        """(exit status, the calls of the programs, the outputs) of a step's commands, in `cwd` or a folder without files of the
        repository."""
        calls, outputs = self.folder / "calls", self.folder / "outputs"
        calls.write_text("")
        outputs.write_text("")
        env = {"CALLS": calls.as_posix(), "GITHUB_OUTPUT": outputs.as_posix(), "RUNNER_TEMP": self.folder.as_posix(),
               "GITHUB_REPOSITORY": "o/r", "GITHUB_SERVER_URL": "https://github.com", "GITHUB_RUN_ID": "7", "HEAD_SHA": HEAD} | env
        done = subprocess.run([BASH, "-euo", "pipefail", "-c", source], cwd=cwd or self.folder, stdin=subprocess.DEVNULL,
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

    def run_tests(self, cargo, minutes="50", **env):
        """`run_step` of the Test step, with the commands `cargo` as cargo. The step that merges the head copies the scripts that
        it runs to RUNNER_TEMP."""
        self.program("python3", "")
        merge = block(WORKFLOW, "      - name: Merge the head with the selected base\n", "run")
        self.assertEqual(self.run_step(merge, cwd=ROOT, BRANCH="main", BASE="")[0], 0)
        python = f'"{Path(sys.executable).as_posix()}" "$@"'
        if os.name == "nt":
            # A Python program does not start these programs there, since they have no file extension. The shell does.
            python = f'if [[ "$2" == */early-tests.py ]]; then shift 2; "$@"; else {python}; fi'
        self.program("python3", python)
        self.program("cargo", cargo)
        env = {"MINUTES": minutes, "PACKAGES": "craft-a craft-b", "CRATES": "2", "LEFT": "0", "NOTE": ""} | env
        return self.run_step(block(WORKFLOW, "      - name: Test\n", "run"), **env)

    def test_the_tests_run_for_the_selected_crates_and_give_the_text(self):
        # In place of `timeout`: it only runs the command after its options and the seconds.
        self.program("timeout", 'while [[ "$1" == -* ]]; do shift; done; shift; "$@"')
        cargo = f'if [[ "$*" == *--no-run* ]]; then exit "$BUILT"; fi\nprintf "%s\\n" "$LOG" >&2\n{WRITE_REPORT}exit "$STATUS"'
        nextest = ("cargo nextest run -p craft-a -p craft-b --tests --all-features --locked --profile ci "
                   "--config .config/cargo-dev.toml --config .config/cargo-ci.toml")
        build, run = f"{nextest} --no-run", f"{nextest} --no-fail-fast --no-tests=warn"
        code, calls, outputs = self.run_tests(cargo, LOG=FAILED, BUILT="0", STATUS="100")
        self.assertEqual((code, outputs), (1, "text=2 failed: turns::a_turn, turns::stops; 1 passed in 2 crates\n"))
        # early-tests.py starts the tests. It adds its settings for nextest to their command.
        self.assertTrue(calls[2].startswith(f"python3 -I {self.folder.as_posix()}/early-tests.py timeout --foreground "), calls[2])
        calls = [re.sub(r" --tool-config-file craft-early-tests:\S+", "", call) for call in calls]
        self.assertEqual((calls[1], calls[4]), (build, run))
        # The build is stopped with all it started, the tests through nextest alone, and both by the same time.
        limits = [re.fullmatch(rf"timeout (.*--kill-after=60) (\d+) {re.escape(command)}", call)
                  for command, call in ((build, calls[0]), (run, calls[3]))]
        self.assertEqual([limit[1] for limit in limits], ["--kill-after=60", "--foreground --kill-after=60"])
        first, second = (int(limit[2]) for limit in limits)
        self.assertTrue(1 < second <= first <= 50 * 60, (first, second))
        passed = "     Summary [   0.450s] 3 tests run: 3 passed, 38 skipped"
        code, _, outputs = self.run_tests(cargo, LOG=passed, BUILT="0", STATUS="0", REPORT="<testsuites/>")
        self.assertEqual((code, outputs), (0, "text=3 passed in 2 crates\n"))
        # Without a build no test runs. `timeout` would take 0 seconds as no limit.
        code, calls, outputs = self.run_tests(cargo, minutes="0", LOG=passed, BUILT="101", STATUS="0")
        self.assertEqual((code, calls[:2], len(calls)), (1, [f"timeout --kill-after=60 1 {build}", build], 3))
        self.assertEqual(outputs, "text=The test run stopped with exit status 101 and no result\n")

    @unittest.skipIf(os.name == "nt", "early-tests.py starts these programs, which have no file extension")
    def test_a_test_that_misses_what_the_job_provides_fails_the_run(self):
        self.program("timeout", 'while [[ "$1" == -* ]]; do shift; done; shift; "$@"')
        cargo = f'if [[ "$*" == *--no-run* ]]; then exit 0; fi\nprintf "%s\\n" "$LOG" >&2\n{WRITE_REPORT}'
        given = {"LOG": "     Summary [   0.450s] 3 tests run: 3 passed, 38 skipped", "REPORT": SKIPPING, "GITHUB_ACTIONS": "true"}
        code, _, outputs = self.run_tests(cargo, CRAFT_FONTS_DIR="", **given)
        self.assertEqual((code, outputs), (0, "text=3 passed in 2 crates; 1 test skipped something\n"))
        code, _, outputs = self.run_tests(cargo, CRAFT_FONTS_DIR="/given", **given)
        self.assertEqual((code, outputs), (1, f"text=The test run failed: {MISSED}\n"))

    # The real `timeout` ends at a SIGALRM to itself, which the program in place of cargo sends when it is ready.
    @unittest.skipUnless(sys.platform == "linux", "needs GNU timeout and process groups")
    def test_the_tests_stop_at_the_limit_and_their_last_lines_count(self):
        cargo = f"""if [[ "$*" == *--no-run* ]]; then exit 0; fi
{WRITE_REPORT}
trap 'printf "%s" "$LOG" >&2; exit 100' TERM
kill -ALRM "$PPID"
while :; do :; done"""
        code, _, outputs = self.run_tests(cargo, LOG=STOPPED, REPORT=SKIPPING, CRAFT_FONTS_DIR="")
        self.assertEqual((code, outputs), (0, f"text={UNFINISHED}; 1 test skipped something\n"))

    @unittest.skipUnless(sys.platform == "linux", "needs GNU timeout and process groups")
    def test_a_build_stops_at_the_limit_with_the_programs_it_started(self):
        cargo = """printf "%s" "$LOG" >&2
(trap 'echo "compiler ended" >> "$CALLS"; exit' TERM; kill -ALRM "$PPID"; sleep 30 & wait) &
wait"""
        code, calls, outputs = self.run_tests(cargo, LOG=BUILDING)
        self.assertEqual((code, outputs), (0, f"text={BUILD_UNFINISHED}\n"))
        self.assertEqual((len(calls), calls[1]), (3, "compiler ended"))

    def test_the_limit_of_the_step_leaves_the_job_time_for_the_setup_and_the_result(self):
        limit, job = int(value(WORKFLOW, "      - name: Test\n", "MINUTES")), int(value(WORKFLOW, "  test:\n", "timeout-minutes"))
        # The setup takes up to 3 minutes, and a command that ignores the first signal ends a minute after it.
        self.assertGreaterEqual(job - limit, 10)
        self.assertIn(f"not finished after {limit} minutes", (ROOT / "docs/development.md").read_text(encoding="utf-8"))

    def test_the_lint_runs_every_command_and_fails_when_one_does(self):
        source = block(WORKFLOW, "  lint:\n", "lint-command")
        (self.folder / "scripts").mkdir()
        names = re.findall(r"^ *python3 scripts/test-([\w-]+)\.py$", WORKSPACE, re.M)
        self.assertGreater(len(names), 8)
        for name in names:
            (self.folder / f"scripts/test-{name}.py").touch()
        self.program("git", "exit 0")
        self.program("python3", 'case "$*" in *lint-packages*) echo "$SELECTED" ;; *lint-systems*) echo "$SYSTEMS" ;; '
                                '*"$BROKEN"*) exit 1 ;; esac')
        self.program("cargo", 'case "$*" in *"$BROKEN"*) exit 1 ;; esac')
        given = {"GITHUB_SHA": HEAD, "TEST_LINT_BASE": "b" * 40, "SYSTEMS": ""}
        checks = [f"python3 scripts/test-{name}.py" for name in names]
        checks += ["cargo run --locked -q -p craft-design-lint -- time-bounds", "cargo fmt --check",
                   "cargo test --locked -q -p craft --tests -- integration::features integration::lints",
                   "cargo test --locked -q -p craft-design-lint --test workspace -- "
                   "mapped_crates_have_no_findings ci_reads_cover_the_checked_paths"]
        clippy = [f"python3 scripts/ci-deny-warnings.py cargo clippy -p craft-a --all-targets {features}--locked -- -D warnings"
                  for features in ("", "--all-features ")]
        systems = f"python3 -I {self.folder.as_posix()}/pr-tests.py lint-systems --compare {'b' * 40}"
        code, calls, _ = self.run_step(source, SELECTED="-p craft-a", BROKEN="no such command", **given)
        self.assertEqual((code, calls[3:]), (0, [*checks, *clippy, systems]))
        code, calls, _ = self.run_step(source, SELECTED="-p craft-a", BROKEN="test-workspace-tests", **given)
        self.assertEqual((code, calls[3:]), (1, [*checks, *clippy, systems]))
        code, calls, _ = self.run_step(source, SELECTED="", BROKEN="no such command", **given)
        self.assertEqual((code, calls[3:]), (0, [*checks, systems]))
        # The tests that read every crate run whichever crate changed, and each fails the check.
        for broken in ("integration::features", "mapped_crates_have_no_findings"):
            with self.subTest(broken):
                code, calls, _ = self.run_step(source, SELECTED="-p craft-a", BROKEN=broken, **given)
                self.assertEqual((code, calls[3:]), (1, [*checks, *clippy, systems]))
        # The commands for the other systems all run too, also after the first of them fails.
        given["SYSTEMS"] = "clippy -p craft-a --target one -- -D warnings\ncheck -p craft-a --target two"
        others = [f"python3 scripts/ci-deny-warnings.py cargo {line}" for line in given["SYSTEMS"].splitlines()]
        for broken, status in (("no such command", 0), ("--target one", 1), ("--target two", 1)):
            with self.subTest(broken):
                code, calls, _ = self.run_step(source, SELECTED="-p craft-a", BROKEN=broken, **given)
                self.assertEqual((code, calls[3:]), (status, [*checks, *clippy, systems, *others]))

    def test_the_tests_that_read_every_crate_exist(self):
        source = block(WORKFLOW, "  lint:\n", "lint-command")
        named, = re.findall(r"--test workspace -- \\\n *(.+) \|\| failed=1$", source, re.M)
        tests = (ROOT / "crates/design-lint/tests/workspace.rs").read_text(encoding="utf-8")
        for name in named.split():
            self.assertRegex(tests, rf"#\[test\]\nfn {name}\(")
        named, = re.findall(r"-p craft --tests -- (.+) \|\| failed=1$", source, re.M)
        tests = (ROOT / "crates/craft/tests/main.rs").read_text(encoding="utf-8")
        for name in named.split():
            self.assertRegex(tests, rf"(?m)^mod {name.removeprefix('integration::')};$")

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
        # The entry's name has the hash that the script gives workspace.yml. In an assignment a failure stops the step.
        script = (ROOT / "scripts/ci-workspace-tests.sh").read_text(encoding="utf-8")
        command, = re.findall(r"^  profile\)\n    (.+)\n    ;;$", script, re.M)
        self.assertIn(f'          set -euo pipefail\n          profile=$({command})\n          echo "version=v2-$profile" >> "$GITHUB_OUTPUT"\n',
                      WORKFLOW)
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
