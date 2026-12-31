#!/usr/bin/env python3
"""Check that a stalled git download in CI is dropped and tried again.

GitHub sometimes stops sending in the middle of a download, and `git` then waits until the job reaches its time limit.
Every workflow with a job that runs cargo in its own steps sets `SETTINGS` in the `env` of the workflow:

- From Rust 1.101 cargo fetches git dependencies with the `git` program and, with git 2.54 or newer, does not try a
  failed fetch again. CARGO_NET_GIT_FETCH_WITH_CLI=false keeps cargo's own transport, which does.
- That transport has no time limit of its own. With HTTP_TIMEOUT set, cargo uses curl for it, which drops a download that
  stays under 10 bytes a second for that many seconds. CARGO_NET_RETRY is how often cargo tries again.
- GIT_HTTP_LOW_SPEED_LIMIT and GIT_HTTP_LOW_SPEED_TIME do the same for each `git` command that a step runs itself: it
  fails when a download stays under the limit, in bytes a second, for that many seconds. actions/checkout passes them to
  its `git` too and tries a failed fetch again. With a limit of 1000 a fetch of it ran for 20 minutes, to the job's limit.

https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli
https://git-scm.com/docs/git-config#Documentation/git-config.txt-httplowSpeedLimit

A job or step keeps these values. A command inside `docker run` or a virtual machine has to be passed them.

A shared workflow does not see the `env` of the workflow that calls it. The shared gate sets cargo's variables for its
commands itself. For a `setup-command` that runs cargo or a script that does, the job passes the two GIT_HTTP variables in
the gate's `env` input, which reach both `git` and the cargo that runs it. The script tries a failed download again.
"""
import importlib.util
import os
import queue
import re
import socket
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SETTINGS = {"CARGO_NET_GIT_FETCH_WITH_CLI": "false", "CARGO_NET_RETRY": "5", "GIT_HTTP_LOW_SPEED_LIMIT": "10000",
            "GIT_HTTP_LOW_SPEED_TIME": "60", "HTTP_TIMEOUT": "30"}
OF_GIT = {name: value for name, value in SETTINGS.items() if name.startswith("GIT_HTTP_")}
# The settings of git that a workflow passes to the gate, where they are not OF_GIT: the nightly run still has the earlier ones.
OTHER_OF_GIT = {"nightly.yml": {"GIT_HTTP_LOW_SPEED_LIMIT": "1000", "GIT_HTTP_LOW_SPEED_TIME": "30"}}
# A line that sets or unsets a variable. One that reads it, or passes it on by its name, changes nothing.
CHANGES = re.compile(rf"\b(?P<set>{'|'.join(SETTINGS)})\b[\"']?\s*[:=]|(?:\bunset\b|\s-u\b).*?\b(?P<unset>{'|'.join(SETTINGS)})\b")
SETS = re.compile(r"  (?P<key>[\"']?)(?P<name>\w+)(?P=key):\s+(?P<quote>[\"']?)(?P<value>[^\"'#]*?)(?P=quote)\s*(?:#.*)?$")
CARGO = re.compile(r"(?:.*[/\\])?cargo(?:\.exe)?")
SCRIPT = re.compile(r"scripts/[\w./-]+\.(?:sh|py)")


def load_seeds():
    """test-property-seeds.py, which finds the jobs of a workflow and their commands."""
    spec = importlib.util.spec_from_file_location("property_seeds", ROOT / "scripts/test-property-seeds.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


SEEDS = load_seeds()


def runs_cargo(words, scripts):
    """Whether a command runs cargo, itself or in a script of `scripts`, which cargo_scripts gives."""
    if SEEDS.only_prints(words):
        return False
    if any(map(CARGO.fullmatch, words)):
        return True
    return any(name in scripts and argument not in SEEDS.QUERIES.get(name, ())
               for word, argument in zip(words, words[1:] + [""]) for name in SCRIPT.findall(word))


def job_runs_cargo(job, scripts):
    """Whether one of the job's commands runs cargo."""
    return any(runs_cargo(words, scripts) for _, line in SEEDS.PROFILES.workflow_lines("\n".join(job))
               for words in SEEDS.PROFILES.simple_commands(line))


def under(lines, key):
    """The lines of the first `key`, its indentation and name, and of its value."""
    start = SEEDS.key_at(lines, key)
    return [] if start is None else SEEDS.indented(lines, start)


def missing_in_setup(job, scripts, of_git):
    """The settings in `of_git` that a job which calls the gate does not pass, where its `setup-command` runs cargo."""
    if not job_runs_cargo(under(job, "      setup-command:"), scripts):
        return {}
    passed = {match[1]: match[2] for line in under(job, "      env:") if (match := re.search(r"(?:^|\s)(\w+)=(.*?)\s*$", line))}
    return {name: value for name, value in of_git.items() if passed.get(name) != value}


def findings(text, scripts, of_git=OF_GIT):
    """(line number, problem) of each missing, other or misplaced setting in one workflow. `of_git` is what it passes to the gate."""
    lines = text.splitlines()
    anchors = SEEDS.anchors_of(lines)
    values = {match["name"]: match["value"] for line in under(lines, "env:") if (match := SETS.match(line))}
    own, found = [], []
    for number, job in SEEDS.jobs_of(lines):
        whole = SEEDS.with_aliases(job, anchors)
        if SEEDS.SHARED.search("\n".join(whole)):
            found += [(number, f"the setup command runs cargo without {name}={value} in the gate's `env` input")
                      for name, value in missing_in_setup(whole, scripts, of_git).items()]
        else:
            own.append((number, job))
    first = next((number for number, job in own if job_runs_cargo(SEEDS.with_aliases(job, anchors), scripts)), None)
    if first is not None:
        found += [(first, f"runs cargo without {name}: \"{value}\" in the workflow's `env`")
                  for name, value in SETTINGS.items() if values.get(name) != value]
    found += [(number + at, f"a job changes {match['set'] or match['unset']}; it keeps the value from the `env` of the workflow")
              for number, job in own for at, line in SEEDS.expanded(job, anchors) if not line.lstrip().startswith("#")
              for match in CHANGES.finditer(line)]
    return sorted(found)


def cargo_scripts(root):
    """The paths, from the root, of the scripts in `scripts` that name cargo or another one of these scripts."""
    texts = {path.relative_to(root).as_posix(): path.read_text(encoding="utf-8")
             for path in (root / "scripts").rglob("*") if path.suffix in {".sh", ".py"}}
    found, more = set(), {name for name, text in texts.items() if re.search(r"\bcargo\b", text)}
    while more:
        found |= more
        more = {name for name, text in texts.items() if name not in found and found.intersection(SCRIPT.findall(text))}
    return found


class StalledServer:
    """A server on this machine that accepts connections and never sends a byte."""

    def __enter__(self):
        self.connections, self.accepted = [], queue.Queue()
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.url = f"http://127.0.0.1:{self.listener.getsockname()[1]}/stalled.git"
        threading.Thread(target=self.accept, daemon=True).start()
        return self

    def accept(self):
        while True:
            try:
                connection, address = self.listener.accept()
            except OSError:  # The listener is closed.
                return
            self.connections.append(connection)
            self.accepted.put(address)

    def attempts(self):
        """How many connections came before this call. It makes one of its own, which is accepted after all of those."""
        with socket.create_connection(self.listener.getsockname()) as last:
            return sum(1 for _ in iter(lambda: self.accepted.get(timeout=60), last.getsockname()))

    def __exit__(self, *_):
        self.listener.close()
        for connection in self.connections:
            connection.close()


class GitDownloads(unittest.TestCase):
    ENV = "env:\n" + "".join(f"  {name}: \"{value}\"\n" for name, value in SETTINGS.items())
    SCRIPTS = {"scripts/build.sh", "scripts/ci-workspace-tests.sh", "scripts/wrap.py"}

    def lines(self, text):
        return [number for number, _ in findings(text, self.SCRIPTS)]

    @staticmethod
    def workflow(command, env="", job=""):
        return f"{env}jobs:\n  build:\n{job}    steps:\n      - run: {command}\n"

    @staticmethod
    def environment(folder, **settings):
        """This process's environment with the settings of the workflows, those in `settings` changed, and a new cargo home."""
        kept = {name: value for name, value in os.environ.items()
                if not name.startswith(("GIT_", "CARGO_NET_", "CARGO_HTTP_")) and not name.lower().endswith("_proxy")}
        return kept | SETTINGS | {"CARGO_HOME": str(Path(folder) / "home"), "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull} | settings

    def test_every_workflow_that_runs_cargo_has_the_settings(self):
        scripts = cargo_scripts(ROOT)
        paths = sorted((ROOT / ".github/workflows").glob("*.y*ml"))
        self.assertTrue(paths)
        problems = [f"{path.relative_to(ROOT).as_posix()}:{number}: {problem}" for path in paths
                    for number, problem in findings(path.read_text(encoding="utf-8"), scripts, OTHER_OF_GIT.get(path.name, OF_GIT))]
        self.assertEqual(problems, [], "\n" + "\n".join(problems))

    def test_a_job_that_runs_cargo_needs_every_setting(self):
        for command in ("cargo build", "cargo +stable doc", "bash scripts/build.sh", "python scripts/wrap.py clippy",
                        "echo start && ~/.cargo/bin/cargo fetch", "bash scripts/ci-workspace-tests.sh run"):
            with self.subTest(command):
                self.assertEqual(self.lines(self.workflow(command)), [2] * len(SETTINGS))
                self.assertEqual(self.lines(self.workflow(command, self.ENV)), [])

    def test_a_missing_or_other_value_is_named(self):
        for name, value in SETTINGS.items():
            for env in (self.ENV.replace(f"  {name}: \"{value}\"\n", ""), self.ENV.replace(f"{name}: \"{value}\"", f"{name}: \"7\"")):
                with self.subTest(name):
                    (_, problem), = findings(self.workflow("cargo build", env), self.SCRIPTS)
                    self.assertEqual(problem, f"runs cargo without {name}: \"{value}\" in the workflow's `env`")

    def test_a_job_without_cargo_needs_none(self):
        for command in ("gh actions-lock --verify", "echo cargo build", "printf '%s' scripts/build.sh", "bash scripts/other.sh",
                        "echo \"$(bash scripts/ci-workspace-tests.sh audit)\""):
            with self.subTest(command):
                self.assertEqual(self.lines(self.workflow(command)), [])

    def test_a_shared_workflow_sets_its_own(self):
        shared = "  gate:\n    uses: storytold/craft-common-actions/.github/workflows/gate.yml@main\n    with:\n      command: cargo test\n"
        self.assertEqual(self.lines(f"jobs:\n{shared}"), [])
        self.assertEqual(self.lines(self.workflow("cargo build") + shared), [2] * len(SETTINGS))

    def test_a_setup_command_of_the_gate_that_runs_cargo_needs_the_settings_of_git(self):
        gate = "    uses: storytold/craft-common-actions/.github/workflows/gate.yml@main\n    with:\n"
        env = "      env: &env |\n        A=1\n" + "".join(f"        {name}={value}\n" for name, value in OF_GIT.items())
        setup = "      setup-command: &setup bash scripts/build.sh\n"
        self.assertEqual(self.lines(f"jobs:\n  gate:\n{gate}{setup}"), [2, 2])
        self.assertEqual(self.lines(f"jobs:\n  gate:\n{gate}{env.replace('=60', '=0')}{setup}"), [2])
        # A workflow with values of its own passes those, and no others.
        text, other = f"jobs:\n  gate:\n{gate}{env}{setup}", OF_GIT | {"GIT_HTTP_LOW_SPEED_TIME": "7"}
        self.assertEqual([number for number, _ in findings(text, self.SCRIPTS, other)], [2])
        self.assertEqual(findings(text.replace("=60", "=7"), self.SCRIPTS, other), [])
        self.assertEqual(self.lines(f"jobs:\n  gate:\n{gate}      setup-command: |\n        python scripts/other.py\n"), [])
        # A second job that takes both from the first one, and one that takes the command alone.
        first = f"jobs:\n  gate:\n{gate}{env}{setup}"
        second = f"  other:\n{gate}      setup-command: *setup\n"
        self.assertEqual(self.lines(f"{first}{second}      env: *env\n"), [])
        self.assertEqual(self.lines(first + second), [first.count("\n") + 1] * 2)
        # It can take the gate itself from the first one too.
        anchor, alias = first.replace("uses: ", "uses: &gate "), second.replace(gate, "    uses: *gate\n    with:\n")
        self.assertEqual(self.lines(f"{anchor}{alias}      env: *env\n"), [])
        self.assertEqual(self.lines(anchor + alias), [first.count("\n") + 1] * 2)

    def test_an_alias_runs_the_command_of_its_anchor(self):
        # The gate's job passes the settings of git, and the ordinary job after it takes the command.
        gate = ("  gate:\n    uses: storytold/craft-common-actions/.github/workflows/gate.yml@main\n    with:\n      env: |\n"
                + "".join(f"        {name}={value}\n" for name, value in OF_GIT.items()) + "      setup-command: &setup {}\n")
        for command, step, expected in (("bash scripts/build.sh", "- run: *setup", True), ("|\n        cargo build", "- run: *setup # again", True),
                                        ("cargo build", "- \"run\": *setup", True), ("python scripts/other.py", "- run: *setup", False),
                                        ("cargo build", "- name: *setup", False),
                                        ("cargo build", "- run: |\n          cat <<'END'\n          run: *setup\n          END", False)):
            text = f"jobs:\n{gate.format(command)}  build:\n    steps:\n      {step}\n"
            with self.subTest(command=command, step=step):
                self.assertEqual(self.lines(text), [text.count("\n") - 2] * len(SETTINGS) if expected else [])
                self.assertEqual(self.lines(self.ENV + text), [])
        # A changed setting is reported where the command stands and where a job takes it.
        text = f"{self.ENV}jobs:\n  one:\n    steps:\n      - &step\n        run: HTTP_TIMEOUT=0 cargo build\n  two:\n    steps:\n      - *step\n"
        at = self.ENV.count("\n")
        self.assertEqual(self.lines(text), [at + 5, at + 8])

    def test_a_quoted_key_is_read(self):
        for quote in "\"'":
            quoted = re.sub(r"(?m)^( *)(\w+):", rf"\1{quote}\2{quote}:", self.ENV)
            with self.subTest(quote):
                self.assertEqual(self.lines(self.workflow("cargo build", quoted)), [])
                self.assertEqual(self.lines(self.workflow("cargo build", quoted.replace("\"5\"", "\"7\""))), [quoted.count("\n") + 2])

    def test_a_job_or_step_keeps_the_settings(self):
        at = self.ENV.count("\n")
        for command in ("docker run -e HTTP_TIMEOUT -e CARGO_NET_RETRY rust cargo fetch", "cargo build && echo $HTTP_TIMEOUT"):
            self.assertEqual(self.lines(self.workflow(command, self.ENV)), [], command)
        for command in ("HTTP_TIMEOUT=0 cargo build", "env -u CARGO_NET_RETRY cargo build"):
            self.assertEqual(self.lines(self.workflow(command, self.ENV)), [at + 4], command)
        job = "    env:\n      HTTP_TIMEOUT: 0\n"
        self.assertEqual(self.lines(self.workflow("cargo build", self.ENV, job)), [at + 4])
        self.assertEqual(self.lines(self.workflow("unset GIT_HTTP_LOW_SPEED_TIME; cargo build", self.ENV)), [at + 4])
        self.assertEqual(self.lines(self.workflow("cargo build", self.ENV, "    # HTTP_TIMEOUT is set above.\n")), [])

    def test_scripts_that_run_cargo_are_found(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "scripts/ci").mkdir(parents=True)
            for name, text in (("ci/build.sh", "cargo build\n"), ("wrap.py", "run(['cargo'])\n"), ("fonts.py", "print()\n"), ("cargo.txt", "cargo\n"),
                               ("outer.sh", "bash scripts/inner.sh\n"), ("inner.sh", "bash scripts/ci/build.sh\n"), ("loop.sh", "bash scripts/loop.sh\n")):
                (Path(folder) / "scripts" / name).write_text(text, encoding="utf-8")
            self.assertEqual(cargo_scripts(Path(folder)), {"scripts/ci/build.sh", "scripts/inner.sh", "scripts/outer.sh", "scripts/wrap.py"})

    @staticmethod
    def output(command, folder, env):
        """The exit code of a command and what it writes. The timeout only ends a run that waits forever, which fails the
        test. The output goes to a file, as a process that such a run leaves behind would keep a pipe open."""
        with tempfile.TemporaryFile("w+", encoding="utf-8") as text:
            code = subprocess.run(command, cwd=folder, env=env, stdin=subprocess.DEVNULL, stdout=text, stderr=text, timeout=120).returncode
            text.seek(0)
            return code, text.read()

    def test_git_drops_a_stalled_download(self):
        with tempfile.TemporaryDirectory() as folder, StalledServer() as server:
            code, text = self.output(["git", "ls-remote", server.url], folder, self.environment(folder, GIT_HTTP_LOW_SPEED_TIME="1"))
            self.assertEqual(code, 128, text)
            self.assertIn("Operation too slow", text)
            self.assertEqual(server.attempts(), 1, text)

    def test_cargo_drops_a_stalled_download_and_tries_again(self):
        with tempfile.TemporaryDirectory() as folder, StalledServer() as server:
            project = Path(folder) / "project"
            (project / "src").mkdir(parents=True)
            (project / "src/lib.rs").write_text("", encoding="utf-8")
            (project / "Cargo.toml").write_text("[package]\nname = \"stalled\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n"
                                                f"[dependencies]\nnever = {{ git = \"{server.url}\" }}\n", encoding="utf-8")
            env = self.environment(folder, HTTP_TIMEOUT="1", CARGO_NET_RETRY="1")
            code, text = self.output(["cargo", "fetch"], project, env)
            self.assertEqual(code, 101, text)
            self.assertIn("spurious network error (1 try remaining)", text)
            self.assertEqual(server.attempts(), 2, text)


if __name__ == "__main__":
    unittest.main()
