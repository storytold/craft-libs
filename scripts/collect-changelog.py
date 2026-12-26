"""Collect optional release-note fragments into an explicitly selected dated entry."""
import argparse
from contextlib import contextmanager
import hashlib
import os
from pathlib import Path
import re
import tempfile

CATEGORIES = ("breaking", "added", "changed", "fixed", "docs")
ID = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*")
MARKER = re.compile(r"^<!-- fragment: ([a-z0-9-]+) ([0-9a-f]{64}) -->$")
FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
HEADING = re.compile(r"^ {0,3}##(?:[ \t]+(.*?))?[ \t]*$")
LINK = re.compile(r"\[[^\[\]<>\n\x60\\]+\]\(https://[^\s()<>\[\]\x60\\]+\)")
UNSAFE_CONTROL = re.compile(r"[\x00-\x08\x0b-\x1f\x7f-\x9f\u2028\u2029]")



def outside_fences(text, top_level_only=False):
    """Yield unfenced lines with their original character offsets."""
    fence = None
    offset = 0
    for line in text.splitlines(keepends=True):
        plain = line.rstrip("\r\n")
        match = FENCE.match(plain)
        indented = FENCE.match(plain.lstrip(" \t"))
        if (top_level_only and not fence and plain[:1] in (" ", "\t") and indented
                and not (indented[1][0] == chr(96) and chr(96) in indented[2])):
            raise ValueError("fragment fences must start at column one")
        if fence:
            if match and match[1][0] == fence[0] and len(match[1]) >= len(fence) and not match[2].strip(" \t"):
                fence = None
        elif match and not (match[1][0] == chr(96) and chr(96) in match[2]):
            fence = match[1]
        else:
            yield offset, plain
        offset += len(line)
    if fence:
        raise ValueError("unclosed Markdown fence")


def release_layout(text):
    """Scan canonical ATX release boundaries; refuse ambiguous HTML comments."""
    headings = []
    markers = []
    for offset, line in outside_fences(text):
        marker = MARKER.fullmatch(line)
        if marker:
            markers.append((offset, marker))
        elif "<!--" in line or "-->" in line:
            # Do not guess whether an apparent heading is inside a comment.
            raise ValueError("changelog contains unsupported HTML comments; review release boundaries")
        else:
            if re.fullmatch(r" {0,3}(?:=+|-+)\s*", line):
                raise ValueError("changelog contains a setext heading; use level-two ATX release headings")
            match = HEADING.fullmatch(line)
            if match:
                title = re.sub(r"[ \t]+#+$", "", (match[1] or "")).strip(" \t")
                headings.append((offset, title))
    return headings, markers


def validate_links(text, path):
    """Recognize the deliberately small inline syntax, left to right."""
    runs = list(re.finditer(r"\x60+", text))
    next_run = {}
    following = {}
    for run in reversed(runs):
        n = len(run[0])
        next_run[run.start()] = following.get(n)
        following[n] = run
    i = 0
    while i < len(text):
        c = text[i]
        if c == chr(96):
            end = next_run.get(i)
            if end is None or (i and text[i - 1] == "\\"):
                raise ValueError(f"{path}: use complete, unescaped same-line code spans")
            i = end.end()
        elif c == "[":
            match = LINK.match(text, i)
            if not match or (i and text[i - 1] in "\\!"):
                raise ValueError(f"{path}: use simple HTTPS links; no images, reference links or HTML")
            i = match.end()
        elif c in "]<>":
            raise ValueError(f"{path}: use simple HTTPS links; no reference links or HTML")
        else:
            i += 1


def fragment(path):
    ident = path.stem
    if not ID.fullmatch(ident):
        raise ValueError(f"{path}: use a unique lowercase kebab-case ID")
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"{path}: expected a regular file")
    raw = path.read_bytes()
    text = raw.decode("utf-8").replace("\r\n", "\n").rstrip("\n")
    if UNSAFE_CONTROL.search(text):
        raise ValueError(f"{path}: unsupported control character; use visible escape notation")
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
    if not re.fullmatch(r"https://[^\s()<>\[\]\x60\\]+", fields["Link"]):
        raise ValueError(f"{path}: expected an HTTPS source link")
    if fields["Category"] == "breaking" and "Migration" not in fields:
        raise ValueError(f"{path}: breaking changes require Migration")
    for value in fields.values():
        validate_links(value, path)
    if "<!-- fragment:" in text:
        raise ValueError(f"{path}: fragment markers are reserved")
    body = body.strip("\n")  # Preserve indentation; never promote code to a heading.
    for _, line in outside_fences(body, top_level_only=True):
        if re.match(r"^ {0,3}#{1,2}(?:\s|$)|^ {0,3}(?:=+|-+)\s*$", line):
            raise ValueError(f"{path}: release headings are reserved")
        validate_links(line, path)
    digest = hashlib.sha256(text.encode()).hexdigest()
    block = (
        f"<!-- fragment: {ident} {digest} -->\n"
        f"### {fields['Area']}: {fields['Summary']}\n\n"
        f"Category: {fields['Category']}. [Source]({fields['Link']}). "
        f"Credit: {fields['Credit']}.\n"
    )
    # Generated metadata must still validate when fields are assembled.
    for line in block.splitlines()[1:]:
        validate_links(line, path)
    if sep and body.strip():
        block += "\n" + body + "\n"
    if "Migration" in fields:
        block += "\n**Migration:** " + fields["Migration"] + "\n"
    return (CATEGORIES.index(fields["Category"]), fields["Area"], ident, digest, block, path, raw)


@contextmanager
def exclusive_collection(root):
    # A mkdir lock serializes collectors, not editors. The release author must
    # also keep the worktree exclusive for the entire command.
    lock = root / ".changelog-collect.lock"
    try:
        lock.mkdir()
    except FileExistsError:
        raise ValueError(f"{lock}: collection already active or interrupted; check the worktree first") from None
    try:
        yield
    finally:
        lock.rmdir()


def unchanged(path, expected):
    if path.is_symlink() or not path.is_file() or path.read_bytes() != expected:
        raise ValueError(f"{path}: changed during collection; retained. Review the changelog and fragment before retrying")


def collect(root, release, apply):
    if not re.fullmatch(r"v\d+\.\d+\.\d+ — \d{4}-\d{2}-\d{2}", release):
        raise ValueError("select a dated release heading, not Unreleased")
    changelog = root / "CHANGELOG.md"
    original_bytes = changelog.read_bytes()
    original = original_bytes.decode("utf-8")
    newline = "\r\n" if "\r\n" in original else "\n"
    headings, markers = release_layout(original)
    selected = [i for i, (_, title) in enumerate(headings) if title == release]
    if len(selected) != 1:
        raise ValueError("expected exactly one existing dated release heading")
    i = selected[0]
    start = headings[i][0]
    end = headings[i + 1][0] if i + 1 < len(headings) else len(original)
    known = {}
    here = {}
    for offset, match in markers:
        if match[1] in known:
            raise ValueError(f"duplicate collected ID: {match[1]}")
        known[match[1]] = match[2]
        if start <= offset < end:
            here[match[1]] = match[2]
    selected_section = original[start:end].replace("\r\n", "\n")
    notes = sorted(fragment(p) for p in (root / "changes").glob("*.md") if p.name != "README.md")
    ids = set()
    blocks = []
    for _, _, ident, digest, block, _, _ in notes:
        if ident in ids:
            raise ValueError(f"duplicate fragment ID: {ident}")
        ids.add(ident)
        if ident in known:
            if here.get(ident) != digest or block not in selected_section:
                raise ValueError(f"ID {ident} already collected with different content or release")
        else:
            blocks.append(block)
    expected_log = original_bytes
    if blocks:
        insertion = newline.join("\n".join(blocks).split("\n")) + newline
        prefix = original[:end]
        if not prefix.endswith(newline):
            insertion = newline + insertion
        if not prefix.endswith(newline * 2):
            insertion = newline + insertion
        candidate = prefix + insertion + original[end:]
        # Reopen the complete output before writing or consuming anything.
        next_headings, next_markers = release_layout(candidate)
        if [title for _, title in next_headings] != [title for _, title in headings]:
            raise ValueError("collection would change release boundaries")
        next_start = next_headings[i][0]
        next_end = next_headings[i + 1][0] if i + 1 < len(next_headings) else len(candidate)
        next_section = candidate[next_start:next_end].replace("\r\n", "\n")
        next_known = {}
        next_here = {}
        for offset, match in next_markers:
            if match[1] in next_known:
                raise ValueError(f"duplicate collected ID: {match[1]}")
            next_known[match[1]] = match[2]
            if next_start <= offset < next_end:
                next_here[match[1]] = match[2]
        expected_known = dict(known)
        expected_known.update((ident, digest) for _, _, ident, digest, *_ in notes)
        if next_known != expected_known:
            raise ValueError("collection would change fragment receipts")
        for _, _, ident, digest, block, *_ in notes:
            if next_here.get(ident) != digest or block not in next_section:
                raise ValueError(f"ID {ident} would not be reopenable in selected release")
        expected_log = candidate.encode("utf-8")

    if not apply:
        boundary = headings[i + 1][1] if i + 1 < len(headings) else "end of changelog"
        print(f"Target release: {release}; insert before: {boundary!r}")
        print("\n".join(blocks), end="")
        print(f"\n{len(notes)} fragment(s), {len(blocks)} new; no files changed.")
        return
    def sync_durable():
        # Receipt-only retry: an earlier replace may not be durable yet.
        with open(changelog, "rb") as handle:
            os.fsync(handle.fileno())
        dir_fd = os.open(root, os.O_RDONLY)
        try:
            os.fsync(dir_fd)
        finally:
            os.close(dir_fd)

    if blocks:
        temp_name = None
        try:
            with tempfile.NamedTemporaryFile(dir=root, delete=False) as temp:
                temp_name = Path(temp.name)
                temp.write(expected_log)
                temp.flush()
                os.fsync(temp.fileno())
            temp_name.chmod(changelog.stat().st_mode)
            unchanged(changelog, original_bytes)
            for *_, path, raw in notes:
                unchanged(path, raw)
            os.replace(temp_name, changelog)
            sync_durable()
        finally:
            if temp_name is not None:
                temp_name.unlink(missing_ok=True)
    if notes:
        sync_durable()
    for *_, path, raw in notes:
        unchanged(changelog, expected_log)
        unchanged(path, raw)
        path.unlink()
    print(f"Collected {len(notes)} fragment(s) into {release}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", required=True, help="Existing dated heading without '## '")
    parser.add_argument("--apply", action="store_true", help="Write changelog and consume fragments")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    try:
        if args.apply:
            with exclusive_collection(args.root):
                collect(args.root, args.release, True)
        else:
            collect(args.root, args.release, False)
    except (OSError, UnicodeError, ValueError) as error:
        message = UNSAFE_CONTROL.sub(lambda m: repr(m[0])[1:-1], str(error))
        parser.exit(1, f"changelog: {message}\n")


if __name__ == "__main__":
    main()
