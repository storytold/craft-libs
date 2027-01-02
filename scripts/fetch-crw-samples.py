#!/usr/bin/env python3
"""Fetch the pinned CC0 Canon CRW sample files for craft-crw's tests, outside the checkout.

The manifest is crates/crw/tests/samples.json (name, raw.pixls.us URL, the Internet Archive's
capture of the same file, SHA-256, licence). A file that one of the two sites does not serve comes
from the other. Files already present with the right hash are kept. Then run the tests with
`CRAFT_CRW_SAMPLES=<destination> cargo test -p craft-crw --release -- integration::samples`.
In a workflow the step gets the output `downloaded`, the number of files that were missing or had another hash.
With `--prune`, files in the destination that the manifest does not name are removed.
"""

import argparse
from collections import Counter
import hashlib
import http.client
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
# Seconds for the connection and for each read. With both hosts silent, all attempts for one sample
# end after about 10 minutes, within the 20 minutes of the CI job.
TIMEOUT = 30
MAX_BYTES = 16 * 1024 * 1024


class _HttpsOnlyRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if urllib.parse.urlsplit(newurl).scheme != "https":
            raise ValueError("refusing to follow a non-HTTPS redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


urllib.request.install_opener(urllib.request.build_opener(_HttpsOnlyRedirectHandler))


def download(url, digest):
    """Download one URL once. Bytes other than the pinned ones are an OSError."""
    if urllib.parse.urlsplit(url).scheme != "https":
        raise ValueError("refusing to fetch a non-HTTPS URL")
    with urllib.request.urlopen(url, timeout=TIMEOUT) as response:
        data = response.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES or hashlib.sha256(data).hexdigest() != digest:
        raise OSError(f"size or SHA-256 mismatch ({len(data)} bytes read)")
    return data


def is_final(error):
    """Whether the host answered that it does not serve the URL, and is neither down nor busy."""
    if isinstance(error, urllib.error.HTTPError):
        return error.code not in (408, 429) and not 500 <= error.code <= 599
    return isinstance(error, ValueError)


def fetch(urls, digest, failures):
    """Fetch a sample from the first of its URLs that serves the pinned bytes.

    Each attempt asks every URL once, and the wait comes after all of them failed. `failures` counts
    the failed requests per host over all samples: the host with the fewest is asked first, so a host
    that is down costs one timeout and not one per sample. The attempts end early when every host
    answers that it does not serve the file. While one of them is down or busy, the others are asked
    again too: under load the Internet Archive answers 404 for a capture that it has.
    """
    for attempt in range(ATTEMPTS):
        if attempt > 0:
            delay = min(5 * 2 ** (attempt - 1), 60) + random.uniform(0, 1)
            print(f"Trying again in {delay:.0f} s", flush=True)
            time.sleep(delay)
        final = True
        for url in sorted(urls, key=lambda url: failures[urllib.parse.urlsplit(url).netloc]):
            try:
                return download(url, digest)
            except (OSError, http.client.HTTPException, ValueError) as error:
                print(f"Attempt {attempt + 1} of {ATTEMPTS} for {url} failed: {error}", flush=True)
                if isinstance(error, urllib.error.HTTPError):
                    error.close()
                failures[urllib.parse.urlsplit(url).netloc] += 1
                failure = error
                final = final and is_final(error)
        if final:
            break
    raise failure


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--prune", action="store_true", help="remove files that the manifest does not name")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    destination = args.destination.resolve()
    if destination == root or root in destination.parents:
        parser.error("sample files must be stored outside the checkout (they are never committed)")
    samples = json.loads((root / "crates/crw/tests/samples.json").read_text(encoding="utf-8"))
    destination.mkdir(parents=True, exist_ok=True)
    failures = Counter()
    downloaded = 0
    for sample in samples:
        name, urls, digest, licence = sample["name"], [sample["source"], sample["archive"]], sample["sha256"], sample["license"]
        if Path(name).name != name or name in ("", ".", "..") or not all(url.startswith("https://") for url in urls):
            raise ValueError("invalid sample name or source")
        if licence != "CC0-1.0":
            raise ValueError(f"{name}: only CC0 samples are fetched (manifest says {licence})")
        path = (destination / name).resolve()
        if path.parent != destination:
            raise ValueError(f"sample path escapes destination: {name}")
        if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == digest:
            print(f"Verified {name}")
            continue
        data = fetch(urls, digest, failures)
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
        downloaded += 1
        print(f"Fetched and verified {name}")
    if args.prune:
        names = {sample["name"] for sample in samples}
        for path in destination.iterdir():
            if path.is_file() and path.name not in names:
                path.unlink()
                print(f"Removed {path.name}")
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a", encoding="utf-8") as handle:
            handle.write(f"downloaded={downloaded}\n")


if __name__ == "__main__":
    main()
