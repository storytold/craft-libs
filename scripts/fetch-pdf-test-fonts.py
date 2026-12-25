#!/usr/bin/env python3
"""Fetch the pinned, licensed PDF test fixtures outside the checkout."""

import argparse
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
import hashlib
import json
import os
from pathlib import Path
import random
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

# The waits between attempts add up to at least 195 s (5, 10, 20, 40, 60 and 60).
ATTEMPTS = 7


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


def fetch(url):
    if urllib.parse.urlsplit(url).scheme != "https":
        raise ValueError("refusing to fetch a non-HTTPS URL")
    for attempt in range(ATTEMPTS):
        failed = f"Attempt {attempt + 1} of {ATTEMPTS} for {url} failed"
        try:
            with urllib.request.urlopen(url, timeout=60) as response:
                return response.read(16 * 1024 * 1024 + 1)
        except urllib.error.HTTPError as error:
            print(f"{failed}: {error}", flush=True)
            if error.code not in (408, 429) and not 500 <= error.code <= 599:
                raise
            if attempt == ATTEMPTS - 1:
                raise
            delay = _retry_delay(attempt, error)
            error.close()
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            print(f"{failed}: {error}", flush=True)
            if attempt == ATTEMPTS - 1:
                raise
            delay = _retry_delay(attempt)
        print(f"Trying again in {delay:.0f} s", flush=True)
        time.sleep(delay)
    raise RuntimeError("fixture download retries exhausted")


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
        data = fetch(url)
        if len(data) > 16 * 1024 * 1024 or hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"fixture size or SHA-256 mismatch: {name}")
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
