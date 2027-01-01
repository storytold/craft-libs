#!/usr/bin/env python3
"""Exercise scripts/test-groups.py, and plan this workspace's tests on every system, without compiling Rust."""
import contextlib
import copy
import importlib.util
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("test_groups", ROOT / "scripts/test-groups.py")
tg = importlib.util.module_from_spec(SPEC)
# `dataclasses` looks the module up by its name.
sys.modules["test_groups"] = tg
SPEC.loader.exec_module(tg)

NO_LISTS = ([], [], [])


def member(name, *targets):
    """A member with a library, or with `targets` as {binary id: kind}."""
    return tg.Member(name, dict(targets) if targets else {name: "lib"})


def weights(members, seconds, per_line=0):
    """Weights with the same seconds on every system: {name: (build, test)} in minutes of a 4-core Linux job."""
    build = 60 * 4 / tg.SYSTEMS["Linux"].slowdown
    rows = {name: {"build": b * build, "audit": t * 240, **dict.fromkeys(tg.SYSTEMS, t * 240)} for name, (b, t) in seconds.items()}
    text = json.dumps({"seconds": rows, "seconds-per-1000-lines": dict.fromkeys(("build", "audit", *tg.SYSTEMS), per_line)})
    return tg.Weights(text, members, lines=lambda sources: 1000)


def plan_of(seconds, special=NO_LISTS, system="Linux", members=None, **options):
    members = members or {name: member(name) for name in seconds}
    plan = tg.make_plan(members, special, weights(members, seconds), system, sorted(members), **options)
    return plan, tg.check(plan, members, special, system, sorted(members))


def calls_of(plan):
    return [call for group in plan["groups"] for call in group["calls"]]


class Members(unittest.TestCase):
    def package(self, name, *targets, folder=None):
        folder = f"/repo/crates/{folder or name}"
        return {"id": name, "name": name, "version": "0.1.0", "manifest_path": f"{folder}/Cargo.toml", "targets": [
            {"kind": [kind], "name": target, "test": test, "src_path": f"{folder}/{path}"} for kind, target, test, path in targets]}

    def members(self, *packages, locked=()):
        return tg.members_of({"workspace_root": "/repo", "workspace_members": [package["id"] for package in packages],
                              "packages": list(packages)}, locked)

    def test_the_targets_are_those_that_lib_bins_and_tests_build(self):
        found = self.members(self.package(
            "craft-a", ("lib", "craft_a", False, "src/lib.rs"), ("bin", "tool", False, "src/bin/tool.rs"),
            ("test", "it", True, "tests/it/main.rs"), ("test", "manual", False, "tests/manual.rs"),
            ("example", "checked", True, "examples/checked.rs"), ("example", "demo", False, "examples/demo.rs"),
            ("bench", "speed", False, "benches/speed.rs"), ("bench", "counted", True, "benches/counted.rs"),
            ("custom-build", "build-script-build", False, "build.rs")))
        self.assertEqual(found["craft-a"].targets, {"craft-a": "lib", "craft-a::bin/tool": "bin", "craft-a::it": "test",
                                                    "craft-a::example/checked": "example", "craft-a::bench/counted": "bench"})

    def test_a_package_outside_the_workspace_is_left_out(self):
        package = self.package("vendored", ("lib", "vendored", True, "src/lib.rs"))
        self.assertEqual(tg.members_of({"workspace_root": "/repo", "workspace_members": [], "packages": [package]}, []), {})

    def test_a_proc_macro_is_a_library(self):
        found = self.members(self.package("craft-m", ("proc-macro", "craft_m", True, "src/lib.rs")))
        self.assertEqual(found["craft-m"].targets, {"craft-m": "lib"})

    def test_a_name_that_is_in_the_lock_file_twice_is_selected_by_its_path(self):
        found = self.members(self.package("craft-pdf", ("lib", "craft_pdf", True, "src/lib.rs"), folder="pdf"),
                             self.package("craft-b", ("lib", "craft_b", True, "src/lib.rs"), folder="b"),
                             locked=["craft-pdf", "craft-pdf", "craft-b"])
        self.assertEqual(found["craft-pdf"].spec, "path+{root}/crates/pdf#craft-pdf@0.1.0")
        self.assertEqual(found["craft-b"].spec, "craft-b")

    def test_a_member_without_a_test_target_is_in_no_plan(self):
        members = self.members(self.package("ci-root", ("example", "ci-root", False, "main.rs")),
                               self.package("craft-b", ("lib", "craft_b", True, "src/lib.rs")))
        self.assertEqual(tg.selection(members, "all", []), ["craft-b"])
        self.assertEqual(tg.selection(members, "some", ["ci-root"]), ["craft-b"])


class Selection(unittest.TestCase):
    MEMBERS = {name: member(name) for name in ("a", "b", "c")}

    def test_the_skipped_members_run_no_tests(self):
        self.assertEqual(tg.selection(self.MEMBERS, "some", ["b"]), ["a", "c"])
        self.assertEqual(tg.selection(self.MEMBERS, "none", ["a", "b", "c"]), [])

    def test_a_contradiction_or_an_unknown_name_stops_the_plan(self):
        for tests, skip in (("all", ["a"]), ("some", ["d"])):
            with self.subTest(tests=tests, skip=skip), self.assertRaisesRegex(SystemExit, "--skip"):
                tg.selection(self.MEMBERS, tests, skip)

    def test_no_selection_gives_no_groups(self):
        plan = tg.make_plan(self.MEMBERS, NO_LISTS, weights(self.MEMBERS, {}), "Linux", [])
        self.assertEqual(plan, {"groups": [], "extras": {"doctests": False, "default-features": [], "without-tiff": []}})
        self.assertEqual(tg.check(plan, self.MEMBERS, NO_LISTS, "Linux", []), [])


class ScriptLists(unittest.TestCase):
    SCRIPT = ('audit_packages=(a\n  b) # two lines\ndefault_features=(-p b --locked "${config[@]}")\n'
              "no_tiff=(-p c --features dds)\n")
    MEMBERS = {name: member(name) for name in ("a", "b", "c")}

    def test_the_lists_are_read_from_the_test_script(self):
        self.assertEqual(tg.special_crates(self.SCRIPT, self.MEMBERS), (["a", "b"], ["b"], ["c"]))

    def test_a_list_that_cannot_be_used_stops_the_plan(self):
        for old, new, message in (("audit_packages=(a", "audited=(a", "no array audit_packages"), ("-p c", "-p d", "names d"),
                                  ("-p b ", "", "list without a crate"), ("features dds", "features dds -p", "-p without a crate in no_tiff")):
            with self.subTest(new=new), self.assertRaisesRegex(SystemExit, message):
                tg.special_crates(self.SCRIPT.replace(old, new), self.MEMBERS)


class WeightsFile(unittest.TestCase):
    RATES = dict.fromkeys(("build", "audit", *tg.SYSTEMS), 2)

    def load(self, seconds, rates=None, members=()):
        return tg.Weights(json.dumps({"seconds": seconds, "seconds-per-1000-lines": self.RATES if rates is None else rates}), members)

    def test_a_crate_without_an_entry_is_estimated_from_its_lines(self):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder, "tests/it")
            source.mkdir(parents=True)
            (source / "main.rs").write_text("mod a;\n" * 1500)
            (source / "notes.txt").write_text("no code\n" * 1500)
            members = {"old": member("old"), "new": tg.Member("new", {"new::it": "test"}, (folder, str(source)))}
            found = self.load({"old": {"build": 7}}, members=members)
            self.assertEqual((found.seconds("old", "build"), found.estimated), (7, set()))
            self.assertEqual((found.seconds("new", "build"), found.estimated), (3, {"new"}))
            # An entry without the measurement of one system is estimated for that one.
            found.seconds("old", "macOS")
            self.assertEqual(found.estimated, {"new", "old"})
            self.assertIn(f"without a measurement in {tg.WEIGHTS}: new, old", tg.summary({"groups": []}, found))

    def test_a_value_that_is_no_duration_stops_the_plan(self):
        for value in (-1, True, "3", float("nan"), float("inf"), None):
            with self.subTest(value=value), self.assertRaisesRegex(SystemExit, "not a number of seconds"):
                self.load({"a": {"build": value}})

    def test_an_unknown_key_or_a_missing_rate_stops_the_plan(self):
        with self.assertRaisesRegex(SystemExit, "a has the unknown key 'windows'"):
            self.load({"a": {"windows": 1}})
        with self.assertRaisesRegex(SystemExit, "seconds-per-1000-lines has no Windows"):
            self.load({}, {key: value for key, value in self.RATES.items() if key != "Windows"})


class Groups(unittest.TestCase):
    def test_the_groups_take_about_the_same_time(self):
        seconds = {f"c{at:02}": (0.2, at / 10) for at in range(40)}
        plan, problems = plan_of(seconds, full=True)
        self.assertEqual(problems, [])
        self.assertGreaterEqual(len(plan["groups"]), tg.LEAST)
        minutes = [group["minutes"] for group in plan["groups"]]
        self.assertLessEqual(max(minutes), tg.LONGEST)
        self.assertLess(max(minutes) - min(minutes), 1)
        self.assertEqual(plan, plan_of(dict(reversed(seconds.items())), full=True)[0])

    def test_a_longer_run_gets_more_groups_up_to_the_limit(self):
        def count(crates, **options):
            return len(plan_of({f"c{at:03}": (0.5, 1.5) for at in range(crates)}, **options)[0]["groups"])

        self.assertEqual(count(2), 1)
        self.assertGreater(count(40), count(20))
        self.assertEqual(count(400), tg.SYSTEMS["Linux"].most)
        self.assertEqual(count(400, system="macOS"), tg.SYSTEMS["macOS"].most)
        self.assertEqual(count(40, count=3), 3)
        # A group without tests is left out.
        self.assertEqual(count(1, count=3), 1)

    def test_no_group_is_added_that_shortens_nothing(self):
        # The build alone is over the limit, and every group would repeat it.
        plan, problems = plan_of({"big": (20, 0.1), "small": (0.1, 0.1)})
        self.assertEqual((len(plan["groups"]), problems), (2, []))
        self.assertEqual(tg.summary(plan, weights({}, {})).count("::warning::test group"), 1)

    def test_a_long_crate_is_divided_and_the_crates_beside_it_are_not(self):
        # A job has little more than 6 minutes for its build and its tests on Linux.
        for long in ((0.2, 7), (1, 10)):
            with self.subTest(long=long):
                plan, problems = plan_of({"long": long, "a": (1, 2), "b": (1, 2)})
                self.assertEqual(problems, [])
                self.assertEqual([call["partition"] for call in calls_of(plan) if call["filter"] == "package(=long)"],
                                 ["hash:1/2", "hash:2/2"])
                for call in calls_of(plan):
                    self.assertEqual(call["partition"] != "", "long" in call["filter"])
                self.assertLessEqual(max(group["minutes"] for group in plan["groups"]), tg.LONGEST)

    def test_the_audited_pass_runs_on_linux_in_a_call_of_its_own(self):
        special = ["ui"], [], []
        plan, problems = plan_of({"ui": (1, 1), "a": (1, 1)}, special)
        self.assertEqual(problems, [])
        self.assertEqual(calls_of(plan), [{"filter": "package(=a) | package(=ui)", "partition": "", "audit": False},
                                          {"filter": "package(=ui)", "partition": "", "audit": True}])
        # One group, so the build of `ui` counts once.
        self.assertEqual(plan["groups"][0]["minutes"], round(tg.SYSTEMS["Linux"].setup + tg.HANDOVER + 5, 1))
        for system in ("macOS", "Windows", "nightly"):
            plan, problems = plan_of({"ui": (1, 1), "a": (1, 1)}, special, system)
            self.assertEqual((problems, [call["audit"] for call in calls_of(plan)]), ([], [False]))

    def test_lib_is_left_out_of_a_group_without_a_library(self):
        members = {"tool": member("tool", ("tool::bin/tool", "bin")), "lib": member("lib")}
        plan, problems = plan_of({"tool": (8, 0), "lib": (8, 0)}, members=members)
        self.assertEqual(problems, [])
        self.assertEqual(sorted(group["build"] for group in plan["groups"]),
                         [["-p", "lib", "--all-features", "--lib", "--bins", "--tests"],
                          ["-p", "tool", "--all-features", "--bins", "--tests"]])

    def test_the_extras_have_the_selected_crates_of_the_other_runs(self):
        plan, problems = plan_of({"a": (1, 1), "b": (1, 1)}, ([], ["b", "zip"], ["codecs"]))
        self.assertEqual((plan["extras"], problems), ({"doctests": True, "default-features": ["b"], "without-tiff": []}, []))


class Check(unittest.TestCase):
    MEMBERS = {"a": member("a", ("a", "lib"), ("a::it", "test")), "long": member("long"), "ui": member("ui"),
               "tool": member("tool", ("tool::bin/tool", "bin"))}
    SPECIAL = ["ui"], ["a"], ["ui"]
    SECONDS = {"a": (1, 1), "long": (1, 10),"ui": (1, 1), "tool": (1, 1)}

    def setUp(self):
        self.plan, problems = plan_of(self.SECONDS, self.SPECIAL, members=self.MEMBERS)
        self.assertEqual(problems, [])

    def problems(self, change, system="Linux", selected=None):
        plan = copy.deepcopy(self.plan)
        change(plan)
        return "\n".join(tg.check(plan, self.MEMBERS, self.SPECIAL, system, selected or sorted(self.MEMBERS)))

    @staticmethod
    def call(plan, **wanted):
        return next((group, call) for group in plan["groups"] for call in group["calls"]
                    if all(call[key] == value for key, value in wanted.items()))

    def test_a_target_that_is_not_run_is_named(self):
        def without_call(plan, **wanted):
            group, call = self.call(plan, **wanted)
            group["calls"].remove(call)

        self.assertRegex(self.problems(lambda plan: without_call(plan, partition="hash:2/2")), "long is not planned exactly once: 1/2")
        self.assertRegex(self.problems(lambda plan: without_call(plan, audit=True)), "ui with the replay audit is not planned")
        self.assertRegex(self.problems(lambda plan: plan["groups"].clear()), "tool::bin/tool is not planned")

    def test_a_target_that_runs_twice_is_named(self):
        def again(plan):
            group, call = self.call(plan, partition="", audit=False)
            group["calls"].append(call)

        def whole(plan):
            self.call(plan, partition="hash:1/2")[1]["partition"] = ""

        self.assertRegex(self.problems(again), "not planned exactly once: 1/1, 1/1")
        self.assertRegex(self.problems(whole), "long is not planned exactly once: 1/1, 2/2")

    def test_a_target_outside_the_selection_is_named(self):
        self.assertRegex(self.problems(lambda plan: None, selected=["a", "long", "ui"]), "tool::bin/tool is planned and should not run")
        self.assertRegex(self.problems(lambda plan: None, system="macOS"), "ui with the replay audit is planned and should not run")

    def test_a_job_that_cannot_run_is_named(self):
        def build(*words):
            return lambda plan: plan["groups"].append({"name": "x", "build": list(words), "calls": []})

        def call(**values):
            return lambda plan: self.call(plan, partition="", audit=False)[1].update(values)

        rest = "--all-features", "--bins", "--tests"
        for change, message in ((build("-p", "tool", "--lib", *rest), "builds with --lib --all-features --bins --tests, not with"),
                                (build("-p", "a", *rest), "not with --all-features --lib --bins --tests"),
                                (build("-p", "tool", "--bins", "--tests"), "builds with --bins --tests, not with"),
                                (build("-p", "gone"), "builds gone, which is not"), (build("-p"), "builds None, which is not"),
                                (build("-p", "a"), "builds a and runs none"),
                                (call(filter="package(=gone)"), "runs gone without building it"),
                                (call(filter="all()"), "cannot read: all()"), (call(partition="hash:0/2"), "cannot read"),
                                (call(partition="hash:3/2"), "not planned exactly once: 3/2")):
            with self.subTest(message=message):
                self.assertIn(message, self.problems(change))

    def test_the_other_runs_have_to_be_in_the_extras(self):
        for key, value in (("doctests", False), ("default-features", []), ("without-tiff", ["ui", "ui"])):
            with self.subTest(key=key):
                self.assertIn(f"for {key}, not", self.problems(lambda plan: plan["extras"].update({key: value})))


class Workspace(unittest.TestCase):
    """The members and the weights of this checkout."""

    def run_script(self, *arguments):
        out, err = io.StringIO(), io.StringIO()
        with patch.object(sys, "argv", ["test-groups.py", *arguments]), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = tg.main()
        return status, out.getvalue(), err.getvalue()

    def test_every_test_target_is_planned_once_on_every_system(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, {"RUNNER_TEMP": folder}):
            file = Path(folder, "plan.json")
            for system in tg.SYSTEMS:
                with self.subTest(system=system):
                    status, plan, log = self.run_script("plan", "--system", system)
                    self.assertEqual(status, 0, log)
                    file.write_text(plan, encoding="utf-8")
                    self.assertEqual(self.run_script("check", "--system", system, "--plan", str(file))[0], 0)
            # The last plan runs every crate, so it is wrong for a selection.
            status, _, log = self.run_script("check", "--system", system, "--tests", "some", "--skip", "craft-geom", "--plan", str(file))
            self.assertEqual(status, 1)
            self.assertIn("craft-geom is planned and should not run", log)
            # Without $RUNNER_TEMP the plan is in the checkout.
            for plan, temporary in ((ROOT / tg.WEIGHTS, folder), (ROOT.parent / "plan.json", "")):
                with self.subTest(plan=plan), patch.dict(os.environ, {"RUNNER_TEMP": temporary}), \
                        self.assertRaisesRegex(SystemExit, "--plan takes a file in"):
                    self.run_script("check", "--system", system, "--plan", str(plan))

    def test_a_plan_for_some_crates_leaves_out_the_skipped_ones(self):
        skipped = ["craft-menu", "craft-image-codecs", "craft-zip"]
        status, text, log = self.run_script("plan", "--system", "Linux", "--tests", "some", "--skip", " ".join(skipped))
        self.assertEqual(status, 0, log)
        plan = json.loads(text)
        for name in skipped:
            self.assertNotIn(f"package(={name})", text)
            self.assertNotIn(name, plan["extras"]["default-features"] + plan["extras"]["without-tiff"])
        self.assertIn("craft-raster3d", plan["extras"]["default-features"])
        passes = {call["audit"] for call in calls_of(plan) if "package(=craft-ui-shell)" in call["filter"]}
        self.assertEqual(passes, {False, True})

    def test_the_number_of_groups_has_the_limits_of_the_system(self):
        for count in ("0", "17"):
            with self.subTest(count=count), patch.object(tg, "workspace") as workspace, \
                    contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.run_script("plan", "--system", "macOS", "--groups", count)
            workspace.assert_not_called()


if __name__ == "__main__":
    unittest.main()
