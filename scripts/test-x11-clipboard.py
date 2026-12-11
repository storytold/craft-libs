#!/usr/bin/env python3
"""Run the native clipboard test on an isolated Xvfb display."""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys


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
test = None
try:
    display = server.stdout.readline().strip()
    if not display.isdecimal():
        raise RuntimeError("Xvfb did not announce an isolated display.")
    environment = dict(os.environ)
    environment.pop("WAYLAND_DISPLAY", None)
    environment.pop("XDG_RUNTIME_DIR", None)
    environment["XDG_SESSION_TYPE"] = "x11"
    environment["DISPLAY"] = environment["CRAFT_X11_TEST_DISPLAY"] = ":" + display
    test = subprocess.Popen(
        [binary, "--ignored", "--exact", test_name, "--nocapture"],
        cwd=root,
        env=environment,
        start_new_session=True,
    )
    try:
        result = test.wait(timeout=120)
    except subprocess.TimeoutExpired:
        server.terminate()
        server.wait(timeout=10)
        try:
            test.wait(timeout=10)
        except subprocess.TimeoutExpired:
            os.killpg(test.pid, signal.SIGKILL)
            test.wait()
        print("The native clipboard test exceeded its runner watchdog; the isolated X server was stopped.", file=sys.stderr)
        result = 124
finally:
    if server.poll() is None:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
    if test is not None and test.poll() is None:
        os.killpg(test.pid, signal.SIGKILL)
        test.wait()
raise SystemExit(result)
