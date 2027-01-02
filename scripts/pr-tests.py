#!/usr/bin/env python3
"""The steps of .github/workflows/pr-tests.yml, which lints and tests the crates one pull request changes.

    pr-tests.py checkout --head SHA --branch NAME [--base SHA]   check out the head merged with the base branch
    pr-tests.py select --compare SHA                             the crates to test, or why none is tested
    pr-tests.py lint-packages --compare SHA                      the packages to pass to clippy
    pr-tests.py lint-systems --compare SHA                       the cargo commands that check the changed crates for
                                                                 WASM, FreeBSD and Windows, one per line
    pr-tests.py result --log FILE --status N --minutes N --crates N [--left N] [--note TEXT]
                                                                 the text for a test run that ended, or that
                                                                 `timeout` stopped after so many minutes

The workflow runs the copy of this file from its own commit on `main`, not the pull request's. `checkout`, `select` and
`result` write their values to $GITHUB_OUTPUT. SHA is a full commit SHA. FILE is in $RUNNER_TEMP, or in the current folder
where that is not set.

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
WASM, FREEBSD, WINDOWS = "wasm32-unknown-unknown", "x86_64-unknown-freebsd", "x86_64-pc-windows-gnu"
# {target: rows of (cargo command and its options, the crates it checks)} for the systems that the lint job checks from
# Linux. A crate can be in more than one row of a target. The rows of WASM and FREEBSD are the commands of the other
# workflows, which run on `main` after a merge; scripts/test-pr-tests.py fails when one of the two sides changes alone. The
# workflows only run tests of craft-pdf, craft-platform and craft-ui-contract on WASM. The commands of the first two are
# this file's own. The third has none: built alone for WASM, Cargo warns that it does not use craft-font-catalog.
# Every command uses the lint job's stable toolchain, where the WASM workflow checks craft-pcraft-format and
# craft-vectorcraft-format with the minimum Rust version.
# The Workspace workflow lints every crate on Windows itself. The rows of WINDOWS are crates with code of their own for
# Windows whose build for it needs no C compiler: craft-font-store, craft-scanner and craft-update build `ring`.
OTHER_SYSTEMS = {
    WASM: (
        ("check", "craft-ai-core craft-atomic craft-crw craft-ecproj-format craft-font-store craft-geom craft-jpeg craft-pathops "
                  "craft-pcraft-format craft-proof craft-trace craft-vectorcraft-format"),
        ("check --all-features", "craft-audio craft-cdr craft-cfb craft-cms craft-doc craft-dxf craft-gcode craft-heif craft-media "
                                 "craft-mesh craft-metafile craft-mime craft-pdf craft-pst craft-raster-codecs craft-settings "
                                 "craft-silhouette-studio craft-svg-paths craft-texture craft-theme craft-theme-editor "
                                 "craft-theme-store craft-tiff craft-ui craft-video craft-xml"),
        ("check --no-default-features --features lossless-encode", "craft-audio"),
        ("check --features egui", "craft-keymap"),
        ("check --features ui", "craft-font-manager"),
        ("clippy --lib", "craft-menu"),
        ("clippy --lib --all-features", "craft-platform"),
        ("clippy --all-targets", "craft-raster3d craft-web-api craft-web-host"),
    ),
    FREEBSD: (
        ("clippy --features clipboard-system", "craft-platform"),
        ("clippy --all-targets --all-features", "craft-atomic craft-cloud-local craft-control craft-dwg craft-font-catalog "
                                                "craft-font-store craft-gpu craft-ipc craft-machine craft-media craft-memory "
                                                "craft-native-crash craft-owner-only craft-platform craft-scanner craft-tablet "
                                                "craft-testkit craft-theme-store craft-update craft-wayland craft-window"),
    ),
    WINDOWS: (
        ("clippy --all-targets --all-features", "craft-atomic craft-automation craft-browse craft-cloud-local craft-control "
                                                "craft-control-protocol craft-dialogs craft-dwg craft-font-catalog "
                                                "craft-font-marks craft-font-os-windows craft-gpu craft-haptics "
                                                "craft-http-server craft-i18n craft-ipc craft-keymap craft-machine craft-media "
                                                "craft-memory craft-menu craft-native-crash craft-owner-only "
                                                "craft-pcraft-bundle craft-platform craft-print craft-psd craft-quit "
                                                "craft-suite-account craft-tablet craft-testkit craft-vdi craft-vhd craft-vmdk "
                                                "craft-win32 craft-window"),
    ),
}
# The generated manifest of a package without code. It changes with the features and the dev-dependencies of every crate,
# and a build of the package is a build of the whole workspace. scripts/test-ci-root.py checks it in the lint job.
GENERATED = "crates/ci-root/Cargo.toml"
# GitHub's limit for the description of a commit status.
DESCRIPTION = 140
NAME = re.compile(r"[A-Za-z0-9_-]+")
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
# What scripts/early-tests.py prints after a run: the number of tests that said that they skip something, and an error, such
# as the one for tests that miss what the job provides.
EARLY = re.compile(r"(?:::group::)?Tests that passed but said that they skip something: (?P<count>\d+) of \d+")
EARLY_ERROR = re.compile(r"::error::(?P<text>.+)")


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


def commit(value):
    """`value`, which has to be a full commit SHA. git would take a value such as `--output=FILE` for an option."""
    if not re.fullmatch(r"[0-9a-f]{40}", value):
        raise SystemExit(f"::error::expected a commit SHA, got {clean(value)}")
    return value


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
    head, base = commit(head), commit(base) if base else None
    # The characters that git does not allow in a name, such as the `:` and `*` of a refspec.
    if not re.fullmatch(r"[^\x00-\x20\x7f:?*\[\\^~]+", branch):
        raise SystemExit(f"::error::unexpected branch name {clean(branch)}")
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
    paths = git(root, "diff", "--name-only", "--no-renames", "-z", commit(compare), "HEAD").split("\0")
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


def lint_systems(changed, members, limit=LIMIT):
    """The arguments of the cargo commands that check the crates that own a changed file for OTHER_SYSTEMS. Every command
    has one package, because packages that build together share their features. A change in more than `limit` crates
    has none: clippy then runs for the whole workspace, and the workflows of the other systems run on `main`."""
    owned, _ = owners(changed, members)
    if len(owned) > limit:
        return []
    return [f"{command} -p {name} --locked --target {target}" + " -- -D warnings" * command.startswith("clippy")
            for target, rows in OTHER_SYSTEMS.items() for command, names in rows for name in names.split() if name in owned]


def early_tests(lines):
    """(the words for the number of tests that skipped something, the error) that scripts/early-tests.py printed in `lines`.
    nextest indents what a failed test printed, so a test has no such lines."""
    count = next((int(match["count"]) for line in lines if (match := EARLY.fullmatch(line))), 0)
    error = next((match["text"] for line in lines if (match := EARLY_ERROR.fullmatch(line))), "")
    return f"; {count:,} test{'s' * (count != 1)} skipped something" if count else "", error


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
    early, error = early_tests(lines)
    if error:
        return False, f"The test run failed: {error}; not {time}: {passed}"
    return True, f"Not {time}: {passed}, none failed; the full CI tests it{early}"


def result(log, status, minutes, crates, left=0, note=""):
    """(whether the run passed, the text for the status) from nextest's output and the exit status. `timeout` stops a run
    after `minutes`."""
    # Not splitlines(): it also splits at a character that a test prints, such as U+2028, and nextest indents only real lines.
    lines = [ANSI.sub("", line) for line in re.split(r"\r?\n", log)]
    summaries = [(at, match) for at, line in enumerate(lines) if (match := SUMMARY.match(line))]
    passed, failed, error = "", [], ""
    if summaries:
        at, match = summaries[-1]
        early, error = early_tests(lines)
        passed = f"{int(match['passed']):,} passed in {crates} {'crate' if crates == 1 else 'crates'}{early}"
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
    elif error := error or next((line for line in lines if ERROR.match(line)), None):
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
    for name in ("select", "lint-packages", "lint-systems"):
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
    elif arguments.command == "lint-systems":
        for command in lint_systems(changed_files(root, arguments.compare), workspace(root)):
            print(command)
    else:
        file = arguments.log.resolve()
        if not file.is_relative_to(Path(os.environ.get("RUNNER_TEMP") or root).resolve()):
            raise SystemExit("::error::--log takes a file in $RUNNER_TEMP, or in the current folder where that is not set")
        # Not read_text(): it turns a carriage return that a test prints into a new line.
        log = file.read_bytes().decode("utf-8", errors="replace")
        passed, text = result(log, arguments.status, arguments.minutes, arguments.crates, arguments.left, arguments.note)
        output(text=text)
        return 0 if passed else 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
