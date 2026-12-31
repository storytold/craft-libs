#!/usr/bin/env python3
"""Writes the manifest of `ci-root`, the package that turns on the features of a build of the whole workspace.

    gen-ci-root.py           writes crates/ci-root/Cargo.toml
    gen-ci-root.py --check   fails when that file is not what the workspace's manifests give

Cargo turns on the features that the selected packages ask for, so `cargo test -p <crate>` builds the shared crates with
other features than `cargo test --workspace` and compiles them again. With `ci-root` and `--all-features` beside the
crate, the features are those of the workspace. The manifest has an optional dependency for:

- each member with a library, with all of its features,
- each dev-dependency that is not a member, with the features its users ask for,
- each row of HAND.

Run it after a change to the features, the dev-dependencies or the list of the members. It reads the manifests through
`cargo metadata --no-deps`, without the network.
"""
import argparse
import difflib
import json
import re
import subprocess
import sys
import urllib.parse
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAME = "ci-root"
MANIFEST = f"crates/{NAME}/Cargo.toml"
SYN = ["extra-traits", "fold", "full", "visit", "visit-mut"]
# (section, package, version, features): the features that only a dependency of a dev-dependency turns on. Nothing in the
# members' manifests names them. The group job of .github/workflows/library-stage.yml names the crates that it compiles
# again when a row is missing. Cargo resolves the features of build scripts and proc macros apart, hence the second part,
# whose rows each have a line in crates/ci-root/build.rs.
HAND = [
    ("dependencies", "serde_core", "1", ["alloc", "rc", "result"]),
    ("dependencies", "syn", "2", SYN),
    ("build-dependencies", "fastrand", "2", []),
    ("build-dependencies", "serde", "1", ["alloc", "derive", "rc"]),
    ("build-dependencies", "serde_core", "1", ["alloc", "rc", "result"]),
    ("build-dependencies", "syn", "2", SYN),
]
HEAD = f"""\
# Written by scripts/gen-ci-root.py. Do not edit: change the script and run it again.
[package]
name = "{NAME}"
version.workspace = true
edition.workspace = true
license.workspace = true
repository.workspace = true
rust-version.workspace = true
publish = false
description = "A CI tool: selected beside other packages with --all-features, it turns on the features a build of the whole workspace has"
autobins = false
autotests = false
autoexamples = false
autobenches = false

# An example and not a program, so that every command names it: `--example {NAME}`. Without it in the command, Cargo
# compiles the dependencies with other link-time optimization settings than the job that built the libraries.
[[example]]
name = "{NAME}"
path = "src/main.rs"

[lints]
workspace = true
"""


def compatible(requirement):
    """The part of a version requirement that decides which other requirements get the same build: its numbers up to the
    first that is not 0, such as `1`, `0.8` or `0.0.29`."""
    numbers = re.match(r"\D*([\d.]*)", requirement)[1].split(".")
    end = next((at for at, number in enumerate(numbers, 1) if number.strip("0")), len(numbers))
    return ".".join(numbers[:end])


def source_of(dependency, root):
    """The keys of a manifest that say where Cargo finds `dependency`, which is not a member."""
    if path := dependency.get("path"):
        return f"path = {json.dumps('../../' + Path(path).relative_to(root).as_posix())}"
    source = dependency["source"]
    if source.startswith("git+"):
        url = urllib.parse.urlsplit(source.removeprefix("git+"))
        keys = {"git": url._replace(query="", fragment="").geturl(), **dict(urllib.parse.parse_qsl(url.query))}
        return ", ".join(f"{key} = {json.dumps(value)}" for key, value in keys.items())
    if source != "registry+https://github.com/rust-lang/crates.io-index":
        raise SystemExit(f"::error::{dependency['name']} comes from {source}, which scripts/gen-ci-root.py does not know")
    # Without the rest of `^1.18` or `=1.1.8`, an update of the dependency does not change this file. Cargo.lock has the
    # version. Any other requirement, such as a range or a prerelease, stays as it is.
    requirement = dependency["req"]
    plain = re.fullmatch(r"[=^]?\d+(\.\d+)*", requirement)
    return f"version = {json.dumps(compatible(requirement) if plain else requirement)}"


class Rows:
    """The dependencies of each section. Rows for one build of a crate are merged into one."""

    def __init__(self):
        self.sections = {}

    def add(self, section, key, package, source, features, default=True):
        """`package` is None for a dependency whose key is its name."""
        row = self.sections.setdefault(section, {}).setdefault(
            key, {"package": package, "source": source, "features": set(), "default": False})
        if row["package"] == package and row["source"].startswith("version = ") and source.startswith("version = "):
            # `0.18` and `0.18.*` resolve to one version, that of Cargo.lock.
            row["source"] = min(row["source"], source, key=lambda text: (len(text), text))
        elif (row["package"], row["source"]) != (package, source):
            raise SystemExit(f"::error::{key} stands for two dependencies: {row['source']} and {source}")
        row["features"] |= set(features)
        row["default"] |= default

    def add_outside(self, section, package, version, source, features, default=True):
        """Adds a dependency that is not a member. Its key is the package and the version, as in `x-png-0-18`."""
        key = f"x-{package.lower()}-{version}".replace("_", "-").replace(".", "-").rstrip("-")
        self.add(section, key, package, source, features, default)

    def text(self):
        """The sections as TOML, those of every system first."""
        lines = []
        for section in sorted(self.sections, key=lambda name: (name.startswith("target."), name != "dependencies", name)):
            lines += ["", f"[{section}]"]
            for key, row in sorted(self.sections[section].items()):
                package = f"package = {json.dumps(row['package'])}, " if row["package"] else ""
                default = "" if row["default"] else ", default-features = false"
                features = f", features = {json.dumps(sorted(row['features']))}" if row["features"] else ""
                lines.append(f"{key} = {{ {package}{row['source']}{default}{features}, optional = true }}")
        return "\n".join(lines) + "\n"


def manifest(metadata):
    """The text of the manifest, from `cargo metadata --no-deps`."""
    root = Path(metadata["workspace_root"])
    members = sorted((package for package in metadata["packages"]
                      if package["id"] in metadata["workspace_members"] and package["name"] != NAME),
                     key=lambda package: package["name"])
    folders = {Path(package["manifest_path"]).parent for package in members}
    rows = Rows()
    for package in members:
        if any(kind in ("lib", "rlib", "proc-macro") for target in package["targets"] for kind in target["kind"]):
            folder = Path(package["manifest_path"]).parent.relative_to(root / "crates").as_posix()
            rows.add("dependencies", package["name"], None, f"path = {json.dumps('../' + folder)}", package["features"])
        for dependency in package["dependencies"]:
            if dependency["kind"] != "dev" or dependency.get("path") and Path(dependency["path"]) in folders:
                continue
            section = f"target.{json.dumps(dependency['target'])}.dependencies" if dependency["target"] else "dependencies"
            rows.add_outside(section, dependency["name"], compatible(dependency["req"]), source_of(dependency, root),
                             dependency["features"], dependency["uses_default_features"])
    for section, name, version, features in HAND:
        rows.add_outside(section, name, version, f"version = {json.dumps(version)}", features)
    return HEAD + rows.text()


def read_metadata(root):
    """The manifests of the members as Cargo reads them. Cargo resolves no dependency for it."""
    return json.loads(subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=root, check=True,
                                     stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, encoding="utf-8").stdout)


def differences(have, want):
    """The lines that `have` lacks, with a `+`, and those it has too many, with a `-`."""
    return [line for line in difflib.ndiff(have.splitlines(), want.splitlines()) if line.startswith(("+ ", "- "))]


def main(arguments=None, root=ROOT):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="write nothing, and fail when the file is out of date")
    check = parser.parse_args(arguments).check
    path = root / MANIFEST
    want = manifest(read_metadata(root))
    if not check:
        path.write_text(want, encoding="utf-8", newline="\n")
        return 0
    have = path.read_text(encoding="utf-8")
    if have == want:
        return 0
    print(f"::error file={MANIFEST}::{MANIFEST} is out of date: run python3 scripts/gen-ci-root.py and commit the result")
    print("\n".join(differences(have, want)))
    return 1


if __name__ == "__main__":
    sys.exit(main())
