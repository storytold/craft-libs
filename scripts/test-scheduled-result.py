#!/usr/bin/env python3
"""Test scripts/scheduled-result.py, and that its job in workspace.yml and nightly.yml waits for every other job.

The answers of GitHub are stand-ins. The checks of the workflow need PyYAML, which GitHub's runners have.
"""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github/workflows"
spec = importlib.util.spec_from_file_location("scheduled_result", ROOT / "scripts/scheduled-result.py")
scheduled_result = importlib.util.module_from_spec(spec)
spec.loader.exec_module(scheduled_result)

try:
    import yaml
except ImportError:
    if os.environ.get("GITHUB_ACTIONS") == "true":
        raise
    yaml = None

JOB = "scheduled-result"
# The lint of a push to a pull request, which a scheduled run skips.
NOT_SCHEDULED = {"push-lint"}
TIMED_OUT = {"name": "Workspace / build (windows-latest)", "conclusion": "cancelled", "html_url": "https://example.com/1",
             "started_at": "2026-12-28T12:26:00Z", "completed_at": "2026-12-28T14:26:07Z"}


def run(needs, read=lambda environment: []):
    """The exit code and the output for the `needs` context with these results."""
    output = io.StringIO()
    environment = {"NEEDS": json.dumps({name: {"result": result, "outputs": {}} for name, result in needs.items()})}
    with contextlib.redirect_stdout(output):
        code = scheduled_result.main(environment, read)
    return code, output.getvalue()


class ResultTests(unittest.TestCase):
    def test_a_run_passes_only_when_every_job_did(self):
        self.assertEqual(run({"native": "success", "wasm": "success"}), (0, "All 2 jobs passed.\n"))
        for result in ("cancelled", "failure", "skipped"):
            with self.subTest(result=result):
                code, output = run({"native": "success", "native-windows": result})
                self.assertEqual(code, 1)
                self.assertIn(f"::error title=The scheduled run did not pass::native-windows: {result}\n", output)
                self.assertNotIn("::native: ", output)

    def test_no_job_at_all_is_a_failure(self):
        self.assertEqual(run({})[0], 1)

    def test_the_jobs_inside_a_call_are_named_with_their_minutes(self):
        jobs = [TIMED_OUT, dict(TIMED_OUT, name="passed", conclusion="success"), dict(TIMED_OUT, name="left out", conclusion="skipped"),
                dict(TIMED_OUT, name="never started", started_at=None), dict(TIMED_OUT, name="no zone", started_at="2026-12-28T12:26:00"),
                dict(TIMED_OUT, name="ends first", completed_at="2026-12-28T11:00:00Z"), dict(TIMED_OUT, name="no date", started_at="soon")]
        code, output = run({"native-windows": "cancelled"}, lambda environment: jobs)
        self.assertEqual(code, 1)
        self.assertEqual(output.splitlines()[1:], ["Workspace / build (windows-latest): cancelled after 120 min, https://example.com/1"]
                         + [f"{name}: cancelled, https://example.com/1" for name in ("never started", "no zone", "ends first", "no date")])

    def test_the_run_fails_without_the_list_of_jobs(self):
        for error, reason in ((subprocess.CalledProcessError(1, "gh", stderr="gh: rate limit exceeded\n(HTTP 403)\n"), "gh: rate limit exceeded (HTTP 403)"),
                              (FileNotFoundError("no gh"), "no gh"),
                              (subprocess.TimeoutExpired("gh", 60), "Command 'gh' timed out after 60 seconds"),
                              (json.JSONDecodeError("not JSON", "", 0), "not JSON: line 1 column 1 (char 0)")):
            with self.subTest(error=type(error).__name__):
                def refused(environment, error=error):
                    raise error

                code, output = run({"native-windows": "cancelled"}, refused)
                self.assertEqual(code, 1)
                self.assertIn("::native-windows: cancelled\n", output)
                self.assertIn(f"::warning::The jobs of this run could not be read: {reason}\n", output)

    def test_every_page_of_the_latest_executions_is_read(self):
        answer = subprocess.CompletedProcess([], 0, stdout=json.dumps(TIMED_OUT) + "\n" + json.dumps(TIMED_OUT) + "\n")
        with patch("subprocess.run", return_value=answer) as gh:
            jobs = scheduled_result.read_jobs({"REPOSITORY": "a/b", "RUN_ID": "7"})
        self.assertEqual(jobs, [TIMED_OUT, TIMED_OUT])
        command = gh.call_args.args[0]
        self.assertIn("--paginate", command)
        self.assertIn("repos/a/b/actions/runs/7/jobs?filter=latest&per_page=100", command)


@unittest.skipIf(yaml is None, "PyYAML is not installed")
class WorkflowTests(unittest.TestCase):
    def test_the_job_waits_for_every_other_job(self):
        for name in ("workspace.yml", "nightly.yml"):
            with self.subTest(workflow=name):
                jobs = yaml.safe_load((WORKFLOWS / name).read_text(encoding="utf-8"))["jobs"]
                self.assertEqual(set(jobs[JOB]["needs"]), set(jobs) - NOT_SCHEDULED - {JOB})
                self.assertIn("always()", jobs[JOB]["if"])

    def test_every_shared_gate_with_the_long_limit_stops_its_command_first(self):
        for name in ("workspace.yml", "nightly.yml"):
            jobs = yaml.safe_load((WORKFLOWS / name).read_text(encoding="utf-8"))["jobs"]
            long = {job: body["with"] for job, body in jobs.items() if body.get("with", {}).get("timeout-minutes", 0) >= 120}
            self.assertTrue(long, name)
            for job, inputs in long.items():
                with self.subTest(workflow=name, job=job):
                    # The gate runs a command without a limit when the number is not a whole one.
                    limit = inputs.get("gate-timeout-minutes")
                    self.assertIs(type(limit), int)
                    self.assertIn(limit, range(1, inputs["timeout-minutes"]))
                    if "test-shards" in inputs:
                        self.assertIs(type(inputs.get("shard-gate-timeout-minutes")), int)
                        self.assertIn(inputs["shard-gate-timeout-minutes"], range(1, limit))


if __name__ == "__main__":
    unittest.main()
