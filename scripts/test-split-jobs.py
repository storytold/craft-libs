#!/usr/bin/env python3
"""Check that the jobs which share the work of one script or one command together do all of it.

- pdf.yml runs every part of scripts/test-pdf-backends.sh in one job, and the script builds hayro-syntax without `std`
  and has Clippy compare the standard library functions it uses with its `rust-version`.
- docs.yml has a job for every part of scripts/ci-docs-part.sh, which documents each crate in one part.
"""
import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PDF = ROOT / "scripts/test-pdf-backends.sh"
DOCS = ROOT / "scripts/ci-docs-part.sh"
# A cargo that prints its arguments and names the package of the manifest when it is asked for the metadata.
CARGO = """#!/bin/sh
if [ "$1" != metadata ]; then echo "$@"; exit; fi
while [ "$1" != --manifest-path ]; do shift; done
name=$(basename "$(dirname "$2")")
echo "{\\"packages\\": [{\\"name\\": \\"$name\\", \\"source\\": null, \\"manifest_path\\": \\"$2\\"}]}"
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
