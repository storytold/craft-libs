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
import posixpath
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
# A quoted value, with the comment after it.
QUOTED = re.compile(r"""(?P<text>"(?:[^"\\]|\\.)*"|'(?:[^']|'')*')(?:\s+#.*)?""", re.S)
# What comes before a mapping or list in braces or brackets that has no key on its line.
FLOW = re.compile(r"\s*(?:- +)*(?=[\[{])")
# A comment, or one value in such a mapping or list with its key.
FLOW_VALUE = re.compile(r"""\s*(?:(?<!\S)\#[^\n]*
                              |(?:(?P<quote>["']?)(?P<key>[\w-]+)(?P=quote)\s*:\s*)?(?:&[\w-]+\s+)?
                               (?P<value>"(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|(?:(?!\s\#)[^,\[\]{}])+))""", re.S | re.X)
EXPRESSION = re.compile(r"\$\{\{(.*?)\}\}")
# A variable of the shell.
VARIABLE = re.compile(r"\$(?:\w+|[@*]|\{[^{}$`]*\})")
# Bash's quotes in which a backslash escapes the next character.
ANSI_QUOTED = re.compile(r"\$'((?:[^'\\]|\\.)*)'", re.S)
# The words of the shell that can come before a command.
KEYWORDS = ("if", "elif", "then", "else", "while", "until", "do", "!", "{", "time")
# Stand for a workflow expression, a variable or a command substitution, whose value is known only when the job runs. The
# shell splits the first one into words, and the second one, in double quotes, is one word.
UNKNOWN, VALUE = "$EXPRESSION", "$VALUE"
# The options that can come before the subcommand of cargo or nextest and take their value as the next word.
VALUED = ("--config", "--color", "-Z", "-C", "--manifest-path", "--config-file", "--tool-config-file", "--user-config-file",
          "--profile", "-P")
# Those after it, where a value known only when the job runs is no option of its own.
VALUED_AFTER = VALUED + ("-p", "--package", "--exclude", "-F", "--features", "-j", "--jobs", "--test", "--bin", "--bench", "--example",
                         "--target", "--target-dir", "--message-format", "--cargo-profile", "--archive-file", "-E", "--filterset",
                         "--filter-expr", "--partition", "--retries", "--test-threads", "--build-jobs")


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


def unescaped(text):
    """The text that a double-quoted YAML value or Bash's `$'..'` stands for."""
    escapes = {"n": "\n", "t": "\t"}
    return re.sub(r"\\(x[0-9A-Fa-f]{2}|u[0-9A-Fa-f]{4}|U000[0-9A-Fa-f]{5}|U0010[0-9A-Fa-f]{4}|.)",
                  lambda m: chr(int(m[1][1:], 16)) if len(m[1]) > 1 else escapes.get(m[1], m[1]), text)


def value_lines(value, block=False):
    """The command lines of a YAML value that is plain, quoted or a folded `block`: one line up to a blank line or, between
    double quotes, a `\\n`. A block also keeps the line breaks around a line indented further than the others."""
    parts = value.strip("\n").split("\n")
    base = min((len(part) - len(part.lstrip()) for part in parts if part.strip()), default=0)
    further = [block and bool(part.strip()) and part[:base + 1].isspace() for part in parts]
    value = parts[0].strip()
    for index in range(1, len(parts)):
        value += ("\0" if any(further[index - 1:index + 1]) else "\n") + parts[index].strip()
    value = re.sub(r"(?<!\n)\n(?!\n)", " ", value.strip()).replace("\0", "\n")
    quoted = None if block else QUOTED.fullmatch(value)
    if quoted:
        value = quoted["text"][1:-1]
        value = value.replace("''", "'") if quoted[0][0] == "'" else unescaped(value)
    return [line for _, line in shell_lines(value.split("\n"), 0)]


def flow_values(text, first):
    """(line number, command line) of every value in a mapping or list in braces or brackets."""
    for match in FLOW_VALUE.finditer(text):
        if match["value"] is not None and match["key"] not in ("name", "description"):
            number = first + text.count("\n", 0, match.start("value"))
            yield from ((number, line) for line in value_lines(match["value"]))


def workflow_lines(text):
    """(line number, command line) of every value in a workflow that could be a command."""
    lines = text.splitlines()
    index = 0
    while index < len(lines):
        line, start = lines[index], index
        index += 1
        if line.lstrip().startswith("#"):
            continue
        match, bare = KEY.match(line), FLOW.match(line)
        if match is None and bare is None:
            yield start + 1, line
            continue
        # The value goes on in the lines indented further than its key, and one without a key in those as far as it.
        column = len(match["lead"]) if match else len(bare[0]) - 1
        while index < len(lines) and (not lines[index].strip() or len(lines[index]) - len(lines[index].lstrip()) > column):
            index += 1
        if match and match["key"] in ("name", "description"):
            continue
        if match is None or match["value"][0] in "[{":
            yield from flow_values("\n".join(lines[start:index]), start + 1)
            continue
        body = lines[start + 1:index]
        block = BLOCK.match(match["value"])
        if block is not None and block["style"] == "|":
            yield from shell_lines(body, start + 2)
            continue
        value = "\n".join(([] if block else [match["value"]]) + [part for part in body if block or not part.lstrip().startswith("#")])
        yield from ((start + 1, line) for line in value_lines(value, block is not None))


def closing(line, index, quote):
    """Where the `$(` or backtick substitution that starts at `index` ends, or None when it goes on past the line. A
    backtick before the end of the double quotes around it is PowerShell's escape."""
    if line[index] == "`":
        end = re.compile(r'(?:[^`\\"]|\\.)*`' if quote else r"(?:[^`\\]|\\.)*`").match(line, index + 1)
        return end.end() - 1 if end else None
    index, depth, quote = index + 2, 1, ""
    while index < len(line):
        char, expression = line[index], EXPRESSION.match(line, index)
        if expression:
            index = expression.end() - 1
        elif char == "\\" and quote != "'":
            index += 1
        elif char in "'\"" and quote in ("", char):
            quote = "" if quote else char
        elif quote != "'" and (char == "`" or line.startswith("$(", index)):
            close = closing(line, index, quote)
            if close is not None:
                index = close
            elif char == "$":
                return None
        elif char in "()" and not quote:
            depth += 1 if char == "(" else -1
            if depth == 0:
                return index
        index += 1
    return None


def substituted(line):
    """The line without its workflow expressions, variables and command substitutions, and the commands in them. Each one
    outside quotes becomes UNKNOWN. In double quotes a substitution becomes VALUE. The shell runs none in single quotes or
    in a comment, and an expression in quotes stays, since a shell that takes the text as its script can split it."""
    kept, commands, index, quote = "", [], 0, ""
    while index < len(line):
        char, end, expression = line[index], index + 1, EXPRESSION.match(line, index)
        if expression:
            end = expression.end()
            if not quote:
                commands += re.findall(r"'([^']*)'", expression[1])
                kept, index = kept + UNKNOWN, end
                continue
            if quote == '"':
                commands += [text for literal in re.findall(r"'([^']*)'", expression[1]) for text in substituted(literal)[1]]
            # The quotes in it are no quotes of the shell.
            kept, index = kept + expression[0].replace("'", "\0"), end
            continue
        elif char == "\\" and quote != "'":
            end += 1
        elif not quote and (text := ANSI_QUOTED.match(line, index)):
            kept, index = kept + shlex.quote(unescaped(text[1])), text.end()
            continue
        elif char in "'\"" and quote in ("", char):
            quote = "" if quote else char
        elif char == "#" and not quote and line[:index][-1:] in " \t;&|()":
            return kept + line[index:], commands
        elif quote != "'" and (char == "`" or line.startswith("$(", index)):
            close = closing(line, index, quote)
            if close is not None or char == "$":
                close = len(line) if close is None else close
                commands.append(line[index + (2 if char == "$" else 1):close].replace("\\`", "`"))
                kept, index = kept + (VALUE if quote else UNKNOWN), close + 1
                continue
            # In Bash double quotes can stand inside the backticks too. In PowerShell this text is no command.
            close = closing(line, index, "")
            if close is not None:
                commands.append(line[index + 1:close].replace("\\`", "`"))
            else:  # PowerShell's escape of the next character.
                end += 1
        # In double quotes only a list, `"$@"` or `"${args[@]}"`, is more than one word.
        elif quote != "'" and (variable := VARIABLE.match(line, index)) and (not quote or "@" in variable[0]):
            kept, index = kept + UNKNOWN, variable.end()
            continue
        kept, index = kept + line[index:end], end
    return kept, commands


def simple_commands(line):
    """The words of each command in one shell line."""
    line, inner = substituted(line.replace("\0", "'"))
    for text in inner:
        yield from simple_commands(text)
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
            yield from evaluated(command)
            command = []
            continue
        if index and re.fullmatch(r"-\w*c|-Command", words[index - 1]):
            yield from simple_commands(word)
        command.append(word)
    yield from evaluated(command)


def evaluated(command):
    """The command, or the ones in the text that `eval` runs."""
    while command and command[0] in KEYWORDS:
        command = command[1:]
    if command[:1] == ["eval"]:
        yield from simple_commands(" ".join(command[1:]))
    else:
        yield command


def subcommand(words):
    """The first word after the options in front of it, as a list, and the words after that one."""
    index = 0
    while index < len(words) and (words[index][:1] in "-+" or words[index] == UNKNOWN):
        index += 2 if words[index] in VALUED else 1
    return words[index:index + 1], words[index + 1:]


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
    command, rest = subcommand(words)
    if command == ["nextest"]:
        command, rest = subcommand(rest)
        from_archive = option_values(rest, "--archive-file")
        return words if command == ["archive"] or command in (["run"], ["r"]) and not from_archive else None
    return words if command in (["test"], ["t"]) else None


def reached(words, listed):
    """The listed crates whose tests these arguments build."""
    manifests = option_values(words, "--manifest-path")
    if manifests:
        # A path in a variable's directory still names the crate by its place under crates/.
        manifest = posixpath.normpath(manifests[-1])
        path = ROOT / re.sub(r"^.*?(?=crates/)", "", manifest)
        # A copy in a folder of a variable's directory is outside this workspace, whatever the other arguments are.
        if not path.is_file() and re.match(r"\$[^/]+/.+/", manifest):
            return set()
    # Text that the shell splits into words can hold any option, such as `-p craft-audio`, also after `--features=`.
    # So can a quoted value that stands alone, such as `--package=craft-audio`.
    alone = [word for before, word in zip([""] + words, words)
             if word.startswith("$") and before not in VALUED_AFTER and before[-1:] not in ("<", ">")]
    if alone or any(UNKNOWN in word for word in words):
        return set(listed)
    specs = option_values(words, "-p", "--package")
    workspace = "--workspace" in words or "--all" in words
    if manifests and not specs and not workspace:
        if not path.is_file():
            # A path that is one variable, `$GITHUB_WORKSPACE/Cargo.toml`, or relative to a directory not known here
            # may name any crate.
            return set(listed)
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
            passed = [value.replace("\\", "/") for value in option_values(words, "--config")]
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
            'cargo test --manifest-path "$GITHUB_WORKSPACE/./Cargo.toml"',
            "cargo test -p craft-geom ${{ matrix.arguments }}",
            "cargo test -p craft-geom --features=${{ matrix.arguments }}",
            "bash -c 'cargo test -p craft-geom ${{ matrix.arguments }}'",
            "cargo test -p craft-geom --locked $(cat arguments)",
            'output="$(cargo test -p craft-audio 2>&1)"',
            "output=`cargo test -p craft-audio`",
            'output="`cargo test -p "craft-audio"`"',
            "cargo test -p craft-audio '${{ matrix.filter || 'name --release suffix' }}'",
            "cargo nextest --profile ci run -p craft-audio",
            "cargo nextest ${{ matrix.options }} run -p craft-audio",
            'Write-Output "`t"; cargo test -p craft-audio; Write-Output "`t"',
            "eval 'cargo test -p craft-geom' --workspace",
            "if eval 'cargo test -p craft-audio'; then true; fi",
            "output=\"${{ matrix.capture && '$(cargo test -p craft-audio)' || '' }}\"",
            "cargo test -p craft-geom $args",
            'cargo test -p craft-geom "${args[@]}"',
            "echo ${v:-$(cargo test -p craft-audio)}",
            'cargo test -p craft-geom "${{ matrix.selector }}"',
            'cargo test -p craft-geom --lib "$selector"',
            r"echo $'\'';cargo test -p craft-audio;echo 'a'",
            r"bash -c $'cargo test -p craft\x2daudio'",
            "eval \"${{ matrix.full && 'cargo test -p craft-cms' || 'true' }}\"",
            'echo "$(printf "%s" "$(cargo test -p craft-cms)")"',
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
            "cargo test -p craft-audio --config '.config\\cargo-dev.toml' --config '.config\\cargo-ci.toml'",
            'cargo test -p craft-geom -- "$filter"',
            'cargo test -p craft-geom > "$log" 2>&1',
            r"echo $'it\'s $(cargo test -p craft-audio)'",
            "cargo test -p craft-audio-tools",
            "cargo test --workspace --exclude 'craft-audio*' --exclude craft-cms",
            "cargo test --manifest-path crates/geom/Cargo.toml",
            'cargo test --manifest-path "$copy/linesweeper/Cargo.toml"',
            'cargo test --manifest-path "$copy/$backend/Cargo.toml" "$@" "${used[@]}"',
            "cargo test -p craft-cms --release -- --nocapture",
            "cargo nextest run -p craft-cms --cargo-profile release",
            "cargo nextest run --archive-file a.tar.zst --profile ci",
            "cargo nextest run --archive-file a.tar.zst --extract-to archive",
            "cargo nextest show-config test-groups --groups run",
            'cargo test -p craft-geom --features "${{ matrix.features }}" -j "$(nproc)" --lib',
            "cargo test -p craft-geom --features='${{ matrix.features }}' --lib",
            "true;# see $(cargo test -p craft-audio)",
            "echo '$(cargo test -p craft-audio)'",
            "jq --arg eval 'cargo test -p craft-audio' -n '$eval'",
            'Write-Output "Use `$(cargo test -p craft-audio) here"',
            "true # see `cargo test -p craft-audio`",
            "cargo clippy -p craft-audio --all-targets",
            "cargo run -p craft-audio -- test",
            "echo 'then run cargo test -p craft-audio'",
            "echo Run cargo test -p craft-audio",
            "true # cargo test -p craft-audio",
        ):
            with self.subTest(command):
                self.assertEqual(self.lines(f"      - run: {command}\n"), [])
                self.assertEqual(self.lines(command + "\n", workflow=False), [])

    def test_steps_in_braces(self):
        for step, line in (
            ("      - { name: T, run: cargo test -p craft-audio{0}}\n", 1),
            ("      - { run: cargo test -p craft-audio{0}, shell: bash } # cargo test, cargo test\n", 1),
            ("      - { shell: bash, run : 'cargo test --features a,b -p craft-audio{0}' }\n", 1),
            ('      - {"run":"cargo test -p craft-audio{0}"}\n', 1),
            ('      - { run: "echo start\\ncargo test -p craft-audio{0}" }\n', 1),
            ('      - run: "echo start\\ncargo test -p craft-audio{0}" # in quotes\n', 1),
            ('      - run: "cargo test -p craft\\x2daudio{0}"\n', 1),
            ('      - { run: "cargo test -p craft\\u002Daudio{0}" }\n', 1),
            ("    steps: [{ run: cargo test -p craft-audio{0} }]\n", 1),
            ("      - {\n          name: cargo test -p craft-audio,\n          run: cargo test -p craft-audio{0}\n        }\n", 3),
        ):
            with self.subTest(step):
                self.assertEqual(self.lines(step.replace("{0}", "")), [line])
                self.assertEqual(self.lines(step.replace("{0}", " " + self.CONFIG)), [])
        # The step after one in braces is a step of its own.
        self.assertEqual(self.lines("      - { uses: a/b@c }\n      - run: |\n          cargo test -p craft-audio\n"), [3])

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
        # So does the line after one that is indented further.
        folded = f"      command: >-\n        if true; then\n          cargo test -p craft-audio\n          echo {self.CONFIG}\n        fi\n"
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
