#!/usr/bin/env python3
"""Fetch the pinned CC0 Canon CRW sample files for craft-crw's tests, outside the checkout.

The manifest is crates/crw/tests/samples.json (name, raw.pixls.us URL, the Internet Archive's
capture of the same file, SHA-256, licence). A file that one of the two sites does not serve comes
from the other. Files already present with the right hash are kept. Then run the tests with
`CRAFT_CRW_SAMPLES=<destination> cargo test -p craft-crw --release -- integration::samples`.

The script goes round over all missing files, with a wait between the rounds. A site that cannot be
reached or stops answering is asked only once in a round. The script ends when every file is there,
when both sites answered for each missing file that they do not serve it, or after 11 minutes. A
missing file is an error, and the files that arrived stay in the destination for the next run.
In a workflow the step gets the output `downloaded`, the number of files that arrived, also when
others are missing. With `--prune`, files in the destination that the manifest does not name or that
have another hash are removed first, so the destination never has anything but pinned files.
"""

import argparse
from collections import Counter
import hashlib
import http.client
import json
import os
from pathlib import Path
import random
import sys
import tempfile
import time
from typing import NamedTuple
import urllib.error
import urllib.parse
import urllib.request

# Seconds for all rounds together. The CI job has 20 minutes. Its other steps take at most 9 of them: 1 for the setup,
# 5 for scripts/fetch-stored-files.py when GitHub does not answer, 2 for the build and the test, and 1 to store the files.
TOTAL = 11 * 60
# Seconds for the connection and for each read.
TIMEOUT = 30
# Seconds for one whole file, so that a slow transfer leaves time for the other files.
TRANSFER = 120
# Seconds before the next round. The wait doubles after each round that brought no file.
FIRST_WAIT = 5
LONGEST_WAIT = 60
MAX_BYTES = 16 * 1024 * 1024
CHUNK = 64 * 1024


class Sample(NamedTuple):
    name: str
    urls: tuple
    digest: str


class _HttpsOnlyRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if urllib.parse.urlsplit(newurl).scheme != "https":
            raise ValueError("refusing to follow a non-HTTPS redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


urllib.request.install_opener(urllib.request.build_opener(_HttpsOnlyRedirectHandler))


def host(url):
    return urllib.parse.urlsplit(url).netloc


def download(url, digest, deadline):
    """Download one URL once, until `deadline` at the latest. Bytes other than the pinned ones are an OSError."""
    if urllib.parse.urlsplit(url).scheme != "https":
        raise ValueError("refusing to fetch a non-HTTPS URL")
    start = time.monotonic()
    data = bytearray()
    with urllib.request.urlopen(url, timeout=min(TIMEOUT, deadline - start)) as response:
        while len(data) <= MAX_BYTES and (part := response.read1(min(CHUNK, MAX_BYTES + 1 - len(data)))):
            data += part
            if time.monotonic() >= min(start + TRANSFER, deadline):
                raise TimeoutError(f"the transfer took too long ({len(data)} bytes read)")
    if len(data) > MAX_BYTES or hashlib.sha256(data).hexdigest() != digest:
        raise OSError(f"size or SHA-256 mismatch ({len(data)} bytes read)")
    return bytes(data)


def is_final(error):
    """Whether the host answered that it does not serve the URL, and is neither down nor busy."""
    if isinstance(error, urllib.error.HTTPError):
        return error.code not in (408, 429) and not 500 <= error.code <= 599
    return isinstance(error, ValueError)


def is_silent(error):
    """Whether the host could not be reached or stopped answering. Each such request can take the whole timeout."""
    if isinstance(error, urllib.error.HTTPError):
        return False
    return isinstance(error, (urllib.error.URLError, TimeoutError, ConnectionError))


def fetch(samples, save):
    """Fetch the samples and call `save` with each one and its bytes. Returns the last error of each missing one by name.

    A round asks for every missing sample at one host after the other, until one serves the pinned bytes.
    The host with the fewest failed requests is asked first. A host that is silent for one sample is left
    out for the rest of the round, and the samples that were asked for least come first in the next round,
    so one sample that never comes does not keep the others from being asked for.

    A sample is given up when every host answers in the same round that it does not serve it. While one of
    them is down or busy, the others are asked again too: under load the Internet Archive answers 404 for a
    capture that it has.
    """
    deadline = time.monotonic() + TOTAL
    missing = list(samples)
    errors = {sample.name: TimeoutError("no time was left to ask for it") for sample in samples}
    requests, failures = Counter(), Counter()
    wait = FIRST_WAIT
    while missing:
        silent = set()
        arrived = False
        for sample in sorted(missing, key=lambda sample: requests[sample.name]):
            refusals = 0
            for url in sorted(sample.urls, key=lambda url: failures[host(url)]):
                if host(url) in silent:
                    continue
                if time.monotonic() >= deadline:
                    return errors
                requests[sample.name] += 1
                try:
                    data = download(url, sample.digest, deadline)
                except (OSError, http.client.HTTPException, ValueError) as error:
                    print(f"{url} failed: {error}", flush=True)
                    if isinstance(error, urllib.error.HTTPError):
                        error.close()
                    errors[sample.name] = error
                    failures[host(url)] += 1
                    refusals += is_final(error)
                    if is_silent(error):
                        silent.add(host(url))
                else:
                    save(sample, data)
                    del errors[sample.name]
                    missing.remove(sample)
                    arrived = True
                    break
            if refusals == len(sample.urls):
                missing.remove(sample)
        if missing:
            wait = FIRST_WAIT if arrived else wait
            delay = wait + random.uniform(0, 1)
            wait = min(2 * wait, LONGEST_WAIT)
            if time.monotonic() + delay >= deadline:
                break
            print(f"{len(missing)} files are missing, trying again in {delay:.0f} s", flush=True)
            time.sleep(delay)
    return errors


def write(path, data):
    """Write a file whole or not at all."""
    fd, tmp = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.", suffix=".tmp")
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--prune", action="store_true", help="remove files that are not in the manifest or have another hash")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    destination = args.destination.resolve()
    if destination == root or root in destination.parents:
        parser.error("sample files must be stored outside the checkout (they are never committed)")
    manifest = json.loads((root / "crates/crw/tests/samples.json").read_text(encoding="utf-8"))
    destination.mkdir(parents=True, exist_ok=True)
    missing = []
    for entry in manifest:
        name, urls, digest, licence = entry["name"], (entry["source"], entry["archive"]), entry["sha256"], entry["license"]
        if Path(name).name != name or name in ("", ".", "..") or not all(url.startswith("https://") for url in urls):
            raise ValueError("invalid sample name or source")
        if licence != "CC0-1.0":
            raise ValueError(f"{name}: only CC0 samples are fetched (manifest says {licence})")
        path = (destination / name).resolve()
        if path.parent != destination:
            raise ValueError(f"sample path escapes destination: {name}")
        if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == digest:
            print(f"Verified {name}")
        else:
            missing.append(Sample(name, urls, digest))
    if args.prune:
        names = {entry["name"] for entry in manifest} - {sample.name for sample in missing}
        for path in destination.iterdir():
            if path.is_file() and path.name not in names:
                path.unlink()
                print(f"Removed {path.name}")
    downloaded = 0

    def save(sample, data):
        nonlocal downloaded
        write(destination / sample.name, data)
        downloaded += 1
        print(f"Fetched and verified {sample.name}", flush=True)

    try:
        errors = fetch(missing, save)
    finally:
        if output := os.environ.get("GITHUB_OUTPUT"):
            with open(output, "a", encoding="utf-8") as handle:
                handle.write(f"downloaded={downloaded}\n")
    if errors:
        sys.exit("\n".join([f"{len(errors)} of {len(manifest)} sample files are missing:",
                            *(f"  {name}: {error}" for name, error in errors.items())]))


if __name__ == "__main__":
    main()
