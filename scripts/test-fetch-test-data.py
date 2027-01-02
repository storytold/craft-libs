#!/usr/bin/env python3
"""Exercise the CRW, Opus and PhotoCraft corpus downloads when a host fails, without network access."""

from collections import Counter
import hashlib
import http.client
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import MagicMock, patch
import urllib.error
import urllib.parse

sys.dont_write_bytecode = True
SCRIPTS = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("fetch_crw_samples", SCRIPTS / "fetch-crw-samples.py")
crw = importlib.util.module_from_spec(spec)
spec.loader.exec_module(crw)
URL = "https://example.invalid/sample.crw"
MIRROR = "https://mirror.invalid/sample.crw"
RAW = hashlib.sha256(b"raw").hexdigest()
OPUS = "https://opus-codec.org/static/testvectors/opus_testvectors-rfc8251.tar.gz"
XIPH = "https://downloads.xiph.org/releases/opus/opus_testvectors-rfc8251.tar.gz"
# The tenth range of the test archive (18000 random bytes and their headers, 2000 bytes a range).
# Eight ranges are in flight at a time, so it starts only after two others have arrived.
LAST_RANGE = "^18000-"

# Serves the byte range of $ARCHIVE (or of $WRONG, for the URL that $WRONG_URL names) and logs the
# URL and the range. $DOWN names the URL that fails, for the ranges that match $DOWN_RANGES. With $QUEUED
# that failure comes once eight requests are in flight, and the others arrive once the script has skipped
# the ranges in its queue, which are as many as $QUEUED says.
FAKE_CURL = """#!/usr/bin/env bash
lines() { # lines FILE COUNT: waits until the file has so many lines, and fails after a minute
  for ((tries = 0; tries < 3000; tries++)); do
    if (($(cat "$1" 2> /dev/null | wc -l) >= $2)); then return 0; fi
    sleep 0.02
  done
  return 1
}
while [ $# -gt 1 ]; do
  case "$1" in
    -r) range=$2; shift ;;
    -o) out=$2; shift ;;
  esac
  shift
done
echo "$1 $range" >> "$LOG"
if [[ "$DOWN" = *"$1"* && "$range" =~ $DOWN_RANGES ]]; then
  [[ -z "$QUEUED" ]] || lines "$LOG" 8
  exit 22
fi
if [[ -n "$QUEUED" && ! -e "$SERVED" && "$DOWN" = *"$1"* ]]; then lines "$SKIPPED" "$QUEUED" || exit 22; fi
from=$ARCHIVE
if [[ "$WRONG_URL" = *"$1"* ]]; then from=$WRONG; fi
tail -c "+$((${range%-*} + 1))" "$from" | head -c "$((${range#*-} - ${range%-*} + 1))" > "$out"
"""

# `git fetch` fails $GIT_FAILURES times, and then `cargo` fails $CARGO_FAILURES times.
FAKE_PROGRAM = """#!/usr/bin/env bash
name=${0##*/}
echo "$name $*" >> "$LOG"
fail() {
  count=$(cat "$LOG.$1" 2> /dev/null || echo 0)
  echo $((count + 1)) > "$LOG.$1"
  [ "$count" -ge "$2" ] || exit 1
}
case "$name $*" in
  *' fetch '*) fail git "$GIT_FAILURES" ;;
  cargo*) fail cargo "$CARGO_FAILURES"; mkdir -p corpus/psd; echo psd > corpus/psd/a.psd ;;
esac
"""


def run_script(script, arguments, programs, directory, **env):
    """Run a script with stand-ins for the programs it starts. Returns the process and their log."""
    folder = directory / "bin"
    folder.mkdir()
    for name, text in programs.items():
        (folder / name).write_text(text, encoding="utf-8", newline="\n")
        (folder / name).chmod(0o755)
    log = directory / "log"
    log.touch()
    result = subprocess.run(
        [shutil.which("bash"), script.as_posix(), *arguments],
        env={**os.environ, "PATH": f"{folder}{os.pathsep}{os.environ['PATH']}", "LOG": log.as_posix(), **env},
        cwd=directory, text=True, capture_output=True, check=False,
    )
    return result, log.read_text(encoding="utf-8").splitlines()


class ScriptTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)


class CrwTests(unittest.TestCase):
    def setUp(self):
        # The stubbed failures stay out of the CI log, where they would read as real ones.
        for target, name in ((sys, "stdout"), (crw.time, "sleep"), (crw.urllib.request, "urlopen")):
            patcher = patch.object(target, name, **({"new_callable": io.StringIO} if name == "stdout" else {}))
            setattr(self, name, patcher.start())
            self.addCleanup(patcher.stop)

    def busy(self, code=503):
        error = urllib.error.HTTPError(URL, code, "unavailable", {}, None)
        self.addCleanup(error.close)
        return error

    def fetch(self, *urls, failures=None):
        return crw.fetch(urls, RAW, Counter() if failures is None else failures)

    def serve(self, answers):
        """Answer each URL with its bytes, its response, or its error."""
        def urlopen(url, timeout):
            answer = answers[url]
            if isinstance(answer, Exception):
                raise answer
            return io.BytesIO(answer) if isinstance(answer, bytes) else answer

        self.urlopen.reset_mock()
        self.urlopen.side_effect = urlopen

    def asked(self):
        return [call.args[0] for call in self.urlopen.call_args_list]

    def test_an_outage_of_three_minutes_is_waited_out(self):
        self.urlopen.side_effect = [self.busy(), urllib.error.URLError("no route"), TimeoutError("timed out"),
                                    ConnectionResetError("reset"), self.busy(429), self.busy(), io.BytesIO(b"raw")]
        self.assertEqual(self.fetch(URL), b"raw")
        delays = [call.args[0] for call in self.sleep.call_args_list]
        self.assertEqual(len(delays), 6)
        self.assertGreaterEqual(sum(delays), 180)

    def test_the_seventh_failure_is_reported(self):
        for error in (self.busy(), urllib.error.URLError("no route")):
            with self.subTest(error=error):
                self.urlopen.reset_mock()
                self.urlopen.side_effect = error
                with self.assertRaises(type(error)):
                    self.fetch(URL)
                self.assertEqual(self.urlopen.call_count, 7)

    def test_a_file_that_no_host_has_is_not_retried(self):
        self.urlopen.side_effect = self.busy(404)
        with self.assertRaises(urllib.error.HTTPError):
            self.fetch(URL, MIRROR)
        self.assertEqual(self.asked(), [URL, MIRROR])
        self.sleep.assert_not_called()

    def test_a_sample_the_first_host_does_not_serve_comes_from_the_second(self):
        # An outage, a removed file, a broken transfer and other bytes under the same URL.
        broken = MagicMock()
        broken.__enter__.return_value.read.side_effect = http.client.IncompleteRead(b"r", 2)
        for answer in (TimeoutError("timed out"), self.busy(404), broken, io.BytesIO(b"<html>")):
            with self.subTest(answer=answer):
                self.serve({URL: answer, MIRROR: b"raw"})
                self.assertEqual(self.fetch(URL, MIRROR), b"raw")
                self.assertEqual(self.asked(), [URL, MIRROR])
                self.sleep.assert_not_called()

    def test_a_host_that_failed_is_asked_last_for_the_next_sample(self):
        self.serve({URL: TimeoutError("timed out"), MIRROR: b"raw"})
        failures = Counter()
        for _ in range(3):
            self.assertEqual(self.fetch(URL, MIRROR, failures=failures), b"raw")
        self.assertEqual(self.asked(), [URL, MIRROR, MIRROR, MIRROR])

    def test_a_missing_file_does_not_end_the_wait_for_the_other_host(self):
        self.urlopen.side_effect = [self.busy(), self.busy(404), io.BytesIO(b"raw")]
        self.assertEqual(self.fetch(URL, MIRROR), b"raw")
        self.assertEqual(self.asked(), [URL, MIRROR, URL])

    def test_a_host_that_answers_404_is_asked_again_while_the_other_is_down(self):
        down = TimeoutError("timed out")
        self.urlopen.side_effect = [down, self.busy(404), down, io.BytesIO(b"raw")]
        self.assertEqual(self.fetch(URL, MIRROR), b"raw")
        self.assertEqual(self.asked(), [URL, MIRROR, URL, MIRROR])

    def test_other_bytes_from_every_host_are_refused(self):
        self.serve({URL: b"other", MIRROR: b"other"})
        with self.assertRaisesRegex(OSError, "SHA-256 mismatch"):
            self.fetch(URL, MIRROR)
        self.assertEqual(self.urlopen.call_count, 14)

    def test_a_response_over_the_size_limit_is_refused(self):
        self.serve({URL: b"raw", MIRROR: b"raw"})
        with patch.object(crw, "MAX_BYTES", 2), self.assertRaisesRegex(OSError, "size"):
            # The digest of the three bytes that are read is the pinned one.
            self.fetch(URL, MIRROR)

    def test_a_cached_file_with_other_bytes_is_replaced_from_the_archive(self):
        samples = [{"name": name, "source": URL, "archive": MIRROR, "sha256": RAW, "license": "CC0-1.0"}
                   for name in ("kept.crw", "changed.crw")]
        self.serve({URL: self.busy(), MIRROR: b"raw"})
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "kept.crw").write_bytes(b"raw")
            (Path(folder) / "changed.crw").write_bytes(b"other")
            with patch.object(crw.json, "loads", return_value=samples), patch.object(sys, "argv", ["fetch", folder]):
                crw.main()
            self.assertEqual({path.name: path.read_bytes() for path in Path(folder).iterdir()},
                             {"kept.crw": b"raw", "changed.crw": b"raw"})
        self.assertEqual(self.asked(), [URL, MIRROR])

    def test_every_sample_has_two_hosts(self):
        samples = json.loads((SCRIPTS.parent / "crates/crw/tests/samples.json").read_text(encoding="utf-8"))
        for sample in samples:
            hosts = [urllib.parse.urlsplit(sample[key]).netloc for key in ("source", "archive")]
            self.assertEqual(hosts, ["raw.pixls.us", "web.archive.org"], sample["name"])


class OpusTests(ScriptTests):
    def fetch(self, down="", down_ranges=".", wrong="", queued=False):
        """Run the script on a small archive of random bytes that the stand-in for curl serves."""
        vectors = {"testvector01.bit": os.urandom(9000), "testvector12m.dec": os.urandom(9000)}
        served = self.folder / "served.tar.gz"
        with tarfile.open(served, "w:gz") as archive:
            for name, data in vectors.items():
                entry = tarfile.TarInfo(f"opus_newvectors/{name}")
                entry.size = len(data)
                archive.addfile(entry, io.BytesIO(data))
        data = served.read_bytes()
        (self.folder / "wrong.tar.gz").write_bytes(bytes(len(data)))
        script = (SCRIPTS / "fetch-opus-vectors.sh").read_text(encoding="utf-8")
        for name, value in (("SIZE", len(data)), ("SHA256", hashlib.sha256(data).hexdigest()), ("chunk", 2000)):
            script, count = re.subn(rf"^{name}=\w+$", f"{name}={value}", script, flags=re.M)
            self.assertEqual(count, 1, name)
        copy = self.folder / "fetch.sh"
        copy.write_text(script, encoding="utf-8", newline="\n")
        self.ranges = -(-len(data) // 2000)
        result, log = run_script(
            copy, ["vectors"], {"curl": FAKE_CURL}, self.folder,
            ARCHIVE=served.as_posix(), WRONG=(self.folder / "wrong.tar.gz").as_posix(),
            DOWN=down, DOWN_RANGES=down_ranges, WRONG_URL=wrong, QUEUED=str(self.ranges - 8) if queued else "",
        )
        for name, data in vectors.items():
            path = self.folder / "vectors" / name
            self.assertEqual(path.read_bytes() if path.exists() else None, data if result.returncode == 0 else None)
        return result, [line.split() for line in log]

    def test_a_first_source_that_answers_is_the_only_one(self):
        result, log = self.fetch()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual({url for url, _ in log}, {OPUS})
        self.assertEqual(len(log), self.ranges)

    def test_an_outage_of_the_first_source_is_covered_by_the_second(self):
        result, log = self.fetch(down=OPUS)
        self.assertEqual(result.returncode, 0, result.stderr)
        # Eight ranges are in flight at a time, and none starts after the first failure.
        self.assertLess(8, self.ranges)
        self.assertLessEqual(sum(url == OPUS for url, _ in log), 8)
        self.assertEqual(sum(url == XIPH for url, _ in log), self.ranges)

    def test_the_second_source_gets_only_the_missing_ranges(self):
        result, log = self.fetch(down=OPUS, down_ranges=LAST_RANGE)
        self.assertEqual(result.returncode, 0, result.stderr)
        asked = [asked for url, asked in log if url == XIPH]
        self.assertEqual(len(asked), 1)
        self.assertRegex(asked[0], LAST_RANGE)

    def test_ranges_queued_at_a_failure_are_asked_for_when_others_arrive(self):
        result, log = self.fetch(down=OPUS, down_ranges="^0-", queued=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        # More ranges than the eight in flight, so some are queued when the first one fails.
        self.assertLess(8, self.ranges)
        self.assertEqual(len({asked for url, asked in log if url == OPUS}), self.ranges)
        self.assertEqual([asked for url, asked in log if url == XIPH], ["0-1999"])

    def test_a_wrong_range_mixed_into_the_archive_is_replaced(self):
        result, log = self.fetch(down=OPUS, down_ranges=LAST_RANGE, wrong=OPUS)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr.count("SHA-256 does not match"), 1)
        # The last pass asked the second source for the whole archive.
        self.assertEqual({url for url, _ in log[-self.ranges:]}, {XIPH})
        self.assertEqual(len({asked for _, asked in log[-self.ranges:]}), self.ranges)

    def test_wrong_bytes_from_the_first_source_are_replaced(self):
        result, log = self.fetch(wrong=OPUS)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sum(url == XIPH for url, _ in log), self.ranges)

    def test_wrong_bytes_from_every_source_are_refused(self):
        result, _ = self.fetch(wrong=f"{OPUS} {XIPH}")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stderr.count("SHA-256 does not match"), 4)

    def test_an_outage_of_every_source_fails(self):
        result, _ = self.fetch(down=f"{OPUS} {XIPH}")
        self.assertEqual(result.returncode, 1)
        self.assertIn("Could not fetch the Opus vectors", result.stderr)


class CorpusTests(ScriptTests):
    def fetch(self, git_failures=0, cargo_failures=0):
        programs = dict.fromkeys(("git", "cargo", "python", "sleep"), FAKE_PROGRAM)
        result, log = run_script(
            SCRIPTS / "ci-test-inputs.sh", [], programs, self.folder,
            GIT_FAILURES=str(git_failures), CARGO_FAILURES=str(cargo_failures),
            RUNNER_TEMP=self.folder.as_posix(), GITHUB_WORKSPACE=self.folder.as_posix(),
            GITHUB_ENV=(self.folder / "env").as_posix(),
        )
        self.assertEqual((self.folder / "corpus/psd/a.psd").exists(), result.returncode == 0)
        # The checkout is kept once it is there.
        self.assertEqual(sum(line.startswith("git ") and " fetch " in line for line in log), git_failures + 1)
        return result, [int(line.split()[1]) for line in log if line.startswith("sleep")]

    def test_failed_downloads_are_tried_again(self):
        result, sleeps = self.fetch(git_failures=1, cargo_failures=2)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(sleeps), 3)
        self.assertEqual(sleeps, sorted(set(sleeps)), "each wait is longer than the one before")
        self.assertGreater(sleeps[0], 0)

    def test_the_fourth_failure_stops_the_job(self):
        result, sleeps = self.fetch(cargo_failures=4)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(len(sleeps), 3)
        self.assertIn("Could not fetch the PhotoCraft corpora", result.stderr)

    def test_corpora_that_arrive_need_no_wait(self):
        result, sleeps = self.fetch()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sleeps, [])


if __name__ == "__main__":
    unittest.main()
