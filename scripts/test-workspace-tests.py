#!/usr/bin/env python3
"""Exercise the Workspace gate's lint block and test steps without compiling Rust."""
import hashlib
import os
import re
import tempfile
import subprocess
import tomllib
import unittest
from unittest.mock import patch
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = ROOT / ".github/workflows/workspace.yml"


def block(text, name):
    # The Linux call names each shared block with a YAML anchor (`command: &command |`), and the
    # macOS and Windows call refers to it, so this first block is the one every leg runs.
    match = re.search(r"^      " + re.escape(name) + r": (?:&[\w-]+ )?\|\n((?:        .*\n|\n)+)", text, re.M)
    if match is None:
        raise AssertionError(f"missing command block: {name}")
    return "\n".join(line[8:] for line in match[1].splitlines())


# Only these literal programs may be exercised. Workflow text is compared, never executed.
LINT_SOURCE = """
if [ "$RUNNER_OS" = Linux ]; then
  python3 scripts/test-workspace-concurrency.py
  python3 scripts/test-wasm-test-targets.py
  python3 scripts/test-workspace-tests.py
  python3 scripts/test-test-groups.py
  python3 scripts/test-ci-root.py
  python3 scripts/test-ci-deny-warnings.py
  python3 scripts/test-early-tests.py
  python3 scripts/test-workflow-profiles.py
  python3 scripts/test-property-seeds.py
  python3 scripts/test-git-downloads.py
  python3 scripts/test-workflow-limits.py
  python3 scripts/test-split-jobs.py
  python3 scripts/test-fetch-test-data.py
  python3 scripts/test-pr-tests.py
  cargo run --locked -q -p craft-design-lint -- time-bounds
fi
if [ "$RUNNER_OS" != Windows ]; then
  cargo fmt --check
fi
python scripts/ci-deny-warnings.py cargo clippy --workspace --all-targets --locked -- -D warnings
python scripts/ci-deny-warnings.py cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
"""
EXPECTED_SOURCE = {"lint-command": LINT_SOURCE}
SCRIPT = ROOT / "scripts/ci-workspace-tests.sh"
NIGHTLY = ROOT / ".github/workflows/nightly.yml"


def source_lines(source):
    return [line.strip() for line in source.splitlines()
            if line.strip() and not line.lstrip().startswith("#")]


def validate_source(text, name):
    if name not in EXPECTED_SOURCE:
        raise AssertionError(f"unsupported command block: {name}")
    if source_lines(block(text, name)) != source_lines(EXPECTED_SOURCE[name]):
        raise AssertionError(f"unexpected command source: {name}")


# The child shell only receives this checked-in literal, never bytes read from the workflow.
HARNESS = """
cargo() {
  printf '%s\\n' "$*"
  if [ -n "$FAIL" ] && [ "$*" = "$FAIL" ]; then return 17; fi
}
python3() { :; }
python() {
  test "$1" = scripts/ci-deny-warnings.py || return 31
  shift
  "$@"
}
""" + LINT_SOURCE


def lint(os_name, fail="", source=None):
    validate_source(WORKFLOW.read_text() if source is None else source, "lint-command")
    return subprocess.run(
        ["bash", "-euo", "pipefail", "-c", HARNESS],
        env={**os.environ, "RUNNER_OS": os_name, "FAIL": fail},
        text=True, capture_output=True, check=False,
    )


# Stand-ins for the programs the test steps start: each prints its arguments (cargo without its
# name, as above), and cargo fails with 17 on the command named in $FAIL. `nextest archive` writes
# an empty file at its --archive-file path. Told to print Cargo's JSON messages, cargo prints one
# before that line, with its arguments. `python` runs the command of scripts/early-tests.py. Every
# `nextest run` goes through that script, and cargo marks one that does not, and any other command
# that does.
FAKE_CARGO = """#!/usr/bin/env bash
line="$*"
through=
if [ "${1:-} ${2:-}" = "nextest run" ]; then through=early-tests.py; fi
if [ "${THROUGH:-}" != "$through" ]; then line="(through '${THROUGH:-}') $line"; fi
if [ -n "${CRAFT_UI_AUDIT_REPLAY:-}" ]; then line="AUDIT $line"; fi
case "$line" in
  *message-format*) printf '{"reason":"compiler-artifact","args":"%s"}\\n' "$line" ;;
esac
printf '%s\\n' "$line"
if [ -n "${FAIL:-}" ] && [ "$line" = "$FAIL" ]; then exit 17; fi
if [ "${1:-} ${2:-}" = "nextest archive" ]; then
  while [ $# -gt 0 ]; do
    if [ "$1" = --archive-file ]; then : > "$2"; fi
    shift
  done
fi
"""
FAKE_PYTHON = """#!/usr/bin/env bash
test "$1" = scripts/early-tests.py || exit 31
shift
export THROUGH=early-tests.py
exec "$@"
"""
FAKE_POWERSHELL = """#!/usr/bin/env bash
echo powershell.exe
"""


def step(name, os_name="Linux", fail="", tests="all", test_filter="all()", inspect=None, **env):
    # `inspect`, when given, is called with the archive directory before it is removed.
    with tempfile.TemporaryDirectory() as tmp:
        for program, text in (("cargo", FAKE_CARGO), ("python", FAKE_PYTHON), ("powershell.exe", FAKE_POWERSHELL)):
            path = Path(tmp) / program
            path.write_text(text)
            path.chmod(0o755)
        archives = Path(tmp) / "archives"
        result = subprocess.run(
            ["bash", str(SCRIPT), name],
            env={**os.environ, "PATH": f"{tmp}:{os.environ['PATH']}", "RUNNER_OS": os_name, "FAIL": fail,
                 "CRAFT_TESTS": tests, "CRAFT_TEST_FILTER": test_filter, "CRAFT_IMAGE_CODECS": "true",
                 "CRAFT_CACHE_UNITS": "", "NEXTEST_ARCHIVE_DIR": str(archives), "NEXTEST_ARCHIVE_NAME": "a.tar.zst", **env},
            text=True, capture_output=True, check=False, cwd=ROOT,
        )
        made = sorted(p.name for p in archives.iterdir()) if archives.exists() else []
        if inspect is not None:
            inspect(archives)
        return result, made


COMMON = [
    "fmt --check",
    "clippy --workspace --all-targets --locked -- -D warnings",
    "clippy --workspace --all-targets --all-features --locked -- -D warnings",
]
# The Linux leg also checks the wall-clock bounds in test code against design/time-bounds.toml.
LINUX = ["run --locked -q -p craft-design-lint -- time-bounds"] + COMMON
CONFIG = "--config .config/cargo-dev.toml --config .config/cargo-ci.toml"
ALL = f"--workspace --all-features --locked --profile ci {CONFIG}"
DEFAULT = f"-p craft-image-codecs -p craft-raster3d -p craft-zip --locked --profile ci {CONFIG}"
NO_TIFF_FEATURES = "dds,dicom,dpx,exr,fits,iff,jp2,jpegls,jxl-encode,pnm,tga,webp,xpm"
NO_TIFF = f"-p craft-image-codecs --no-default-features --features {NO_TIFF_FEATURES} --locked --profile ci {CONFIG}"
TARGETS = "--lib --bins --tests"
EXAMPLES = "--example stubicc --example h264_h264enc_bench"
AUDIT_PACKAGES = ("craft-ui-contract", "craft-ui-contract-tests", "craft-ui-widgets", "craft-ui-panels",
                  "craft-ui-patterns", "craft-ui-shell", "craft-ui-gallery", "craft-menu")
AUDIT = " | ".join(f"package({name})" for name in AUDIT_PACKAGES)
# The shards: two hash partitions of every test outside the audit crates, the audit crates, the
# default-feature crates and craft-image-codecs without TIFF.
PLAIN_LEGS = 2
AUDIT_SHARD, DEFAULT_SHARD, NO_TIFF_SHARD = PLAIN_LEGS + 1, PLAIN_LEGS + 2, PLAIN_LEGS + 3
DOCTESTS = f"test --workspace --doc --all-features --locked {CONFIG}"


def run_commands(test_filter="all()"):
    return [
        f"nextest run {ALL} -E {test_filter} --no-tests=warn {TARGETS}",
        f"nextest run -p craft-aep -p craft-video {EXAMPLES} --all-features --locked --profile ci {CONFIG} "
        f"-E {test_filter} --no-tests=warn",
        DOCTESTS,
        f"nextest run {DEFAULT} -E {test_filter} --no-tests=warn {TARGETS}",
        f"nextest run {NO_TIFF} -E {test_filter} --no-tests=warn {TARGETS}",
    ]


def archive_commands(directory, test_filter="all()"):
    return [
        f"nextest archive {ALL} {TARGETS} {EXAMPLES} -E ({test_filter}) & !({AUDIT}) "
        f"--archive-file {directory}/1/a.tar.zst",
        f"nextest archive {ALL} {TARGETS} {EXAMPLES} -E ({test_filter}) & ({AUDIT}) "
        f"--archive-file {directory}/{AUDIT_SHARD}/a.tar.zst",
        f"nextest archive {DEFAULT} {TARGETS} -E {test_filter} --archive-file {directory}/{DEFAULT_SHARD}/a.tar.zst",
        f"nextest archive {NO_TIFF} {TARGETS} -E {test_filter} --archive-file {directory}/{NO_TIFF_SHARD}/a.tar.zst",
    ]


def plain_archives_are_one_file(archives):
    # Every plain shard's archive is the file the first plain archive command wrote.
    first = archives / "1" / "a.tar.zst"
    return all((archives / str(k) / "a.tar.zst").samefile(first) for k in range(2, PLAIN_LEGS + 1))


def archive_dir(result):
    # The harness's temporary directory, read back from the first archive path.
    return re.search(r"--archive-file (\S+)/1/a\.tar\.zst", result.stdout)[1]


class WorkspaceTests(unittest.TestCase):
    def test_every_leg_lints_with_both_feature_sets(self):
        # Windows skips only rustfmt: one call with every source root of the workspace is longer
        # than a Windows command line may be (os error 206), and Linux and macOS check the same
        # formatting. Only Linux checks the time bounds; the result is the same on every system.
        for os_name, expected in (("Linux", LINUX), ("macOS", COMMON), ("Windows", COMMON[1:])):
            with self.subTest(os=os_name):
                result = lint(os_name)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), expected)

    def test_one_leg_runs_one_feature_set_with_doctests_and_the_feature_off_crates(self):
        result, _ = step("run")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), run_commands())

    def test_macos_and_windows_build_once_and_run_everything_the_one_leg_does(self):
        selected = "package(=craft-geom) | package(=craft-image-codecs)"
        for test_filter in ("all()", selected):
            with self.subTest(test_filter=test_filter):
                result, _ = step("platform-archive", "macOS", test_filter=test_filter, NEXTEST_ARCHIVE_FILE=os.devnull)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), [
                    f"nextest archive {ALL} {TARGETS} {EXAMPLES} -E {test_filter} --archive-file {os.devnull}"])
                # The archive holds what the first two commands of `run` test; the rest is the same.
                result, _ = step("platform-rest", "macOS", test_filter=test_filter)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), run_commands(test_filter)[2:])
        result, _ = step("platform-rest", "macOS", test_filter=selected, CRAFT_IMAGE_CODECS="false")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), run_commands(selected)[2:-1])

    def test_each_macos_and_windows_shard_runs_its_partition_of_the_one_archive(self):
        run = "nextest run --archive-file /a/b.tar.zst --workspace-remap . --profile ci --no-tests=warn --partition"
        for os_name, before in (("macOS", []), ("Windows", ["powershell.exe"])):
            for shard in ("1", "2"):
                with self.subTest(os=os_name, shard=shard):
                    result, _ = step("platform-shard", os_name, GATE_SHARD=shard, GATE_SHARDS="2",
                                     NEXTEST_ARCHIVE_FILE="/a/b.tar.zst")
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout.splitlines(), [*before, f"{run} hash:{shard}/2"])
        for shard, shards in (("3", "2"), ("0", "2"), ("01", "2"), ("", "2"), ("1x", "2"), ("1", ""), ("1", "0")):
            with self.subTest(shard=shard, shards=shards):
                result, _ = step("platform-shard", "Windows", GATE_SHARD=shard, GATE_SHARDS=shards,
                                 NEXTEST_ARCHIVE_FILE="/a/b.tar.zst")
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")

    def test_the_tiff_off_run_keeps_every_other_default_codec(self):
        manifest = tomllib.loads((ROOT / "crates/image-codecs/Cargo.toml").read_text(encoding="utf-8"))
        default = manifest["features"]["default"]
        self.assertIn("tiff", default)
        self.assertEqual(set(NO_TIFF_FEATURES.split(",")), set(default) - {"tiff"})

    def test_run_omits_tiff_off_when_codecs_are_not_selected(self):
        selected = "package(=craft-geom)"
        result, _ = step("run", tests="some", test_filter=selected, CRAFT_IMAGE_CODECS="false")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), run_commands(selected)[:-1])

    def test_archive_omits_tiff_off_when_codecs_are_not_selected(self):
        selected = "package(=craft-ui-widgets)"
        result, made = step("archive", tests="some", test_filter=selected, CRAFT_IMAGE_CODECS="false")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(made, [str(k) for k in range(1, DEFAULT_SHARD + 1)])
        self.assertEqual(result.stdout.splitlines(), archive_commands(archive_dir(result), selected)[:-1])

    def test_a_selection_filters_every_nextest_run_and_none_runs_nothing(self):
        selected = "package(=craft-geom) | package(=craft-svg)"
        result, _ = step("run", tests="some", test_filter=selected)
        self.assertEqual(result.returncode, 0, result.stderr)
        # The doctests stay whole-workspace; every nextest run carries the filter.
        self.assertEqual(result.stdout.splitlines(), run_commands(selected))
        result, _ = step("run", tests="none", test_filter="none()")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), ["No crate changed: no tests to run."])

    def test_the_build_job_writes_one_archive_per_shard_from_one_build(self):
        selected = "package(=craft-ui-widgets) | package(=craft-svg)"
        linked = []
        result, made = step("archive", tests="some", test_filter=selected,
                            inspect=lambda archives: linked.append(plain_archives_are_one_file(archives)))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(made, [str(k) for k in range(1, NO_TIFF_SHARD + 1)])
        self.assertEqual(result.stdout.splitlines(), archive_commands(archive_dir(result), selected))
        # The plain shards share one archive, which they partition between them.
        self.assertEqual(linked, [True])
        # The audit's archive is the same build as the plain one's: only the filter and the file differ.
        first, audit = (re.sub(r" -E .* --archive-file .*", "", line) for line in result.stdout.splitlines()[:2])
        self.assertEqual(first, audit)
        result, _ = step("doctest")
        self.assertEqual(result.stdout.splitlines(), [DOCTESTS])

    def test_every_build_passes_the_profile_overrides(self):
        # A step without them would build the workspace a second time.
        lines = []
        for name in ("run", "archive", "doctest", "platform-archive", "platform-rest", "full"):
            result, _ = step(name, NEXTEST_ARCHIVE_FILE=os.devnull)
            self.assertEqual(result.returncode, 0, result.stderr)
            lines += result.stdout.splitlines()
        for line in lines:
            with self.subTest(command=line):
                self.assertIn(CONFIG, line)

    def test_each_shard_runs_its_archive_and_the_audit_shard_also_audits(self):
        expected = "nextest run --archive-file /a/b.tar.zst --workspace-remap . --profile ci --no-tests=warn"
        # Each plain shard runs its own partition, together all of them; the audit shard audits only
        # the audit crates of its archive.
        cases = [(str(k), [f"{expected} --partition hash:{k}/{PLAIN_LEGS}"]) for k in range(1, PLAIN_LEGS + 1)]
        cases += [(str(AUDIT_SHARD), [expected, f"AUDIT {expected} -E {AUDIT}"]), (str(DEFAULT_SHARD), [expected]),
                  (str(NO_TIFF_SHARD), [expected])]
        for shard, lines in cases:
            with self.subTest(shard=shard):
                result, _ = step("shard", GATE_SHARD=shard, NEXTEST_ARCHIVE_FILE="/a/b.tar.zst")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), lines)
        for shard in (str(NO_TIFF_SHARD + 1), "0", "01", "", "1x"):
            with self.subTest(shard=shard):
                result, _ = step("shard", GATE_SHARD=shard, NEXTEST_ARCHIVE_FILE="/a/b.tar.zst")
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")

    def test_shards_gives_one_leg_per_archive_and_none_without_the_audit(self):
        everything_but = " ".join(AUDIT_PACKAGES)
        for tests, skip, expected in (("none", "", 0), ("all", "", NO_TIFF_SHARD),
                                      ("some", "craft-image-codecs", DEFAULT_SHARD),
                                      ("some", everything_but, 0)):
            with self.subTest(tests=tests, skip=skip):
                result, _ = step("shards", tests=tests, CRAFT_TEST_SKIP=skip)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.strip(), str(expected))
        # The build job writes exactly that many archives.
        for codecs, count in (("true", NO_TIFF_SHARD), ("false", DEFAULT_SHARD)):
            with self.subTest(codecs=codecs):
                _, made = step("archive", CRAFT_IMAGE_CODECS=codecs)
                self.assertEqual(len(made), count)

    def test_the_audit_runs_when_the_selection_reaches_an_audit_crate(self):
        everything_but = " ".join(AUDIT_PACKAGES)
        for tests, skip, expected in (("none", "", "false"), ("all", "", "true"),
                                      ("some", everything_but + " craft-svg", "false"),
                                      ("some", everything_but.replace("craft-menu", "craft-svg"), "true")):
            with self.subTest(tests=tests, skip=skip):
                result, _ = step("audit", tests=tests, CRAFT_TEST_SKIP=skip)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.strip(), expected)

    def test_codecs_reports_whether_image_codecs_are_selected(self):
        for tests, skip, expected in (("none", "", "false"), ("all", "craft-image-codecs", "true"),
                                      ("some", "", "true"), ("some", "craft-image-codecs", "false"),
                                      ("some", "craft-svg craft-image-codecs craft-geom", "false"),
                                      ("some", "craft-image-codecs-extra other-craft-image-codecs", "true")):
            with self.subTest(tests=tests, skip=skip):
                result, _ = step("codecs", tests=tests, CRAFT_TEST_SKIP=skip)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.strip(), expected)

    def test_each_stage_failure_remains_fatal(self):
        for index, command in enumerate(LINUX):
            with self.subTest(block="lint-command", command=command):
                result = lint("Linux", command)
                self.assertEqual(result.returncode, 17, result.stderr)
                self.assertEqual(result.stdout.splitlines(), LINUX[:index + 1])
        for index, command in enumerate(run_commands()):
            with self.subTest(step="run", command=command):
                result, _ = step("run", fail=command)
                self.assertEqual(result.returncode, 17, result.stderr)
                self.assertEqual(result.stdout.splitlines(), run_commands()[:index + 1])
        for index, command in enumerate(run_commands()[2:]):
            with self.subTest(step="platform-rest", command=command):
                result, _ = step("platform-rest", "macOS", fail=command)
                self.assertEqual(result.returncode, 17, result.stderr)
                self.assertEqual(result.stdout.splitlines(), run_commands()[2:index + 3])
        for index in range(3):
            with self.subTest(step="archive", stage=index):
                with tempfile.TemporaryDirectory() as tmp:
                    command = archive_commands(tmp + "/archives")[index]
                    result, _ = step("archive", fail=command, NEXTEST_ARCHIVE_DIR=tmp + "/archives")
                    self.assertEqual(result.returncode, 17, result.stderr)
                    self.assertEqual(result.stdout.splitlines(), archive_commands(tmp + "/archives")[:index + 1])

    def test_a_job_that_saves_the_cache_records_the_units_of_every_build(self):
        # The gate's cache-trim removes the units that the record does not name, and nothing without one.
        def with_format(command):
            option = "--cargo-message-format" if command.startswith("nextest ") else "--message-format"
            return f"{command} {option} json-render-diagnostics"

        with tempfile.TemporaryDirectory() as tmp:
            record = Path(tmp) / "units.jsonl"
            archives = f"{tmp}/archives"
            full = [f"nextest run {ALL} --no-tests=warn {TARGETS} {EXAMPLES}"]
            platform = f"nextest archive {ALL} {TARGETS} {EXAMPLES} -E all() --archive-file {os.devnull}"
            recorded = []
            for name, commands in (("run", run_commands()), ("archive", archive_commands(archives)), ("doctest", [DOCTESTS]),
                                   ("platform-archive", [platform]), ("platform-rest", run_commands()[2:]), ("full", full)):
                with self.subTest(step=name):
                    result, _ = step(name, CRAFT_CACHE_UNITS=str(record), NEXTEST_ARCHIVE_DIR=archives,
                                     NEXTEST_ARCHIVE_FILE=os.devnull)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    # The messages go to the record, after those of the steps before; the rest is still printed.
                    expected = [with_format(command) for command in commands]
                    self.assertEqual(result.stdout.splitlines(), expected)
                    recorded += [f'{{"reason":"compiler-artifact","args":"{line}"}}' for line in expected]
                    self.assertEqual(record.read_text().splitlines(), recorded)

    def test_a_failed_build_stays_fatal_while_it_records(self):
        with tempfile.TemporaryDirectory() as tmp:
            command = f"{DOCTESTS} --message-format json-render-diagnostics"
            result, _ = step("platform-rest", "macOS", fail=command, CRAFT_CACHE_UNITS=f"{tmp}/units.jsonl")
            self.assertEqual(result.returncode, 17, result.stderr)
            self.assertEqual(result.stdout.splitlines(), [command])

    def test_workflow_source_is_rejected_before_starting_any_process(self):
        source = WORKFLOW.read_text()
        for payload in ("cargo fmt --check; echo injected", "cargo fmt $(echo injected)",
                        "cargo fmt --check | cat", "cargo fmt --check > injected",
                        "echo injected", "cargo fmt --check\n        touch injected"):
            with self.subTest(payload=payload), patch("subprocess.run") as child:
                changed = source.replace("cargo fmt --check", payload, 1)
                with self.assertRaisesRegex(AssertionError, "unexpected command source"):
                    lint("Linux", source=changed)
                child.assert_not_called()

    def test_added_or_missing_stage_is_rejected_before_execution(self):
        source = WORKFLOW.read_text()
        for replacement in ("", "cargo fmt --check\n        cargo fmt --check"):
            with self.subTest(replacement=replacement), patch("subprocess.run") as child:
                with self.assertRaisesRegex(AssertionError, "unexpected command source"):
                    lint("Linux", source=source.replace("cargo fmt --check", replacement, 1))
                child.assert_not_called()

    def test_profile_overrides_name_only_workspace_members(self):
        # Cargo warns on every command about an override for a package outside the workspace.
        members = {tomllib.loads(path.read_text())["package"]["name"] for path in ROOT.glob("crates/*/Cargo.toml")}
        for name in ("cargo-dev.toml", "cargo-ci.toml"):
            with self.subTest(file=name):
                config = tomllib.loads((ROOT / ".config" / name).read_text())
                self.assertEqual(set(config), {"profile"})
                self.assertEqual(set(config["profile"]), {"dev"})
                packages = set(config["profile"]["dev"].get("package", {})) - {"*"}
                self.assertLessEqual(packages, members)

    def test_ci_profile_keeps_its_failure_policy_without_retries_or_filtering(self):
        config = tomllib.loads((ROOT / ".config/nextest.toml").read_text())
        self.assertIs(config["profile"]["ci"]["fail-fast"], False)
        for profile in config["profile"].values():
            self.assertNotIn("default-filter", profile)
            self.assertNotIn("retries", profile)
        self.assertEqual(config["profile"]["ci"]["slow-timeout"], {"period": "60s"})

    def test_default_resource_groups_serialize_unix_and_keep_windows_fallbacks(self):
        config = tomllib.loads((ROOT / ".config/nextest.toml").read_text())
        for override in config["profile"]["ci"]["overrides"]:
            self.assertEqual(set(override), {"filter", "priority"})
        # Coverage selects the default profile. The first matching video group takes precedence.
        overrides = config["profile"]["default"]["overrides"]
        self.assertEqual(overrides, [
            {"platform": "cfg(unix)",
             "filter": "package(craft-ui) | package(craft-keymap) | package(craft-update)",
             "test-group": "gpu"},
            {"platform": "cfg(unix)", "filter": "package(craft-video) & kind(test)",
             "test-group": "video-integration"},
            {"filter": "package(craft-video) & binary(it) & test(/^h264_decode::/)",
             "test-group": "video-fixtures"},
            {"filter": "package(craft-print)", "test-group": "print"},
        ])
        for override in overrides:
            self.assertEqual(config["test-groups"][override["test-group"]]["max-threads"], 1)

    def test_workflow_stays_shared_and_keeps_platform_gates(self):
        source = WORKFLOW.read_text()
        self.assertIn("uses: storytold/craft-common-actions/.github/workflows/gate.yml@main", source)
        self.assertIn('os: \'["ubuntu-latest"]\'', source)
        # One job per system, each named Workspace: a matrix would add the system to every check's name.
        for job, os_name in (("native-windows", "windows-latest"), ("native-macos", "macos-latest")):
            with self.subTest(job=job):
                self.assertIn(f"  {job}:\n    name: Workspace\n    needs: platforms\n    if: ", source)
                self.assertEqual(source.count(f"      os: '[\"{os_name}\"]'\n      lint-cache: false\n"), 1)
        self.assertNotIn("matrix:", source)
        self.assertIn("    if: *platforms-if\n", source)
        # The macOS and Windows legs run when the platforms job asks for them (and, on a pull
        # request, when it has the full-ci label) or when that job did not succeed.
        self.assertIn("    if: &platforms-if ${{ !cancelled() && (needs.platforms.result != 'success' "
                      "|| (needs.platforms.outputs.platform == 'true' && (github.event_name != 'pull_request' "
                      "|| contains(github.event.pull_request.labels.*.name, 'full-ci')))) }}\n", source)
        # Pull requests run Linux only, unless labelled full-ci or the selection job failed.
        self.assertIn("&& (github.event_name != 'pull_request'"
                      " || contains(github.event.pull_request.labels.*.name, 'full-ci')", source)
        # Every leg reads the test selection of the platforms job, and runs every test when that
        # job did not succeed: a failed selection never skips the gate.
        self.assertIn("  native:\n    name: Workspace\n    needs: platforms\n    if: ${{ !cancelled() }}\n", source)
        self.assertIn("          select-tests: true\n", source)
        self.assertIn("        CRAFT_TESTS=${{ needs.platforms.result == 'success' && needs.platforms.outputs.tests || 'all' }}\n"
                      "        CRAFT_TEST_FILTER=${{ needs.platforms.result == 'success' && needs.platforms.outputs.filter || 'all()' }}\n"
                      "        CRAFT_IMAGE_CODECS=${{ needs.platforms.result == 'success' && needs.platforms.outputs.codecs || 'true' }}\n", source)
        self.assertIn('          echo "codecs=$(bash scripts/ci-workspace-tests.sh codecs)" >> "$GITHUB_OUTPUT"\n', source)
        self.assertIn("      codecs: ${{ steps.audit.outputs.codecs }}\n", source)
        self.assertIn("          CRAFT_TEST_SKIP: ${{ steps.select.outputs.skip }}\n", source)
        self.assertIn("      env: *env\n", source)
        # The macOS and Windows legs run the Linux leg's lint block, not a copy of it.
        self.assertIn("      lint-command: &lint |\n", source)
        self.assertIn("      command: bash scripts/ci-workspace-tests.sh run\n", source)
        self.assertIn("      lint-command: *lint\n", source)
        self.assertNotIn("windows-command", source)
        # The macOS and Windows legs always split into a build job and two shards; the Linux leg
        # only for the audit.
        self.assertIn("      test-shards: &platforms-shards 2\n"
                      "      archive-command: &platforms-archive bash scripts/ci-workspace-tests.sh platform-archive\n"
                      "      after-archive-command: &platforms-rest bash scripts/ci-workspace-tests.sh platform-rest\n"
                      "      shard-command: &platforms-shard bash scripts/ci-workspace-tests.sh platform-shard\n", source)
        self.assertIn("      test-shards: *platforms-shards\n"
                      "      archive-command: *platforms-archive\n"
                      "      after-archive-command: *platforms-rest\n"
                      "      shard-command: *platforms-shard\n", source)
        self.assertEqual(source.count("test-shards:"), 3)
        # The script that writes the archives and runs the shards also gives their count.
        self.assertIn("test-shards: ${{ fromJSON(needs.platforms.result == 'success' && needs.platforms.outputs.shards || '5') }}\n", source)
        # The fallback shard count is the one a full selection gives.
        self.assertEqual(NO_TIFF_SHARD, 5)
        self.assertIn("shard-archives: ${{ needs.platforms.result != 'success' || needs.platforms.outputs.audit == 'true' }}\n", source)
        self.assertIn("archive-command: ${{ (needs.platforms.result != 'success' || needs.platforms.outputs.audit == 'true') "
                      "&& 'bash scripts/ci-workspace-tests.sh archive' || '' }}\n", source)
        self.assertIn("      shards: ${{ steps.audit.outputs.shards }}\n", source)
        self.assertIn('          echo "shards=$(bash scripts/ci-workspace-tests.sh shards)" >> "$GITHUB_OUTPUT"\n', source)
        # The Linux leg's entry, which keeps workspace crates, is named after every profile override;
        # the macOS and Windows legs' dependency-only entries after the settings that reach a
        # dependency (test_profile_overrides_name_only_workspace_members).
        self.assertIn("cache-version: &cache-version v2-${{ needs.platforms.outputs.profile }}\n", source)
        self.assertIn("      cache-version: &platforms-cache-version v2-${{ needs.platforms.outputs.deps-profile }}\n", source)
        self.assertIn("      cache-version: *platforms-cache-version\n", source)
        self.assertIn("      deps-profile: ${{ steps.audit.outputs.deps-profile }}\n", source)
        self.assertNotIn("      cache-version: *cache-version\n", source)
        # Only the Linux leg keeps workspace crates; the cache budget has no room for the others.
        # The size limit keeps that entry small enough for the others to stay.
        linux = source[source.index("\n  native:\n"):source.index("\n  native-windows:\n")]
        self.assertRegex(linux, r"\n      cache-max-size: [\"']?[1-9]\d*[\"']?\n")
        self.assertEqual(source.count("cache-workspace-crates: true"), 1)
        self.assertIn("  msrv:", source)
        self.assertIn("  wasm:", source)
        self.assertIn("python3 scripts/test-workspace-tests.py", block(source, "lint-command"))
        # The job that deletes the replaced entry needs the token, which no job that builds may get.
        self.assertIn("    permissions:\n      contents: read\n      actions: write\n    uses: ", linux)
        self.assertIn("      cache-replace: true\n", linux)
        self.assertEqual(source.count("actions: write\n"), 2)

    def test_the_nightly_run_restores_the_entry_of_the_linux_leg_and_saves_none(self):
        source, nightly = WORKFLOW.read_text(), NIGHTLY.read_text()
        linux = source[source.index("\n  native:\n"):source.index("\n  native-windows:\n")]
        full = nightly[nightly.index("\n  full:\n"):]
        # What names the entry, and what a build has to share with it so that Cargo finds its crates fresh.
        for key in ("os", "cache-workspace-crates", "dev-strip", "tools", "packages", "craft-fonts-ref", "linux-env"):
            with self.subTest(key):
                values = [re.findall(rf"^      {key}: (?:&[\w-]+ )?(.+)$", job, re.M) for job in (linux, full)]
                self.assertEqual(len(values[0]), 1)
                self.assertEqual(*values)
        # An input that names the entry or changes the build, and that neither passes.
        for key in ("cache-name", "toolchain", "targets", "dev-debug", "dev-codegen-units"):
            self.assertNotRegex(linux + full, rf"(?m)^      {key}:")
        # Both hash the profile overrides with the same command, in an assignment, so that a failure stops the step.
        command = ('          profile=$(bash scripts/ci-workspace-tests.sh profile)\n'
                   '          echo "profile=$profile" >> "$GITHUB_OUTPUT"\n')
        self.assertIn(command, source)
        self.assertIn(command, nightly)
        # The hash reaches the gate, and without it the full tests do not start.
        self.assertIn("    outputs:\n      profile: ${{ steps.profile.outputs.profile }}\n", nightly)
        self.assertIn("        id: profile\n        run: |\n" + command, nightly)
        self.assertIn("\n    needs: [seed, profile]\n    uses: ", full)
        self.assertIn("      cache-version: v2-${{ needs.profile.outputs.profile }}\n", full)
        self.assertIn("\ncache-mode: read\n", nightly)
        self.assertIn("command: bash scripts/ci-workspace-tests.sh full\n", full)

    def test_profile_hashes_the_profile_overrides(self):
        names = ("cargo-dev.toml", "cargo-ci.toml")
        text = b"".join((ROOT / ".config" / name).read_bytes() for name in names)
        result, _ = step("profile")
        self.assertEqual((result.returncode, result.stdout), (0, hashlib.sha256(text).hexdigest()[:12] + "\n"), result.stderr)
        # Without one of the files there is no name.
        for present in names:
            with self.subTest(present=present), tempfile.TemporaryDirectory() as directory:
                config = Path(directory) / ".config"
                config.mkdir()
                (config / present).write_bytes((ROOT / ".config" / present).read_bytes())
                result = subprocess.run(["bash", str(SCRIPT), "profile"], cwd=directory, capture_output=True, check=False)
                self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
