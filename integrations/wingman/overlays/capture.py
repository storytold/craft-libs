"""Maintainer-only reconstruction check. Normal builds do not need old feature commits."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parent
INDEX = ROOT / "apps.json"
EDITORS = ROOT.parent / "editors"

# Already consumed directly from their shared owning directories; don't
# project the old copies of these files alongside an editor.
ASSETS = {
    ("gridcraft", "assets/wingman/artcraft-ai.ico"): ROOT.parent / "all/source/assets/artcraft-ai.ico",
    ("soundcraft", "examples/muz/windowlight.muz"): EDITORS / "soundcraft/examples/windowlight.muz",
    ("soundcraft", "docs/muz-profile.md"): EDITORS / "soundcraft/docs/muz-profile.md",
}

# Ordinary documentation and historical per-host copies of the shared crate's
# licence/artwork are not compile inputs. Fail on unknown paths: a new build
# input outside apps/crates/xtask must be reviewed, never silently dropped.
DOCUMENTS = {
    "ASSETS.md", "ATTRIBUTION.md", "ATTRIBUTION.toml", "LICENSES.toml",
    "NOTICE", "README.md", "docs/control-protocol.md", "docs/file-format-parity.md",
    "docs/gaps.md", "docs/hardware-parity.md", "docs/ui-parity.md",
    "docs/wingman-commands.md", "docs/wingman-parity.md", "docs/wingman.md",
}
LEGACY_VENDOR = {"vendor/craft-wingman/" + name for name in (
    "LICENSE-APACHE", "LICENSE-MIT", "LICENSE-MIT-GridCraft", "NOTICE",
    "artcraft-ai-256.png", "artcraft-ai-256.png.attribution",
)}


def native(app, path):
    if (app, path) in ASSETS or Path(path).name in {"Cargo.toml", "Cargo.lock"} or (app == "pdfcraft" and path == "deny.toml"):
        return False
    if path.startswith(("apps/", "crates/", "xtask/")):
        return True
    if app == "gridcraft":
        if path == "assets/wingman/artcraft-ai-256.png":
            return False  # the UI embeds the copy owned by integrations/wingman/all/runtime
    if path in DOCUMENTS or path in LEGACY_VENDOR:
        return False
    raise ValueError(f"{app}: classify new overlay input: {path}")


def git(repo, *args, data=None, env=None):
    return subprocess.run(
        ["git", "-C", str(repo), *args], input=data, stdout=subprocess.PIPE,
        check=True, env=env,
    ).stdout


def nulpaths(data):
    return [p.decode("utf-8") for p in data.split(b"\0") if p]


def verify(repo, base, feature, payload, paths):
    # Use a private index AND object directory. No checkout, staged file, Git
    # object, ref or configuration in a historical source repository is changed.
    objects = git(repo, "rev-parse", "--path-format=absolute", "--git-path", "objects").decode().strip()
    with tempfile.TemporaryDirectory(prefix="wingman-check-") as directory:
        temp = Path(directory)
        (temp / "objects").mkdir()
        env = {**os.environ, "GIT_INDEX_FILE": str(temp / "index"),
               "GIT_OBJECT_DIRECTORY": str(temp / "objects"), "GIT_ALTERNATE_OBJECT_DIRECTORIES": objects}
        git(repo, "read-tree", base, env=env)
        git(repo, "apply", "--cached", "--whitespace=nowarn", "-", data=payload, env=env)
        git(repo, "diff", "--cached", "--quiet", "--no-ext-diff", feature, "--", *paths, env=env)
        changed = nulpaths(git(repo, "diff", "--cached", "--name-only", "--no-renames", "-z", base, env=env))
        if set(changed) != set(paths):
            raise ValueError(f"{repo.name}: native patch added or omitted an input")


def run(apps_dir, write):
    metadata = json.loads(INDEX.read_text(encoding="utf-8"))
    for app, record in metadata["apps"].items():
        repo = apps_dir / app
        base, feature = record["base"], record["feature"]
        git(repo, "merge-base", "--is-ancestor", base, feature)
        changed = nulpaths(git(repo, "diff", "--name-only", "--no-renames", "-z", base, feature))
        paths = [p for p in changed if native(app, p)]
        if not paths:
            raise ValueError(f"{app}: unexpectedly empty native patch")
        dest = EDITORS / app / "native.patch"
        if write:
            payload = git(repo, "-c", "core.quotePath=true", "diff", "--no-ext-diff", "--no-textconv",
                          "--diff-algorithm=myers", "--no-indent-heuristic", "--no-renames", "--binary",
                          "--full-index", "--unified=3", "--no-color", "--src-prefix=a/", "--dst-prefix=b/",
                          base, feature, "--", *paths)
        else:
            payload = dest.read_bytes()
        digest = hashlib.sha256(payload).hexdigest()
        if not write and digest != record["sha256"]:
            raise ValueError(f"{app}: digest mismatch: {dest}")
        verify(repo, base, feature, payload, paths)
        for (owner, original), asset in ASSETS.items():
            if app == owner and git(repo, "cat-file", "blob", f"{feature}:{original}") != asset.read_bytes():
                raise ValueError(f"{app}: shared asset differs from capture: {asset}")
        if write:
            dest.write_bytes(payload)
            metadata["apps"][app] = {"base": base, "feature": feature, "sha256": digest}
        print(f"{app}: verified {len(paths)} native paths")
    if write:
        INDEX.write_bytes((json.dumps({"schema": 2, "apps": metadata["apps"]}, indent=2) + "\n").encode())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("apps_dir", type=Path, help="directory containing the eight historical app repositories")
    parser.add_argument("--write", action="store_true", help="regenerate patch files and their digests")
    args = parser.parse_args()
    run(args.apps_dir.resolve(), args.write)
