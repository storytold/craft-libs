#!/usr/bin/env python3
"""Check that every CI job has a time limit, that no two gate calls save the same dependency cache entry, and that no pull
request saves files with actions/cache.

Without `timeout-minutes` GitHub stops a job only after 6 hours. A job with steps of its own sets it itself. A job that
calls a shared workflow cannot, so it passes the `timeout-minutes` input, except to a workflow of OWN_LIMIT, which has a
fixed limit and no such input.

The shared gate names its cache entry after `cache-version` and `cache-name`, without the calling workflow. rust-cache
never replaces an entry, so of two calls with the same names the first one to save decides what both restore. The legs of
one matrix job can share an entry, since they build nearly the same dependencies, and are not compared. A workflow
with `cache-mode: read` saves nothing and can name another workflow's entry to restore it. Names are compared as they are
written, so two expressions with the same result count as different.

`actions/cache` saves in every run, and no other pull request can restore an entry that a pull request saved. So a step
restores with `actions/cache/restore`, and one with `actions/cache/save` has a condition of SAVES_FOR.
"""
import importlib.util
import itertools
import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OWN_LIMIT = {"house-rules"}
EXPRESSION = re.compile(r"\$\{\{.*\}\}")
CACHE = re.compile(r"\s*(?:- )?(?P<quote>[\"']?)uses(?P=quote):\s*(?:&[\w-]+\s+)?[\"']?actions/cache(?P<part>/save)?@")
# The part of a line before a value in quotes or one written as `{..}` or `[..]`, with its dash, key and anchor.
BEFORE_VALUE = re.compile(r"\s*(?:- +)*(?:(?:\"[^\"]*\"|'[^']*'|[\w./-]+)\s*:\s+)?(?:[&!]\S*\s+)*(?=[\[{\"'])")
# The rest of a text in quotes with its last quote, and a word outside quotes in `{..}` or `[..]`.
QUOTED = {'"': re.compile(r'((?:[^"\\]|\\.)*)"'), "'": re.compile(r"((?:[^']|'')*)'")}
WORD = re.compile(r"(?:[^\s,\[\]{}:]|:(?=[^\s,\[\]{}]))+")
SAVES_FOR = ("github.ref == 'refs/heads/main' && ", "github.event_name != 'pull_request' && ")


def load_seeds():
    """test-property-seeds.py, which finds the jobs of a workflow."""
    spec = importlib.util.spec_from_file_location("property_seeds", ROOT / "scripts/test-property-seeds.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


SEEDS = load_seeds()


def value(lines, key):
    """The plain value on the line of `key`, its indentation and name, or None without the key."""
    at = SEEDS.key_at(lines, key)
    if at is None:
        return None
    # What follows a `#` in quotes would go too, but no value read here has one.
    text = re.sub(r"(?:^|\s+)#.*", "", lines[at].partition(":")[2].strip())
    text = re.sub(r"^&[\w-]+\s*", "", text)
    return text[1:-1] if len(text) > 1 and text[0] in "\"'" and text[-1] == text[0] else text


def jobs(text):
    """(line number, lines without aliases, the shared workflow it calls or None) of each job."""
    lines = text.splitlines()
    anchors = SEEDS.anchors_of(lines)
    for number, job in SEEDS.jobs_of(lines):
        job = SEEDS.with_aliases(job, anchors)
        shared = SEEDS.SHARED.search("\n".join(job))
        yield number, job, shared[1] if shared else None


def passed(job, name):
    """The value of an input that a job passes to the shared workflow it calls, or None without it."""
    job = [line for line in job if not line.lstrip().startswith("#")]
    at = SEEDS.key_at(job, "    with:")
    return None if at is None else value(SEEDS.indented(job, at), f"      {name}:")


def limit_findings(text):
    """(line number, problem) of each job without a time limit."""
    found = SEEDS.unreadable(text.splitlines())
    for number, job, shared in jobs(text):
        if shared in OWN_LIMIT:
            continue
        limit = passed(job, "timeout-minutes") if shared else value(job, "    timeout-minutes:")
        if limit is None:
            where = "input of the shared workflow" if shared else "of the job"
            found.append((number, f"has no time limit; set the `timeout-minutes` {where}"))
        elif not re.fullmatch(r"[1-9]\d*", limit) and not EXPRESSION.fullmatch(limit):
            found.append((number, f"`timeout-minutes: {limit}` is no whole number of minutes"))
    return found


def platform_of(runner):
    """The system of a runner label, and its processor where the label names one. The images of one system share a key."""
    system, *rest = runner.split("-")
    return "-".join([system, *(part for part in rest if part in {"arm", "intel"})])


def runners_of(job):
    """The runner labels that a job passes to the gate, the gate's default without the input, or None when `os` is no JSON
    list of labels."""
    given = passed(job, "os")
    if given is None:
        return ["ubuntu-24.04"]
    try:
        runners = json.loads(given)
    except ValueError:
        return None
    return runners if isinstance(runners, list) and runners and all(isinstance(runner, str) for runner in runners) else None


def saving_calls(text):
    """(line number, lines) of each gate call of a workflow that can save cache entries on main."""
    if value(text.splitlines(), "cache-mode:") != "read":
        yield from ((number, job) for number, job, shared in jobs(text) if shared == SEEDS.GATE)


def entry_findings(workflows):
    """The problem of each gate call that saves the cache entry of an earlier one, or whose runners or `cache-version` cannot
    be read. `workflows` holds the texts by name."""
    savers, found = {}, []
    for name, text in workflows.items():
        for number, job in saving_calls(text):
            at, runners, version = f"{name}:{number}", runners_of(job), passed(job, "cache-version")
            if runners is None or version == "":
                found.append(f"{at}: `os` is a JSON list of runner labels and `cache-version` is not empty; leave one out for its default")
                continue
            for platform in sorted({platform_of(runner) for runner in runners}):
                entry = platform, "v2" if version is None else version, passed(job, "cache-name") or ""
                first = savers.setdefault(entry, at)
                if first != at:
                    found.append(f"{at}: saves the same cache entry as {first} on {platform}; give one of them a `cache-name`")
    return found


def flow_tokens(lines, literal):
    """(line index, kind, text) of each part of the values written as `{..}` or `[..]` and of each value in quotes: a `mark`
    such as `{`, a `word`, a text in quotes as `quoted`, and `inside` for a line that starts within one. `literal` holds the
    indexes of the lines in block scalars."""
    quote, depth = "", 0
    for index, line in enumerate(lines):
        if index in literal:
            continue
        at, follows_quote = 0, False
        if quote:
            yield index, "inside", ""
        elif not depth:
            before = BEFORE_VALUE.match(line)
            if before is None:
                continue
            at = before.end()
        while at < len(line):
            char = line[at]
            if quote:
                rest = QUOTED[quote].match(line, at)
                if rest is None:
                    break
                quote, at, follows_quote = "", rest.end(), True
                yield index, "quoted", rest[1]
            elif char in QUOTED:
                quote, at = char, at + 1
            elif char == "#" and (at == 0 or line[at - 1].isspace()):
                break
            elif char.isspace():
                at += 1
            elif char in "{[]}," or char == ":" and (follows_quote or WORD.match(line, at) is None):
                depth += (char in "{[") - (char in "]}")
                at, follows_quote = at + 1, False
                yield index, "mark", char
            else:
                word = WORD.match(line, at)
                at, follows_quote = word.end(), False
                yield index, "word", word[0]
            if not quote and not depth:
                break


def flow_caches(lines, literal):
    """The indexes of the lines whose key `uses` in a mapping such as `{key: value, ..}` saves files, and of those that start
    inside a text in quotes. The condition of such a step is not read, and an alias there can stand for any action."""
    found, inside = set(), set()
    last, after_colon = (0, ""), False
    for index, kind, text in flow_tokens(lines, literal):
        if kind == "inside":
            inside.add(index)
        elif kind == "mark":
            after_colon = text == ":"
        elif kind == "quoted" or text[0] not in "&!":
            saves = kind == "word" and text[0] == "*" or re.match(r"actions/cache(?:/save)?@", text)
            if after_colon and last[1] == "uses" and saves:
                found.add(last[0])
            last, after_colon = (index, text), False
    return found, inside


def file_findings(text):
    """(line number, problem) of each step with actions/cache that saves files for a pull request."""
    raw, found = text.splitlines(), []
    expanded = list(SEEDS.expanded(raw, SEEDS.anchors_of(raw)))
    lines = [line for _, line in expanded]
    literal = SEEDS.literal_lines(lines)
    flows, inside_quotes = flow_caches(lines, literal)
    for index, (source, line) in enumerate(expanded):
        if index in flows:
            found.append((source + 1, "write each key of this step on its own line, so that its condition can be checked"))
            continue
        if index in literal or index in inside_quotes or line.lstrip().startswith("#"):
            continue
        match = CACHE.match(line)
        if match is None:
            continue
        # A step starts at its dash, in a line indented two less than its other keys.
        column = match.start("quote")
        start = next(at for at in range(index, -1, -1) if lines[at].startswith(" " * (column - 2) + "- "))
        step = [lines[start].replace("- ", "  ", 1), *lines[start + 1:index + 1]]
        step += itertools.takewhile(lambda line: line.startswith(" " * column) or not line.strip()
                                    or line.lstrip().startswith("#"), lines[index + 1:])
        condition = value(step, " " * column + "if:") or ""
        at = SEEDS.key_at(step, " " * column + "if:")
        # A condition can go on in the lines below it, where another part can change its result.
        below = [] if at is None else [line for line in SEEDS.indented(step, at)[1:] if line.strip() and not line.lstrip().startswith("#")]
        number = source + 1
        if match["part"] is None:
            found.append((number, "saves in every run; restore with actions/cache/restore and save with actions/cache/save"))
        elif not condition.startswith(SAVES_FOR) or "||" in condition or below:
            found.append((number, "this save step needs an `if` on one line, without `${{ }}`, that starts with "
                          + " or ".join(f"`{start}..`" for start in SAVES_FOR)))
    return found


class WorkflowLimits(unittest.TestCase):
    GATE = "    uses: storytold/craft-common-actions/.github/workflows/gate.yml@main\n    with:\n      os: '[\"ubuntu-latest\"]'\n"

    @classmethod
    def setUpClass(cls):
        cls.workflows = {path.relative_to(ROOT).as_posix(): path.read_text(encoding="utf-8")
                         for path in sorted((ROOT / ".github/workflows").glob("*.y*ml"))}

    def lines(self, text):
        """Return the line numbers of the time limit findings."""
        return [number for number, _ in limit_findings(text)]

    def test_every_job_has_a_time_limit(self):
        self.assertTrue(self.workflows)
        problems = [f"{name}:{number}: {problem}" for name, text in self.workflows.items() for number, problem in limit_findings(text)]
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_no_two_gate_calls_save_the_same_cache_entry(self):
        self.assertTrue(any(True for text in self.workflows.values() for _ in saving_calls(text)))
        problems = entry_findings(self.workflows)
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_no_step_saves_files_for_a_pull_request(self):
        self.assertTrue(any(map(CACHE.match, "\n".join(self.workflows.values()).splitlines())))
        problems = [f"{name}:{number}: {problem}" for name, text in self.workflows.items() for number, problem in file_findings(text)]
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_a_job_with_steps_sets_its_own_limit(self):
        steps = "    steps:\n      - run: make\n"
        for limit, expected in (("", [2]), ("    timeout-minutes: 20\n", []), ("    timeout-minutes: 20 # slow\n", []),
                                ("    timeout-minutes: ${{ matrix.minutes }}\n", []), ("    timeout-minutes: 0\n", [2]),
                                ("    timeout-minutes:\n", [2]), ("    # timeout-minutes: 20\n", [2])):
            with self.subTest(limit):
                self.assertEqual(self.lines(f"jobs:\n  a:\n{limit}{steps}"), expected)
        # The limit of a step is not one of the job.
        self.assertEqual(self.lines(f"jobs:\n  a:\n{steps}        timeout-minutes: 5\n"), [2])

    def test_a_call_of_a_shared_workflow_passes_the_limit(self):
        self.assertEqual(self.lines(f"jobs:\n  a:\n{self.GATE}"), [2])
        first = f"jobs:\n  a:\n{self.GATE}      timeout-minutes: &timeout 30\n"
        self.assertEqual(self.lines(f"{first}  b:\n{self.GATE}      timeout-minutes: *timeout\n"), [])
        self.assertEqual(self.lines(f"{first}  b:\n{self.GATE}"), [first.count("\n") + 1])
        self.assertEqual(self.lines("jobs:\n  a:\n" + self.GATE.replace("gate.yml", "house-rules.yml")), [])
        # The workflow can have an anchor, and the next job its alias.
        anchor, alias = self.GATE.replace("uses: ", "uses: &gate "), "    uses: *gate\n    with:\n"
        for limit, expected in (("      timeout-minutes: 30\n", []), ("", [2, 7])):
            self.assertEqual(self.lines(f"jobs:\n  a:\n{anchor}{limit or '      cache-name: a' + chr(10)}  b:\n{alias}{limit}"), expected)
        self.assertEqual(len(entry_findings({"one.yml": f"jobs:\n  a:\n{anchor}  b:\n{alias}      os: '[\"ubuntu-latest\"]'\n"})), 1)
        # The text of another key is no input.
        self.assertEqual(self.lines(f"jobs:\n  a:\n    name: >-\n      timeout-minutes: 20\n{self.GATE}"), [2])

    def test_a_comment_between_inputs_keeps_the_limit(self):
        self.assertEqual(self.lines(f"jobs:\n  a:\n{self.GATE}    # Time limit\n      timeout-minutes: 20\n"), [])

    def test_two_calls_that_save_one_entry_are_found(self):
        one = f"jobs:\n  a:\n{self.GATE}"
        for other, expected in ((one, 1), (f"{one}      cache-version: v2\n", 1), (f"{one}      cache-version: v2-other\n", 0),
                                (f"{one}      cache-name: other\n", 0), (one.replace("ubuntu", "macos"), 0),
                                (one.replace('"ubuntu-latest"', '"macos-latest","ubuntu-latest"'), 1), (f"cache-mode: read\n{one}", 0),
                                # The images of one system share a key, and the gate's default runner is one of them.
                                (one.replace("ubuntu-latest", "ubuntu-22.04"), 1), (one.replace("ubuntu-latest", "ubuntu-24.04-arm"), 0),
                                (one.replace("      os: '[\"ubuntu-latest\"]'\n", ""), 1)):
            with self.subTest(other):
                self.assertEqual(len(entry_findings({"one.yml": one, "other.yml": other})), expected)
        # Two jobs of one workflow share it as two workflows do.
        self.assertEqual(len(entry_findings({"one.yml": f"{one}  b:\n{self.GATE}"})), 1)

    def test_an_input_that_cannot_be_read_is_found(self):
        for runners in ("ubuntu-latest", "'\"ubuntu-latest\"'", "'[]'", "'[1]'", "", "${{ matrix.os }}"):
            with self.subTest(runners):
                text = f"jobs:\n  a:\n{self.GATE}".replace("'[\"ubuntu-latest\"]'", runners)
                self.assertEqual(len(entry_findings({"one.yml": text})), 1)
        self.assertEqual(len(entry_findings({"one.yml": f"jobs:\n  a:\n{self.GATE}      cache-version: ''\n"})), 1)

    def test_a_step_that_saves_needs_a_condition(self):
        head, miss = "jobs:\n  a:\n    steps:\n", "steps.files.outputs.cache-hit != 'true'"
        self.assertEqual(file_findings(f"{head}      - uses: actions/cache/restore@v6\n"), [])
        self.assertEqual([number for number, _ in file_findings(f"{head}      - uses: actions/cache@v6 # v6\n")], [4])
        for condition, expected in ((f"github.ref == 'refs/heads/main' && {miss}", []), (f"github.event_name != 'pull_request' && {miss}", []),
                                    (miss, [6]), (f"github.ref == 'refs/heads/main' && {miss} || always()", [6])):
            with self.subTest(condition):
                step = f"      - name: Save\n        if: {condition}\n        uses: actions/cache/save@v6\n        with:\n          path: a\n"
                self.assertEqual([number for number, _ in file_findings(head + step)], expected)
                # The condition of the step after it is not its own, and one can come after `uses`.
                self.assertEqual([number for number, _ in file_findings(
                    f"{head}      - uses: actions/cache/save@v6\n      - run: make\n        if: {condition}\n")], [4])
                self.assertEqual([number for number, _ in file_findings(
                    f"{head}      - uses: actions/cache/save@v6\n        if: {condition}\n")], [4] if expected else [])

    def test_a_quoted_uses_key_is_read(self):
        head, condition = "jobs:\n  a:\n    steps:\n", SAVES_FOR[0] + "steps.files.outputs.cache-hit != 'true'"
        for key in ("'uses'", '"uses"'):
            with self.subTest(key):
                step = f"      - {key}: actions/cache/save@v6\n"
                self.assertEqual([number for number, _ in file_findings(head + step)], [4])
                self.assertEqual(file_findings(f"{head}{step}        if: {condition}\n"), [])

    def test_a_cache_step_on_one_line_is_found(self):
        head = "jobs:\n  a:\n    steps:\n"
        for step, expected in (("{uses: actions/cache/save@v6, with: {path: a, key: b}}", [4]), ("{ name: Save, 'uses': \"actions/cache@v6\" }", [4]),
                               ("&step {uses: &save actions/cache/save@v6}", [4]), ("{uses: *save}", [4]),
                               ("{uses: actions/cache/restore@v6, with: {path: a, key: b}}", []), ("{uses: actions/checkout@v7}", [])):
            with self.subTest(step):
                self.assertEqual([number for number, _ in file_findings(f"{head}      - {step}\n")], expected)
        self.assertEqual(file_findings(f"{head}      # - {{uses: actions/cache@v6}}\n      - run: |\n          {{uses: actions/cache@v6}}\n"), [])

    def test_a_cache_step_in_braces_can_go_on_in_the_next_line(self):
        head = "jobs:\n  a:\n    steps:\n"
        for step, expected in (("{name: Save,\n         uses: actions/cache@v6}", [5]), ("{name: 'a, }', # }\n         \"uses\":\n         *save}", [5]),
                               ("{name: \"a \\\" b\n         c\", uses: actions/cache/save@v6}", [5]), ("{name: Save, env: {A: b}, \"uses\":actions/cache@v6}", [4]),
                               ("{name: Save,\n         uses: actions/checkout@v7}", [])):
            with self.subTest(step):
                self.assertEqual([number for number, _ in file_findings(f"{head}      - {step}\n      - uses: actions/cache@v6\n")],
                                 [*expected, 5 + step.count("\n")])

    def test_text_that_names_a_cache_action_is_no_step(self):
        head = "jobs:\n  a:\n    steps:\n"
        for step in ("run: echo ok # {uses: actions/cache@v6}", "name: \"Example, uses: actions/cache@v6\"", "name: 'It''s {uses: actions/cache@v6}'",
                     "name: \"Example,\n          uses: actions/cache@v6\"", "{name: \"Example, uses: actions/cache@v6\", run: make} # {uses: actions/cache@v6}",
                     "{run: \"make\", name: [uses, actions/cache@v6]}"):
            with self.subTest(step):
                self.assertEqual(file_findings(f"{head}      - {step}\n"), [])
                # The step after it is read.
                self.assertEqual([number for number, _ in file_findings(f"{head}      - {step}\n      - uses: actions/cache@v6\n")],
                                 [5 + step.count("\n")])

    def test_a_condition_stands_on_one_line(self):
        head = "jobs:\n  a:\n    steps:\n      - uses: actions/cache/save@v6\n"
        guard = SAVES_FOR[0] + "true"
        for below, expected in (("          || true\n", [4]), ("\n          || true\n", [4]), ("          && github.event_name != 'schedule'\n", [4]),
                                ("          # Save on main\n", []), ("        with:\n          path: a\n", [])):
            with self.subTest(below):
                self.assertEqual([number for number, _ in file_findings(f"{head}        if: {guard}\n{below}")], expected)

    def test_cache_anchors_and_aliases_are_read(self):
        head = "jobs:\n  a:\n    steps:\n"
        guard = SAVES_FOR[0] + "steps.files.outputs.cache-hit != 'true'"
        for condition, expected in (("", [5, 6, 7]), (f"        if: {guard}\n", [])):
            with self.subTest(condition):
                text = (f"{head}      - &step\n        uses: &save actions/cache/save@v6\n{condition}"
                        f"      - uses: *save\n{condition}      - *step\n")
                self.assertEqual([number for number, _ in file_findings(text)], expected)

    def test_cache_text_in_a_block_scalar_is_skipped(self):
        text = ("jobs:\n  a:\n    steps:\n      - run: |\n"
                "          - uses: actions/cache@v6\n      - uses: actions/cache@v6\n")
        self.assertEqual([number for number, _ in file_findings(text)], [6])

    def test_blank_lines_and_comments_keep_the_step_condition(self):
        head = "jobs:\n  a:\n    steps:\n      - uses: actions/cache/save@v6\n"
        condition = SAVES_FOR[0] + "steps.files.outputs.cache-hit != 'true'"
        for gap in ("\n", "      # Save on main\n"):
            with self.subTest(gap):
                self.assertEqual(file_findings(f"{head}{gap}        if: {condition}\n"), [])


if __name__ == "__main__":
    unittest.main()
