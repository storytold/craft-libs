#!/usr/bin/env python3
"""Fail a scheduled run of main's tests when one of its jobs did not pass.

GitHub ends a job at its time limit as `cancelled`. A run with such a job and no failed one is
`cancelled` too, like a run that a newer push replaced. The last job of workspace.yml and of nightly.yml
in .github/workflows runs this, so such a run is a failed one.

NEEDS is the `needs` context of that job as JSON. With GH_TOKEN, REPOSITORY (owner/name) and
RUN_ID it also names the jobs inside the reusable workflows, with their minutes and links.
scripts/test-scheduled-result.py has the tests.
"""
from datetime import datetime
import json
import os
import subprocess
import sys

JOBS = '.jobs[] | select(.conclusion != null) | {name, conclusion, started_at, completed_at, html_url}'


def not_passed(needs):
    """`(job, result)` of each job that did not succeed. A skipped one did not test anything."""
    return [(name, job["result"]) for name, job in needs.items() if job["result"] != "success"]


def minutes(job):
    """How long a job ran, in whole minutes, or None when GitHub gives no usable times for it."""
    try:
        start, end = (datetime.fromisoformat(job[key].replace("Z", "+00:00")) for key in ("started_at", "completed_at"))
        ran = int((end - start).total_seconds() // 60)
    except (AttributeError, KeyError, TypeError, ValueError):
        return None
    return ran if ran >= 0 else None


def details(jobs):
    """One line for each job that failed, timed out or was canceled."""
    lines = []
    for job in jobs:
        if job["conclusion"] in ("success", "skipped", "neutral"):
            continue
        ran = minutes(job)
        after = "" if ran is None else f" after {ran} min"
        lines.append(f"{job['name']}: {job['conclusion']}{after}, {job['html_url']}")
    return lines


def read_jobs(environment):
    """The finished jobs of this run, each from its latest execution, from the GitHub CLI."""
    path = "repos/{REPOSITORY}/actions/runs/{RUN_ID}/jobs?filter=latest&per_page=100".format_map(environment)
    result = subprocess.run(["gh", "api", "--paginate", path, "--jq", JOBS], capture_output=True, encoding="utf-8", timeout=60, check=True)
    return [json.loads(line) for line in result.stdout.splitlines()]


def main(environment=os.environ, read=read_jobs):
    """0 when every job in NEEDS succeeded, and 1 when one did not or NEEDS is empty. `read` gives the
    jobs to name; when it fails, a warning has the reason."""
    needs = json.loads(environment["NEEDS"])
    if not needs:
        print("::error::NEEDS names no job, so nothing was checked")
        return 1
    bad = not_passed(needs)
    if not bad:
        print(f"All {len(needs)} jobs passed.")
        return 0
    for name, result in bad:
        print(f"::error title=The scheduled run did not pass::{name}: {result}")
    # The links are a help. Without them the run still fails.
    try:
        for line in details(read(environment)):
            print(line)
    except (OSError, KeyError, ValueError, subprocess.SubprocessError) as error:
        reason = " ".join((getattr(error, "stderr", None) or str(error)).split())
        print(f"::warning::The jobs of this run could not be read: {reason}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
