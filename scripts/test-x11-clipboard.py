#!/usr/bin/env python3
"""Run the native clipboard test on an isolated Xvfb display."""

import json
import os
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import time
import tempfile


def wait_for_display(pipe, end):
    if time.monotonic() >= end:
        return None
    fd = pipe.fileno()
    os.set_blocking(fd, False)
    line = bytearray()
    with selectors.DefaultSelector() as ready:
        ready.register(fd, selectors.EVENT_READ)
        while True:
            remaining = end - time.monotonic()
            if remaining <= 0 or not ready.select(remaining):
                return None
            try:
                chunk = os.read(fd, 64)
            except BlockingIOError:
                continue
            if not chunk or time.monotonic() >= end:
                return None
            line.extend(chunk)
            if len(line) > 64:
                return None
            if b"\n" in line:
                try:
                    return line.split(b"\n", 1)[0].decode("ascii").strip()
                except UnicodeDecodeError:
                    return None


def stop_server(server):
    if server.poll() is None:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()


def run_test(binary, server, environment, root):
    test_name = "clipboard::offer::unix::x11_tests::native_x11_formats_and_grab_recovery"
    test = subprocess.Popen(
        [binary, "--ignored", "--exact", test_name, "--nocapture"],
        cwd=root,
        env=environment,
        start_new_session=True,
    )
    try:
        try:
            return test.wait(timeout=120)
        except subprocess.TimeoutExpired:
            stop_server(server)
            try:
                test.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(test.pid, signal.SIGKILL)
                test.wait()
            print("The native clipboard test exceeded its runner watchdog; the isolated X server was stopped.", file=sys.stderr)
            return 124
    finally:
        if test.poll() is None:
            os.killpg(test.pid, signal.SIGKILL)
            test.wait()


def isolated_environment(display, directory):
    environment = dict(os.environ)
    environment.pop("WAYLAND_DISPLAY", None)
    environment.pop("XDG_RUNTIME_DIR", None)
    environment["XDG_SESSION_TYPE"] = "x11"
    environment["DISPLAY"] = environment["CRAFT_X11_TEST_DISPLAY"] = ":" + display
    environment["XAUTHORITY"] = str(Path(directory) / "missing-authority")
    return environment


def main():
    root = Path(__file__).resolve().parent.parent
    build = subprocess.Popen(
        ["cargo", "test", "--locked", "-p", "craft-platform", "--features", "clipboard-system", "--lib", "--no-run", "--message-format=json"],
        cwd=root,
        stdout=subprocess.PIPE,
        text=True,
    )
    binary = None
    for line in build.stdout:
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message.get("executable") and message["target"]["name"] == "craft_platform":
            binary = message["executable"]
        elif message.get("reason") == "compiler-message":
            print(message["message"].get("rendered", ""), file=sys.stderr, end="")
    if build.wait() != 0 or binary is None:
        raise SystemExit("The native clipboard test did not build.")
    test_name = "clipboard::offer::unix::x11_tests::native_x11_formats_and_grab_recovery"
    if test_name + ": test" not in subprocess.check_output([binary, "--list"], text=True):
        raise SystemExit("The native clipboard test is unavailable on this platform.")
    server = subprocess.Popen(
        ["Xvfb", "-displayfd", "1", "-screen", "0", "640x480x24", "-nolisten", "tcp", "-ac"],
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        display = wait_for_display(server.stdout, time.monotonic() + 30)
        if not display or not display.isdecimal():
            raise RuntimeError("Xvfb did not announce an isolated display before the startup deadline.")
        with tempfile.TemporaryDirectory(prefix="craft-x11-runner-") as directory:
            return run_test(binary, server, isolated_environment(display, directory), root)
    finally:
        stop_server(server)


if __name__ == "__main__":
    raise SystemExit(main())
