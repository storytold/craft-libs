#!/usr/bin/env python3
"""Exercise fixture-download retries without network access."""

import importlib.util
import io
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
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


if __name__ == "__main__":
    unittest.main()
