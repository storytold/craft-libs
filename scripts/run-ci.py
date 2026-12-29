#!/usr/bin/env python3
"""Choose the workflows that a label starts for a pull request, once its review threads are resolved.

.github/workflows/run-ci.yml runs this in a checkout of the pull request's merge commit and its first
parent, with GH_TOKEN, REPOSITORY (owner/name), PULL_REQUEST (the number), HEAD_SHA (the head commit
of the run) and LABEL (the label that was added). It writes `workflows`, a JSON array of workflow
file names, to GITHUB_OUTPUT. An unresolved thread, a newer commit and a failed read end it with exit
code 1 and no output. scripts/test-run-ci.py has the tests.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"
# These labels start every workflow whose `paths` the pull request touches, except FULL_VALIDATION.
TESTS = {"run-ci", "full-ci"}
# This label starts one workflow, whatever files the pull request changes.
FULL_VALIDATION = ("full-validation", "full-validation.yml")

# The head commit and one page of review threads, with the link of each thread's first comment.
QUERY = """
query($owner: String!, $name: String!, $number: Int!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      headRefOid
      reviewThreads(first: 100, after: $cursor) {
        pageInfo { hasNextPage endCursor }
        nodes { isResolved comments(first: 1) { nodes { url } } }
      }
    }
  }
}
"""


class ReadError(Exception):
    """An answer from GitHub, git or a workflow file that this script cannot use."""


def output_of(command):
    """What `command` prints, or a ReadError. A byte that is not UTF-8, as a file name can have, becomes a surrogate."""
    try:
        result = subprocess.run(command, capture_output=True, encoding="utf-8", errors="surrogateescape", timeout=60, check=False)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise ReadError(f"{command[0]} did not answer: {error}") from error
    if result.returncode != 0:
        raise ReadError(result.stderr.strip() or f"{command[0]} ended with exit code {result.returncode}")
    return result.stdout


def github_page(repository, number, cursor):
    """The answer for one page of review threads, from the GitHub CLI."""
    owner, name = repository.split("/")
    command = ["gh", "api", "graphql", "-f", f"query={QUERY}", "-f", f"owner={owner}", "-f", f"name={name}", "-F", f"number={number}"]
    if cursor is not None:
        command += ["-f", f"cursor={cursor}"]
    try:
        return json.loads(output_of(command))
    except ValueError as error:
        raise ReadError(f"the answer is not JSON: {error}") from error


def unresolved_threads(read_page, head):
    """The link of each unresolved thread, outdated ones included. `read_page(cursor)` gives the
    answer for the page after `cursor`, which is None for the first page. A thread without a comment
    has an empty link. A pull request whose head is no longer `head` is a ReadError."""
    links, cursor, seen = [], None, set()
    while True:
        answer = read_page(cursor)
        try:
            pull_request = answer["data"]["repository"]["pullRequest"]
            if pull_request["headRefOid"] != head:
                raise ReadError(f"the pull request has a newer commit than {head}")
            threads = pull_request["reviewThreads"]
            nodes = threads["nodes"]
            if not isinstance(nodes, list):
                raise ReadError(f"the review threads are not a list: {nodes!r}")
            for thread in nodes:
                resolved = thread["isResolved"]
                if not isinstance(resolved, bool):
                    raise ReadError(f"a thread is neither resolved nor unresolved: {resolved!r}")
                if not resolved:
                    comments = thread["comments"]["nodes"]
                    if not isinstance(comments, list):
                        raise ReadError(f"the comments of a thread are not a list: {comments!r}")
                    links.append(comments[0]["url"] if comments else "")
            more, cursor = threads["pageInfo"]["hasNextPage"], threads["pageInfo"]["endCursor"]
        except (KeyError, TypeError) as error:
            raise ReadError(f"the answer has no review threads: {error!r}") from error
        if more is False:
            return links
        if more is not True or not isinstance(cursor, str) or not cursor or cursor in seen:
            raise ReadError("the answer does not say where the next page starts")
        seen.add(cursor)


def changed_files():
    """The files that differ between the merge commit and the branch it merges into. A renamed file
    counts under both names."""
    names = output_of(["git", "-C", str(ROOT), "diff", "--name-only", "--no-renames", "-z", "HEAD^1", "HEAD"])
    return [name for name in names.split("\0") if name]


def path_pattern(pattern):
    """The regular expression of one entry of a workflow's `paths`: `**` matches any text and `*`
    matches text without a slash. The other special characters of GitHub's filters are an error."""
    if not isinstance(pattern, str) or re.search(r"[?+!\[\]\\]", pattern):
        raise ReadError(f"the path filter {pattern!r} is not supported here")
    parts = re.split(r"(\*\*/|\*\*|\*)", pattern)
    expressions = {"**/": "(?:.*/)?", "**": ".*", "*": "[^/]*"}
    return re.compile("".join(expressions.get(part, re.escape(part)) for part in parts), re.DOTALL)


def read_workflows(folder=WORKFLOWS):
    """Every workflow file by its name, parsed."""
    import yaml  # part of the runner image

    workflows = {}
    for path in sorted(folder.glob("*.y*ml")):
        try:
            workflows[path.name] = yaml.safe_load(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError, yaml.YAMLError) as error:
            raise ReadError(f"{path.name} cannot be read: {error}") from error
    return workflows


def triggers(workflow):
    """Return the `on` triggers as a mapping, with None for shorthand events.

    YAML 1.1 reads an unquoted `on` key as true.
    """
    events = workflow.get(True, workflow.get("on")) if isinstance(workflow, dict) else None
    if isinstance(events, str):
        return {events: None}
    if isinstance(events, list) and all(isinstance(event, str) for event in events):
        return dict.fromkeys(events)
    if not isinstance(events, dict):
        raise ReadError(f"invalid workflow triggers under `on`: {events!r}")
    return events


def selected(workflows, files):
    """The names of the workflows that a label of TESTS starts for a pull request that changes `files`."""
    names = []
    for name, workflow in workflows.items():
        events = triggers(workflow)
        if name == FULL_VALIDATION[1] or "pull_request" not in events or "workflow_call" not in events:
            continue
        event = {} if events["pull_request"] is None else events["pull_request"]
        if not isinstance(event, dict) or not isinstance(event.get("paths", []), list) or event.keys() - {"paths", "types"}:
            raise ReadError(f"the `pull_request` filter of {name} is not supported here: {event!r}")
        patterns = [path_pattern(pattern) for pattern in event.get("paths", [])]
        if "paths" not in event or any(pattern.fullmatch(file) for pattern in patterns for file in files):
            names.append(name)
    return names


def started(label, read_files, read_all):
    """The names of the workflows that `label` starts. GitHub compares labels without regard to case."""
    if label.lower() == FULL_VALIDATION[0]:
        return [FULL_VALIDATION[1]]
    if label.lower() not in TESTS:
        raise ReadError(f"the label {label} starts no tests")
    return selected(read_all(), read_files())


def main(environment,read_page=github_page, read_files=changed_files, read_all=read_workflows):
    """Runs the check and returns the exit code."""
    repository, number, head, label = (environment[key] for key in ("REPOSITORY", "PULL_REQUEST", "HEAD_SHA", "LABEL"))
    again = f"remove the label {label} and add it again"
    try:
        links = unresolved_threads(lambda cursor: read_page(repository, number, cursor), head)
        names = [] if links else started(label, read_files, read_all)
    except ReadError as error:
        # A workflow command ends at the line end.
        reason = " ".join(str(error).split())
        print(f"::error::The tests did not start: {reason}. To try again, {again}.")
        return 1
    if links:
        count = "1 review thread is" if len(links) == 1 else f"{len(links)} review threads are"
        print(f"::error::{count} unresolved, so the tests did not start. Resolve every thread, then {again}.")
        for link in links:
            print(link or "(a thread without a comment)")
        return 1
    print("Every review thread is resolved. These workflows start:", *names, sep="\n")
    with open(environment["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write(f"workflows={json.dumps(names)}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(os.environ))
