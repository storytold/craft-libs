#!/usr/bin/env python3
"""Fetch the pinned, licensed PDF test fixtures outside the checkout."""

import argparse
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
import hashlib
import http.client
import json
import os
from pathlib import Path
import random
import re
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

# The waits between attempts add up to at least 195 s (5, 10, 20, 40, 60 and 60).
ATTEMPTS = 7
# The attempts, about 15 s of waits, before a file pinned to a GitHub commit is read with git.
FIRST_ATTEMPTS = 3
MAX_BYTES = 16 * 1024 * 1024
# HTTPS only, redirects included; a transfer below 1 kB/s for 30 s ends; no maintenance is left
# running in the temporary repository.
GIT_OPTIONS = [
    *("-c", "maintenance.auto=false"),
    *("-c", "protocol.allow=never"),
    *("-c", "protocol.https.allow=always"),
    *("-c", "http.lowSpeedLimit=1000"),
    *("-c", "http.lowSpeedTime=30"),
]
GIT_REPOSITORY_VARIABLES = {
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_WORK_TREE",
}


class _HttpsOnlyRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if urllib.parse.urlsplit(newurl).scheme != "https":
            raise ValueError("refusing to follow a non-HTTPS redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


urllib.request.install_opener(urllib.request.build_opener(_HttpsOnlyRedirectHandler))


def _retry_delay(attempt, error=None):
    """Back off politely: honour Retry-After, else exponential with jitter.

    Parallel CI shards fetch the same pinned fonts at once, so a fixed
    one-second retry hammers a rate-limited host in lockstep. The delay
    grows per attempt, is capped so a hostile or broken header cannot
    stall a job indefinitely, and carries jitter to spread the shards.
    """
    delay = min(5 * 2**attempt, 60)
    if error is not None and error.headers is not None:
        retry_after = error.headers.get("Retry-After")
        if retry_after is not None:
            try:
                delay = max(delay, min(int(retry_after), 120))
            except ValueError:
                try:
                    when = parsedate_to_datetime(retry_after)
                except (TypeError, ValueError):
                    when = None
                if when is not None:
                    if when.tzinfo is None:
                        when = when.replace(tzinfo=timezone.utc)
                    seconds = (when - datetime.now(timezone.utc)).total_seconds()
                    if seconds > 0:
                        delay = max(delay, min(seconds, 120))
    return delay + random.uniform(0, 1)


def fetch(url, attempts=ATTEMPTS):
    if urllib.parse.urlsplit(url).scheme != "https":
        raise ValueError("refusing to fetch a non-HTTPS URL")
    for attempt in range(attempts):
        failed = f"Attempt {attempt + 1} of {attempts} for {url} failed"
        try:
            with urllib.request.urlopen(url, timeout=60) as response:
                return response.read(MAX_BYTES + 1)
        except urllib.error.HTTPError as error:
            print(f"{failed}: {error}", flush=True)
            if error.code not in (408, 429) and not 500 <= error.code <= 599:
                raise
            if attempt == attempts - 1:
                raise
            delay = _retry_delay(attempt, error)
            error.close()
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            print(f"{failed}: {error}", flush=True)
            if attempt == attempts - 1:
                raise
            delay = _retry_delay(attempt)
        print(f"Trying again in {delay:.0f} s", flush=True)
        time.sleep(delay)
    raise RuntimeError("fixture download retries exhausted")


def git_source(url):
    """The (repository URL, commit, path) of a raw.githubusercontent.com URL pinned to a commit."""
    parts = urllib.parse.urlsplit(url)
    pinned = re.fullmatch(r"/([\w.-]+/[\w.-]+)/([0-9a-f]{40})/(.+)", parts.path)
    if parts.scheme != "https" or parts.netloc != "raw.githubusercontent.com" or pinned is None:
        return None
    repository, commit, path = pinned.groups()
    return f"https://github.com/{repository}", commit, urllib.parse.unquote(path)


def fetch_with_git(repository, commit, path):
    """Read one file of a pinned commit from github.com, without the rest of the repository.

    The fetch brings the commit alone, and `cat-file` then downloads the folders and the file
    that the path names.
    """
    # Set by a git hook, these name the caller's repository and win over `-C`.
    environment = {key: value for key, value in os.environ.items() if key not in GIT_REPOSITORY_VARIABLES}
    environment["GIT_TERMINAL_PROMPT"] = "0"
    with tempfile.TemporaryDirectory(prefix="craft-pdf-font-") as clone:

        def git(*arguments, stdout=subprocess.DEVNULL):
            subprocess.run(
                ["git", "-C", clone, *GIT_OPTIONS, *arguments],
                check=True,
                stdin=subprocess.DEVNULL,
                stdout=stdout,
                timeout=120,
                env=environment,
            )

        git("init", "--quiet")
        git("remote", "add", "origin", repository)
        git("fetch", "--quiet", "--depth=1", "--filter=tree:0", "origin", commit)
        # A file, not a pipe: on Windows a git child that outlives the timeout would hold a pipe open,
        # and `subprocess.run` waits for its end.
        with tempfile.TemporaryFile() as blob:
            git("cat-file", "blob", f"{commit}:{path}", stdout=blob)
            blob.seek(0)
            return blob.read(MAX_BYTES + 1)


def fetch_verified(name, url, digest):
    """Fetch a fixture from the first source that serves the pinned bytes.

    After a few attempts at the URL, a file pinned to a GitHub commit is read from github.com with
    git. When that fails too, the URL gets the full count of attempts.
    """
    sources = [(url, lambda: fetch(url))]
    pinned = git_source(url)
    if pinned is not None:
        sources[:0] = [
            (url, lambda: fetch(url, FIRST_ATTEMPTS)),
            (f"{pinned[0]} with git", lambda: fetch_with_git(*pinned)),
        ]
    for index, (source, download) in enumerate(sources):
        try:
            data = download()
            if len(data) > MAX_BYTES or hashlib.sha256(data).hexdigest() != digest:
                raise ValueError(f"fixture size or SHA-256 mismatch: {name}")
            return data
        except (OSError, http.client.HTTPException, subprocess.SubprocessError, ValueError) as error:
            if index == len(sources) - 1:
                raise
            print(f"Could not get {name} from {source}: {error}", flush=True)
            print(f"Trying {sources[index + 1][0]}", flush=True)
    raise RuntimeError("fixture has no source")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    destination = args.destination.resolve()
    if destination == root or root in destination.parents:
        parser.error("fixtures must be stored outside the checkout")
    fixtures = json.loads((root / "crates/pdf/tests/fonts.json").read_text())
    destination.mkdir(parents=True, exist_ok=True)
    for fixture in fixtures:
        name, url, digest = fixture["name"], fixture["source"], fixture["sha256"]
        if Path(name).name != name or name in ("", ".", "..") or not url.startswith("https://"):
            raise ValueError("invalid fixture name or source")
        path = (destination / name).resolve()
        if path.parent != destination:
            raise ValueError(f"fixture path escapes destination: {name}")
        if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == digest:
            print(f"Verified {name}", flush=True)
            continue
        data = fetch_verified(name, url, digest)
        fd, tmp = tempfile.mkstemp(dir=destination, prefix=f".{name}.", suffix=".tmp")
        try:
            with os.fdopen(fd, "wb") as handle:
                handle.write(data)
            os.replace(tmp, destination / name)
        except BaseException:
            try:
                os.unlink(tmp)
            except OSError:
                pass
            raise
        print(f"Fetched and verified {name}", flush=True)


if __name__ == "__main__":
    main()
