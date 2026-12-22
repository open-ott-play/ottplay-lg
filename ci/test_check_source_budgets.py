#!/usr/bin/env python3
"""ci/check-source-budgets.py against synthetic trees: the schema, the verdicts and the exit codes.

No cargo, no television: each case builds a throwaway rust-modules tree and a budget document in
a private temp directory and calls the script's functions (and main, for the exit codes). The last
test reads this repository's own tree and budget, so a red here is a real budget decision.
"""
from __future__ import annotations

import contextlib
import copy
import importlib.util
import io
import json
import os
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("check_source_budgets", ROOT / "ci" / "check-source-budgets.py")
b = importlib.util.module_from_spec(spec)
spec.loader.exec_module(b)


def document(**overrides):
    doc = {
        "schema": 1,
        "how_to_raise": "split it, or raise the limit in the same pull request",
        "warn_lines": 10,
        "fail_lines": 20,
        "over_budget": {},
    }
    doc.update(overrides)
    return doc


class Trees(unittest.TestCase):
    def setUp(self):
        self._temp = tempfile.TemporaryDirectory(prefix="source-budgets-")
        self.addCleanup(self._temp.cleanup)
        self.root = Path(self._temp.name) / "rust-modules"
        (self.root / "src").mkdir(parents=True)
        (self.root / "media" / "src").mkdir(parents=True)
        self.budget = Path(self._temp.name) / "source-budgets.json"

    def source(self, rel, lines):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("// line\n" * lines, encoding="utf-8")
        return path

    def write(self, doc):
        self.budget.write_text(json.dumps(doc), encoding="utf-8")
        return self.budget

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        cwd = os.getcwd()
        os.chdir(self._temp.name)
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = b.main(["--budget", "source-budgets.json", "--root", "rust-modules", *args])
        finally:
            os.chdir(cwd)
        return code, out.getvalue(), err.getvalue()


class SchemaTests(Trees):
    def test_a_minimal_document_is_valid(self):
        self.assertEqual(b.schema_problems(document()), [])

    def test_warn_and_fail_must_be_ordered_integers(self):
        for warn, fail in [(10, 10), (20, 10), (0, 20), (10.0, 20), (True, 20), (None, 20)]:
            self.assertTrue(b.schema_problems(document(warn_lines=warn, fail_lines=fail)),
                            f"warn={warn!r} fail={fail!r} was accepted")

    def test_an_entry_needs_exactly_its_three_fields(self):
        entry = {"limit": 30, "measured": 30, "measured_on": "2026-12-22"}
        for broken in [{k: v for k, v in entry.items() if k != "measured_on"},
                       {**entry, "note": "extra"}, entry]:
            if broken is entry:
                continue
            problems = b.schema_problems(document(over_budget={"media/src/big.rs": broken}))
            self.assertTrue(problems, f"{broken!r} was accepted")

    def test_an_entry_is_a_relative_rs_path_with_a_fail_sized_limit_and_a_date(self):
        good = {"limit": 30, "measured": 30, "measured_on": "2026-12-22"}
        for name in ["/media/src/big.rs", "../big.rs", "media/src/big.txt", "media/src/big.rs/", ""]:
            problems = b.schema_problems(document(over_budget={name: good}))
            self.assertTrue(problems, f"{name!r} was accepted")
        for change in [{"limit": 19}, {"limit": "30"}, {"measured": 0}, {"measured": "30"},
                       {"measured_on": "22/12/2026"}, {"measured_on": 20261222}]:
            problems = b.schema_problems(document(over_budget={"media/src/big.rs": {**good, **change}}))
            self.assertTrue(problems, f"{change!r} was accepted")

    def test_a_missing_or_unreadable_budget_is_an_input_error(self):
        for path in [self.budget, self.budget.with_name("missing.json")]:
            if path == self.budget:
                path.write_text("{not json", encoding="utf-8")
            with self.assertRaises(b.BudgetError):
                b.load_budgets(path)


class VerdictTests(Trees):
    def test_a_file_under_the_warning_line_passes_quietly(self):
        self.source("src/app.rs", 5)
        warnings, problems = b.check(self.root, document())
        self.assertEqual(problems, [])
        self.assertEqual(warnings, ["0 file(s) over the 20-line fail line, 0 budgeted in ci/source-budgets.json"])

    def test_a_file_over_the_warning_line_is_named_once_and_passes(self):
        self.source("media/src/big.rs", 15)
        self.source("gfx/src/huge.rs", 20)
        warnings, problems = b.check(self.root, document())
        self.assertEqual(problems, [])
        self.assertEqual(warnings[0], "0 file(s) over the 20-line fail line, 0 budgeted in ci/source-budgets.json")
        self.assertEqual(warnings[1], "2 file(s) over the 10-line warning line and not over 20 "
                                     "(largest: gfx/src/huge.rs 20, media/src/big.rs 15): consider splitting")

    def test_a_file_over_the_fail_line_without_a_budget_fails(self):
        self.source("media/src/big.rs", 21)
        _, problems = b.check(self.root, document())
        self.assertEqual(problems, ["media/src/big.rs: 21 lines, over the 20-line fail line and has no budget: "
                                    "split it, or add an entry in the same pull request"])

    def test_a_budgeted_file_within_its_limit_passes(self):
        self.source("media/src/big.rs", 21)
        budgets = document(over_budget={"media/src/big.rs": {"limit": 21, "measured": 21, "measured_on": "2026-12-22"}})
        warnings, problems = b.check(self.root, budgets)
        self.assertEqual(problems, [])
        self.assertTrue(warnings[0].startswith("1 file(s) over the 20-line fail line, 1 budgeted"))

    def test_a_budgeted_file_that_grew_past_its_limit_fails(self):
        self.source("media/src/big.rs", 25)
        budgets = document(over_budget={"media/src/big.rs": {"limit": 21, "measured": 21, "measured_on": "2026-12-22"}})
        _, problems = b.check(self.root, budgets)
        self.assertEqual(problems, ["media/src/big.rs: grew to 25 lines past its budget of 21: "
                                    "split it, or raise the limit in the same pull request"])

    def test_a_budget_under_its_limit_is_a_warning_to_lower_it(self):
        self.source("media/src/big.rs", 21)
        budgets = document(over_budget={"media/src/big.rs": {"limit": 30, "measured": 30, "measured_on": "2026-12-22"}})
        warnings, problems = b.check(self.root, budgets)
        self.assertEqual(problems, [])
        self.assertIn("media/src/big.rs: 21 lines, under its budget of 30: lower the limit to 21", warnings)

    def test_an_entry_that_is_stale_or_names_no_file_fails(self):
        self.source("src/small.rs", 5)
        budgets = document(over_budget={
            "src/small.rs": {"limit": 21, "measured": 21, "measured_on": "2026-12-22"},
            "src/gone.rs": {"limit": 21, "measured": 21, "measured_on": "2026-12-22"},
        })
        _, problems = b.check(self.root, budgets)
        self.assertEqual(problems, [
            "src/gone.rs: budget entry names no counted source file under rust-modules/: "
            "remove its entry from ci/source-budgets.json",
            "src/small.rs: 5 lines, no longer over the 20-line fail line: "
            "remove its entry from ci/source-budgets.json",
        ])

    def test_whole_test_files_and_files_outside_src_are_not_counted(self):
        self.source("media/src/big_tests.rs", 25)
        self.source("media/src/tests.rs", 25)
        self.source("media/big.rs", 25)
        self.source("src/ohos.rs", 3)
        warnings, problems = b.check(self.root, document())
        self.assertEqual(problems, [])
        self.assertTrue(warnings[0].startswith("0 file(s) over the 20-line fail line"))

    def test_a_missing_src_directory_is_an_input_error(self):
        with self.assertRaises(b.BudgetError):
            b.check(Path(self._temp.name) / "absent", document())


class MainTests(Trees):
    def test_a_clean_tree_exits_zero_and_prints_warnings_only(self):
        self.source("media/src/big.rs", 21)
        self.write(document(over_budget={"media/src/big.rs": {"limit": 21, "measured": 21, "measured_on": "2026-12-22"}}))
        code, out, err = self.run_main()
        self.assertEqual(code, 0)
        self.assertEqual(err, "")
        self.assertIn("::warning::", out)
        self.assertIn("check-source-budgets: ok", out)

    def test_an_unbudgeted_file_exits_one_with_the_split_advice(self):
        self.source("media/src/big.rs", 21)
        self.write(document())
        code, out, err = self.run_main()
        self.assertEqual(code, 1)
        self.assertIn("check-source-budgets: FAIL", out)
        self.assertIn("media/src/big.rs: 21 lines", out)
        self.assertIn("To raise a budget deliberately", out)

    def test_an_unusable_budget_exits_two_on_stderr(self):
        self.source("media/src/big.rs", 21)
        self.budget.write_text("{", encoding="utf-8")
        code, out, err = self.run_main()
        self.assertEqual(code, 2)
        self.assertIn("error: cannot read budget file", err)

    def test_a_path_argument_that_leaves_the_working_directory_exits_two(self):
        self.source("media/src/big.rs", 21)
        self.write(document(over_budget={"media/src/big.rs": {"limit": 21, "measured": 21, "measured_on": "2026-12-22"}}))
        for value in ["../outside", "/etc", "rust-modules/../../x"]:
            code, out, err = self.run_main("--root", value)
            self.assertEqual(code, 2, value)
            self.assertIn("error: path argument", err)
        self.assertEqual(self.run_main()[0], 0)

    def test_the_list_prints_only_files_over_the_warning_line(self):
        self.source("media/src/big.rs", 21)
        self.source("src/small.rs", 5)
        self.source("gfx/src/mid.rs", 15)
        self.write(document(over_budget={"media/src/big.rs": {"limit": 21, "measured": 21, "measured_on": "2026-12-22"}}))
        code, out, err = self.run_main("--list")
        self.assertEqual((code, err), (0, ""))
        self.assertEqual(out.splitlines(), ["file\tlines\tlimit", "media/src/big.rs\t21\t21", "gfx/src/mid.rs\t15\t-"])


class RepositoryTests(unittest.TestCase):
    def test_this_repository_is_within_its_source_size_budget(self):
        budgets = b.load_budgets(ROOT / "ci" / "source-budgets.json")
        _, problems = b.check(ROOT / "rust-modules", budgets)
        self.assertEqual(problems, [])


if __name__ == "__main__":
    unittest.main()
