#!/usr/bin/env python3
"""The steps of .github/workflows/pr-tests.yml, which lints and tests the crates one pull request changes.

    pr-tests.py checkout --head SHA --branch NAME [--base SHA]   check out the head merged with the base branch
    pr-tests.py select --compare SHA                             the crates to test, or why none is tested
    pr-tests.py lint-packages --compare SHA                      the packages to pass to clippy
    pr-tests.py result --log FILE --status N --minutes N --crates N [--left N] [--note TEXT]
                                                                 the text for a test run that ended, or that
                                                                 `timeout` stopped after so many minutes

The workflow runs the copy of this file from its own commit on `main`, not the pull request's. `checkout`, `select` and
`result` write their values to $GITHUB_OUTPUT.

The crates to test are those that own a changed file and those whose Cargo.toml names it in `[package.metadata.craft]
reads`. A package that builds the tests of another crate owns that crate's files too. The crates that depend on them are
left out, which is what keeps the run short, and so are the crates that read the whole repository (`reads = ["."]` or
`reads-every-member`). The Workspace workflow runs all of those.
"""
import argparse
import fnmatch
import os
import posixpath
import re
import subprocess
import sys
import time
import tomllib
from pathlib import Path

# The most crates one run tests. 98 of 100 merges change no more: of the last 300 merges into `main` on 2026-12-29,
# 62% changed at most 1 crate, 94% at most 4 and 98% at most 8. The others are mostly groups of pull requests.
# 8 crates fit in the workflow's 50 minutes: on 2026-12-30 the longest build here took 9 minutes, and in the Workspace
# run 52694781730 the tests of the 8 slowest crates took about 24 minutes together.
LIMIT = 8
# A change to one of these reaches every crate.
EVERY = ("Cargo.toml", "rust-toolchain", "rust-toolchain.toml", ".cargo/*", ".config/*")
# These reach crates that own none of them, so on their own they select nothing that would test them.
OUTSIDE = ("Cargo.lock", "craft-i18n.rev", "vendor/*", "crates/*")
# Clippy's settings reach every crate's lints and no test.
EVERY_LINT = EVERY + ("clippy.toml",)
# The generated manifest of a package without code. It changes with the features and the dev-dependencies of every crate,
# and a build of the package is a build of the whole workspace. scripts/test-ci-root.py checks it in the lint job.
GENERATED = "crates/ci-root/Cargo.toml"
# GitHub's limit for the description of a commit status.
DESCRIPTION = 140
NAME = re.compile(r"[A-Za-z0-9_-]+")
SHA = re.compile(r"[0-9a-f]{40}")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
# `3908/19541 tests run` has the number of all tests too, when some did not start.
SUMMARY = re.compile(r"\s*Summary \[\s*[0-9.]+s\] (?P<ran>\d+)(?:/(?P<all>\d+))? tests? run: (?P<passed>\d+) passed\b")
# A test in the list after nextest's summary, such as `FAIL [   0.307s] (1/2) craft-geom::it turns::a_turn`.
ENDED = re.compile(r"\s+(?P<how>[A-Z][A-Z0-9 +-]*?) \[\s*[0-9.]+s\] (?:\(\s*\d+/\d+\) )?(?P<binary>\S+) (?P<test>\S.*?)\s*$")
NOT_FAILED = {"PASS", "SLOW", "LEAK", "FLAKY"}
# The exit status of `timeout` for a command that it stopped.
TIMED_OUT = 124
# nextest got the signal of `timeout` and passes it to the tests that still run. It kills those that need over 10 s more.
CANCELED = re.compile(r"\s*Cancelling due to signal\b")
STOPPED = {"SIGTERM", "SIGKILL"}
STARTED = re.compile(r"\s*Starting \d+ tests?\b")
ERROR = re.compile(r"error(?:\[E\d+\])?: .+")


def clean(text, limit=DESCRIPTION):
    """`text` as one line of plain characters, cut to `limit`. File and test names come from the pull request."""
    line = "".join(c if " " <= c <= "~" else "?" for c in text)
    return line if len(line) <= limit else line[: limit - 3] + "..."


def output(**values):
    """Writes the outputs of a step, and prints them for the log."""
    lines = "".join(f"{name.replace('_', '-')}={clean(str(value), 2000)}\n" for name, value in values.items())
    print(lines, end="")
    if path := os.environ.get("GITHUB_OUTPUT"):
        with open(path, "a", encoding="utf-8", newline="\n") as file:
            file.write(lines)


def git(root, *arguments):
    return subprocess.run(["git", "-C", str(root), *arguments], check=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, encoding="utf-8").stdout.strip()


def fetch(root, head, branch, wait=time.sleep):
    """Fetches the history of both sides, without the contents of old files."""
    for attempt in (1, 2, 3):
        # A failed fetch can leave a complete repository, and git refuses to unshallow that.
        shallow = ["--unshallow"] if git(root, "rev-parse", "--is-shallow-repository") == "true" else []
        try:
            git(root, "fetch", "--quiet", "--no-tags", "--filter=blob:none", *shallow, "origin", head,
                f"+refs/heads/{branch}:refs/remotes/origin/{branch}")
            return
        except subprocess.CalledProcessError:
            if attempt == 3:
                raise SystemExit("::error::the history of the two branches could not be fetched") from None
            print(f"::warning::fetch attempt {attempt} failed; trying again")
            wait(attempt * 10)


def checkout(root, head, branch, base="", wait=time.sleep):
    """Checks out `head` merged with `base`, or with the tip of `branch`. A head that conflicts is checked out alone.
    Returns the base commit, the commit to compare with, and a note for the status text."""
    for sha in filter(None, (head, base)):
        if not SHA.fullmatch(sha):
            raise SystemExit(f"::error::expected a commit SHA, got {clean(sha)}")
    fetch(root, head, branch, wait)
    base = base or git(root, "rev-parse", "--verify", f"refs/remotes/origin/{branch}^{{commit}}")
    merge = subprocess.run(["git", "-C", str(root), "merge-tree", "--write-tree", "--name-only", "--no-messages", "-z", base, head],
                           stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, encoding="utf-8")
    if merge.returncode not in (0, 1):
        raise SystemExit(f"::error::git merge-tree failed with exit status {merge.returncode}")
    tree, *files = merge.stdout.rstrip("\0").split("\0")
    if merge.returncode == 1:
        print(f"::warning::{head} conflicts with {base} in {clean(', '.join(files), 1000)}")
        git(root, "checkout", "--quiet", "--detach", head)
        return base, git(root, "merge-base", base, head), "head alone: it conflicts with the base"
    author = "github-actions[bot]", "41898282+github-actions[bot]@users.noreply.github.com"
    merged = git(root, "-c", f"user.name={author[0]}", "-c", f"user.email={author[1]}", "-c", "commit.gpgsign=false",
                 "commit-tree", tree, "-p", base, "-p", head, "-m", f"Merge {head} into {base}")
    git(root, "checkout", "--quiet", "--detach", merged)
    return base, base, ""


def changed_files(root, compare):
    """The files that differ from `compare`, without GENERATED. A moved file is listed at both places."""
    paths = git(root, "diff", "--name-only", "--no-renames", "-z", compare, "HEAD").split("\0")
    return [path for path in paths if path and path != GENERATED]


def workspace(root):
    """{folder: (package, the paths it reads, the folders of the other members whose tests it builds)} of the members,
    from their manifests alone."""
    members = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["members"]
    if members != ["crates/*"]:
        raise SystemExit("::error::scripts/pr-tests.py knows only the workspace members crates/*")
    found = {}
    for manifest in sorted(root.glob("crates/*/Cargo.toml")):
        table = tomllib.loads(manifest.read_text(encoding="utf-8"))
        package = table["package"]
        if not NAME.fullmatch(package["name"]):
            raise SystemExit(f"::error::unexpected package name {clean(package['name'])}")
        reads = package.get("metadata", {}).get("craft", {}).get("reads", [])
        folder = manifest.parent.relative_to(root).as_posix()
        roots = [posixpath.normpath(posixpath.join(folder, test["path"])) for test in table.get("test", []) if "path" in test]
        tested = sorted({"/".join(path.split("/")[:2]) for path in roots} - {folder})
        found[folder] = package["name"], [path.strip("/") for path in reads], tested
    return found


def first_match(changed, patterns):
    return next((path for path in changed if any(fnmatch.fnmatchcase(path, pattern) for pattern in patterns)), None)


def owners(changed, members):
    """The packages that own a changed file, and the changed files without one. A package that builds the tests of
    another member owns that member's files too."""
    folders = {path: "/".join(path.split("/")[:2]) for path in changed}
    known = {folder for folder in folders.values() if folder in members}
    owned = {members[folder][0] for folder in known} | {name for name, _, tested in members.values() if not known.isdisjoint(tested)}
    return owned, [path for path, folder in folders.items() if folder not in members]


def select(changed, members, limit=LIMIT):
    """(`run`, `none` or `full`; the packages to test; how many that only read a changed file did not fit beside the
    others; the text for the status when no test runs)."""
    if path := first_match(changed, EVERY):
        return "full", [], 0, f"Not run here, the full CI tests it: {path} reaches every crate"
    owned, others = owners(changed, members)
    if len(owned) > limit:
        return "full", [], 0, f"Not run here, the full CI tests it: the change is in {len(owned)} crates, over the limit of {limit}"
    readers = {name for name, reads, _ in members.values()
               if any(path == read or path.startswith(read + "/") for read in reads for path in changed)}
    candidates = sorted(owned) + sorted(readers - owned)
    if candidates:
        return "run", candidates[:limit], len(candidates[limit:]), ""
    if path := first_match(others, OUTSIDE):
        return "full", [], 0, f"Not run here, the full CI tests it: {path} reaches crates that did not change"
    return "none", [], 0, f"No tests to run: none of the {len(changed)} changed file{'s' * (len(changed) != 1)} is in a crate"


def lint_packages(changed, members, limit=LIMIT):
    """The package arguments of clippy: the crates that own a changed file, the whole workspace, or none. Clippy over the
    whole workspace takes about 19 minutes, so it runs where the tests would not."""
    owned, others = owners(changed, members)
    if first_match(changed, EVERY_LINT) or len(owned) > limit or not owned and first_match(others, OUTSIDE):
        return ["--workspace"]
    return [word for name in sorted(owned) for word in ("-p", name)]


def unfinished(lines, minutes):
    """`result` for a build or a test run that `timeout` stopped after `minutes`. It passes when nothing failed before.
    A test that the signal of `timeout` ended has not failed; one that a signal ended before that has."""
    time = f"finished in {minutes} minute{'s' * (minutes != 1)}"
    summary = next((at for at, line in reversed(list(enumerate(lines))) if SUMMARY.match(line)), None)
    if summary is None:
        if any(STARTED.match(line) for line in lines):
            return False, f"Not {time}, and the tests gave no result"
        if error := next((line for line in lines if ERROR.match(line)), None):
            return False, f"The build failed: {error}; not {time}"
        return True, f"Not {time}: the build of the tests takes longer; the full CI tests it"
    canceled = next((at for at, line in enumerate(lines[:summary]) if CANCELED.match(line)), summary)
    before = {match.group("binary", "test") for line in lines[:canceled] if (match := ENDED.match(line)) and match["how"] in STOPPED}
    stopped, failed = set(), []
    for match in filter(None, map(ENDED.match, lines[summary:])):
        if match["how"] in STOPPED and match.group("binary", "test") not in before:
            stopped.add(match.group("binary", "test"))
        elif match["how"] not in NOT_FAILED:
            failed.append(match["test"])
    counts = SUMMARY.match(lines[summary])
    passed = f"{int(counts['passed']):,} of {int(counts['all'] or counts['ran']):,} tests passed"
    if failed:
        return False, f"{len(failed):,} failed: {', '.join(failed)}; not {time}: {passed}"
    if int(counts["passed"]) + len(stopped) != int(counts["ran"]):
        return False, f"The test run failed; its log says why; not {time}: {passed}"
    return True, f"Not {time}: {passed}, none failed; the full CI tests it"


def result(log, status, minutes, crates, left=0, note=""):
    """(whether the run passed, the text for the status) from nextest's output and the exit status. `timeout` stops a run
    after `minutes`."""
    lines = [ANSI.sub("", line) for line in log.splitlines()]
    summaries = [(at, match) for at, line in enumerate(lines) if (match := SUMMARY.match(line))]
    passed, failed = "", []
    if summaries:
        at, match = summaries[-1]
        passed = f"{int(match['passed']):,} passed in {crates} {'crate' if crates == 1 else 'crates'}"
        ended = [match for line in lines[at:] if (match := ENDED.match(line))]
        failed = [match["test"] for match in ended if match["how"] not in NOT_FAILED]
    good = status == 0 and passed != "" and not failed
    if status == TIMED_OUT:
        good, text = unfinished(lines, minutes)
        # The text of an unfinished run that passes leaves the whole change to the full CI.
        left = 0 if good else left
    elif good:
        text = passed
    elif failed:
        text = f"{len(failed):,} failed: {', '.join(failed)}; {passed}"
    elif error := next((line for line in lines if ERROR.match(line)), None):
        text = f"The test run failed: {error}"
    else:
        text = f"The test run stopped with exit status {status} and no result"
    if left:
        text += f"; the full CI tests {left} more"
    note = f" ({note})" if note else ""
    return good, clean(text, DESCRIPTION - len(note)) + note


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    at = commands.add_parser("checkout")
    at.add_argument("--head", required=True)
    at.add_argument("--branch", required=True)
    at.add_argument("--base", default="")
    for name in ("select", "lint-packages"):
        commands.add_parser(name).add_argument("--compare", required=True)
    ended = commands.add_parser("result")
    ended.add_argument("--log", required=True, type=Path)
    ended.add_argument("--status", required=True, type=int)
    ended.add_argument("--minutes", required=True, type=int)
    ended.add_argument("--crates", required=True, type=int)
    ended.add_argument("--left", default=0, type=int)
    ended.add_argument("--note", default="")
    arguments = parser.parse_args()
    root = Path.cwd()
    if arguments.command == "checkout":
        base, compare, note = checkout(root, arguments.head, arguments.branch, arguments.base)
        output(base=base, compare=compare, note=note)
    elif arguments.command == "select":
        tests, packages, left, text = select(changed_files(root, arguments.compare), workspace(root))
        output(tests=tests, packages=" ".join(packages), crates=len(packages), left=left, text=clean(text))
    elif arguments.command == "lint-packages":
        print(" ".join(lint_packages(changed_files(root, arguments.compare), workspace(root))))
    else:
        passed, text = result(arguments.log.read_text(encoding="utf-8", errors="replace"), arguments.status,
                              arguments.minutes, arguments.crates, arguments.left, arguments.note)
        output(text=text)
        return 0 if passed else 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
