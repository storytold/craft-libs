#!/usr/bin/env python3
"""Get the test files that a workflow run on main stored as an artifact of this repository.

    python scripts/fetch-stored-files.py NAME DESTINATION

The newest artifact NAME of a run on main is unpacked into DESTINATION, which must be missing or empty. It needs the `gh`
program, `GH_TOKEN` with `actions: read`, and `GITHUB_REPOSITORY`. Pull requests from forks have such a token too.

Without an artifact, or when it cannot be read, DESTINATION stays as it is and the exit status is still 0: the script that
runs next downloads the files from their own sites and checks them. In a workflow the step gets the output `state`: `fresh`,
`old` for an artifact of more than 30 days, which a run on main should store again, or `none`.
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
# used, the script ends within 4 minutes: the audio job has 5 minutes to spare.
LIST_TIMEOUT = 15
DOWNLOAD_TIMEOUT = 50
MAX_PACKED = 256 * 1024 * 1024
MAX_UNPACKED = 1024 * 1024 * 1024


def api(path, output, timeout):
    """Write the answer of GitHub's API to the open file `output`. Each attempt ends after `timeout` seconds."""
    for attempt in range(ATTEMPTS):
        if attempt > 0:
            time.sleep(5 * attempt)
        output.seek(0)
        output.truncate()
        try:
            subprocess.run(["gh", "api", path], stdout=output, stdin=subprocess.DEVNULL, timeout=timeout, check=True)
            output.seek(0)
            return
        except subprocess.SubprocessError as error:
            print(f"Attempt {attempt + 1} of {ATTEMPTS} failed: {error}", flush=True)
            failure = error
    raise failure


def newest(artifacts):
    """The newest artifact that a run on this repository's main stored, or None. A fork can have a branch main too."""
    def on_main(artifact):
        run = artifact.get("workflow_run") or {}
        return (not artifact["expired"] and run.get("head_branch") == "main"
                and run.get("repository_id") is not None and run.get("head_repository_id") == run["repository_id"])

    return max(filter(on_main, artifacts), key=lambda artifact: artifact["created_at"], default=None)


def unpack(packed, destination):
    """Unpack an archive into `destination`, whole or not at all."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(packed) as archive, tempfile.TemporaryDirectory(dir=destination.parent) as folder:
        size = sum(entry.file_size for entry in archive.infolist())
        if size > MAX_UNPACKED:
            raise ValueError(f"the files have {size} bytes, over the limit of {MAX_UNPACKED}")
        files = Path(folder) / "files"
        files.mkdir()
        archive.extractall(files)
        if destination.exists():
            destination.rmdir()
        files.rename(destination)


def fetch(repository, name, destination, now):
    """Fetch the artifact `name`. Returns the `state` of the module text."""
    if destination.exists() and any(destination.iterdir()):
        raise ValueError(f"{destination} is not empty")
    with tempfile.TemporaryFile() as answer:
        api(f"repos/{repository}/actions/artifacts?per_page=100&name={urllib.parse.quote(name, safe='')}", answer, LIST_TIMEOUT)
        artifact = newest(json.load(answer)["artifacts"])
    if artifact is None:
        print(f"No run on main has stored {name}")
        return "none"
    if artifact["size_in_bytes"] > MAX_PACKED:
        raise ValueError(f"the artifact has {artifact['size_in_bytes']} bytes, over the limit of {MAX_PACKED}")
    with tempfile.TemporaryFile() as packed:
        api(f"repos/{repository}/actions/artifacts/{artifact['id']}/zip", packed, DOWNLOAD_TIMEOUT)
        unpack(packed, destination)
    print(f"Unpacked {name} of {artifact['created_at']}")
    return "fresh" if now - datetime.fromisoformat(artifact["created_at"]) <= FRESH else "old"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("name")
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    try:
        state = fetch(os.environ["GITHUB_REPOSITORY"], args.name, args.destination.resolve(), datetime.now(timezone.utc))
    # Files that cannot be decompressed raise zlib.error or EOFError, and encrypted ones and unknown methods RuntimeError.
    except (OSError, subprocess.SubprocessError, zipfile.BadZipFile, zlib.error, EOFError, RuntimeError, ValueError,
            KeyError) as error:
        print(f"::warning::Could not get the stored {args.name}: {error}")
        state = "none"
    if path := os.environ.get("GITHUB_OUTPUT"):
        with open(path, "a", encoding="utf-8") as file:
            file.write(f"state={state}\n")


if __name__ == "__main__":
    main()
