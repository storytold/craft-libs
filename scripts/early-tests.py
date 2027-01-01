#!/usr/bin/env python3
"""Run one cargo-nextest command, then list the tests that passed but said that they skip something.

    python scripts/early-tests.py cargo nextest run --workspace --profile ci

A test that misses something where it runs, such as a program or a font, prints a line like `SKIPPED: ffmpeg not found` and
returns. nextest does not show what a passing test prints, so its log does not tell such a test from one that checked
everything. This script reads that output from nextest's JUnit report of the run.

The exit status is that of the command. After a run that passed it is 1 when a test misses something that the job itself
provides (PROVIDED). Whatever else a test can miss, such as ffmpeg or a display, is only listed. A failed build leaves no
report: then there is no list, and the exit status stays. A run without tests leaves one. A run that passed and left none
has no list either, and GitHub shows a warning.
"""
import argparse
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
from pathlib import Path
from xml.parsers import expat

# What the setup of a job can provide for its tests: the variable that it sets then, what it is, and the words with which a
# test says that it misses it. A job that does not set the variable only lists such a test.
# The first two come from the shared gate, for `craft-fonts-ref` and craft-i18n.rev, the others from scripts/ci-test-inputs.sh.
PROVIDED = (
    ("CRAFT_FONTS_DIR", "the craft-fonts faces", r"craft-fonts|CRAFT_FONTS_DIR"),
    ("CRAFT_I18N_DIR", "the translations", r"craft-i18n|CRAFT_I18N_DIR"),
    ("CRAFT_PSD_CORPUS", "the PhotoCraft corpora", r"CRAFT_PSD_CORPUS|corpus[/\\](?:psd|psd-tools|atn|exr|heif|pngsuite)\b"),
    ("CRAFT_PDF_TEST_FONT_DIR", "the PDF test fonts", r"CRAFT_PDF_TEST_FONT_DIR|craft-pdf-test-fonts"),
)
ANY_PROVIDED = re.compile("|".join(words for _, _, words in PROVIDED))
# The largest report that is read, in bytes. It has the output of every test that passed, a few hundred bytes for most.
LIMIT = 256 * 1024 * 1024
# The most characters of a test's line that are printed, and the most tests that an error names.
WIDTH, NAMED = 300, 10
HEAD = "Tests that passed but said that they skip something:"
NUMBER = re.compile(r"\d[\d,.]*")


class Unreadable(Exception):
    """A report that nextest did not write, or that is too large."""


def says_skip(line):
    """Whether a word of `line` is `skipped` or `skipping`, in any case, or `SKIP` in capitals, with or without punctuation
    behind it. A number before the word is the count of a test that ran, as in `3 skipped`, and so is one after it, as in
    `Skipped 3 modules`. After a colon comes the reason, which can start with a number. With `forbids skipping` the test
    kits fail a test that misses something that it requires. A test that passed only checks that message."""
    words = line.split()
    for at, word in enumerate(words):
        plain = word.rstrip(".,:;")
        if plain != "SKIP" and plain.lower() not in ("skipped", "skipping"):
            continue
        around = words[max(at - 1, 0):at] + ([] if word.endswith(":") else words[at + 1:at + 2])
        if not any(other == "forbids" or NUMBER.fullmatch(other) for other in around):
            return True
    return False


class Tests:
    """The tests of a report: how many ran, and the lines in which each one that passed says that it skips something."""

    def __init__(self):
        self.ran, self.early = 0, {}
        self.name, self.passed, self.lines, self.output = "", False, [], None

    def start(self, tag, attributes):
        if tag == "testcase":
            self.ran += 1
            self.name = f"{attributes.get('classname', '')} {attributes.get('name', '')}".strip()
            self.passed, self.lines = True, []
        elif tag in ("failure", "error"):
            self.passed = False
        elif tag in ("system-out", "system-err"):
            self.output = []

    def text(self, text):
        if self.output is not None:
            self.output.append(text)

    def end(self, tag):
        if tag in ("system-out", "system-err"):
            self.lines += filter(says_skip, "".join(self.output or ()).splitlines())
            self.output = None
        elif tag == "testcase" and self.passed and self.lines:
            # A line that a test prints several times counts once. One about something that a job can provide comes first.
            lines = dict.fromkeys(line.strip() for line in self.lines)
            self.early[self.name] = sorted(lines, key=lambda line: ANY_PROVIDED.search(line) is None)


def read(report, limit=LIMIT):
    """The Tests of the JUnit report in the file `report`. FileNotFoundError when there is none."""
    size = report.stat().st_size
    if size > limit:
        raise Unreadable(f"it has {size} bytes, over the limit of {limit}")

    def declared(*_):
        raise Unreadable("it has a document type, which can define entities")

    tests, parser = Tests(), expat.ParserCreate()
    parser.buffer_text = True
    parser.StartDoctypeDeclHandler = declared
    parser.StartElementHandler, parser.EndElementHandler, parser.CharacterDataHandler = tests.start, tests.end, tests.text
    try:
        with report.open("rb") as file:
            # XML does not allow U+FFFE and U+FFFF, and nextest writes them when a test prints them. They are read as `?`. No
            # other character has these bytes, and no line ends inside a character.
            for line in file:
                parser.Parse(line.replace(b"\xef\xbf\xbe", b"?").replace(b"\xef\xbf\xbf", b"?"))
        parser.Parse(b"", True)
    except expat.ExpatError as error:
        raise Unreadable(f"it is no complete XML: {error}") from None
    return tests


def missed(tests, environment):
    """(what it is, its variable, the tests that miss it) for everything that `environment` provides and a test misses."""
    for variable, what, words in PROVIDED:
        names = sorted(name for name, lines in tests.early.items() if any(re.search(words, line) for line in lines))
        if environment.get(variable) and names:
            yield what, variable, names


def plain(text, limit=WIDTH):
    """`text` as one line of printable characters, cut to `limit`. GitHub runs `##[command]` anywhere in a line."""
    line = "".join(c if c.isprintable() else "?" for c in " ".join(text.split())).replace("##[", "# #[")
    return line if len(line) <= limit else line[:limit - 3] + "..."


def listing(tests):
    """The lines that name the tests. Each starts with the name of a package, so none can start with `::command::`."""
    if not tests.early:
        return [f"{HEAD} none of {tests.ran}"]
    lines = [f"{HEAD} {len(tests.early)} of {tests.ran}"]
    for name, (said, *others) in sorted(tests.early.items()):
        more = f" (and {len(others)} other line{'s' * (len(others) > 1)})" if others else ""
        lines.append(f"  {plain(name)}: {plain(said)}{more}")
    return lines


def problem(what, variable, names):
    """The text of an error about `names`, the tests that miss `what`."""
    more = f" and {len(names) - NAMED} more" if len(names) > NAMED else ""
    count = "1 test misses" if len(names) == 1 else f"{len(names)} tests miss"
    return f"{count} {what}, which this job provides ({variable}): {', '.join(map(plain, names[:NAMED]))}{more}"


def with_report(command, folder):
    """`command` with the setting with which nextest writes its report to `folder`, and the path of the report. None when it
    has no `nextest run`. Every profile inherits the setting. nextest prefers .config/nextest.toml, so that file sets no
    `junit`."""
    after = command[command.index("nextest"):] if "nextest" in command else []
    if "run" not in after:
        return None
    at = len(command) - len(after) + after.index("run") + 1
    report, settings = folder / "junit.xml", folder / "nextest.toml"
    # A JSON string is a TOML string too.
    path = json.dumps(str(report), ensure_ascii=False)
    settings.write_text(f"[profile.default.junit]\npath = {path}\nstore-success-output = true\nstore-failure-output = false\n",
                        encoding="utf-8")
    return [*command[:at], "--tool-config-file", f"craft-early-tests:{settings}", *command[at:]], report


def run(command):
    """The exit status of `command`. An interrupt from the terminal reaches nextest too, which stops its tests and writes its
    report, so this waits for it. The command does not inherit the handler, as it would SIG_IGN."""
    signal.signal(signal.SIGINT, lambda *_: None)
    status = subprocess.run(command).returncode
    # As a shell does: 128 and the number of the signal that ended the command.
    return status if status >= 0 else 128 - status


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", nargs=argparse.REMAINDER, help="a command with `nextest run`, such as `timeout 60 cargo nextest run`")
    arguments = parser.parse_args(arguments)
    on_github = os.environ.get("GITHUB_ACTIONS") == "true"
    error = "::error::" if on_github else "error: "
    sys.stdout.reconfigure(encoding="utf-8")

    with tempfile.TemporaryDirectory(prefix="craft-early-tests-", ignore_cleanup_errors=True) as folder:
        made = with_report(arguments.command, Path(folder).resolve())
        if made is None:
            parser.error("expected a command with `nextest run`")
        command, report = made
        status = run(command)
        try:
            tests = read(report)
        except FileNotFoundError:
            warning = "::warning::" if on_github and status == 0 else ""
            print(f"{warning}nextest wrote no report of its tests, so the ones that skip something are not listed.")
            return status
        except Unreadable as reason:
            print(f"{error}The tests that skip something are not listed, since nextest's report cannot be read: {reason}")
            return status or 1

    lines = listing(tests)
    # GitHub folds the lines of a group, and shows the first one.
    print("\n".join([f"::group::{lines[0]}", *lines[1:], "::endgroup::"] if on_github and lines[1:] else lines))
    problems = [problem(*found) for found in missed(tests, os.environ)]
    for text in problems:
        # In a command, GitHub reads `%0A` as a line break.
        print(error + (text.replace("%", "%25") if on_github else text))
    return status or int(bool(problems))


if __name__ == "__main__":
    sys.exit(main())
