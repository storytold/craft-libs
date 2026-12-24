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
command previews without writing. The second inserts the fragments sorted by
category, area and ID into that existing entry, then consumes the inputs.
Existing notes are preserved. Hidden ID/hash markers make a retry after an
interrupted consumption safe; do not remove or reuse them. Duplicate collected
IDs, malformed metadata or reuse for another release fail before writing. Review
the full changelog and the removed fragments together and commit them in that
release-preparation PR. The utility does not tag, publish, push or merge.

Run the pilot's local tests with
`python3 scripts/test-collect-changelog.py`. No external Python packages.
The local Rule 19 path can be recorded in the repository-specific AGENTS section
as a separate adoption decision after review; this pilot does not change that
section or require contributors to use fragments.
