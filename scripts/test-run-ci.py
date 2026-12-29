#!/usr/bin/env python3
"""Check when a pull request's builds and tests start (docs/development.md, "When CI runs").

The first class reads the workflows: each one with a `pull_request` trigger either is on the list of
short checks or waits for run-ci.yml, with the same condition on every job, and run-ci.yml calls it.
The others test scripts/run-ci.py, with stand-ins for GitHub's answers and the changed files.
"""
import contextlib
import copy
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parent / "run-ci.py"
spec = importlib.util.spec_from_file_location("run_ci", SCRIPT)
run_ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(run_ci)

CALLER = "run-ci.yml"
OWNER = "github.event.pull_request.head.repo.owner.login"
# A called workflow has its caller's name in `github.workflow`.
STARTED = f"github.workflow == 'Run CI' || {OWNER} != 'dotCooCoo'"
PUSH_LINT = f"github.workflow != 'Run CI' && {OWNER} == 'dotCooCoo'"
# When the `start` job of run-ci.yml runs.
START = f"""{OWNER} == 'dotCooCoo' && github.event.action == 'labeled' && contains(fromJSON('["run-ci","full-ci","full-validation"]'), github.event.label.name)"""
# The checks of a minute or two, which a push to any pull request starts under their own `paths`.
SHORT = {"advisories.yml", "house-rules.yml", "lockfile.yml"}
# Jobs that have another condition: the lint of a push, and a job that no pull request runs.
OTHER_JOBS = {
    ("workspace.yml", "push-lint"): PUSH_LINT,
    ("workspace.yml", "cache-prune"): "!cancelled() && github.event_name != 'pull_request' && github.ref == 'refs/heads/main'",
}


def condition(job):
    """A job's `if` on one line, without the `${{ }}` around it."""
    text = " ".join(str(job.get("if", "")).split())
    return text[3:-2].strip() if text.startswith("${{") and text.endswith("}}") else text


def problems(workflows):
    """What keeps `workflows` from the rules above, one line each."""
    found, waiting = [], []
    for name, workflow in workflows.items():
        events = run_ci.triggers(workflow)
        if "pull_request_target" in events:
            found.append(f"{name} runs with a token that can write on a pull request")
        if "pull_request" not in events or name in SHORT or name == CALLER:
            continue
        waiting.append(name)
        if "workflow_call" not in events:
            found.append(f"{name} has no `workflow_call` trigger")
        for job, body in workflow["jobs"].items():
            text, other = condition(body), OTHER_JOBS.get((name, job))
            waits = text == other if other else text == STARTED or text.startswith(f"({STARTED}) && ")
            # `a && b || c` would let `c` start the job alone.
            if waits and not other and has_top_level_or(text.removeprefix(STARTED).removeprefix(f"({STARTED})")):
                waits = False
            if not waits:
                found.append(f"{name}: the job `{job}` does not wait for {CALLER}")
    jobs = dict(workflows[CALLER]["jobs"])
    if condition(jobs.pop("start", {})) != START:
        found.append(f"{CALLER}: `start` has another condition")
    calls = {}
    for job, body in jobs.items():
        name = body.get("uses", "").removeprefix("./.github/workflows/")
        calls[name] = calls.get(name, 0) + 1
        if body.get("needs") != "start" or condition(body) != f"contains(fromJSON(needs.start.outputs.workflows || '[]'), '{name}')":
            found.append(f"{CALLER}: the job `{job}` does not wait for `start` to choose {name}")
    if calls != dict.fromkeys(waiting, 1):
        found.append(f"{CALLER} calls {sorted(calls)}, and these wait for it: {sorted(waiting)}")
    return found


def has_top_level_or(text):
    """Whether `text` has an `||` outside parentheses."""
    depth = 0
    for index, character in enumerate(text):
        depth += (character == "(") - (character == ")")
        if depth == 0 and text.startswith("||", index):
            return True
    return False


try:
    WORKFLOWS = run_ci.read_workflows()
except ImportError:
    if os.environ.get("GITHUB_ACTIONS") == "true":
        raise
    WORKFLOWS = None


@unittest.skipIf(WORKFLOWS is None, "PyYAML is not installed")
class WorkflowTests(unittest.TestCase):
    def test_every_workflow_waits_and_is_called(self):
        self.assertEqual(problems(WORKFLOWS), [])

    def test_a_workflow_that_does_not_wait_is_found(self):
        def without_condition(workflows):
            del workflows["audio.yml"]["jobs"]["test"]["if"]

        def alternative(workflows):
            workflows["audio.yml"]["jobs"]["test"]["if"] = f"({STARTED}) && always() || true"

        def without_call(workflows):
            del run_ci.triggers(workflows["audio.yml"])["workflow_call"]

        def new_workflow(workflows):
            workflows["new.yml"] = copy.deepcopy(workflows["audio.yml"])

        def not_called(workflows):
            del workflows[CALLER]["jobs"]["audio"]

        def wrong_choice(workflows):
            workflows[CALLER]["jobs"]["audio"]["if"] = workflows[CALLER]["jobs"]["video"]["if"]

        def every_owner(workflows):
            workflows[CALLER]["jobs"]["start"]["if"] = "github.event.label.name == 'run-ci'"

        def every_event(workflows):
            workflows[CALLER]["jobs"]["start"]["if"] = START.replace("github.event.action == 'labeled' && ", "")

        def write_token(workflows):
            run_ci.triggers(workflows["nightly.yml"])["pull_request_target"] = None

        for change in (without_condition, alternative, without_call, new_workflow, not_called, wrong_choice, every_owner, every_event, write_token):
            with self.subTest(change.__name__):
                workflows = copy.deepcopy(WORKFLOWS)
                change(workflows)
                self.assertEqual(len(problems(workflows)), 1, problems(workflows))

    def test_the_caller_has_the_name_the_conditions_read(self):
        self.assertEqual(WORKFLOWS[CALLER]["name"], "Run CI")
        self.assertEqual([name for name, workflow in WORKFLOWS.items() if workflow.get("name") == "Run CI"], [CALLER])

    def test_a_push_cancels_the_run_that_starts_tests(self):
        # A push cancels a run that is still choosing workflows. An unrelated label cancels nothing.
        workflow = WORKFLOWS[CALLER]
        self.assertEqual(run_ci.triggers(workflow)["pull_request"]["types"], ["synchronize", "labeled"])
        concurrency = workflow["concurrency"]
        self.assertEqual(
            concurrency["group"],
            "run-ci-${{ github.event.label.name == 'full-validation' && 'full-validation' || "
            "(github.event.action == 'synchronize' || contains(fromJSON('[\"run-ci\",\"full-ci\"]'), "
            "github.event.label.name)) && 'tests' || github.run_id }}-${{ github.ref }}",
        )
        self.assertIs(concurrency["cancel-in-progress"], True)

    def test_every_path_filter_is_supported(self):
        # `selected` reads every filter, also when no file changed. The one without a filter always runs.
        self.assertEqual(run_ci.selected(WORKFLOWS, []), ["workspace.yml"])

    def test_the_changed_files_choose_the_workflows(self):
        chosen = run_ci.selected(WORKFLOWS, ["crates/cms/src/lib.rs"])
        self.assertLessEqual({"cms.yml", "workspace.yml"}, set(chosen))
        self.assertTrue({"audio.yml", "full-validation.yml", "nightly.yml", "sonarcloud.yml", CALLER, *SHORT}.isdisjoint(chosen))
        self.assertEqual(run_ci.selected(WORKFLOWS, ["README.md"]), ["workspace.yml"])

    def test_sonarcloud_runs_once_a_day_and_finishes(self):
        workflow = WORKFLOWS["sonarcloud.yml"]
        events = run_ci.triggers(workflow)
        self.assertEqual(set(events), {"schedule", "workflow_dispatch"})
        crons = [entry["cron"] for entry in events["schedule"]]
        self.assertEqual(len(crons), 1, crons)
        self.assertRegex(crons[0], r"\A[0-5]?[0-9] (?:[01]?[0-9]|2[0-3]) \* \* \*\Z")
        # Without a group no run cancels a started run or replaces a waiting one.
        self.assertNotIn("concurrency", workflow)
        self.assertNotIn("concurrency", workflow["jobs"]["sonarcloud"])

    def test_the_skipped_run_of_a_label_does_not_cancel_the_called_one(self):
        # The label starts full-validation.yml itself, with its jobs skipped, beside the call from run-ci.yml.
        workflow = WORKFLOWS["full-validation.yml"]
        group = workflow["concurrency"]["group"]
        self.assertEqual(
            group,
            "full-validation-${{ github.event.action == 'labeled' && "
            f"(github.event.label.name != 'full-validation' || {PUSH_LINT}) && "
            "github.run_id || github.event.pull_request.number || github.run_id }}",
        )
        native = condition(workflow["jobs"]["native"])
        self.assertEqual(native, condition(workflow["jobs"]["pdf-contracts"]))
        self.assertIn("contains(github.event.pull_request.labels.*.name, 'full-validation')", native)


class PathTests(unittest.TestCase):
    def test_the_patterns_match_as_in_a_workflow(self):
        for pattern, file, expected in (
            ("crates/audio/**", "crates/audio/src/lib.rs", True),
            ("crates/audio/**", "crates/audio-extra/src/lib.rs", False),
            ("scripts/*fetch-pdf-test-fonts.py", "scripts/test-fetch-pdf-test-fonts.py", True),
            ("scripts/*fetch-pdf-test-fonts.py", "scripts/a/fetch-pdf-test-fonts.py", False),
            ("vendor/jxl-*/**", "vendor/jxl-frame/src/lib.rs", True),
            ("**/Cargo.toml", "Cargo.toml", True),
            ("**/Cargo.toml", "crates/a/Cargo.toml", True),
            ("Cargo.toml", "crates/a/Cargo.toml", False),
            ("Cargo.toml", "CargoXtoml", False),
        ):
            with self.subTest(pattern=pattern, file=file):
                self.assertEqual(run_ci.path_pattern(pattern).fullmatch(file) is not None, expected)

    def test_a_filter_that_is_not_supported_is_an_error(self):
        for pattern in ("!crates/a/**", "crates/[ab]/**", "a?", "a+", 1):
            with self.subTest(pattern), self.assertRaises(run_ci.ReadError):
                run_ci.path_pattern(pattern)
        for event in ({"paths-ignore": ["a"]}, {"branches": ["main"]}, {"paths": "crates/a/**"}, {"paths": None}, False, []):
            with self.subTest(event), self.assertRaises(run_ci.ReadError):
                run_ci.selected({"a.yml": {True: {"pull_request": event, "workflow_call": None}}}, ["b"])

    def test_the_triggers_can_have_a_quoted_key(self):
        events = {"pull_request": None, "workflow_call": None}
        for key in (True, "on"):
            self.assertEqual(run_ci.selected({"a.yml": {key: events}}, []), ["a.yml"])
            self.assertEqual(run_ci.triggers({key: "push"}), {"push": None})
            self.assertEqual(run_ci.triggers({key: ["push", "pull_request"]}), {"push": None, "pull_request": None})
        for workflow in ({}, {True: ["push", 1]}, {True: False}, None):
            with self.subTest(workflow), self.assertRaises(run_ci.ReadError):
                run_ci.triggers(workflow)

    def test_the_label_chooses_what_starts(self):
        def unread():
            raise AssertionError("full validation needs neither the files nor the workflows")

        workflows = {"a.yml": {True: {"pull_request": None, "workflow_call": None}}}
        for label in ("run-ci", "full-ci", "Run-CI"):
            self.assertEqual(run_ci.started(label, list, lambda: workflows), ["a.yml"])
        for label in ("full-validation", "Full-Validation"):
            self.assertEqual(run_ci.started(label, unread, unread), ["full-validation.yml"])
        with self.assertRaises(run_ci.ReadError):
            run_ci.started("dependencies", list, lambda: workflows)

    def test_a_file_name_that_is_not_utf_8_still_matches(self):
        files = run_ci.output_of([sys.executable, "-c", r"import sys; sys.stdout.buffer.write(b'crates/a/\xff.txt')"])
        self.assertTrue(run_ci.path_pattern("crates/a/**").fullmatch(files))

    def test_the_changed_files_come_from_the_merge_commit(self):
        def git(*arguments):
            subprocess.run(["git", "-C", folder, "-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false", *arguments], check=True, capture_output=True)

        with tempfile.TemporaryDirectory() as folder:
            git("init", "-b", "main")
            (Path(folder) / "old name").write_text("text\n")
            git("add", "-A")
            git("commit", "-m", "a")
            git("switch", "-c", "change")
            git("mv", "old name", "néw")
            git("commit", "-m", "b")
            git("switch", "main")
            (Path(folder) / "main only").write_text("text\n")
            git("add", "-A")
            git("commit", "-m", "c")
            git("merge", "--no-ff", "-m", "d", "change")
            with patch.object(run_ci, "ROOT", Path(folder)):
                self.assertEqual(sorted(run_ci.changed_files()), ["néw", "old name"])


def thread(link, resolved=False, outdated=False):
    """A review thread as GitHub's API gives it. Without a `link` it has no comment."""
    comments = [{"url": link}] if link else []
    return {"isResolved": resolved, "isOutdated": outdated, "comments": {"nodes": comments}}


def page(*threads, after=None, head="abc"):
    """GitHub's answer with one page of threads. `after` is the cursor of the next page, if there is one."""
    info = {"hasNextPage": after is not None, "endCursor": after}
    return {"data": {"repository": {"pullRequest": {"headRefOid": head, "reviewThreads": {"pageInfo": info, "nodes": list(threads)}}}}}


class ReviewThreadTests(unittest.TestCase):
    def check(self, pages, read_files=lambda: ["a.rs"]):
        """The exit code, the printed lines and the job output for `pages`, by the cursor they follow."""
        def read_page(repository, number, cursor):
            self.assertEqual((repository, number), ("owner/library", "7"))
            answer = pages[cursor]
            if isinstance(answer, Exception):
                raise answer
            return answer

        workflows = {"a.yml": {True: {"pull_request": {"paths": ["*.rs"]}, "workflow_call": None}}}
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder) / "output"
            output.touch()
            environment = {"REPOSITORY": "owner/library", "PULL_REQUEST": "7", "HEAD_SHA": "abc", "LABEL": "run-ci", "GITHUB_OUTPUT": str(output)}
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                code = run_ci.main(environment, read_page, read_files, lambda: workflows)
            return code, printed.getvalue().splitlines(), output.read_text()

    def test_the_tests_start_when_no_thread_is_open(self):
        for threads in ([], [thread("a", resolved=True), thread("b", resolved=True, outdated=True)]):
            code, _, output = self.check({None: page(*threads)})
            self.assertEqual((code, output), (0, 'workflows=["a.yml"]\n'))

    def test_an_open_thread_stops_them_and_is_linked(self):
        for open_thread in (thread("b"), thread("b", outdated=True)):
            code, lines, output = self.check({None: page(thread("a", resolved=True), open_thread)})
            self.assertEqual((code, output, lines[1:]), (1, "", ["b"]))
            self.assertTrue(lines[0].startswith("::error::1 review thread is unresolved"), lines)

    def test_every_page_is_read(self):
        pages = {None: page(thread("a", resolved=True), after="1"), "1": page(thread("b"), after="2"), "2": page(thread(None))}
        code, lines, output = self.check(pages)
        self.assertEqual((code, output, lines[1:]), (1, "", ["b", "(a thread without a comment)"]))

    def test_a_failed_read_starts_nothing(self):
        no_list = page()
        no_list["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"] = {}
        invalid_next_page = page(after="1")
        invalid_next_page["data"]["repository"]["pullRequest"]["reviewThreads"]["pageInfo"]["hasNextPage"] = "true"
        for name, pages in {
            "an error": {None: run_ci.ReadError("HTTP 502\nbad gateway")},
            "an error on the second page": {None: page(after="1"), "1": run_ci.ReadError("HTTP 502")},
            "a newer commit": {None: page(head="def")},
            "a newer commit on the second page": {None: page(after="1"), "1": page(head="def")},
            "no pull request": {None: {"data": {"repository": {"pullRequest": None}}}},
            "no cursor for the next page": {None: page(after="")},
            "the same page again": {None: page(after="1"), "1": page(after="1")},
            "a thread with no state": {None: page({"isResolved": None, "comments": {"nodes": []}})},
            "comments that are no list": {None: page({"isResolved": False, "comments": {"nodes": None}})},
            "threads that are no list": {None: no_list},
            "a cursor that is no text": {None: page(after=1)},
            "a next-page flag that is no boolean": {None: invalid_next_page, "1": page()},
        }.items():
            with self.subTest(name):
                code, lines, output = self.check(pages)
                self.assertEqual((code, output, len(lines)), (1, "", 1))
                self.assertTrue(lines[0].startswith("::error::"), lines)

        def no_files():
            raise run_ci.ReadError("no first parent")

        code, lines, output = self.check({None: page()}, no_files)
        self.assertEqual((code, output, len(lines)), (1, "", 1))

    def test_a_workflow_file_that_cannot_be_read_is_an_error(self):
        if WORKFLOWS is None:
            self.skipTest("PyYAML is not installed")
        for content in (b"on: [\n", b"name: \xff\n", None):
            with self.subTest(content), tempfile.TemporaryDirectory() as folder:
                file = Path(folder) / "a.yml"
                if content is None:
                    file.mkdir()
                else:
                    file.write_bytes(content)
                with self.assertRaises(run_ci.ReadError):
                    run_ci.read_workflows(Path(folder))

    def test_the_cli_answer_is_read_and_its_failures_are_errors(self):
        def run(**result):
            return patch.object(run_ci.subprocess, "run", **result)

        def ended(code, stdout="", stderr=""):
            return subprocess.CompletedProcess([], code, stdout, stderr)

        with run(return_value=ended(0, json.dumps(page()))) as gh:
            self.assertEqual(run_ci.github_page("owner/library", "7", None), page())
            self.assertFalse([word for word in gh.call_args.args[0] if word.startswith("cursor=")])
            run_ci.github_page("owner/library", "7", "abc")
            self.assertIn("cursor=abc", gh.call_args.args[0])
        for result in (
            {"return_value": ended(1, json.dumps(page()), "Bad credentials")},
            {"return_value": ended(0, "<html>")},
            {"side_effect": subprocess.TimeoutExpired("gh", 60)},
            {"side_effect": FileNotFoundError("gh")},
        ):
            with self.subTest(result), run(**result), self.assertRaises(run_ci.ReadError):
                run_ci.github_page("owner/library", "7", None)
        with run(return_value=ended(4)), self.assertRaisesRegex(run_ci.ReadError, "exit code 4"):
            run_ci.github_page("owner/library", "7", None)


if __name__ == "__main__":
    unittest.main()
