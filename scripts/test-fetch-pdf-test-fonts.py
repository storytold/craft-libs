#!/usr/bin/env python3
"""Exercise fixture-download retries and the second source without network access."""

import hashlib
import http.client
import importlib.util
import io
import json
from pathlib import Path
import ssl
import subprocess
import sys
import unittest
from unittest.mock import MagicMock, patch
import urllib.error

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("fetch_pdf_fonts", Path(__file__).with_name("fetch-pdf-test-fonts.py"))
fetcher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fetcher)
URL = "https://example.invalid/font.ttf"


class FetchTests(unittest.TestCase):
    def setUp(self):
        # The stubbed failures stay out of the CI log, where they would read as real ones.
        stdout = patch.object(sys, "stdout", new_callable=io.StringIO)
        self.output = stdout.start()
        self.addCleanup(stdout.stop)

    def test_success_needs_no_retry(self):
        with patch.object(fetcher.urllib.request, "urlopen", return_value=io.BytesIO(b"font")) as request:
            with patch.object(fetcher.time, "sleep") as sleep:
                self.assertEqual(fetcher.fetch(URL), b"font")
                request.assert_called_once_with(URL, timeout=60)
                sleep.assert_not_called()

    def test_transient_failures_retry_then_succeed(self):
        errors = [
            urllib.error.HTTPError(URL, 429, "rate limit", {}, None),
            urllib.error.HTTPError(URL, 503, "unavailable", {}, None),
            urllib.error.URLError("temporary DNS failure"),
            TimeoutError("timed out"),
            ConnectionResetError("reset"),
        ]
        for error in errors:
            if isinstance(error, urllib.error.HTTPError):
                self.addCleanup(error.close)
            with self.subTest(error=error):
                with patch.object(fetcher.urllib.request, "urlopen", side_effect=[error, io.BytesIO(b"font")]) as request:
                    with patch.object(fetcher.time, "sleep") as sleep:
                        self.assertEqual(fetcher.fetch(URL), b"font")
                        self.assertEqual(request.call_count, 2)
                        self.assertTrue(5 <= sleep.call_args.args[0] <= 6)

    def test_permanent_http_error_is_not_retried(self):
        error = urllib.error.HTTPError(URL, 404, "missing", {}, None)
        self.addCleanup(error.close)
        with patch.object(fetcher.urllib.request, "urlopen", side_effect=error) as request:
            with patch.object(fetcher.time, "sleep") as sleep:
                with self.assertRaises(urllib.error.HTTPError):
                    fetcher.fetch(URL)
                self.assertEqual(request.call_count, 1)
                sleep.assert_not_called()
        self.assertEqual(self.output.getvalue(), f"Attempt 1 of 7 for {URL} failed: HTTP Error 404: missing\n")

    def test_each_failed_attempt_is_printed_before_its_wait(self):
        busy = urllib.error.HTTPError(URL, 503, "Backend.max_conn reached", {}, None)
        self.addCleanup(busy.close)
        printed = []
        with patch.object(fetcher.urllib.request, "urlopen", side_effect=[busy, TimeoutError("timed out"), io.BytesIO(b"font")]):
            with patch.object(fetcher.random, "uniform", return_value=0):
                with patch.object(fetcher.time, "sleep", side_effect=lambda _: printed.append(self.output.getvalue())):
                    self.assertEqual(fetcher.fetch(URL), b"font")
        first = f"Attempt 1 of 7 for {URL} failed: HTTP Error 503: Backend.max_conn reached\nTrying again in 5 s\n"
        second = f"Attempt 2 of 7 for {URL} failed: timed out\nTrying again in 10 s\n"
        self.assertEqual(printed, [first, first + second])
        self.assertEqual(self.output.getvalue(), first + second)

    def test_transient_failure_stops_after_seven_attempts(self):
        error = urllib.error.URLError("unavailable")
        with patch.object(fetcher.urllib.request, "urlopen", side_effect=error) as request:
            with patch.object(fetcher.time, "sleep") as sleep:
                with self.assertRaises(urllib.error.URLError):
                    fetcher.fetch(URL)
                self.assertEqual(request.call_count, 7)
                delays = [call.args[0] for call in sleep.call_args_list]
                self.assertEqual(len(delays), 6)
                for delay, floor in zip(delays, [5, 10, 20, 40, 60, 60]):
                    self.assertTrue(floor <= delay <= floor + 1)
        self.assertTrue(self.output.getvalue().endswith(f"Attempt 7 of 7 for {URL} failed: <urlopen error unavailable>\n"))

    def test_retry_after_header_is_honoured_and_capped(self):
        for header, floor, ceiling in [("30", 30, 31), ("9999", 120, 121), ("soon", 5, 6)]:
            with self.subTest(header=header):
                error = urllib.error.HTTPError(URL, 429, "rate limit", {"Retry-After": header}, None)
                self.addCleanup(error.close)
                with patch.object(fetcher.urllib.request, "urlopen", side_effect=[error, io.BytesIO(b"font")]):
                    with patch.object(fetcher.time, "sleep") as sleep:
                        self.assertEqual(fetcher.fetch(URL), b"font")
                        self.assertTrue(floor <= sleep.call_args.args[0] <= ceiling)

    def test_response_read_remains_bounded(self):
        class Response(io.BytesIO):
            def read(self, size=-1):
                self.size = size
                return super().read(size)

        response = Response(b"font")
        with patch.object(fetcher.urllib.request, "urlopen", return_value=response):
            self.assertEqual(fetcher.fetch(URL), b"font")
        self.assertEqual(response.size, 16 * 1024 * 1024 + 1)


    def test_retry_after_http_date_is_honoured(self):
        from datetime import datetime, timedelta, timezone
        from email.utils import format_datetime
        from unittest.mock import MagicMock
        when = datetime(2026, 12, 24, 12, 1, 30, tzinfo=timezone.utc)
        error = urllib.error.HTTPError(URL, 429, "rate limit", {"Retry-After": format_datetime(when)}, None)
        self.addCleanup(error.close)
        fixed = MagicMock()
        fixed.now.return_value = when - timedelta(seconds=90)
        with patch.object(fetcher, "datetime", fixed):
            with patch.object(fetcher.urllib.request, "urlopen", side_effect=[error, io.BytesIO(b"font")]):
                with patch.object(fetcher.time, "sleep") as sleep:
                    self.assertEqual(fetcher.fetch(URL), b"font")
                    self.assertTrue(90 <= sleep.call_args.args[0] <= 91)


COMMIT = "0123456789abcdef0123456789abcdef01234567"
PINNED = f"https://raw.githubusercontent.com/google/fonts/{COMMIT}/ofl/thai/Thai%5Bwdth%2Cwght%5D.ttf"
FONT_SHA256 = hashlib.sha256(b"font").hexdigest()


class SourceTests(unittest.TestCase):
    def setUp(self):
        stdout = patch.object(sys, "stdout", new_callable=io.StringIO)
        self.output = stdout.start()
        self.addCleanup(stdout.stop)
        self.sleep = self.stub(fetcher.time, "sleep")
        self.request = self.stub(fetcher.urllib.request, "urlopen")
        self.git = self.stub(fetcher.subprocess, "run", side_effect=self.serve_blob(b"font"))

    def stub(self, target, name, **options):
        patcher = patch.object(target, name, **options)
        self.addCleanup(patcher.stop)
        return patcher.start()

    def serve_blob(self, data):
        def run(command, stdout, **_):
            if "cat-file" in command:
                stdout.write(data)
            return subprocess.CompletedProcess(command, 0)

        return run

    def busy(self):
        error = urllib.error.HTTPError(PINNED, 503, "Backend.max_conn reached", {}, None)
        self.addCleanup(error.close)
        return error

    def test_a_busy_host_is_replaced_by_git_at_the_same_commit(self):
        self.request.side_effect = self.busy()
        self.assertEqual(fetcher.fetch_verified("Thai.ttf", PINNED, FONT_SHA256), b"font")
        self.assertEqual(self.request.call_count, 3)
        commands = [call.args[0][3 + len(fetcher.GIT_OPTIONS):] for call in self.git.call_args_list]
        self.assertEqual(
            commands,
            [
                ["init", "--quiet"],
                ["remote", "add", "origin", "https://github.com/google/fonts"],
                ["fetch", "--quiet", "--depth=1", "--filter=tree:0", "origin", COMMIT],
                ["cat-file", "blob", f"{COMMIT}:ofl/thai/Thai[wdth,wght].ttf"],
            ],
        )

    def test_git_uses_only_its_own_repository_https_and_a_file(self):
        repository = {"GIT_DIR": "caller/.git", "GIT_WORK_TREE": "caller", "GIT_INDEX_FILE": "caller/.git/index"}
        with patch.dict(fetcher.os.environ, repository):
            self.assertEqual(fetcher.fetch_with_git("https://github.com/google/fonts", COMMIT, "Thai.ttf"), b"font")
        self.assertEqual(self.git.call_count, 4)
        for call in self.git.call_args_list:
            self.assertEqual(repository.keys() & call.kwargs["env"].keys(), set())
            self.assertIn("protocol.allow=never", call.args[0])
            self.assertIn("protocol.https.allow=always", call.args[0])
            # A pipe held open by a child of git would outlast the timeout.
            self.assertNotEqual(call.kwargs["stdout"], subprocess.PIPE)

    def test_a_download_cut_off_in_the_body_is_replaced_by_git(self):
        for error in (ssl.SSLError(1, "record layer failure"), http.client.IncompleteRead(b"fo", 2)):
            with self.subTest(error=type(error).__name__):
                response = MagicMock()
                response.__enter__.return_value.read.side_effect = error
                self.request.side_effect = [response]
                self.assertEqual(fetcher.fetch_verified("Thai.ttf", PINNED, FONT_SHA256), b"font")

    def test_a_host_that_answers_needs_no_git(self):
        self.request.return_value = io.BytesIO(b"font")
        self.assertEqual(fetcher.fetch_verified("Thai.ttf", PINNED, FONT_SHA256), b"font")
        self.git.assert_not_called()
        self.assertEqual(self.output.getvalue(), "")

    def test_wrong_bytes_from_every_source_are_refused(self):
        self.request.side_effect = lambda *_, **__: io.BytesIO(b"error page")
        self.git.side_effect = self.serve_blob(b"another font")
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch: Thai.ttf"):
            fetcher.fetch_verified("Thai.ttf", PINNED, FONT_SHA256)
        self.assertEqual(self.output.getvalue().count("SHA-256 mismatch"), 2)

    def test_the_url_gets_every_attempt_when_git_fails_too(self):
        self.git.side_effect = subprocess.CalledProcessError(128, ["git", "fetch"])
        self.request.side_effect = [self.busy() for _ in range(3 + 6)] + [io.BytesIO(b"font")]
        self.assertEqual(fetcher.fetch_verified("Thai.ttf", PINNED, FONT_SHA256), b"font")
        self.assertEqual(self.request.call_count, 3 + 7)

    def test_a_missing_or_stalled_git_leaves_the_url(self):
        for error in (FileNotFoundError("git"), subprocess.TimeoutExpired(["git", "fetch"], 120)):
            with self.subTest(error=type(error).__name__):
                self.git.side_effect = error
                self.request.side_effect = [self.busy() for _ in range(3)] + [io.BytesIO(b"font")]
                self.assertEqual(fetcher.fetch_verified("Thai.ttf", PINNED, FONT_SHA256), b"font")

    def test_only_a_file_pinned_to_a_commit_is_read_with_git(self):
        for url in (URL, PINNED.replace(COMMIT, "main"), PINNED.replace("https:", "http:")):
            self.assertIsNone(fetcher.git_source(url))
        self.request.side_effect = urllib.error.URLError("unavailable")
        with self.assertRaises(urllib.error.URLError):
            fetcher.fetch_verified("font.ttf", URL, FONT_SHA256)
        self.assertEqual(self.request.call_count, 7)
        self.git.assert_not_called()

    def test_every_pinned_fixture_has_a_second_source(self):
        manifest = Path(__file__).resolve().parent.parent / "crates/pdf/tests/fonts.json"
        for fixture in json.loads(manifest.read_text(encoding="utf-8")):
            with self.subTest(name=fixture["name"]):
                self.assertIsNotNone(fetcher.git_source(fixture["source"]))


if __name__ == "__main__":
    unittest.main()
