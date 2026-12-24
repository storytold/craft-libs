"""Collect optional release-note fragments into an explicitly selected dated entry."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import tempfile

CATEGORIES = ("breaking", "added", "changed", "fixed", "docs")
ID = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*")
MARKER = re.compile(r"^<!-- fragment: ([a-z0-9-]+) ([0-9a-f]{64}) -->$", re.M)


def fragment(path):
    ident = path.stem
    if not ID.fullmatch(ident):
        raise ValueError(f"{path}: use a unique lowercase kebab-case ID")
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"{path}: expected a regular file")
    text = path.read_text(encoding="utf-8").strip()
    header, sep, body = text.partition("\n\n")
    fields = {}
    for line in header.splitlines():
        key, colon, value = line.partition(": ")
        if not colon or key in fields or not value.strip():
            raise ValueError(f"{path}: malformed or repeated metadata")
        fields[key] = value.strip()
    required = {"Category", "Area", "Summary", "Link", "Credit"}
    if not required <= fields.keys() or fields.keys() - required - {"Migration"}:
        raise ValueError(f"{path}: missing or unknown metadata")
    if fields["Category"] not in CATEGORIES:
        raise ValueError(f"{path}: unknown category")
    if not re.fullmatch(r"https://[^\s<>]+", fields["Link"]):
        raise ValueError(f"{path}: expected an HTTPS source link")
    if fields["Category"] == "breaking" and "Migration" not in fields:
        raise ValueError(f"{path}: breaking changes require Migration")
    if "<!-- fragment:" in text or re.search(r"^#{1,2}(?:\s|$)", body, re.M):
        raise ValueError(f"{path}: fragment markers and release headings are reserved")
    digest = hashlib.sha256(text.encode()).hexdigest()
    block = (
        f"<!-- fragment: {ident} {digest} -->\n"
        f"### {fields['Area']}: {fields['Summary']}\n\n"
        f"- Category: {fields['Category']}. [Source]({fields['Link']}). "
        f"Credit: {fields['Credit']}.\n"
    )
    if sep and body.strip():
        block += "\n" + body.strip() + "\n"
    if "Migration" in fields:
        block += "\n**Migration:** " + fields["Migration"] + "\n"
    return (CATEGORIES.index(fields["Category"]), fields["Area"], ident, digest, block, path)


def collect(root, release, apply):
    if not re.fullmatch(r"v\d+\.\d+\.\d+ — \d{4}-\d{2}-\d{2}", release):
        raise ValueError("select a dated release heading, not Unreleased")
    changelog = root / "CHANGELOG.md"
    original = changelog.read_bytes().decode("utf-8")
    # Preserve the source bytes, including its newline convention.
    newline = "\r\n" if "\r\n" in original else "\n"
    headings = list(re.finditer(r"^## (.+?)(?:\r)?$", original, re.M))
    selected = [i for i, h in enumerate(headings) if h[1] == release]
    if len(selected) != 1:
        raise ValueError("expected exactly one existing dated release heading")
    i = selected[0]
    start = headings[i].end()
    end = headings[i + 1].start() if i + 1 < len(headings) else len(original)
    known = {}
    for match in MARKER.finditer(original.replace("\r\n", "\n")):
        if match[1] in known:
            raise ValueError(f"duplicate collected ID: {match[1]}")
        known[match[1]] = match[2]
    selected_section = original[start:end].replace("\r\n", "\n")
    here = dict(MARKER.findall(selected_section))
    notes = sorted(fragment(p) for p in (root / "changes").glob("*.md") if p.name != "README.md")
    ids = set()
    blocks = []
    for _, _, ident, digest, block, _ in notes:
        if ident in ids:
            raise ValueError(f"duplicate fragment ID: {ident}")
        ids.add(ident)
        if ident in known:
            # A retry after writing the changelog but before consuming inputs.
            if here.get(ident) != digest or block not in selected_section:
                raise ValueError(f"ID {ident} already collected with different content or release")
        else:
            blocks.append(block)
    if not apply:
        print("\n".join(blocks), end="")
        print(f"\n{len(notes)} fragment(s), {len(blocks)} new; no files changed.")
        return
    if blocks:
        insertion = newline.join("\n".join(blocks).split("\n")) + newline
        prefix = original[:end]
        # Insert at the section boundary without rewriting any old bytes.
        if not prefix.endswith(newline):
            insertion = newline + insertion
        if not prefix.endswith(newline * 2):
            insertion = newline + insertion
        updated = prefix + insertion + original[end:]
        with tempfile.NamedTemporaryFile(dir=root, delete=False) as temp:
            temp.write(updated.encode("utf-8"))
            temp_name = Path(temp.name)
        try:
            temp_name.chmod(changelog.stat().st_mode)
            os.replace(temp_name, changelog)
        finally:
            temp_name.unlink(missing_ok=True)
    # Never consume a fragment before its note is safely in the changelog.
    for *_, path in notes:
        path.unlink()
    print(f"Collected {len(notes)} fragment(s) into {release}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", required=True, help="Existing dated heading without '## '")
    parser.add_argument("--apply", action="store_true", help="Write changelog and consume fragments")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    try:
        collect(args.root, args.release, args.apply)
    except (OSError, UnicodeError, ValueError) as error:
        parser.exit(1, f"changelog: {error}\n")


if __name__ == "__main__":
    main()
