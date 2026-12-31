"""Exercise the collector through the release-preparation CLI with synthetic notes."""
import importlib.util
import os
from unittest.mock import patch
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("collect-changelog.py").resolve()
spec = importlib.util.spec_from_file_location("collector", SCRIPT)
collector = importlib.util.module_from_spec(spec)
spec.loader.exec_module(collector)
RELEASE = "v0.2.0 — 2026-12-31"
ORIGINAL = "# Changelog\n\n## Unreleased\n\nKeep pending.\n\n## " + RELEASE + "\n\nKeep existing.\n\n## v0.1.0 — 2026-10-12\n\nKeep old.\n"


def note(category="fixed", area="craft-example", summary="A fix", extra=""):
    return (
        f"Category: {category}\nArea: {area}\nSummary: {summary}\n"
        "Link: https://example.com/change\nCredit: Example contributor\n"
        f"{extra}\n- Detail.\n"
    )


class CollectorTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.log = self.root / "CHANGELOG.md"
        self.log.write_bytes(ORIGINAL.encode())
        self.changes = self.root / "changes"
        self.changes.mkdir()

    def run_cli(self, apply=False, release=RELEASE):
        return subprocess.run(
            [sys.executable, str(SCRIPT), "--root", str(self.root), "--release", release]
            + (["--apply"] if apply else []),
            capture_output=True,
            text=True,
            encoding="utf-8",
            env=dict(os.environ, PYTHONIOENCODING="utf-8"),
            check=False,
        )

    def write(self, ident, text):
        path = self.changes / (ident + ".md")
        self.changes.mkdir(exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def test_preview_order_is_independent_of_file_creation_order_and_apply_preserves_notes(self):
        b = self.write("2-b", note("fixed", summary="Later"))
        a = self.write("1-a", note("breaking", summary="Earlier", extra="Migration: Use new API.\n"))
        preview = self.run_cli()
        self.assertEqual(preview.returncode, 0, preview.stderr)
        self.assertLess(preview.stdout.index("Earlier"), preview.stdout.index("Later"))
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertTrue(a.exists() and b.exists())
        self.assertEqual(self.run_cli(True).returncode, 0)
        first = self.log.read_bytes()
        out = first.decode()
        self.assertIn("Keep pending.", out)
        self.assertIn("Keep existing.", out)
        self.assertIn("Keep old.", out)
        self.assertIn("Use new API.", out)
        self.assertIn("Example contributor", out)
        self.assertIn("https://example.com/change", out)
        self.assertLess(out.index("Earlier"), out.index("Later"))
        self.assertLess(out.index("Later"), out.index("Keep old."))
        self.assertFalse(a.exists() or b.exists())
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), first)
        # Simulate retry after the changelog was replaced but input deletion was interrupted.
        self.write("1-a", note("breaking", summary="Earlier", extra="Migration: Use new API.\n"))
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), first)
        self.assertFalse(a.exists())
        self.write("1-a", note("breaking", summary="Different", extra="Migration: Use new API.\n"))
        self.assertNotEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), first)
        self.assertTrue(a.exists())

    def test_bad_fragment_does_not_modify_log_or_consume_any_inputs(self):
        valid = self.write("valid", note())
        bad = self.write("bad", note("breaking"))
        result = self.run_cli(True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Migration", result.stderr)
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertTrue(valid.exists() and bad.exists())
        bad.write_text(note(extra="Summary: duplicated\n"), encoding="utf-8")
        self.assertNotEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertTrue(valid.exists() and bad.exists())

    def test_invalid_fragment_identity_metadata_and_symlink_are_refused(self):
        valid = self.write("valid", note())
        cases = [
            ("Uppercase", note(), "lowercase kebab-case"),
            ("bad-field", note().replace("Credit: Example contributor\n", ""), "missing or unknown metadata"),
            ("bad-category", note("invalid"), "unknown category"),
            ("bad-link", note().replace("https://example.com/change", "http://example.com/change"), "HTTPS source link"),
        ]
        for ident, content, error in cases:
            with self.subTest(ident=ident):
                bad = self.write(ident, content)
                result = self.run_cli(True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(error, result.stderr)
                self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
                self.assertTrue(valid.exists() and bad.exists())
                bad.unlink()
        outside = self.root / "outside.md"
        outside.write_text(note(), encoding="utf-8")
        link = self.changes / "symlink.md"
        link.symlink_to(outside)
        result = self.run_cli(True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("expected a regular file", result.stderr)
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertTrue(valid.exists() and link.is_symlink())
        self.assertEqual(outside.read_bytes(), note().encode())

    def test_final_release_without_newline_preserves_existing_bytes_and_line_endings(self):
        for newline in ("\n", "\r\n"):
            with self.subTest(newline=repr(newline)):
                original = ORIGINAL.rstrip("\n").replace("\n", newline).encode()
                self.log.write_bytes(original)
                fragment = self.write("last-note", note())
                release = "v0.1.0 — 2026-10-12"
                preview = self.run_cli(release=release)
                self.assertEqual(preview.returncode, 0, preview.stderr)
                self.assertEqual(self.log.read_bytes(), original)
                result = self.run_cli(True, release=release)
                self.assertEqual(result.returncode, 0, result.stderr)
                collected = self.log.read_bytes()
                self.assertTrue(collected.startswith(original + (newline * 2).encode()))
                self.assertIn(b"<!-- fragment: last-note", collected)
                if newline == "\r\n":
                    self.assertNotIn(b"\n", collected.replace(b"\r\n", b""))
                self.assertFalse(fragment.exists())
                retry = self.run_cli(True, release=release)
                self.assertEqual(retry.returncode, 0, retry.stderr)
                self.assertEqual(self.log.read_bytes(), collected)

    def test_missing_or_wrong_release_does_not_consume(self):
        valid = self.write("valid", note())
        self.assertNotEqual(self.run_cli(True, release="Unreleased").returncode, 0)
        self.assertNotEqual(self.run_cli(True, release="v9.9.9 — 2026-12-31").returncode, 0)
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertTrue(valid.exists())

    def test_fenced_headings_and_indent(self):
        fake = "## v9.9.9 — 2026-12-31"
        self.log.write_bytes(ORIGINAL.replace("Keep existing.", "Keep existing.\n\n~~~sh\n" + fake + "\n~~~").encode())
        path = self.write("fence", note() + "\n```sh\n" + fake + "\n```\n")
        raw = path.read_bytes()
        self.assertEqual(self.run_cli(True).returncode, 0)
        first = self.log.read_bytes()
        self.assertEqual(first.count(fake.encode()), 2)
        self.assertLess(first.index(b"Category: fixed"), first.index(b"Keep old."))
        path.write_bytes(raw)
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), first)
        self.write("indent", note().replace("- Detail.", "    ## Not a release"))
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertIn(b"    ## Not a release", self.log.read_bytes())

    def test_unsafe_links_do_not_consume(self):
        for value in ("[guide](../guide.md)", "[guide][a]", "[a]: https://example.com/a", "<a href='x'>x</a>"):
            path = self.write("link", note().replace("- Detail.", value))
            self.assertNotEqual(self.run_cli(True).returncode, 0, value)
            self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
            self.assertTrue(path.exists())
        self.write("link", note().replace("- Detail.", "[guide](https://example.com/guide)"))
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertIn(b"[guide](https://example.com/guide)", self.log.read_bytes())

    def test_standalone_code_span_does_not_hide_release_heading(self):
        span = "```literal <text>[x]```"
        old = ORIGINAL.replace("Keep existing.", "Keep existing.\n\n" + span)
        self.log.write_bytes(old.encode())
        self.write("code", note(summary="Use `Vec<T>`").replace("- Detail.", span + "\n\n- Use ``[a] <b> `c``."))
        result = self.run_cli(True)
        self.assertEqual(result.returncode, 0, result.stderr)
        out = self.log.read_text(encoding="utf-8")
        self.assertEqual(out.count(span), 2)
        self.assertIn("Use `Vec<T>`", out)
        self.assertLess(out.index("Category: fixed"), out.index("Keep old."))

    def test_html_link_label_rejected_and_encoded_url_retained(self):
        bad = note().replace("- Detail.", "[<b>label</b>](https://example.com)")
        path = self.write("markup", bad)
        self.assertNotEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertTrue(path.exists())
        self.write("markup", note().replace("- Detail.", "[guide](https://example.com/a%28b%29)"))
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertIn(b"https://example.com/a%28b%29", self.log.read_bytes())

    def test_tab_separated_heading_is_a_release_boundary(self):
        old = ORIGINAL.replace("## v0.1.0", "##\tv0.1.0")
        self.log.write_bytes(old.encode())
        path = self.write("tab", note())
        raw = path.read_bytes()
        preview = self.run_cli()
        self.assertEqual(preview.returncode, 0, preview.stderr)
        self.assertIn("insert before: 'v0.1.0", preview.stdout)
        self.assertEqual(self.run_cli(True).returncode, 0)
        out = self.log.read_bytes()
        self.assertLess(out.index(b"Category: fixed"), out.index(b"##\tv0.1.0"))
        path.write_bytes(raw)
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), out)
        self.assertFalse(path.exists())

    def test_ambiguous_comments_fail_without_consumption(self):
        for old in (
            ORIGINAL.replace("## " + RELEASE, "<!--\n## " + RELEASE + "\n-->"),
            ORIGINAL.replace("Keep existing.", "Keep existing.\n\n<!--\n## v9.9.9 — 2026-09-09\n-->"),
        ):
            self.log.write_bytes(old.encode())
            path = self.write("comment", note())
            for apply in (False, True):
                result = self.run_cli(apply)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("unsupported HTML comments", result.stderr)
                self.assertEqual(self.log.read_bytes(), old.encode())
                self.assertTrue(path.exists())

    def test_inline_comment_refusal_and_fenced_retry(self):
        path = self.write("comment-literal", note(summary="Use `<!-- example -->`"))
        for apply in (False, True):
            result = self.run_cli(apply)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("unsupported HTML comments", result.stderr)
            self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
            self.assertTrue(path.exists())
        raw = note() + "\n~~~text\n<!-- example -->\n~~~\n"
        self.write("comment-literal", raw)
        self.assertEqual(self.run_cli(True).returncode, 0)
        collected = self.log.read_bytes()
        self.write("comment-literal", raw)
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), collected)
        self.assertFalse(path.exists())

    def test_closing_hash_heading_and_duplicate_refusal(self):
        old = ORIGINAL.replace("## " + RELEASE, "## " + RELEASE + " ##")
        self.log.write_bytes(old.encode())
        path = self.write("hash", note())
        raw = path.read_bytes()
        self.assertEqual(self.run_cli(True).returncode, 0)
        collected = self.log.read_bytes()
        path.write_bytes(raw)
        self.assertEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), collected)
        duplicate = old + "\n## " + RELEASE + "\n"
        self.log.write_bytes(duplicate.encode())
        path.write_bytes(raw)
        self.assertNotEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), duplicate.encode())
        self.assertTrue(path.exists())

    def test_non_ascii_fence_suffix_is_not_a_closer(self):
        old = ORIGINAL.replace("Keep existing.", "~~~text\n~~~\u00a0\nKeep existing.")
        self.log.write_bytes(old.encode())
        path = self.write("suffix", note())
        self.assertNotEqual(self.run_cli(True).returncode, 0)
        self.assertEqual(self.log.read_bytes(), old.encode())
        self.assertTrue(path.exists())

    def test_indented_inline_span_is_not_a_fence(self):
        span = "  " + chr(96)*3 + "[example]" + chr(96)*3
        self.write("inline", note().replace("- Detail.", span))
        result = self.run_cli(True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(span.encode(), self.log.read_bytes())

    def test_reject_complex_markup_before_consuming(self):
        cases = [
            note(area="a"+chr(96), summary="[relative](../x)"+chr(96)),
            note().replace("- Detail.", "[x](https://example.com/"+chr(96)+"a) [relative](../x)"+chr(96)),
            note().replace("- Detail.", "\\"+chr(96)*2+"[x]"+chr(96)),
            note().replace("- Detail.", "- List\n    ~~~sh\n    <x>\n    ~~~"),
            note().replace("- Detail.", "![x](https://example.com/a)"),
        ]
        for text in cases:
            path = self.write("unsupported", text)
            result = self.run_cli(True)
            self.assertNotEqual(result.returncode, 0, text)
            self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
            self.assertTrue(path.exists())

    def test_control_characters_refused_without_preview_or_mutation(self):
        for control in ("\x1b", "\x9b", "\x00", "\r"):
            path = self.write("controls", note()+ "\n~~~text\n"+control+"data\n~~~\n")
            for apply in (False, True):
                result = self.run_cli(apply)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("unsupported control character", result.stderr)
                self.assertEqual(result.stdout, "")
                self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
                self.assertTrue(path.exists())

    def test_stale_changelog_never_overwritten(self):
        path = self.write("stale", note())
        changed = ORIGINAL.encode() + b"\nIntervening note.\n"
        real_chmod = Path.chmod
        def edit_then_chmod(target, mode):
            self.log.write_bytes(changed)
            return real_chmod(target, mode)
        with patch.object(Path, "chmod", edit_then_chmod):
            with self.assertRaisesRegex(ValueError, "changed during collection"):
                collector.collect(self.root, RELEASE, True)
        self.assertEqual(self.log.read_bytes(), changed)
        self.assertTrue(path.exists())
        self.assertEqual({p.name for p in self.root.iterdir()}, {"CHANGELOG.md", "changes"})

    def test_cleanup_retains_edited_fragment(self):
        path = self.write("stale", note())
        old = path.read_bytes()
        newer = note(summary="Newer").encode()
        real_replace = os.replace
        def edit_after_replace(src, dst):
            real_replace(src, dst)
            path.write_bytes(newer)
        with patch.object(collector.os, "replace", edit_after_replace):
            with self.assertRaisesRegex(ValueError, "changed during collection"):
                collector.collect(self.root, RELEASE, True)
        collected = self.log.read_bytes()
        self.assertEqual(path.read_bytes(), newer)
        path.write_bytes(old)
        real_unchanged = collector.unchanged
        def edit_before_cleanup(target, expected):
            if target == path:
                path.write_bytes(newer)
            real_unchanged(target, expected)
        with patch.object(collector, "unchanged", edit_before_cleanup):
            with self.assertRaisesRegex(ValueError, "changed during collection"):
                collector.collect(self.root, RELEASE, True)
        self.assertEqual(path.read_bytes(), newer)
        self.assertEqual(self.log.read_bytes(), collected)

    def test_collection_lock_refuses_second_writer(self):
        self.write("locked", note())
        with collector.exclusive_collection(self.root):
            result = self.run_cli(True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("already active", result.stderr)
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertEqual(self.run_cli(True).returncode, 0)

    def test_temp_write_failure_does_not_leave_scratch(self):
        path = self.write("failure", note())
        real_factory = tempfile.NamedTemporaryFile
        class FailingFile:
            def __init__(self, *args, **kwargs):
                self.temp = real_factory(*args, **kwargs)
                self.name = self.temp.name
            def __enter__(self):
                return self
            def __exit__(self, *exc):
                self.temp.close()
            def write(self, data):
                raise OSError("simulated disk failure")
        with patch.object(collector.tempfile, "NamedTemporaryFile", FailingFile):
            with self.assertRaisesRegex(OSError, "disk failure"):
                collector.collect(self.root, RELEASE, True)
        self.assertTrue(path.exists())
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertEqual({p.name for p in self.root.iterdir()}, {"CHANGELOG.md", "changes"})

    def test_independent_fragment_branches_merge_without_touching_the_shared_log(self):
        env = dict(os.environ, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
        def git(*args):
            return subprocess.check_output(["git", *args], cwd=self.root, env=env, stderr=subprocess.STDOUT)
        git("init", "--initial-branch=main", "--template=")
        git("config", "user.email", "fixture@example.com")
        git("config", "user.name", "Fixture")
        git("add", "CHANGELOG.md")
        git("commit", "-m", "fixture")
        git("switch", "-c", "first")
        self.write("first", note(summary="First"))
        git("add", "changes/first.md")
        git("commit", "-m", "first fragment")
        git("switch", "main")
        git("switch", "-c", "second")
        self.write("second", note(summary="Second"))
        git("add", "changes/second.md")
        git("commit", "-m", "second fragment")
        git("merge", "--no-edit", "first")
        self.assertEqual(self.log.read_bytes(), ORIGINAL.encode())
        self.assertEqual(self.run_cli(True).returncode, 0)
        text = self.log.read_text(encoding="utf-8")
        self.assertIn("First", text)
        self.assertIn("Second", text)


    def test_indented_details_are_not_absorbed_into_a_bullet(self):
        self.write("1-a", note().replace("- Detail.", "    ## Not a release"))
        result = self.run_cli()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("- Category:", result.stdout)
        self.assertIn("    ## Not a release", result.stdout)

    def test_setext_heading_in_changelog_is_refused(self):
        self.log.write_text(ORIGINAL.replace("## v0.1.0 — 2026-10-12", "v0.1.0 — 2026-10-12\n---"), encoding="utf-8")
        self.write("1-a", note())
        result = self.run_cli(True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("setext", result.stderr)


    def test_receipt_only_retry_syncs_before_consuming(self):
        fragment = self.write("1-a", note())
        real_fsync = os.fsync
        calls = {"n": 0}
        def flaky(fd):
            calls["n"] += 1
            if calls["n"] == 3:  # temp file, changelog, then directory fails
                raise OSError("directory sync failed")
            return real_fsync(fd)
        with patch.object(collector.os, "fsync", side_effect=flaky):
            with self.assertRaises(OSError):
                collector.collect(self.root, RELEASE, True)
        self.assertTrue(fragment.exists())
        # Retry is receipt-only (no new blocks) and must sync before unlink.
        with patch.object(collector.os, "fsync", side_effect=OSError("still failing")):
            with self.assertRaises(OSError):
                collector.collect(self.root, RELEASE, True)
        self.assertTrue(fragment.exists())
        collector.collect(self.root, RELEASE, True)
        self.assertFalse(fragment.exists())


if __name__ == "__main__":
    unittest.main()
