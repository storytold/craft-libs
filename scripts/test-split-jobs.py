#!/usr/bin/env python3
"""Check that the jobs which share the work of one script or one command together do all of it.

- pdf.yml runs every part of scripts/test-pdf-backends.sh in one job, and the script builds hayro-syntax without `std`
  and has Clippy compare the standard library functions it uses with its `rust-version`. The workflow starts for a change
  in each vendored crate that craft-pdf builds from.
- docs.yml has a job for every part of scripts/ci-docs-part.sh, which documents each crate in one part.
"""
import json
import os
import re
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PDF = ROOT / "scripts/test-pdf-backends.sh"
DOCS = ROOT / "scripts/ci-docs-part.sh"
# A cargo that prints its arguments. When it is asked for the metadata, it names the package of the manifest, and for usvg
# also the copies of kurbo and skrifa.
CARGO = """#!/bin/sh
if [ "$1" != metadata ]; then echo "$@"; exit; fi
while [ "$1" != --manifest-path ]; do shift; done
set -- "$2"
copies=${1%/vendor/usvg/Cargo.toml}
if [ "$copies" != "$1" ]; then set -- "$1" "$copies/kurbo/Cargo.toml" "$copies/skrifa/Cargo.toml"; fi
separator=
printf '{"packages": ['
for manifest; do
  name=$(basename "$(dirname "$manifest")")
  printf '%s{"name": "%s", "source": null, "manifest_path": "%s"}' "$separator" "$name" "$manifest"
  separator=,
done
echo ']}'
"""


def workflow(name):
    """The text of a workflow."""
    return (ROOT / ".github/workflows" / name).read_text(encoding="utf-8")


def matrix(name, key):
    """The values of a one-line list in the only matrix of a workflow, which has no other keys."""
    keys = re.findall(r"^      matrix:.*\n((?:(?:        .*)?\n)*)", workflow(name), re.M)
    lists = re.findall(rf"^        {key}: \[(.*)\]$", "".join(keys), re.M)
    if len(keys) != 1 or len(lists) != 1 or len(re.findall(r"^        [^ #]", keys[0], re.M)) != 1:
        raise ValueError(f"{name}: a job's matrix needs one line `{key}: [..]` and nothing else, such as `exclude`")
    return [value.strip() for value in lists[0].split(",")]


def conditions(name):
    """The conditions of the jobs and steps of a workflow."""
    return re.findall(r"^ +(?:- )?if: *(.*)$", workflow(name), re.M)


def manifest(folder):
    """The manifest of a crate, or of the workspace for an empty folder."""
    return tomllib.loads((ROOT / folder / "Cargo.toml").read_text(encoding="utf-8"))


def switched_on(table, wanted):
    """What the features `wanted` of a manifest switch on: the names of optional dependencies, and the features they ask
    of each dependency."""
    features, names, asked = table.get("features", {}), set(), {}
    seen, left = set(), list(wanted)
    while left:
        item = left.pop()
        if item in seen:
            continue
        seen.add(item)
        name, slash, feature = item.partition("/")
        if slash:
            asked.setdefault(name.removesuffix("?"), set()).add(feature)
            if not name.endswith("?"):
                names.add(name)
        elif item in features:
            left += features[item]
        else:
            names.add(item.removeprefix("dep:"))
    return names, asked


def built_from(crate):
    """The folders of this repository that `crate` builds from with all its features, on any target. Dev-dependencies and
    what a crate from crates.io depends on are left out."""
    root = manifest("")
    patches = {name: entry["path"] for name, entry in root["patch"]["crates-io"].items() if "path" in entry}
    shared = root["workspace"]["dependencies"]
    wanted, left = {crate: set(manifest(crate)["features"])}, [crate]
    while left:
        folder = left.pop()
        table = manifest(folder)
        names, asked = switched_on(table, wanted[folder])
        for entries in [table, *table.get("target", {}).values()]:
            for name, entry in entries.get("dependencies", {}).items():
                entry = entry if isinstance(entry, dict) else {}
                if entry.get("optional") and name not in names:
                    continue
                base, features = folder, {*entry.get("features", []), *asked.get(name, [])}
                default = entry.get("default-features", True)
                if entry.get("workspace"):
                    default = entry.get("default-features", False)
                    base, entry = "", shared[name] if isinstance(shared[name], dict) else {}
                    features.update(entry.get("features", []))
                    default = default or entry.get("default-features", True)
                if default:
                    features.add("default")
                if "path" in entry:
                    to = os.path.relpath(ROOT / base / entry["path"], ROOT).replace(os.sep, "/")
                else:
                    to = patches.get(entry.get("package", name))
                if to and (to not in wanted or not features <= wanted[to]):
                    wanted.setdefault(to, set()).update(features)
                    left.append(to)
    return set(wanted)


def matches(path, patterns):
    """Whether a path filter with these patterns takes a change of the file `path`, or of every file in the folder
    `path`. In a filter, `*` stands for a part of one name and a last `/**` for everything in a folder."""
    if (ROOT / path).is_file() and path in patterns:
        return True
    folders = [pattern.removesuffix("/**") for pattern in patterns if pattern.endswith("/**")]
    names = "|".join(re.escape(folder).replace(r"\*", "[^/]*") for folder in folders)
    return re.match(rf"(?:{names})(?:/|$)", path) is not None


class SplitJobs(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        self.env = {**os.environ, "PATH": f"{self.folder}{os.pathsep}{os.environ['PATH']}", "TMPDIR": str(self.folder)}

    def program(self, name, text):
        """Put a program in front of the ones on the path."""
        path = self.folder / name
        path.write_text(text, encoding="utf-8")
        path.chmod(0o755)

    def pdf(self, *parts):
        """The commands that the PDF script gives to cargo for these parts."""
        run = subprocess.run(["bash", PDF, *parts], env=self.env, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        return re.sub(r"craft-pdf-backends\.\w+", "copy", run.stdout).splitlines()

    def test_the_pdf_jobs_run_every_command_of_the_script_once(self):
        self.program("cargo", CARGO)
        jobs = [self.pdf(*job.split()) for job in matrix("pdf.yml", "parts")]
        self.assertTrue(all(jobs), jobs)
        self.assertEqual(sorted(command for job in jobs for command in job), sorted(self.pdf()))

    def test_the_pdf_step_gives_the_parts_of_its_job_to_the_script(self):
        text = workflow("pdf.yml")
        self.assertIn('          read -ra parts <<<"$PARTS"\n          bash scripts/test-pdf-backends.sh "${parts[@]}"\n'
                      "        env:\n          PARTS: ${{ matrix.parts }}\n", text)
        self.assertEqual(conditions("pdf.yml"), [])

    def test_the_pdf_script_rejects_a_part_it_does_not_have(self):
        self.program("cargo", CARGO)
        for part in ("kurb", "hayro krilla", ""):
            with self.subTest(part):
                run = subprocess.run(["bash", PDF, "hayro", part], env=self.env, capture_output=True, text=True)
                self.assertEqual((run.returncode, run.stdout), (2, ""))
                self.assertIn(f'no part "{part}"', run.stderr)

    def test_hayro_syntax_is_built_without_std_and_compared_with_its_rust_version(self):
        self.program("cargo", CARGO)
        # The path in a patch can have spaces.
        commands = [re.sub(r' --config patch\.crates-io\.[\w-]+\.path="[^"]*"', "", command) for command in self.pdf("hayro")]
        manifest = f"--manifest-path {self.folder}/copy/hayro-syntax/Cargo.toml"
        without_std = f"{manifest} --no-default-features --features images"
        only_msrv = "-- -A warnings -D clippy::incompatible_msrv"
        checks = [f"build {without_std}",
                  f"clippy {without_std} {only_msrv}",
                  f"clippy {manifest} --no-default-features --features std {only_msrv}",
                  f"clippy {manifest} --all-features {only_msrv}"]
        self.assertEqual([command for command in commands if not command.startswith("test ")], checks)
        # Without this line Clippy has no version to compare with and reports nothing.
        self.assertRegex((ROOT / "vendor/hayro-syntax/Cargo.toml").read_text(encoding="utf-8"), r'(?m)^rust-version = "\d')
        # Each check that fails ends the script with its status.
        for number in range(len(checks)):
            with self.subTest(checks[number]):
                count = self.folder / "count"
                count.write_text("", encoding="utf-8")
                self.program("cargo", CARGO.replace('echo "$@"; exit;', 'echo "$1" >> "$COUNT"; '
                                                    '[ "$(wc -l < "$COUNT")" -ne "$FAIL_AT" ] || exit 101; exit;'))
                env = {**self.env, "COUNT": str(count), "FAIL_AT": str(number + 1)}
                run = subprocess.run(["bash", PDF, "hayro"], env=env, capture_output=True, text=True)
                self.assertEqual(run.returncode, 101, run.stderr)
                self.assertEqual(len(count.read_text(encoding="utf-8").splitlines()), number + 1)

    def test_the_pdf_workflow_starts_for_every_vendored_crate_of_craft_pdf(self):
        lists = [json.loads(value) for value in re.findall(r"^    paths: (\[.*\])$", workflow("pdf.yml"), re.M)]
        self.assertEqual(len(lists), 2)
        self.assertEqual(lists[0], lists[1], "a push and a pull request have the same paths")
        self.assertEqual([pattern for pattern in lists[0] if pattern.startswith("!")], [], "no pattern leaves files out")
        folders = built_from("crates/pdf")
        # craft-svg and the crates it parses SVG with, and a crate that only craft-pathops names.
        drawing = {"crates/svg", "vendor/krilla-svg", "vendor/usvg", "vendor/simplecss", "vendor/skrifa", "vendor/linesweeper"}
        self.assertLessEqual(drawing, folders)
        # craft-pdf does not switch on the JPEG XL decoder of craft-image-codecs.
        self.assertNotIn("vendor/jxl-oxide", folders)
        needed = drawing | {folder for folder in folders if folder.startswith("vendor/")}
        # The folders and files that the script names itself, such as a font that a test reads.
        named = set(re.findall(r'"\$root/((?:crates|vendor)/[\w./-]+)"', PDF.read_text(encoding="utf-8")))
        self.assertIn("crates/font-subset/tests/data/abel/Abel-Regular.ttf", named)
        self.assertEqual([path for path in sorted(needed | named) if not matches(path, lists[0])], [])

    def test_a_path_filter_takes_a_folder_only_with_everything_in_it(self):
        for pattern, taken in (("vendor/usvg/**", True), ("vendor/us*/**", True), ("vendor/**", True),
                               ("vendor/usvg/*", False), ("vendor/usvg/src/lib.rs", False), ("vendor/usvg/src/**", False),
                               ("vendor/usvg", False), ("vendor/us/**", False), ("*/**", True), ("v*g/**", False)):
            with self.subTest(pattern):
                self.assertEqual(matches("vendor/usvg", [pattern]), taken)
        self.assertTrue(matches("vendor/usvg/Cargo.toml", ["vendor/usvg/Cargo.toml"]))
        self.assertFalse(matches("vendor/usvg", []))

    def test_features_switch_on_dependencies_as_cargo_does(self):
        table = {"features": {"default": ["a"], "a": ["dep:one", "two/x", "three?/y", "b"], "b": ["a", "four"], "c": ["dep:five"]}}
        self.assertEqual(switched_on(table, {"default"}), ({"one", "two", "four"}, {"two": {"x"}, "three": {"y"}}))

    def test_the_pdf_script_tests_the_svg_parsers_and_compiles_the_32_bit_tests(self):
        self.program("cargo", CARGO)
        copy = f"{self.folder}/copy"
        simplecss = f"--manifest-path {copy}/vendor/simplecss/Cargo.toml --locked"
        usvg = f"--manifest-path {copy}/vendor/usvg/Cargo.toml"
        commands = [
            f"test {simplecss}",
            f"check {simplecss} --no-default-features",
            f"check {usvg} --locked --no-default-features",
            f'test {usvg} --config patch.crates-io.kurbo.path="{copy}/kurbo"'
            f' --config patch.crates-io.skrifa.path="{copy}/skrifa"']
        self.assertEqual(self.pdf("svg"), commands)
        # A part that is named twice starts from a new copy each time, with the lock file of the repository.
        changed = '''case "$3" in
  */vendor/usvg/Cargo.toml)
    lock=$(dirname "$3")/Cargo.lock
    for argument; do
      if [ "$argument" = --locked ]; then cat "$lock" >> "$LOCKS"; exit; fi
    done
    echo changed >> "$lock";;
esac'''
        self.program("cargo", CARGO.replace('then echo "$@";', f'then echo "$@"; {changed};'))
        locks = self.folder / "locks"
        self.env["LOCKS"] = str(locks)
        temp = self.folder / "usvg-tests"
        temp.mkdir()
        self.env["TMPDIR"] = str(temp)
        repeat_commands = [command.replace(copy, f"{temp}/copy") for command in commands]
        self.assertEqual(self.pdf("svg", "svg"), repeat_commands * 2)
        self.assertEqual(locks.read_text(encoding="utf-8"), (ROOT / "vendor/usvg/Cargo.lock").read_text(encoding="utf-8") * 2)
        self.env["TMPDIR"] = str(self.folder)
        self.assertEqual(self.pdf("hayro-32-bit"), [
            f"check --manifest-path {copy}/hayro-syntax/Cargo.toml --target wasm32-unknown-unknown --tests"
            f' --config patch.crates-io.hayro-syntax.path="{copy}/hayro-syntax"'])

    def test_the_docs_jobs_document_every_crate_once(self):
        text = workflow("docs.yml")
        count = int(re.search(r"^          DOCS_PARTS: (\d+)$", text, re.M)[1])
        self.assertEqual(matrix("docs.yml", "part"), [str(part + 1) for part in range(count)])
        self.assertIn(f"${{{{ matrix.part }}}}/{count})", text)
        # Every job passes its part to the workspace docs step. Part 1 also runs the other two cargo steps.
        self.assertIn("      - name: Docs (links and missing docs)\n"
                      "        run: cargo doc --workspace --no-deps --locked --keep-going\n"
                      "        env:\n"
                      "          RUSTDOC: ${{ github.workspace }}/scripts/ci-docs-part.sh\n"
                      "          DOCS_PART: ${{ matrix.part }}\n", text)
        self.assertIn("      - name: Facade as an app builds it\n"
                      "        if: matrix.part == 1\n"
                      "        run: cargo clippy -p craft ", text)
        self.assertRegex(text, r"      - name: Docs with all features\n"
                               r"        if: matrix\.part == 1\n"
                               r"        run: cargo doc .* --all-features ")
        self.assertEqual(conditions("docs.yml"), ["matrix.part == 1"] * 2)
        self.program("rustdoc", '#!/bin/sh\necho "$@"\n')
        crates = ["craft", "craft_doc", "craft_pdf", "craft_ui", "craft_ui_canvas", "craft_ui_contract"]
        ran = {part: [name for name in crates if self.docs(part, count, "--crate-name", name, "a b.rs") == (0, f"--crate-name {name} a b.rs\n")]
               for part in range(1, count + 1)}
        self.assertEqual(sorted(name for names in ran.values() for name in names), crates)
        self.assertTrue(all(ran.values()), ran)
        # cargo reads the version before it documents a crate.
        self.assertEqual(self.docs(1, count, "-vV"), (0, "-vV\n"))

    def docs(self, part, parts, *arguments):
        """The exit status and the output of the rustdoc script for one part."""
        env = {**self.env, "DOCS_PART": str(part), "DOCS_PARTS": str(parts)}
        run = subprocess.run([DOCS, *arguments], env=env, capture_output=True, text=True)
        return run.returncode, run.stdout

    def test_the_docs_script_rejects_a_part_that_does_not_exist(self):
        self.program("rustdoc", '#!/bin/sh\necho "$@"\n')
        for part, parts in ((0, 3), (4, 3), ("", 3), ("1+0", 3), ("one", 3), (1, ""), (1, 0),
                            (18446744073709551616, 3), (1, 18446744073709551616)):
            with self.subTest(part=part, parts=parts):
                self.assertEqual(self.docs(part, parts, "--crate-name", "craft"), (2, ""))


if __name__ == "__main__":
    unittest.main()
