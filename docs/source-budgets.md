# Source-size budget

`ci/check-source-budgets.py` counts lines in every non-test Rust file under
`rust-modules/src` and `rust-modules/*/src`. Whole test files (`tests.rs`, `*_tests.rs`)
are excluded.

- A file over **2000** lines is named in one warning line.
- A file over **4000** lines must have an `over_budget` entry in
  `ci/source-budgets.json` with its current line count as `limit`. It fails when it has
  no entry, grows past its limit, or when an entry names a file that is no longer over
  4000 lines.

A budget is raised by a reviewed decision in the same pull request as the growth.
`python3 ci/check-source-budgets.py --list` prints every file over the warning line with
its limit. The gate runs in `make check` through the Python step list and adds no build
time: it is one read of the source tree, no cargo.
