#!/usr/bin/env python3
"""Check that every CI job builds the tests of the crates in .config/cargo-ci.toml as the Workspace gate does.

Those crates' tests run hot loops, which take several times longer at opt-level 0. A `cargo test`,
`cargo nextest run` or `cargo nextest archive` that reaches one of them passes the profile files
scripts/ci-workspace-tests.sh passes. This reads the workflows and the shell scripts in scripts/.
ci-workspace-tests.sh itself is left out: test-workspace-tests.py runs it and checks its commands.

A release build and a run from a nextest archive pass without the files: the overrides are for the
dev profile, and an archive is already built. Any other command that has to go without them takes a
comment with the reason on the line above it, which covers that one command:

    # gate-profiles: allow(<reason>)
"""
import fnmatch
import re
import shlex
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GATE = ROOT / "scripts/ci-workspace-tests.sh"
MARKER = re.compile(r"\s*#\s*gate-profiles:\s*(.*?)\s*$")
ALLOW = re.compile(r"allow\((.*\S.*)\)")
KEY = re.compile(r"(?P<lead>\s*(?:- +)*)(?P<key>[\w-]+): +(?:&[\w-]+ +)?(?P<value>\S.*)$")
BLOCK = re.compile(r"(?P<style>[|>])[-+\d]*\s*(?:#.*)?$")
EXPRESSION = re.compile(r"\$\{\{(.*?)\}\}")
# Stands for a workflow expression, whose value is known only when the job runs.
UNKNOWN = "$EXPRESSION"
# The options that can come before cargo's subcommand and take their value as the next word.
VALUED = ("--config", "--color", "-Z", "-C")


def listed_crates():
    """The crates .config/cargo-ci.toml names."""
    config = tomllib.loads((ROOT / ".config/cargo-ci.toml").read_text(encoding="utf-8"))
    return set(config["profile"]["dev"]["package"]) - {"*"}


def gate_files():
    """The files the gate's `config=(--config <file> ..)` passes."""
    found = re.findall(r"^config=\((.*)\)$", GATE.read_text(encoding="utf-8"), re.M)
    if len(found) != 1:
        raise AssertionError(f"expected one `config=(..)` line in {GATE.name}, found {len(found)}")
    return option_values(shlex.split(found[0]), "--config")


def option_values(words, *names):
    """Every value of an option, written `--name value`, `--name=value` or `-nvalue`."""
    values = []
    for index, word in enumerate(words):
        for name in names:
            if word == name:
                values += words[index + 1:index + 2]
            elif word.startswith(name + "="):
                values.append(word[len(name) + 1:])
            elif not name.startswith("--") and word.startswith(name) and not word.startswith("--"):
                values.append(word[len(name):].removeprefix("="))
    return values


def shell_lines(lines, first):
    """(line number, command line) of shell source, a line that goes on (a backslash, or PowerShell's backtick) joined."""
    held, start = "", first
    for number, line in enumerate(lines, first):
        if not held:
            if line.lstrip().startswith("#"):
                continue
            start = number
        if line.endswith(("\\", " `")):
            held += line[:-1] + " "
            continue
        if (held + line).strip():
            yield start, held + line
        held = ""
    if held:
        yield start, held


def workflow_lines(text):
    """(line number, command line) of every value in a workflow that could be a command."""
    lines = text.splitlines()
    index = 0
    while index < len(lines):
        line, start = lines[index], index
        index += 1
        if line.lstrip().startswith("#"):
            continue
        match = KEY.match(line)
        if match is None:
            yield start + 1, line
            continue
        # The value goes on in the lines indented further than its key.
        column = len(match["lead"])
        while index < len(lines) and (not lines[index].strip() or len(lines[index]) - len(lines[index].lstrip()) > column):
            index += 1
        body = lines[start + 1:index]
        block = BLOCK.match(match["value"])
        if match["key"] in ("name", "description"):
            continue
        if block is not None and block["style"] == "|":
            yield from shell_lines(body, start + 2)
            continue
        # A folded, plain or quoted value is one line up to a blank line, which the shell reads.
        value = "\n".join(([] if block else [match["value"].strip()])
                          + [part.strip() for part in body if block or not part.lstrip().startswith("#")]).strip()
        if value[:1] in ("'", '"') and value[-1:] == value[:1] and len(value) > 1:
            value = value[1:-1].replace("''", "'") if value[0] == "'" else value[1:-1].replace('\\"', '"')
        for part in re.split(r"\n{2,}", value):
            yield start + 1, part.replace("\n", " ")


def simple_commands(line):
    """The words of each command in one shell line."""
    for expression in EXPRESSION.findall(line):
        for text in re.findall(r"'([^']*)'", expression):
            yield from simple_commands(text)
    line = EXPRESSION.sub(UNKNOWN, line)
    try:
        lexer = shlex.shlex(line, posix=True, punctuation_chars=True)
        lexer.whitespace_split, lexer.commenters = True, ""
        words = list(lexer)
    except ValueError:  # A quote that closes on another line.
        words = line.split()
    command = []
    for index, word in enumerate(words):
        if word.startswith("#"):
            break
        if set(word) <= set("();|&"):
            yield command
            command = []
            continue
        if index and re.fullmatch(r"-\w*c|-Command", words[index - 1]):
            yield from simple_commands(word)
        command.append(word)
    yield command


def test_arguments(words):
    """The arguments of a command that builds tests, or None for any other command."""
    if words[:1] in (["echo"], ["printf"]):
        return None
    for index, word in enumerate(words):
        if re.fullmatch(r"(?:.*[/\\])?cargo(?:\.exe)?", word):
            break
    else:
        return None
    words = words[index + 1:]
    if "--" in words:
        words = words[:words.index("--")]
    index = 0
    while index < len(words) and words[index][:1] in "-+":
        index += 2 if words[index] in VALUED else 1
    subcommand, rest = words[index:index + 1], words[index + 1:]
    if subcommand == ["nextest"]:
        builds = any(word in ("run", "r", "archive") for word in rest)
        from_archive = "archive" not in rest and option_values(rest, "--archive-file")
        return words if builds and not from_archive else None
    return words if subcommand in (["test"], ["t"]) else None


def reached(words, listed):
    """The listed crates whose tests these arguments build."""
    specs = option_values(words, "-p", "--package")
    manifests = option_values(words, "--manifest-path")
    workspace = "--workspace" in words or "--all" in words
    if manifests and not specs and not workspace:
        # A path in a variable's directory still names the crate by its place under crates/.
        path = ROOT / re.sub(r"^.*?(?=crates/)", "", manifests[-1])
        if not path.is_file():
            # A copy in a folder of a variable's directory is outside this workspace. A path that is
            # one variable, `$GITHUB_WORKSPACE/Cargo.toml`, or relative to a directory not known here
            # may name any crate.
            return set() if re.match(r"\$[^/]+/.+/", manifests[-1]) else set(listed)
        package = tomllib.loads(path.read_text(encoding="utf-8")).get("package")
        if package is not None:
            return {package["name"]} & listed
    if not specs or workspace:
        excluded = option_values(words, "--exclude")
        return {name for name in listed if not any(fnmatch.fnmatchcase(name, spec) for spec in excluded)}
    found = set()
    for spec in specs:
        # A name, a glob, or a package id such as `path+file:///craft-libs/crates/audio#craft-audio@0.1.0`.
        parts = [spec] + re.split(r"[/#@:]", spec)
        found |= {name for name in listed if "$" in spec or any(fnmatch.fnmatchcase(name, part) for part in parts)}
    return found


def is_release(words):
    # nextest's own `--profile` names a nextest profile; its cargo profile is `--cargo-profile`.
    names = ("--cargo-profile",) if "nextest" in words else ("--profile",)
    return "--release" in words or "-r" in words or any(name in ("release", "bench") for name in option_values(words, *names))


def findings(text, workflow, listed, files):
    """(line number, problem) of each command and each marker in one workflow or shell script."""
    lines = text.splitlines()
    found, wrong = [], {}
    for number, line in workflow_lines(text) if workflow else shell_lines(lines, 1):
        for command in simple_commands(line):
            words = test_arguments(command)
            if words is None or is_release(words):
                continue
            crates = reached(words, listed)
            passed = option_values(words, "--config")
            missing = [name for name in files if not any(("/" + value).endswith("/" + name) for value in passed)]
            if crates and missing:
                crates = ", ".join(sorted(crates)) if crates != listed else "every crate"
                wrong.setdefault(number, []).append(
                    f"builds the tests of {crates} without " + " ".join(f"--config {name}" for name in missing)
                    + ", which the Workspace gate passes; add it, or `# gate-profiles: allow(<reason>)` above")
    for number, line in enumerate(lines, 1):
        marker = MARKER.match(line)
        if marker is None:
            continue
        # The next line that is no comment.
        covered = next((after for after in range(number + 1, len(lines) + 1)
                        if not lines[after - 1].lstrip().startswith("#")), None)
        if ALLOW.fullmatch(marker[1]) is None:
            found.append((number, "a marker is `# gate-profiles: allow(<reason>)`, with its reason"))
        elif wrong.get(covered):
            wrong[covered].pop(0)
        else:
            found.append((number, "this marker covers no command that needs it; remove it"))
    return sorted(found + [(number, problem) for number, problems in wrong.items() for problem in problems])


class WorkflowProfiles(unittest.TestCase):
    LISTED = {"craft-audio", "craft-audio-dsp", "craft-cms"}
    FILES = [".config/cargo-dev.toml", ".config/cargo-ci.toml"]
    CONFIG = "--config .config/cargo-dev.toml --config .config/cargo-ci.toml"

    def lines(self, text, workflow=True):
        return [number for number, _ in findings(text, workflow, self.LISTED, self.FILES)]

    def test_every_job_builds_listed_crates_with_the_gate_profiles(self):
        listed, files = listed_crates(), gate_files()
        self.assertTrue(listed)
        self.assertIn(".config/cargo-ci.toml", files)
        paths = sorted((ROOT / ".github/workflows").glob("*.y*ml"))
        paths += [path for path in sorted((ROOT / "scripts").glob("*.sh")) if path != GATE]
        problems = [f"{path.relative_to(ROOT).as_posix()}:{number}: {problem}" for path in paths
                    for number, problem in findings(path.read_text(encoding="utf-8"), path.suffix != ".sh", listed, files)]
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_a_job_without_the_profile_files_is_named_by_its_line(self):
        job = """jobs:
  test:
    steps:
      - name: Build tests, then cargo test -p craft-audio
        run: |
          fetch &
          cargo test -p craft-audio --all-features --locked{0} --no-run
          wait
      - run: cargo test -p craft-audio --all-features --locked{0}
        env:
          CRAFT_MEDIA_REQUIRE_ORACLES: "1"
"""
        self.assertEqual(self.lines(job.replace("{0}", "")), [7, 9])
        self.assertEqual(self.lines(job.replace("{0}", " " + self.CONFIG)), [])

    def test_commands_that_need_the_files(self):
        for command in (
            "cargo test --workspace --locked",
            "cargo test",
            "cargo +stable --locked test -p craft-cms",
            "cargo t --package=craft-cms",
            "cargo test -p craft-geom -p craft-audio",
            "cargo test -p 'craft-audio*' --lib",
            "cargo test -p ${{ matrix.crate }}",
            "cargo test --workspace --exclude craft-audio",
            "cargo test --manifest-path crates/cms/Cargo.toml",
            'cargo test --manifest-path "$GITHUB_WORKSPACE/crates/cms/Cargo.toml"',
            "cargo test --manifest-path crates/geom/Cargo.toml --workspace",
            "cargo test --manifest-path cms/Cargo.toml",
            'cargo test --manifest-path "$manifest"',
            'cargo test --manifest-path "$GITHUB_WORKSPACE/Cargo.toml"',
            "cargo nextest run -p craft-audio --profile release",
            "cargo nextest --color always --verbose run -p craft-audio",
            "cargo nextest archive -p craft-audio --archive-file a.tar.zst",
            "cargo test -p craft-audio --config .config/cargo-dev.toml",
            f"cargo test -p craft-audio -- {self.CONFIG}",
            f"cargo test -p craft-geom {self.CONFIG} && PROPTEST_CASES=9 cargo test -p craft-cms",
            "bash -c 'cargo test -p craft-cms'",
            "${{ matrix.full && 'cargo test -p craft-cms' || '' }}",
            "timeout 60 cargo test -p craft-cms | tee log # as the gate",
        ):
            with self.subTest(command):
                self.assertEqual(self.lines(f"      - run: {command}\n"), [1])
                self.assertEqual(self.lines(command + "\n", workflow=False), [1])

    def test_commands_that_do_not(self):
        for command in (
            f"cargo test --workspace {self.CONFIG}",
            f"cargo {self.CONFIG} test -p craft-audio > log 2>&1",
            "cargo test -p craft-audio --config=.config/cargo-dev.toml --config=./.config/cargo-ci.toml",
            "cargo test -p craft-audio-tools",
            "cargo test --workspace --exclude 'craft-audio*' --exclude craft-cms",
            "cargo test --manifest-path crates/geom/Cargo.toml",
            'cargo test --manifest-path "$copy/linesweeper/Cargo.toml"',
            "cargo test -p craft-cms --release -- --nocapture",
            "cargo nextest run -p craft-cms --cargo-profile release",
            "cargo nextest run --archive-file a.tar.zst --profile ci",
            "cargo clippy -p craft-audio --all-targets",
            "cargo run -p craft-audio -- test",
            "echo 'then run cargo test -p craft-audio'",
            "echo Run cargo test -p craft-audio",
            "true # cargo test -p craft-audio",
        ):
            with self.subTest(command):
                self.assertEqual(self.lines(f"      - run: {command}\n"), [])
                self.assertEqual(self.lines(command + "\n", workflow=False), [])

    def test_a_command_over_several_lines_is_one_command(self):
        for form in ("      - run: |\n          cargo test -p craft-audio \\\n            {0}\n",
                     "      - run: |\n          cargo test -p craft-audio `\n            {0}\n",
                     "      command: >-\n        cargo test -p craft-audio\n        {0}\n",
                     "      - run: cargo test -p craft-audio\n          {0}\n",
                     '      - run: "cargo test -p craft-audio\n          {0}"\n'):
            with self.subTest(form):
                self.assertEqual(self.lines(form.replace("{0}", self.CONFIG)), [])
                self.assertEqual(len(self.lines(form.replace("{0}", "--locked"))), 1)
        # A blank line in a folded block starts the next command.
        folded = f"      command: >-\n        cargo test -p craft-audio\n\n        cargo test -p craft-cms {self.CONFIG}\n"
        self.assertEqual(self.lines(folded), [1])

    def test_an_exception_has_a_reason_and_covers_one_command(self):
        command = "cargo test -p craft-audio\n"
        allowed = "# gate-profiles: allow(measures the opt-level 0 build)\n"
        self.assertEqual(self.lines(allowed + command, workflow=False), [])
        self.assertEqual(self.lines(allowed + "# Another comment.\n" + command, workflow=False), [])
        self.assertEqual(self.lines(f"      {allowed}      - run: {command}"), [])
        self.assertEqual(self.lines(allowed + command + command, workflow=False), [3])
        self.assertEqual(self.lines(allowed + "cargo test -p craft-audio && cargo test -p craft-cms\n", workflow=False), [2])
        for marker in ("# gate-profiles: allow()\n", "# gate-profiles: allow( )\n", "# gate-profiles: allow\n", "# gate-profiles:\n"):
            with self.subTest(marker):
                self.assertEqual(self.lines(marker + command, workflow=False), [1, 2])
        # A marker outlives its command, or the command got the files.
        self.assertEqual(self.lines(allowed + "cargo build\n", workflow=False), [1])
        self.assertEqual(self.lines(allowed + "\n" + command, workflow=False), [1, 3])
        self.assertEqual(self.lines(allowed + f"cargo test {self.CONFIG}\n", workflow=False), [1])


if __name__ == "__main__":
    unittest.main()
