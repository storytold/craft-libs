#!/usr/bin/env python3
"""Run one cargo command and fail when it prints a warning.

    python scripts/ci-deny-warnings.py [--allow NAME]... cargo clippy --workspace --locked

`-- -D warnings` reaches rustc and clippy only. Cargo's own warnings (an unused dependency, an unknown
manifest key, a `[patch]` entry nothing uses) leave the command at exit 0, and `--message-format=json`
does not carry them, so this reads what cargo prints. It passes cargo's output through and starts no
second build.

ALLOWED holds the warnings a command may print. A command names the entries it expects with `--allow`,
and it fails when one of them matches nothing, so an entry is removed once its warning is gone.
"""
import argparse
import os
import re
import subprocess
import sys

# name: (a pattern for the whole first line of the warning, why it stays)
ALLOWED = {
    "lints-cargo": (
        r"warning: [^`]+[/\\]Cargo\.toml: unused manifest key `lints\.cargo` \(may be supported in a future version\)",
        "Cargo 1.95, the minimum version, does not read [workspace.lints.cargo]; newer versions do",
    ),
}

# Cargo retries a failed download by itself, and the line says nothing about this repository.
RETRY = re.compile(r"warning: spurious network error \(\d+ (?:try|tries) remaining\): .*")
# The line that counts a package's warnings, and the one that follows a failed build.
COUNT = re.compile(r"warning: (?:`[^`]+` \(.+\) generated \d+ warnings?\b.*|build failed, waiting for other jobs to finish\.\.\.)")
HEADER = re.compile(r"warning(?:\[[^\]]+\])?: ")
LOCATION = re.compile(r"\s*--> (.+?:\d+(?::\d+)?)$")
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def find_warnings(lines):
    """The (first line, location or None) of each warning in cargo's output."""
    found = []
    open_warning = False
    for line in lines:
        line = ANSI.sub("", line).rstrip()
        if HEADER.match(line):
            open_warning = not (COUNT.fullmatch(line) or RETRY.fullmatch(line))
            if open_warning:
                found.append([line, None])
        elif line.startswith("error"):
            open_warning = False
        elif open_warning and found[-1][1] is None and (location := LOCATION.match(line)):
            found[-1][1] = location[1]
    return [tuple(warning) for warning in found]


def problems(warnings, allow):
    """What is wrong with a command that printed `warnings` and may print those `allow` names."""
    patterns = {name: re.compile(ALLOWED[name][0]) for name in allow}
    used = set()
    messages = []
    for line, location in dict.fromkeys(warnings):
        names = [name for name, pattern in patterns.items() if pattern.fullmatch(line)]
        used.update(names)
        if not names:
            messages.append(f"{location}: {line}" if location else line)
    for name in allow:
        if name not in used:
            messages.append(
                f"--allow {name}: no warning matches this entry any more. Remove it from the command, and from "
                "ALLOWED in scripts/ci-deny-warnings.py when no command names it.")
    return messages


def annotation(message):
    """The message as a GitHub Actions error, on one line."""
    return "::error::" + message.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--allow", action="append", default=[], choices=sorted(ALLOWED), metavar="NAME")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    if not args.command:
        parser.error("no command given")

    process = subprocess.Popen(args.command, stderr=subprocess.PIPE)
    lines = []
    for raw in process.stderr:
        sys.stderr.buffer.write(raw)
        sys.stderr.buffer.flush()
        lines.append(raw.decode("utf-8", "replace"))
    status = process.wait()
    if status:
        return status

    messages = problems(find_warnings(lines), args.allow)
    if not messages:
        return 0
    in_actions = os.environ.get("GITHUB_ACTIONS") == "true"
    for message in messages:
        print(annotation(message) if in_actions else f"error: {message}", file=sys.stderr)
    print(
        f"\n{len(messages)} warning problem(s) in: {' '.join(args.command)}\n"
        "Fix the cause in the file named above; the full text of each warning, with cargo's help, is in the output.\n"
        "For an unused dependency, remove it, or make it optional and enable it from the feature that uses it.\n"
        "Run the same command through scripts/ci-deny-warnings.py to check the fix.",
        file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
