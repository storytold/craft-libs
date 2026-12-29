#!/usr/bin/env python3
"""Check that a workflow runs every wasm32-only test file under crates/*/tests.

The Workspace gate builds the tests for the desktop, where a file under `#![cfg(target_arch = "wasm32")]`
is empty, so its tests can break unseen. Each such file, and each file of a module declared under that
`cfg`, needs a `cargo test` or `cargo nextest run` for wasm32 that builds it, in a workflow that runs on
a pull request changing the file.

A command counts when it names the crate (`-p` or `--manifest-path`), builds a test target that takes the
file in, turns on the features the file's `cfg` needs, and picks no tests by name. It is read from the
text of the workflow's own `run:` steps: a script or a matrix value is not followed, and every line
is taken to run, in a shell `if` or a here-document too. A file that cannot run in CI holds a comment with
the reason:

    // wasm-tests: allow(<reason>)
"""
import fnmatch
import itertools
import re
import shlex
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# The text of a `cfg` up to its closing `)]`, which may be on another line.
CFG = r"\[cfg\(((?:(?!\)\]).)*)\)\]"
# Its first column is what tells a file's own from an inline module's.
FILE_CFG = re.compile(r"^#!" + CFG, re.M | re.S)
ITEM_CFG = re.compile("#" + CFG, re.S)
# A `mod name;` or `mod name {` with its indentation and the comments and attributes above it.
MODULE = re.compile(r"^([ \t]*)((?:(?://[^\n]*\n|#\[(?:[^\[\]]|\[[^\[\]]*\])*\])\s*)*)(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*([;{])", re.M)
# A line comment, the start of a block comment, a raw string, a string or a character.
TOKEN = re.compile(r'''//[^\n]*|/\*|r(#*)".*?"\1|"(?:\\.|[^"\\])*"|'(?:\\.[^'\n]*|[^\\'\n])\'''', re.S)
COMMENT_EDGE = re.compile(r"/\*|\*/")
MODULE_PATH = re.compile(r'#\[path\s*=\s*"([^"]+)"\]')
# Holds on every pull request, on a push or once a label starts the tests (scripts/test-run-ci.py).
STARTED = "github.workflow == 'Run CI' || github.event.pull_request.head.repo.owner.login != 'dotCooCoo'"
MARKER = re.compile(r"^\s*//\s*wasm-tests:\s*(.*?)\s*$", re.M)
ALLOW = re.compile(r"allow\(.*\S.*\)")
# The options of `cargo test` and `cargo nextest run` that leave every test of a target running, first those whose
# value may be the next word. Any other option, such as nextest's `--filterset`, may pick tests.
VALUED = {"-p", "--package", "--test", "--bin", "--example", "--bench", "--target", "--target-dir", "-F", "--features",
          "--manifest-path", "--config", "--profile", "--cargo-profile", "--color", "-j", "--jobs", "-Z"}
PLAIN = {"--lib", "--bins", "--examples", "--tests", "--benches", "--all-targets", "--all-features", "--no-default-features", "--locked",
         "--offline", "--frozen", "--release", "-r", "--no-fail-fast", "--no-capture", "--nocapture", "-v", "--verbose", "-q", "--quiet"}
SELECTORS = {"--lib", "--bins", "--bin", "--examples", "--example", "--tests", "--test", "--benches", "--bench", "--all-targets"}
WASM = (("target_arch", "wasm32"), ("target_family", "wasm"))
# The predicates whose value in a test build for wasm32-unknown-unknown does not depend on the command.
KNOWN = {"test", "unix", "windows", "target_arch", "target_family", "target_os", "target_pointer_width", "target_endian",
         "target_env", "target_abi", "target_vendor"}
MET = {*WASM, ("test", None), ("target_os", "unknown"), ("target_pointer_width", "32"), ("target_endian", "little"),
       ("target_env", ""), ("target_abi", ""), ("target_vendor", "unknown")}


def parse_cfg(text):
    """A `cfg` predicate as (name, value), where the value of `all(..)`, `any(..)` and `not(..)` is a list."""
    tokens = re.findall(r'\w+|"[^"]*"|[(),=]', re.sub(r"//.*", "", text))

    def predicate():
        name = tokens.pop(0)
        if tokens[:1] == ["="]:
            tokens.pop(0)
            return name, tokens.pop(0).strip('"')
        if tokens[:1] != ["("]:
            return name, None
        tokens.pop(0)
        parts = []
        while tokens[0] != ")":
            if tokens[0] == ",":
                tokens.pop(0)
            else:
                parts.append(predicate())
        tokens.pop(0)
        return name, parts

    return predicate()


def wasm_only(predicate, negated=False):
    """Whether a predicate, or with `negated` its opposite, holds in no other build than a wasm32 one."""
    name, value = predicate
    if name == "not":
        return wasm_only(value[0], not negated)
    if name in ("all", "any"):
        one_is_enough = (name == "all") != negated
        return bool(value) and (any if one_is_enough else all)(wasm_only(part, negated) for part in value)
    return not negated and predicate in WASM


def holds(predicate, features, unknown=False):
    """Whether a predicate holds in a test build for wasm32-unknown-unknown with `features`.

    `unknown` is the answer for one that this check does not know, such as `debug_assertions`, which follows the profile.
    `not(..)` turns it around, so a file that needs either answer to one is never taken to be built."""
    name, value = predicate
    if name in ("all", "any"):
        return (all if name == "all" else any)(holds(part, features, unknown) for part in value)
    if name == "not":
        return not holds(value[0], features, not unknown)
    if name == "feature":
        return value in features
    return predicate in MET if name in KNOWN else unknown


def on_wasm(target):
    """Whether a `[target.<target>]` table of a manifest is for wasm32-unknown-unknown."""
    cfg = re.fullmatch(r"cfg\((.*)\)", target, re.S)
    # Cargo reads a table before it knows of a test build, so `test` never holds there, as `any()` never does.
    return holds(parse_cfg(re.sub(r"\btest\b", "any()", cfg[1])), set()) if cfg else target == "wasm32-unknown-unknown"


def rust_code(path):
    """The text of a file with its block comments and the strings of more than one line blank, line for line.

    A `mod` or `cfg` in a string of one line does not start the line, so it is not read as one."""
    text, kept, index = path.read_text(encoding="utf-8"), [], 0
    while match := TOKEN.search(text, index):
        start, end = match.span()
        depth = 1 if match[0] == "/*" else 0
        while depth and (edge := COMMENT_EDGE.search(text, end)):  # A block comment may hold others.
            depth, end = depth + (1 if edge[0] == "/*" else -1), edge.end()
        token = text[start:end]
        kept += text[index:start], re.sub(r"[^\n]", " ", token) if token.startswith("/*") or "\n" in token else token
        index = end
    return "".join(kept) + text[index:]


def file_cfgs(path):
    return [parse_cfg(cfg) for cfg in FILE_CFG.findall(rust_code(path))]


def modules(source, folder, beside):
    """(file, cfgs, folder of its own modules) of each `mod name;` in `source`, inline modules included.

    A module's file is in `folder`, or with a `#[path]` relative to `beside`."""
    match = MODULE.search(source)
    while match:
        indent, attributes, name, ends = match.groups()
        attributes = re.sub(r"^\s*//.*", "", attributes, flags=re.M)
        cfgs = [parse_cfg(cfg) for cfg in ITEM_CFG.findall(attributes)]
        named, last = MODULE_PATH.search(attributes), match.end()
        if ends == "{":  # rustfmt puts the closing brace in the column of the `mod`.
            close = re.compile(rf"^{indent}\}}", re.M).search(source, last)
            if close:
                inside, body = beside / named[1] if named else folder / name, source[last:close.start()]
                cfgs += [parse_cfg(cfg) for cfg in re.findall(rf"^{indent}    #!{CFG}", body, re.M | re.S)]
                yield from ((file, cfgs + item, own) for file, item, own in modules(body, inside, inside))
                last = close.end()
        else:
            places = [(folder / f"{name}.rs", folder / name), (folder / name / "mod.rs", folder / name)]
            if named:
                file = (beside / named[1]).resolve()
                places = [(file, file.parent)]
            yield from ((file, cfgs, own) for file, own in places if file.is_file())
        match = MODULE.search(source, last)


class Crate:
    """A crate's test targets and the files under its tests folder that each takes in."""

    def __init__(self, folder):
        self.manifest = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))
        self.folder, self.package = folder, self.manifest["package"]["name"]
        self.builds = {}  # {file: [(target's name, its Cargo.toml table, every cfg on the way to the file)]}
        tests = folder / "tests"
        roots = []
        for test in self.manifest.get("test", []):  # Without a `path`, a target is one file or a folder with a `main.rs`.
            places = [folder / test["path"]] if "path" in test else [tests / f"{test['name']}.rs", tests / test["name"] / "main.rs"]
            roots += [(test, place) for place in places if place.is_file()][:1]
        if self.manifest["package"].get("autotests", True):
            # Cargo finds no target of its own with the name or the file of one in the manifest.
            taken = {root for _, root in roots} | {test["name"] for test in self.manifest.get("test", [])}
            found = [(root.stem if root.parent == tests else root.parent.name, root) for root in [*tests.glob("*.rs"), *tests.glob("*/main.rs")]]
            roots += [({"name": name}, root) for name, root in found if name not in taken and root not in taken]
        for test, root in roots:
            self.take((test["name"], test), root, root.parent, [])
        # The library's own test executable, whose name here is None, takes in the files that its modules name by path.
        library = self.manifest.get("lib", {})
        root = folder / library.get("path", "src/lib.rs")
        if root.is_file():
            self.take((None, library), root, root.parent, [])

    def take(self, target, file, folder, cfgs, seen=()):
        """Records that `target` takes in `file`, declared under `cfgs`, and the modules of `file`."""
        if file in seen:
            return
        cfgs = cfgs + file_cfgs(file)
        self.builds.setdefault(file, []).append((*target, cfgs))
        for child, item, inside in modules(rust_code(file), folder, file.parent):
            self.take(target, child, inside, cfgs + item, (*seen, file))

    def wasm_only(self, file):
        """Whether only a wasm32 build has the tests of `file`."""
        builds = [cfgs for _, _, cfgs in self.builds.get(file, [])] or [file_cfgs(file)]
        return all(any(map(wasm_only, cfgs)) for cfgs in builds)

    def dependency_features(self, on_host):
        """{name: whether a wasm32 build has it} of the optional dependencies that are features by their own name.

        Those are the ones that no feature names with `dep:`, and the ones that `[features]` has an entry for. Cargo compares
        the target of a build-dependency with the host, and `on_host` holds the targets that fit it."""
        found, tables = {}, [(True, True, self.manifest)]
        for target, table in self.manifest.get("target", {}).items():
            tables.append((on_wasm(target), target in on_host, table))
        for built, built_on_host, table in tables:
            for kind, has in (("dependencies", built), ("build-dependencies", built_on_host)):
                for name, dependency in table.get(kind, {}).items():
                    if isinstance(dependency, dict) and dependency.get("optional"):
                        found[name] = found.get(name, False) or has
        features = self.manifest.get("features", {})
        named = {item for items in features.values() for item in items}
        return {name: built for name, built in found.items() if name in features or f"dep:{name}" not in named}

    def own_features(self):
        """The features that a dev-dependency of the crate on itself turns on in each of its test builds."""
        found = []
        for table in [self.manifest, *(table for target, table in self.manifest.get("target", {}).items() if on_wasm(target))]:
            for name, dependency in table.get("dev-dependencies", {}).items():
                # Without the path it can be a published version of the crate.
                if (isinstance(dependency, dict) and dependency.get("package", name) == self.package and "path" in dependency
                        and (self.folder / dependency["path"]).resolve() == self.folder.resolve()):
                    found += dependency.get("features", []) + (["default"] if dependency.get("default-features", True) else [])
        return found

    def features(self, options, on_host):
        """The features a command turns on, with those that they turn on in the crate."""
        table, dependencies = self.manifest.get("features", {}), self.dependency_features(on_host)
        names = {name for name, _ in options}
        if "--all-features" in names:
            return {*table, *dependencies}
        given = [feature.removeprefix(f"{self.package}/") for name, value in options if name in ("-F", "--features")
                 for feature in re.split(r"[ ,]+", value)]
        given += self.own_features() + ([] if "--no-default-features" in names else ["default"])
        enabled = set()
        while given:
            feature = given.pop()
            if feature not in enabled:
                enabled.add(feature)
                # `name/feature` turns on the optional dependency too where the build has it, and `name?/feature` does not.
                given += table.get(feature, []) + [name for name, built in dependencies.items() if built and feature.startswith(f"{name}/")]
        return enabled

    def runs(self, options, file, root):
        """Whether a command's options build and run the tests of `file`."""
        def matches(name, *wanted):
            return any(fnmatch.fnmatchcase(name, value) for option, value in options if option in wanted)

        names = {name for name, _ in options}
        manifests = [(root / value).resolve() for name, value in options if name == "--manifest-path"]
        if names & {"-p", "--package"}:
            if not matches(self.package, "-p", "--package"):
                return False
        elif self.folder / "Cargo.toml" not in manifests:
            return False
        whole = not names & SELECTORS or names & {"--tests", "--all-targets"}
        # The host is not known here, so the tests have to run whichever targets of build-dependencies fit it.
        targets = [target for target, table in self.manifest.get("target", {}).items() if "build-dependencies" in table]
        hosts = [set(some) for count in range(len(targets) + 1) for some in itertools.combinations(targets, count)]
        return all(any((whole and table.get("test", True) or ("--lib" in names if target is None else matches(target, "--test")))
                       and features.issuperset(table.get("required-features", [])) and all(holds(cfg, features) for cfg in cfgs)
                       for target, table, cfgs in self.builds.get(file, []))
                   for features in (self.features(options, on_host) for on_host in hosts))

    def command(self, file):
        target = self.builds[file][0][0]
        return f"cargo test -p {self.package} {f'--test {target}' if target else '--lib'} --locked --target wasm32-unknown-unknown"


def indent_of(line):
    """The column of a workflow line's key, after the `- ` of a list item."""
    return len(re.match(r"\s*(?:- +)*", line)[0])


def rest_of_value(lines, index, indent):
    """The lines from `index` on that continue the value of a key in column `indent`."""
    last = index
    while last < len(lines) and (not lines[last].strip() or len(lines[last]) - len(lines[last].lstrip()) > indent):
        last += 1
    return lines[index:last]


def joined(value, rest):
    """A value and the lines that continue it as one line, without the comments among them."""
    return " ".join([value, *(line.strip() for line in rest if not line.lstrip().startswith("#"))]).strip()


def without_skipped_needs(lines):
    """A workflow's lines with those of each job blank that `needs` a job whose lines are blank.

    GitHub skips such a job too, unless its own `if` calls `always()` or `cancelled()`. One that calls `success()` or
    `failure()` as well is taken to be skipped."""
    kept, jobs = list(lines), {}
    start = next((index + 1 for index, line in enumerate(lines) if re.match(r"jobs:\s*(#.*)?$", line)), len(lines))
    column = next((indent_of(line) for line in lines[start:] if line.strip() and not line.lstrip().startswith("#")), 0)
    for index in range(start, len(lines)):
        if name := re.match(rf" {{{column}}}[\"']?([\w-]+)[\"']?:\s*(#.*)?$", lines[index]):
            jobs[name[1]] = index + 1, index + 1 + len(rest_of_value(lines, index + 1, column))
    skipped = None
    while skipped is None or skipped:
        blank = {name for name, (first, last) in jobs.items() if not any(line.strip() for line in kept[first:last])}
        skipped = [span for name, span in jobs.items() if name not in blank and needed(kept[slice(*span)]) & blank]
        for first, last in skipped:
            kept[first:last] = [""] * (last - first)
    return kept


def needed(job):
    """The names of the jobs that have to run before the job with these lines does."""
    lines = [re.sub(r"(^|\s)#.*", "", line) for line in job]
    column = min((indent_of(line) for line in lines if line.strip()), default=0)
    text = "\n".join(line[column:] for line in lines)
    needs, condition = (re.search(rf"^{key}:(.*(?:\n(?:[ -].*)?)*)", text, re.M) for key in ("needs", "if"))
    calls = set(re.findall(r"\b(always|cancelled|success|failure)\(", condition[1])) if condition else set()
    if needs is None or calls and not calls & {"success", "failure"}:
        return set()
    return set(re.findall(r"[A-Za-z_][\w-]*", needs[1]))


def on_pull_requests(lines):
    """A workflow's lines with those of each step and job that does not run on a pull request blank.

    That is one under an `if` that holds `false` or names the event or the ref, other than the plain
    `github.event_name == 'pull_request'` and `github.event_name != 'push'` and the condition STARTED, and a job that
    needs such a job."""
    kept, script_end = list(lines), 0
    for index, line in enumerate(lines):
        key = re.match(r"\s*(?:- +)*(if|run):(\s|$)", line)
        if key is None or index < script_end:  # An `if:` in the text of a script is no condition.
            continue
        rest = rest_of_value(lines, index + 1, indent_of(line))
        if key[1] == "run":
            script_end = index + 1 + len(rest)
            continue
        first = re.sub(r"\s#.*", "", line).partition("if:")[2]
        value = joined(first, rest)
        if value[:1] in ("'", '"'):  # A comment can only follow the closing quote.
            value = re.sub(r"""^("(?:[^"\\]|\\.)*"|'(?:[^']|'')*')\s+#.*$""", r"\1", value)
        elif value[:1] not in ("|", ">"):
            value = joined(first, [re.sub(r"\s#.*", "", text) for text in rest])
        condition = re.match(r"""\s*(?:[>|][-+\d]*\s)?\s*["']?(?:\$\{\{)?\s*(.*?)\s*(?:\}\})?["']?\s*$""", value)
        # The match above can leave out a quote at the end.
        if condition[1].rstrip("'") == STARTED.rstrip("'") or not re.search(r"(?<!!)\bfalse\b|\bgithub\s*(\.\s*|\[\s*['\"]+)(event|event_name|(base_|head_)?ref)\b", condition[1]) or re.fullmatch(
                r"github\.event_name *(== *'pull_request|!= *'(push|schedule|workflow_dispatch))'?", condition[1]):
            continue
        indent, first, last = indent_of(line), index, index + 1
        while first and not (lines[first].lstrip().startswith("- ") and indent_of(lines[first]) == indent):
            if lines[first - 1].strip() and indent_of(lines[first - 1]) < indent:
                break
            first -= 1
        while last < len(lines) and (not lines[last].strip() or len(lines[last]) - len(lines[last].lstrip()) >= indent):
            last += 1
        kept[first:last] = [""] * (last - first)
    return without_skipped_needs(kept)


def scripts(workflow):
    """The text of each `run:` step of a workflow."""
    lines, index = on_pull_requests(workflow.splitlines()), 0
    while index < len(lines):
        match = re.match(r"\s*(?:- +)*run: *(.*)$", lines[index])
        indent = indent_of(lines[index])
        index += 1
        if match is None:
            continue
        value, block = match[1].strip(), rest_of_value(lines, index, indent)
        index += len(block)
        if value[:1] in ("|", ">"):
            yield ("\n" if value[0] == "|" else " ").join(block)
            continue
        value = joined(value, block)
        yield value[1:-1] if value[:1] in ("'", '"') and value[-1:] == value[:1] else value


def test_options(words):
    """[(option, value)] of a command that runs whole test targets for wasm32, or None for any other command."""
    while words and re.match(r"\w+=", words[0]):
        words = words[1:]
    if words[:1] in (["python"], ["python3"]) and words[1:2] == ["scripts/ci-deny-warnings.py"]:  # It runs the command after it.
        words = words[2:]
    if words[:1] != ["cargo"]:
        return None
    words = words[1:]
    if words[:1] and words[0].startswith("+"):
        words = words[1:]
    if words[:1] in (["test"], ["t"]):
        words = words[1:]
    elif words[:2] in (["nextest", "run"], ["nextest", "r"]):
        words = words[2:]
    else:
        return None
    options = []
    while words:
        name, equals, value = words.pop(0).partition("=")
        if name in VALUED:
            value = value if equals else words.pop(0) if words else ""
        elif name not in PLAIN:  # A test's name, arguments of the test executable, or an option that may pick tests.
            return None
        options.append((name, value))
    return options if ("--target", "wasm32-unknown-unknown") in options else None


def wasm_tests(workflow):
    """The options of each command of a workflow that runs whole test targets for wasm32."""
    for script in scripts(workflow):
        script = re.sub(r"^\s*#.*$", "", script, flags=re.M).replace("\\\n", " ")
        for command in re.split(r"&&|\|\||[;|\n]", script):
            try:
                options = test_options(shlex.split(command, comments=True))
            except ValueError:  # A quote that closes on another line.
                continue
            if options is not None:
                yield options


def pull_request_paths(workflow):
    """The path filter of a workflow's pull requests: None without one, and [] when it does not run on them."""
    lines = [re.sub(r"(^|\s)#.*", "", line) for line in workflow.splitlines()]
    start = next((index for index, line in enumerate(lines) if re.match(r"""["']?on["']?:""", line)), None)
    if start is None:
        return []
    if re.search(r"\bpull_request\b", lines[start]):  # `on: [push, pull_request]`
        if "{" in lines[start]:
            raise AssertionError(f"a pull_request filter this check cannot read: {lines[start]}")
        return None
    block, inside = [], False
    for code in lines[start + 1:]:
        if code.strip() == "- pull_request" and not block:  # `on:` with a list of events
            return None
        if not code.strip():
            continue
        indent = len(code) - len(code.lstrip())
        if indent == 0:
            break
        if indent == 2:
            inside = code.strip().startswith("pull_request:")
            if inside:
                block.append("")
        elif inside:
            block.append(code)
        if inside and "{" in code:
            raise AssertionError(f"a pull_request filter this check cannot read: {code.strip()}")
    if not block:
        return []
    filters = {}
    for line in block[1:]:
        name, _, value = line.strip().partition(":")
        if line.lstrip().startswith("- ") and filters:
            filters[list(filters)[-1]].append(line.strip()[2:])
        elif name in ("types", "branches", "paths") and re.fullmatch(r"(\[.*\])?", value.strip()):
            filters[name] = value.strip()[1:-1].split(",")
        else:
            raise AssertionError(f"a pull_request filter this check cannot read: {line.strip()}")
    filters = {name: [item.strip().strip("\"'") for item in items if item.strip()] for name, items in filters.items()}
    if "synchronize" not in filters.get("types", ["synchronize"]) or not filter_matches("main", filters.get("branches", ["main"])):
        return []  # Not on a push to the pull request, or not on one for main.
    return filters.get("paths")


def filter_matches(path, patterns):
    """Whether GitHub's path or branch filter lets `path` through; a later pattern overrides an earlier one."""
    matched = False
    for pattern in patterns:
        if re.search(r"[?+\[\]\\]", pattern):
            raise AssertionError(f"a pull_request filter this check cannot read: {pattern}")
        expression = "".join({"**/": "(?:.*/)?", "**": ".*", "*": "[^/]*"}.get(part, re.escape(part))
                             for part in re.split(r"(\*\*/|\*\*|\*)", pattern.removeprefix("!")))
        if re.fullmatch(expression, path):
            matched = not pattern.startswith("!")
    return matched


def test_files(root):
    """{file: (its crate, whether only a wasm32 build has it)} of the files under each crate's tests folder."""
    crates, found = {}, {}
    for path in sorted((root / "crates").glob("**/tests/**/*.rs")):
        folder = next((parent for parent in path.parents if (parent / "Cargo.toml").is_file()), None)
        if folder is None or "fixtures" in path.relative_to(root).parts or folder / "tests" not in path.parents:
            continue
        if folder not in crates:
            crates[folder] = Crate(folder)
        found[path] = crates[folder], crates[folder].wasm_only(path)
    return found


def findings(root):
    workflows = []
    for path in sorted((root / ".github/workflows").glob("*.y*ml")):
        text = path.read_text(encoding="utf-8-sig")
        tests = list(wasm_tests(text))
        if tests:
            workflows.append((pull_request_paths(text), tests))
    found = []
    for path, (crate, gated) in test_files(root).items():
        name = path.relative_to(root).as_posix()
        run = not gated or any(crate.runs(options, path, root) for paths, tests in workflows
                               if paths is None or filter_matches(name, paths) for options in tests)
        markers = MARKER.findall(rust_code(path))
        if any(ALLOW.fullmatch(marker) is None for marker in markers):
            found.append(f"{name}: a marker is `// wasm-tests: allow(<reason>)`, with its reason")
        elif markers and run:
            found.append(f"{name}: no wasm32 test here needs this marker; remove it")
        elif not markers and not run and path not in crate.builds:
            found.append(f"{name}: no test target of {crate.package} takes this file in; declare it as a module of one")
        elif not markers and not run:
            found.append(f"{name}: no workflow that runs on a pull request changing this file runs its wasm32 tests; add "
                         f"`{crate.command(path)}`, with the features its `cfg` needs, and the crate's path to "
                         ".github/workflows/web-host.yml, or `// wasm-tests: allow(<reason>)` to the file")
    return found


class WasmTestTargets(unittest.TestCase):
    GATE = '#![cfg(target_arch = "wasm32")]\n'
    MANIFEST = '[package]\nname = "craft-web"\n[features]\ndefault = ["js"]\njs = []\nbrowser = ["dom"]\ndom = []\n'
    RUN = "cargo test -p craft-web --locked --target wasm32-unknown-unknown"

    def check(self, files, command=RUN, on='  pull_request:\n    paths: ["crates/web/**"]\n', manifest=MANIFEST, checkout="."):
        """The findings in a repository of one crate and one workflow, by file."""
        with tempfile.TemporaryDirectory() as folder:
            root = (Path(folder) / checkout).resolve()
            files = {f"crates/web/{name}": text for name, text in files.items()}
            files["crates/web/Cargo.toml"] = manifest
            files[".github/workflows/web.yml"] = f"name: Web\non:\n{on}jobs:\n  test:\n    steps:\n      - run: {command}\n"
            for name, text in files.items():
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(text, encoding="utf-8")
            return [finding.partition(": ")[0].removeprefix("crates/web/") for finding in findings(root)]

    def test_a_workflow_runs_every_wasm32_test_file(self):
        self.assertTrue(test_files(ROOT)[ROOT / "crates/ui-contract/tests/web_access.rs"][1])
        problems = findings(ROOT)
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_a_file_no_workflow_runs_is_named(self):
        self.assertEqual(self.check({"tests/page.rs": self.GATE}, command="cargo test --workspace"), ["tests/page.rs"])
        self.assertEqual(self.check({"tests/page.rs": self.GATE}), [])

    def test_only_a_wasm32_file_needs_a_run(self):
        for cfg, needs in (
            ('target_arch = "wasm32"', True),
            ('target_family = "wasm"', True),
            ('all(target_arch = "wasm32", feature = "js")', True),
            ('all(\n    target_arch = "wasm32",\n    feature = "js",\n)', True),
            ('any(all(target_arch = "wasm32", unix), target_family = "wasm")', True),
            ('not(target_arch = "wasm32")', False),
            ('any(target_arch = "wasm32", unix)', False),
            ('all(unix, not(target_arch = "wasm32"))', False),
            ('not(not(target_arch = "wasm32"))', True),
            ('not(any(not(target_arch = "wasm32"), unix))', True),
            ('not(all(not(target_arch = "wasm32"), unix))', False),
            ('not(target_arch = "x86_64")', False),
            ('feature = "js"', False),
            ("unix", False),
        ):
            with self.subTest(cfg):
                found = self.check({"tests/page.rs": f"#![cfg({cfg})]\n"}, command="cargo build")
                self.assertEqual(found, ["tests/page.rs"] if needs else [])

    def test_a_module_under_the_gate_needs_a_run(self):
        gate = '#[cfg(target_arch = "wasm32")]\n'
        for declared in (f"{gate}mod web;", f"{gate}// The page.\n#[rustfmt::skip]\npub(crate) mod web;", f'#[cfg(feature = "js")]\n{gate}mod web;'):
            with self.subTest(declared):
                module = f"#[cfg(unix)]\nmod disk;\n{declared}\nmod both;\n"
                files = {"tests/it/main.rs": module, "tests/it/disk.rs": "", "tests/it/both.rs": "", "tests/it/web.rs": ""}
                self.assertEqual(self.check(files, command="cargo build"), ["tests/it/web.rs"])
                self.assertEqual(self.check(files, command=self.RUN + " --test it"), [])
                files = {"tests/page.rs": module, "tests/disk.rs": "", "tests/both.rs": "", "tests/web/mod.rs": ""}
                self.assertEqual(self.check(files, command="cargo build"), ["tests/web/mod.rs"])
                self.assertEqual(self.check(files, command=self.RUN + " --test page"), [])
        for inline, found in ((f"mod inner {{\n    #[cfg(target_arch = \"wasm32\")]\n    mod web;\n}}\n", True), (f"{gate}mod inner {{\n    mod web;\n}}\n", True),
                              (f"mod inner {{\n    {self.GATE}    mod web;\n}}\n", True),
                              (f"{gate}mod inner {{\n    fn web() {{}}\n}}\nmod web;\n", False)):
            with self.subTest(inline):
                files = {"tests/it/main.rs": inline, "tests/it/web.rs": "", "tests/it/inner/web.rs": ""}
                self.assertEqual(self.check(files, command="cargo build"), ["tests/it/inner/web.rs"] if found else [])
                self.assertEqual(self.check(files, command=self.RUN + " --test it"), [])
        helper = f"mod inner {{\n    {self.GATE}    fn web() {{}}\n}}\n"  # Only the inline module is wasm32's alone.
        self.assertEqual(self.check({"tests/page.rs": helper}, command="cargo build"), [])
        # The modules of a gated file are under its gate, unless a desktop test takes them in too.
        files = {"tests/it/main.rs": self.GATE + "mod web;\n", "tests/it/web.rs": ""}
        self.assertEqual(self.check(files, command="cargo build"), ["tests/it/main.rs", "tests/it/web.rs"])
        files = {"tests/page.rs": self.GATE + "mod web;\n", "tests/desk.rs": "mod web;\n", "tests/web/mod.rs": ""}
        self.assertEqual(self.check(files, command="cargo build"), ["tests/page.rs"])

    def test_the_text_of_a_comment_or_string_declares_nothing(self):
        module = "mod web;\n"
        for hidden in (f"/*\n{module}*/\n", f"/* /* */\n{module}*/\n", f'const CODE: &str = "\n{module}";\n',
                       f'const CODE: &str = r#""\n{module}"#;\n', f"const QUOTE: char = '\"';\n/*\n{module}*/\nconst END: char = '\"';\n"):
            with self.subTest(hidden):
                files = {"tests/it/main.rs": self.GATE + hidden, "tests/it/web.rs": self.GATE}
                self.assertEqual(self.check(files, command=self.RUN + " --test it"), ["tests/it/web.rs"])
        for shown in (module, f"// It isn't in a /* comment.\n{module}", f'const OPEN: &str = "/*";\n{module}', f"/* one */\n{module}",
                      f'#[cfg(feature = "js")]\n/* The page. */\n{module}'):
            with self.subTest(shown):
                files = {"tests/it/main.rs": self.GATE + shown, "tests/it/web.rs": self.GATE}
                self.assertEqual(self.check(files, command=self.RUN + " --test it"), [])
        self.assertEqual(self.check({"tests/page.rs": f"/*\n{self.GATE}*/\n"}, command="cargo build"), [])

    def test_commands_that_run_the_file(self):
        for command in (
            self.RUN,
            self.RUN + " --test page",
            self.RUN + " --test other --test=page",
            self.RUN + " --tests",
            self.RUN + " && echo done",
            f"python scripts/ci-deny-warnings.py {self.RUN}",
            "CRAFT=1 cargo +stable test --package=craft-web --target=wasm32-unknown-unknown",
            "cargo nextest run -p 'craft-*' --target wasm32-unknown-unknown",
            "cargo test --manifest-path crates/web/Cargo.toml --target wasm32-unknown-unknown",
            f'"{self.RUN}"',
            f"|\n          echo start\n          {self.RUN} \\\n            --test page",
            f">\n          {self.RUN}\n          --test page",
            f"{self.RUN}\n        if: ${{{{ !cancelled() }}}}\n      - run: true\n        if: false",
            f"{self.RUN}\n        if: github.event_name == 'pull_request'",
            f"{self.RUN}\n        if: {STARTED}",
            f"{self.RUN}\n        if: ${{{{ {STARTED} }}}}",
            f"{self.RUN}\n        if: ${{{{ !false }}}}",
            f"{self.RUN}\n        if: ${{{{ github.event_name != 'push' }}}}",
            f"{self.RUN}\n        if: >-  # Not on main.\n          github.event_name\n          != 'push'",
            f"{self.RUN}\n          --test page",
            f"|\n          cat > note.yml <<END\n          if:\n            github.event_name == 'push'\n          END\n          {self.RUN}",
        ):
            with self.subTest(command):
                self.assertEqual(self.check({"tests/page.rs": self.GATE}, command=command), [])

    def test_commands_that_do_not(self):
        for command in (
            "cargo test -p craft-web",
            "cargo check -p craft-web --tests --target wasm32-unknown-unknown",
            "cargo clippy -p craft-web --all-targets --target wasm32-unknown-unknown",
            "cargo test -p craft-web-host --target wasm32-unknown-unknown",
            "cargo test --manifest-path crates/other/Cargo.toml --target wasm32-unknown-unknown",
            "cargo test -p craft-web --target wasm32-wasip1",
            self.RUN + " --no-run",
            self.RUN + " --lib",
            self.RUN + " --test other",
            self.RUN + " page::loads",
            self.RUN + " -- page::loads",
            "cargo nextest run -p craft-web --target wasm32-unknown-unknown '--filterset=none()'",
            "echo " + self.RUN,
            "true # " + self.RUN,
            f"true\n      # - run: {self.RUN}",
            f"true\n        name: {self.RUN}",
            f"true\n        env:\n          command: {self.RUN}",
            f"{self.RUN}\n        if: false",
            f"{self.RUN}\n        if: github.event_name == 'push'",
            f"{self.RUN}\n        if: github.event_name != 'pull_request'",
            f"{self.RUN}\n        if: github.base_ref == 'release'",
            f"{self.RUN}\n        if: ({STARTED}) && github.event_name == 'push'",
            f"{self.RUN}\n        if: github.event_name == 'pull_request' && github.ref == 'refs/heads/main'",
            f"{self.RUN}\n        if: >-\n          github.event_name == 'push'",
            f"{self.RUN}\n        if: |  # Only on main.\n          ${{{{ github.event_name == 'push' }}}}",
            f"{self.RUN}\n        if: github.event_name != 'push'\n          && github.ref == 'refs/heads/main'",
            f"{self.RUN}\n        if: ${{{{ false }}}}\n          # Off for now.",
            f"{self.RUN}\n        if:\n          false # Off for now.",
            f"{self.RUN}\n        if:\n          'false' # Off for now.",
            f"{self.RUN}\n          page::loads",
            f"true\n          # Not here; {self.RUN}",
            f"true\n      - if: >-\n          false\n        run: {self.RUN}",
            f"true\n      - if: ${{{{ false }}}}\n        run: {self.RUN}",
            f"true\n  off:\n    if: false\n    steps:\n      - run: {self.RUN}",
            f"{self.RUN}\n        if: ${{{{ false && always() }}}}",
            f"{self.RUN}\n        if: ${{{{ github['event_name'] == 'push' }}}}",
            f"echo scripts/ci-deny-warnings.py {self.RUN}",
        ):
            with self.subTest(command):
                self.assertEqual(self.check({"tests/page.rs": self.GATE}, command=command), ["tests/page.rs"])

    def test_a_job_that_needs_a_skipped_job_does_not_run(self):
        def after(gate, web, more=""):
            return f"true\n  gate:\n    if: {gate}\n    steps:\n      - run: true\n{more}  web:\n{web}    steps:\n      - run: {self.RUN}"

        push = "github.event_name == 'push'"
        for needs in ("    needs: gate\n", "    needs: [test, gate]  # Both.\n", "    needs:\n      - test\n      - gate\n",
                      "    needs:\n    - gate\n", "    needs: gate\n    if: success()\n", "    needs: gate\n    if: always() && success()\n"):
            with self.subTest(needs):
                self.assertEqual(self.check({"tests/page.rs": self.GATE}, command=after(push, needs)), ["tests/page.rs"])
                self.assertEqual(self.check({"tests/page.rs": self.GATE}, command=after("success()", needs)), [])
        for web in ("", "    needs: test\n", "    needs: gate\n    if: always()\n", "    if: ${{ !cancelled() }}\n    needs: [gate]\n"):
            with self.subTest(web):
                self.assertEqual(self.check({"tests/page.rs": self.GATE}, command=after(push, web)), [])
        between = "  build:\n    needs: gate\n    steps:\n      - run: true\n"
        self.assertEqual(self.check({"tests/page.rs": self.GATE}, command=after(push, "    needs: build\n", between)), ["tests/page.rs"])

    def test_a_predicate_this_check_does_not_know_is_no_run(self):
        for cfg, runs in (("debug_assertions", False), ("not(debug_assertions)", False), ("not(not(debug_assertions))", False),
                          ("any(debug_assertions, test)", True), ("not(all(debug_assertions, unix))", True), ("not(windows)", True),
                          ('not(target_env = "msvc")', True), ('target_vendor = "unknown"', True)):
            with self.subTest(cfg):
                page = {"tests/page.rs": f'#![cfg(all(target_arch = "wasm32", {cfg}))]\n'}
                self.assertEqual(self.check(page), [] if runs else ["tests/page.rs"])

    def test_a_dev_dependency_on_the_crate_itself_turns_on_its_features(self):
        web = 'craft-web = { path = ".", features = ["browser"] }\n'
        renamed = 'itself = { package = "craft-web", path = ".", default-features = false, features = ["browser"] }\n'
        for table, options, feature, runs in (
            (f"[dev-dependencies]\n{web}", "", 'feature = "dom"', True),
            (f"[dev-dependencies]\n{web}", "", 'not(feature = "browser")', False),
            (f"[dev-dependencies]\n{web}", "--no-default-features", 'feature = "js"', True),
            (f"[dev-dependencies]\n{renamed}", "--no-default-features", 'feature = "browser"', True),
            (f"[dev-dependencies]\n{renamed}", "--no-default-features", 'feature = "js"', False),
            (f"[target.'cfg(target_arch = \"wasm32\")'.dev-dependencies]\n{web}", "", 'feature = "browser"', True),
            (f"[target.'cfg(unix)'.dev-dependencies]\n{web}", "", 'feature = "browser"', False),
            (f"[target.'cfg(test)'.dev-dependencies]\n{web}", "", 'feature = "browser"', False),
            ('[dev-dependencies]\ncraft-web = { version = "0.1", features = ["browser"] }\n', "", 'feature = "browser"', False),
        ):
            with self.subTest(table, options=options, feature=feature):
                page = {"tests/page.rs": f'#![cfg(all(target_arch = "wasm32", {feature}))]\n'}
                found = self.check(page, command=f"{self.RUN} {options}", manifest=self.MANIFEST + table)
                self.assertEqual(found, [] if runs else ["tests/page.rs"])

    def test_a_target_in_the_manifest_takes_its_name(self):
        files = {"tests/page.rs": self.GATE, "tests/other.rs": ""}
        named = self.MANIFEST + '[[test]]\nname = "page"\npath = "tests/other.rs"\n'
        self.assertEqual(self.check(files, command=self.RUN + " --test page", manifest=named), ["tests/page.rs"])
        self.assertEqual(self.check(files, command=self.RUN + " --test page", manifest=named.replace('"page"', '"desk"')), [])

    def test_the_command_turns_on_the_features_the_file_needs(self):
        def gated(feature):
            return {"tests/page.rs": f'#![cfg(all(target_arch = "wasm32", {feature}))]\n'}

        either = 'any(feature = "js", feature = "browser")'
        for feature, options, runs in (
            ('feature = "browser"', "", False),
            ('feature = "browser"', "--features browser", True),
            ('feature = "browser"', "--features js,browser", True),
            ('feature = "browser"', "-F craft-web/browser", True),
            ('feature = "browser"', "-p craft-other -F craft-other/browser", False),
            ('feature = "browser"', "--all-features", True),
            ('feature = "dom"', "--features browser", True),  # `browser` turns on `dom`.
            ('feature = "js"', "", True),
            ('feature = "js"', "--no-default-features", False),
            (either, "", True),
            (either, "--no-default-features", False),
            ('not(feature = "browser")', "", True),
            ('not(feature = "browser")', "--all-features", False),
        ):
            with self.subTest(feature, options=options):
                self.assertEqual(self.check(gated(feature), command=f"{self.RUN} {options}"), [] if runs else ["tests/page.rs"])
        required = self.MANIFEST + '[[test]]\nname = "page"\nrequired-features = ["browser"]\n'
        self.assertEqual(self.check({"tests/page.rs": self.GATE}, manifest=required), ["tests/page.rs"])

    def test_an_optional_dependency_is_a_feature_unless_dep_names_it(self):
        camera = 'camera = { version = "1", optional = true }\n'
        for table, options, runs in (
            (f"[dependencies]\n{camera}", "--all-features", True),
            (f"[target.'cfg(target_arch = \"wasm32\")'.dependencies]\n{camera}", "--all-features", True),
            (f"[dependencies]\n{camera}", "--features camera", True),
            (f"[dependencies]\n{camera}", "--features lens", True),  # `camera/zoom` turns on `camera`.
            (f"[target.'cfg(unix)'.dependencies]\n{camera}", "--features lens", False),  # Not in a build without the dependency.
            (f"[dependencies]\n{camera}", "--features soft", False),  # `camera?/zoom` does not.
            (f"[dependencies]\n{camera}", "", False),
            ('[dependencies]\ncamera = "1"\n', "--all-features", False),
            (f'photo = ["dep:camera"]\n[dependencies]\n{camera}', "--all-features", False),
            (f'photo = ["dep:camera"]\n[dependencies]\n{camera}', "--features lens", False),
            (f'camera = ["dep:camera"]\n[dependencies]\n{camera}', "--features lens", True),  # A feature of its own.
        ):
            for needs in ("cfg", "required-features"):
                with self.subTest(table, options=options, needs=needs):
                    manifest = self.MANIFEST + 'lens = ["camera/zoom"]\nsoft = ["camera?/zoom"]\n' + table
                    page = self.GATE
                    if needs == "cfg":
                        page = '#![cfg(all(target_arch = "wasm32", feature = "camera"))]\n'
                    else:
                        manifest += '[[test]]\nname = "page"\nrequired-features = ["camera"]\n'
                    found = self.check({"tests/page.rs": page}, command=f"{self.RUN} {options}", manifest=manifest)
                    self.assertEqual(found, [] if runs else ["tests/page.rs"])
        # A build-dependency of one target is there on some hosts only.
        manifest = self.MANIFEST + f"lens = [\"camera/zoom\", \"screen/zoom\"]\n[target.'cfg(unix)'.build-dependencies]\n{camera}"
        manifest += "[target.'cfg(windows)'.build-dependencies]\nscreen = { version = \"1\", optional = true }\n"
        for feature, options, runs in (
            ('feature = "camera"', "--features camera", True),
            ('feature = "camera"', "--features lens", False),
            ('not(feature = "camera")', "--features lens", False),
            ('not(feature = "camera")', "", True),
            ('any(not(feature = "camera"), feature = "screen")', "--features lens", False),
        ):
            with self.subTest(feature, options=options):
                page = f'#![cfg(all(target_arch = "wasm32", {feature}))]\n'
                found = self.check({"tests/page.rs": page}, command=f"{self.RUN} {options}", manifest=manifest)
                self.assertEqual(found, [] if runs else ["tests/page.rs"])

    def test_a_target_without_a_path_may_be_a_folder(self):
        named = '[[test]]\nname = "it"\nrequired-features = ["browser"]\n'
        for auto in ("false", "true"):
            with self.subTest(autotests=auto):
                manifest = self.MANIFEST.replace("[package]", f"[package]\nautotests = {auto}") + named
                files = {"tests/it/main.rs": self.GATE + "mod web;\n", "tests/it/web.rs": ""}
                self.assertEqual(self.check(files, command=self.RUN + " --test it -F browser", manifest=manifest), [])
                self.assertEqual(self.check(files, command=self.RUN + " --test it", manifest=manifest), ["tests/it/main.rs", "tests/it/web.rs"])

    def test_only_a_fixtures_folder_of_the_repository_is_left_out(self):
        self.assertEqual(self.check({"tests/page.rs": self.GATE}, command="cargo build", checkout="fixtures/repo"), ["tests/page.rs"])
        crate = {"tests/fixtures/app/Cargo.toml": '[package]\nname = "app"\n', "tests/fixtures/app/tests/page.rs": self.GATE}
        self.assertEqual(self.check(crate | {"tests/fixtures/page.rs": self.GATE}, command="cargo build"), [])

    def test_a_file_the_library_takes_in_runs_with_its_tests(self):
        manifest = self.MANIFEST.replace("[package]", "[package]\nautotests = false")
        library = '#[cfg(test)]\n#[path = "../tests/main.rs"]\nmod integration;\n'
        files = {"src/lib.rs": library, "tests/main.rs": "mod page;\n", "tests/page.rs": self.GATE}
        self.assertEqual(self.check(files, command=self.RUN + " --lib", manifest=manifest), [])
        self.assertEqual(self.check(files, command=self.RUN + " --test page", manifest=manifest), ["tests/page.rs"])
        nested = {"src/lib.rs": "mod page;\n", "src/page.rs": '#[cfg(test)]\n#[path = "../tests/page.rs"]\nmod tests;\n', "tests/page.rs": self.GATE}
        self.assertEqual(self.check(nested, command=self.RUN + " --lib", manifest=manifest), [])
        # `test = false` leaves the library's tests to a command that names them.
        untested = manifest + "[lib]\ntest = false\n"
        self.assertEqual(self.check(files, command=self.RUN, manifest=untested), ["tests/page.rs"])
        self.assertEqual(self.check(files, command=self.RUN + " --lib", manifest=untested), [])
        # No module takes the file in, so no command builds it.
        self.assertEqual(self.check(files | {"tests/main.rs": ""}, command=self.RUN, manifest=manifest), ["tests/page.rs"])
        self.assertEqual(self.check(files | {"src/lib.rs": ""}, command=self.RUN, manifest=manifest), ["tests/page.rs"])
        named = manifest + '[[test]]\nname = "web"\npath = "tests/page.rs"\n'
        self.assertEqual(self.check(files, command=self.RUN + " --test web", manifest=named), [])

    def test_the_workflow_runs_on_a_change_to_the_file(self):
        for on, starts in (
            ("  pull_request:\n", True),
            ("  pull_request:\n    branches: [main]\n", True),
            ("  pull_request:\n    paths:\n      - 'Cargo.toml'\n      - 'crates/web/**'\n", True),
            ("  pull_request:\n    paths: ['crates/*/tests/*.rs']\n", True),
            ("  pull_request:\n    paths: ['crates/web/tests/**/*.rs']\n", True),
            ("  pull_request:\n    types: [opened, synchronize]\n", True),
            ("  pull_request:\n    types: [closed]\n", False),
            ("  pull_request:\n    branches:\n      - main\n", True),
            ("  pull_request:\n    branches: ['*']\n", True),
            ("  pull_request:\n    branches: [release, main-next]\n", False),
            ("  pull_request:\n    paths: ['crates/*']\n", False),
            ("  pull_request:\n    paths: ['crates/web/**', '!crates/web/tests/**']\n", False),
            ("  pull_request:\n    paths:\n      - 'crates/other/**'\n  push:\n    paths: ['crates/web/**']\n", False),
            ("  - push\n  - pull_request\n", True),
            ("  - push  # not pull_request\n", False),
            ("  push:\n    branches: [main]\n", False),
            ("  schedule:\n    - cron: '0 0 * * *'\n", False),
        ):
            with self.subTest(on):
                self.assertEqual(self.check({"tests/page.rs": self.GATE}, on=on), [] if starts else ["tests/page.rs"])
        for on in ("  pull_request:\n    paths-ignore: ['docs/**']\n", "  pull_request: {paths: ['docs/**']}\n",
                   "  pull_request:\n    paths: ['crates/web/**', '!crates/web/tests/pag?e.rs']\n",
                   "  pull_request:\n    paths:\n      - 'crates/web/tests/page+.rs'\n",
                   "  pull_request:\n    paths:\n      - 'crates/web/tests/[a-z]*.rs'\n"):
            with self.subTest(on), self.assertRaises(AssertionError):
                self.check({"tests/page.rs": self.GATE}, on=on)

    def test_an_exception_has_a_reason_and_covers_a_file_no_workflow_runs(self):
        allowed = {"tests/page.rs": "// wasm-tests: allow(needs a camera)\n" + self.GATE}
        self.assertEqual(self.check(allowed, command="cargo build"), [])
        for marker in ("allow()", "allow( )", "allow", ""):
            with self.subTest(marker):
                file = {"tests/page.rs": f"// wasm-tests: {marker}\n" + self.GATE}
                self.assertEqual(self.check(file, command="cargo build"), ["tests/page.rs"])
        quoted = {"tests/page.rs": self.GATE + 'const NOTE: &str = r#"\n// wasm-tests: allow(an example)\n"#;\n'}
        self.assertEqual(self.check(quoted, command="cargo build"), ["tests/page.rs"])
        # The marker of a file that a workflow runs, or that is not wasm32's alone, is out of date.
        self.assertEqual(self.check(allowed), ["tests/page.rs"])
        self.assertEqual(self.check({"tests/page.rs": "// wasm-tests: allow(needs a camera)\n"}, command="cargo build"), ["tests/page.rs"])


if __name__ == "__main__":
    unittest.main()
