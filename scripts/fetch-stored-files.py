#!/usr/bin/env python3
"""Get the test files that workflow runs stored as artifacts of this repository.

    python scripts/fetch-stored-files.py NAME DESTINATION [--run-name NAME]

The newest artifact NAME of a run on main is unpacked into DESTINATION, which must be missing or empty. It needs the `gh`
program, `GH_TOKEN` with `actions: read`, and `GITHUB_REPOSITORY`. Pull requests from forks have such a token too.

With `--run-name`, a rerun first unpacks the newest artifact of that name that an earlier attempt of the same run
(`GITHUB_RUN_ID`) stored. The artifact of main then adds the files that are not there yet. Artifacts that other runs of pull
requests stored are never used. "Re-run failed jobs" keeps the artifacts of the earlier attempts, and "Re-run all jobs"
removes them.

Without an artifact, or when it cannot be read, DESTINATION stays as it is and the exit status is still 0: the script that
runs next downloads the files from their own sites and checks them. In a workflow the step gets three outputs:

- `state` tells about the artifact of main: `fresh`, `old` for an artifact of more than 30 days, which a run on main should
  store again, or `none`.
- `unread` is `true` when GitHub did not answer about the artifact of main or the artifact could not be read, and else
  `false`. Main must not store an incomplete set of files then: it can have fewer files than the stored one.
- `run_unread` tells the same about the artifact of the same run.
"""

import argparse
from datetime import datetime, timedelta, timezone
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import urllib.parse
import zipfile
import zlib

# GitHub deletes an artifact after at most 90 days.
FRESH = timedelta(days=30)
ATTEMPTS = 3
# Seconds for one request for the list of artifacts, and for one download of the whole artifact. When every attempt is
# used, the artifact of main takes less than 4 minutes: the audio job has 5 minutes to spare. The artifact of the same run
# is asked for only once, which adds about 1 minute.
LIST_TIMEOUT = 15
DOWNLOAD_TIMEOUT = 50
MAX_PACKED = 256 * 1024 * 1024
MAX_UNPACKED = 1024 * 1024 * 1024
# Files that cannot be decompressed raise zlib.error or EOFError, and encrypted ones and unknown methods RuntimeError.
FAILURES = (OSError, subprocess.SubprocessError, zipfile.BadZipFile, zlib.error, EOFError, RuntimeError, ValueError, KeyError)


def api(path, output, timeout, attempts):
    """Write the answer of GitHub's API to the open file `output`. Each attempt ends after `timeout` seconds."""
    for attempt in range(attempts):
        if attempt > 0:
            time.sleep(5 * attempt)
        output.seek(0)
        output.truncate()
        try:
            subprocess.run(["gh", "api", path], stdout=output, stdin=subprocess.DEVNULL, timeout=timeout, check=True)
            output.seek(0)
            return
        except subprocess.SubprocessError as error:
            print(f"Attempt {attempt + 1} of {attempts} failed: {error}", flush=True)
            failure = error
    raise failure


def on_main(artifact):
    """Whether a run on this repository's main stored the artifact. A fork can have a branch main too."""
    run = artifact.get("workflow_run") or {}
    return (run.get("head_branch") == "main"
            and run.get("repository_id") is not None and run.get("head_repository_id") == run["repository_id"])


def newest(artifacts):
    """The newest artifact that GitHub still has, or None. A rerun can add a second one of the same name to its run."""
    return max((artifact for artifact in artifacts if not artifact["expired"]),
               key=lambda artifact: artifact["created_at"], default=None)


def unpack(packed, destination):
    """Unpack an archive into `destination`, whole or not at all. Files that are there already are kept."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(packed) as archive, tempfile.TemporaryDirectory(dir=destination.parent) as folder:
        size = sum(entry.file_size for entry in archive.infolist())
        if size > MAX_UNPACKED:
            raise ValueError(f"the files have {size} bytes, over the limit of {MAX_UNPACKED}")
        files = Path(folder) / "files"
        files.mkdir()
        archive.extractall(files)
        if destination.exists() and any(destination.iterdir()):
            for path in files.iterdir():
                if not (destination / path.name).exists():
                    path.rename(destination / path.name)
            return
        if destination.exists():
            destination.rmdir()
        files.rename(destination)


def fetch_newest(repository, listing, name, usable, destination, attempts):
    """Unpack the newest artifact `name` of a list of GitHub's API that is `usable`. Returns it, or None without one."""
    with tempfile.TemporaryFile() as answer:
        api(f"repos/{repository}/actions/{listing}?per_page=100&name={urllib.parse.quote(name, safe='')}", answer,
            LIST_TIMEOUT, attempts)
        artifact = newest(filter(usable, json.load(answer)["artifacts"]))
    if artifact is None:
        return None
    if artifact["size_in_bytes"] > MAX_PACKED:
        raise ValueError(f"the artifact has {artifact['size_in_bytes']} bytes, over the limit of {MAX_PACKED}")
    with tempfile.TemporaryFile() as packed:
        api(f"repos/{repository}/actions/artifacts/{artifact['id']}/zip", packed, DOWNLOAD_TIMEOUT, attempts)
        unpack(packed, destination)
    print(f"Unpacked {name} of {artifact['created_at']}")
    return artifact


def fetch(repository, name, destination, now):
    """Fetch the artifact `name` of main. Returns the `state` of the module text."""
    artifact = fetch_newest(repository, "artifacts", name, on_main, destination, ATTEMPTS)
    if artifact is None:
        print(f"No run on main has stored {name}")
        return "none"
    return "fresh" if now - datetime.fromisoformat(artifact["created_at"]) <= FRESH else "old"


def fetch_own(repository, run, name, destination):
    """Fetch the artifact `name` that an earlier attempt of the workflow run with the number `run` stored."""
    if fetch_newest(repository, f"runs/{run}/artifacts", name, lambda _: True, destination, 1) is None:
        print(f"No earlier attempt of this run has stored {name}")


def collect(name, run_name, destination, now):
    """Fetch the files of this run and of main. Returns the three outputs of the module text."""
    state, unread, run_unread = "none", False, False
    if destination.exists() and any(destination.iterdir()):
        print(f"::warning::Could not get the stored {name}: {destination} is not empty")
        return state, True, True
    # The first attempt of a run has no earlier one.
    if run_name and os.environ.get("GITHUB_RUN_ATTEMPT") != "1":
        try:
            fetch_own(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_RUN_ID"], run_name, destination)
        except FAILURES as error:
            print(f"::warning::Could not get the stored {run_name}: {error}")
            run_unread = True
    try:
        state = fetch(os.environ["GITHUB_REPOSITORY"], name, destination, now)
    except FAILURES as error:
        print(f"::warning::Could not get the stored {name}: {error}")
        unread = True
    return state, unread, run_unread


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("name")
    parser.add_argument("destination", type=Path)
    parser.add_argument("--run-name", help="the name of the artifact that an earlier attempt of the same run stored")
    args = parser.parse_args()
    state, unread, run_unread = collect(args.name, args.run_name, args.destination.resolve(), datetime.now(timezone.utc))
    if path := os.environ.get("GITHUB_OUTPUT"):
        with open(path, "a", encoding="utf-8") as file:
            file.write(f"state={state}\nunread={str(unread).lower()}\nrun_unread={str(run_unread).lower()}\n")


if __name__ == "__main__":
    main()
