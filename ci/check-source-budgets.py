#!/usr/bin/env python3
"""Per-file Rust source-size budget: fail a production source file that grows past 4000 lines.

usage: check-source-budgets.py [--budget ci/source-budgets.json] [--root rust-modules] [--list]

Every .rs file under rust-modules/src and rust-modules/*/src that is not a whole test file
(name `tests.rs` or ending `_tests.rs`) is counted by lines. The two numbers live in
ci/source-budgets.json:

  warn_lines   a file over this line is named in ONE summary line; never fails
  fail_lines   a file over this line (and only such a file) carries an `over_budget` entry
               whose `limit` is its current line count: the gate fails if it has no entry,
               if it grew past its limit, or if an entry names a file that is no longer
               over fail_lines (its section is stale and must be removed). A budgeted file
               under its limit is named in the summary line so the ceiling can come down
               with the next split; that is a warning, not a failure.

Exit status: 0 all files within budget (a warning may be printed), 1 a file is over the
fail line without a budget or grew past it, 2 the budget file or an argument is unusable.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUDGETS = ROOT / "ci" / "source-budgets.json"
MODULES = ROOT / "rust-modules"
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
ENTRY_KEYS = {"limit", "measured", "measured_on"}
TEST_FILE_NAMES = ("tests.rs",)
HOW_TO_RAISE = (
    "To raise a budget deliberately: edit ci/source-budgets.json in the SAME pull request, set "
    "`limit` to the new ceiling, update `measured` and `measured_on`, and justify the growth in the "
    "PR body (what was added, why it cannot be smaller). Do not raise it just to make a run green, "
    "and do not add an entry for a new file over the fail line without a plan to split it."
)


class BudgetError(Exception):
    """The budget file or an argument is unusable (exit 2)."""


def input_path(value: str, base: Path) -> Path:
    """A relative path argument inside `base`: no absolute path, no `..`, no escape by a symlink."""
    if not value or any(ord(ch) < 32 or ord(ch) == 127 for ch in value):
        raise BudgetError(f"invalid path argument: {value!r}")
    path = Path(value)
    if path.is_absolute() or ".." in path.parts:
        raise BudgetError(f"path argument must be a relative path inside {base.name}/: {value!r}")
    resolved = (base / path).resolve()
    if not resolved.is_relative_to(base.resolve()):
        raise BudgetError(f"path argument leaves {base.name}/: {value!r}")
    return resolved


def is_test_file(path: Path) -> bool:
    return path.name in TEST_FILE_NAMES or path.name.endswith("_tests.rs")


def load_budgets(path: Path) -> dict:
    try:
        doc = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise BudgetError(f"cannot read budget file {path}: {exc}") from exc
    problems = schema_problems(doc)
    if problems:
        raise BudgetError(f"{path}: " + "; ".join(problems))
    return doc


def schema_problems(doc) -> list[str]:
    if not isinstance(doc, dict):
        return ["top level must be an object"]
    problems = []
    if doc.get("schema") != 1:
        problems.append("`schema` must be 1")
    if not isinstance(doc.get("how_to_raise"), str) or not doc["how_to_raise"]:
        problems.append("`how_to_raise` must be a non-empty string")
    warn = doc.get("warn_lines")
    fail = doc.get("fail_lines")
    if type(warn) is not int or type(fail) is not int or not 0 < warn < fail:
        problems.append("`warn_lines` and `fail_lines` must be integers with 0 < warn_lines < fail_lines")
    entries = doc.get("over_budget")
    if not isinstance(entries, dict):
        problems.append("`over_budget` must be an object")
        return problems
    for name, entry in entries.items():
        parts = Path(name).parts if isinstance(name, str) else ()
        if (not isinstance(name, str) or not name.endswith(".rs") or name.startswith("/")
                or not parts or ".." in parts):
            problems.append(f"over_budget key {name!r} must be a relative .rs path")
            continue
        if not isinstance(entry, dict):
            problems.append(f"over_budget[{name!r}] must be an object")
            continue
        if set(entry) != ENTRY_KEYS:
            problems.append(f"over_budget[{name!r}] has keys {sorted(entry)}; expected {sorted(ENTRY_KEYS)}")
            continue
        limit, measured, measured_on = entry["limit"], entry["measured"], entry["measured_on"]
        if type(fail) is int and (type(limit) is not int or limit < fail):
            problems.append(f"over_budget[{name!r}] limit must be an integer of at least fail_lines ({fail})")
        if type(measured) is not int or measured <= 0:
            problems.append(f"over_budget[{name!r}] measured must be a positive integer")
        if not isinstance(measured_on, str) or not DATE.match(measured_on):
            problems.append(f"over_budget[{name!r}] measured_on must be a YYYY-MM-DD date")
    return problems


def counted_files(root: Path) -> list[Path]:
    if not (root / "src").is_dir():
        raise BudgetError(f"{root}/src is not a directory")
    files = []
    for base in [root / "src", *sorted(root.glob("*/src"))]:
        if base.is_dir():
            files.extend(path for path in sorted(base.rglob("*.rs")) if not is_test_file(path))
    return files


def count_lines(path: Path) -> int:
    try:
        return len(path.read_text(encoding="utf-8").splitlines())
    except (OSError, UnicodeDecodeError) as exc:
        raise BudgetError(f"cannot read {path}: {exc}") from exc


def check(root: Path, budgets: dict) -> tuple[list[str], list[str]]:
    """(warnings, problems) for one tree under one budget document."""
    warn, fail, entries = budgets["warn_lines"], budgets["fail_lines"], budgets["over_budget"]
    lines = {path.relative_to(root).as_posix(): count_lines(path) for path in counted_files(root)}
    warnings, problems = [], []
    for name in sorted(entries):
        if name not in lines:
            problems.append(f"{name}: budget entry names no counted source file under "
                            "rust-modules/: remove its entry from ci/source-budgets.json")
        elif lines[name] <= fail:
            problems.append(f"{name}: {lines[name]} lines, no longer over the {fail}-line fail line: "
                            "remove its entry from ci/source-budgets.json")
    for name, n in sorted(lines.items()):
        entry = entries.get(name)
        if n > fail and entry is None:
            problems.append(f"{name}: {n} lines, over the {fail}-line fail line and has no budget: "
                            "split it, or add an entry in the same pull request")
        elif entry is not None and n > entry["limit"]:
            problems.append(f"{name}: grew to {n} lines past its budget of {entry['limit']}: "
                            "split it, or raise the limit in the same pull request")
    over = sorted((n, name) for name, n in lines.items() if n > fail)
    near = sorted(((n, name) for name, n in lines.items() if warn < n <= fail), reverse=True)
    warnings.append(f"{len(over)} file(s) over the {fail}-line fail line, "
                    f"{sum(1 for _, name in over if name in entries)} budgeted in ci/source-budgets.json")
    for n, name in over:
        entry = entries.get(name)
        if entry is not None and n < entry["limit"]:
            warnings.append(f"{name}: {n} lines, under its budget of {entry['limit']}: "
                            f"lower the limit to {n}")
    if near:
        largest = ", ".join(f"{name} {n}" for n, name in near[:3])
        warnings.append(f"{len(near)} file(s) over the {warn}-line warning line and not over {fail} "
                        f"(largest: {largest}): consider splitting")
    return warnings, problems


def table(root: Path, budgets: dict) -> str:
    entries = budgets["over_budget"]
    lines = {path.relative_to(root).as_posix(): count_lines(path) for path in counted_files(root)}
    rows = [f"{name}\t{n}\t{entries[name]['limit'] if name in entries else '-'}"
            for name, n in sorted(lines.items(), key=lambda item: (-item[1], item[0]))
            if n > budgets["warn_lines"]]
    return "\n".join(["file\tlines\tlimit", *rows]) if rows else f"no file over {budgets['warn_lines']} lines"


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--budget", default="ci/source-budgets.json",
                        help="budget file, relative to the current directory")
    parser.add_argument("--root", default="rust-modules", help="source root, relative to the current directory")
    parser.add_argument("--list", action="store_true", help="print every file over warn_lines with its limit")
    args = parser.parse_args(argv)
    base = Path.cwd()
    try:
        budget = input_path(args.budget, base)
        root = input_path(args.root, base)
        budgets = load_budgets(budget)
        if args.list:
            print(table(root, budgets))
            return 0
        warnings, problems = check(root, budgets)
    except BudgetError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    for message in warnings:
        print(f"::warning::source-size budget: {message}")
    if problems:
        print("check-source-budgets: FAIL")
        for problem in problems:
            print(f"  {problem}")
        print(f"  {HOW_TO_RAISE}")
        return 1
    print("check-source-budgets: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
