#!/usr/bin/env python3
"""Exercise the CRW, Opus and PhotoCraft corpus downloads when a host fails, without network access, the files that main
stored, and the choice of the pull requests that need the CRW samples."""

from collections import Counter
from datetime import datetime, timedelta, timezone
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
import zipfile

sys.dont_write_bytecode = True
SCRIPTS = Path(__file__).resolve().parent


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), SCRIPTS / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


crw, stored, package = load("fetch-crw-samples"), load("fetch-stored-files"), load("package-changed")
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
        for target, name in ((sys, "stdout"), (crw.time, "sleep"), (crw.time, "monotonic"), (crw.urllib.request, "urlopen")):
            patcher = patch.object(target, name, **({"new_callable": io.StringIO} if name == "stdout" else {}))
            setattr(self, name, patcher.start())
            self.addCleanup(patcher.stop)
        # The clock moves only in a wait, in a request that times out, and in a slow transfer.
        self.now = 0
        self.monotonic.side_effect = lambda: self.now
        self.sleep.side_effect = self.wait

    def wait(self, seconds):
        self.now += seconds
        self.rounds.append([])

    def busy(self, code=503):
        error = urllib.error.HTTPError(URL, code, "unavailable", {}, None)
        self.addCleanup(error.close)
        return error

    def slow(self):
        """A response that sends one byte every 29 seconds and never ends."""
        def read1(_size):
            self.now += 29
            return b"r"

        response = MagicMock()
        response.__enter__.return_value.read1.side_effect = read1
        return response

    def serve(self, answers):
        """Answer each URL, or every URL of a host, with its bytes, its response, or its error. A list has one answer for
        each request, and the last one stays."""
        answers = {key: list(answer) if isinstance(answer, list) else [answer] for key, answer in answers.items()}

        def urlopen(url, timeout):
            self.rounds[-1].append(url)
            turns = answers[url if url in answers else crw.host(url)]
            answer = turns.pop(0) if len(turns) > 1 else turns[0]
            if isinstance(answer, TimeoutError):
                self.now += timeout
            if isinstance(answer, Exception):
                raise answer
            return io.BytesIO(answer) if isinstance(answer, bytes) else answer

        self.now, self.rounds = 0, [[]]
        self.sleep.reset_mock()
        self.urlopen.side_effect = urlopen

    def fetch(self, *samples):
        """Fetch samples, each given as its URLs and named like the first one. Returns the names of those that arrived and
        the errors of the others."""
        arrived = {}
        errors = crw.fetch([crw.Sample(urls[0], urls, RAW) for urls in samples],
                           lambda sample, data: arrived.update({sample.name: data}))
        self.assertEqual(set(arrived.values()) - {b"raw"}, set())
        return list(arrived), errors

    @staticmethod
    def hosts(name):
        return f"https://example.invalid/{name}", f"https://mirror.invalid/{name}"

    def asked(self):
        return [url for urls in self.rounds for url in urls]

    def test_an_outage_of_three_minutes_is_waited_out(self):
        self.serve({URL: [self.busy(), urllib.error.URLError("no route"), TimeoutError("timed out"),
                          ConnectionResetError("reset"), self.busy(429), self.busy(), b"raw"]})
        self.assertEqual(self.fetch((URL,)), ([URL], {}))
        delays = [call.args[0] for call in self.sleep.call_args_list]
        self.assertEqual(len(delays), 6)
        self.assertGreaterEqual(sum(delays), 180)

    def test_the_total_time_ends_the_rounds(self):
        for error in (self.busy(), urllib.error.URLError("no route"), TimeoutError("timed out")):
            with self.subTest(error=error):
                self.serve({"example.invalid": error, "mirror.invalid": error})
                arrived, errors = self.fetch(self.hosts("a"), self.hosts("b"))
                self.assertEqual(arrived, [])
                self.assertEqual([type(found) for found in errors.values()], [type(error)] * 2)
                self.assertLessEqual(self.now, crw.TOTAL)
                # The hosts are asked until no other round fits.
                self.assertGreater(self.now, crw.TOTAL - crw.LONGEST_WAIT - 1)

    def test_a_request_that_starts_late_ends_with_the_total_time(self):
        # Both hosts are silent for 30 s, and the second request starts 10 s before the end.
        self.serve({URL: TimeoutError("timed out"), MIRROR: TimeoutError("timed out")})
        with patch.object(crw, "TOTAL", 40):
            arrived, errors = self.fetch((URL, MIRROR), self.hosts("b"))
        self.assertEqual((arrived, list(errors)), ([], [URL, self.hosts("b")[0]]))
        self.assertEqual(self.asked(), [URL, MIRROR])
        self.assertEqual(self.now, 40)

    def test_no_request_starts_after_the_total_time(self):
        # The first host takes the whole time: 20 s without an answer, or a transfer that ends after its third byte.
        for answer, total, end in ((TimeoutError("timed out"), 20, 20), (self.slow(), 60, 87)):
            with self.subTest(total=total), patch.object(crw, "TOTAL", total):
                self.serve({URL: answer, MIRROR: b"raw"})
                arrived, errors = self.fetch((URL, MIRROR))
                self.assertEqual((arrived, [type(error) for error in errors.values()]), ([], [TimeoutError]))
                self.assertEqual((self.asked(), self.now), ([URL], end))

    def test_a_silent_host_costs_one_timeout_in_a_round(self):
        names = [self.hosts(name) for name in "abcd"]
        for silence in (TimeoutError("timed out"), urllib.error.URLError(TimeoutError("timed out")),
                        urllib.error.URLError(ConnectionRefusedError("refused")), ConnectionResetError("reset")):
            with self.subTest(silence=silence):
                # The mirror answers at once that it is busy, so it is asked for every file.
                self.serve({"example.invalid": silence, "mirror.invalid": self.busy()})
                self.fetch(*names)
                self.assertGreater(len(self.rounds), 2)
                for urls in self.rounds[:-1]:
                    self.assertEqual(Counter(map(crw.host, urls)), {"example.invalid": 1, "mirror.invalid": 4})

    def test_a_file_that_never_comes_does_not_keep_the_others_from_arriving(self):
        never, others = self.hosts("never"), [self.hosts(name) for name in "abc"]
        for error in (TimeoutError("timed out"), self.busy(), self.busy(404)):
            with self.subTest(error=error):
                self.serve({"example.invalid": TimeoutError("timed out"), "mirror.invalid": b"raw", never[1]: error})
                arrived, errors = self.fetch(never, *others)
                self.assertEqual(arrived, [urls[0] for urls in others])
                self.assertEqual(list(errors), [never[0]])

    def test_the_wait_is_short_again_after_a_file_arrived(self):
        self.serve({URL: [self.busy(), self.busy(), self.busy(), b"raw"], MIRROR: self.busy()})
        self.assertEqual(self.fetch((URL,), (MIRROR,))[0], [URL])
        # Up to one second of chance is added to each wait.
        self.assertEqual([int(call.args[0]) for call in self.sleep.call_args_list][:5], [5, 10, 20, 5, 10])

    def test_a_slow_transfer_leaves_time_for_the_other_host(self):
        self.serve({URL: self.slow(), MIRROR: b"raw"})
        self.assertEqual(self.fetch((URL, MIRROR)), ([URL], {}))
        self.assertEqual(self.asked(), [URL, MIRROR])
        self.assertLess(self.now, crw.TOTAL / 2)

    def test_a_file_that_no_host_has_is_not_retried(self):
        self.serve({"example.invalid": self.busy(404), "mirror.invalid": self.busy(404)})
        arrived, errors = self.fetch((URL, MIRROR))
        self.assertEqual((arrived, [error.code for error in errors.values()]), ([], [404]))
        self.assertEqual(self.asked(), [URL, MIRROR])
        self.sleep.assert_not_called()

    def test_a_sample_the_first_host_does_not_serve_comes_from_the_second(self):
        # An outage, a removed file, a broken transfer and other bytes under the same URL.
        broken = MagicMock()
        broken.__enter__.return_value.read1.side_effect = http.client.IncompleteRead(b"r", 2)
        for answer in (TimeoutError("timed out"), self.busy(404), broken, io.BytesIO(b"<html>")):
            with self.subTest(answer=answer):
                self.serve({URL: answer, MIRROR: b"raw"})
                self.assertEqual(self.fetch((URL, MIRROR)), ([URL], {}))
                self.assertEqual(self.asked(), [URL, MIRROR])
                self.sleep.assert_not_called()

    def test_a_host_that_failed_is_asked_last_for_the_next_sample(self):
        a, b, c = (self.hosts(name) for name in "abc")
        self.serve({"example.invalid": self.busy(), "mirror.invalid": b"raw"})
        self.assertEqual(self.fetch(a, b, c), ([a[0], b[0], c[0]], {}))
        self.assertEqual(self.asked(), [*a, b[1], c[1]])

    def test_a_missing_file_does_not_end_the_wait_for_the_other_host(self):
        self.serve({URL: [self.busy(), b"raw"], MIRROR: self.busy(404)})
        self.assertEqual(self.fetch((URL, MIRROR)), ([URL], {}))
        self.assertEqual(self.asked(), [URL, MIRROR, URL])

    def test_a_host_that_answers_404_is_asked_again_while_the_other_is_down(self):
        self.serve({URL: TimeoutError("timed out"), MIRROR: [self.busy(404), b"raw"]})
        self.assertEqual(self.fetch((URL, MIRROR)), ([URL], {}))
        self.assertEqual(self.asked(), [URL, MIRROR, URL, MIRROR])

    def test_other_bytes_from_every_host_are_refused(self):
        self.serve({URL: b"other", MIRROR: b"other"})
        arrived, errors = self.fetch((URL, MIRROR))
        self.assertEqual(arrived, [])
        self.assertRegex(str(errors[URL]), "SHA-256 mismatch")
        self.assertGreater(len(self.rounds), 2)

    def test_a_response_over_the_size_limit_is_refused(self):
        self.serve({URL: b"raw", MIRROR: b"raw"})
        with patch.object(crw, "MAX_BYTES", 2):
            # The digest of the three bytes that are read is the pinned one.
            arrived, errors = self.fetch((URL, MIRROR))
        self.assertEqual(arrived, [])
        self.assertRegex(str(errors[URL]), "size")

    def test_files_that_arrived_stay_and_are_counted_when_another_one_is_missing(self):
        samples = [{"name": name, "source": self.hosts(name)[0], "archive": self.hosts(name)[1], "sha256": RAW,
                    "license": "CC0-1.0"} for name in ("first.crw", "never.crw", "last.crw")]
        write = crw.write

        def full_disk(path, data):
            if path.name == "last.crw":
                raise OSError("no space left")
            write(path, data)

        for writer, error, names in ((write, SystemExit, ["first.crw", "last.crw"]), (full_disk, OSError, ["first.crw"])):
            with self.subTest(error=error), tempfile.TemporaryDirectory() as folder, tempfile.TemporaryDirectory() as outputs:
                output = Path(outputs) / "output"
                self.serve({"example.invalid": self.busy(404), "mirror.invalid": b"raw",
                            self.hosts("never.crw")[1]: self.busy(404)})
                with (patch.object(crw.json, "loads", return_value=samples), patch.object(sys, "argv", ["fetch", folder]),
                      patch.object(crw, "write", writer), patch.dict(os.environ, {"GITHUB_OUTPUT": str(output)}),
                      self.assertRaises(error) as raised):
                    crw.main()
                self.assertEqual(output.read_text(encoding="utf-8"), f"downloaded={len(names)}\n")
                self.assertEqual(sorted(path.name for path in Path(folder).iterdir()), names)
                # The exit status is 1, and the message names the missing file.
                if error is SystemExit:
                    self.assertRegex(raised.exception.code, r"\A1 of 3 sample files are missing:\n  never\.crw: .*404")

    def test_a_cached_file_with_other_bytes_is_replaced_from_the_archive(self):
        samples = [{"name": name, "source": URL, "archive": MIRROR, "sha256": RAW, "license": "CC0-1.0"}
                   for name in ("kept.crw", "changed.crw")]
        self.serve({URL: self.busy(), MIRROR: b"raw"})
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "kept.crw").write_bytes(b"raw")
            (Path(folder) / "changed.crw").write_bytes(b"other")
            # The second run finds both files.
            for downloaded in (1, 0):
                with tempfile.TemporaryDirectory() as outputs:
                    output = Path(outputs) / "output"
                    with (patch.object(crw.json, "loads", return_value=samples), patch.object(sys, "argv", ["fetch", folder]),
                          patch.dict(os.environ, {"GITHUB_OUTPUT": str(output)})):
                        crw.main()
                    self.assertEqual(output.read_text(encoding="utf-8"), f"downloaded={downloaded}\n")
                self.assertEqual({path.name: path.read_bytes() for path in Path(folder).iterdir()},
                                 {"kept.crw": b"raw", "changed.crw": b"raw"})
        self.assertEqual(self.asked(), [URL, MIRROR])

    def test_files_that_the_manifest_does_not_name_are_removed_on_request(self):
        samples = [{"name": "kept.crw", "source": URL, "archive": MIRROR, "sha256": RAW, "license": "CC0-1.0"}]
        self.serve({})
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "kept.crw").write_bytes(b"raw")
            (Path(folder) / "former.crw").write_bytes(b"raw")
            for options, names in (([], {"kept.crw", "former.crw"}), (["--prune"], {"kept.crw"})):
                with (self.subTest(options=options), patch.object(crw.json, "loads", return_value=samples),
                      patch.object(sys, "argv", ["fetch", *options, folder])):
                    crw.main()
                    self.assertEqual({path.name for path in Path(folder).iterdir()}, names)

    def test_a_file_with_another_hash_is_removed_on_request_when_no_host_answers(self):
        samples = [{"name": "changed.crw", "source": URL, "archive": MIRROR, "sha256": RAW, "license": "CC0-1.0"}]
        for options, names in (([], ["changed.crw"]), (["--prune"], [])):
            with self.subTest(options=options), tempfile.TemporaryDirectory() as folder:
                (Path(folder) / "changed.crw").write_bytes(b"other")
                self.serve({URL: self.busy(), MIRROR: self.busy()})
                with (patch.object(crw.json, "loads", return_value=samples), self.assertRaises(SystemExit),
                      patch.object(sys, "argv", ["fetch", *options, folder])):
                    crw.main()
                self.assertEqual([path.name for path in Path(folder).iterdir()], names)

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


class StoredTests(unittest.TestCase):
    NOW = datetime(2026, 5, 31, tzinfo=timezone.utc)

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.destination = self.folder / "deep/files"
        for target, name, new in ((sys, "stdout", io.StringIO()), (stored.time, "sleep", MagicMock()),
                                  (stored.subprocess, "run", MagicMock(side_effect=self.gh))):
            patcher = patch.object(target, name, new)
            patcher.start()
            self.addCleanup(patcher.stop)
        self.artifacts, self.archives, self.failures, self.asked = [], {}, 0, []
        # The artifacts by the number of the run that stored them. The tests run as a later attempt of run 7.
        self.runs = {7: [], 8: []}

    def gh(self, command, stdout, **_):
        """Stand in for `gh api PATH`: a failed request leaves a part of an answer."""
        self.assertEqual(command[:2], ["gh", "api"])
        self.asked.append(command[2])
        if self.failures > 0:
            self.failures -= 1
            # Longer than a whole answer, so bytes that stay in the file break the next one.
            stdout.write(b"part of an answer" * 1000)
            raise subprocess.CalledProcessError(1, command)
        lists = {"artifacts?per_page=100&name=samples": self.artifacts,
                 **{f"runs/{run}/artifacts?per_page=100&name=own": artifacts for run, artifacts in self.runs.items()}}
        path = command[2].removeprefix("repos/o/r/actions/")
        stdout.write(json.dumps({"artifacts": lists[path]}).encode() if path in lists
                     else self.archives[path.removeprefix("artifacts/")])

    def store(self, number, files, age=timedelta(days=1), branch="main", repository=1, expired=False, size=100, run=None):
        packed = io.BytesIO()
        with zipfile.ZipFile(packed, "w") as archive:
            for name, data in files.items():
                archive.writestr(name, data)
        self.archives[f"{number}/zip"] = packed.getvalue()
        (self.artifacts if run is None else self.runs[run]).append({
            "id": number, "size_in_bytes": size, "expired": expired,
            "created_at": (self.NOW - age).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "workflow_run": {"repository_id": 1, "head_repository_id": repository, "head_branch": branch},
        })

    def fetch(self):
        return stored.fetch("o/r", "samples", self.destination, self.NOW)

    def files(self):
        return {path.name: path.read_bytes() for path in self.destination.iterdir()} if self.destination.exists() else None

    def test_the_newest_files_of_main_are_unpacked(self):
        self.store(1, {"a": b"old"}, age=timedelta(days=9))
        self.store(2, {"a": b"new", "b": b""}, age=timedelta(days=3))
        self.store(3, {"a": b"branch"}, branch="other")
        self.store(4, {"a": b"fork"}, repository=2)
        self.store(5, {"a": b"expired"}, expired=True)
        self.assertEqual(self.fetch(), "fresh")
        self.assertEqual(self.files(), {"a": b"new", "b": b""})
        self.assertEqual([path.name for path in self.destination.parent.iterdir()], ["files"])

    def test_files_over_30_days_old_are_used_and_reported(self):
        for age, state in ((timedelta(days=30), "fresh"), (timedelta(days=30, seconds=1), "old")):
            with self.subTest(age=age):
                self.artifacts.clear()
                self.store(1, {"a": b"raw"}, age=age)
                self.assertEqual(self.fetch(), state)
                self.assertEqual(self.files(), {"a": b"raw"})
                shutil.rmtree(self.destination)

    def test_a_failed_request_is_repeated_without_its_partial_answer(self):
        self.store(1, {"a": b"raw"})
        self.failures = 2
        self.assertEqual(self.fetch(), "fresh")
        self.assertEqual(self.files(), {"a": b"raw"})
        self.assertEqual(len(self.asked), 4)

    def run_main(self, *options, attempt=2):
        output = self.folder / "output"
        output.unlink(missing_ok=True)
        with (patch.object(sys, "argv", ["fetch", "samples", str(self.destination), *options]),
              patch.dict(os.environ, {"GITHUB_OUTPUT": str(output), "GITHUB_REPOSITORY": "o/r", "GITHUB_RUN_ID": "7",
                                      "GITHUB_RUN_ATTEMPT": str(attempt)})):
            stored.main()
        return output.read_text(encoding="utf-8")

    def test_the_files_of_an_earlier_attempt_come_before_those_of_main(self):
        def main_has():
            self.store(1, {"a": b"main", "b": b"main"})

        def own(number, files, **options):
            self.store(number, files, branch="other", run=7, **options)

        cases = {
            "both have files": (lambda: (main_has(), own(2, {"a": b"own", "c": b"own"})),
                                {"a": b"own", "b": b"main", "c": b"own"}, "(fresh|old)", "false"),
            "only this run has files": (lambda: own(2, {"a": b"own"}), {"a": b"own"}, "none", "false"),
            "two attempts stored some": (lambda: (own(2, {"a": b"second"}), own(3, {"a": b"first"}, age=timedelta(days=2))),
                                         {"a": b"second"}, "none", "false"),
            "the newest ones are removed": (lambda: (main_has(), own(2, {"a": b"own"}, expired=True)),
                                            {"a": b"main", "b": b"main"}, "(fresh|old)", "false"),
            "another run of a pull request has files": (
                lambda: (main_has(), self.store(2, {"a": b"other", "c": b"other"}, branch="other", run=8)),
                {"a": b"main", "b": b"main"}, "(fresh|old)", "false"),
            # The one request for the list of this run fails.
            "GitHub does not answer for this run": (lambda: (main_has(), own(2, {"c": b"own"}), setattr(self, "failures", 1)),
                                                    {"a": b"main", "b": b"main"}, "(fresh|old)", "false", "true"),
            "the files of main are damaged": (
                lambda: (main_has(), own(2, {"a": b"own"}), self.archives.update({"1/zip": b"<html>"})),
                {"a": b"own"}, "none", "true"),
        }
        for name, (prepare, files, state, unread, *run_unread) in cases.items():
            with self.subTest(name):
                self.artifacts.clear()
                self.runs[7].clear()
                self.failures = 0
                shutil.rmtree(self.destination, ignore_errors=True)
                prepare()
                # `main` takes the age from the computer's clock, and NOW is a fixed day.
                self.assertRegex(self.run_main("--run-name", "own"),
                                 rf"\Astate={state}\nunread={unread}\nrun_unread={(run_unread or ['false'])[0]}\n\Z")
                self.assertEqual(self.files(), files)

    def test_only_a_rerun_with_the_option_asks_for_the_files_of_this_run(self):
        self.store(1, {"a": b"own"}, run=7)
        for options, attempt, requests in ((("--run-name", "own"), 1, 1), ((), 2, 1), (("--run-name", "own"), 2, 3)):
            with self.subTest(options=options, attempt=attempt):
                self.asked.clear()
                self.run_main(*options, attempt=attempt)
                self.assertEqual(len(self.asked), requests)
                self.assertEqual(self.files(), {"a": b"own"} if requests == 3 else None)

    def test_without_usable_files_the_job_goes_on_and_nothing_is_left(self):
        def outage():
            self.failures = 3

        def damaged():
            self.store(1, {"a": b"raw", "b": b"raw"})
            # The second of the two files: the first one is unpacked before the damage is found.
            first, second, rest = self.archives["1/zip"].split(b"raw", 2)
            self.archives["1/zip"] = first + b"raw" + second + b"war" + rest

        def undecompressible():
            packed = io.BytesIO()
            with zipfile.ZipFile(packed, "w", zipfile.ZIP_DEFLATED) as archive:
                archive.writestr("a", b"raw" * 100)
                data = archive.getinfo("a").header_offset + 30 + len("a")
            self.store(1, {})
            # 0xff starts a block of a type that DEFLATE does not have.
            self.archives["1/zip"] = packed.getvalue()[:data] + b"\xff" + packed.getvalue()[data + 1:]

        cases = {
            "nothing stored": lambda: None,
            "only a pull request stored some": lambda: self.store(1, {"a": b"raw"}, branch="other"),
            "GitHub does not answer": outage,
            "the archive is damaged": damaged,
            "a file cannot be decompressed": undecompressible,
            "no archive": lambda: (self.store(1, {"a": b"raw"}), self.archives.update({"1/zip": b"<html>"})),
            "too large": lambda: self.store(1, {"a": b"raw"}, size=stored.MAX_PACKED + 1),
        }
        for name, prepare in cases.items():
            with self.subTest(name):
                self.artifacts.clear()
                self.failures = 0
                prepare()
                # Without files on main, nothing is unread: an incomplete set may be stored.
                unread = "false" if name in ("nothing stored", "only a pull request stored some") else "true"
                self.assertEqual(self.run_main(), f"state=none\nunread={unread}\nrun_unread=false\n")
                self.assertIsNone(self.files())
        with patch.object(stored, "MAX_UNPACKED", 2):
            self.artifacts.clear()
            self.store(1, {"a": b"raw"})
            self.assertEqual(self.run_main(), "state=none\nunread=true\nrun_unread=false\n")
            self.assertIsNone(self.files())

    def test_files_that_are_there_are_kept(self):
        self.store(1, {"a": b"raw"})
        self.destination.mkdir(parents=True)
        # An empty folder is filled. `main` takes the age from the computer's clock, and NOW is a fixed day.
        self.assertRegex(self.run_main(), r"\Astate=(fresh|old)\nunread=false\nrun_unread=false\n\Z")
        self.assertEqual(self.files(), {"a": b"raw"})
        (self.destination / "a").write_bytes(b"mine")
        self.assertEqual(self.run_main(), "state=none\nunread=true\nrun_unread=true\n")
        self.assertEqual(self.files(), {"a": b"mine"})


class PackageManifestTests(unittest.TestCase):
    def test_a_readable_namesake_cannot_hide_an_unreadable_decoder(self):
        manifest = '[workspace]\nmembers = ["crates/crw"]\nexclude = ["fixtures/crw"]\n'
        lock = 'version = 4\n[[package]]\nname = "craft-crw"\nversion = "0.1.0"\n'
        decoder = "crates/crw/src/lib.rs"
        manifests = {
            "Cargo.toml": manifest,
            "crates/crw/Cargo.toml": '[package]\nname = "craft-crw"\n[unterminated\n',
            "fixtures/crw/Cargo.toml": '[package]\nname = "craft-crw"\nversion = "0.1.0"\n',
        }

        def git(_root, command, *arguments, **_options):
            if command == "show":
                return lock if arguments[0].endswith(":Cargo.lock") else manifest
            if command == "grep":
                commit = arguments[arguments.index("--") - 1]
                return "".join(f"{commit}:{path}\0{line}\n"
                               for path, text in manifests.items() for line in text.splitlines())
            if command == "diff":
                return f"{decoder}\0" if ":(literal)crates/crw" in arguments else ""
            self.fail(f"unexpected git command {command}")

        with patch.object(package, "git", side_effect=git):
            self.assertIn(decoder, package.changes(SCRIPTS.parent, "craft-crw", "HEAD^1", []))


class PackageTests(unittest.TestCase):
    """package-changed.py on a small workspace: `app` needs `helper` (local) and `dep`, which needs `deep`. `other` needs
    `far`."""

    MANIFEST = """[workspace]
members = ["crates/app", "crates/other"]
[workspace.dependencies]
dep = "1"
renamed = { package = "deep", version = "1" }
far = "1"
[profile.release]
opt-level = 3
"""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.git("init", "--quiet")
        self.base = {
            "Cargo.toml": self.MANIFEST,
            "Cargo.lock": self.lock(),
            **{f"{path}/Cargo.toml": f'[package]\nname = "{name}"\n'
               for name, path in (("app", "crates/app"), ("other", "crates/other"), ("helper", "vendor/help"))},
            "crates/app/src/lib.rs": "", "crates/other/src/lib.rs": "", "vendor/help/lib.rs": "", "scripts/get.py": "",
        }
        self.commit(self.base)

    def git(self, *arguments):
        names = {f"GIT_{who}_{what}": "a@example.invalid" for who in ("AUTHOR", "COMMITTER") for what in ("NAME", "EMAIL")}
        environment = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "commit.gpgsign=false", *arguments], cwd=self.root,
                       env={**environment, **names}, check=True, capture_output=True)

    def commit(self, files):
        """A commit of exactly these files."""
        for path in self.root.iterdir():
            if path.name != ".git":
                shutil.rmtree(path) if path.is_dir() else path.unlink()
        for path, text in files.items():
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            (self.root / path).write_text(text, encoding="utf-8", newline="\n")
        self.git("add", "--all")
        self.git("commit", "--quiet", "--allow-empty", "--message", "files")

    @staticmethod
    def lock(deep="1.0.0", far="1.0.0", second_deep=False):
        """Cargo.lock. With a second version of `deep`, which `other` needs, each dependency on it names the version."""
        version = f" {deep}" if second_deep else ""
        packages = [
            ("app", "0.1.0", ["dep", "helper"]), ("helper", "0.1.0", []), ("dep", "1.0.0", [f"deep{version}"]),
            ("deep", deep, []), ("other", "0.1.0", ["far", *(["deep 9.0.0"] if second_deep else [])]), ("far", far, []),
            *([("deep", "9.0.0", [])] if second_deep else []),
        ]
        text = "version = 4\n"
        for name, number, needs in packages:
            text += f'[[package]]\nname = "{name}"\nversion = "{number}"\n'
            if name not in ("app", "helper", "other"):
                text += f'source = "registry"\nchecksum = "{name}{number}"\n'
            text += f"dependencies = {json.dumps(needs)}\n"
        return text

    def changes(self, files, package_name="app", base="HEAD^1"):
        self.commit({**self.base, **files})
        found = package.changes(self.root, package_name, base, ["scripts/get.py"])
        self.commit(self.base)
        return found

    def test_a_change_that_cannot_reach_the_package_is_none(self):
        cases = {
            "nothing": {},
            "another package of Cargo.lock": {"Cargo.lock": self.lock(far="2.0.0")},
            "a second version for another package": {"Cargo.lock": self.lock(second_deep=True)},
            "a new member": {"Cargo.toml": self.MANIFEST.replace('"crates/other"', '"crates/other", "crates/new"')},
            "another package is excluded": {"Cargo.toml": self.MANIFEST.replace("members", 'exclude = ["crates/other"]\nmembers')},
            "a dependency line of another package": {"Cargo.toml": self.MANIFEST.replace('far = "1"', 'far = "2"')},
            "a file of another package": {"crates/other/src/lib.rs": "// new"},
            "a folder whose name starts the same": {"crates/app-more/lib.rs": "// new"},
        }
        for name, files in cases.items():
            with self.subTest(name):
                self.assertEqual(self.changes(files), [])

    def test_a_change_that_can_reach_the_package_is_named(self):
        setting = ["Cargo.toml: a setting that reaches the package"]
        cases = {
            "its own file": ({"crates/app/src/lib.rs": "// new"}, ["crates/app/src/lib.rs"]),
            "a file of a local dependency": ({"vendor/help/lib.rs": "// new"}, ["vendor/help/lib.rs"]),
            # `dep` is named too, since it now needs another `deep`.
            "a dependency of a dependency": ({"Cargo.lock": self.lock(deep="1.0.1")},
                                             ["Cargo.lock: deep 1.0.0", "Cargo.lock: deep 1.0.1", "Cargo.lock: dep 1.0.0"]),
            "other bytes of the same version": ({"Cargo.lock": self.lock().replace("dep1.0.0", "dep-again")},
                                                ["Cargo.lock: dep 1.0.0"]),
            "a dependency line": ({"Cargo.toml": self.MANIFEST.replace('dep = "1"', 'dep = { version = "1", features = ["x"] }')},
                                  setting),
            "a renamed dependency line": ({"Cargo.toml": self.MANIFEST.replace('"deep", version = "1"', '"deep", version = "1.0"')},
                                          setting),
            "a profile": ({"Cargo.toml": self.MANIFEST.replace("opt-level = 3", "opt-level = 1")}, setting),
            "it is excluded": ({"Cargo.toml": self.MANIFEST.replace("members", 'exclude = ["./crates/app/"]\nmembers')}, setting),
            "a folder above a local dependency is excluded": (
                {"Cargo.toml": self.MANIFEST.replace("members", 'exclude = ["vendor"]\nmembers')}, setting),
            "it is no member": ({"Cargo.toml": self.MANIFEST.replace('"crates/app", ', "")}, setting),
            "a path of the command": ({"scripts/get.py": "# new"}, ["scripts/get.py"]),
            "the settings of cargo": ({".cargo/config.toml": "# new"}, [".cargo/config.toml"]),
        }
        for name, (files, expected) in cases.items():
            with self.subTest(name):
                self.assertEqual(self.changes(files), expected)

    def test_a_package_is_found_by_its_parsed_name(self):
        new = {"crates/app/src/lib.rs": "// new"}
        for manifest in ('[package]\n"name" = "app"\n', 'package.name = "app"', "[package]\r\nname = '''app'''\r\n"):
            with self.subTest(manifest=manifest):
                # The second manifest is a template that is not TOML.
                self.base |= {"crates/app/Cargo.toml": manifest, "crates/a-template/Cargo.toml": "{{ name }}\n"}
                self.commit(self.base)
                self.assertEqual(self.changes(new), list(new))

    def test_a_manifest_that_cannot_be_read_counts_as_a_change(self):
        self.base["vendor/help/Cargo.toml"] = '[package]\nname = "helper"\nmetadata = {\n  a = not TOML\n}\n'
        self.commit(self.base)
        self.assertEqual(self.changes({}), [f"{commit} has no readable Cargo.toml of helper" for commit in ("HEAD", "HEAD^1")])

    def test_the_git_configuration_of_the_user_does_not_matter(self):
        for key, value in (("grep.lineNumber", "true"), ("grep.column", "true"), ("color.ui", "always")):
            self.git("config", key, value)
        self.assertEqual(self.changes({}), [])
        self.assertEqual(self.changes({"vendor/help/lib.rs": "// new"}), ["vendor/help/lib.rs"])

    def test_a_removed_file_is_a_change(self):
        self.commit({path: text for path, text in self.base.items() if path != "crates/app/src/lib.rs"})
        self.assertEqual(package.changes(self.root, "app", "HEAD^1", []), ["crates/app/src/lib.rs"])

    def test_a_base_that_cannot_be_read_counts_as_a_change(self):
        found = self.changes({}, base="0" * 40)
        self.assertEqual(len(found), 1)
        self.assertIn("cannot be read", found[0])

    def test_an_unknown_package_is_an_error(self):
        with self.assertRaisesRegex(ValueError, "no package nothing"):
            self.changes({}, package_name="nothing")

    def test_the_answer_is_written_for_the_workflow(self):
        for reasons, changed in (([], "false"), (["Cargo.lock: dep 1.0.0"], "true")):
            with self.subTest(changed=changed):
                output, summary = self.root / "output", self.root / "summary"
                output.unlink(missing_ok=True)
                summary.unlink(missing_ok=True)
                with (patch.object(package, "changes", return_value=reasons), patch.object(sys, "stdout", io.StringIO()),
                      patch.object(sys, "argv", ["changed", "app", "HEAD^1"]),
                      patch.dict(os.environ, {"GITHUB_OUTPUT": str(output), "GITHUB_STEP_SUMMARY": str(summary)})):
                    package.main()
                self.assertEqual(output.read_text(encoding="utf-8"), f"changed={changed}\n")
                self.assertEqual("Cargo.lock: dep 1.0.0" in summary.read_text(encoding="utf-8"), bool(reasons))


class CrwWorkflowTests(unittest.TestCase):
    def test_the_crw_decoder_reaches_its_dependencies_and_not_every_package(self):
        root = SCRIPTS.parent
        found = package.closure(package.toml_at(root, "HEAD", "Cargo.lock"), "craft-crw")
        names = {name for name, _, _ in found}
        self.assertLessEqual({"craft-crw", "thiserror", "sha2", "digest"}, names)
        self.assertNotIn("craft-heif", names)
        folders = package.folders(root, "HEAD", {name for name, _, source in found if not source})
        self.assertIn("crates/crw", folders)
        self.assert_workflow_covers_dependencies(folders)

    def test_workflow_filters_do_not_require_unreadable_manifests(self):
        manifests = 'HEAD:crates/crw/Cargo.toml\0[package]\nHEAD:crates/crw/Cargo.toml\0name = "craft-crw"\n'
        manifests += "HEAD:crates/a-template/Cargo.toml\0{{ name }}\n"
        with patch.object(package, "git", return_value=manifests):
            folders = package.folders(SCRIPTS.parent, "HEAD", {"craft-crw"})
        self.assertIsNone(folders["crates/a-template"])
        self.assert_workflow_covers_dependencies(folders)

    def assert_workflow_covers_dependencies(self, folders):
        workflow = (SCRIPTS.parent / ".github/workflows/crw.yml").read_text(encoding="utf-8")
        filters = [json.loads(line) for line in re.findall(r"^    paths: (\[.*\])$", workflow, flags=re.M)]
        self.assertEqual(len(filters), 2)
        required = {f"{folder}/**" for folder, name in folders.items() if name is not None}
        required |= {".cargo/**", "rust-toolchain*"}
        for paths in filters:
            self.assertLessEqual(required, set(paths))


if __name__ == "__main__":
    unittest.main()
