#!/usr/bin/env python3
"""Check that the property tests of a pull request or a push run from one fixed seed.

proptest takes a new seed for every run unless PROPTEST_RNG_SEED is set, so without it a property test can fail a
change that has nothing to do with it. Every job that runs tests in a workflow for pull requests or pushes sets the
variable to `SEED` of crates/testkit/src/prop.rs, in decimal:

- in the workflow's or the job's `env`, or
- in the `env` input of the shared gate, which does not see the `env` of the workflow that calls it.

A workflow that runs on a schedule or by hand alone passes a seed too, which can be a workflow expression, so that a
failure can be repeated: nightly.yml chooses a new one for each run.

Nothing else sets or unsets the variable. Test commands for wasm32-unknown-unknown are left out: programs there have
no environment. A job that has to go without the seed takes a comment with the reason on a line of its own in the job:

    # property-seed: allow(<reason>)
"""
import importlib.util
import itertools
import re
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAME = "PROPTEST_RNG_SEED"
MARKER = re.compile(r"\s*#\s*property-seed:\s*(.*?)\s*$")
ALLOW = re.compile(r"allow\(.*\S.*\)")
JOBS = re.compile(r"jobs:\s*(#.*)?$")
JOB = re.compile(r"  [\w-]+:\s*(#.*)?$")
JOB_KEY = re.compile(r"    (?:[\w-]+:(?:\s|$)|- )")
# The shared workflow that a job without aliases calls.
SHARED = re.compile(r"^    uses:\s*(?:&[\w-]+\s+)?[\"']?\S*/\.github/workflows/([\w-]+)\.ya?ml", re.M)
# The shared workflows that take the variables of their job from `env`, that run tests without it, and that run none.
GATE, RUNS_TESTS, RUNS_NONE = "gate", {"sonarcloud"}, {"house-rules", "pr-lint"}
# `key: &name value` or `- &name`, and the alias `key: *name` or `- *name`.
NODE = r"^(?P<lead> *(?:- +)*)(?:(?P<key>(?P<quote>[\"']?)[\w-]+(?P=quote)\s*:\s+)|(?<=- ))"
ANCHOR = re.compile(NODE + r"&(?P<name>[\w-]+)(?:\s+(?P<value>.*))?$")
ALIAS = re.compile(NODE + r"\*(?P<name>[\w-]+)\s*(?:#.*)?$")
# A line of YAML outside quotes and brackets: its dashes, its key, both with their anchors and tags, and its value.
PROPERTIES = r"(?:[&!]\S*(?:\s+|$))*"
LINE = re.compile(rf"(?P<lead>\s*(?:- +)*){PROPERTIES}"
                  r"(?P<key>(?:\"(?:[^\"\\]|\\.)*\"|'(?:[^']|'')*'|[^\s\"'\[\]{}#&!*|>,][^:#]*?)\s*:(?:\s+|$))?"
                  rf"{PROPERTIES}(?P<value>.*)$")
# What stands for a value where none goes on in the next lines: nothing, a comment, a marker such as `---`, or a key.
NO_TEXT = re.compile(r"$|#|(?:-|\?|---|\.\.\.)(?:\s|$)|.*?:(?:\s|$)")
# The rest of a text in quotes with its last quote, and a word outside quotes in `{..}` or `[..]`.
QUOTED = {'"': re.compile(r'((?:[^"\\]|\\.)*)"'), "'": re.compile(r"((?:[^']|'')*)'(?!')")}
WORD = re.compile(r"(?:[^\s,\[\]{}:]|:(?=[^\s,\[\]{}]))+")
# The name can stand in quotes as a YAML key, but not in `NAME=value`.
SETS = re.compile(rf"\s*(?P<quote>[\"']?){NAME}(?P=quote)(?P<sign>:|(?<![\"'])=)\s*(?P<value>.*?)\s*$")
SCRIPT = re.compile(r"scripts/[\w./-]+\.sh")
# The arguments with which a script that runs tests only prints what it would run. Without one this script runs nothing,
# as where a checkout lists its path.
QUERIES = {"scripts/ci-workspace-tests.sh": {"", "audit", "codecs", "shards", "profile"}}
WASM = "wasm32-unknown-unknown"


def load_profiles():
    """test-workflow-profiles.py, which reads the commands of workflows and shell scripts."""
    spec = importlib.util.spec_from_file_location("workflow_profiles", ROOT / "scripts/test-workflow-profiles.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


PROFILES = load_profiles()


def fixed_seed():
    """`SEED` of craft-testkit, in decimal."""
    found = re.findall(r"^pub const SEED: u64 = (\w+);$", (ROOT / "crates/testkit/src/prop.rs").read_text(encoding="utf-8"), re.M)
    if len(found) != 1:
        raise AssertionError(f"expected one `pub const SEED` in crates/testkit/src/prop.rs, found {len(found)}")
    return str(int(found[0], 0))


class UnknownScript(Exception):
    """A script that a command names and the check cannot read."""


def only_prints(words):
    """Whether a command prints its words. The commands in a `$(..)` among them are read on their own."""
    return words[:1] in (["echo"], ["printf"])


def runs_tests(words):
    """Whether a command runs tests that can read the environment. One that only builds them counts too."""
    words = words[:words.index("--")] if "--" in words else words
    if only_prints(words):
        return False
    cargo = next((at for at, word in enumerate(words) if re.fullmatch(r"(?:.*[/\\])?cargo(?:\.exe)?", word)), None)
    if cargo is None or WASM in PROFILES.option_values(words, "--target"):
        return False
    command, rest = PROFILES.subcommand(words[cargo + 1:])
    if command in (["nextest"], ["llvm-cov"]):
        inner = PROFILES.subcommand(rest)[0]
        return command == ["llvm-cov"] or inner in (["run"], ["r"])
    return command in (["test"], ["t"])


def commands_run_tests(commands, scripts, seen=frozenset()):
    """Whether a command runs tests, itself or in a script that it calls. `seen` holds the scripts around the commands.
    Raises UnknownScript for a script that `scripts` does not hold."""
    commands = list(commands)
    if any(map(runs_tests, commands)):
        return True
    called = {name for words in commands if not only_prints(words) for word, argument in zip(words, words[1:] + [""])
              for name in SCRIPT.findall(word) if name not in seen and argument not in QUERIES.get(name, ())}
    if unknown := sorted(called - scripts.keys()):
        raise UnknownScript(unknown[0])
    return any(commands_run_tests((words for _, line in PROFILES.shell_lines(scripts[name].splitlines(), 1)
                                   for words in PROFILES.simple_commands(line)), scripts, seen | {name}) for name in sorted(called))


def key_at(lines, key):
    """The index of the first line with `key`, its indentation and name, which can stand in quotes there, or None."""
    name = key.lstrip().removesuffix(":")
    start = re.compile(rf"{key[:-len(name) - 1]}([\"']?){re.escape(name)}\1:")
    return next((index for index, line in enumerate(lines) if start.match(line)), None)


def indented(lines, start, column=None):
    """The lines from `start` that belong to its key: those indented further, and blank lines and comments between them.
    `column` is where the key stands when a list dash comes before it."""
    if column is None:
        column = len(lines[start]) - len(lines[start].lstrip())
    end = start + 1
    while end < len(lines) and (not lines[end].strip() or len(lines[end]) - len(lines[end].lstrip()) > column):
        end += 1
    return lines[start:end]


def jobs_of(lines):
    """(line number, lines) of each job."""
    at = next((index for index, line in enumerate(lines) if JOBS.match(line)), len(lines))
    for index in range(at + 1, len(lines)):
        if JOB.match(lines[index]):
            yield index + 1, indented(lines, index)


def unreadable(lines):
    """(line number, problem) of the first line of the jobs that this script cannot read, so that no job is left out
    without a word: it finds the jobs, and the keys of a job, by their indentation of two and four spaces."""
    at = next((index for index, line in enumerate(lines) if JOBS.match(line)), None)
    if at is None:
        return [(1, "scripts/test-property-seeds.py finds no line `jobs:`")]
    # The indentation of the lines that can come next: a job, then its keys, then anything further in.
    deepest = 2
    for number, line in enumerate(lines[at + 1:], at + 2):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        column = len(line) - len(line.lstrip())
        if column == 0:
            break
        if column > deepest or column < 4 and not JOB.match(line) or column == 4 and not JOB_KEY.match(line):
            return [(number, "scripts/test-property-seeds.py reads a job as `  name:` and its keys as `    key:`; write this line so")]
        deepest = 4 if column == 2 else float("inf")
    return [(at + 1, "scripts/test-property-seeds.py finds no job")] if deepest == 2 else []


def node_column(node):
    """The column of the key or, without one, of the list dash that a match of ANCHOR or ALIAS starts with."""
    return len(node["lead"]) if node["key"] else node["lead"].rindex("-")


def anchors_of(lines):
    """The value of each anchor by its name: its column, the text on its own line and the lines below."""
    anchors, literal = {}, literal_lines(lines)
    for index, line in enumerate(lines):
        if index not in literal and (match := ANCHOR.match(line)):
            column, value = node_column(match), match["value"] or ""
            # A comment can stand as far to the left as the key or the dash, and so can the list of a key.
            starts = " |#|- " if match["key"] and not value.partition("#")[0] else " |#"
            inside = re.compile(rf" {{{column}}}(?:{starts})|\s*$")
            anchors[match["name"]] = column, value, list(itertools.takewhile(inside.match, lines[index + 1:]))
    return anchors


def owner_column(node, above):
    """The column that a value has to be indented further than: that of the key or the dash on its line, which `node` is the
    match of LINE for, or `above`, that of a line before, where it has none."""
    lead, value = node["lead"], node["value"]
    if not node["key"] and "-" in lead:
        return lead.rindex("-")
    # A dash without a space after it and a key that LINE does not read are taken for a value.
    return len(lead) if node["key"] or value and value[0] != "#" and NO_TEXT.match(value) else above


def tokens(lines):
    """(line index, kind, text) of what the values of a YAML file hold: `text` for a line that goes on with a block scalar or
    a plain value, `inside` for one that starts within quotes, and each part of the values in quotes, in `{..}` and in
    `[..]`: a `mark` such as `{`, a `word`, and a text in quotes as `quoted`. A quote within a plain value is text."""
    quote, depth, plain, end, column = "", 0, False, 0, -1
    for index, line in enumerate(lines):
        if index < end:
            yield index, "text", ""
            continue
        at, follows_quote = 0, False
        if quote:
            yield index, "inside", ""
        elif not depth:
            # A directive, such as `%YAML 1.2`, which stands before the first key.
            if column < 0 and line.startswith("%"):
                continue
            node = LINE.match(line)
            column = owner_column(node, column)
            if not node["value"].startswith(("{", "[", '"', "'")):
                if PROFILES.BLOCK.match(node["value"]) or not NO_TEXT.match(node["value"]):
                    end = index + len(indented(lines, index, column))
                continue
            at, plain = node.start("value"), False
        while at < len(line):
            char = line[at]
            if quote:
                rest = QUOTED[quote].match(line, at)
                if rest is None:
                    break
                quote, at, follows_quote = "", rest.end(), True
                yield index, "quoted", rest[1]
            elif char in QUOTED and not plain:
                quote, at = char, at + 1
            elif char == "#" and (at == 0 or line[at - 1].isspace()):
                break
            elif char.isspace():
                at += 1
            elif char in "{[]}," or char == ":" and (follows_quote or WORD.match(line, at) is None):
                depth += (char in "{[") - (char in "]}")
                at, follows_quote, plain = at + 1, False, False
                yield index, "mark", char
            else:
                word = WORD.match(line, at)
                # A value can follow an anchor or a tag.
                at, follows_quote, plain = word.end(), False, plain or char not in "&!*"
                yield index, "word", word[0]
            if not quote and not depth:
                break


def literal_lines(lines):
    """The indexes of the lines that are text and no YAML of their own: those of a block scalar, such as the script of
    `run: |`, those that go on with a plain value, and those that start within quotes."""
    return {index for index, kind, _ in tokens(lines) if kind in {"text", "inside"}}


def expanded(lines, anchors):
    """(index in `lines`, line) of each line, with the value of its anchor, which anchors_of gives, in place of an alias."""
    literal = literal_lines(lines)
    for index, line in enumerate(lines):
        alias = None if index in literal else ALIAS.match(line)
        if alias is None or alias["name"] not in anchors:
            yield index, line
            continue
        column, value, below = anchors[alias["name"]]
        shift = node_column(alias) - column
        node = [line[:alias.start("name") - 1] + value] + [" " * shift + part if shift > 0 else part[-shift:] for part in below]
        others = {name: anchor for name, anchor in anchors.items() if name != alias["name"]}
        yield from ((index, part) for _, part in expanded(node, others))


def with_aliases(lines, anchors):
    """The lines that expanded gives."""
    return [line for _, line in expanded(lines, anchors)]


def seeds(lines, key, sign):
    """The values that the variable gets under the first `env` that has `key` as its indentation and name, by their place
    in `lines`."""
    start = key_at(lines, key)
    if start is None:
        return {}
    # `env: NAME=value` holds the variable on its own line.
    block = [re.sub(r"^\s*([\"']?)env\1:\s+(?=\w+=)", "", lines[start])] + indented(lines, start)[1:]
    matches = {start + at: SETS.match(line) for at, line in enumerate(block)}
    # A YAML value can have a comment after it; the gate takes the whole rest of the line.
    return {at: (re.sub(r"\s+#.*", "", match["value"]) if sign == ":" else match["value"]).strip("\"'")
            for at, match in matches.items() if match and match["sign"] == sign}


def runs_for_changes(lines):
    """Whether pull requests, pushes or other workflows start the workflow, and not only a schedule or a person."""
    head = [line for line in itertools.takewhile(lambda line: not line.startswith("jobs:"), lines) if not line.lstrip().startswith("#")]
    return re.search(r"\b(?:pull_request|pull_request_target|push|merge_group|workflow_call)\b", "\n".join(head)) is not None


def job_runs_tests(job, scripts):
    """Whether one of the job's commands runs tests, itself or in a script."""
    return commands_run_tests((words for _, line in PROFILES.workflow_lines("\n".join(job)) for words in PROFILES.simple_commands(line)),
                              scripts)


def problem_of(shared, tests, seeded, expected):
    """What is wrong with a job that calls the workflow `shared` or, with None, has steps of its own. `tests` tells whether
    its commands run tests."""
    if shared in RUNS_TESTS:
        return f"the shared workflow {shared} runs the tests without {NAME}"
    if shared not in {None, GATE} | RUNS_NONE:
        return f"scripts/test-property-seeds.py does not know whether the shared workflow {shared} runs tests; list it there"
    if seeded or not tests:
        return None
    where ="the gate's `env` input" if shared else "`env` of the workflow or the job"
    return f"runs tests without {NAME}; set it to {expected} in {where}"


def findings(text, seed, scripts):
    """(line number, problem) of each job and marker in one workflow. `scripts` holds the shell scripts by their path."""
    lines = text.splitlines()
    fixed = runs_for_changes(lines)
    anchors = anchors_of(lines)
    found = unreadable(lines)
    of_workflow = seeds(lines, "env:", ":")
    # The line numbers where the variable may stand.
    places = {at + 1 for at in of_workflow}
    # The lines of the jobs that run tests. Only there may a scheduled workflow not name the variable elsewhere.
    testing = set()
    for number, job in jobs_of(lines):
        whole = with_aliases(job, anchors)
        shared = SHARED.search("\n".join(whole))
        # The gate reads `env` in `with`, one variable to a line.
        key, sign = ("      env:", "=") if shared else ("    env:", ":")
        places |= {number + at for at in seeds(job, key, sign)}
        values = seeds(whole, key, sign) or ({} if shared else of_workflow)
        seeded = bool(values) and all(value == seed if fixed else value for value in values.values())
        unknown = None
        try:
            tests = job_runs_tests(whole, scripts)
        except UnknownScript as script:
            # It can run tests.
            tests, unknown = True, script
        if tests:
            testing |= set(range(number, number + len(job)))
        problem = problem_of(shared[1] if shared else None, tests, seeded, seed if fixed else "a seed")
        if problem and unknown:
            problem = f"names {unknown}, which is no file here, so it is unknown whether the job runs tests; {problem}"
        markers = [(number + at, MARKER.match(line)[1]) for at, line in enumerate(job) if MARKER.match(line)]
        for at, marker in markers:
            if ALLOW.fullmatch(marker) is None:
                found.append((at, "a marker is `# property-seed: allow(<reason>)`, with its reason"))
            elif problem is None:
                found.append((at, "this marker covers no job that needs it; remove it"))
            else:
                problem = None
        if problem:
            found.append((number, problem))
    found += [(number, f"{NAME} stands in another place than the `env` of the workflow, the job or the gate; a step keeps the job's seed")
              for number, line in enumerate(lines, 1)
              if NAME in line and number not in places and (fixed or number in testing) and not line.lstrip().startswith("#")]
    return sorted(found)


def shell_scripts(root):
    """The shell scripts in `scripts` and its folders, by their path from the root."""
    return {path.relative_to(root).as_posix(): path.read_text(encoding="utf-8") for path in (root / "scripts").rglob("*.sh")}


class PropertySeeds(unittest.TestCase):
    SCRIPTS = {"scripts/tests.sh": "set -e\ncargo nextest run --archive-file tests.tar.zst\n", "scripts/build.sh": "cargo build\n",
               # They call each other.
               "scripts/wrapper.sh": "bash scripts/inner.sh\n", "scripts/inner.sh": "bash scripts/wrapper.sh\nbash scripts/tests.sh\n"}

    def lines(self, text):
        return [number for number, _ in findings(text, "7", self.SCRIPTS)]

    @staticmethod
    def workflow(job, on="pull_request:", env=""):
        return f"on:\n  {on}\n{env}jobs:\n  test:\n{job}"

    def test_every_workflow_sets_the_seed(self):
        seed = fixed_seed()
        scripts = shell_scripts(ROOT)
        paths = sorted((ROOT / ".github/workflows").glob("*.y*ml"))
        self.assertTrue(paths)
        problems = [f"{path.relative_to(ROOT).as_posix()}:{number}: {problem}" for path in paths
                    for number, problem in findings(path.read_text(encoding="utf-8"), seed, scripts)]
        problems += [f"{name}: names {NAME}, which only the workflows set" for name, text in scripts.items() if NAME in text]
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_a_job_that_runs_tests_needs_the_seed(self):
        for command in ("cargo test -p craft-geom", "cargo nextest run", "cargo llvm-cov --workspace", "bash scripts/tests.sh shard",
                        "bash scripts/wrapper.sh", "cargo +stable t --release", "cargo check && cargo test"):
            job = f"    steps:\n      - run: {command}\n"
            with self.subTest(command):
                self.assertEqual(self.lines(self.workflow(job)), [4])
                self.assertEqual(self.lines(self.workflow(job, on="push:")), [4])
                self.assertEqual(self.lines(self.workflow(job, env=f"env:\n  {NAME}: \"7\"\n")), [])
                self.assertEqual(self.lines(self.workflow(f"    env:\n      {NAME}: 7 # fixed\n{job}")), [])

    def test_a_job_without_tests_needs_none(self):
        for command in ("cargo build", "cargo clippy --all-targets", "echo cargo test", "bash scripts/build.sh",
                        "cargo test -p craft-web-host --target wasm32-unknown-unknown"):
            with self.subTest(command):
                self.assertEqual(self.lines(self.workflow(f"    steps:\n      - run: {command}\n")), [])

    def test_a_printed_script_path_runs_nothing(self):
        for command, expected in (("echo scripts/tests.sh", []), ("printf '%s' scripts/tests.sh", []), ("echo scripts/missing.sh", []),
                                  ("echo \"$(bash scripts/tests.sh)\"", [4]), ("echo start; scripts/tests.sh", [4]),
                                  ("timeout 60 bash scripts/tests.sh", [4]), ("source scripts/tests.sh", [4])):
            with self.subTest(command):
                self.assertEqual(self.lines(self.workflow(f"    steps:\n      - run: {command}\n")), expected)

    def test_scripts_in_folders_are_read(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "scripts/ci").mkdir(parents=True)
            (root / "scripts/ci/tests.sh").write_text("cargo test\n", encoding="utf-8")
            (root / "scripts/build.sh").write_text("cargo build\n", encoding="utf-8")
            scripts = shell_scripts(root)
        self.assertEqual(scripts, {"scripts/ci/tests.sh": "cargo test\n", "scripts/build.sh": "cargo build\n"})
        for script, expected in (("scripts/ci/tests.sh", [4]), ("scripts/build.sh", [])):
            found = findings(self.workflow(f"    steps:\n      - run: bash {script}\n"), "7", scripts)
            self.assertEqual([number for number, _ in found], expected, script)

    def test_an_unknown_script_may_run_tests(self):
        job = "    steps:\n      - run: bash scripts/ci/missing.sh\n"
        (number, problem), = findings(self.workflow(job), "7", self.SCRIPTS)
        self.assertEqual(number, 4)
        self.assertIn("scripts/ci/missing.sh, which is no file here", problem)
        self.assertEqual(self.lines(self.workflow(job, env=f"env:\n  {NAME}: \"7\"\n")), [])
        self.assertEqual(self.lines(self.workflow("    # property-seed: allow(it only builds)\n" + job)), [])

    def test_a_job_written_another_way_is_no_silent_skip(self):
        step = "- run: cargo build\n"
        for jobs, expected in ((f"jobs:\n  a:\n    steps:\n      {step}", []), (f"jobs: # all\n\n  # one\n  a: # it\n    steps:\n    {step}", []),
                               (f"jobs:\n    a:\n        steps:\n            {step}", [4]), (f"jobs:\n  \"a\":\n    steps:\n      {step}", [4]),
                               (f"jobs:\n  a:\n      steps:\n        {step}", [5]), (f"jobs:\n  a:\n    \"steps\":\n      {step}", [5]),
                               ("jobs:\n  a: {steps: [{run: cargo test}]}\n", [4]), ("jobs: {a: {steps: [{run: cargo test}]}}\n", [1]),
                               (f"jobs:\n  a:\n    steps:\n      {step}  \"b\":\n    steps:\n      {step}", [7]), ("jobs:\n", [3])):
            with self.subTest(jobs):
                self.assertEqual(self.lines(f"on:\n  push:\n{jobs}"), expected)

    def test_a_script_that_only_prints_its_selection_needs_none(self):
        script = "scripts/ci-workspace-tests.sh"
        for argument, expected in (("shards", []), ("audit", []), ("codecs", []), ("run", [4]), ("full", [4])):
            job = f"    steps:\n      - run: echo \"value=$(bash {script} {argument})\"\n"
            with self.subTest(argument):
                found = findings(self.workflow(job), "7", {script: "cargo nextest run\n"})
                self.assertEqual([number for number, _ in found], expected)
        checkout = f"    steps:\n      - uses: actions/checkout@v7.0.1\n        with:\n          sparse-checkout: |\n            {script}\n"
        self.assertEqual(findings(self.workflow(checkout), "7", {script: "cargo nextest run\n"}), [])

    def test_another_seed_or_place_is_refused(self):
        job = "    steps:\n      - run: cargo test\n"
        self.assertEqual(self.lines(self.workflow(job, env=f"env:\n  {NAME}: \"8\"\n")), [6])
        self.assertEqual(self.lines(self.workflow(job, env=f"env:\n  {NAME}: ${{{{ github.run_id }}}}\n")), [6])
        right = f"env:\n  {NAME}: \"7\"\n"
        self.assertEqual(self.lines(self.workflow(f"{job}        env:\n          {NAME}: 8\n", env=right)), [10])
        self.assertEqual(self.lines(self.workflow(f"    steps:\n      - run: unset {NAME}; cargo test\n", env=right)), [8])

    def test_the_gate_takes_the_seed_in_its_own_input(self):
        gate = "    uses: storytold/craft-common-actions/.github/workflows/gate.yml@main\n    with:\n"
        command = "      command: cargo test\n"
        self.assertEqual(self.lines(self.workflow(gate + command)), [4])
        # The environment of the calling workflow does not reach the gate.
        self.assertEqual(self.lines(self.workflow(gate + command, env=f"env:\n  {NAME}: \"7\"\n")), [6])
        self.assertEqual(self.lines(self.workflow(f"{gate}      env: {NAME}=7\n{command}")), [])
        block = f"      env: &env |\n        A=1\n        {NAME}=7\n"
        self.assertEqual(self.lines(self.workflow(gate + block + command)), [])
        # A second job that takes both from the first one.
        second = f"  other:\n{gate}      command: *command\n"
        first = gate + block + "      command: &command cargo test\n"
        self.assertEqual(self.lines(self.workflow(first + second)), [11])
        self.assertEqual(self.lines(self.workflow(first + second + "      env: *env\n")), [])
        self.assertEqual(self.lines(self.workflow(first + second + "      \"env\": *env # shared\n")), [])
        # The second job can take the gate itself from the first one.
        first, second = first.replace("uses: ", "uses: &gate "), second.replace(gate, "    uses: *gate\n    with:\n")
        self.assertEqual(self.lines(self.workflow(first + second + f"      env: {NAME}=7\n")), [])
        self.assertEqual(self.lines(self.workflow(first + second)), [11])

    def test_an_alias_stands_for_the_value_of_its_anchor(self):
        lines = ("a:\n  - name: &title Test\n    run: cargo test\n  - run: &block |\n      cargo build\n    shell: bash\n"
                 "  - &step\n    run: *block\nlist: &list\n- one\n- two\nlast: 1\n").splitlines()
        anchors = anchors_of(lines)
        for alias, expected in (("name: *title", ["name: Test"]), ("  \"run\": *block # again", ["  \"run\": |", "    cargo build"]),
                                ("- run: *block", ["- run: |", "    cargo build"]), ("- *step", ["- ", "  run: |", "    cargo build"]),
                                ("    - *step", ["    - ", "      run: |", "        cargo build"]), ("x: *list", ["x: ", "- one", "- two"]),
                                ("x: *other", ["x: *other"]), ("# x: *title", ["# x: *title"])):
            with self.subTest(alias):
                self.assertEqual(with_aliases([alias], anchors), expected)
        # The text of a script is no YAML.
        script = ["run: |", "    cat <<'END'", "    run: *block", "    key: &other value", "    END"]
        self.assertEqual(with_aliases(script, anchors), script)
        self.assertEqual(anchors_of(script), {})
        for key in ("- &step run: |", "run : |", "\"run\" : |"):
            with self.subTest(key):
                self.assertEqual(with_aliases([key] + script[1:], anchors), [key] + script[1:])
                self.assertNotIn("other", anchors_of([key] + script[1:]))

    def test_the_lines_that_are_text_are_told_from_yaml(self):
        for text, expected in (("- |\n  a: |\n- b: 1\n", [1]), ("a: >- # b\n  c\n\n  d\ne: 1\n", [1, 2, 3]), ("a: b\n  'c\nd: 1\n", [1]), ("a:\n  b\n  \"c\nd: 1\n", [2]),
                               ("# a\n%YAML 1.2\n---\na: b\nc: |\n  d\n", [5]), ("a: b\n  %c\nd: 1\n", [1]),
                               ("a: 'b\n  c: |\n  d'\ne: |\n  f\n", [1, 2, 4]), ("a: {b: \"c\n  d\", e: f}\ng: 1\n", [1]),
                               # Lines with keys, markers, comments and anchors, after which the next line is one of YAML.
                               ("---\na: &a\n  b: 1\n<<: *a\nc: # d\n  - &e\n    f: 1\n  -\n    g: \"h\"\n", []), ("a b: \"c\n  d\"\n", [1]),
                               ("a:\n  - b # c: \"d\n  - 'e\n    f'\n", [3]),
                               # A value below its key or dash goes on in each line that is indented further than that one.
                               ("a:\n    b\n  'c\nd: 1\n", [2]), ("a:\n  -\n      b\n    'c\n  - d: \"e\n     f\"\n", [3, 5])):
            with self.subTest(text):
                self.assertEqual(sorted(literal_lines(text.splitlines())), expected)

    def test_a_key_can_have_a_space_before_its_colon(self):
        anchors = anchors_of(["command : &command cargo test"])
        self.assertEqual(with_aliases(["command : *command", "\"run\" : *command"], anchors), ["command : cargo test", "\"run\" : cargo test"])

    def test_a_second_job_can_take_the_steps_of_the_first(self):
        for gap in ("", "\n", "      # The tests.\n", "    # The tests.\n"):
            first = f"    env:\n      {NAME}: \"7\"\n    steps: &steps\n{gap}    - run: cargo test\n"
            with self.subTest(gap):
                text = self.workflow(first)
                self.assertEqual(self.lines(text + "  other:\n    steps: *steps\n"), [text.count("\n") + 1])
        step = f"    env:\n      {NAME}: \"7\"\n    steps:\n      - &tests\n        name: Test\n      # The command.\n        run: cargo test\n"
        text = self.workflow(step)
        self.assertEqual(self.lines(text + "  other:\n    steps:\n      - *tests\n"), [text.count("\n") + 1])

    def test_the_seed_can_have_a_quoted_key(self):
        job = "    steps:\n      - run: cargo test\n"
        self.assertEqual(self.lines(self.workflow(job, env=f"\"env\":\n  '{NAME}': \"7\"\n")), [])
        self.assertEqual(self.lines(self.workflow(job, env=f"\"env\":\n  \"{NAME}\": \"8\"\n")), [6])

    def test_a_shared_workflow_is_listed(self):
        uses = "    uses: storytold/craft-common-actions/.github/workflows/{}.yml@main\n"
        self.assertEqual(self.lines(self.workflow(uses.format("house-rules"))), [])
        self.assertEqual(self.lines(self.workflow(uses.format("sonarcloud"))), [4])
        self.assertEqual(self.lines(self.workflow(uses.format("another"))), [4])

    def test_a_scheduled_run_passes_a_seed_of_its_own(self):
        job = "    steps:\n      - run: cargo test\n"
        self.assertEqual(self.lines(self.workflow(job, on="schedule:")), [4])
        chosen = f"    env:\n      {NAME}: ${{{{ needs.seed.outputs.seed }}}}\n"
        self.assertEqual(self.lines(self.workflow(chosen + job, on="schedule:")), [])
        # A step with another seed than the one the run names, and a job that only names it.
        override = f"        env:\n          {NAME}: 8\n"
        self.assertEqual(self.lines(self.workflow(chosen + job + override, on="schedule:")), [10])
        names = f"    steps:\n      - run: printf '{NAME}=%s cargo test' 7\n"
        self.assertEqual(self.lines(self.workflow(names, on="schedule:")), [])

    def test_an_exception_has_a_reason_and_covers_its_job(self):
        job = "    steps:\n      - run: cargo test\n"
        allowed = "    # property-seed: allow(searches with new seeds)\n"
        self.assertEqual(self.lines(self.workflow(allowed + job)), [])
        self.assertEqual(self.lines(self.workflow(f"{allowed}{job}  other:\n{job}")), [8])
        self.assertEqual(self.lines(self.workflow("    # property-seed: allow()\n" + job)), [4, 5])
        self.assertEqual(self.lines(self.workflow(allowed + "    steps:\n      - run: cargo build\n")), [5])


if __name__ == "__main__":
    unittest.main()
