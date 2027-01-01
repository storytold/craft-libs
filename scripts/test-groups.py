#!/usr/bin/env python3
"""Divides the workspace's tests into groups that take about the same time, one CI job each.

    test-groups.py plan --system SYSTEM [--tests all|some|none] [--skip "NAME ..."] [--groups N]
                                                  prints the plan as JSON, and a summary to stderr
    test-groups.py check --system SYSTEM [--tests all|some|none] [--skip "NAME ..."] --plan FILE
                                                  fails unless FILE plans every test target exactly once; FILE is in
                                                  $RUNNER_TEMP or, where that is not set, in the checkout

SYSTEM is Linux, macOS, Windows, or nightly (Linux with every test case). `--tests` and `--skip` are the outputs `tests`
and `skip` of the select-platforms action: the members in `--skip` run no tests. The same arguments on the same files
always give the same plan.

The members and their test targets come from `cargo metadata`, so a new crate needs no entry anywhere. The replay-audit
crates and the crates that are also tested with fewer features come from scripts/ci-workspace-tests.sh.

The plan has these parts:

    groups   one job each: `name`, `minutes` (the estimated length of the job), `build` (the arguments of cargo-nextest
             that select what the job compiles) and `calls` (its runs of nextest on that build). A call has a `filter`
             for -E, a `partition` for --partition (empty: every test) and `audit`: whether it runs with
             CRAFT_UI_AUDIT_REPLAY=1. In `build`, `{root}` stands for the checkout's folder as a file URL. Cargo turns on
             the features of the selected crates only, so a Linux job needs libwayland-dev, as pr-tests.yml does.
    extras   what one more job runs: `doctests` of the workspace, the crates to test with their default features
             (`default-features`), and craft-image-codecs without TIFF (`without-tiff`)

.config/test-weights.json has the measured seconds of each crate: `build` is the processor time that compiles its test
binaries, `audit` the test time of the replay audit, and the others are the test time on each system. A crate without an
entry gets an estimate from its lines of Rust.
"""
import argparse
import collections
import dataclasses
import json
import math
import os
import re
import shlex
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WEIGHTS = ".config/test-weights.json"
TEST_STEPS = "scripts/ci-workspace-tests.sh"


@dataclasses.dataclass(frozen=True)
class System:
    """The runners of one system. `slowdown` is a build's time there over its processor seconds divided by the cores,
    `setup` the minutes of a job outside its build and its tests, `most` the largest number of groups, and `audit` whether
    the tests of the replay-audit crates run a second time with the audit."""
    cores: int
    slowdown: float
    setup: float
    most: int
    audit: bool = False


SYSTEMS = {
    "Linux": System(cores=4, slowdown=1.11, setup=4.2, most=20, audit=True),
    "macOS": System(cores=3, slowdown=1.41, setup=2.1, most=16),
    "Windows": System(cores=4, slowdown=1.64, setup=2.8, most=16),
    "nightly": System(cores=4, slowdown=1.11, setup=4.2, most=20),
}
# Minutes to fetch and unpack the libraries that an earlier job built.
HANDOVER = 1.5
# A full run has at least this many groups, and more while the longest job is estimated over LONGEST minutes.
LEAST = 10
LONGEST = 12.0

PACKAGE = re.compile(r"package\(=([A-Za-z0-9_-]+)\)")
PARTITION = re.compile(r"hash:([1-9][0-9]*)/([1-9][0-9]*)")


@dataclasses.dataclass(frozen=True)
class Member:
    """A workspace member. `targets` maps the nextest binary id of each test target to its kind, `spec` names the
    package for `-p`, and `sources` are the folders of its test targets."""
    spec: str
    targets: dict
    sources: tuple = ()


@dataclasses.dataclass(frozen=True)
class Item:
    """The tests of one crate, or one part of them, with the minutes to build and to run them."""
    package: str
    audit: bool
    part: int
    parts: int
    build: float
    run: float


def test_targets(package):
    """[(nextest binary id, kind, folder)] of what `--lib --bins --tests` builds for `package`. `--lib` and `--bins` also
    build a target with `test = false`, and `--tests` adds every other target with `test = true`, examples and benches
    included."""
    found = []
    for target in package["targets"]:
        kind, binary = target["kind"][0], package["name"]
        if kind == "custom-build" or kind in ("test", "example", "bench") and not target["test"]:
            continue
        if kind not in ("test", "example", "bench", "bin"):
            # A library of any kind: `lib`, `rlib`, `cdylib`, `proc-macro`.
            kind = "lib"
        elif kind == "test":
            binary += f"::{target['name']}"
        else:
            binary += f"::{kind}/{target['name']}"
        found.append((binary, kind, str(Path(target["src_path"]).parent)))
    return found


def members_of(metadata, locked):
    """{name: Member} of the workspace, from `cargo metadata --no-deps`. `locked` has the package names of Cargo.lock:
    one that is there twice needs its path for `-p`."""
    root = Path(metadata["workspace_root"])
    count = collections.Counter(locked)
    members = {}
    for package in metadata["packages"]:
        if package["id"] not in metadata["workspace_members"]:
            continue
        name, targets = package["name"], test_targets(package)
        folder = Path(package["manifest_path"]).parent.relative_to(root).as_posix()
        spec = name if count[name] < 2 else f"path+{{root}}/{folder}#{name}@{package['version']}"
        members[name] = Member(spec, {binary: kind for binary, kind, _ in targets},
                               tuple(sorted({source for _, _, source in targets})))
    return members


def workspace(root):
    """`members_of` the checkout at `root`."""
    output = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"], cwd=root, check=True,
                            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, encoding="utf-8").stdout
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    return members_of(json.loads(output), [package["name"] for package in lock["package"]])


def shell_array(text, name):
    """The words of the array `name` in a shell script."""
    match = re.search(rf"^{re.escape(name)}=\(([^()]*)\)", text, re.M)
    if match is None:
        raise SystemExit(f"::error::{TEST_STEPS} has no array {name}")
    return shlex.split(match[1], comments=True)


def special_crates(text, members):
    """(the replay-audit crates, those tested with their default features, those tested without TIFF) of the script."""
    def selected(name):
        words = shell_array(text, name)
        if words[-1:] == ["-p"]:
            raise SystemExit(f"::error::{TEST_STEPS} has -p without a crate in {name}")
        return [value for option, value in zip(words, words[1:]) if option == "-p"]

    lists = shell_array(text, "audit_packages"), selected("default_features"), selected("no_tiff")
    for names in lists:
        if not names:
            raise SystemExit(f"::error::{TEST_STEPS} has a crate list without a crate")
        for name in names:
            if name not in members:
                raise SystemExit(f"::error::{TEST_STEPS} names {name}, which is not a workspace member")
    return lists


def selection(members, tests, skip):
    """The members whose tests run. One without a test target is in no plan."""
    for name in skip:
        if name not in members:
            raise SystemExit(f"::error::--skip names {name}, which is not a workspace member")
    if tests == "none":
        return []
    if tests == "all" and skip:
        raise SystemExit("::error::--tests all runs every member, so --skip has to be empty")
    return sorted(name for name, member in members.items() if member.targets and name not in skip)


def lines_of(folders):
    """The lines of the Rust files in `folders`, each file counted once."""
    files = {path for folder in folders for path in Path(folder).rglob("*.rs")}
    return sum(path.read_bytes().count(b"\n") for path in files)


class Weights:
    """The seconds of each crate, from the text of the weights file."""

    def __init__(self, text, members, lines=lines_of):
        table = json.loads(text)
        self.measured, self.per_line = table["seconds"], table["seconds-per-1000-lines"]
        self.members, self.lines = members, lines
        self.estimated = set()
        keys = {"build", "audit", *SYSTEMS}
        for name, row in (*self.measured.items(), ("seconds-per-1000-lines", self.per_line)):
            for key, value in row.items():
                if key not in keys:
                    raise SystemExit(f"::error::{WEIGHTS}: {name} has the unknown key {key!r}")
                if type(value) not in (int, float) or not 0 <= value < math.inf:
                    raise SystemExit(f"::error::{WEIGHTS}: {name} has {value!r} for {key}, not a number of seconds")
        if missing := keys - set(self.per_line):
            raise SystemExit(f"::error::{WEIGHTS}: seconds-per-1000-lines has no {', '.join(sorted(missing))}")

    def seconds(self, name, key):
        """The seconds of `name` for `key`. Without a measurement they are an estimate, and `name` joins `estimated`."""
        row = self.measured.get(name, {})
        if key in row:
            return row[key]
        self.estimated.add(name)
        return self.lines(self.members[name].sources) / 1000 * self.per_line[key]


def items_of(passes, minutes, count, limit):
    """The items to place in `count` groups. `passes` has (package, audit), and `minutes` maps each to (build, run). The
    tests of a crate that takes more than `limit` minutes are divided over several groups."""
    for package, audit in passes:
        build, run = minutes[package, audit]
        parts = 1
        if build + run > limit:
            # Every part compiles the crate's test binaries again. A build near the limit leaves no useful time for tests.
            parts = max(1, min(count, math.ceil(run / max(limit - build, limit / 4))))
        for part in range(1, parts + 1):
            yield Item(package, audit, part, parts, build, run / parts)


def place(items, count):
    """[(minutes, items)] of at most `count` groups: the largest item first, each into the group that is then the
    shortest. Two passes over one crate share its build, and two parts of one pass are never in the same group."""
    groups = [[] for _ in range(count)]
    minutes = [0.0] * count

    def after(item, at):
        shared = any(other.package == item.package for other in groups[at])
        return minutes[at] + item.run + (0.0 if shared else item.build)

    for item in sorted(items, key=lambda item: (-item.build - item.run, item.package, item.audit, item.part)):
        free = [at for at in range(count)
                if not any((other.package, other.audit) == (item.package, item.audit) for other in groups[at])]
        best = min(free, key=lambda at: (after(item, at), at))
        minutes[best] = after(item, best)
        groups[best].append(item)
    return [(total, group) for total, group in zip(minutes, groups) if group]


def arrange(passes, minutes, fixed, least, most):
    """The groups of `place` for the fewest groups whose longest job takes at most LONGEST minutes. When no number of
    groups does that, the fewest groups with the shortest longest job."""
    best = None
    for count in range(least, most + 1):
        groups = place(items_of(passes, minutes, count, LONGEST - fixed), count)
        longest = fixed + max(total for total, _ in groups)
        if longest <= LONGEST:
            return groups
        # A tenth of a minute is not worth another job.
        if best is None or round(longest, 1) < best[0]:
            best = round(longest, 1), groups
    return best[1]


def target_options(packages, members):
    """The options that build every test target of `packages`, also those with `required-features`. Cargo fails on
    `--lib` when no selected package has a library."""
    library = any("lib" in members[package].targets.values() for package in packages)
    return ["--all-features", *["--lib"] * library, "--bins", "--tests"]


def group_entry(name, minutes, items, members):
    """The entry of one group in the plan."""
    packages = sorted({item.package for item in items})
    build = [word for package in packages for word in ("-p", members[package].spec)] + target_options(packages, members)

    def call(chosen, partition="", audit=False):
        return {"filter": " | ".join(f"package(={package})" for package in sorted(item.package for item in chosen)),
                "partition": partition, "audit": audit}

    calls = []
    for audit in (False, True):
        mine = [item for item in items if item.audit == audit]
        if whole := [item for item in mine if item.parts == 1]:
            calls.append(call(whole, audit=audit))
        # `--partition` applies to every test of a call, so a divided crate has a call of its own.
        calls += [call([item], f"hash:{item.part}/{item.parts}", audit) for item in mine if item.parts > 1]
    return {"name": name, "minutes": round(minutes, 1), "build": build, "calls": calls}


def make_plan(members, special, weights, system_name, selected, count=None, full=False):
    """The plan for the `selected` members, divided over `count` groups when that is given. A group that would get no
    tests is left out."""
    system = SYSTEMS[system_name]
    audited, default_features, without_tiff = special
    extras = {"doctests": bool(selected), "default-features": [name for name in default_features if name in selected],
              "without-tiff": [name for name in without_tiff if name in selected]}
    if not selected:
        return {"groups": [], "extras": extras}
    passes = [(name, False) for name in selected]
    if system.audit:
        passes += [(name, True) for name in audited if name in selected]
    minutes = {}
    for name, audit in passes:
        build = weights.seconds(name, "build") / 60 / system.cores * system.slowdown
        minutes[name, audit] = build, weights.seconds(name, "audit" if audit else system_name) / 60 / system.cores
    fixed = system.setup + HANDOVER
    least, most = (count, count) if count else (LEAST if full else 1, system.most)
    groups = arrange(passes, minutes, fixed, least, most)
    return {"groups": [group_entry(f"{at}/{len(groups)}", fixed + total, items, members)
                       for at, (total, items) in enumerate(groups, 1)], "extras": extras}


def planned_runs(plan, members):
    """({(binary id, audit): [(part, parts)]} that the jobs of `plan` run, what is wrong with a job)."""
    specs = {member.spec: name for name, member in members.items()}
    runs, problems = collections.defaultdict(list), []
    for group in plan["groups"]:
        where, words, built, options = f"group {group['name']}", iter(group["build"]), [], []
        for word in words:
            if word != "-p":
                options.append(word)
            elif (spec := next(words, None)) in specs:
                built.append(specs[spec])
            else:
                problems.append(f"{where} builds {spec}, which is not a workspace member")
        if sorted(options) != sorted(wanted := target_options(built, members)):
            problems.append(f"{where} builds with {' '.join(options)}, not with {' '.join(wanted)}")
        used = set()
        for call in group["calls"]:
            names = [PACKAGE.fullmatch(term) for term in call["filter"].split(" | ")]
            part = PARTITION.fullmatch(call["partition"] or "hash:1/1")
            if None in names or part is None:
                problems.append(f"{where} has a call this check cannot read: {call['filter']} {call['partition']}")
                continue
            # A filter selects a package once, however often it names it.
            for name in sorted({match[1] for match in names}):
                if name not in built:
                    problems.append(f"{where} runs {name} without building it")
                    continue
                used.add(name)
                for binary in members[name].targets:
                    runs[binary, call["audit"]].append((int(part[1]), int(part[2])))
        problems += [f"{where} builds {name} and runs none of its tests" for name in built if name not in used]
    return runs, problems


def check(plan, members, special, system_name, selected):
    """What is wrong with `plan`: every test target of the `selected` members has to run exactly once, those of the
    replay-audit crates once more with the audit on Linux, and `extras` has to have the other runs."""
    audited, default_features, without_tiff = special
    runs, problems = planned_runs(plan, members)
    expected = {(binary, False) for name in selected for binary in members[name].targets}
    if SYSTEMS[system_name].audit:
        expected |= {(binary, True) for name in selected if name in audited for binary in members[name].targets}
    for binary, audit in sorted(expected | set(runs)):
        shares = sorted(runs.get((binary, audit), []))
        what = f"{binary}{' with the replay audit' if audit else ''}"
        if (binary, audit) not in expected:
            problems.append(f"{what} is planned and should not run")
        elif not shares:
            problems.append(f"{what} is not planned")
        elif shares != [(part, len(shares)) for part in range(1, len(shares) + 1)]:
            problems.append(f"{what} is not planned exactly once: {', '.join(f'{part}/{parts}' for part, parts in shares)}")
    extras = {"doctests": bool(selected), "default-features": sorted(set(default_features) & set(selected)),
              "without-tiff": sorted(set(without_tiff) & set(selected))}
    for key, wanted in extras.items():
        value = plan["extras"][key]
        if (value if key == "doctests" else sorted(value)) != wanted:
            problems.append(f"extras has {value} for {key}, not {wanted}")
    return problems


def summary(plan, weights):
    """The groups as a table, with a warning for each that is too long, and the crates whose seconds are estimates."""
    lines = [f"{'group':>6} {'minutes':>7} {'crates':>6}  replay audit and divided crates"]
    for group in plan["groups"]:
        calls = [("audit of " if call["audit"] else "") + f"{call['filter']} {call['partition']}".rstrip()
                 for call in group["calls"] if call["audit"] or call["partition"]]
        lines.append(f"{group['name']:>6} {group['minutes']:>7} {group['build'].count('-p'):>6}  {', '.join(calls)}".rstrip())
        if group["minutes"] > LONGEST:
            lines.append(f"::warning::test group {group['name']} is estimated at {group['minutes']} minutes, over {LONGEST:g}")
    if weights.estimated:
        lines.append(f"Estimated from their lines, without a measurement in {WEIGHTS}: {', '.join(sorted(weights.estimated))}")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("plan", "check"):
        command = commands.add_parser(name)
        command.add_argument("--system", required=True, choices=SYSTEMS)
        command.add_argument("--tests", default="all", choices=("all", "some", "none"))
        command.add_argument("--skip", default="", type=str.split)
        if name == "plan":
            command.add_argument("--groups", type=int, help="divide the tests over N groups; one without tests is left out")
        else:
            command.add_argument("--plan", required=True, type=Path)
    arguments = parser.parse_args()
    most = SYSTEMS[arguments.system].most
    if arguments.command == "plan" and arguments.groups is not None and not 1 <= arguments.groups <= most:
        parser.error(f"--groups takes 1 to {most} on {arguments.system}")
    members = workspace(ROOT)
    special = special_crates((ROOT / TEST_STEPS).read_text(encoding="utf-8"), members)
    selected = selection(members, arguments.tests, arguments.skip)
    if arguments.command == "plan":
        weights = Weights((ROOT / WEIGHTS).read_text(encoding="utf-8"), members)
        plan = make_plan(members, special, weights, arguments.system, selected, arguments.groups, arguments.tests == "all")
        print(summary(plan, weights), file=sys.stderr)
    else:
        file = arguments.plan.resolve()
        if not file.is_relative_to(Path(os.environ.get("RUNNER_TEMP") or ROOT).resolve()):
            raise SystemExit("::error::--plan takes a file in $RUNNER_TEMP, or in the checkout where that is not set")
        plan = json.loads(file.read_text(encoding="utf-8"))
    problems = check(plan, members, special, arguments.system, selected)
    for problem in problems:
        print(f"::error::{problem}", file=sys.stderr)
    if problems:
        return 1
    if arguments.command == "plan":
        print(json.dumps(plan))
    else:
        print(f"Every test target of {len(selected)} crates is planned exactly once")
    return 0


if __name__ == "__main__":
    sys.exit(main())
