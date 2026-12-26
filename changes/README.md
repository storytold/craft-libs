# Optional changelog-fragment pilot

This proposal is for new changes only. Existing pull requests and changelog
entries need not move. There is no new CI or review gate.

Use one unique lowercase filename per change, e.g. `1234-fix-foo.md`.
Choose a PR/issue number plus a short slug, or an independently unique slug.
The fragment is UTF-8 Markdown with a metadata block, blank line and optional
details. Example (synthetic):

```markdown
Category: breaking
Area: craft-example
Summary: Example API replacement
Link: https://github.com/storytold/craft-libs/pull/1234
Credit: Original contributor
Migration: Replace the old call with the new call.

- Additional detail, compatibility limits or a migration example.
```

Categories are `breaking`, `added`, `changed`, `fixed`, `docs`.
Area, summary, HTTPS source link and consented credit (or `None`) are required.
Migration is required for breaking changes. Do not include secrets or personal
details. Separate changes use separate fragment files, not a shared index.

Use plain Markdown paragraphs, lists, top-level closed fenced code blocks and
absolute HTTPS inline links (`[label](https://example.com/path)`) or bare URLs.
Relative links, reference-style links, raw HTML, and release-level headings are
not supported in fragments: moving them can change their meaning or boundaries.
Indentation, fenced code and complete same-line inline code spans are preserved.
Percent-encode literal parentheses in HTTPS link destinations (`%28`, `%29`);
complex Markdown link syntax is outside this small pilot. Link labels must be
plain text without angle brackets or backticks, and destinations must not
contain backticks or backslashes. Use complete unescaped same-line code spans;
list-relative fences and images are unsupported. Begin fences at column one.
Use visible escape notation rather than literal terminal control characters.

## Release preparation

In the ordinary release-preparation PR, first prepare the canonical dated
`CHANGELOG.md` heading as described in [versioning](../docs/versioning.md).
Retain and review the existing Unreleased notes in that process; this tool
only collects the new fragments. From the repository root:

```sh
python3 scripts/collect-changelog.py --release "v0.1.0 — 2026-10-12"
python3 scripts/collect-changelog.py --release "v0.1.0 — 2026-10-12" --apply
```

Use the actual target heading, not the illustrative historic date. The first
command previews the selected release and insertion boundary without writing.
The canonical changelog must use ordinary level-two ATX release headings
and no HTML comments outside fenced code except generated fragment receipts.
If it contains other comments, the collector refuses rather than guessing.
Literal HTML comment delimiters in inline code are also unsupported outside
fences. Preview and apply recheck the complete resulting release layout and
fragment receipts before changing files. The second inserts the fragments sorted by
category, area and ID into that existing entry, then consumes the inputs.
Existing notes are preserved. Applying requires a platform with directory sync (POSIX); it fails closed before consuming fragments where that is unsupported. Run `--apply` only in an exclusive release-prep
worktree: close editors and stop other writers. The collector lock serializes
collector invocations; editors do not honor it. Byte comparisons before
replacement and deletion reject detected intervening edits but cannot replace
exclusive access. If a run is interrupted, verify no collector is running
before removing a leftover `.changelog-collect.lock` directory.

Hidden ID/hash markers make a retry of unchanged inputs after interrupted
consumption safe; do not remove or reuse them. Duplicate collected IDs,
malformed metadata or reuse for another release fail before writing. If a
fragment changed after its old text was collected, the newer file is retained;
reconcile the old block with the newer text in the reviewed release-preparation
change (or give the new change a fresh ID). Do not blindly rerun or discard the
newer fragment. Review the full changelog and removed fragments together and
commit them in that PR. The utility does not tag, publish, push or merge.

Run the pilot's local tests with
`python3 scripts/test-collect-changelog.py`. No external Python packages.
The local Rule 19 path can be recorded in the repository-specific AGENTS section
as a separate adoption decision after review; this pilot does not change that
section or require contributors to use fragments.
