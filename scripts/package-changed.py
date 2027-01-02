#!/usr/bin/env python3
"""Say whether a commit changes what `cargo test -p PACKAGE --locked` builds, compared with BASE.

    python scripts/package-changed.py craft-crw HEAD^1 [PATH ...]

These count as a change:
- an entry of Cargo.lock for the package or for a package that it depends on, directly or through others
- a file in the folder of one of these packages that is in this repository
- a file in a folder with an unreadable Cargo.toml, since it could belong to one of these packages
- a setting of the root Cargo.toml, except the members, excluded paths and dependency lines of other packages
- a file under `.cargo`, the toolchain file, this script, or a PATH

Cargo.lock also lists optional dependencies and those of other systems, so the answer can be yes for a package whose build
stays the same. It is also yes when BASE cannot be read or when no readable manifest names a local package from the lockfile.
In a workflow the step gets the output `changed`, `true` or `false`, and the job summary gets the reasons.
"""

import argparse
from fnmatch import fnmatchcase
import os
from pathlib import Path
import posixpath
import subprocess
import tomllib

ALWAYS = [".cargo", "rust-toolchain", "rust-toolchain.toml", "scripts/package-changed.py"]
# The most reasons that are printed.
SHOWN = 20


def git(root, *arguments, allowed=(0,)):
    result = subprocess.run(["git", "-C", str(root), *arguments], capture_output=True, check=False)
    if result.returncode not in allowed:
        raise OSError(f"git {arguments[0]} failed: {result.stderr.decode(errors='replace').strip()}")
    return result.stdout.decode("utf-8")


def toml_at(root, commit, path):
    return tomllib.loads(git(root, "show", f"{commit}:{path}"))


def closure(lock, package):
    """The Cargo.lock entries that `package` needs, itself included: {(name, version, source): (checksum, dependencies)}."""
    by_name = {}
    for entry in lock.get("package", []):
        by_name.setdefault(entry["name"], []).append(entry)

    def key(entry):
        return entry["name"], entry["version"], entry.get("source", "")

    def named(text):
        # "name", "name version" or "name version (source)": as much as tells it from the other entries.
        name, version, source = (text.split(" ", 2) + ["", ""])[:3]
        return [entry for entry in by_name.get(name, [])
                if version in ("", entry["version"]) and source in ("", f"({entry.get('source', '')})")]

    found, waiting = {}, named(package)
    while waiting:
        entry = waiting.pop()
        if key(entry) not in found:
            needs = [other for text in entry.get("dependencies", []) for other in named(text)]
            found[key(entry)] = entry.get("checksum"), sorted(map(key, needs))
            waiting += needs
    return found


def settings(manifest, names, local):
    """The root manifest without the dependency lines for packages that are not in `names`, and without the members and
    excluded paths that match none of the folders `local`."""
    def needed(table):
        return {key: value for key, value in table.items()
                if (value.get("package", key) if isinstance(value, dict) else key) in names}

    def matches(entry):
        entry = posixpath.normpath(entry)
        return any(fnmatchcase(folder, entry) or folder.startswith(f"{entry}/") for folder in local)

    workspace = dict(manifest.get("workspace", {}))
    for key in ("members", "default-members", "exclude"):
        workspace[key] = [entry for entry in workspace.get(key, []) if matches(entry)]
    workspace["dependencies"] = needed(workspace.get("dependencies", {}))
    patch = {source: needed(table) for source, table in manifest.get("patch", {}).items()}
    return {**manifest, "workspace": workspace, "patch": {source: table for source, table in patch.items() if table}}


def folders(root, commit, names):
    """{folder: name} for matching manifests, with None for folders whose manifest could not be parsed."""
    manifests = {}
    # Every line of every manifest, each after the name of its file and a NUL, whatever the user's git configuration says.
    lines = git(root, "grep", "-z", "--no-line-number", "--no-column", "--no-color", "-e", "", commit,
                "--", "Cargo.toml", "*/Cargo.toml", allowed=(0, 1))
    for line in lines.split("\n"):
        path, _, text = line.partition("\0")
        manifests.setdefault(path.removeprefix(f"{commit}:"), []).append(f"{text}\n")
    found = {}
    for path, text in manifests.items():
        folder = posixpath.dirname(path) or "."
        try:
            name = tomllib.loads("".join(text)).get("package", {}).get("name")
        except ValueError:
            # A readable manifest of the same name may belong to an unrelated fixture.
            found[folder] = None
            continue
        if name in names:
            found[folder] = name
    return found


def changes(root, package, base, paths, head="HEAD"):
    """The reasons why `head` can build `package` in another way than `base`, as lines of text."""
    try:
        old_lock, old_manifest = (toml_at(root, base, path) for path in ("Cargo.lock", "Cargo.toml"))
    except (OSError, ValueError) as error:
        return [f"{base} cannot be read: {error}"]
    new = closure(toml_at(root, head, "Cargo.lock"), package)
    if not new:
        raise ValueError(f"Cargo.lock has no package {package}")
    old = closure(old_lock, package)
    names = {name for name, _, _ in new.keys() | old.keys()}
    reasons = [f"Cargo.lock: {name} {version}" for name, version, source in sorted(new.keys() | old.keys())
               if new.get((name, version, source)) != old.get((name, version, source))]
    unpublished = {name for name, _, source in new.keys() | old.keys() if not source}
    local = set()
    for commit, entries in ((head, new), (base, old)):
        found = folders(root, commit, unpublished)
        local |= found.keys()
        reasons += [f"{commit} has no readable Cargo.toml of {name}"
                    for name in sorted({name for name, _, source in entries if not source} - set(found.values()))]
    if settings(toml_at(root, head, "Cargo.toml"), names, local) != settings(old_manifest, names, local):
        reasons.append("Cargo.toml: a setting that reaches the package")
    watched = {*ALWAYS, *paths, *local}
    changed = git(root, "diff", "--name-only", "--no-renames", "-z", base, head, "--",
                  *(f":(literal){path}" for path in sorted(watched)))
    return reasons + [path for path in changed.split("\0") if path]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("package")
    parser.add_argument("base")
    parser.add_argument("paths", nargs="*")
    args = parser.parse_args()
    reasons = changes(Path(__file__).resolve().parent.parent, args.package, args.base, args.paths)
    if reasons:
        more = [f"- and {len(reasons) - SHOWN} more"] if len(reasons) > SHOWN else []
        text = "\n".join([f"This change can reach {args.package}:", "", *(f"- {reason}" for reason in reasons[:SHOWN]), *more])
    else:
        text = f"{args.package} and everything it depends on are the same as on the base branch, so its check does not run again."
    print(text)
    for variable, line in (("GITHUB_OUTPUT", f"changed={'true' if reasons else 'false'}"), ("GITHUB_STEP_SUMMARY", text)):
        if path := os.environ.get(variable):
            with open(path, "a", encoding="utf-8") as file:
                file.write(f"{line}\n")


if __name__ == "__main__":
    main()
