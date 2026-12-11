import importlib.util
import io
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import Mock, patch


spec = importlib.util.spec_from_file_location("clipboard_runner", Path(__file__).with_name("test-x11-clipboard.py"))
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class RunnerTests(unittest.TestCase):
    def test_authority_is_isolated_from_inherited_fifo_or_absent_path(self):
        import tempfile
        for inherited in [{"XAUTHORITY": "/inherited/fifo", "WAYLAND_DISPLAY": "wayland-1", "XDG_RUNTIME_DIR": "/runtime"}, {}]:
            with self.subTest(inherited=inherited), tempfile.TemporaryDirectory() as directory:
                with patch.dict(runner.os.environ, inherited, clear=True):
                    environment = runner.isolated_environment("7", directory)
                self.assertEqual(environment["DISPLAY"], ":7")
                self.assertEqual(environment["CRAFT_X11_TEST_DISPLAY"], ":7")
                self.assertEqual(environment["XAUTHORITY"], str(Path(directory) / "missing-authority"))
                self.assertFalse(Path(environment["XAUTHORITY"]).exists())
                self.assertNotIn("WAYLAND_DISPLAY", environment)
                self.assertNotIn("XDG_RUNTIME_DIR", environment)

    def test_expired_readiness_does_not_read_the_pipe(self):
        pipe = Mock()
        pipe.readline.return_value = "1\n"
        with patch.object(runner.time, "monotonic", return_value=20):
            self.assertIsNone(runner.wait_for_display(pipe, 10))
        pipe.readline.assert_not_called()

    def test_a_partial_display_line_cannot_extend_the_deadline(self):
        pipe = Mock()
        pipe.fileno.return_value = 17
        pipe.readline.return_value = "1\n"
        selector = Mock()
        selector.select.return_value = [(17, 1)]
        factory = Mock()
        factory.return_value.__enter__ = Mock(return_value=selector)
        factory.return_value.__exit__ = Mock(return_value=False)
        with patch.object(runner.time, "monotonic", side_effect=[0, 0, 11]), \
                patch.object(runner.selectors, "DefaultSelector", factory), \
                patch.object(runner.os, "set_blocking", create=True), \
                patch.object(runner.os, "read", return_value=b"1"):
            self.assertIsNone(runner.wait_for_display(pipe, 10))
        pipe.readline.assert_not_called()

    def test_a_slow_server_shutdown_preserves_the_watchdog_result(self):
        server = Mock()
        server.poll.return_value = None
        server.wait.side_effect = [subprocess.TimeoutExpired("Xvfb", 10), -9]
        test = Mock()
        test.wait.side_effect = [subprocess.TimeoutExpired("native-test", 120), 101]
        test.poll.return_value = 101
        with patch.object(runner.subprocess, "Popen", return_value=test), patch.object(runner.sys, "stderr", io.StringIO()):
            self.assertEqual(runner.run_test("binary", server, {}, "."), 124)
        server.kill.assert_called_once()
        self.assertEqual(server.wait.call_count, 2)


if __name__ == "__main__":
    unittest.main(testRunner=unittest.TextTestRunner(stream=sys.stdout))
