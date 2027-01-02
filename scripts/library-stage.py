#!/usr/bin/env python3
"""The steps of .github/workflows/library-stage.yml: one job builds the libraries of the workspace, and another builds and
runs one group of its tests on them.

    library-stage.py libraries                   builds every library that the tests use, and the crates those need
    library-stage.py build --plan FILE --group N builds the tests of group N, and fails when that compiles a library again
    library-stage.py test --plan FILE --group N  runs them through scripts/early-tests.py

FILE is the output of `scripts/test-groups.py plan`, in $RUNNER_TEMP or, where that is not set, in the checkout. Every
command selects the example `ci-root` with --all-features, which gives each build the features of the whole workspace
(scripts/gen-ci-root.py). `build` names every unit that Cargo compiled: those of the group itself are its test binaries and
programs. Any other one was not in the libraries or was out of date.
"""
import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ["--locked", "--config", ".config/cargo-dev.toml", "--config", ".config/cargo-ci.toml"]
SELECT = ["-p", "ci-root", "--example", "ci-root"]
# The `test` profile: a build with the dev profile shares almost no unit with the tests.
LIBRARIES = ["cargo", "build", "--profile", "test", "--all-features", *SELECT, *CONFIG]
# Runs a cargo-nextest command and lists the tests that passed but said that they skip something.
EARLY_TESTS = [sys.executable, str(ROOT / "scripts/early-tests.py")]


def nextest(group, root):
    """The cargo-nextest command that builds `group`, an entry of the plan."""
    build = [word.replace("{root}", root.as_uri()) for word in group["build"]]
    return ["cargo", "nextest", "run", "--profile", "ci", *build, *SELECT, *CONFIG]


def calls(group, root):
    """(command, whether the replay audit is on) of each test run of `group`."""
    for call in group["calls"]:
        partition = ["--partition", call["partition"]] if call["partition"] else []
        yield [*nextest(group, root), "--no-tests=warn", "-E", call["filter"], *partition], call["audit"]


def units(lines):
    """(name, whether it is a test binary or a program, whether it was fresh) of each unit in Cargo's JSON messages.
    Prints the other lines."""
    for line in lines:
        message = json.loads(line) if line.startswith('{"reason":') else None
        if message is None:
            print(line, end="", flush=True)
        elif message["reason"] == "compiler-artifact":
            target = message["target"]
            kind = "test" if message["profile"]["test"] else "/".join(target["kind"])
            # Such as `registry+https://github.com/rust-lang/crates.io-index#syn@2.0.1`.
            package = message["package_id"].rpartition("/")[2]
            yield f"{package} {kind} {target['name']}", kind in ("test", "bin"), message["fresh"]


def report(found):
    """(the text, whether every library was fresh) for the units of a build."""
    own = sorted(name for name, belongs, fresh in found if belongs and not fresh)
    again = sorted(name for name, belongs, fresh in found if not belongs and not fresh)
    fresh = sum(fresh for _, _, fresh in found)
    lines = [f"{fresh} units were fresh.", f"{len(own)} test binaries and programs of the group were compiled:", *own,
             f"{len(again)} other units were compiled{', which the libraries should have had:' if again else '.'}", *again]
    # Without a fresh library the build had none at all, or printed no messages.
    return "\n".join(lines), not again and any(fresh and not belongs for _, belongs, fresh in found)


def build(group):
    """Builds `group` and prints the report. The exit status of a failed build, or 1 when a library was compiled again."""
    command = [*nextest(group, ROOT), "--no-run", "--cargo-verbose", "--cargo-message-format", "json-render-diagnostics"]
    print(" ".join(command), flush=True)
    with subprocess.Popen(command, cwd=ROOT, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, encoding="utf-8") as cargo:
        found = list(units(cargo.stdout))
    if cargo.returncode:
        return cargo.returncode
    text, good = report(found)
    print(text)
    if path := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(path, "a", encoding="utf-8", newline="\n") as file:
            file.write(f"```\n{text}\n```\n")
    if not good:
        print("::error::the group did not reuse every library; docs/development.md, \"The features of the whole workspace\", "
              "says how to find the reason")
    return 0 if good else 1


def test(group):
    """Makes every test run of `group`, also after a failed one. The exit status of the last failure, or 0."""
    status = 0
    for command, audit in calls(group, ROOT):
        print(" ".join(command), flush=True)
        env = {name: value for name, value in os.environ.items() if name != "CRAFT_UI_AUDIT_REPLAY"}
        if audit:
            env["CRAFT_UI_AUDIT_REPLAY"] = "1"
        status = subprocess.run([*EARLY_TESTS, *command], cwd=ROOT, env=env, stdin=subprocess.DEVNULL).returncode or status
    return status


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("libraries")
    for name in ("build", "test"):
        command = commands.add_parser(name)
        command.add_argument("--plan", required=True, type=Path)
        command.add_argument("--group", required=True, type=int)
    arguments = parser.parse_args(arguments)
    if arguments.command == "libraries":
        return subprocess.run(LIBRARIES, cwd=ROOT, stdin=subprocess.DEVNULL).returncode
    plan = arguments.plan.resolve()
    if not plan.is_relative_to(Path(os.environ.get("RUNNER_TEMP") or ROOT).resolve()):
        raise SystemExit("::error::--plan takes a file in $RUNNER_TEMP, or in the checkout where that is not set")
    groups = json.loads(plan.read_text(encoding="utf-8"))["groups"]
    if not 1 <= arguments.group <= len(groups):
        parser.error(f"--group takes 1 to {len(groups)}")
    return {"build": build, "test": test}[arguments.command](groups[arguments.group - 1])


if __name__ == "__main__":
    sys.exit(main())
