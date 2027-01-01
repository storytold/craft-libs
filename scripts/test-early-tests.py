#!/usr/bin/env python3
"""Exercise scripts/early-tests.py with a program in place of cargo that writes nextest's report, and check that the
workflows run their tests through it."""
import importlib.util
import os
import re
import signal
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr

ROOT = Path(__file__).resolve().parent.parent


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), ROOT / f"scripts/{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


early = load("early-tests")
VARIABLES = [variable for variable, _, _ in early.PROVIDED]
# In place of cargo: prints its subcommand, writes $REPORT to the file that the settings name, as nextest does, and exits
# with $STATUS. With $INTERRUPT it first waits for an interrupt, and with $SIGNAL it ends itself with that signal. With $MOVED
# it moves the folder of the report there and leaves a link, which Python does not delete as a folder.
CARGO = """#!/usr/bin/env python3
import os, signal, sys, tomllib
print("cargo", *sys.argv[1:3], flush=True)
if os.environ.get("INTERRUPT"):
    try:
        print("ready", flush=True)
        signal.pause()
    except KeyboardInterrupt:
        pass
if number := os.environ.get("SIGNAL"):
    os.kill(os.getpid(), int(number))
if "--tool-config-file" in sys.argv:
    tool, _, settings = sys.argv[sys.argv.index("--tool-config-file") + 1].partition(":")
    with open(settings, "rb") as file:
        junit = tomllib.load(file)["profile"]["default"]["junit"]
    assert (tool, junit["store-success-output"], junit["store-failure-output"]) == ("craft-early-tests", True, False)
    if report := os.environ.get("REPORT"):
        with open(junit["path"], "w", encoding="utf-8") as file:
            file.write(report)
    if moved := os.environ.get("MOVED"):
        folder = os.path.dirname(junit["path"])
        os.rename(folder, moved)
        os.symlink(moved, folder)
sys.exit(int(os.environ.get("STATUS", "0")))
"""
RAN = "cargo nextest run"
FONTS = "SKIPPED: craft-fonts faces unavailable (build with CRAFT_FONTS_DIR)"
# What an Ubuntu package provides for the tests: the variable with which a test that misses it fails, and the jobs that run
# such tests.
EVERY_CRATE = {"full-validation native", "library-stage group", "nightly full", "pr-tests test", "workspace native"}
PROGRAMS = {
    "qpdf": ("CRAFT_PDF_ORACLES_REQUIRED", {*EVERY_CRATE, "full-validation pdf-contracts"}),
    "mesa-vulkan-drivers": ("CRAFT_REQUIRE_FILTER_GPU", EVERY_CRATE),
    "ffmpeg": ("CRAFT_MEDIA_REQUIRE_ORACLES", {"audio test", "media test", "video test"}),
}


def case(name, out="", err="", inside="", binary="craft-a::it"):
    """One test of a report with what it printed. `inside` holds the elements before that, such as a failure."""
    return (f'<testcase name={quoteattr(name)} classname={quoteattr(binary)} time="0.004">{inside}'
            f"<system-out>{escape(out)}</system-out><system-err>{escape(err)}</system-err></testcase>")


def report(*cases):
    return ('<?xml version="1.0" encoding="UTF-8"?>\n<testsuites name="nextest-run"><testsuite name="craft-a::it">\n'
            + "\n".join(cases) + "\n</testsuite></testsuites>\n")


class Lines(unittest.TestCase):
    def test_the_forms_in_which_a_test_says_that_it_skips_something(self):
        for line in (
            FONTS,
            "SKIPPED (oracle): ffmpeg is not installed",
            "skipped: 600 MiB of data is past the limit",
            "skipping: oracle `qpdf` is not on PATH",
            "skipped the link case: a link needs a privilege here",
            "skipped 000-base.aep",
            "Skipping a.mkv: ffmpeg has no encoder for it",
            "ffmpeg not found; skipping",
            "lame not installed, skipped",
            "the read-only file is skipped",
            "mac_screens: skipped, no display",
            "SKIP: no test vectors",
            "SKIP manifest symlink fixture",
            "test links::follow ... SKIPPED: no links here",
            'F02: text "HHH" skipped (CRAFT_PDF_TEST_FONT_DIR not set)',
        ):
            with self.subTest(line):
                self.assertTrue(early.says_skip(line))

    def test_a_name_and_a_count_are_no_skip(self):
        for line in (
            "test rows::a_skipped_row_stays ... ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 41 filtered out; finished in 0.00s",
            "12 passed, 3 skipped",
            "5 ok, 3 encrypted (skipped), 0 failures",
            "Skipped 3 modules",
            '{"skipped": 3}',
            "--skip requires a test name",
            "craft-fonts faces unavailable (build with CRAFT_FONTS_DIR), and CRAFT_FONTS_REQUIRED=1 forbids skipping this test",
            "",
        ):
            with self.subTest(line):
                self.assertFalse(early.says_skip(line))


class Script(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.cargo = self.folder / "cargo"
        self.cargo.write_text(CARGO, encoding="utf-8", newline="\n")
        self.cargo.chmod(0o755)

    def environment(self, text, **env):
        """The environment of a run whose report is `text`. An empty `text` stands for no report."""
        kept = {name: value for name, value in os.environ.items() if name not in (*VARIABLES, "GITHUB_ACTIONS")}
        return kept | {"REPORT": text} | env

    def script(self, *cases, text=None, options=("-I",), **env):
        """(exit status, printed lines) of the script for a run whose report has `cases`, or is `text`. Python ignores its own
        variables with `-I`."""
        text = report(*cases) if text is None else text
        command = [sys.executable, *options, ROOT / "scripts/early-tests.py", sys.executable, self.cargo, "nextest", "run"]
        done = subprocess.run(command, env=self.environment(text, **env), stdin=subprocess.DEVNULL, capture_output=True,
                              encoding="utf-8")
        self.assertEqual(done.stderr, "")
        return done.returncode, done.stdout.splitlines()

    def test_the_tests_that_skip_something_are_listed_with_what_they_say(self):
        cases = [
            case("rows::all", out="running 1 test\ntest rows::all ... ok\n"),
            case("links::follow", err="made a folder\nskipped the link case: no links here\n"),
            case("mp3::decode", out="ffmpeg not found; skipping\n", binary="craft-audio"),
            case("aep::pairs", out="skipped a.aep\nskipped b.aep\nskipped a.aep\n", err="skipped c.aep\n"),
            # Its output is in nextest's own list of the failures.
            case("turns::right", err="SKIPPED: no display\n", inside='<failure type="test failure">left != right</failure>'),
            case("turns::again", err="SKIPPED: no display\n", inside='<flakyFailure type="test failure">once</flakyFailure>'),
        ]
        listed = [
            "  craft-a::it aep::pairs: skipped a.aep (and 2 other lines)",
            "  craft-a::it links::follow: skipped the link case: no links here",
            "  craft-a::it turns::again: SKIPPED: no display",
            "  craft-audio mp3::decode: ffmpeg not found; skipping",
        ]
        self.assertEqual(self.script(*cases), (0, [RAN, f"{early.HEAD} 4 of 6", *listed]))
        self.assertEqual(self.script(*cases, GITHUB_ACTIONS="true"),
                         (0, [RAN, f"::group::{early.HEAD} 4 of 6", *listed, "::endgroup::"]))
        for env in ({}, {"GITHUB_ACTIONS": "true"}):
            self.assertEqual(self.script(*cases[:1], **env), (0, [RAN, f"{early.HEAD} none of 1"]))

    def test_the_exit_status_of_the_command_stays_and_the_list_follows_a_failure(self):
        listed = [f"{early.HEAD} 1 of 1", "  craft-a::it a: SKIPPED: no display"]
        for status in (0, 100):
            self.assertEqual(self.script(case("a", err="SKIPPED: no display"), STATUS=str(status)), (status, [RAN, *listed]))
        # A run without tests.
        self.assertEqual(self.script(), (0, [RAN, f"{early.HEAD} none of 0"]))

    def test_a_run_without_a_report_keeps_its_status_or_fails_when_it_passed(self):
        """A failed build leaves no report. A run that passed leaves one, unless its settings name another file."""
        text = "nextest wrote no report of its tests, so the ones that skip something are not listed."
        for status, env, result, start in ((101, {}, 101, ""), (101, {"GITHUB_ACTIONS": "true"}, 101, ""),
                                           (0, {}, 1, "error: "), (0, {"GITHUB_ACTIONS": "true"}, 1, "::error::")):
            with self.subTest(status=status, **env):
                self.assertEqual(self.script(text="", STATUS=str(status), **env), (result, [RAN, start + text]))

    def test_a_test_that_misses_what_the_job_provides_fails_the_run(self):
        says = {
            "CRAFT_FONTS_DIR": FONTS,
            "CRAFT_I18N_DIR": "skipped: built without craft-i18n",
            "CRAFT_PSD_CORPUS": "skipping: corpus/psd-tools is empty",
            "CRAFT_PDF_TEST_FONT_DIR": "skipped: no Inter-Regular.ttf in /tmp/craft-pdf-test-fonts",
        }
        self.assertEqual(list(says), VARIABLES)
        for variable, what, _ in early.PROVIDED:
            cases = [case("a", err=f"SKIPPED: no display\n{says[variable]}\n"), case("b", err="SKIPPED: no display")]
            listed = [RAN, f"{early.HEAD} 2 of 2", f"  craft-a::it a: {says[variable]} (and 1 other line)",
                      "  craft-a::it b: SKIPPED: no display"]
            error = f"1 test misses {what}, which this job provides ({variable}): craft-a::it a"
            with self.subTest(variable):
                self.assertEqual(self.script(*cases, **{variable: "/given"}), (1, [*listed, f"error: {error}"]))
                self.assertEqual(self.script(*cases, STATUS="100", **{variable: "/given"})[0], 100)
                # A job that does not provide it, or provides something else, only lists the test.
                others = {other: "/given" for other in VARIABLES if other != variable}
                self.assertEqual(self.script(*cases, **{variable: ""} | others), (0, listed))
        status, printed = self.script(*(case(f"t{at:02}", err=FONTS) for at in range(12)), CRAFT_FONTS_DIR="/a", GITHUB_ACTIONS="true")
        self.assertEqual((status, printed[-1]), (1, "::error::12 tests miss the craft-fonts faces, which this job provides (CRAFT_FONTS_DIR): "
                                                 + ", ".join(f"craft-a::it t{at:02}" for at in range(10)) + " and 2 more"))

    def test_what_a_test_prints_starts_no_command_in_the_log(self):
        cases = [case("a", out="::error:: skipped\n##[error] skipped\r::stop-commands::x skipped\n"),
                 case("b ##[error]100%0A", err="SKIPPED: \u202ecraft-fonts\n"), case("c", err="skipped: " + "x" * 1000)]
        self.assertEqual(self.script(*cases, CRAFT_FONTS_DIR="/given", GITHUB_ACTIONS="true"), (1, [
            RAN,
            f"::group::{early.HEAD} 3 of 3",
            "  craft-a::it a: ::error:: skipped (and 2 other lines)",
            "  craft-a::it b # #[error]100%0A: SKIPPED: ?craft-fonts",
            "  craft-a::it c: skipped: " + "x" * 288 + "...",
            "::endgroup::",
            "::error::1 test misses the craft-fonts faces, which this job provides (CRAFT_FONTS_DIR): craft-a::it b # #[error]100%250A",
        ]))

    def test_a_report_that_cannot_be_read_fails_the_run(self):
        whole = report(case("a"))
        entity = whole.replace("<testsuites ", '<!DOCTYPE testsuites [<!ENTITY a "skipped">]><testsuites ', 1)
        for text, reason in ((entity, "document type"), (whole[:-20], "no complete XML"), ("no report", "no complete XML")):
            for status, expected in ((0, 1), (100, 100)):
                with self.subTest(reason, status=status):
                    code, printed = self.script(text=text, STATUS=str(status))
                    self.assertEqual((code, printed[0], len(printed)), (expected, RAN, 2))
                    self.assertRegex(printed[1], f"^error: The tests that skip something are not listed.*{reason}")
        file = self.folder / "junit.xml"
        file.write_text(whole, encoding="utf-8")
        size = file.stat().st_size
        self.assertEqual(early.read(file, limit=size).ran, 1)
        with self.assertRaisesRegex(early.Unreadable, f"{size} bytes, over the limit of {size - 1}"):
            early.read(file, limit=size - 1)

    def test_the_two_characters_that_xml_does_not_allow_are_read(self):
        """nextest removes the control characters from what a test prints, and keeps these two."""
        cases = [case("a", out="drew \uffff\n"), case("b", err="SKIPPED: \ufffeno \ufffd display\uffff\n")]
        self.assertEqual(self.script(*cases), (0, [RAN, f"{early.HEAD} 1 of 2", "  craft-a::it b: SKIPPED: ?no \ufffd display?"]))

    def test_the_list_is_utf_8_whatever_the_encoding_of_the_output_is(self):
        """On Windows that is a code page, which lacks most letters."""
        said = "SKIPPED: no font for \u4e2d\u6587"
        self.assertEqual(self.script(case("a", err=said), options=(), PYTHONIOENCODING="ascii"),
                         (0, [RAN, f"{early.HEAD} 1 of 1", f"  craft-a::it a: {said}"]))

    @unittest.skipIf(os.name == "nt", "a program cannot end itself with a signal there")
    def test_a_command_that_a_signal_ends_gives_the_status_that_a_shell_gives(self):
        status, printed = self.script(text="", SIGNAL=str(int(signal.SIGTERM)))
        self.assertEqual((status, printed[0]), (143, RAN))

    @unittest.skipIf(os.name == "nt", "a link needs a privilege there")
    def test_a_folder_that_cannot_be_deleted_does_not_fail_the_run(self):
        """On Windows a program that a test left running can have a file of the folder open."""
        folder = self.folder / "reports"
        folder.mkdir()
        self.assertEqual(self.script(case("a"), TMPDIR=str(folder), MOVED=str(self.folder / "moved")),
                         (0, [RAN, f"{early.HEAD} none of 1"]))
        self.assertEqual([entry.is_symlink() for entry in folder.iterdir()], [True])

    def test_a_command_without_nextest_run_is_refused(self):
        for command in ([], ["cargo", "test"], ["cargo", "nextest", "archive"], ["cargo", "run", "nextest"]):
            done = subprocess.run([sys.executable, ROOT / "scripts/early-tests.py", *command], capture_output=True, encoding="utf-8")
            with self.subTest(command):
                self.assertEqual((done.returncode, done.stdout), (2, ""))
                self.assertIn("expected a command with `nextest run`", done.stderr)

    @unittest.skipIf(os.name == "nt", "sends a signal to a process group")
    def test_an_interrupt_ends_the_run_and_not_the_list(self):
        env = self.environment(report(case("a", err="SKIPPED: no display")), INTERRUPT="1", STATUS="130")
        with subprocess.Popen([sys.executable, ROOT / "scripts/early-tests.py", sys.executable, self.cargo, "nextest", "run"],
                              env=env, start_new_session=True, stdout=subprocess.PIPE, encoding="utf-8") as process:
            self.assertEqual([process.stdout.readline(), process.stdout.readline()], [f"{RAN}\n", "ready\n"])
            os.killpg(process.pid, signal.SIGINT)
            self.assertEqual(process.stdout.read(), f"{early.HEAD} 1 of 1\n  craft-a::it a: SKIPPED: no display\n")
        self.assertEqual(process.returncode, 130)

    @unittest.skipIf(os.name == "nt", "runs programs without a file extension")
    def test_the_gate_lists_the_tests_of_each_run(self):
        """The `run` step of the Workspace gate has four runs of nextest and one of the doctests, whose output is not read."""
        (self.folder / "python").symlink_to(sys.executable)
        path = f"{self.folder}{os.pathsep}{os.environ['PATH']}"
        text = report(case("a", err=FONTS))
        listed = [RAN, f"{early.HEAD} 1 of 1", f"  craft-a::it a: {FONTS}"]
        error = "error: 1 test misses the craft-fonts faces, which this job provides (CRAFT_FONTS_DIR): craft-a::it a"
        # With CRAFT_CACHE_UNITS the step reads what cargo prints.
        for units in ("", str(self.folder / "units.jsonl")):
            for env, status, expected in (({}, 0, [*listed * 2, "cargo test --workspace", *listed * 2]),
                                          ({"CRAFT_FONTS_DIR": "/given"}, 1, [*listed, error])):
                with self.subTest(units=units, **env):
                    env = self.environment(text, PATH=path, CRAFT_TESTS="all", CRAFT_IMAGE_CODECS="true", CRAFT_CACHE_UNITS=units, **env)
                    done = subprocess.run(["bash", "scripts/ci-workspace-tests.sh", "run"], cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                                          capture_output=True, encoding="utf-8")
                    self.assertEqual((done.returncode, done.stdout.splitlines()), (status, expected), done.stderr)


class Repository(unittest.TestCase):
    def test_the_inputs_are_those_that_the_setup_provides(self):
        setup = (ROOT / "scripts/ci-test-inputs.sh").read_text(encoding="utf-8")
        exported = re.findall(r"^printf '(\w+)=", setup, re.M)
        self.assertEqual(VARIABLES, ["CRAFT_FONTS_DIR", "CRAFT_I18N_DIR", *exported])
        words = {variable: words for variable, _, words in early.PROVIDED}
        corpora = re.search(r"cargo xtask corpus (--[\w-]+(?: --[\w-]+)*)\)", setup)[1].split()
        for corpus in corpora:
            self.assertRegex(f"skipped: corpus/{corpus[2:]} is empty", words["CRAFT_PSD_CORPUS"])
        fonts = re.search(r'"\$RUNNER_TEMP/([\w-]+)" >> "\$GITHUB_ENV"', setup)[1]
        self.assertRegex(f"skipped: no font in /tmp/{fonts}", words["CRAFT_PDF_TEST_FONT_DIR"])
        # What craft-testkit prints for a test that needs the faces.
        self.assertIn(FONTS.removeprefix("SKIPPED: "), (ROOT / "crates/testkit/src/skip.rs").read_text(encoding="utf-8"))

    def test_no_profile_has_a_report_of_its_own(self):
        """nextest would write it in place of the one that the script reads."""
        profiles = tomllib.loads((ROOT / ".config/nextest.toml").read_text(encoding="utf-8"))["profile"]
        self.assertEqual([name for name, profile in profiles.items() if "junit" in profile], [])

    def test_every_nextest_run_of_the_workflows_lists_its_tests(self):
        reader = load("test-workflow-profiles")
        found = {}
        for path in [*(ROOT / ".github/workflows").glob("*.y*ml"), *(ROOT / "scripts").glob("*.sh")]:
            text = path.read_text(encoding="utf-8")
            lines = reader.shell_lines(text.splitlines(), 1) if path.suffix == ".sh" else reader.workflow_lines(text)
            for number, line in lines:
                for words in reader.simple_commands(line):
                    if "nextest" in words and {"run", "r"}.intersection(words[words.index("nextest"):]):
                        found[f"{path.name}:{number}"] = any(word.endswith("early-tests.py") for word in words)
        self.assertTrue(any(found.values()))
        # pr-tests.yml builds with the same command first, without the script. scripts/test-pr-tests.py runs that step.
        self.assertEqual([place for place, through in found.items() if not through and not place.startswith("pr-tests.yml:")], [])

    def test_a_job_that_installs_a_program_for_its_tests_requires_it(self):
        """Without the variable a test that misses the program passes. Without the package every such test fails."""
        reader, found = load("test-workflow-limits"), {package: set() for package in PROGRAMS}
        for path in sorted((ROOT / ".github/workflows").glob("*.y*ml")):
            for _, lines, shared in reader.jobs(path.read_text(encoding="utf-8")):
                if shared in reader.SEEDS.RUNS_NONE:
                    continue
                job = f"{path.stem} {lines[0].strip(' :')}"
                # A text in quotes has `\n` between its lines.
                text = "\n".join(line for line in lines if not line.lstrip().startswith("#")).replace("\\n", "\n")
                installed = " ".join(re.findall(r"^ *packages: (.*)", text, re.M)).split()
                # `linux-env` is for every step of the job, and the `env` of a step for the tests that this step runs.
                steps = [step for step in re.split(r"^      - ", text, flags=re.M)
                         if "linux-env:" in step or re.search(r"\bcargo (?:test|nextest run)\b(?!.*--no-run)", step)]
                for package, (variable, _) in PROGRAMS.items():
                    required = any(re.search(rf"\b{variable}(?:=|: [\"']?)1\b", step) for step in steps)
                    with self.subTest(job, package=package, variable=variable):
                        self.assertEqual(package in installed, required)
                    if required:
                        found[package].add(job)
        for package, (_, jobs) in PROGRAMS.items():
            with self.subTest(package):
                self.assertLessEqual(jobs, found[package])


if __name__ == "__main__":
    unittest.main()
